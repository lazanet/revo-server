//! What the admin page "Client errors" shows: errors clients report, and
//! matches that ended before they were played.
//!
//! Both are in memory only and lost on restart (**chosen**: this is a tester's
//! evening view, and the durable record of a match is the event log).
//!
//! - [`ClientErrorRing`] is fed by [`ErrorLayer`], a tracing layer that takes
//!   the events era code logs on `pes_era_keyvalue::client_error::TARGET` and
//!   resolves the connection or profile it names to a player through the
//!   online board. The layer sees events as they are logged, so the era crates
//!   need no handle to the server.
//! - [`EarlyEnds`] is fed from the World's durable events
//!   ([`Event::MatchEndedEarly`]), through the same per-turn observer as
//!   `crate::metrics::GameCounters`.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use pes_world::command::Event;
use tracing::field::{Field, Visit};

use crate::web::OnlineBoard;

/// One client-reported error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientError {
    /// Unix seconds, by the server's clock.
    pub at: i64,
    /// The game's title name where the player could be found online,
    /// otherwise empty.
    pub title: String,
    /// The profile name, or empty when no online player matched.
    pub player: String,
    pub account: Option<u32>,
    /// The command the client reported it in.
    pub source: String,
    /// The error code or reason the client gave.
    pub code: String,
    pub detail: String,
}

/// The last N [`ClientError`]s, oldest dropped first.
#[derive(Clone)]
pub struct ClientErrorRing {
    inner: Arc<Mutex<VecDeque<ClientError>>>,
    cap: usize,
    players: Arc<OnceLock<OnlineBoard>>,
}

impl ClientErrorRing {
    pub fn new(cap: usize) -> Self {
        Self {
            inner: Arc::default(),
            cap,
            players: Arc::default(),
        }
    }

    /// Where connections and profiles are resolved to players. Set once the
    /// board exists, which is after logging starts; errors logged before then
    /// are kept without a player.
    pub fn set_players(&self, board: OnlineBoard) {
        let _ = self.players.set(board);
    }

    pub fn push(&self, error: ClientError) {
        if self.cap == 0 {
            return;
        }
        let mut ring = self.inner.lock().expect("no panic holds this lock");
        if ring.len() == self.cap {
            ring.pop_front();
        }
        ring.push_back(error);
    }

    /// Newest first.
    pub fn recent(&self) -> Vec<ClientError> {
        let ring = self.inner.lock().expect("no panic holds this lock");
        ring.iter().rev().cloned().collect()
    }

    /// Flag the World's team mismatches ([`Event::TeamMismatch`]): the team a
    /// match report names for a player is not the one they entered with. A
    /// flag only; nothing is refused.
    pub fn observe_events(&self, events: &[Event]) {
        for event in events {
            if let Event::TeamMismatch {
                profile,
                side,
                chosen,
                reported,
            } = event
            {
                self.record(
                    now(),
                    "MATCH_REPORT",
                    "TEAM_MISMATCH",
                    0,
                    i64::from(profile.get()),
                    &format!("{side:?} entered with team {chosen}, match reports team {reported}"),
                );
            }
        }
    }

    /// Record a report, naming the player from `conn` (or, when that is zero,
    /// `profile`).
    pub fn record(&self, at: i64, source: &str, code: &str, conn: u64, profile: i64, detail: &str) {
        let found = self.players.get().and_then(|board| {
            let board = board.lock().ok()?;
            board
                .iter()
                .find(|p| {
                    if conn != 0 {
                        p.conn.get() == conn
                    } else {
                        profile != 0 && i64::from(p.profile.get()) == profile
                    }
                })
                .map(|p| {
                    (
                        p.title.as_str().to_owned(),
                        p.name.clone(),
                        p.account.map(|a| a.get()),
                    )
                })
        });
        let (title, player, account) = found.unwrap_or_default();
        self.push(ClientError {
            at,
            title,
            player,
            account,
            source: source.to_owned(),
            code: code.to_owned(),
            detail: detail.to_owned(),
        });
    }
}

#[derive(Default)]
struct Fields {
    source: String,
    code: String,
    detail: String,
    conn: u64,
    profile: i64,
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "source" => self.source = value.to_owned(),
            "code" => self.code = value.to_owned(),
            "detail" => self.detail = value.to_owned(),
            _ => {}
        }
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        if field.name() == "conn" {
            self.conn = value;
        }
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        if field.name() == "profile" {
            self.profile = value;
        }
    }
    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}

/// A tracing layer that copies client error reports into a ring.
pub struct ErrorLayer(pub ClientErrorRing);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for ErrorLayer {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        if event.metadata().target() != pes_era_keyvalue::client_error::TARGET {
            return;
        }
        let mut f = Fields::default();
        event.record(&mut f);
        self.0
            .record(now(), &f.source, &f.code, f.conn, f.profile, &f.detail);
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// A match that was set up and not played to a result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlyEnd {
    pub at: i64,
    pub title: String,
    pub home: String,
    pub away: String,
}

#[derive(Default)]
struct EarlyState {
    counts: BTreeMap<String, (u64, u64)>,
    before_kickoff: VecDeque<EarlyEnd>,
    after_kickoff: VecDeque<EarlyEnd>,
}

/// Per-title counts of matches ended early, and the last N of each kind.
#[derive(Clone)]
pub struct EarlyEnds {
    inner: Arc<Mutex<EarlyState>>,
    cap: usize,
}

/// What [`EarlyEnds::snapshot`] returns.
pub struct EarlySnapshot {
    /// Title, ended before kickoff, interrupted after kickoff.
    pub counts: Vec<(String, u64, u64)>,
    /// Newest first.
    pub before_kickoff: Vec<EarlyEnd>,
    pub after_kickoff: Vec<EarlyEnd>,
}

impl EarlyEnds {
    pub fn new(cap: usize) -> Self {
        Self {
            inner: Arc::default(),
            cap,
        }
    }

    pub fn observe(&self, events: &[Event]) {
        for event in events {
            if let Event::MatchEndedEarly {
                title,
                home,
                away,
                kicked_off,
                ..
            } = event
            {
                self.record(
                    now(),
                    EarlyEnd {
                        at: 0,
                        title: title.clone(),
                        home: home.clone(),
                        away: away.clone(),
                    },
                    *kicked_off,
                );
            }
        }
    }

    pub fn record(&self, at: i64, mut end: EarlyEnd, kicked_off: bool) {
        end.at = at;
        let mut s = self.inner.lock().expect("no panic holds this lock");
        let counts = s.counts.entry(end.title.clone()).or_default();
        if kicked_off {
            counts.1 += 1;
        } else {
            counts.0 += 1;
        }
        let list = if kicked_off {
            &mut s.after_kickoff
        } else {
            &mut s.before_kickoff
        };
        if self.cap == 0 {
            return;
        }
        if list.len() == self.cap {
            list.pop_front();
        }
        list.push_back(end);
    }

    pub fn snapshot(&self) -> EarlySnapshot {
        let s = self.inner.lock().expect("no panic holds this lock");
        EarlySnapshot {
            counts: s
                .counts
                .iter()
                .map(|(t, c)| (t.clone(), c.0, c.1))
                .collect(),
            before_kickoff: s.before_kickoff.iter().rev().cloned().collect(),
            after_kickoff: s.after_kickoff.iter().rev().cloned().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(code: &str) -> ClientError {
        ClientError {
            at: 1,
            title: String::new(),
            player: String::new(),
            account: None,
            source: "s".into(),
            code: code.into(),
            detail: String::new(),
        }
    }

    #[test]
    fn the_ring_drops_the_oldest_and_lists_newest_first() {
        let ring = ClientErrorRing::new(2);
        for c in ["a", "b", "c"] {
            ring.push(error(c));
        }
        let codes: Vec<_> = ring.recent().into_iter().map(|e| e.code).collect();
        assert_eq!(codes, ["c", "b"]);
    }

    #[test]
    fn a_team_mismatch_is_flagged_without_a_refusal() {
        let ring = ClientErrorRing::new(5);
        ring.observe_events(&[Event::TeamMismatch {
            profile: pes_world::ids::ProfileId(7),
            side: pes_world::model::Side::Home,
            chosen: 12,
            reported: 30,
        }]);
        let got = ring.recent();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].code, "TEAM_MISMATCH");
        assert!(got[0].detail.contains("12") && got[0].detail.contains("30"));
    }

    #[test]
    fn a_zero_ring_keeps_nothing() {
        let ring = ClientErrorRing::new(0);
        ring.push(error("a"));
        assert!(ring.recent().is_empty());
    }

    #[test]
    fn a_report_is_named_from_the_online_board() {
        let ring = ClientErrorRing::new(5);
        let board: OnlineBoard = Arc::new(Mutex::new(vec![pes_world::world::OnlinePlayer {
            profile: pes_world::ids::ProfileId(77),
            conn: pes_world::ids::ConnId(9),
            account: Some(pes_world::ids::UserId(3)),
            title: pes_proto::Title::Pes2021,
            name: "tester".into(),
            lobby: None,
            room: None,
            playing: false,
            address: None,
        }]));
        ring.set_players(board);
        ring.record(5, "CMD_SEND_LOG", "X", 9, 0, "d");
        ring.record(6, "CMD_SEND_LOG", "Y", 0, 77, "");
        ring.record(7, "CMD_SEND_LOG", "Z", 0, 78, "");
        let got = ring.recent();
        assert_eq!(got[2].player, "tester");
        assert_eq!(got[2].account, Some(3));
        assert_eq!(got[2].title, pes_proto::Title::Pes2021.as_str());
        assert_eq!(got[1].player, "tester");
        assert_eq!(got[0].player, "");
    }

    #[test]
    fn the_layer_takes_only_client_error_events() {
        use tracing_subscriber::prelude::*;
        let ring = ClientErrorRing::new(5);
        let subscriber = tracing_subscriber::registry().with(ErrorLayer(ring.clone()));
        tracing::subscriber::with_default(subscriber, || {
            tracing::warn!("unrelated");
            pes_era_keyvalue::client_error::report(
                "CMD_SEND_ABNORMALEND",
                "SYNC_FAILED",
                4,
                0,
                "why",
            );
        });
        let got = ring.recent();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].code, "SYNC_FAILED");
        assert_eq!(got[0].source, "CMD_SEND_ABNORMALEND");
        assert_eq!(got[0].detail, "why");
    }

    #[test]
    fn a_lost_peer_link_is_logged_by_its_reason_and_counted_with_the_unplayed_matches() {
        use tracing_subscriber::prelude::*;
        let ring = ClientErrorRing::new(5);
        let ends = EarlyEnds::new(5);
        let subscriber = tracing_subscriber::registry().with(ErrorLayer(ring.clone()));
        tracing::subscriber::with_default(subscriber, || {
            let mut request = pes_proto::kv::KvMessage::new();
            request
                .set_text(pes_era_keyvalue::envelope::MSG, "CMD_SEND_ABNORMALEND")
                .set_text("reason", "DISCONN_P2P");
            pes_era_keyvalue::client_error::note_request(4, &request);
        });
        // The World then ends the unplayed match; it lands in the count of
        // matches ended before kickoff, not in the interrupted ones.
        ends.observe(&[early("pes2021", "a", false)]);
        assert_eq!(ring.recent()[0].code, "DISCONN_P2P");
        assert_eq!(ends.snapshot().counts, [("pes2021".to_string(), 1, 0)]);
    }

    fn early(title: &str, home: &str, kicked_off: bool) -> Event {
        Event::MatchEndedEarly {
            room: pes_world::ids::RoomId(1),
            title: title.into(),
            home: home.into(),
            away: "b".into(),
            kicked_off,
        }
    }

    #[test]
    fn early_ends_count_per_title_and_keep_the_last_of_each_kind() {
        let ends = EarlyEnds::new(2);
        ends.observe(&[
            early("pes6", "a1", false),
            early("pes6", "a2", false),
            early("pes6", "a3", false),
            early("pes6", "k1", true),
            early("pes2021", "z", false),
        ]);
        let s = ends.snapshot();
        assert_eq!(
            s.counts,
            [("pes2021".to_string(), 1, 0), ("pes6".to_string(), 3, 1)]
        );
        let before: Vec<_> = s.before_kickoff.iter().map(|e| e.home.as_str()).collect();
        assert_eq!(before, ["z", "a3"]);
        assert_eq!(s.after_kickoff.len(), 1);
    }
}
