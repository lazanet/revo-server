//! PES 2013's community reads beyond the record and the member list: the
//! current community, seasons, results and rankings.
//!
//! # What the client reads
//!
//! OBSERVED (static, `pes13-online.bin`, read 2026-10-02). Each command has
//! its own request object in the community service; the reply dispatcher
//! (`0x565b00`..`0x5669d2`) first runs `0x59a770`, which reads `result` and
//! routes anything but NOERR to the command's error dialog, then the reader
//! named below. A reader that fails marks the request failed (state 2, error
//! 3). Lists are read element by element (`name[i]`, each element a record
//! re-parsed by the table codec `0xce5bc0`, every field required); a count of
//! 0 reads nothing, and every count above 100 fails. A record read with count
//! 1 is a one-element list on the wire (`season_info=[{...}]`) and required.
//!
//! Three records recur:
//!
//! - a season (`0x5a1b90`): `season`, `start_date`, `end_date`, u32;
//! - a tally (`0x5a33c0`): `win_count`, `draw_count`, `lose_count`, u32;
//! - a community's standing (`0x5a4950`): `commu_id` u32, `commu_name`,
//!   `commu_type` (table 0xb), `commu_division` (table 7), `season`,
//!   `season_rank`, `season_point`, `total_point`, `team_complete_rate` (u32),
//!   and `one_match_stats`, `mlo_match_stats`, `team_match_stats`, each one
//!   tally.
//!
//! | command | sender | reader | reads |
//! |---|---|---|---|
//! | `CMD_SET_CURRENT_COMMU` | `0x562af0` (`commu_id`) | `0x561620` | `result` |
//! | `CMD_RESET_CURRENT_COMMU` | `0x562bb0` | `0x561680` | `result` |
//! | `CMD_GET_MYCOMMUINFO` | `0x5638f0`, no fields | `0x563940` | `commu_info[0]` (the community record of `0x59e910`), `commu_my_stats[0]` tally, `season_info[0]` and `first_season_info[0]` seasons, `contribution_rank` u32 |
//! | `CMD_GET_COMMU_REMOVAL` | `0x5634c0`, no fields | `0x563520` | `is_removed` (`NO`/`YES`); missing fails and reads as `YES` |
//! | `CMD_GET_COMMU_TOTALRESULT` | `0x563b20` (`commu_id`, `season`); the session scene's `0x61c170` adds `pid` | `0x563b90`; `0x61c1f0` | `commu_data[0]` standing, then `season_info[0]`; the session scene accepts `ERR_DATANOTFOUND` (`0x61c64e`) |
//! | `CMD_GET_COMMU_CONTRIBUTIONRESULT` | `0x563d90` (`commu_id`, `season`) | `0x563e00` | `contribution_data[0]` (`0x5a5610`: `season`, `complete_num`, `evaluation_average` u32 and the three tallies), `season_info[0]` |
//! | `CMD_GET_COMMU_SEASONRESULTLIST` | `0x563fc0` (`start_index`) | `0x564020` | `commu_season_total_num` u32, `season_result_list_num` i32, `season_result_list[i]` (`season_rank`, `commu_division`, `season[0]`) |
//! | `CMD_GET_COMMU_CONTRIBUTIONLIST` | `0x5641d0` (`start_index`) | `0x564230` | `commu_season_total_num` u32, `contribution_season_list_num` i32, `contribution_season_list[i]` (`contribution_prize` table 0x1a, `contribution_rank`, `contribution_rate`, `season[0]`) |
//! | `CMD_GET_COMMU_TEAMCOMPLETEINFO` | `0x5643e0` (`league_category`, table 0x28) | `0x564450` | `league_num` u32, `team_list_num` i32, `league_name` (must not be empty), `team_list[i]` (`pid`, `name`, `team_id`) |
//! | `CMD_GET_COMMU_OVERALLRANKING` | `0x564670` (`commu_type`, `commu_division`, `start_index`) | `0x564740` | `rank_up`, `rank_down`, `total_rank_num` u32, `rank_list_num` i32, `rank_list[i]` (`commu_id`, `commu_name`, `total_point`, `rank`) |
//! | `CMD_GET_COMMU_TEAMRANK_TOP100` | `0x564960` (`commu_type`, `commu_division`) | `0x564a20` | `rank_list_num`, `rank_list[i]` (`commu_id`, `commu_name`, `win_average`), `season_info[0]` |
//! | `CMD_GET_COMMU_PLAYEREVALUATIONRANKING` | `0x564c00` | `0x564cc0` | `rank_list_num`, `rank_list[i]` (`pid`, `name`, `evalution_average`, the client's spelling) |
//! | `CMD_GET_COMMU_TOTALOVERALLRANKING` | `0x564e70` (`commu_type`) | `0x564f00` | as `OVERALLRANKING`'s list, without the three totals |
//! | `CMD_GET_COMMU_MATCH_RANK` | `0x5650b0` (`start_index`, `commu_id`) | `0x565130` | `total_rank_num` u32, `rank_list_num`, `rank_list[i]` (`pid`, `name`, `win_average`), `season_info[0]` |
//! | `CMD_GET_COMMU_CONTRIBUTIONRANKING` | `0x565330` (`start_index`) | `0x565390` | `total_rank_num`, `rank_list_num`, `rank_list[i]` (`rank`, `pid`, `name`, `contribution_rate`), `season_info[0]` |
//! | `CMD_GET_COMMU_SEASONINFO` | session scene `0x61c020`, no fields | `0x61c060` | `season_info[0]` |
//!
//! `team_match_stats` is the community's Inter Community Match tally
//! (`crate::pes2013_commu_stats::inter_community_tally`) in a standing, and
//! the asker's own in a contribution. READ: the session scene (`0x61c1f0`)
//! keeps the three numbers at `+0x88` of the standing `0x5a4950` reads,
//! which is `team_match_stats` (its third tally, after `one_match_stats` at
//! `+0x70` and `mlo_match_stats` at `+0x7c`), as the Season row's W D L of an
//! Inter Community Match session's screen. INFERRED: that `team_match` is
//! the team-rank (Inter Community) match, from the name and that screen.
//!
//! # What this server answers
//!
//! CHOSEN, since the World keeps no community seasons, points, divisions or
//! contributions:
//!
//! - One season, [`SEASON`], running through 2026. No season has ended, so
//!   the past-season lists are empty.
//! - The current community is the one the client last set
//!   (`CMD_SET_CURRENT_COMMU`), per connection; its record is the one the
//!   joined list or the community record last carried for it (every login
//!   asks for the joined list), or a home city's.
//! - A player's own tally in a community is their record against its other
//!   members, as the versus results count it (`crate::pes2013_commu_stats`:
//!   every finished match). The member match ranking ranks members by that
//!   tally's `win_average`, wins per hundred games (CHOSEN scale), then by
//!   wins.
//! - A community's tallies, points, division and season rank, every ranking
//!   between communities and each member's contribution come from
//!   `crate::pes2013_commu_standings`, which says what is chosen there. A
//!   ranking board asks for communities of one type (and, but for
//!   `CMD_GET_COMMU_TOTALOVERALLRANKING`, one division); the board lists them
//!   by points (`OVERALLRANKING`, `TOTALOVERALLRANKING`), by `win_average`,
//!   the Inter Community Match win rate in hundredths of a percent (0 for
//!   every community until those results are kept), then by 1 VS 1 wins
//!   (`TEAMRANK_TOP100`), or lists their members by team-rank evaluation
//!   (`PLAYEREVALUATIONRANKING`: `evalution_average` is the average of the
//!   evaluations a player sent, times 100 as sent, `crate::pes2013_teamrank`,
//!   0 for none). `rank_up` and `rank_down` are 0: no promotion or relegation
//!   line, since a division follows points and not places.
//! - Group Completion is `crate::pes2013_commu_completion`: `complete_num`
//!   (the community record's, and a member's in `CONTRIBUTIONRESULT`) counts
//!   the teams unlocked by Ranking Match wins, and a page lists the current
//!   community's league with each team's unlocker. A league's teams come
//!   from the operator's install (`[pes2013] game_dir`); without one every
//!   page is empty (the client's "Unable to access database."), and
//!   `team_complete_rate` is the unlocked share of every known team in
//!   hundredths of a percent (READ scale, `completion::complete_rate`), 0
//!   without an install. `league_num` is 20, the size
//!   of enum table 0x28 (`PREMIER` .. `AFC_NATION`), INFERRED as the number
//!   of leagues the scene pages through.
//! - `CMD_GET_COMMU_REMOVAL` is always `NO`: SEAM, the World does not
//!   remember that a player was expelled until they have been told.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, OnceLock};

use pes_proto::KvMessage;
use pes_world::ConnId;

use crate::envelope::{self, ResultCode};
use crate::pes2013_commu_completion as completion;
use crate::pes2013_commu_standings as standings;
use crate::pes2013_commu_stats::{self, Tally};
use crate::player_settings::PlayerSettings;

pub const SET_CURRENT: &str = "CMD_SET_CURRENT_COMMU";
pub const RESET_CURRENT: &str = "CMD_RESET_CURRENT_COMMU";
pub const MYCOMMUINFO: &str = "CMD_GET_MYCOMMUINFO";
pub const REMOVAL: &str = "CMD_GET_COMMU_REMOVAL";
/// PES 2012's form of [`REMOVAL`], a watch on one community (`commu_id`,
/// OBSERVED, sent right after selecting a new community). Its reply parser is
/// not read; INFERRED to read `is_removed` as PES 2013's does. A refusal ends
/// the session ("An error has occurred.", OBSERVED).
pub const WATCH_REMOVAL: &str = "CMD_REQWATCH_COMMU_REMOVAL";
/// PES 2012's count of what is going on in the current community, asked on
/// entering it. READ (parser after the send at `0x553f6a`): four u32,
/// `match_room_count`, `legends_room_count`, `versus_match_member_count`
/// and `league_count`. A refusal ends the session (OBSERVED). SEAM: all 0;
/// the rooms in the community's lobby are in the World but not asked for.
pub const MODE_COUNT: &str = "CMD_GET_COMMU_MODE_COUNT_INFO";
/// The commands only PES 2012 sends.
pub const PES2012_ONLY: &[&str] = &[WATCH_REMOVAL, MODE_COUNT];
pub const TOTALRESULT: &str = "CMD_GET_COMMU_TOTALRESULT";
pub const CONTRIBUTIONRESULT: &str = "CMD_GET_COMMU_CONTRIBUTIONRESULT";
pub const SEASONRESULTLIST: &str = "CMD_GET_COMMU_SEASONRESULTLIST";
pub const CONTRIBUTIONLIST: &str = "CMD_GET_COMMU_CONTRIBUTIONLIST";
pub const TEAMCOMPLETEINFO: &str = "CMD_GET_COMMU_TEAMCOMPLETEINFO";
pub const OVERALLRANKING: &str = "CMD_GET_COMMU_OVERALLRANKING";
pub const TEAMRANK_TOP100: &str = "CMD_GET_COMMU_TEAMRANK_TOP100";
pub const PLAYEREVALUATIONRANKING: &str = "CMD_GET_COMMU_PLAYEREVALUATIONRANKING";
pub const TOTALOVERALLRANKING: &str = "CMD_GET_COMMU_TOTALOVERALLRANKING";
pub const MATCH_RANK: &str = "CMD_GET_COMMU_MATCH_RANK";
pub const CONTRIBUTIONRANKING: &str = "CMD_GET_COMMU_CONTRIBUTIONRANKING";
pub const SEASONINFO: &str = "CMD_GET_COMMU_SEASONINFO";

/// Every command answered here.
pub const COMMANDS: &[&str] = &[
    SET_CURRENT,
    RESET_CURRENT,
    MYCOMMUINFO,
    REMOVAL,
    WATCH_REMOVAL,
    MODE_COUNT,
    TOTALRESULT,
    CONTRIBUTIONRESULT,
    SEASONRESULTLIST,
    CONTRIBUTIONLIST,
    TEAMCOMPLETEINFO,
    OVERALLRANKING,
    TEAMRANK_TOP100,
    PLAYEREVALUATIONRANKING,
    TOTALOVERALLRANKING,
    MATCH_RANK,
    CONTRIBUTIONRANKING,
    SEASONINFO,
];

/// Answered in shape with nothing behind them (see the module note).
pub const EMPTY_FOR_WANT_OF_STATE: &[&str] = &[REMOVAL, TEAMCOMPLETEINFO];

/// The leagues Group Completion pages through: enum table 0x28's size.
/// OBSERVED size, INFERRED meaning.
pub const LEAGUES: i64 = 20;

/// The one season: number, start and end (Unix seconds, 2026-01-01 and
/// 2027-01-01 UTC). CHOSEN.
pub const SEASON: (i64, i64, i64) = (1, 1_767_225_600, 1_798_761_600);

/// The most entries a list carries: every reader here refuses a count above
/// 100. OBSERVED.
pub const LIST_MAX: usize = 100;

#[derive(Default)]
struct State {
    /// The community each connection last set as current.
    current: HashMap<ConnId, i64>,
    /// Community records as the client was last sent them, by `commu_id`.
    records: HashMap<i64, KvMessage>,
    /// The communities each connection is known to be in: its last joined
    /// list, kept current by what the World says about creating, joining and
    /// leaving. A connection that was never sent a list has no entry.
    joined: HashMap<ConnId, HashSet<i64>>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Keep every community record a reply carries (`clist`, `commu_info`), so
/// the current community can be described without asking the World again.
pub fn remember_records(reply: &KvMessage) {
    let mut state = state();
    for key in ["clist", "commu_info"] {
        for record in reply.list(key).unwrap_or_default() {
            if let Some(id) = record.num("commu_id") {
                state.records.insert(id, record.clone());
            }
        }
    }
}

/// The community `conn` last made current.
pub fn current_of(conn: ConnId) -> Option<i64> {
    state().current.get(&conn).copied()
}

/// The owner (`owner_info[0].pid`) of `commu_id` as its record was last sent.
pub fn owner_of(commu_id: i64) -> Option<i64> {
    state()
        .records
        .get(&commu_id)?
        .list("owner_info")?
        .first()?
        .num("pid")
}

/// Keep which communities `conn` is in, from a reply sent to it. Only the
/// joined list says so in full.
pub fn remember_joined(conn: ConnId, reply: &KvMessage) {
    if reply.command() != Some("CMD_GET_JOINEDCOMMULIST") {
        return;
    }
    let ids = reply
        .list("clist")
        .unwrap_or_default()
        .iter()
        .filter_map(|record| record.num("commu_id"))
        .collect();
    state().joined.insert(conn, ids);
}

/// Keep `conn`'s joined set current between two joined lists: a community the
/// World just created or admitted it to is in, and one it left or disbanded
/// is out. A home city is never removed; nobody can leave one.
pub fn note_membership(conn: ConnId, message: &pes_world::command::Message) {
    use pes_world::command::Message;
    let mut state = state();
    let Some(set) = state.joined.get_mut(&conn) else {
        return;
    };
    match message {
        Message::GroupCreated { group } | Message::GroupEntered { group } => {
            set.insert(i64::from(group.0));
        }
        Message::GroupLeft | Message::GroupDisbanded => {
            set.retain(|id| crate::pes2013_commu::default_commu_city(*id).is_some());
        }
        _ => {}
    }
}

/// Whether `conn` may make `commu_id` its current community.
///
/// CHOSEN: a connection the World has not listed communities for yet (the
/// client asks at every login, so only a probe is in that state) may set any,
/// as before. Otherwise only a community it is in, or the home city it has
/// just chosen, which the joined list has not carried yet.
fn may_switch_to(asker: &Asker, conn: ConnId, commu_id: i64) -> bool {
    let own_city = asker
        .player
        .and_then(|p| {
            asker
                .store
                .field(p, crate::pes2013_commu::DEFAULT_COMMU_KEY, "city_id")
        })
        .and_then(|c| c.parse::<i64>().ok())
        .map(|city| crate::pes2013_commu::DEFAULT_COMMU_BASE + city);
    if own_city == Some(commu_id) {
        return true;
    }
    state()
        .joined
        .get(&conn)
        .is_none_or(|set| set.contains(&commu_id))
}

/// The context the reads need: who is asking and where their records are.
pub struct Asker<'a> {
    pub conn: Option<ConnId>,
    pub player: Option<i64>,
    pub store: &'a PlayerSettings,
    /// A home city's record, for a current community that is one.
    pub city_record: &'a dyn Fn(i64) -> Option<KvMessage>,
}

fn season(number: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("season", number);
    m.set_num("start_date", SEASON.1);
    m.set_num("end_date", SEASON.2);
    m
}

fn tally(t: Tally) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("win_count", t.win);
    m.set_num("draw_count", t.draw);
    m.set_num("lose_count", t.lose);
    m
}

/// Wins per hundred games. CHOSEN scale.
fn win_average(t: Tally) -> i64 {
    standings::win_average(t)
}

fn number(request: &KvMessage, key: &str) -> Option<i64> {
    request
        .num(key)
        .or_else(|| request.text(key)?.trim().parse().ok())
}

/// A community's standing (`0x5a4950`): its record where one is known, its
/// numbers from `crate::pes2013_commu_standings`.
fn standing(store: &PlayerSettings, commu_id: i64, record: Option<&KvMessage>) -> KvMessage {
    let known = standings::standing_of(store, commu_id);
    let mut m = KvMessage::new();
    m.set_num("commu_id", commu_id);
    let name = known
        .as_ref()
        .map(|s| s.name.as_str())
        .filter(|n| !n.is_empty());
    m.set_text(
        "commu_name",
        name.or_else(|| record.and_then(|r| r.text("commu_name")))
            .unwrap_or(""),
    );
    let kind = known.as_ref().map(|s| s.commu_type);
    m.set_text(
        "commu_type",
        kind.or_else(|| record.and_then(|r| r.text("commu_type")))
            .unwrap_or("OWNER_COMMU"),
    );
    let division = known.as_ref().map(|s| s.division);
    m.set_text(
        "commu_division",
        division
            .or_else(|| record.and_then(|r| r.text("commu_division")))
            .unwrap_or("DIVISION_NO"),
    );
    m.set_num("season", SEASON.0);
    m.set_num("season_rank", known.as_ref().map_or(0, |s| s.rank as i64));
    m.set_num("season_point", known.as_ref().map_or(0, |s| s.points));
    m.set_num("total_point", known.as_ref().map_or(0, |s| s.points));
    m.set_num(
        "team_complete_rate",
        completion::complete_rate(store, commu_id),
    );
    m.set_list(
        "one_match_stats",
        vec![tally(known.as_ref().map(|s| s.tally).unwrap_or_default())],
    );
    m.set_list("mlo_match_stats", vec![tally(Tally::default())]);
    m.set_list(
        "team_match_stats",
        vec![tally(pes2013_commu_stats::inter_community_tally(
            store, commu_id,
        ))],
    );
    m
}

/// The standing fields a community record (`0x59e910`) ends with, filled in
/// from the standings: its division, its place, its 1 VS 1 games, its Inter
/// Community Matches and their `win_average` (hundredths of a percent, see
/// [`standings::Standing::win_average`]), and its multi-player free matches
/// (`crate::pes2013_commu_stats::team_free_matches`). Its multi-player free
/// matches, Group Completion and Inter Community Matches are counted for any
/// community; one not yet in the standings keeps what the record had for the
/// rest.
pub fn fill_record(store: &PlayerSettings, record: &mut KvMessage) {
    fill_from(store, &standings::standings(store), record);
}

fn fill_from(store: &PlayerSettings, all: &[standings::Standing], record: &mut KvMessage) {
    let Some(id) = record.num("commu_id") else {
        return;
    };
    record.set_num(
        "team_free_match_num",
        pes2013_commu_stats::team_free_matches(store, id),
    );
    record.set_num("complete_num", completion::complete_num(store, id));
    let inter = pes2013_commu_stats::inter_community_tally(store, id);
    record.set_num("team_rank_match_num", inter.win + inter.draw + inter.lose);
    record.set_num("win_average", standings::hundredths_won(inter));
    let Some(s) = all.iter().find(|s| s.commu_id == id) else {
        return;
    };
    record.set_text("commu_division", s.division);
    record.set_num("commu_total_rank", s.rank as i64);
    record.set_num(
        "one_free_match_num",
        s.tally.win + s.tally.draw + s.tally.lose,
    );
}

/// Every community record a reply carries, filled in as [`fill_record`] does.
pub fn fill_records(store: &PlayerSettings, reply: &mut KvMessage) {
    let mut all = None;
    for key in ["clist", "commu_info", "commu_list"] {
        let Some(list) = reply.list(key).map(<[KvMessage]>::to_vec) else {
            continue;
        };
        let all = all.get_or_insert_with(|| standings::standings(store));
        let filled = list
            .into_iter()
            .map(|mut r| {
                fill_from(store, all, &mut r);
                r
            })
            .collect();
        reply.set_list(key, filled);
    }
}

/// A ranking board's communities: those of the type asked for and, when one
/// is named, the division, best first.
fn board(
    store: &PlayerSettings,
    request: &KvMessage,
    by_division: bool,
) -> Vec<standings::Standing> {
    let kind = request.text("commu_type").unwrap_or("OWNER_COMMU");
    let division = request.text("commu_division").filter(|_| by_division);
    standings::standings(store)
        .into_iter()
        .filter(|s| s.commu_type == kind && division.is_none_or(|d| s.division == d))
        .collect()
}

fn page<T>(rows: Vec<T>, request: &KvMessage) -> Vec<T> {
    let start = number(request, "start_index").unwrap_or(0).max(0) as usize;
    rows.into_iter().skip(start).take(LIST_MAX).collect()
}

/// One `rank_list` element of the points boards (`0x5a01f0`).
fn points_row(rank: usize, s: &standings::Standing) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("commu_id", s.commu_id);
    m.set_text("commu_name", &s.name);
    m.set_num("total_point", s.points);
    m.set_num("rank", rank as i64);
    m
}

/// The record of `commu_id` as last sent, or a home city's.
fn record_of(asker: &Asker, commu_id: i64) -> Option<KvMessage> {
    if crate::pes2013_commu::default_commu_city(commu_id).is_some() {
        return (asker.city_record)(commu_id);
    }
    state().records.get(&commu_id).cloned()
}

/// The answer to one of [`COMMANDS`], or `None` for any other command.
pub fn answer(request: &KvMessage, asker: &Asker) -> Option<KvMessage> {
    let command = request.command()?;
    if !COMMANDS.contains(&command) {
        return None;
    }
    let mut reply = envelope::reply_to(request, ResultCode::NoErr);
    let seasons = |reply: &mut KvMessage| {
        reply.set_list("season_info", vec![season(SEASON.0)]);
    };
    match command {
        SET_CURRENT => {
            if let (Some(conn), Some(id)) = (asker.conn, number(request, "commu_id")) {
                // Refused with the client's own name for it
                // (`command-errors.txt`), and the current community stays
                // where it was, so a switch to a community the player is not
                // in (RT/R2 on the match screen) never leaves them in none.
                if !may_switch_to(asker, conn, id) {
                    reply.set_text(envelope::RESULT, "ERR_NOTJOINEDCOMMU");
                    return Some(reply);
                }
                state().current.insert(conn, id);
            }
        }
        RESET_CURRENT => {
            if let Some(conn) = asker.conn {
                state().current.remove(&conn);
            }
        }
        MYCOMMUINFO => {
            let current = asker.conn.and_then(|c| state().current.get(&c).copied());
            let Some((id, record)) = current.and_then(|id| Some((id, record_of(asker, id)?)))
            else {
                // The client's own name for a community it is not in.
                reply.set_text(envelope::RESULT, "ERR_NOTJOINEDCOMMU");
                return Some(reply);
            };
            let mine = asker
                .player
                .map(|p| pes2013_commu_stats::community_tally(asker.store, p, id));
            let contribution_rank = asker
                .player
                .zip(standings::standing_of(asker.store, id))
                .and_then(|(p, s)| {
                    standings::contributions(asker.store, &s)
                        .into_iter()
                        .find(|c| c.pid == p)
                })
                .map_or(0, |c| c.rank as i64);
            let mut record = record;
            fill_record(asker.store, &mut record);
            reply.set_list("commu_info", vec![record]);
            reply.set_list("commu_my_stats", vec![tally(mine.unwrap_or_default())]);
            seasons(&mut reply);
            reply.set_list("first_season_info", vec![season(SEASON.0)]);
            reply.set_num("contribution_rank", contribution_rank);
        }
        REMOVAL | WATCH_REMOVAL => {
            reply.set_text("is_removed", "NO");
        }
        MODE_COUNT => {
            for key in [
                "match_room_count",
                "legends_room_count",
                "versus_match_member_count",
                "league_count",
            ] {
                reply.set_num(key, 0);
            }
        }
        TOTALRESULT => {
            let id = number(request, "commu_id").unwrap_or(0);
            reply.set_list(
                "commu_data",
                vec![standing(asker.store, id, record_of(asker, id).as_ref())],
            );
            seasons(&mut reply);
        }
        CONTRIBUTIONRESULT => {
            // The asker's own part in the community the request names.
            let own = asker
                .player
                .map(|p| pes2013_commu_stats::total_tally(asker.store, p))
                .unwrap_or_default();
            let evaluation = asker
                .player
                .and_then(|p| crate::pes2013_teamrank::evaluation_average(asker.store, p))
                .unwrap_or(0);
            let mut data = KvMessage::new();
            data.set_num("season", number(request, "season").unwrap_or(SEASON.0));
            let commu = number(request, "commu_id").unwrap_or(0);
            let mine = asker.player.map_or(0, |p| {
                completion::member_complete_num(asker.store, commu, p)
            });
            data.set_num("complete_num", mine);
            data.set_num("evaluation_average", evaluation);
            data.set_list("one_match_stats", vec![tally(own)]);
            data.set_list("mlo_match_stats", vec![tally(Tally::default())]);
            let inter = asker
                .player
                .map(|p| pes2013_commu_stats::member_inter_community_tally(asker.store, p, commu))
                .unwrap_or_default();
            data.set_list("team_match_stats", vec![tally(inter)]);
            reply.set_list("contribution_data", vec![data]);
            seasons(&mut reply);
        }
        SEASONRESULTLIST => {
            reply.set_num("commu_season_total_num", 0);
            reply.set_num("season_result_list_num", 0);
            reply.set_list("season_result_list", Vec::new());
        }
        CONTRIBUTIONLIST => {
            reply.set_num("commu_season_total_num", 0);
            reply.set_num("contribution_season_list_num", 0);
            reply.set_list("contribution_season_list", Vec::new());
        }
        TEAMCOMPLETEINFO => {
            // Required and not empty; the league asked about is the only name
            // there is for it here.
            let league = request
                .text("league_category")
                .filter(|l| !l.is_empty())
                .unwrap_or("OTHER_EU");
            let current = asker.conn.and_then(|c| state().current.get(&c).copied());
            let teams = current
                .map(|id| completion::team_list(asker.store, id, league))
                .unwrap_or_default();
            reply.set_num("league_num", LEAGUES);
            reply.set_num("team_list_num", teams.len() as i64);
            reply.set_text("league_name", league);
            reply.set_list("team_list", teams);
        }
        OVERALLRANKING | TOTALOVERALLRANKING => {
            let listed = board(asker.store, request, command == OVERALLRANKING);
            let total = listed.len();
            let start = number(request, "start_index").unwrap_or(0).max(0) as usize;
            let rows: Vec<KvMessage> = page(listed, request)
                .iter()
                .enumerate()
                .map(|(i, s)| points_row(start + i + 1, s))
                .collect();
            if command == OVERALLRANKING {
                reply.set_num("rank_up", 0);
                reply.set_num("rank_down", 0);
                reply.set_num("total_rank_num", total as i64);
            }
            reply.set_num("rank_list_num", rows.len() as i64);
            reply.set_list("rank_list", rows);
        }
        TEAMRANK_TOP100 => {
            let mut listed = board(asker.store, request, true);
            listed.sort_by(|a, b| {
                (
                    std::cmp::Reverse(a.win_average()),
                    std::cmp::Reverse(a.tally.win),
                    a.commu_id,
                )
                    .cmp(&(
                        std::cmp::Reverse(b.win_average()),
                        std::cmp::Reverse(b.tally.win),
                        b.commu_id,
                    ))
            });
            let rows: Vec<KvMessage> = listed
                .iter()
                .take(LIST_MAX)
                .map(|s| {
                    let mut m = KvMessage::new();
                    m.set_num("commu_id", s.commu_id);
                    m.set_text("commu_name", &s.name);
                    m.set_num("win_average", s.win_average());
                    m
                })
                .collect();
            reply.set_num("rank_list_num", rows.len() as i64);
            reply.set_list("rank_list", rows);
            seasons(&mut reply);
        }
        PLAYEREVALUATIONRANKING => {
            let mut players: Vec<(i64, String, i64)> = Vec::new();
            for s in board(asker.store, request, true) {
                for (pid, name) in s.members {
                    if players.iter().all(|(p, _, _)| *p != pid) {
                        let average = crate::pes2013_teamrank::evaluation_average(asker.store, pid)
                            .unwrap_or(0);
                        players.push((pid, name, average));
                    }
                }
            }
            players.sort_by_key(|a| (std::cmp::Reverse(a.2), a.0));
            let rows: Vec<KvMessage> = players
                .into_iter()
                .take(LIST_MAX)
                .map(|(pid, name, average)| {
                    let mut m = KvMessage::new();
                    m.set_num("pid", pid);
                    m.set_text("name", &name);
                    m.set_num("evalution_average", average);
                    m
                })
                .collect();
            reply.set_num("rank_list_num", rows.len() as i64);
            reply.set_list("rank_list", rows);
        }
        CONTRIBUTIONRANKING => {
            // The asker's current community.
            let current = asker.conn.and_then(|c| state().current.get(&c).copied());
            let members = current
                .and_then(|id| standings::standing_of(asker.store, id))
                .map(|s| standings::contributions(asker.store, &s))
                .unwrap_or_default();
            let total = members.len();
            let rows: Vec<KvMessage> = page(members, request)
                .into_iter()
                .map(|c| {
                    let mut m = KvMessage::new();
                    m.set_num("rank", c.rank as i64);
                    m.set_num("pid", c.pid);
                    m.set_text("name", &c.name);
                    m.set_num("contribution_rate", c.rate);
                    m
                })
                .collect();
            reply.set_num("total_rank_num", total as i64);
            reply.set_num("rank_list_num", rows.len() as i64);
            reply.set_list("rank_list", rows);
            seasons(&mut reply);
        }
        MATCH_RANK => {
            let id = number(request, "commu_id").unwrap_or(0);
            let mut rows: Vec<(i64, String, Tally)> = pes2013_commu_stats::members(asker.store, id)
                .into_iter()
                .map(|(pid, name)| {
                    (
                        pid,
                        name,
                        pes2013_commu_stats::community_tally(asker.store, pid, id),
                    )
                })
                .collect();
            rows.sort_by(|a, b| {
                (win_average(b.2), b.2.win)
                    .cmp(&(win_average(a.2), a.2.win))
                    .then(a.0.cmp(&b.0))
            });
            let total = rows.len();
            let start = number(request, "start_index").unwrap_or(0).max(0) as usize;
            let page: Vec<KvMessage> = rows
                .into_iter()
                .skip(start)
                .take(LIST_MAX)
                .map(|(pid, name, t)| {
                    let mut m = KvMessage::new();
                    m.set_num("pid", pid);
                    m.set_text("name", &name);
                    m.set_num("win_average", win_average(t));
                    m
                })
                .collect();
            reply.set_num("total_rank_num", total as i64);
            reply.set_num("rank_list_num", page.len() as i64);
            reply.set_list("rank_list", page);
            seasons(&mut reply);
        }
        SEASONINFO => seasons(&mut reply),
        _ => return None,
    }
    Some(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, 1);
        m
    }

    fn asker<'a>(
        store: &'a PlayerSettings,
        conn: u64,
        none: &'a dyn Fn(i64) -> Option<KvMessage>,
    ) -> Asker<'a> {
        Asker {
            conn: Some(ConnId(conn)),
            player: Some(1),
            store,
            city_record: none,
        }
    }

    /// The current community is described from the record the client was
    /// last sent for it, and a player with none set is told so.
    #[test]
    fn my_community_is_the_current_one() {
        let store = PlayerSettings::default();
        let none = |_| None;
        let me = asker(&store, 77_001, &none);
        let refused = answer(&request(MYCOMMUINFO), &me).unwrap();
        assert_eq!(refused.text(envelope::RESULT), Some("ERR_NOTJOINEDCOMMU"));

        let mut record = KvMessage::new();
        record
            .set_num("commu_id", 77_001)
            .set_text("commu_name", "Club");
        let mut joined = KvMessage::new();
        joined.set_list("clist", vec![record]);
        remember_records(&joined);
        let mut set = request(SET_CURRENT);
        set.set_num("commu_id", 77_001);
        answer(&set, &me).unwrap();
        let mine = answer(&request(MYCOMMUINFO), &me).unwrap();
        assert_eq!(mine.text(envelope::RESULT), Some("NOERR"));
        assert_eq!(
            mine.list("commu_info").unwrap()[0].text("commu_name"),
            Some("Club")
        );
        for key in ["commu_my_stats", "season_info", "first_season_info"] {
            assert_eq!(mine.list(key).map(<[KvMessage]>::len), Some(1), "{key}");
        }
        assert_eq!(mine.num("contribution_rank"), Some(0));
    }

    /// Every read sends each field its reader requires.
    /// The handler's own list holds every read, so none is left to the
    /// catalog.
    #[test]
    fn every_read_is_claimed_by_the_community_handler() {
        for command in COMMANDS {
            assert!(
                crate::pes2013_commu::COMMANDS.contains(command),
                "{command}"
            );
        }
    }

    #[test]
    fn each_read_carries_its_readers_required_fields() {
        let store = PlayerSettings::default();
        let none = |_| None;
        let me = asker(&store, 77_002, &none);
        let required: &[(&str, &[&str])] = &[
            (REMOVAL, &["is_removed"]),
            (TOTALRESULT, &["commu_data", "season_info"]),
            (CONTRIBUTIONRESULT, &["contribution_data", "season_info"]),
            (
                SEASONRESULTLIST,
                &["commu_season_total_num", "season_result_list_num"],
            ),
            (
                CONTRIBUTIONLIST,
                &["commu_season_total_num", "contribution_season_list_num"],
            ),
            (
                TEAMCOMPLETEINFO,
                &["league_num", "team_list_num", "league_name"],
            ),
            (
                OVERALLRANKING,
                &["rank_up", "rank_down", "total_rank_num", "rank_list_num"],
            ),
            (TEAMRANK_TOP100, &["rank_list_num", "season_info"]),
            (PLAYEREVALUATIONRANKING, &["rank_list_num"]),
            (TOTALOVERALLRANKING, &["rank_list_num"]),
            (
                MATCH_RANK,
                &["total_rank_num", "rank_list_num", "season_info"],
            ),
            (
                CONTRIBUTIONRANKING,
                &["total_rank_num", "rank_list_num", "season_info"],
            ),
            (SEASONINFO, &["season_info"]),
        ];
        for (command, fields) in required {
            let reply = answer(&request(command), &me).unwrap();
            for field in *fields {
                assert!(reply.get(field).is_some(), "{command} must send {field}");
            }
        }
        let data = answer(&request(TOTALRESULT), &me).unwrap();
        let standing = &data.list("commu_data").unwrap()[0];
        for key in [
            "commu_id",
            "commu_name",
            "commu_type",
            "commu_division",
            "season",
            "season_rank",
            "season_point",
            "total_point",
            "team_complete_rate",
            "one_match_stats",
            "mlo_match_stats",
            "team_match_stats",
        ] {
            assert!(standing.get(key).is_some(), "commu_data must carry {key}");
        }
        assert!(!answer(&request(TEAMCOMPLETEINFO), &me)
            .unwrap()
            .text("league_name")
            .unwrap()
            .is_empty());
    }
}
