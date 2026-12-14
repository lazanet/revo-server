//! `/healthz`, `/readyz` and `/metrics`, on their own listener.
//!
//! A separate port rather than routes added to [`crate::web`]: the account
//! panel needs a session and a database to mean anything, while a health
//! check has to answer before either is necessarily trustworthy, and a
//! monitoring system should not need a cookie jar to poll it. Off by default
//! (`port = 0`, the same convention every other optional listener in this
//! server uses) so a deployment that has not thought about this yet gets
//! nothing new bound.
//!
//! No HTTP framework: the request is `GET` with no body worth reading, so
//! [`pes_service_gate::http::read_request_within`] and hand-written text
//! responses are the same amount of code as picking a dependency would be to
//! wire up, without exporting a bigger dependency's timeout handling and TLS
//! surface for a page nothing sends TLS at.
//!
//! # What each endpoint answers
//!
//! - `/healthz` - liveness. `200` for as long as the process is up and every
//!   World runtime task is still running; `503` the moment one of them ends,
//!   which `main.rs` also treats as fatal (see `WorldTasks::first_to_end`), so
//!   this mostly reports a death that is already in progress rather than
//!   catching one nothing else noticed. Still worth having: a supervisor
//!   polling this sees the failure at the next scrape instead of only when the
//!   process actually exits.
//! - `/readyz` - whether start-up finished: every configured listener bound
//!   and the identity/announcements databases opened (or the deployment chose
//!   to run without one, which is also "ready" - an empty database is a valid
//!   configuration this project has always tolerated, not a fault).
//! - `/metrics` - Prometheus text exposition format, hand-written. What is
//!   wired up: players online per title, TCP connections currently open
//!   across every game listener, the event log's size on disk (a proxy for
//!   how far a restart's replay would have to go), the last successful
//!   backup's time, and [`GameCounters`]: matches in progress, matches
//!   completed by title, rooms open, and logins accepted by title.
//!
//! # [`GameCounters`], and why it counts from events rather than from `World`
//!
//! `World` keeps no running counter for any of these; it only answers
//! point-in-time queries (`online_players`, `online_by_title`) and per-profile
//! history. A counter field on `World`, incremented at the handful of call
//! sites that already produce `Event::MatchStarted`/`MatchCompleted`, would
//! work too, but it would mean the domain model growing an operational
//! concern nothing in the domain itself reads back - the same reason
//! `World`'s own `Event` doc says events are "consumed by storage and by
//! hooks, never by the World".
//!
//! Instead, [`GameCounters::observe`] is called from
//! `pes_runtime::Runtime`'s per-turn observer, which was already extended to
//! carry the turn's durable events (`Runtime::drain_events`) so the storage
//! sink and this could both read the same batch without the World computing
//! anything twice. Most turns produce no events at all, so this scan costs
//! nothing on them; on the rare turn that does (a room opens or closes, a
//! match starts, finishes or is abandoned, a player selects a profile), it is
//! a linear scan of a batch that is never more than a handful of items,
//! nowhere near the World's own per-message hot path.
//!
//! **Seam: logins refused are not counted, by title or otherwise.** A
//! refusal is not a durable `Event` - there is nothing to replay a "login was
//! refused" fact into at restart - so it never reaches this observer. The
//! only place a refusal is visible at all is
//! `pes_runtime::Runtime::absorb`'s per-effect loop, which already inspects
//! every `Effect::Send` for its debug log
//! (`Message::Rejected { operation, reason }`) and *is* the World's
//! per-message hot path: every command that touches a connection passes
//! through it, not just the rare ones this module counts today. Wiring a
//! counter there means giving `Runtime` a generic per-effect hook `pes-server`
//! can supply without `pes-runtime` depending on it, and doing that without
//! slowing that loop for every effect on every turn is a real design question
//! this pass did not have the evidence to answer - better left named than
//! guessed at.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pes_proto::Title;
use pes_service_gate::http::{HttpRequest, HttpResponse};
use pes_service_gate::limit::ConnectionLimits;
use pes_world::command::Event;
use pes_world::World;
use tokio::net::TcpListener;

/// Match, room and login counters. See the module doc for why these count
/// from the World's own durable events instead of a running field on `World`.
#[derive(Clone)]
pub struct GameCounters {
    /// Matches started and not yet completed or abandoned. Can read
    /// momentarily negative if a build ever double-counts an ending, which is
    /// a bug worth seeing on the dashboard rather than a panic - see
    /// [`GameCounters::write_metrics`].
    matches_in_progress: Arc<AtomicI64>,
    matches_completed: std::collections::BTreeMap<Title, Arc<AtomicU64>>,
    /// Successful profile selections, per title - the durable event closest
    /// to "this login was accepted" (`Event::PlayerOnline`, emitted by
    /// `World::on_select_profile`). Not a count of `CMD_LOGIN` itself, which
    /// carries no durable event of its own.
    logins_accepted: std::collections::BTreeMap<Title, Arc<AtomicU64>>,
    rooms_open: Arc<AtomicI64>,
}

impl Default for GameCounters {
    fn default() -> Self {
        Self::new()
    }
}

impl GameCounters {
    pub fn new() -> Self {
        Self {
            matches_in_progress: Arc::new(AtomicI64::new(0)),
            matches_completed: Title::ALL
                .iter()
                .map(|&t| (t, Arc::new(AtomicU64::new(0))))
                .collect(),
            logins_accepted: Title::ALL
                .iter()
                .map(|&t| (t, Arc::new(AtomicU64::new(0))))
                .collect(),
            rooms_open: Arc::new(AtomicI64::new(0)),
        }
    }

    /// Fold one turn's durable events into the counters. Called from
    /// `pes_runtime::Runtime`'s per-turn observer; see the module doc for why.
    pub fn observe(&self, world: &World, events: &[Event]) {
        for event in events {
            match event {
                Event::MatchStarted { .. } => {
                    self.matches_in_progress.fetch_add(1, Ordering::Relaxed);
                }
                Event::MatchCompleted { home, .. } => {
                    self.matches_in_progress.fetch_sub(1, Ordering::Relaxed);
                    if let Some(counter) = world
                        .title_of_profile(*home)
                        .and_then(|t| self.matches_completed.get(&t))
                    {
                        counter.fetch_add(1, Ordering::Relaxed);
                    }
                }
                Event::MatchAbandoned { .. } => {
                    self.matches_in_progress.fetch_sub(1, Ordering::Relaxed);
                }
                Event::RoomCreated { .. } => {
                    self.rooms_open.fetch_add(1, Ordering::Relaxed);
                }
                Event::RoomClosed { .. } => {
                    self.rooms_open.fetch_sub(1, Ordering::Relaxed);
                }
                Event::PlayerOnline { profile } => {
                    if let Some(counter) = world
                        .title_of_profile(*profile)
                        .and_then(|t| self.logins_accepted.get(&t))
                    {
                        counter.fetch_add(1, Ordering::Relaxed);
                    }
                }
                _ => {}
            }
        }
    }

    fn write_metrics(&self, out: &mut String) {
        out.push_str(
            "# HELP pes_matches_in_progress Matches started and not yet completed or abandoned.\n",
        );
        out.push_str("# TYPE pes_matches_in_progress gauge\n");
        out.push_str(&format!(
            "pes_matches_in_progress {}\n",
            self.matches_in_progress.load(Ordering::Relaxed).max(0),
        ));

        out.push_str("# HELP pes_matches_completed_total Matches completed, by title, since this process started.\n");
        out.push_str("# TYPE pes_matches_completed_total counter\n");
        for (title, count) in &self.matches_completed {
            out.push_str(&format!(
                "pes_matches_completed_total{{title=\"{}\"}} {}\n",
                title.as_str(),
                count.load(Ordering::Relaxed),
            ));
        }

        out.push_str("# HELP pes_rooms_open Rooms currently open across every lobby.\n");
        out.push_str("# TYPE pes_rooms_open gauge\n");
        out.push_str(&format!(
            "pes_rooms_open {}\n",
            self.rooms_open.load(Ordering::Relaxed).max(0)
        ));

        out.push_str(
            "# HELP pes_logins_accepted_total Profiles selected after a successful login, by title, since this process started.\n",
        );
        out.push_str("# TYPE pes_logins_accepted_total counter\n");
        for (title, count) in &self.logins_accepted {
            out.push_str(&format!(
                "pes_logins_accepted_total{{title=\"{}\"}} {}\n",
                title.as_str(),
                count.load(Ordering::Relaxed),
            ));
        }
    }
}

/// What `/healthz` and `/readyz` read, kept live by `main.rs` as the process
/// runs.
#[derive(Clone)]
pub struct Status {
    /// Every World runtime task was alive as of the last check. Set false the
    /// moment `WorldTasks::first_to_end` resolves, right before `main.rs`
    /// exits anyway - see the module doc.
    healthy: Arc<AtomicBool>,
    /// Start-up finished: every listener this deployment asked for is bound.
    ready: Arc<AtomicBool>,
    when_started: Instant,
    online: std::collections::BTreeMap<Title, Arc<AtomicU32>>,
    connections: Arc<ConnectionLimits>,
    event_log: Option<PathBuf>,
    /// Unix seconds of the last backup that finished without error, or `None`
    /// before the first one. An `AtomicU64` would need a sentinel for "never"
    /// that collides with a real timestamp at the epoch; a `Mutex` over eight
    /// bytes that changes at most once per backup interval is not worth
    /// avoiding for that.
    last_backup: Arc<Mutex<Option<u64>>>,
    /// Match, room and login counters. `GameCounters::default()` until
    /// `with_game_counters` gives it the one `main.rs` feeds from the
    /// runtime's observer, which is also what every existing test below gets:
    /// all zero, and still valid Prometheus output.
    game: GameCounters,
}

impl Status {
    pub fn new(
        online: std::collections::BTreeMap<Title, Arc<AtomicU32>>,
        connections: Arc<ConnectionLimits>,
        event_log: Option<PathBuf>,
    ) -> Self {
        Self {
            healthy: Arc::new(AtomicBool::new(true)),
            ready: Arc::new(AtomicBool::new(false)),
            when_started: Instant::now(),
            online,
            connections,
            event_log,
            last_backup: Arc::new(Mutex::new(None)),
            game: GameCounters::default(),
        }
    }

    /// The counters fed from the runtime's per-turn observer. Cloned out so
    /// `main.rs` can hand the same [`GameCounters`] to the observer closure
    /// while this `Status` renders it into `/metrics`.
    pub fn game_counters(&self) -> GameCounters {
        self.game.clone()
    }

    /// Called once, when every listener this deployment asked for is bound.
    pub fn mark_ready(&self) {
        self.ready.store(true, Ordering::Relaxed);
    }

    /// Called when a World runtime task ends, which `main.rs` already treats
    /// as fatal (see `WorldTasks::first_to_end`).
    pub fn mark_unhealthy(&self) {
        self.healthy.store(false, Ordering::Relaxed);
    }

    /// Called after a backup finishes without error.
    pub fn record_backup(&self, at: SystemTime) {
        let secs = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        *self.last_backup.lock().unwrap_or_else(|e| e.into_inner()) = Some(secs);
    }

    fn healthz(&self) -> HttpResponse {
        if self.healthy.load(Ordering::Relaxed) {
            HttpResponse::text(200, "ok\n")
        } else {
            HttpResponse::text(503, "a World runtime task ended\n")
        }
    }

    fn readyz(&self) -> HttpResponse {
        if self.ready.load(Ordering::Relaxed) {
            HttpResponse::text(200, "ready\n")
        } else {
            HttpResponse::text(503, "starting up\n")
        }
    }

    fn metrics(&self) -> HttpResponse {
        let mut out = String::new();
        out.push_str(
            "# HELP pes_up 1 if the process is healthy, 0 if a World runtime task has ended.\n",
        );
        out.push_str("# TYPE pes_up gauge\n");
        out.push_str(&format!(
            "pes_up {}\n",
            self.healthy.load(Ordering::Relaxed) as u8
        ));

        out.push_str(
            "# HELP pes_ready 1 once start-up finished binding every configured listener.\n",
        );
        out.push_str("# TYPE pes_ready gauge\n");
        out.push_str(&format!(
            "pes_ready {}\n",
            self.ready.load(Ordering::Relaxed) as u8
        ));

        out.push_str("# HELP pes_uptime_seconds Seconds since this process started.\n");
        out.push_str("# TYPE pes_uptime_seconds counter\n");
        out.push_str(&format!(
            "pes_uptime_seconds {}\n",
            self.when_started.elapsed().as_secs()
        ));

        out.push_str(
            "# HELP pes_players_online Accounts online with a profile chosen, by title.\n",
        );
        out.push_str("# TYPE pes_players_online gauge\n");
        for (title, count) in &self.online {
            out.push_str(&format!(
                "pes_players_online{{title=\"{}\"}} {}\n",
                title.as_str(),
                count.load(Ordering::Relaxed),
            ));
        }

        out.push_str("# HELP pes_connections_open TCP connections currently held across every game listener.\n");
        out.push_str("# TYPE pes_connections_open gauge\n");
        out.push_str(&format!(
            "pes_connections_open {}\n",
            self.connections.open()
        ));

        self.game.write_metrics(&mut out);

        if let Some(log) = &self.event_log {
            let bytes = std::fs::metadata(log).map(|m| m.len()).unwrap_or(0);
            out.push_str("# HELP pes_event_log_bytes Size of the write-ahead log this process replays at start-up.\n");
            out.push_str("# TYPE pes_event_log_bytes gauge\n");
            out.push_str(&format!("pes_event_log_bytes {bytes}\n"));
        }

        out.push_str("# HELP pes_last_backup_timestamp_seconds Unix time of the last backup that finished without error, or 0 if none has.\n");
        out.push_str("# TYPE pes_last_backup_timestamp_seconds gauge\n");
        let last = self
            .last_backup
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or(0);
        out.push_str(&format!("pes_last_backup_timestamp_seconds {last}\n"));

        HttpResponse {
            status: 200,
            content_type: "text/plain; version=0.0.4",
            body: out.into_bytes(),
            headers: Vec::new(),
        }
    }

    fn route(&self, request: &HttpRequest) -> HttpResponse {
        match request.path.as_str() {
            "/healthz" => self.healthz(),
            "/readyz" => self.readyz(),
            "/metrics" => self.metrics(),
            _ => HttpResponse::text(404, "not found\n"),
        }
    }
}

/// Bind `port` on `bind` and answer `/healthz`, `/readyz` and `/metrics`
/// forever. The same one-request-then-close shape as every other HTTP
/// listener in this crate (`pes_service_gate::http::read_request_within`,
/// `write_response`), because none of these three needs keep-alive.
pub async fn serve(
    bind: IpAddr,
    port: u16,
    limits: Arc<ConnectionLimits>,
    timeout: Duration,
    status: Status,
) -> std::io::Result<()> {
    let listener = TcpListener::bind(SocketAddr::new(bind, port)).await?;
    tracing::info!(%port, bind = %bind, service = "health-metrics", "listening");
    tokio::spawn(async move {
        loop {
            let (mut sock, peer) = pes_service_gate::net::accept(&listener, "health-metrics").await;
            let Some(permit) = pes_service_gate::net::admit(&limits, peer, "health-metrics") else {
                continue;
            };
            sock.set_nodelay(true).ok();
            let status = status.clone();
            tokio::spawn(async move {
                use pes_service_gate::http::HttpError;
                let response =
                    match pes_service_gate::http::read_request_within(&mut sock, timeout).await {
                        Ok(request) => status.route(&request),
                        Err(HttpError::Incomplete | HttpError::TimedOut) => return,
                        Err(HttpError::TooLarge) => HttpResponse::text(413, "request too large\n"),
                        Err(e) => HttpResponse::text(400, format!("{e}\n")),
                    };
                pes_service_gate::http::write_response(&mut sock, &response, timeout).await;
                drop(permit);
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> Status {
        let online = [(Title::Pes6, Arc::new(AtomicU32::new(3)))]
            .into_iter()
            .collect();
        Status::new(online, ConnectionLimits::unlimited(), None)
    }

    fn get(path: &str) -> HttpRequest {
        HttpRequest {
            method: "GET".into(),
            path: path.into(),
            query: String::new(),
            host: String::new(),
            user_agent: String::new(),
            cookie: String::new(),
            body: String::new(),
            peer: None,
            forwarded_for: None,
            forwarded_chain: Vec::new(),
        }
    }

    #[test]
    fn healthy_and_ready_until_told_otherwise() {
        let status = status();
        assert_eq!(status.route(&get("/healthz")).status, 200);
        assert_eq!(
            status.route(&get("/readyz")).status,
            503,
            "not ready before mark_ready"
        );
        status.mark_ready();
        assert_eq!(status.route(&get("/readyz")).status, 200);
        status.mark_unhealthy();
        assert_eq!(status.route(&get("/healthz")).status, 503);
    }

    #[test]
    fn metrics_names_players_online_by_title() {
        let status = status();
        let body = String::from_utf8(status.route(&get("/metrics")).body).expect("utf8");
        assert!(
            body.contains("pes_players_online{title=\"pes6\"} 3"),
            "{body}"
        );
    }

    #[test]
    fn a_recorded_backup_appears_in_metrics() {
        let status = status();
        status.record_backup(UNIX_EPOCH + Duration::from_secs(1_700_000_000));
        let body = String::from_utf8(status.route(&get("/metrics")).body).expect("utf8");
        assert!(
            body.contains("pes_last_backup_timestamp_seconds 1700000000"),
            "{body}"
        );
    }

    #[test]
    fn an_unknown_path_is_a_plain_404() {
        assert_eq!(status().route(&get("/nope")).status, 404);
    }

    /// A session with an active profile on `title`, for the events below that
    /// carry a bare `ProfileId` and need `World::title_of_profile` to resolve
    /// it - the same lookup `GameCounters::observe` makes.
    fn world_with_a_pes6_player() -> (World, pes_world::ids::ProfileId) {
        use pes_world::command::Command;
        use pes_world::ids::{ConnId, ProfileId, UserId};
        use pes_world::model::{Account, Name, Profile, RelayPolicy};
        let mut world = World::new(std::iter::empty());
        let conn = ConnId(1);
        world.apply(Command::Connected {
            conn,
            title: Title::Pes6,
        });
        world.apply(Command::Authenticated {
            conn,
            account: Account {
                id: UserId(1),
                display_name: Name::new("p1"),
                external_id: None,
                relay: RelayPolicy::Direct,
            },
            profiles: vec![Profile::new(ProfileId(1), UserId(1), Name::new("p1"))],
        });
        world.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(1),
        });
        (world, ProfileId(1))
    }

    #[test]
    fn matches_in_progress_tracks_started_then_completed() {
        let (world, profile) = world_with_a_pes6_player();
        let counters = GameCounters::new();
        counters.observe(
            &world,
            &[Event::MatchStarted {
                match_id: pes_world::ids::MatchId(1),
                room: pes_world::ids::RoomId(1),
                home: profile,
                away: profile,
            }],
        );
        let body = {
            let mut out = String::new();
            counters.write_metrics(&mut out);
            out
        };
        assert!(body.contains("pes_matches_in_progress 1"), "{body}");

        counters.observe(
            &world,
            &[Event::MatchCompleted {
                match_id: pes_world::ids::MatchId(1),
                home: profile,
                away: profile,
                score: (1, 0),
                record: None,
            }],
        );
        let mut body = String::new();
        counters.write_metrics(&mut body);
        assert!(body.contains("pes_matches_in_progress 0"), "{body}");
        assert!(
            body.contains("pes_matches_completed_total{title=\"pes6\"} 1"),
            "{body}"
        );
    }

    #[test]
    fn matches_abandoned_also_leave_progress() {
        let (world, profile) = world_with_a_pes6_player();
        let counters = GameCounters::new();
        counters.observe(
            &world,
            &[Event::MatchStarted {
                match_id: pes_world::ids::MatchId(1),
                room: pes_world::ids::RoomId(1),
                home: profile,
                away: profile,
            }],
        );
        counters.observe(
            &world,
            &[Event::MatchAbandoned {
                match_id: pes_world::ids::MatchId(1),
                room: pes_world::ids::RoomId(1),
                by: profile,
            }],
        );
        let mut body = String::new();
        counters.write_metrics(&mut body);
        assert!(body.contains("pes_matches_in_progress 0"), "{body}");
    }

    #[test]
    fn rooms_open_tracks_created_then_closed() {
        // Neither event carries a title, so a bare World with no session at
        // all is enough - `GameCounters::observe` never looks one up for
        // these.
        let world = World::new(std::iter::empty());
        let counters = GameCounters::new();
        counters.observe(
            &world,
            &[Event::RoomCreated {
                room: pes_world::ids::RoomId(1),
                lobby: pes_world::ids::LobbyId(1),
                by: pes_world::ids::ProfileId(1),
            }],
        );
        let mut body = String::new();
        counters.write_metrics(&mut body);
        assert!(body.contains("pes_rooms_open 1"), "{body}");

        counters.observe(
            &world,
            &[Event::RoomClosed {
                room: pes_world::ids::RoomId(1),
            }],
        );
        let mut body = String::new();
        counters.write_metrics(&mut body);
        assert!(body.contains("pes_rooms_open 0"), "{body}");
    }

    #[test]
    fn logins_accepted_counts_a_player_online_event_by_title() {
        let (world, profile) = world_with_a_pes6_player();
        let counters = GameCounters::new();
        counters.observe(&world, &[Event::PlayerOnline { profile }]);
        let mut body = String::new();
        counters.write_metrics(&mut body);
        assert!(
            body.contains("pes_logins_accepted_total{title=\"pes6\"} 1"),
            "{body}"
        );
    }

    #[test]
    fn an_empty_batch_changes_nothing() {
        let world = World::new(std::iter::empty());
        let counters = GameCounters::new();
        counters.observe(&world, &[]);
        let mut body = String::new();
        counters.write_metrics(&mut body);
        assert!(body.contains("pes_matches_in_progress 0"), "{body}");
        assert!(body.contains("pes_rooms_open 0"), "{body}");
    }

    #[test]
    fn game_counters_metrics_carry_help_and_type_lines() {
        let counters = GameCounters::default();
        let mut body = String::new();
        counters.write_metrics(&mut body);
        for name in [
            "pes_matches_in_progress",
            "pes_matches_completed_total",
            "pes_rooms_open",
            "pes_logins_accepted_total",
        ] {
            assert!(body.contains(&format!("# HELP {name} ")), "{body}");
            assert!(body.contains(&format!("# TYPE {name} ")), "{body}");
        }
    }

    #[test]
    fn status_metrics_includes_the_game_counters() {
        let status = status();
        status.game_counters().observe(
            &World::new(std::iter::empty()),
            &[Event::RoomCreated {
                room: pes_world::ids::RoomId(1),
                lobby: pes_world::ids::LobbyId(1),
                by: pes_world::ids::ProfileId(1),
            }],
        );
        let body = String::from_utf8(status.route(&get("/metrics")).body).expect("utf8");
        assert!(body.contains("pes_rooms_open 1"), "{body}");
    }
}
