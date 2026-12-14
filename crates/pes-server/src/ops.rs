//! Graceful shutdown: stop admitting, warn who is playing, wait, then let the
//! caller flush and exit.
//!
//! Before this existed, `main.rs` selected on `tokio::signal::ctrl_c()` alone.
//! SIGTERM - what `docker stop` and systemd's `stop` both send - reached no
//! handler at all, so a container or unit stop killed the process outright:
//! whatever was in flight in the event log's channel and had not yet reached
//! disk was lost, and nobody was told the server was about to disappear.
//!
//! What this module owns: the two signals a shutdown is triggered by, the
//! switch an accept loop checks before admitting a new connection, and the
//! arithmetic for how long to wait once shutdown starts. It does not own the
//! World, the event log or the listeners themselves - `main.rs` wires those
//! in, because they are its state and this module has no business holding
//! them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Shared switch an accept loop checks before admitting a new connection.
///
/// Cloned into every listener alongside the rest of [`crate::Net`]. Closing it
/// does not touch a connection already open - the World and its rooms are
/// unaffected, and a match already running plays to its own end. It only
/// stops a *new* one from starting during the shutdown window, which is the
/// one thing "stop accepting new connections" can mean for a server that
/// does not otherwise track a request/response boundary per connection.
#[derive(Clone, Default, Debug)]
pub struct Accepting(Arc<AtomicBool>);

impl Accepting {
    pub fn is_open(&self) -> bool {
        !self.0.load(Ordering::Relaxed)
    }

    /// Never reopened: a process shuts down once.
    pub fn close(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Which signal asked for a shutdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutdownSignal {
    /// `SIGINT` (Ctrl-C, `kill -INT`).
    Interrupt,
    /// `SIGTERM` (`docker stop`, `systemctl stop`, plain `kill`).
    Terminate,
    /// The time an operator scheduled on the admin panel came.
    Scheduled,
}

/// A shutdown an operator scheduled on the admin panel: Unix seconds, or
/// none. Shared between the panel, which sets it, and the process, which
/// waits for it and warns players before it.
#[derive(Debug, Clone)]
pub struct ShutdownSchedule(std::sync::Arc<tokio::sync::watch::Sender<Option<i64>>>);

impl Default for ShutdownSchedule {
    fn default() -> Self {
        Self(std::sync::Arc::new(tokio::sync::watch::channel(None).0))
    }
}

impl ShutdownSchedule {
    pub fn set(&self, at: Option<i64>) {
        self.0.send_replace(at);
    }

    pub fn get(&self) -> Option<i64> {
        *self.0.borrow()
    }

    /// Wait until the scheduled time has come. With a time set it is checked
    /// once a second, so a time moved or cancelled on the panel takes effect
    /// at once. With none set it sleeps until one is set, so an idle server
    /// does not wake for it.
    pub async fn fired(&self) {
        self.fired_by(unix_now).await;
    }

    /// Wait until a time is set, moved or cancelled. Pends while nothing
    /// changes, which keeps the idle process quiet.
    pub async fn changed(&self) {
        let mut rx = self.0.subscribe();
        // The sender lives in `self`, so the channel cannot close under us.
        let _ = rx.changed().await;
    }

    /// [`fired`](Self::fired) against a clock the caller supplies, so a test
    /// can cancel a countdown without waiting out real seconds.
    async fn fired_by(&self, now: impl Fn() -> i64) {
        let mut rx = self.0.subscribe();
        loop {
            let scheduled = *rx.borrow_and_update();
            match scheduled {
                Some(at) if at <= now() => return,
                Some(_) => {
                    let _ =
                        tokio::time::timeout(std::time::Duration::from_secs(1), rx.changed()).await;
                }
                None => {
                    let _ = rx.changed().await;
                }
            }
        }
    }
}

/// How long the World's clock sleeps between ticks, given how many game
/// connections are open.
///
/// CHOSEN. With a player connected the tick drives chat history owed a few
/// seconds after a lobby entry and the settling of reports, so it stays at one
/// second. With nobody connected only the scheduled competition end times, the
/// idle-competition sweep and the daily job are left, none of which a player
/// can perceive being up to five seconds late, and a burstable VM spends CPU
/// credit on every wakeup.
pub fn world_tick_period(open_connections: usize) -> std::time::Duration {
    if open_connections == 0 {
        std::time::Duration::from_secs(5)
    } else {
        std::time::Duration::from_secs(1)
    }
}

/// Seconds since the Unix epoch, now.
pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `HH:MM`, UTC, of a Unix time.
pub fn hh_mm(at: i64) -> String {
    let secs = at.rem_euclid(86_400);
    format!("{:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

/// The next time of day `HH:MM` (UTC) comes after `now`: today's, or
/// tomorrow's once today's has passed. `None` for text that is not a time.
pub fn next_time_of_day(text: &str, now: i64) -> Option<i64> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m) = (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?);
    if !(0..24).contains(&h) || !(0..60).contains(&m) {
        return None;
    }
    let today = now.div_euclid(86_400) * 86_400 + h * 3600 + m * 60;
    Some(if today > now { today } else { today + 86_400 })
}

/// The warning players get before a scheduled shutdown (inferred wording).
pub fn shutdown_warning(at: i64, now: i64) -> String {
    format!(
        "WARNING!!! System shutdown at {}! Current server time: {}",
        hh_mm(at),
        hh_mm(now)
    )
}

impl std::fmt::Display for ShutdownSignal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ShutdownSignal::Interrupt => "SIGINT",
            ShutdownSignal::Terminate => "SIGTERM",
            ShutdownSignal::Scheduled => "the scheduled shutdown",
        })
    }
}

/// Wait for the next `SIGINT` or `SIGTERM`.
///
/// On a platform with no Unix signals this degrades to `SIGINT` alone through
/// `ctrl_c`, which is what the rest of this project already assumed; nothing
/// here narrows that.
pub async fn next_signal() -> ShutdownSignal {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("installing a SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => ShutdownSignal::Interrupt,
            _ = term.recv() => ShutdownSignal::Terminate,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        ShutdownSignal::Interrupt
    }
}

/// Exit at once, with no flush and no grace period, the moment a second
/// signal arrives.
///
/// Spawned once the first signal starts a graceful shutdown. An operator who
/// signals twice has already said the wait is too long; a second `kill -TERM`
/// during a stuck shutdown should behave like `kill -9`, not queue up behind
/// the wait it interrupted. The exit code (128 + signal number, the shell
/// convention for a process a signal ended) is chosen so a supervisor's exit
/// code and a person reading `echo $?` agree on why.
pub fn exit_at_once_on_a_second_signal() {
    tokio::spawn(async {
        let signal = next_signal().await;
        tracing::warn!(
            %signal,
            "second shutdown signal; exiting now without waiting out the grace period or flushing",
        );
        std::process::exit(match signal {
            ShutdownSignal::Interrupt => 130,
            // `next_signal` never returns it; a signal is what can arrive here.
            ShutdownSignal::Terminate | ShutdownSignal::Scheduled => 143,
        });
    });
}

/// How long a graceful shutdown should actually wait, given the deployment's
/// configured grace period and whether anyone is mid-match right now.
///
/// **Chosen**: nobody idling in a lobby is owed thirty seconds of notice
/// before the process they are connected to closes their socket, and the
/// grace period exists for the player who would otherwise be handed a
/// dropped connection mid-match. A deployment with nobody playing shuts down
/// as soon as its flush finishes.
pub fn grace_period(configured: Duration, anyone_playing: bool) -> Duration {
    if anyone_playing {
        configured
    } else {
        Duration::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_playing_skips_the_wait() {
        assert_eq!(grace_period(Duration::from_secs(30), false), Duration::ZERO);
    }

    #[test]
    fn a_player_mid_match_gets_the_configured_wait() {
        assert_eq!(
            grace_period(Duration::from_secs(30), true),
            Duration::from_secs(30)
        );
    }

    #[test]
    fn a_zero_configured_grace_period_is_always_immediate() {
        assert_eq!(grace_period(Duration::ZERO, true), Duration::ZERO);
    }

    /// Closing is a one-way switch, checked the way an accept loop would.
    #[test]
    fn accepting_closes_once_and_stays_closed() {
        let accepting = Accepting::default();
        assert!(accepting.is_open());
        accepting.close();
        assert!(!accepting.is_open());
        accepting.close();
        assert!(!accepting.is_open());
    }

    /// The switch is shared through every clone, the way it is shared with
    /// every listener's accept loop.
    #[test]
    fn every_clone_of_accepting_sees_the_same_switch() {
        let a = Accepting::default();
        let b = a.clone();
        a.close();
        assert!(!b.is_open());
    }
}

#[cfg(test)]
mod shutdown_schedule_tests {
    use super::*;

    #[test]
    fn a_time_of_day_is_today_s_or_tomorrow_s() {
        let noon = 1_791_201_600; // 2026-10-05 12:00 UTC
        assert_eq!(
            next_time_of_day("23:30", noon),
            Some(noon + 11 * 3600 + 30 * 60)
        );
        assert_eq!(next_time_of_day("11:00", noon), Some(noon + 23 * 3600));
        assert_eq!(
            next_time_of_day("12:00", noon),
            Some(noon + 86_400),
            "now is not after now"
        );
        assert_eq!(next_time_of_day("24:00", noon), None);
        assert_eq!(next_time_of_day("soon", noon), None);
        assert_eq!(
            shutdown_warning(noon + 1800, noon),
            "WARNING!!! System shutdown at 12:30! Current server time: 12:00"
        );
    }

    /// The clock and the schedule, for the countdown tests: time moves only
    /// when a test moves it.
    fn clock() -> (
        std::sync::Arc<std::sync::atomic::AtomicI64>,
        impl Fn() -> i64,
    ) {
        let t = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(1_000));
        let read = std::sync::Arc::clone(&t);
        (t, move || read.load(std::sync::atomic::Ordering::SeqCst))
    }

    #[test]
    fn an_idle_world_ticks_slowly_and_a_busy_one_each_second() {
        assert_eq!(world_tick_period(0), std::time::Duration::from_secs(5));
        assert_eq!(world_tick_period(1), std::time::Duration::from_secs(1));
        assert_eq!(world_tick_period(400), std::time::Duration::from_secs(1));
    }

    #[tokio::test(start_paused = true)]
    async fn a_schedule_set_while_waiting_idle_is_honoured() {
        let (t, now) = clock();
        let schedule = ShutdownSchedule::default();
        let mut wait = std::pin::pin!(schedule.fired_by(now));
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(3600), &mut wait)
                .await
                .is_err(),
            "nothing is scheduled"
        );
        schedule.set(Some(1_002));
        t.store(1_002, std::sync::atomic::Ordering::SeqCst);
        tokio::time::timeout(std::time::Duration::from_secs(5), wait)
            .await
            .expect("fires once a time is set and reached");
    }

    #[tokio::test(start_paused = true)]
    async fn a_countdown_fires_when_its_time_comes() {
        let (t, now) = clock();
        let schedule = ShutdownSchedule::default();
        schedule.set(Some(1_003));
        let mut wait = std::pin::pin!(schedule.fired_by(now));
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(5), &mut wait)
                .await
                .is_err(),
            "the clock has not moved"
        );
        t.store(1_003, std::sync::atomic::Ordering::SeqCst);
        tokio::time::timeout(std::time::Duration::from_secs(5), wait)
            .await
            .expect("fires once the time is reached");
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_countdown_never_fires() {
        let (t, now) = clock();
        let schedule = ShutdownSchedule::default();
        schedule.set(Some(1_003));
        let mut wait = std::pin::pin!(schedule.fired_by(now));
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), &mut wait).await;
        schedule.set(None);
        t.store(5_000, std::sync::atomic::Ordering::SeqCst);
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(60), &mut wait)
                .await
                .is_err(),
            "cancelled, so a time long past does not fire it"
        );
        // And a fresh schedule after the cancel still works.
        schedule.set(Some(5_001));
        t.store(5_001, std::sync::atomic::Ordering::SeqCst);
        tokio::time::timeout(std::time::Duration::from_secs(5), wait)
            .await
            .expect("a new time is honoured");
    }

    #[tokio::test(start_paused = true)]
    async fn a_countdown_moved_later_waits_for_the_new_time() {
        let (t, now) = clock();
        let schedule = ShutdownSchedule::default();
        schedule.set(Some(1_003));
        let mut wait = std::pin::pin!(schedule.fired_by(now));
        let _ = tokio::time::timeout(std::time::Duration::from_secs(1), &mut wait).await;
        schedule.set(Some(1_100));
        t.store(1_050, std::sync::atomic::Ordering::SeqCst);
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(10), &mut wait)
                .await
                .is_err()
        );
    }
}
