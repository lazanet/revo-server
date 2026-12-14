//! PES 2013's competition league (COMPLG): the competitions this server
//! offers, entry, the team, the waiting room's player count, the qualifying
//! round and its table, and each playoff round's pairing, played in the World
//! (`pes_world::world::competitions`).
//!
//! # The two stages, as the client sees them
//!
//! READ from the dump unless marked, and OBSERVED on two retail clients where
//! marked:
//!
//! - A competition's `status` is one of table 0x13 (`0x168e6ec`): `NOCREATE`,
//!   `CREATED`, `PERMITSTART`, `ENTRY`, `STARTED`, `ENTRY_CLOSED`,
//!   `MATCH_CLOSED`, `FINISHED`, `CANSELED`, `END`, `CLEARED`, `DELETED`
//!   (0..11). The list and details parsers store it at `+0x8c` of the
//!   competition record. OBSERVED: `ENTRY` shows the cup menu as "Qualifying
//!   Round" with "To Next Match"; `STARTED` with no qualifying result showed
//!   "Eliminated in the Qualifying Round". Which code turns the status into
//!   that text was not found.
//! - "To Next Match" is a quick-match search with `type="COMPE"` (OBSERVED),
//!   so a qualifying match is made and played as any quick match, and its
//!   result reaches the World as any room result.
//! - The qualifying table is `CMD_GET_COMPLG_PRE_RESULTS` (builder `0x5b9620`:
//!   `compe_id`, `start_rank`, `get_count`, `get_pid`, `get_cl_pid`; parser
//!   `0x5b9730`). The cup home scene (vtable `0x1437330`, `0x674f50`) asks
//!   every 30 s for its own line (`get_count=1`, `get_pid` its own) and shows
//!   that line's `rank` only when its `pid` is the player's (`0x61f6f0`,
//!   `0x6f8750`). The "Qualifying Round data" scene (`0x673000`) pages through
//!   the table by `start_rank` and `get_count`, needs `rank_num` above 0, and
//!   pages to `rank_count` (`0x6731d0`). See [`pre_results`].
//! - Qualifying ends for a player with `CMD_WATCH_COMPLG_END` (`0x5b6df0`):
//!   `end_kind` `SECOND_ROUND_EXIT` (index 0) sets the stage to 2,
//!   `FINAL_ADVANCEMENT` (1) to 3 with the advanced flag `+0x70e`, and
//!   `END_PLAYOFF` (2) to 5. The scene that follows (`0x671d80`) asks for the
//!   player's own `PRE_RESULTS` line and `CMD_GET_COMPLG_MYRESULTS`, then
//!   shows the advancement scene (`0x671c40`) only when `+0x70e` is set
//!   (`0x5b14b0`). The client's own words for the two stages are the second
//!   round and the tournament (`prize_second_round_list` of 8 and
//!   `prize_tournament_list` of 5 in the details, the latter matching table
//!   0x17's `VICTORY`..`FINAL_ADVANCEMENT`).
//! - The playoff start, READ 2026-10-01 (scene graph of the cup flow,
//!   child handler `0x618950`, per-state handlers `0x616d10`, `0x616f50`,
//!   `0x617010`):
//!   - The waiting scene (`0x679f80`, update `0x67a160`) first runs the
//!     advancement scene (`0x69e600`, update `0x69e4f0`), which sends
//!     `CMD_GET_COMPLG_PLAYOFF_PLAY_OK` once (builder `0x5b8170`:
//!     `has_guestplayer="NO"`, a literal)
//!     and moves on as soon as any reply arrives (poll `0x5b1c90` reads
//!     nothing). It then waits for `is_match_start` (`+0x4bd0`, stored by the
//!     `MATCH_START` push, never cleared by the scene) and leaves for the
//!     match scene.
//!   - The cup menu (`0x679370`, vtable `0x1437d28`) does the same from its
//!     own check (`0x69f550`: `is_match_start` leaves for the match scene,
//!     stage 5 for the end). Its background task (`0x620990`) sends
//!     `CMD_GET_COMPLG_INFO` and `CMD_REQWATCH_COMPLG_PLAYERNUM` each time the
//!     menu is created.
//!   - The match scene (`0x679880`, update `0x679c40`) sends
//!     `CMD_GET_COMPLG_TOURNAMENT`, then `CMD_GET_COMPLG_PLAYOFF_MATCH_NTL`,
//!     shows the round's bracket and, when the bracket closes, looks for its
//!     own pid in the table (state 7). Found with an opponent: on to the
//!     match connection scene (`0x67b660`, update `0x67b720`), which reads
//!     the same table for both sides' teams and addresses. Found with no
//!     opponent: back to the waiting scene. Not found, or no valid table:
//!     back to the cup menu, which goes straight back to the match scene
//!     while `is_match_start` holds. That is a loop of `TOURNAMENT`, `INFO`,
//!     `PLAYOFF_MATCH_NTL` and `PLAYERNUM` about once a second with nothing
//!     on screen to say why, and it is what a `PLAYOFF_MATCH_NTL` reply the
//!     parser rejects produces (OBSERVED on two clients before
//!     `match_count` was moved to the top level).
//!
//! # What the client reads
//!
//! Every field below is read by the client at the address given, from the
//! dump the rest of this crate was read from (`docs/pes2013-live-commands.md`,
//! competition section, and the parsers named here, read again for this
//! module). OBSERVED unless marked. The flow the client drives is
//! `CMD_GET_COMPLG_KIND_LIST` and `CMD_GET_COMPLG_LIST` (menus), then
//! `CMD_GET_COMPLG_INFO`, `CMD_JOIN_COMPLG`, `CMD_GET_COMPLG_TEAM_DATA` (entry
//! scene `0x60f790`), `CMD_SET_COMPLG_TEAM` (team scene `0x6769b0`),
//! `CMD_REQWATCH_COMPLG_PLAYERNUM` and the pushes (waiting scene `0x61b0d0`),
//! then `CMD_GET_COMPLG_TOURNAMENT` and `CMD_GET_COMPLG_PLAYOFF_MATCH_NTL`
//! (match scene `0x679c40`), which pairs the two players.
//!
//! - `CMD_GET_COMPLG_KIND_LIST` (`0x5bc680`): `compe_kind_num` (i32) and
//!   `compe_kind_list=[{compe_kind, compe_name}]`, `banner_file_name`
//!   optional; `compe_kind` must be one of the client's competition kinds
//!   (enumeration table 0xf).
//! - `CMD_GET_COMPLG_LIST` (`0x5b31e0`): `compe_num` (i32, at most 20),
//!   `compe_list_kind` equal to the request's (table 0x10), and for `OLD_ALL`
//!   also `compe_kind` equal to the request's; then `compe_list`, each entry
//!   the competition record [`list_entry`] builds.
//! - `CMD_GET_COMPLG_INFO` (`0x5b3fc0`): `compe_data`, the same record with
//!   more, and `compe_id` equal to the one asked for. See [`info`].
//! - `CMD_JOIN_COMPLG` (`0x5b5700`): `result`, and `is_select_team` (`NO`/`YES`, `YES` = the team is already chosen)
//!   on every reply, errors included, or the client drops it.
//! - `CMD_GET_COMPLG_TEAM_DATA` (`0x5ba990`): `pid`, `team_id` (u16),
//!   `member_num`, `name`, `team_name`, and `member=[...]` in the shape
//!   `CMD_SET_COMPLG_TEAM` sends it, which is why the members are kept as sent.
//! - `CMD_REQWATCH_COMPLG_PLAYERNUM` (`0x5b6bc0`): `result`, `player_num` (i32),
//!   and pushes of the same under the watch.
//! - `CMD_GET_COMPLG_TOURNAMENT` (`0x5bf5f0`): `trophy` (table 0x17),
//!   `match_count` (`MATCH_1`..`MATCH_4`), `player_list_num` (at most 16),
//!   `player_list` (`0x5bb6b0`, every field required: `name`, `pid`, `team_id`,
//!   `is_restricted`, `rating`, `skill_level` from table 0x61, `last_result`,
//!   `npid`, `nickname_id`, `team_name`), and `game_result_1`..`game_result_4`
//!   of exactly 8, 4, 2 and 1 ties (`0x5bbc70`: `is_end`, `home_pid`,
//!   `away_pid`, `win_pid`, and `home_score`/`away_score` records of
//!   `score_1st`, `score_2nd`, `score_ex1st`, `score_ex2nd`, `score_pk` read at
//!   `0x5c2e70`). A list is required up to the round `match_count` names.
//! - `CMD_GET_COMPLG_PLAYOFF_MATCH_NTL` (`0x5c0520`): `match_table_num`
//!   (at most 8), `match_count` at the top level (table 0x11, stored at
//!   `+0x256a8`; `MATCH_4` marks the final), and `match_table=[{home, away}]`,
//!   each side (`0x5bc050`) with `name`, `pid`, `team_id`, `team_name` and
//!   the three NTL addresses and `ntl_nat_type` (`ml_team_type` is read
//!   without a check, `xsession_info` by a stub that always succeeds). Any
//!   failure clears the table (`0x5b0ab0`). The match scene (`0x679c40`
//!   state 7) finds its own pid as home or away and takes the other side as
//!   its peer.
//! - Pushes, registered by the waiting scene: `CMD_WATCH_COMPLG_MATCH_START`
//!   (`is_match_start`, `0x5b73b0`), `CMD_WATCH_COMPLG_MATCH_START_TIME`
//!   (`is_waiting_time`, and `match_start_time` only when that is `TRUE`,
//!   `0x5b7990`), `CMD_WATCH_COMPLG_END_MATCH` (`end_kind` from table 0x18,
//!   `is_pk`, `is_draw`, `win_pid`, all required, `0x5b7d30`) and
//!   `CMD_WATCH_COMPLG_END` (`end_kind` from table 0x14, `0x5b6df0`), where
//!   `END_PLAYOFF` takes the player out of the waiting scene.
//!
//! # What is chosen
//!
//! - The competitions offered ([`OFFERS`]): one kind, `KONAMI_CHAMPIONSHIP`
//!   (the kind the client itself names in a `NOW_PLAY` list request), in four
//!   sizes. Names, dates, category and limits are this server's.
//! - The bracket view holds sixteen places in four rounds. A smaller
//!   competition is drawn in its last rounds: a four-player cup plays
//!   `MATCH_3` and `MATCH_4`, and the rounds before are byes, one entrant per
//!   tie. That the client draws byes this way is INFERRED.
//! - A round starts with `MATCH_START_TIME` saying there is no wait, then
//!   `MATCH_START`. INFERRED from the waiting scene's order of registration.
//!   Because a winner may still be on its result screen when the next round
//!   starts, the start is told again whenever that player asks for the count
//!   or the start time (see `Command::ResumeCompetition`).
//! - A knocked-out player and the champion are sent `END` with
//!   `END_PLAYOFF`.
//! - Qualifying length, points and how many go through are the World's
//!   (`pes_world::competition`): three matches, 3 for a win and 1 for a
//!   draw, the top half of the field to the playoff.
//! - `status` is `ENTRY` through qualifying and `STARTED` once the playoff is
//!   drawn.
//!
//! The player's own results, the playoff's, the champion, the teams chosen,
//! the round's matches, the titleholders and the scorer tables are
//! `crate::pes2013_compe_views`, answered through this handler.

use std::time::{SystemTime, UNIX_EPOCH};

use pes_proto::KvMessage;
use pes_runtime::parked::{Correlation, Parked, UNCORRELATED};
use pes_world::command::Message;
use pes_world::competition::{
    CompetitionAnswer, CompetitionOp, CompetitionPairing, CompetitionQuery, CompetitionRecord,
    CompetitionRefusal, CompetitionTeam, CompetitionUpdate, QualifyingRow, Standing, Tie,
};
use pes_world::model::PERIODS;
use pes_world::{Command, ConnId, ProfileId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::pes2013_compe_views as views;
use crate::service::{ContextHandler, Fidelity};

pub const JOIN: &str = "CMD_JOIN_COMPLG";
pub const LEAVE: &str = "CMD_LEAVE_COMPLG";
pub const SET_TEAM: &str = "CMD_SET_COMPLG_TEAM";
pub const PLAYER_NUM: &str = "CMD_REQWATCH_COMPLG_PLAYERNUM";
pub const KIND_LIST: &str = "CMD_GET_COMPLG_KIND_LIST";
pub const LIST: &str = "CMD_GET_COMPLG_LIST";
pub const INFO: &str = "CMD_GET_COMPLG_INFO";
pub const TEAM_DATA: &str = "CMD_GET_COMPLG_TEAM_DATA";
pub const MY_ENTRY: &str = "CMD_GET_COMPLG_MYENTRY_COMPEID";
pub const TOURNAMENT: &str = "CMD_GET_COMPLG_TOURNAMENT";
pub const PLAYOFF_MATCH: &str = "CMD_GET_COMPLG_PLAYOFF_MATCH_NTL";
/// PES 2011 and PES 2012 name the round's pairing without `_NTL`: they
/// predate Konami's NTL library and carry each player's external and
/// internal address pair instead of its three NTL addresses. See
/// [`legacy_playoff_match`].
pub const PLAYOFF_MATCH_LEGACY: &str = "CMD_GET_COMPLG_PLAYOFF_MATCH";
/// The competition commands PES 2011 and PES 2012 send that PES 2013 does
/// not, served here with their own records.
pub const LEGACY_COMMANDS: &[&str] = &[PLAYOFF_MATCH_LEGACY];
pub const START_TIME: &str = "CMD_GET_COMPLG_MATCH_START_TIME";
pub const PRE_RESULTS: &str = "CMD_GET_COMPLG_PRE_RESULTS";
pub const WATCH_START: &str = "CMD_WATCH_COMPLG_MATCH_START";
pub const WATCH_START_TIME: &str = "CMD_WATCH_COMPLG_MATCH_START_TIME";
pub const WATCH_END_MATCH: &str = "CMD_WATCH_COMPLG_END_MATCH";
pub const WATCH_END: &str = "CMD_WATCH_COMPLG_END";

pub const COMMANDS: &[&str] = &[
    JOIN,
    LEAVE,
    SET_TEAM,
    PLAYER_NUM,
    KIND_LIST,
    LIST,
    INFO,
    TEAM_DATA,
    MY_ENTRY,
    TOURNAMENT,
    PLAYOFF_MATCH,
    START_TIME,
    PRE_RESULTS,
    // The other views, `crate::pes2013_compe_views`.
    views::TEAMRANKING,
    views::COMMENDATION,
    views::PLAYOFF_RESULTS,
    views::MYRESULTS,
    views::MATCHLIST,
    views::TITLEHOLDER,
    views::GOALRANKING,
    views::ASSISTRANKING,
];

/// A competition this server offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    pub compe: u32,
    pub name: &'static str,
    pub capacity: u8,
    /// Entries open and the competition ends, Unix seconds, for a
    /// competition the operator defined. `None` is the rolling window of
    /// [`entry_window`].
    pub window: Option<(i64, i64)>,
}

/// CHOSEN: one of each size a bracket comes out even at, the smallest first
/// so two players can play one.
pub const OFFERS: &[Offer] = &[
    Offer {
        compe: 1,
        name: "Two-Player Cup",
        capacity: 2,
        window: None,
    },
    Offer {
        compe: 2,
        name: "Four-Player Cup",
        capacity: 4,
        window: None,
    },
    Offer {
        compe: 3,
        name: "Eight-Player Cup",
        capacity: 8,
        window: None,
    },
    Offer {
        compe: 4,
        name: "Sixteen-Player Cup",
        capacity: 16,
        window: None,
    },
];

/// The one competition kind offered. OBSERVED as a kind the client names
/// (builder `0x5b2f60`); CHOSEN as the only one.
pub const KIND: &str = "KONAMI_CHAMPIONSHIP";
const KIND_NAME: &str = "Online Cups";

/// The rounds the client's bracket holds (`MATCH_1`..`MATCH_4`).
const BRACKET_ROUNDS: u8 = 4;

/// Skill levels the client knows (table 0x61), each allowed to enter.
const SKILL_LEVELS: usize = 6;

static CONFIGURED: std::sync::RwLock<Vec<Offer>> = std::sync::RwLock::new(Vec::new());

/// The competitions an operator defined (`[[competitions]]`), which PES 2017
/// offers in place of [`OFFERS`]. Set once at start-up. CHOSEN: Konami
/// scheduled its own; nothing about one is a fact of the game.
pub fn configure(offers: Vec<Offer>) {
    if let Ok(mut w) = CONFIGURED.write() {
        *w = offers;
    }
}

fn configured() -> Vec<Offer> {
    CONFIGURED.read().map(|r| r.clone()).unwrap_or_default()
}

/// The operator's own competitions, open or not.
pub fn configured_offers() -> Vec<Offer> {
    configured()
}

pub fn offer(compe: u32) -> Option<Offer> {
    OFFERS
        .iter()
        .copied()
        .chain(configured())
        .find(|o| o.compe == compe)
}

fn named(command: &str, result: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, result);
    m
}

fn truth(b: bool) -> &'static str {
    if b {
        "TRUE"
    } else {
        "FALSE"
    }
}

fn yes(b: bool) -> &'static str {
    if b {
        "YES"
    } else {
        "NO"
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The record `CMD_GET_COMPLG_LIST` lists and `CMD_GET_COMPLG_INFO` extends,
/// every field its table (`0x5b31e0`) requires.
///
/// CHOSEN values: entries open from a day ago for thirty days, which is a
/// window the client shows and nothing here enforces (the cup menu's
/// "Qualifying Round" line shows `match_start_time` to `compe_end_time`,
/// read at `0x61f6f0` and `0x6f8f30`, and a time past `match_end_time` makes
/// the match scene refuse, `0x5b1450`); `status` is `ENTRY` while places are
/// taken and qualifying is played and `STARTED` once the playoff is drawn
/// (table 0x13, see the module documentation); category `BRONZE`; the entry limit is by
/// skill level with every level allowed. `compe_name` and `dlcver` must not be
/// empty (`0x5b39a7`, `0x5b39db`); `dlcver` is `0`, the lowest version, as the
/// client's comparison of it was not read.
pub fn list_entry(offer: Offer, standing: Standing, at: i64) -> KvMessage {
    let (opened, closes) = offer.window.unwrap_or_else(|| entry_window(at));
    let mut r = KvMessage::new();
    r.set_text("compe_kind", KIND);
    r.set_num("compe_id", i64::from(offer.compe));
    r.set_num("entry_start_time", opened);
    r.set_num("entry_end_time", closes);
    r.set_num("match_start_time", opened);
    r.set_num("match_end_time", closes);
    r.set_num("compe_end_time", closes);
    r.set_num("entry_limit_team_power_min", 0);
    r.set_num("entry_limit_team_power_max", 99);
    r.set_text("compe_name", offer.name);
    r.set_text(
        "status",
        if standing.round == 0 {
            "ENTRY"
        } else {
            "STARTED"
        },
    );
    r.set_text("category", "BRONZE");
    r.set_text("entry_limit", "SKILLLEVEL");
    r.set_text("entry_limit_facebook", truth(false));
    r.set_text("dlcver", "0");
    r.set_num("player_capacity", i64::from(offer.capacity));
    r.set_num("player_num", standing.entrants as i64);
    r.set_text("champion_notice", truth(false));
    r.set_text("is_coach_mode", yes(false));
    r.set_text("need_konamiid", yes(false));
    r.set_text_array("entry_limit_skill_level", &[truth(true); SKILL_LEVELS]);
    r
}

/// When entries open and close for a clock reading: from the start of the
/// day before, for 31 days. CHOSEN; the top menu's notice reuses it so both
/// show the same dates.
pub fn entry_window(at: i64) -> (i64, i64) {
    let day = 86_400;
    let opened = ((at - day) / day * day).max(0);
    (opened, opened + 31 * day)
}

/// The match length every cup stage is played at: `TIME_10` (CHOSEN), or
/// `TIME_5`/`TIME_15` from `PES13_COMPE_GAMETIME`, a test knob for running a
/// whole cup on retail clients in less time. Anything else keeps `TIME_10`.
fn match_length() -> &'static str {
    match std::env::var("PES13_COMPE_GAMETIME").as_deref() {
        Ok("TIME_5") => "TIME_5",
        Ok("TIME_15") => "TIME_15",
        _ => "TIME_10",
    }
}

/// `compe_data` for `CMD_GET_COMPLG_INFO`: the list's record and what
/// `0x5b3fc0` reads besides.
///
/// Required there: `use_national`, `use_club` and `use_ml` (`FALSE`/`TRUE`),
/// `useable_team_size` with that many `useable_team_id` entries (at most
/// 399), `usable_ball_*_num` below 30 with their lists, three `gametime`
/// values from `TIME_5`/`TIME_10`/`TIME_15`, `compe_fee`, `comment`, and
/// eight `prize_second_round_list` and five `prize_tournament_list` numbers
/// when the client is in its second online mode (`+0x3a294`, sent always
/// here since an unread field costs nothing). `ad_file_name` is left out: a
/// name there makes the client download it (`0x60f790` state 6).
///
/// CHOSEN: national and club teams, not Master League clubs; every team the
/// client has (`crate::menu::pes2013_usable_teams`); no ball restriction;
/// ten-minute matches; no fee or prizes.
pub fn info(offer: Offer, standing: Standing, at: i64) -> KvMessage {
    let mut r = list_entry(offer, standing, at);
    r.set_text("use_national", truth(true));
    r.set_text("use_club", truth(true));
    r.set_text("use_ml", truth(false));
    let teams: Vec<i64> = crate::menu::pes2013_usable_teams()
        .into_iter()
        .map(i64::from)
        .take(399)
        .collect();
    r.set_num("useable_team_size", teams.len() as i64);
    r.set_num_array("useable_team_id", &teams);
    r.set_num("usable_ball_pre_num", 0);
    r.set_num("usable_ball_playoff_num", 0);
    r.set_num("usable_ball_final_num", 0);
    r.set_text_array("gametime", &[match_length(); 3]);
    r.set_num("compe_fee", 0);
    r.set_text("comment", "");
    r.set_num_array("prize_second_round_list", &[0; 8]);
    r.set_num_array("prize_tournament_list", &[0; 5]);
    r
}

/// `CMD_GET_COMPLG_KIND_LIST`, answered here: the kinds do not change.
pub fn kind_list(request: &KvMessage) -> KvMessage {
    let mut reply = envelope::reply_to(request, ResultCode::NoErr);
    let mut kind = KvMessage::new();
    kind.set_text("compe_kind", KIND);
    kind.set_text("compe_name", KIND_NAME);
    reply.set_num("compe_kind_num", 1);
    reply.set_list("compe_kind_list", vec![kind]);
    reply
}

/// The first bracket round a competition of `rounds_total` rounds plays in.
fn first_round(rounds_total: u8) -> u8 {
    BRACKET_ROUNDS.saturating_sub(rounds_total) + 1
}

fn match_count(bracket_round: u8) -> String {
    format!("MATCH_{}", bracket_round.clamp(1, BRACKET_ROUNDS))
}

fn score(goals: &[u8; PERIODS]) -> KvMessage {
    let mut s = KvMessage::new();
    for (key, g) in [
        "score_1st",
        "score_2nd",
        "score_ex1st",
        "score_ex2nd",
        "score_pk",
    ]
    .iter()
    .zip(goals)
    {
        s.set_num(key, i64::from(*g));
    }
    s
}

fn pid(p: Option<ProfileId>) -> i64 {
    p.map_or(0, |p| i64::from(p.0 as u32))
}

/// One tie of the bracket view. `tie` supplies the goals of one played.
fn game_result(
    home: Option<ProfileId>,
    away: Option<ProfileId>,
    winner: Option<ProfileId>,
    ended: bool,
    tie: Option<&Tie>,
) -> KvMessage {
    let mut g = KvMessage::new();
    g.set_text("is_end", truth(ended));
    g.set_num("home_pid", pid(home));
    g.set_num("away_pid", pid(away));
    g.set_num("win_pid", pid(winner));
    let none = [0; PERIODS];
    g.set_record("home_score", score(tie.map_or(&none, |t| &t.home_goals)));
    g.set_record("away_score", score(tie.map_or(&none, |t| &t.away_goals)));
    g
}

fn team_name(team: Option<&CompetitionTeam>) -> &str {
    team.map_or("", |t| t.name.as_str())
}

/// `CMD_GET_COMPLG_TOURNAMENT`: every playoff player and every round of the
/// sixteen-place bracket, a smaller playoff drawn in its last rounds.
///
/// CHOSEN for each player: `is_restricted` `NO`, `rating` 0, `skill_level`
/// `BEGINNER`, `last_result` 0, `npid` empty (a console id; the PC client
/// discards it at `0x5c2e50`), `nickname_id` 0.
pub fn tournament(record: &CompetitionRecord) -> KvMessage {
    let mut m = named(TOURNAMENT, "NOERR");
    let offset = first_round(record.rounds_total()) - 1;
    let current = offset + record.round().max(1);
    m.set_text("trophy", KIND);
    m.set_text("match_count", &match_count(current));
    let bracket = record.bracket();
    let players: Vec<KvMessage> = bracket
        .iter()
        .filter_map(|p| record.entrant(*p))
        .map(|e| {
            let mut p = KvMessage::new();
            p.set_text("name", &e.name);
            p.set_num("pid", pid(Some(e.profile)));
            p.set_num("team_id", e.team.as_ref().map_or(0, |t| i64::from(t.id)));
            p.set_text("is_restricted", yes(false));
            p.set_num("rating", 0);
            p.set_text("skill_level", "BEGINNER");
            p.set_num("last_result", 0);
            p.set_text("npid", "");
            p.set_num("nickname_id", 0);
            p.set_text("team_name", team_name(e.team.as_ref()));
            p
        })
        .collect();
    m.set_num("player_list_num", players.len() as i64);
    m.set_list("player_list", players);

    let entrant = |i: usize| bracket.get(i).copied();
    for k in 1..=current {
        let ties = 16usize >> k;
        let list: Vec<KvMessage> = (0..ties)
            .map(|j| {
                if k <= offset {
                    // A bye: the tie holds one entrant's place, or none.
                    let first = j << k;
                    let spacing = 1usize << offset;
                    let home = (first % spacing == 0)
                        .then(|| entrant(first / spacing))
                        .flatten();
                    game_result(home, None, home, true, None)
                } else {
                    let r = usize::from(k - offset);
                    match record.rounds.get(r - 1).and_then(|round| round.get(j)) {
                        Some(t) => game_result(
                            Some(t.home),
                            Some(t.away),
                            t.winner,
                            t.winner.is_some(),
                            Some(t),
                        ),
                        // Not started: round one as entry order will pair it.
                        None => game_result(entrant(2 * j), entrant(2 * j + 1), None, false, None),
                    }
                }
            })
            .collect();
        m.set_list(&format!("game_result_{k}"), list);
    }
    m
}

fn side(s: &pes_world::competition::CompetitionSide) -> KvMessage {
    let ntl = s.addresses.ntl.clone().unwrap_or_default();
    let mut r = KvMessage::new();
    r.set_text("name", &s.name);
    r.set_num("pid", pid(Some(s.profile)));
    r.set_num("team_id", s.team.as_ref().map_or(0, |t| i64::from(t.id)));
    r.set_record("host_addr", crate::pes2013_teamrank::address(&ntl.host));
    r.set_record(
        "reflexive_addr",
        crate::pes2013_teamrank::address(&ntl.reflexive),
    );
    r.set_record(
        "relayed_addr",
        crate::pes2013_teamrank::address(&ntl.relayed),
    );
    r.set_num("ntl_nat_type", ntl.nat_type);
    r.set_text("team_name", team_name(s.team.as_ref()));
    r
}

/// `CMD_GET_COMPLG_PLAYOFF_MATCH_NTL`: every tie of the current round.
///
/// `match_count` belongs to the reply, not to each tie: the parser
/// (`0x5c0520`) reads it from the top level before the table (`0x5c0694`,
/// key `0x141c42c`), and without it the descriptor read fails and the whole
/// table is cleared (`0x5c069d`). The match scene then cannot find its own
/// pid (`0x679c40` state 7) and goes back to the cup menu, which leaves for
/// the match scene again because `is_match_start` is still set.
pub fn playoff_match(round: u8, rounds_total: u8, pairings: &[CompetitionPairing]) -> KvMessage {
    let mut m = named(PLAYOFF_MATCH, "NOERR");
    m.set_text(
        "match_count",
        &match_count(first_round(rounds_total) - 1 + round),
    );
    m.set_num("match_table_num", pairings.len() as i64);
    let table = pairings
        .iter()
        .map(|p| {
            let mut t = KvMessage::new();
            t.set_record("home", side(&p.home));
            t.set_record("away", side(&p.away));
            t
        })
        .collect();
    m.set_list("match_table", table);
    m
}

/// `CMD_GET_COMPLG_TEAM_DATA`: the team and squad as `CMD_SET_COMPLG_TEAM`
/// sent them, or team 0 with no members before one is chosen, which the
/// entry scene (`0x60f790` state 8) takes as nothing to preselect.
pub fn team_data(profile: ProfileId, name: &str, team: Option<&CompetitionTeam>) -> KvMessage {
    let mut m = named(TEAM_DATA, "NOERR");
    let members: Vec<KvMessage> = team
        .map(|t| {
            t.members
                .iter()
                .map(|p| KvMessage::parse_payload(p))
                .collect()
        })
        .unwrap_or_default();
    m.set_num("pid", pid(Some(profile)));
    m.set_num("team_id", team.map_or(0, |t| i64::from(t.id)));
    m.set_num("member_num", members.len() as i64);
    m.set_text("name", name);
    m.set_text("team_name", team_name(team));
    m.set_list("member", members);
    m
}

/// The team a `CMD_SET_COMPLG_TEAM` names, each member kept as sent.
pub fn team_of(request: &KvMessage) -> Option<CompetitionTeam> {
    let id = u16::try_from(request.num("team_id")?).ok()?;
    let members = request
        .list("member")
        .unwrap_or_default()
        .iter()
        .map(KvMessage::to_payload)
        .collect();
    Some(CompetitionTeam {
        id,
        name: request.text("team_name").unwrap_or("").to_string(),
        members,
    })
}

/// `CMD_GET_COMPLG_PRE_RESULTS`: some lines of the qualifying table.
///
/// READ (`0x5b9730`): `rank_num` (the lines sent, at most 1000, and the
/// client keeps room for a hundred), `start_rank`, `rank_count` (the lines
/// the table has, which the data scene pages to), `compe_name` (not empty)
/// and `date` (u32), then `rank_list`, each line every field below. A line
/// missing one, a `name` left empty or an `is_qualifier` other than `NO` or
/// `YES` (table 100) drops the whole reply. Outside Master League the client
/// names the team from its own data by `team_id` (`0x5ad490`), so the id must
/// be a real team; `team_name` is sent anyway, as Master League reads it.
///
/// CHOSEN: `rank_by_team` is the rank, `rating`, `ml_point` and
/// `continuous_win` are 0, `npid` (a console id) is empty, `update_date` and
/// `date` are now, `score` and `loss` are goals for and against.
pub fn pre_results(compe: u32, total: usize, rows: &[QualifyingRow], at: i64) -> KvMessage {
    let mut m = named(PRE_RESULTS, "NOERR");
    m.set_num("rank_num", rows.len() as i64);
    m.set_num("start_rank", rows.first().map_or(1, |r| i64::from(r.rank)));
    m.set_num("rank_count", total as i64);
    m.set_text("compe_name", offer(compe).map_or(KIND_NAME, |o| o.name));
    m.set_num("date", at);
    let lines = rows
        .iter()
        .map(|r| {
            let mut l = KvMessage::new();
            l.set_num("rank", i64::from(r.rank));
            l.set_num("rank_by_team", i64::from(r.rank));
            l.set_num("team_id", r.team.as_ref().map_or(0, |t| i64::from(t.id)));
            l.set_num("pid", pid(Some(r.profile)));
            l.set_num("win_count", i64::from(r.won));
            l.set_num("lose_count", i64::from(r.lost));
            l.set_num("draw_count", i64::from(r.drawn));
            l.set_num("point", i64::from(r.points));
            l.set_num("score", i64::from(r.goals_for));
            l.set_num("loss", i64::from(r.goals_against));
            l.set_num(
                "scorediff",
                i64::from(r.goals_for) - i64::from(r.goals_against),
            );
            l.set_num("update_date", at);
            l.set_num("rating", 0);
            l.set_num("ml_point", 0);
            l.set_num("continuous_win", 0);
            l.set_text("npid", "");
            l.set_text("is_qualifier", yes(r.qualifies));
            l.set_text("name", &r.name);
            l.set_text("team_name", team_name(r.team.as_ref()));
            l
        })
        .collect();
    m.set_list("rank_list", lines);
    m
}

fn command_of(op: CompetitionOp) -> &'static str {
    match op {
        CompetitionOp::Enter => JOIN,
        CompetitionOp::Leave => LEAVE,
        CompetitionOp::SetTeam => SET_TEAM,
        CompetitionOp::Bracket => TOURNAMENT,
        CompetitionOp::CurrentRound => PLAYOFF_MATCH,
        CompetitionOp::Team => TEAM_DATA,
        CompetitionOp::Qualifying => PRE_RESULTS,
    }
}

/// The client's own name for a refusal, from each command's table in
/// `corpus/pes2013/reference/command-errors.txt`. Which one fits each reason
/// is CHOSEN from the names.
fn refusal(op: CompetitionOp, reason: CompetitionRefusal) -> &'static str {
    use CompetitionRefusal::*;
    match (op, reason) {
        (CompetitionOp::Enter, NoProfile) => "ERR_NOTREGISTERED",
        (CompetitionOp::Enter, Full) => "ERR_COMPE_FULL",
        (CompetitionOp::Enter, InAnother) => "ERR_COMPE_JOIN_OTHERCOMPE",
        (CompetitionOp::Leave | CompetitionOp::SetTeam, _) => "ERR_COMPE_NOTENTRY",
        (CompetitionOp::CurrentRound, NotEntered) => "ERR_COMPE_NOT_PLAYOFF_ENTRY",
        (CompetitionOp::CurrentRound | CompetitionOp::Bracket, NotStarted) => "ERR_COMPE_STATUS",
        (CompetitionOp::Bracket, _) => "ERR_COMPE_NOTFOUND",
        (CompetitionOp::Team, _) => "ERR_PLAYERNOTINCOMPE",
        (CompetitionOp::Qualifying, _) => "ERR_COMPE_NOTFOUND",
        _ => "ERR_DATABASE",
    }
}

fn push(name: &str) -> KvMessage {
    crate::watches::push(name)
}

/// Render one competition update.
pub fn render(update: &CompetitionUpdate) -> Vec<KvMessage> {
    let at = now();
    match update {
        CompetitionUpdate::Entered { select_team, .. } => {
            let mut m = named(JOIN, "NOERR");
            // READ (0x5b5700, 0x6769b0 state 1): `YES` means the team is
            // already chosen and the client skips team select; `NO` sends it
            // to choose one and send CMD_SET_COMPLG_TEAM. Sent the other way
            // round, both clients went to the match with no team and exited at
            // kick-off (observed).
            m.set_text("is_select_team", yes(!*select_team));
            vec![m]
        }
        CompetitionUpdate::Left => vec![named(LEAVE, "NOERR")],
        CompetitionUpdate::TeamSet => vec![named(SET_TEAM, "NOERR")],
        CompetitionUpdate::Refused { op, reason } => {
            let mut m = named(command_of(*op), refusal(*op, *reason));
            if *op == CompetitionOp::Enter {
                m.set_text("is_select_team", yes(false));
            }
            vec![m]
        }
        CompetitionUpdate::PlayerCount { count, .. } => {
            let mut m = named(PLAYER_NUM, "NOERR");
            m.set_num("player_num", *count as i64);
            vec![m]
        }
        CompetitionUpdate::RoundStarting { .. } => {
            let mut time = push(WATCH_START_TIME);
            time.set_text("is_waiting_time", truth(false));
            let mut start = push(WATCH_START);
            start.set_text("is_match_start", truth(true));
            vec![time, start]
        }
        CompetitionUpdate::MatchEnded {
            winner, draw, pk, ..
        } => {
            let mut m = push(WATCH_END_MATCH);
            m.set_text("end_kind", "NORMAL_END");
            m.set_text("is_pk", truth(*pk));
            m.set_text("is_draw", truth(*draw));
            m.set_num("win_pid", pid(Some(*winner)));
            vec![m]
        }
        CompetitionUpdate::QualifyingEnded { qualified, .. } => {
            let mut m = push(WATCH_END);
            m.set_text(
                "end_kind",
                if *qualified {
                    "FINAL_ADVANCEMENT"
                } else {
                    "SECOND_ROUND_EXIT"
                },
            );
            vec![m]
        }
        CompetitionUpdate::Ended { .. } => {
            let mut m = push(WATCH_END);
            m.set_text("end_kind", "END_PLAYOFF");
            vec![m]
        }
        CompetitionUpdate::Answer(answer) => match answer.as_ref() {
            CompetitionAnswer::Standings(standings) => {
                let mut m = named(LIST, "NOERR");
                let entries: Vec<KvMessage> = standings
                    .iter()
                    .filter_map(|s| Some(list_entry(offer(s.compe)?, *s, at)))
                    .collect();
                m.set_num("compe_num", entries.len() as i64);
                m.set_text("compe_list_kind", "NOW_PLAY");
                m.set_list("compe_list", entries);
                vec![m]
            }
            CompetitionAnswer::Info(standing) => match offer(standing.compe) {
                Some(o) => {
                    let mut m = named(INFO, "NOERR");
                    m.set_record("compe_data", info(o, *standing, at));
                    vec![m]
                }
                None => vec![named(INFO, "ERR_COMPE_NOTFOUND")],
            },
            CompetitionAnswer::Bracket(record) => vec![tournament(record)],
            CompetitionAnswer::CurrentRound {
                round,
                rounds_total,
                pairings,
                ..
            } => {
                vec![playoff_match(*round, *rounds_total, pairings)]
            }
            CompetitionAnswer::MyEntry(compe) => {
                let mut m = named(MY_ENTRY, "NOERR");
                m.set_num("compe_id", i64::from(compe.unwrap_or(0)));
                vec![m]
            }
            CompetitionAnswer::Team {
                profile,
                name,
                team,
                ..
            } => vec![team_data(*profile, name, team.as_ref())],
            CompetitionAnswer::Qualifying { compe, total, rows } => {
                vec![pre_results(*compe, *total, rows, at)]
            }
            CompetitionAnswer::Records {
                view,
                asker,
                records,
            } => vec![views::render(*view, *asker, records)],
        },
    }
}

/// The command a message answers, if it answers one.
fn answers(update: &CompetitionUpdate) -> Option<&'static str> {
    Some(match update {
        CompetitionUpdate::Entered { .. } => JOIN,
        CompetitionUpdate::Left => LEAVE,
        CompetitionUpdate::TeamSet => SET_TEAM,
        CompetitionUpdate::Refused { op, .. } => command_of(*op),
        CompetitionUpdate::PlayerCount { .. } => PLAYER_NUM,
        CompetitionUpdate::Answer(a) => match a.as_ref() {
            CompetitionAnswer::Standings(_) => LIST,
            CompetitionAnswer::Info(_) => INFO,
            CompetitionAnswer::Bracket(_) => TOURNAMENT,
            CompetitionAnswer::CurrentRound { .. } => PLAYOFF_MATCH,
            CompetitionAnswer::MyEntry(_) => MY_ENTRY,
            CompetitionAnswer::Team { .. } => TEAM_DATA,
            CompetitionAnswer::Qualifying { .. } => PRE_RESULTS,
            CompetitionAnswer::Records { view, .. } => views::command_of(*view),
        },
        _ => return None,
    })
}

#[derive(Debug, Clone, Default)]
pub struct Pes2013Compe {
    enabled: bool,
    /// When set, only these commands are claimed. See
    /// `crate::pes2010_2012_community`.
    only: Option<&'static [&'static str]>,
    /// The title answered, where its list entries differ from PES 2013's.
    title: Option<pes_proto::Title>,
}

impl Pes2013Compe {
    /// For PES 2013 behind a World, which runs the competitions.
    pub fn enabled() -> Self {
        Self {
            enabled: true,
            only: None,
            title: None,
        }
    }

    /// For `title` behind a World: PES 2013 as [`Self::enabled`], PES 2010 to
    /// PES 2012 for the commands in `crate::pes2010_2012_community`, any other
    /// title not at all.
    pub fn enabled_for(title: pes_proto::Title) -> Self {
        match title {
            pes_proto::Title::Pes2013 => Self::enabled(),
            pes_proto::Title::Pes2014
            | pes_proto::Title::Pes2017
            | pes_proto::Title::Pes2018
            | pes_proto::Title::Pes2019 => Self {
                enabled: true,
                only: None,
                title: Some(title),
            },
            _ => match crate::pes2010_2012_community::compe_commands(title) {
                Some(only) => Self {
                    enabled: true,
                    only: Some(only),
                    title: Some(title),
                },
                None => Self::disabled(),
            },
        }
    }

    /// Whether this title lists the operator's `[[competitions]]` and has its
    /// replies shaped to its own decoders: PES 2017 (READ and OBSERVED) and
    /// PES 2018 and PES 2019 (READ, the same decoders in their images).
    fn configured_cups(&self) -> bool {
        matches!(
            self.title,
            Some(
                pes_proto::Title::Pes2014
                    | pes_proto::Title::Pes2017
                    | pes_proto::Title::Pes2018
                    | pes_proto::Title::Pes2019
            )
        )
    }

    /// Whether this handler takes `request`.
    fn claims(&self, request: &KvMessage) -> bool {
        self.enabled
            && self
                .only
                .is_none_or(|only| request.command().is_some_and(|c| only.contains(&c)))
    }

    pub fn disabled() -> Self {
        Self::default()
    }

    /// `request` with the ids PES 2017 sends back as text read as numbers.
    /// OBSERVED: its list gives `compe_id` as text and `CMD_GET_COMPLG_INFO`
    /// came back with the id as text, which a number lookup misses.
    fn numbered(&self, request: &KvMessage) -> KvMessage {
        let mut out = request.clone();
        if self.configured_cups() {
            for key in [
                "compe_id",
                "pid",
                "team_id",
                "start_rank",
                "get_count",
                "get_pid",
            ] {
                if let Some(n) = request.text(key).and_then(|t| t.trim().parse::<i64>().ok()) {
                    out.set_num(key, n);
                }
            }
        }
        out
    }
}

/// PES 2011's `CMD_GET_COMPLG_LIST` entry differs from PES 2013's, READ from
/// the reply parser that reads `compe_list_kind` at `0x55cfc7`, which drops
/// the whole list at the first entry it cannot read (the client then shows
/// "No Competitions found.", OBSERVED 2026-10-15):
///
/// - Its key table (built at `0x55d2d0`, read in one loop at `0x55d544`)
///   also requires `entry_limit_rank` and `guest_count`, both numbers (the
///   table's type word matches `compe_id`'s and `player_num`'s).
/// - `entry_limit` is from table 0x09, `WEEKRANK DIVISION` (`0x55d6c2`); PES
///   2013's `SKILLLEVEL` is not in it.
/// - Six `entry_limit_division` values, each from table 0x01 (`FALSE TRUE`),
///   read in a loop at `0x55d750`, take the place of PES 2013's
///   `entry_limit_skill_level`.
///
/// CHOSEN: the limit is by division with every division allowed, the same
/// open entry PES 2013 gets by skill level; `entry_limit_rank` and
/// `guest_count` are 0.
///
/// PES 2012's tables (READ from a dump, list parser from `0x5ad5c7`, table at
/// `0x5ad8d4`; details parser from `0x5ae2f3`) are PES 2011's plus
/// `entry_limit_stats` (a number) in both records, and in the details record
/// `compe_fee` in place of `fee`, `prize` (a number) and `comment` (text).
/// The division list is six long there too (`0x5ade04`). CHOSEN: all 0 or
/// empty.
fn pes2011_list_entries(title: pes_proto::Title, message: &mut KvMessage) {
    let pes2012 = title == pes_proto::Title::Pes2012;
    match message.command() {
        Some(LIST) => {
            let Some(entries) = message.list("compe_list") else {
                return;
            };
            let entries: Vec<KvMessage> = entries
                .iter()
                .cloned()
                .map(|mut e| {
                    pes2011_entry(&mut e);
                    if pes2012 {
                        e.set_num("entry_limit_stats", 0);
                    }
                    e
                })
                .collect();
            message.set_list("compe_list", entries);
        }
        Some(INFO) => {
            let Some(mut data) = message.record("compe_data").cloned() else {
                return;
            };
            pes2011_entry(&mut data);
            pes2011_info(&mut data, title);
            if pes2012 {
                data.set_num("entry_limit_stats", 0);
                data.set_num("compe_fee", 0);
                data.set_num("prize", 0);
                data.set_text("comment", "");
            }
            message.set_record("compe_data", data);
        }
        _ => {}
    }
}

/// One player of a tie as PES 2011 and PES 2012 read it, READ from the
/// reply parsers (PES 2011 table at `0x565af5`, PES 2012 table at `0x5b7045`,
/// every key required): `name`, `pid`, `team_id`, `ex_ip`, `ex_port`,
/// `in_ip`, `in_port` and `has_guestplayer` (`NO`/`YES`), then `team_name`.
/// `xsession_info` is looked up by a stub that succeeds for any value, so it
/// is not sent. The addresses are the pair `CMD_SEND_IPANDPORT` reported, the
/// internal one replaced by the external one when the client had no usable
/// address (`crate::pes2011::internal_or_external`).
fn legacy_side(s: &pes_world::competition::CompetitionSide) -> KvMessage {
    let (in_ip, in_port) = crate::pes2011::internal_or_external(&s.addresses);
    let mut r = KvMessage::new();
    r.set_text("name", &s.name);
    r.set_num("pid", pid(Some(s.profile)));
    r.set_num("team_id", s.team.as_ref().map_or(0, |t| i64::from(t.id)));
    r.set_text("ex_ip", &s.addresses.primary.addr);
    r.set_num("ex_port", i64::from(s.addresses.primary.port));
    r.set_text("in_ip", &in_ip);
    r.set_num("in_port", in_port);
    r.set_text("has_guestplayer", yes(false));
    r.set_text("team_name", team_name(s.team.as_ref()));
    r
}

/// `CMD_GET_COMPLG_PLAYOFF_MATCH` for PES 2011 and PES 2012: [`playoff_match`]
/// with [`legacy_side`] for each player. The top level is the same: READ,
/// `match_table_num`, `match_count` (the round's name, from the same
/// enumeration) and `match_table[i]` with `home` and `away`.
pub fn legacy_playoff_match(
    round: u8,
    rounds_total: u8,
    pairings: &[CompetitionPairing],
) -> KvMessage {
    let mut m = playoff_match(round, rounds_total, pairings);
    m.set_text(envelope::MSG, PLAYOFF_MATCH_LEGACY);
    let table = pairings
        .iter()
        .map(|p| {
            let mut t = KvMessage::new();
            t.set_record("home", legacy_side(&p.home));
            t.set_record("away", legacy_side(&p.away));
            t
        })
        .collect();
    m.set_list("match_table", table);
    m
}

/// A competition record as PES 2017, PES 2018 and PES 2019 read it. Their
/// `entry_limit` is an array of text (READ: PES 2017's decoder at `0x401b3b5`,
/// PES 2018's at `0x1419fb090` and `0x1419f6e60`, PES 2019's at `0x141b5e4c0`
/// and `0x1500bdda0` all loop over the array's elements, each converted as
/// text) where PES 2013's is one word. A word there is read as an array whose
/// length is garbage, and PES 2017 dies in `operator new` with an uncaught
/// `bad_alloc` (OBSERVED twice, with `SKILLLEVEL` and `OFF`). CHOSEN: one
/// `OFF` element, since the cups are open to every player.
fn compe_entry(e: &mut KvMessage) {
    e.set_text_array("entry_limit", &["OFF"]);
}

/// These titles read several values as documents, each unpacked from its own
/// bytes with no check of the type that arrived.
///
/// READ (PES 2017 `0x3fa211b`, the `CMD_GET_COMPLG_MYRESULTS` decoder; PES 2018
/// `0x1419b06a0`; PES 2019 `0x141ab9bb0`): `score` is one document of the five
/// period counts, not a list of them. PES 2017 and PES 2018 read `npid` as a
/// document of `handler`, `opt` and `reserved`. PES 2019 has no `npid`; a
/// player's name is the document `pname` (with `name`, `xuid_one` and the rest
/// inside it) in every COMPLG reply of its schema, so `name` moves there. PES
/// 2013's text `npid` and one-element `score` list unpack to garbage and PES
/// 2017 dies in `operator new` (OBSERVED, after a cup match, on both clients).
/// CHOSEN: an empty `npid` document, as every key of it is optional, and the
/// first `score` entry as the document. PES 2014 has the same generated reply
/// classes and its descriptor for the command lists `handler`, `data`, `term`,
/// `dummy`, `opt` and `reserved` under `npid` and `score_1st` to `score_pk`
/// under `score`, as PES 2017's does (INFERRED from the descriptor strings, not
/// yet seen with a result in the list on a client).
fn compe_documents(title: pes_proto::Title, m: &KvMessage) -> KvMessage {
    use pes_proto::kv::KvValue;
    let mut out = KvMessage::new();
    for (key, value) in m.iter() {
        match value {
            KvValue::Number(n) => {
                out.set_num(key, *n);
            }
            KvValue::Bool(b) => {
                out.set_bool(key, *b);
            }
            KvValue::Text(_) if key == "npid" => {
                out.set_record(key, KvMessage::new());
            }
            KvValue::Text(t) if key == "name" && title == pes_proto::Title::Pes2019 => {
                let mut name = KvMessage::new();
                name.set_text("name", t);
                out.set_record("pname", name);
            }
            KvValue::Text(t) => {
                out.set_text(key, t);
            }
            KvValue::List(l) if key == "score" => {
                let first = l
                    .first()
                    .map(|f| compe_documents(title, f))
                    .unwrap_or_default();
                out.set_record(key, first);
            }
            KvValue::List(l) => {
                out.set_list(key, l.iter().map(|i| compe_documents(title, i)).collect());
            }
            KvValue::Record(r) => {
                out.set_record(key, compe_documents(title, r));
            }
            KvValue::Array(a) => {
                out.set_array(key, a.clone());
            }
        }
    }
    out
}

fn compe_shapes(title: pes_proto::Title, m: &mut KvMessage) {
    *m = compe_documents(title, m);
    if title != pes_proto::Title::Pes2014 {
        map_list(m, "compe_list", compe_entry);
        if let Some(mut data) = m.record("compe_data").cloned() {
            compe_entry(&mut data);
            m.set_record("compe_data", data);
        }
    }
    if let Some(command) = m.text("msg").map(str::to_owned) {
        *m = crate::pes2021_events::retain_read(title, &command, m.clone());
    }
}

/// Rewrite a list field's records in place.
fn map_list(m: &mut KvMessage, key: &str, f: impl Fn(&mut KvMessage)) {
    if let Some(list) = m.list(key) {
        let mut list = list.to_vec();
        list.iter_mut().for_each(&f);
        m.set_list(key, list);
    }
}

/// A player record with the keys PES 2011 and PES 2012 add to PES 2013's,
/// READ from their reply parsers (PES 2011 `0x564ed0` and `0x564cb3`, PES 2012
/// `0x5b66e1` and `0x5b615a`): `division` from the enumeration `D5 D4 D3 D2
/// D1 NONE`, `is_guest_player` (`NO`/`YES`), and in PES 2011 `manner` (a
/// number) where PES 2012 has `is_restricted`. CHOSEN: no division, no guest,
/// a manner of 0.
fn legacy_player(title: pes_proto::Title, p: &mut KvMessage) {
    p.set_text("division", "NONE");
    p.set_text("is_guest_player", yes(false));
    if title == pes_proto::Title::Pes2011 {
        p.set_num("manner", 0);
    }
}

/// What PES 2011 and PES 2012 need in a competition reply beyond PES 2013's
/// shape, per command. Everything else they read is PES 2013's key for key
/// (compared in `corpus/pes2011/reference/compe-tables.txt` and
/// `corpus/pes2012/reference/compe-tables.txt`).
///
/// - `CMD_WATCH_COMPLG_END` also reads `is_disqualified` (`NO`/`YES`; PES
///   2011 `0x560992`, PES 2012 `0x5b1162`). CHOSEN: `NO`, as nothing here
///   disqualifies a player.
/// - The tournament's `player_list`, a qualifying match's two players
///   (`CMD_GET_COMPLG_MYRESULTS`) and a tie's two players
///   (`CMD_REQWATCHL_COMPLG_MATCHLIST`) carry [`legacy_player`]'s keys.
fn legacy_shapes(title: pes_proto::Title, m: &mut KvMessage) {
    match m.command() {
        Some(WATCH_END) => {
            m.set_text("is_disqualified", yes(false));
        }
        // A refusal of the pairing is built under PES 2013's name.
        Some(PLAYOFF_MATCH) => {
            m.set_text(envelope::MSG, PLAYOFF_MATCH_LEGACY);
        }
        Some(TOURNAMENT) => map_list(m, "player_list", |p| legacy_player(title, p)),
        Some(views::MYRESULTS) => map_list(m, "match_result_list", |e| legacy_pair(title, e)),
        Some(views::MATCHLIST) => map_list(m, "match_list", |e| legacy_pair(title, e)),
        _ => {}
    }
}

fn legacy_pair(title: pes_proto::Title, e: &mut KvMessage) {
    for side in ["home", "away"] {
        if let Some(mut p) = e.record(side).cloned() {
            legacy_player(title, &mut p);
            e.set_record(side, p);
        }
    }
}

fn pes2011_entry(e: &mut KvMessage) {
    e.set_num("entry_limit_rank", 0);
    e.set_num("guest_count", 0);
    e.set_text("entry_limit", "DIVISION");
    e.set_text_array("entry_limit_division", &[truth(true); 6]);
}

/// PES 2011's `CMD_GET_COMPLG_INFO` record (parser `0x55dba0`, READ): its
/// key table, every key of which is required (one missing drops the reply,
/// `0x55e34a`), has the list entry's keys and also `fee` (a number, where
/// PES 2013 has `compe_fee`) and `is_digest` (table 0x4c, `NO YES`);
/// `useable_team_id` holds `useable_team_size` u16 ids, at most 399
/// (`0x18f`). The team ids are PES 2011's own. CHOSEN: no fee, no digest.
fn pes2011_info(data: &mut KvMessage, title: pes_proto::Title) {
    data.set_num("fee", 0);
    data.set_text("is_digest", yes(false));
    let teams = match title {
        pes_proto::Title::Pes2012 => crate::menu::pes2012_usable_teams(),
        _ => crate::menu::pes2011_usable_teams(),
    };
    let teams: Vec<i64> = teams.into_iter().take(399).map(i64::from).collect();
    data.set_num("useable_team_size", teams.len() as i64);
    data.set_num_array("useable_team_id", &teams);
}

/// Whether a list request is the one the World answers: what is being played
/// now, outside Master League.
fn lists_now(request: &KvMessage) -> bool {
    request.text("compe_list_kind") == Some("NOW_PLAY") && request.text("compe_mode") != Some("ML")
}

impl ContextHandler for Pes2013Compe {
    fn context(&self) -> Context {
        Context::Lobby
    }

    fn commands(&self) -> &'static [&'static str] {
        if self.enabled {
            self.only.unwrap_or(COMMANDS)
        } else {
            &[]
        }
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        self.commands().contains(&command).then(|| {
            if self.only.is_some() || views::EMPTY_FOR_WANT_OF_STATE.contains(&command) {
                Fidelity::Partial
            } else {
                Fidelity::Full
            }
        })
    }

    fn routes_to_world(&self) -> bool {
        self.enabled
    }

    /// What needs no World: the kinds, a list of anything but the current
    /// competitions, details of or entry to a competition not offered, and
    /// the start time.
    ///
    /// SEAM: past, watched and scheduled lists, and Master League
    /// competitions, are listed empty (`compe_num` 0, which `0x5b31e0` and
    /// `0x5d0220` accept); this server keeps no finished competition to list.
    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        if !self.claims(request) {
            return None;
        }
        let numbered = self.numbered(request);
        let request = &numbered;
        if let Some(reply) = views::answer_locally(request) {
            return Some(reply);
        }
        match request.command()? {
            KIND_LIST => Some(kind_list(request)),
            LIST if !lists_now(request) => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                reply.set_num("compe_num", 0);
                if let Some(kind) = request.text("compe_list_kind") {
                    reply.set_text("compe_list_kind", kind);
                }
                if let Some(kind) = request.text("compe_kind") {
                    reply.set_text("compe_kind", kind);
                }
                Some(reply)
            }
            INFO if request
                .num("compe_id")
                .and_then(|c| u32::try_from(c).ok())
                .and_then(offer)
                .is_none() =>
            {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                reply.set_text(envelope::RESULT, "ERR_COMPE_NOTFOUND");
                Some(reply)
            }
            // CHOSEN: a competition this server does not offer is one whose
            // entries have closed, the nearest of the client's own names.
            JOIN if request
                .num("compe_id")
                .and_then(|c| u32::try_from(c).ok())
                .and_then(offer)
                .is_none() =>
            {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                reply.set_text(envelope::RESULT, "ERR_COMPE_AFTER_ENTRYTIME");
                reply.set_text("is_select_team", yes(false));
                Some(reply)
            }
            // No wait: a round is started by the World and told as it starts.
            START_TIME => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                reply.set_text("is_waiting_time", truth(false));
                Some(reply)
            }
            _ => None,
        }
    }

    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.claims(request) {
            return None;
        }
        let numbered = self.numbered(request);
        let request = &numbered;
        let offered: Vec<u32> = if self.configured_cups() {
            configured().iter().map(|o| o.compe).collect()
        } else {
            OFFERS.iter().map(|o| o.compe).collect()
        };
        let compe = || request.num("compe_id").and_then(|c| u32::try_from(c).ok());
        if let Some((compe, view)) = views::view_of(request) {
            return Some(Command::DescribeCompetition {
                conn,
                query: CompetitionQuery::Records { compe, view },
            });
        }
        Some(match request.command()? {
            JOIN => {
                let offer = offer(compe()?)?;
                Command::EnterCompetition {
                    conn,
                    compe: offer.compe,
                    capacity: offer.capacity,
                    keep_places: false,
                    ends_at: None,
                }
            }
            LEAVE => Command::LeaveCompetition { conn },
            SET_TEAM => Command::SetCompetitionTeam {
                conn,
                team: team_of(request)?,
            },
            PLAYER_NUM => Command::WatchCompetition { conn },
            LIST if lists_now(request) => Command::DescribeCompetition {
                conn,
                query: CompetitionQuery::Standings(offered),
            },
            INFO => Command::DescribeCompetition {
                conn,
                query: CompetitionQuery::Info(compe().filter(|c| offer(*c).is_some())?),
            },
            TEAM_DATA => Command::DescribeCompetition {
                conn,
                query: CompetitionQuery::Team(ProfileId(request.num("pid")? as i32)),
            },
            MY_ENTRY => Command::DescribeCompetition {
                conn,
                query: CompetitionQuery::MyEntry,
            },
            TOURNAMENT => Command::DescribeCompetition {
                conn,
                query: CompetitionQuery::Bracket,
            },
            PLAYOFF_MATCH => Command::DescribeCompetition {
                conn,
                query: CompetitionQuery::CurrentRound,
            },
            // PES 2013 does not send this name.
            PLAYOFF_MATCH_LEGACY if self.title.is_some() => Command::DescribeCompetition {
                conn,
                query: CompetitionQuery::CurrentRound,
            },
            PRE_RESULTS => {
                let field = |key: &str| {
                    request
                        .num(key)
                        .and_then(|n| u32::try_from(n).ok())
                        .unwrap_or(0)
                };
                let pid = field("get_pid");
                Command::DescribeCompetition {
                    conn,
                    query: CompetitionQuery::Qualifying {
                        compe: field("compe_id"),
                        start: field("start_rank"),
                        count: field("get_count"),
                        profile: (pid != 0).then_some(ProfileId(pid as i32)),
                    },
                }
            }
            _ => return None,
        })
    }

    /// Asking for the start time is also a sign the client is back in the
    /// waiting scene, so the start of its tie is told again if it has one.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        (self.claims(request) && request.command()? == START_TIME)
            .then_some(Command::ResumeCompetition { conn })
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        match message {
            Message::Competition(update) if self.enabled => {
                let Some(t @ (pes_proto::Title::Pes2011 | pes_proto::Title::Pes2012)) = self.title
                else {
                    let mut out = render(update);
                    if let Some(title) = self.title.filter(|_| self.configured_cups()) {
                        out.iter_mut().for_each(|m| compe_shapes(title, m));
                    }
                    return out;
                };
                let mut out = match update {
                    CompetitionUpdate::Answer(a) => match a.as_ref() {
                        CompetitionAnswer::CurrentRound {
                            round,
                            rounds_total,
                            pairings,
                            ..
                        } => vec![legacy_playoff_match(*round, *rounds_total, pairings)],
                        _ => render(update),
                    },
                    _ => render(update),
                };
                out.iter_mut().for_each(|m| {
                    pes2011_list_entries(t, m);
                    legacy_shapes(t, m);
                });
                out
            }
            _ => Vec::new(),
        }
    }

    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        match message {
            Message::Competition(update) if self.enabled => answers(update)
                .map(|c| match (c, self.title) {
                    (
                        PLAYOFF_MATCH,
                        Some(pes_proto::Title::Pes2011 | pes_proto::Title::Pes2012),
                    ) => PLAYOFF_MATCH_LEGACY,
                    _ => c,
                })
                .and_then(|c| parked.get(c))
                .unwrap_or(UNCORRELATED),
            _ => UNCORRELATED,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pes2017_gets_npid_and_score_as_documents() {
        let mut score = KvMessage::new();
        score.set_num("score_1st", 1).set_num("score_2nd", 2);
        let mut side = KvMessage::new();
        side.set_text("npid", "").set_text("name", "Alba");
        side.set_list("score", vec![score]);
        let mut tie = KvMessage::new();
        tie.set_record("home", side);
        let mut reply = KvMessage::new();
        reply.set_text("msg", "CMD_GET_COMPLG_MYRESULTS");
        reply.set_list("match_result_list", vec![tie]);
        compe_shapes(pes_proto::Title::Pes2017, &mut reply);
        let home = reply.list("match_result_list").unwrap()[0]
            .record("home")
            .unwrap();
        assert!(home.record("npid").is_some_and(KvMessage::is_empty));
        assert_eq!(home.record("score").unwrap().num("score_2nd"), Some(2));
        assert_eq!(home.text("name"), Some("Alba"));
    }

    fn a_cup_result() -> KvMessage {
        let mut score = KvMessage::new();
        score.set_num("score_1st", 1).set_num("score_2nd", 2);
        let mut side = KvMessage::new();
        side.set_text("npid", "").set_text("name", "Alba");
        side.set_list("score", vec![score]);
        let mut tie = KvMessage::new();
        tie.set_record("home", side);
        let mut reply = KvMessage::new();
        reply.set_text("msg", "CMD_GET_COMPLG_MYRESULTS");
        reply.set_list("match_result_list", vec![tie]);
        reply
    }

    #[test]
    fn pes2018_reads_the_cup_result_as_pes2017_does() {
        let mut reply = a_cup_result();
        compe_shapes(pes_proto::Title::Pes2018, &mut reply);
        let home = reply.list("match_result_list").unwrap()[0]
            .record("home")
            .unwrap();
        assert!(home.record("npid").is_some_and(KvMessage::is_empty));
        assert_eq!(home.record("score").unwrap().num("score_2nd"), Some(2));
        assert_eq!(home.text("name"), Some("Alba"));
    }

    #[test]
    fn pes2019_names_a_player_in_the_pname_document() {
        let mut reply = a_cup_result();
        compe_shapes(pes_proto::Title::Pes2019, &mut reply);
        let home = reply.list("match_result_list").unwrap()[0]
            .record("home")
            .unwrap();
        assert_eq!(home.record("pname").unwrap().text("name"), Some("Alba"));
        assert!(home.get("npid").is_none(), "PES 2019 has no npid");
        assert!(home.get("name").is_none());
        assert_eq!(home.record("score").unwrap().num("score_2nd"), Some(2));
    }

    #[test]
    fn pes2018_and_pes2019_get_entry_limit_as_text_array() {
        for title in [pes_proto::Title::Pes2018, pes_proto::Title::Pes2019] {
            let mut entry = KvMessage::new();
            entry
                .set_num("compe_id", 100)
                .set_text("entry_limit", "SKILLLEVEL");
            let mut reply = KvMessage::new();
            reply.set_text("msg", "CMD_GET_COMPLG_LIST");
            reply.set_list("compe_list", vec![entry]);
            compe_shapes(title, &mut reply);
            let first = &reply.list("compe_list").unwrap()[0];
            assert_eq!(
                first.array("entry_limit").map(<[_]>::len),
                Some(1),
                "{title:?}"
            );
        }
    }

    #[test]
    fn pes2018_and_pes2019_list_the_configured_cups() {
        for title in [pes_proto::Title::Pes2018, pes_proto::Title::Pes2019] {
            assert!(
                Pes2013Compe::enabled_for(title).configured_cups(),
                "{title:?}"
            );
        }
        assert!(!Pes2013Compe::enabled_for(pes_proto::Title::Pes2020).configured_cups());
    }

    #[test]
    fn a_pes2011_info_record_has_its_own_keys_and_teams() {
        let info = Message::Competition(CompetitionUpdate::Answer(Box::new(
            CompetitionAnswer::Info(Standing {
                compe: OFFERS[0].compe,
                entrants: 0,
                round: 0,
            }),
        )));
        let out = Pes2013Compe::enabled_for(pes_proto::Title::Pes2011).render_world(&info);
        let data = out[0].record("compe_data").unwrap();
        for key in ["fee", "entry_limit_rank", "guest_count"] {
            assert_eq!(data.num(key), Some(0), "{key}");
        }
        assert_eq!(data.text("is_digest"), Some("NO"));
        assert_eq!(data.text("entry_limit"), Some("DIVISION"));
        let size = data.num("useable_team_size").unwrap();
        assert!(size > 0 && size <= 399);
        assert_eq!(
            data.array("useable_team_id").map(<[_]>::len),
            Some(size as usize)
        );
    }

    #[test]
    fn a_pes2012_info_record_adds_its_three_keys() {
        let info = Message::Competition(CompetitionUpdate::Answer(Box::new(
            CompetitionAnswer::Info(Standing {
                compe: OFFERS[0].compe,
                entrants: 0,
                round: 0,
            }),
        )));
        let out = Pes2013Compe::enabled_for(pes_proto::Title::Pes2012).render_world(&info);
        let data = out[0].record("compe_data").unwrap();
        for key in ["entry_limit_stats", "compe_fee", "prize", "guest_count"] {
            assert_eq!(data.num(key), Some(0), "{key}");
        }
        assert_eq!(data.text("comment"), Some(""));
        assert_eq!(data.text("entry_limit"), Some("DIVISION"));
        assert_eq!(
            data.num("useable_team_size"),
            Some(crate::menu::pes2012_usable_teams().len() as i64)
        );
    }

    #[test]
    fn pes2011_list_entries_carry_the_two_keys_its_table_requires() {
        let standings = Message::Competition(CompetitionUpdate::Answer(Box::new(
            CompetitionAnswer::Standings(vec![Standing {
                compe: OFFERS[0].compe,
                entrants: 0,
                round: 0,
            }]),
        )));
        let entry = |title| {
            let out = Pes2013Compe::enabled_for(title).render_world(&standings);
            out[0].list("compe_list").unwrap()[0].clone()
        };
        let e = entry(pes_proto::Title::Pes2011);
        assert_eq!(e.num("entry_limit_rank"), Some(0));
        assert_eq!(e.num("guest_count"), Some(0));
        assert_eq!(e.text("entry_limit"), Some("DIVISION"));
        assert_eq!(e.array("entry_limit_division").map(<[_]>::len), Some(6));
        let e = entry(pes_proto::Title::Pes2013);
        assert_eq!(e.text("entry_limit"), Some("SKILLLEVEL"));
        assert_eq!(e.num("entry_limit_rank"), None, "not a PES 2013 field");
        assert_eq!(e.num("guest_count"), None, "not a PES 2013 field");
    }

    #[test]
    fn every_name_is_one_the_client_has() {
        let names = include_str!("../../../corpus/pes2013/reference/command-names.txt");
        for command in
            COMMANDS
                .iter()
                .chain(&[WATCH_START, WATCH_START_TIME, WATCH_END_MATCH, WATCH_END])
        {
            assert!(names.lines().any(|l| l.trim() == *command), "{command}");
        }
    }

    #[test]
    fn a_small_cup_is_drawn_in_the_last_rounds_with_byes_before() {
        let mut record = CompetitionRecord::new(2, 4);
        for p in 1..=4 {
            record.entrants.push(pes_world::competition::Entrant {
                profile: ProfileId(p),
                name: format!("p{p}"),
                team: None,
                out: false,
                withdrawn: false,
            });
        }
        record.rounds.push(vec![
            Tie::new(ProfileId(1), ProfileId(2)),
            Tie::new(ProfileId(3), ProfileId(4)),
        ]);
        let m = tournament(&record);
        assert_eq!(m.text("match_count"), Some("MATCH_3"));
        let sizes: Vec<usize> = (1..=3)
            .map(|k| m.list(&format!("game_result_{k}")).expect("listed").len())
            .collect();
        assert_eq!(sizes, [8, 4, 2]);
        assert!(
            m.list("game_result_4").is_none(),
            "not required before its round"
        );
        let byes = m.list("game_result_1").unwrap();
        let held: Vec<i64> = byes.iter().map(|g| g.num("home_pid").unwrap()).collect();
        assert_eq!(held, [1, 0, 2, 0, 3, 0, 4, 0]);
        assert_eq!(m.list("game_result_3").unwrap()[1].num("away_pid"), Some(4));
    }

    #[test]
    fn the_end_of_qualifying_says_through_or_out() {
        for (qualified, kind) in [(true, "FINAL_ADVANCEMENT"), (false, "SECOND_ROUND_EXIT")] {
            let m = render(&CompetitionUpdate::QualifyingEnded {
                compe: 1,
                qualified,
            });
            assert_eq!(
                (m[0].command(), m[0].text("end_kind")),
                (Some(WATCH_END), Some(kind))
            );
        }
    }

    /// Every field `0x5b9730` reads, on every line: one missing drops the
    /// whole reply.
    #[test]
    fn a_qualifying_line_carries_every_field_the_client_reads() {
        let row = QualifyingRow {
            rank: 2,
            profile: ProfileId(7),
            name: "p7".into(),
            team: Some(CompetitionTeam {
                id: 101,
                name: "Team".into(),
                members: Vec::new(),
            }),
            played: 3,
            won: 1,
            drawn: 1,
            lost: 1,
            goals_for: 2,
            goals_against: 3,
            points: 4,
            qualifies: false,
        };
        let m = pre_results(2, 4, &[row], 1_790_000_000);
        for key in ["rank_num", "start_rank", "rank_count", "date"] {
            assert!(m.num(key).is_some(), "{key}");
        }
        assert_eq!(
            (m.num("rank_num"), m.num("start_rank"), m.num("rank_count")),
            (Some(1), Some(2), Some(4))
        );
        assert_eq!(m.text("compe_name"), Some("Four-Player Cup"));
        let line = &m.list("rank_list").unwrap()[0];
        for key in [
            "rank",
            "rank_by_team",
            "team_id",
            "pid",
            "win_count",
            "lose_count",
            "draw_count",
            "point",
            "score",
            "loss",
            "scorediff",
            "update_date",
            "rating",
            "ml_point",
            "continuous_win",
        ] {
            assert!(line.num(key).is_some(), "{key}");
        }
        assert_eq!(
            (
                line.text("is_qualifier"),
                line.text("name"),
                line.text("npid")
            ),
            (Some("NO"), Some("p7"), Some(""))
        );
        assert_eq!(
            (line.num("point"), line.num("scorediff")),
            (Some(4), Some(-1))
        );
        assert!(pre_results(9, 0, &[], 0)
            .text("compe_name")
            .is_some_and(|n| !n.is_empty()));
    }

    #[test]
    fn the_bracket_lists_the_playoff_in_seed_order() {
        let mut record = CompetitionRecord::new(2, 4);
        for p in 1..=4 {
            record.entrants.push(pes_world::competition::Entrant {
                profile: ProfileId(p),
                name: format!("p{p}"),
                team: None,
                out: p % 2 == 0,
                withdrawn: false,
            });
        }
        record.playoff = vec![ProfileId(3), ProfileId(1)];
        record
            .rounds
            .push(vec![Tie::new(ProfileId(3), ProfileId(1))]);
        let m = tournament(&record);
        assert_eq!(
            (m.text("match_count"), m.num("player_list_num")),
            (Some("MATCH_4"), Some(2))
        );
        let held: Vec<i64> = m
            .list("player_list")
            .unwrap()
            .iter()
            .map(|p| p.num("pid").unwrap())
            .collect();
        assert_eq!(held, [3, 1]);
        let last = &m.list("game_result_4").unwrap()[0];
        assert_eq!(
            (last.num("home_pid"), last.num("away_pid")),
            (Some(3), Some(1))
        );
    }

    /// `0x5c0520` reads `match_count` from the reply itself; a reply with it
    /// only inside the ties is rejected whole and the match scene loops.
    #[test]
    fn the_round_is_named_once_at_the_top_of_the_pairing() {
        let side = |p: i32| pes_world::competition::CompetitionSide {
            profile: ProfileId(p),
            name: format!("p{p}"),
            team: Some(CompetitionTeam {
                id: 100 + p as u16,
                name: format!("Team {p}"),
                members: Vec::new(),
            }),
            addresses: Default::default(),
        };
        let tie = CompetitionPairing {
            home: side(1),
            away: side(2),
            winner: None,
        };
        for (round, rounds_total, count) in
            [(1, 1, "MATCH_4"), (1, 2, "MATCH_3"), (2, 2, "MATCH_4")]
        {
            let m = playoff_match(round, rounds_total, std::slice::from_ref(&tie));
            assert_eq!(
                (m.text("match_count"), m.num("match_table_num")),
                (Some(count), Some(1))
            );
            let entry = &m.list("match_table").unwrap()[0];
            assert_eq!(entry.text("match_count"), None, "not read per tie");
            let (home, away) = (entry.record("home").unwrap(), entry.record("away").unwrap());
            assert_eq!((home.num("pid"), away.num("pid")), (Some(1), Some(2)));
            for key in ["name", "team_name"] {
                assert!(away.text(key).is_some_and(|v| !v.is_empty()), "{key}");
            }
            for key in ["host_addr", "reflexive_addr", "relayed_addr"] {
                assert!(away.record(key).is_some(), "{key}");
            }
            assert!(away.num("team_id").is_some() && away.num("ntl_nat_type").is_some());
        }
    }
    /// The types PES 2017's decoder for a command reads a key as, from
    /// `corpus/pes2017/reference/decoder-types.txt` (READ). A key it lists as
    /// `text` or `nested` is unpacked from its own bytes with no check of what
    /// arrived, so the wrong type is a wild read (OBSERVED for
    /// `CMD_GET_COMPLG_MYRESULTS`, which killed the client in `operator new`).
    fn pes2017_decoder_types(command: &str) -> std::collections::BTreeMap<String, String> {
        let file = include_str!("../../../corpus/pes2017/reference/decoder-types.txt");
        let class = {
            let words: Vec<String> = command
                .trim_start_matches("CMD_")
                .split('_')
                .map(|w| w[..1].to_string() + &w[1..].to_lowercase())
                .collect();
            format!("Cmd{}Result", words.concat())
        };
        let mut out = std::collections::BTreeMap::new();
        let mut inside = false;
        for line in file.lines() {
            if !line.starts_with(' ') {
                inside = line.trim() == class;
            } else if inside {
                if let Some((k, t)) = line.trim().split_once(": ") {
                    out.insert(k.to_string(), t.to_string());
                }
            }
        }
        out
    }

    fn type_problems(m: &KvMessage, out: &mut Vec<String>, command: &str) {
        use pes_proto::kv::KvValue;
        let types = pes2017_decoder_types(command);
        fn walk(
            m: &KvMessage,
            types: &std::collections::BTreeMap<String, String>,
            command: &str,
            out: &mut Vec<String>,
        ) {
            for (key, value) in m.iter() {
                // The envelope keys appear in every class's list because the
                // extractor also walks the request encoder; the envelope
                // layer, not the command's decoder, reads them.
                if matches!(key, "rqid" | "svrtype" | "client" | "msg") {
                    continue;
                }
                match (types.get(key).map(String::as_str), value) {
                    (Some("text"), KvValue::Text(_)) => {}
                    (Some("text"), _) => out.push(format!("{command}: {key} is read as text")),
                    (Some("nested"), KvValue::Record(_) | KvValue::List(_) | KvValue::Array(_)) => {
                    }
                    (Some("nested"), _) => {
                        out.push(format!("{command}: {key} is read as a nested document"))
                    }
                    _ => {}
                }
                match value {
                    KvValue::Record(r) => walk(r, types, command, out),
                    KvValue::List(l) => l.iter().for_each(|e| walk(e, types, command, out)),
                    _ => {}
                }
            }
        }
        walk(m, &types, command, out);
    }

    /// Every competition reply a PES 2017 client reads, as this server builds
    /// it and shapes it for that title, against the types its decoders read.
    #[test]
    fn pes2017_competition_replies_have_the_types_its_decoders_read() {
        let side = |p: i32| pes_world::competition::CompetitionSide {
            profile: ProfileId(p),
            name: format!("p{p}"),
            team: Some(CompetitionTeam {
                id: 100 + p as u16,
                name: format!("Team {p}"),
                members: Vec::new(),
            }),
            addresses: Default::default(),
        };
        let mut record = CompetitionRecord::new(2, 4);
        for p in 1..=4 {
            record.entrants.push(pes_world::competition::Entrant {
                profile: ProfileId(p),
                name: format!("p{p}"),
                team: None,
                out: false,
                withdrawn: false,
            });
        }
        record.playoff = vec![ProfileId(3), ProfileId(1)];
        let mut tie = Tie::new(ProfileId(3), ProfileId(1));
        tie.winner = Some(ProfileId(3));
        tie.home_goals = [1, 1, 0, 0, 0];
        tie.away_goals = [0, 1, 0, 0, 0];
        record.rounds.push(vec![tie]);
        let row = QualifyingRow {
            rank: 1,
            profile: ProfileId(7),
            name: "p7".into(),
            team: Some(CompetitionTeam {
                id: 101,
                name: "Team".into(),
                members: Vec::new(),
            }),
            played: 3,
            won: 1,
            drawn: 1,
            lost: 1,
            goals_for: 2,
            goals_against: 3,
            points: 4,
            qualifies: true,
        };
        let pairing = CompetitionPairing {
            home: side(1),
            away: side(2),
            winner: None,
        };
        let offer = Offer {
            compe: 2,
            name: "Four-Player Cup",
            capacity: 4,
            window: Some((0, i64::MAX / 2)),
        };
        let standing = Standing {
            compe: 2,
            entrants: 2,
            round: 1,
        };
        let mut replies = vec![
            list_entry(offer, standing, 0),
            info(offer, standing, 0),
            tournament(&record),
            playoff_match(1, 2, std::slice::from_ref(&pairing)),
            team_data(ProfileId(1), "p1", None),
            pre_results(2, 4, &[row], 1_790_000_000),
        ];
        for update in [
            CompetitionUpdate::PlayerCount { compe: 2, count: 2 },
            CompetitionUpdate::RoundStarting { compe: 2, round: 1 },
            CompetitionUpdate::MatchEnded {
                compe: 2,
                winner: ProfileId(3),
                draw: false,
                pk: true,
            },
            CompetitionUpdate::QualifyingEnded {
                compe: 2,
                qualified: true,
            },
            CompetitionUpdate::Ended {
                compe: 2,
                won: true,
            },
        ] {
            replies.extend(render(&update));
        }
        let mut problems = Vec::new();
        for mut reply in replies {
            compe_shapes(pes_proto::Title::Pes2017, &mut reply);
            let Some(command) = reply.text("msg").map(str::to_owned) else {
                continue;
            };
            type_problems(&reply, &mut problems, &command);
        }
        problems.sort();
        problems.dedup();
        assert!(problems.is_empty(), "{problems:#?}");
    }
}
