//! Competition-league entry, for the titles whose clients have it.
//!
//! PES 2013 and PES 2017 both send `CMD_JOIN_COMPLG` from their competition
//! entry screens and arm `CMD_REQWATCH_COMPLG_PLAYERNUM` while waiting for a
//! competition to start. PES 2021 has neither (no `COMPLG` name in
//! `corpus/pes2021/reference/command-schema.txt`).
//!
//! The replies, and the evidence for each field:
//!
//! - `CMD_JOIN_COMPLG` reads `result` and `is_select_team`. For PES 2013 both are
//!   observed (parser `0x5b5700`, `docs/pes2013-live-commands.md` section 3): the
//!   flag is `YES`/`NO` text and is required on every reply, errors included, or
//!   the reply is dropped and the request never completes. PES 2017 reads the
//!   same two names (observed, `corpus/pes2017/reference/command-schema.txt`);
//!   that it reads them the same way is inferred from the shared vocabulary.
//! - `CMD_REQWATCH_COMPLG_PLAYERNUM` reads `result` and `player_num`, an int32
//!   for PES 2013 (observed) and a number for PES 2017 (the schema names it;
//!   the type is inferred). The request carries no competition, so the
//!   competition is the one the requester entered.
//! - `CMD_LEAVE_COMPLG` reads `result` alone (observed for PES 2013, and in PES
//!   2017's schema).
//!
//! # PES 2017's competition menus with no competition
//!
//! PES 2017 reaches the same vocabulary from its `Online/Compe` flow and from
//! myClub (`CommandObjectCmdGetComplgMyentryCompeIdForMyClub`), and every one
//! of its competition reads is answered here with what is true when no
//! competition exists. READ from PES 2017's command objects (reply slot 9 of
//! each `CommandObjectCmd*Complg*` vtable; the decoders are generated map
//! readers that keep defaults for absent keys and check nothing):
//!
//! - `CMD_GET_COMPLG_LIST` (`0x353cbde`) walks `compe_list` and leaves on the
//!   flow's `nodata` exit when `compe_num` is 0, `proceed` otherwise; its
//!   error slot (`0x353d425`) leaves on `return`.
//! - `CMD_GET_COMPLG_MYENTRY_COMPEID` (`0x355452f`, and `0x3515163` and
//!   `0x3515311` for the myClub and manager variants) stores `compe_id` as the
//!   player's current competition and proceeds; 0 is none. It is the
//!   competition [`CompetitionEntries`] holds for the player, so an entry made
//!   here is reported back.
//! - `CMD_JOIN_COMPLG_MODE` (`0x3541fe5`) proceeds on any reply that is not an
//!   error and reads nothing; the catalog's acknowledgement is its answer.
//! - The rankings, the qualifying table, the player's own results and the
//!   match list are empty: `rank_num`, `rank_count`, `rank_list_num`,
//!   `match_result_num` and `list_num` 0.
//!
//! SEAM: a competition's own reads (`CMD_GET_COMPLG_INFO`, `_TEAM_DATA`,
//! `_TOURNAMENT`, `_PLAYOFF_MATCH_NTL`, `_PLAYOFF_RESULTS`,
//! `_COMMENDATION_DATA`) are reached only from a listed competition or an
//! entry, so here they are answered with `result` alone. PES 2013 runs its
//! competition league from the World (`crate::pes2013_compe`); PES 2017's
//! field names are the same in its schema, and wiring that module for it,
//! with this title's myClub variants, is what would fill them.
//!
//! **Seam, filled for PES 2017.** The operator's `[[competitions]]` define the
//! cups PES 2017 lists (`crate::pes2013_compe::configure`); the World plays
//! them as it plays PES 2013's, and `crate::pes2013_compe` is ahead of this
//! handler in PES 2017's chain, so this one answers only what that does not
//! (a deployment with no World). With none defined the list is empty, as
//! before. The reply shapes for PES 2017 are PES 2013's, INFERRED from the
//! shared field names until a retail run reads them.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use pes_proto::{KvMessage, Title};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::service::{ContextHandler, Fidelity};

pub const JOIN: &str = "CMD_JOIN_COMPLG";
pub const PLAYER_NUM: &str = "CMD_REQWATCH_COMPLG_PLAYERNUM";
pub const LEAVE: &str = "CMD_LEAVE_COMPLG";
pub const LIST: &str = "CMD_GET_COMPLG_LIST";
pub const MY_ENTRY: &str = "CMD_GET_COMPLG_MYENTRY_COMPEID";
pub const TEAM_RANKING: &str = "CMD_GET_COMPLG_TEAMRANKING";
pub const GOAL_RANKING: &str = "CMD_GET_COMPLG_GOALRANKING";
pub const ASSIST_RANKING: &str = "CMD_GET_COMPLG_ASSISTRANKING";
pub const PRE_RESULTS: &str = "CMD_GET_COMPLG_PRE_RESULTS";
pub const MY_RESULTS: &str = "CMD_GET_COMPLG_MYRESULTS";
pub const MATCH_LIST: &str = "CMD_REQWATCHL_COMPLG_MATCHLIST";

/// A competition's own reads, answered with `result` alone. See the module's
/// seam.
pub const PES2017_UNWIRED: &[&str] = &[
    "CMD_GET_COMPLG_INFO",
    "CMD_GET_COMPLG_TEAM_DATA",
    "CMD_GET_COMPLG_TOURNAMENT",
    "CMD_GET_COMPLG_PLAYOFF_MATCH_NTL",
    "CMD_GET_COMPLG_PLAYOFF_RESULTS",
    "CMD_GET_COMPLG_COMMENDATION_DATA",
];

/// What this module answers for PES 2017. PES 2013 answers the first two from
/// `crate::pes2013_player` with the same replies, and leaves `CMD_LEAVE_COMPLG`
/// to the catalog.
pub const PES2017_COMMANDS: &[&str] = &[
    JOIN,
    PLAYER_NUM,
    LEAVE,
    LIST,
    MY_ENTRY,
    TEAM_RANKING,
    GOAL_RANKING,
    ASSIST_RANKING,
    PRE_RESULTS,
    MY_RESULTS,
    MATCH_LIST,
    "CMD_GET_COMPLG_INFO",
    "CMD_GET_COMPLG_TEAM_DATA",
    "CMD_GET_COMPLG_TOURNAMENT",
    "CMD_GET_COMPLG_PLAYOFF_MATCH_NTL",
    "CMD_GET_COMPLG_PLAYOFF_RESULTS",
    "CMD_GET_COMPLG_COMMENDATION_DATA",
];

/// The most entries one deployment keeps. **Chosen**: one per player who has
/// ever entered, so a bound only matters against a client inventing ids.
pub const MAX_ENTRIES: usize = 10_000;

/// The refusal the client's own error table has for a full competition
/// (observed in PES 2017's table for `CMD_JOIN_COMPLG`).
pub const ERR_COMPE_FULL: &str = "ERR_COMPE_FULL";

/// Mark a `CMD_JOIN_COMPLG` reply with the flag every reply must carry.
/// `YES` sends the client on to choose its team for the competition.
pub fn write_join(reply: &mut KvMessage, select_team: bool) {
    reply.set_text("is_select_team", if select_team { "YES" } else { "NO" });
}

/// Mark a `CMD_REQWATCH_COMPLG_PLAYERNUM` reply with the count.
pub fn write_player_num(reply: &mut KvMessage, players: usize) {
    reply.set_num("player_num", players as i64);
}

/// Who has entered which competition, shared by every connection.
///
/// One entry per player: a client enters one competition at a time, which is
/// why `CMD_REQWATCH_COMPLG_PLAYERNUM` does not need to name it.
#[derive(Debug, Clone, Default)]
pub struct CompetitionEntries(Arc<Mutex<BTreeMap<i64, i64>>>);

impl PartialEq for CompetitionEntries {
    /// Two handles are the same registry; the contents are not compared.
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for CompetitionEntries {}

impl CompetitionEntries {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<i64, i64>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Enter `player` in `competition`, leaving any other. False when the
    /// registry is full and the player was not already in it.
    pub fn enter(&self, player: i64, competition: i64) -> bool {
        let mut entries = self.lock();
        if entries.len() >= MAX_ENTRIES && !entries.contains_key(&player) {
            return false;
        }
        entries.insert(player, competition);
        true
    }

    /// Withdraw `player`. True when there was an entry to withdraw.
    pub fn leave(&self, player: i64) -> bool {
        self.lock().remove(&player).is_some()
    }

    /// The competition `player` has entered.
    pub fn entered(&self, player: i64) -> Option<i64> {
        self.lock().get(&player).copied()
    }

    /// How many players have entered `competition`.
    pub fn players(&self, competition: i64) -> usize {
        self.lock().values().filter(|c| **c == competition).count()
    }
}

/// Competition entry for the 2017/2021 chain. Answers only for a title whose
/// client has the commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompetitionEntry {
    title: Title,
    entries: CompetitionEntries,
    identity: Option<crate::account::ConnectionIdentity>,
}

impl CompetitionEntry {
    pub fn new(title: Title, entries: CompetitionEntries) -> Self {
        Self {
            title,
            entries,
            identity: None,
        }
    }

    /// Enter the connection's own player, the one its login was admitted
    /// under. Without it the request's `pid` is trusted, which only a bare
    /// handler in a test gets; [`crate::pes2021::profile`] always wires it.
    pub fn with_identity(mut self, identity: crate::account::ConnectionIdentity) -> Self {
        self.identity = Some(identity);
        self
    }

    fn known(&self) -> &'static [&'static str] {
        match self.title {
            Title::Pes2014 | Title::Pes2017 | Title::Pes2018 | Title::Pes2019 => PES2017_COMMANDS,
            _ => &[],
        }
    }

    fn player(&self, request: &KvMessage) -> Option<i64> {
        match &self.identity {
            Some(identity) => identity.pid(),
            None => request.num("pid"),
        }
    }
}

impl ContextHandler for CompetitionEntry {
    fn context(&self) -> Context {
        Context::Menu
    }

    /// None of its own: this sits in a chain whose first half names the
    /// contexts.
    fn serves(&self, _context: Context) -> bool {
        false
    }

    fn commands(&self) -> &'static [&'static str] {
        self.known()
    }

    /// Partial: entry is real, but no competition exists to enter and the
    /// count is not pushed when it changes. See the module's seam.
    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        self.known().contains(&command).then_some(Fidelity::Partial)
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !self.known().contains(&command) {
            return None;
        }
        let player = self.player(request);
        let reply = match command {
            JOIN => {
                let competition = request.num("compe_id").unwrap_or_default();
                let entered = player.is_some_and(|p| self.entries.enter(p, competition));
                let code = if entered {
                    ResultCode::NoErr
                } else {
                    ResultCode::Refused
                };
                let mut reply = envelope::reply_to(request, code);
                if player.is_some() && !entered {
                    reply.set_text(envelope::RESULT, ERR_COMPE_FULL);
                }
                write_join(&mut reply, entered);
                reply
            }
            PLAYER_NUM => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                let count = player
                    .and_then(|p| self.entries.entered(p))
                    .map(|c| self.entries.players(c))
                    .unwrap_or(0);
                write_player_num(&mut reply, count);
                reply
            }
            LEAVE => {
                if let Some(p) = player {
                    self.entries.leave(p);
                }
                envelope::reply_to(request, ResultCode::NoErr)
            }
            LIST => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                // Echoed: PES 2013's parser requires both to match the request
                // (`crate::pes2013_compe`), and PES 2017's reads them back.
                for key in ["compe_list_kind", "compe_kind"] {
                    if let Some(v) = request.text(key) {
                        reply.set_text(key, v);
                    }
                }
                reply.set_num("compe_num", 0);
                reply.set_list("compe_list", Vec::new());
                reply
            }
            MY_ENTRY => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                reply.set_num(
                    "compe_id",
                    player.and_then(|p| self.entries.entered(p)).unwrap_or(0),
                );
                reply
            }
            TEAM_RANKING => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                reply.set_num("rank_list_num", 0);
                reply.set_list("rank_list", Vec::new());
                reply
            }
            GOAL_RANKING | ASSIST_RANKING | PRE_RESULTS => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                reply.set_num("rank_count", 0);
                reply.set_num("start_rank", request.num("start_rank").unwrap_or(0));
                reply.set_num("rank_num", 0);
                reply.set_list("rank_list", Vec::new());
                reply
            }
            MY_RESULTS => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                reply.set_num("match_result_num", 0);
                reply.set_list("match_result_list", Vec::new());
                reply
            }
            // PES 2017's list merge (`crate::pes2021_rooms::list_for`): an
            // `ADD` of nothing leaves the client's list as it was, empty.
            MATCH_LIST => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                reply.set_text("list_type", "ADD");
                reply.set_num("list_num", 0);
                reply.set_list("list_data", Vec::new());
                reply
            }
            other if PES2017_UNWIRED.contains(&other) => {
                envelope::reply_to(request, ResultCode::NoErr)
            }
            _ => return None,
        };
        Some(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str, pid: i64) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, 3)
            .set_num("pid", pid);
        m
    }

    fn join(handler: &CompetitionEntry, pid: i64, competition: i64) -> KvMessage {
        let mut r = request(JOIN, pid);
        r.set_num("compe_id", competition)
            .set_text("is_entry", "YES");
        handler.answer(&r).expect("answered")
    }

    #[test]
    fn the_count_is_of_players_in_the_same_competition() {
        let entries = CompetitionEntries::default();
        let h = CompetitionEntry::new(Title::Pes2017, entries.clone());
        assert_eq!(join(&h, 1, 7).text("is_select_team"), Some("YES"));
        join(&h, 2, 7);
        join(&h, 3, 8);
        let count = h.answer(&request(PLAYER_NUM, 1)).unwrap();
        assert_eq!(count.text(envelope::RESULT), Some("NOERR"));
        assert_eq!(count.num("player_num"), Some(2));
        h.answer(&request(LEAVE, 2));
        assert_eq!(
            h.answer(&request(PLAYER_NUM, 1)).unwrap().num("player_num"),
            Some(1)
        );
        assert_eq!(
            h.answer(&request(PLAYER_NUM, 2)).unwrap().num("player_num"),
            Some(0)
        );
    }

    #[test]
    fn entering_another_competition_leaves_the_first() {
        let entries = CompetitionEntries::default();
        let h = CompetitionEntry::new(Title::Pes2017, entries.clone());
        join(&h, 1, 7);
        join(&h, 1, 8);
        assert_eq!(entries.players(7), 0);
        assert_eq!(entries.entered(1), Some(8));
    }

    #[test]
    fn a_refusal_still_carries_the_flag() {
        let entries = CompetitionEntries::default();
        for p in 0..MAX_ENTRIES as i64 {
            entries.enter(p, 1);
        }
        let h = CompetitionEntry::new(Title::Pes2017, entries);
        let refused = join(&h, -1, 1);
        assert_eq!(refused.text(envelope::RESULT), Some(ERR_COMPE_FULL));
        assert_eq!(refused.text("is_select_team"), Some("NO"));
    }

    /// With no competition, the list sends the client to its `nodata` exit
    /// and the player's entry is the one it made.
    #[test]
    fn pes2017_reads_are_answered_empty() {
        let entries = CompetitionEntries::default();
        let h = CompetitionEntry::new(Title::Pes2017, entries.clone());
        let mut list = request(LIST, 1);
        list.set_text("compe_list_kind", "NOW_PLAY")
            .set_text("compe_kind", "ALL");
        let reply = h.answer(&list).unwrap();
        assert_eq!(reply.num("compe_num"), Some(0));
        assert_eq!(reply.text("compe_list_kind"), Some("NOW_PLAY"));
        assert_eq!(
            h.answer(&request(MY_ENTRY, 4)).unwrap().num("compe_id"),
            Some(0)
        );
        join(&h, 4, 9);
        assert_eq!(
            h.answer(&request(MY_ENTRY, 4)).unwrap().num("compe_id"),
            Some(9)
        );
        for command in [
            TEAM_RANKING,
            GOAL_RANKING,
            PRE_RESULTS,
            MY_RESULTS,
            MATCH_LIST,
            "CMD_GET_COMPLG_INFO",
        ] {
            let reply = h.answer(&request(command, 4)).expect(command);
            assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{command}");
        }
    }

    #[test]
    fn a_title_without_competitions_is_not_answered() {
        let h = CompetitionEntry::new(Title::Pes2021, CompetitionEntries::default());
        assert!(h.answer(&request(JOIN, 1)).is_none());
    }
}
