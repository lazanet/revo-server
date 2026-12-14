//! A PES 2013 room match as the server sees it: reports in, one result out.
//!
//! The two clients start and play the match between themselves. The server is
//! told what happens and has one duty back: at the end, `CMD_WATCH_GAMEADDPOINT`
//! to both players, carrying the winner and why the match ended. Without it the
//! post-match scene skips the points screen after 4 s, and with no result at all
//! for 10 s the client abandons the match.
//!
//! Evidence, OBSERVED (static) from a dump of the running client unless marked:
//!
//! - The in-game event machine (`0x6460f0`) sends each report and treats any
//!   reply but `result="NOERR"` as fatal: it sends `CMD_SEND_ABNORMALEND
//!   reason="UNKNOWN"` and stops. So every report is acknowledged directly by
//!   the catalog, and what the World makes of it travels as a side effect.
//! - `CMD_CHANGE_GAMEPHASE phase=` one of ENTRY 1ST BREAK1 2ND BREAK2 EX1ST
//!   BREAK3 EX2ND BREAK4 PK END, sent by the host. A played match sent 1ST,
//!   BREAK1, 2ND, END (observed live, 2026-09-26).
//! - `CMD_ADD_SCORE goal_side=HOME|AWAY` (plus the scorer and assist), host.
//!   An own goal is `goal_side` opposite `goal_player_side`; it still counts for
//!   `goal_side`.
//! - `CMD_SET_GAMEMEMBERENV envlist=[{sideLeader,side,pid}]`, host, before
//!   kickoff (observed live).
//! - `CMD_SEND_GIVEUP pid=`, from the player who gives up.
//! - `CMD_SET_INJURYGAMEEND side=`: the side that still has players, which wins
//!   (INFERRED from the client's own result dialogs).
//! - `CMD_SET_FORFEITEDGAMEEND`, no fields, from the player whose opponent was
//!   lost; that player wins.
//! - `CMD_SEND_ABNORMALEND reason=`: no winner.
//! - `CMD_SET_GAMETEAM home_team_id= away_team_id=`, host, before kickoff:
//!   the game's team ids, integers (`docs/pes2013-in-match.md`). PES 2021
//!   sends the same command with the same fields from both clients (observed
//!   live, 2026-09-26, `home_team_id=174,away_team_id=174`).
//! - `CMD_WATCH_GAMEADDPOINT` (parser `0x5c4080`): `result` must be NOERR;
//!   `winner_side` WINNER_NONE / WINNER_HOME / WINNER_AWAY; `gameend_reason`
//!   NORMAL_END / DISCONN_FORFEITED / OWNGOAL / NORMAL_FORFEITED / NOGAME /
//!   GIVEUP; `player_count` int32, then `player_list` with each player's points
//!   and rating, which may be empty. Filled from the World's standings
//!   (`pes_world::standings`), whose rules are chosen.

use pes_proto::KvMessage;
use pes_world::command::{MatchEndReason, MatchReport};
use pes_world::ids::wire_pid;
use pes_world::ids::ProfileId;
use pes_world::model::{Period, Side};
use pes_world::standings::ResultLine;

/// Commands whose content the World keeps.
///
/// Seam: `CMD_ADD_FOUL` (cards, injuries) is acknowledged and not kept, and
/// `CMD_SET_GAMETEAM` is taken from whichever member sends it. The client
/// sends both from the host (`docs/pes2013-in-match.md`); whether a team
/// match's host is always a side's leader is not read, so no sender is
/// refused (chosen default). The sides themselves follow the leader the host
/// marks in `CMD_SET_GAMEMEMBERENV`.
const REPORTS: &[&str] = &[
    "CMD_SET_GAMEMEMBERENV",
    "CMD_CHANGE_GAMEPHASE",
    "CMD_ADD_SCORE",
    "CMD_SEND_GIVEUP",
    "CMD_SET_INJURYGAMEEND",
    "CMD_SET_FORFEITEDGAMEEND",
    "CMD_SEND_ABNORMALEND",
    "CMD_SET_GAMETEAM",
    "CMD_LEAVE_GAME",
];

pub fn reports(command: &str) -> bool {
    REPORTS.contains(&command)
}

fn side(text: Option<&str>) -> Option<Side> {
    match text? {
        "HOME" => Some(Side::Home),
        "AWAY" => Some(Side::Away),
        _ => None,
    }
}

/// What a report says, or `None` for one that changes nothing the World keeps
/// (a break between periods, an unknown phase).
pub fn report(request: &KvMessage) -> Option<MatchReport> {
    Some(match request.command()? {
        "CMD_SET_GAMEMEMBERENV" => {
            // The side leader when one is marked (PES 2013, observed), and
            // otherwise the side's first entry: a PES 2021 1v1 marks neither
            // player a leader (observed, `sideLeader="NO"` on both).
            let entries = request.list("envlist").unwrap_or_default();
            let lead = |wanted: Side| {
                let on_side = || {
                    entries
                        .iter()
                        .filter(move |e| side(e.text("side")) == Some(wanted))
                };
                on_side()
                    .find(|e| e.text("sideLeader") == Some("YES"))
                    .or_else(|| on_side().next())
                    .and_then(|e| e.num("pid"))
                    .map(|p| ProfileId(p as i32))
            };
            let (home, away) = (lead(Side::Home), lead(Side::Away));
            // Every other listed player plays on the side the list gives it
            // (OBSERVED, PES 2015 and PES 2016 Team Play: two HOME, one AWAY,
            // `sideLeader` YES on one per side). A pid-less entry is nobody.
            let extras = entries
                .iter()
                .filter_map(|e| {
                    let pid = ProfileId(e.num("pid")? as i32);
                    Some((pid, side(e.text("side"))?))
                })
                .filter(|(p, _)| Some(*p) != home && Some(*p) != away)
                .collect();
            MatchReport::Sides { home, away, extras }
        }
        "CMD_CHANGE_GAMEPHASE" => match request.text("phase")? {
            "1ST" => MatchReport::Period(Period::FirstHalf),
            "2ND" => MatchReport::Period(Period::SecondHalf),
            "EX1ST" => MatchReport::Period(Period::ExtraFirst),
            "EX2ND" => MatchReport::Period(Period::ExtraSecond),
            "PK" => MatchReport::Period(Period::Penalties),
            "END" => MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
            _ => return None,
        },
        "CMD_ADD_SCORE" => {
            let side = side(request.text("goal_side"))?;
            match request.num("gtimer").and_then(|t| u32::try_from(t).ok()) {
                Some(clock) => MatchReport::GoalAt { side, clock },
                None => MatchReport::Goal { side },
            }
        }
        "CMD_SEND_GIVEUP" => MatchReport::GaveUp,
        "CMD_SET_INJURYGAMEEND" => MatchReport::Ended {
            reason: MatchEndReason::Injury {
                winner: side(request.text("side"))?,
            },
        },
        "CMD_SET_FORFEITEDGAMEEND" => MatchReport::Ended {
            reason: MatchEndReason::Forfeited,
        },
        // PES 2017 and 2021 have no CMD_SEND_GIVEUP: quitting from the pause
        // menu is an abnormal end with reason GIVEUP or EXIT (inferred, read
        // from the PES 2017 client at 0x324a01a and 0x3249f28), which is the
        // sender giving the match up. Every other reason is a no contest.
        "CMD_SEND_ABNORMALEND" => match request.text("reason") {
            Some("GIVEUP" | "EXIT") => MatchReport::GaveUp,
            _ => MatchReport::Ended {
                reason: MatchEndReason::Abnormal,
            },
        },
        "CMD_SET_GAMETEAM" => teams(request)?,
        // Each player's own, when its post-match screens close (observed).
        // Neither client sends `CMD_ENTRY_GAME entry=FALSE` after a match
        // (observed), so this is where taking part in it ends.
        "CMD_LEAVE_GAME" => MatchReport::LeftGame,
        _ => return None,
    })
}

/// `home_team_id` and `away_team_id`, as a [`MatchReport::Teams`], or `None`
/// if the request names neither. A team id is a 16-bit number in the client
/// (`docs/pes2013-in-match.md`); anything outside that is left unnamed.
pub fn teams(request: &KvMessage) -> Option<MatchReport> {
    let team = |key: &str| request.num(key).and_then(|n| u16::try_from(n).ok());
    let (home, away) = (team("home_team_id"), team("away_team_id"));
    (home.is_some() || away.is_some()).then_some(MatchReport::Teams { home, away })
}

/// Seconds since the Unix epoch, for the time a report is made. The World
/// keeps no clock, so the connection that receives a report dates it.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// `CMD_WATCH_GAMEADDPOINT`, the result both players are sent.
///
/// Each player the World recorded the match for gets one `player_list`
/// record, built by [`player_line`]; `player_count` says how many. A match
/// nothing was recorded for (a no contest, or sides never reported) sends
/// `player_count=0` and no list, which the parser reads as none.
pub fn game_add_point(
    winner: Option<Side>,
    reason: MatchEndReason,
    lines: &[ResultLine],
) -> KvMessage {
    let mut m = crate::watches::push("CMD_WATCH_GAMEADDPOINT");
    m.set_text(
        "winner_side",
        match winner {
            Some(Side::Home) => "WINNER_HOME",
            Some(Side::Away) => "WINNER_AWAY",
            None => "WINNER_NONE",
        },
    );
    m.set_text("gameend_reason", end_reason(reason));
    m.set_num("player_count", lines.len() as i64);
    if !lines.is_empty() {
        m.set_list("player_list", lines.iter().map(player_line).collect());
    }
    m
}

/// [`game_add_point`], naming the two players even when the World recorded
/// nothing for them (an unranked match: a cup's qualifying match, a lobby
/// room's match).
///
/// READ: the parser `0x5c4080` keeps each `player_list` record's `pid` as the
/// result's home and away players (`[0x16e98dc]+0x43c`, `+0x490`), and the
/// post-match points screen (`0x10b8ef0`) looks the player it shows up there
/// and among the eight Multiplayer slots. Not found, it takes a branch that
/// calls through a widget it never created (`[+0x16c]`, `0x10b9247` ->
/// `0x759030`) and the client dies with a page fault at `0x759030`. OBSERVED
/// 2026-10-06: the home client of a Two-Player Cup qualifying match, sent
/// `player_count=0`, crashed so on its Results menu, twice out of three.
///
/// So a match with no recorded lines still lists its players: `pid` and
/// nothing else (CHOSEN), which keeps every other field at the parser's
/// default of zero.
pub fn game_add_point_with_sides(
    winner: Option<Side>,
    reason: MatchEndReason,
    lines: &[ResultLine],
    home: Option<ProfileId>,
    away: Option<ProfileId>,
) -> KvMessage {
    if !lines.is_empty() {
        return game_add_point(winner, reason, lines);
    }
    let mut m = game_add_point(winner, reason, &[]);
    let players: Vec<KvMessage> = [home, away]
        .into_iter()
        .flatten()
        .map(|p| {
            let mut r = KvMessage::new();
            r.set_num("pid", wire_pid(p.get()));
            r
        })
        .collect();
    if !players.is_empty() {
        m.set_num("player_count", players.len() as i64);
        m.set_list("player_list", players);
    }
    m
}

/// One `player_list` record of the result push.
///
/// Names and types OBSERVED, the parser `0x5c4080` (`docs/pes2013-in-match.md`
/// section 4): `pid` and `team_id` and `nickname_id` unsigned, `skill_level`
/// text through table `0x61`, `addpoint`, `point`, `oldrating` and `rating`
/// signed 32-bit. What each holds is INFERRED from its name: `addpoint` the
/// league points this match earned and `point` the total after it, `oldrating`
/// and `rating` the rating before and after (`pes_world::standings`).
/// `skill_level` is the band of the rating after the match
/// ([`crate::pes2013_division::skill_level`], thresholds CHOSEN); the result
/// screen keeps it as the player's new level.
///
/// `vs_count`, `rating_compe`, the four `trophy` flags and the spike and ball
/// lists are left out: nothing here counts them, and an absent key keeps the
/// parser's default of zero or `NO`.
fn player_line(line: &ResultLine) -> KvMessage {
    let mut r = KvMessage::new();
    r.set_num("pid", wire_pid(line.profile.get()));
    r.set_num("team_id", line.team.map_or(0, i64::from));
    r.set_text(
        "skill_level",
        crate::pes2013_division::skill_level(line.progress.rating_after),
    );
    r.set_num("nickname_id", 0);
    r.set_num("addpoint", i64::from(line.progress.points));
    r.set_num("point", i64::from(line.stats.points()));
    r.set_num("oldrating", i64::from(line.progress.rating_before));
    r.set_num("rating", i64::from(line.progress.rating_after));
    r
}

/// A reason as PES 2013 spells it: its enum table `0x21`, `NORMAL_END`,
/// `DISCONN_FORFEITED`, `OWNGOAL`, `NORMAL_FORFEITED`, `NOGAME`, `GIVEUP`
/// (read from the client; `docs/pes2013-in-match.md`). The same table serves
/// the result push and the results list.
pub fn end_reason(reason: MatchEndReason) -> &'static str {
    match reason {
        MatchEndReason::Normal => "NORMAL_END",
        MatchEndReason::GaveUp => "GIVEUP",
        MatchEndReason::Forfeited => "DISCONN_FORFEITED",
        MatchEndReason::Injury { .. } => "NORMAL_FORFEITED",
        MatchEndReason::OwnGoal => "OWNGOAL",
        MatchEndReason::Abnormal => "NOGAME",
    }
}

/// The id `CMD_GET_MATCHID` answers with, for the last match a connection was
/// sent the result of.
///
/// OBSERVED: the post-match manager (`0x6449d0` state 5) sends
/// `CMD_GET_MATCHID` with no fields after every match, on every client
/// (`0x644e70`); its reader `0x644b60` needs `result` to be NOERR and then
/// takes `match_id` as any text (path getter `0xce6140`), keeps it as a string
/// and hands it to `0x545cf0`, whose use was not read. Without one it keeps an
/// empty id and goes on.
///
/// CHOSEN: `<room>-<n>`, the room the match was played in and how many
/// results that room has delivered, so both players of one match hold the
/// same id (INFERRED to be what the client wants of it) and a rematch in the
/// same room a new one. A room's count moves on when a connection that already
/// holds the room's current id is sent a different result.
pub fn note_result(conn: pes_world::ConnId, message: &pes_world::command::Message) {
    let pes_world::command::Message::MatchResult { room, .. } = message else {
        return;
    };
    let mut ids = match_ids().lock().unwrap_or_else(|e| e.into_inner());
    // A result told again (`Command::ResendMatchResult`) is the same match.
    let seen = format!("{message:?}");
    let (count, holders, last) = ids.rooms.entry(*room).or_default();
    if *count == 0 || (holders.contains(&conn) && *last != seen) {
        *count += 1;
        holders.clear();
    }
    holders.insert(conn);
    *last = seen;
    let id = format!("{}-{}", room.0, count);
    ids.last.insert(conn, id);
}

/// The id the match now under way in `room` will carry in its result: the
/// room's next count. See [`note_result`].
pub fn live_match_id(room: pes_world::ids::RoomId) -> String {
    let ids = match_ids().lock().unwrap_or_else(|e| e.into_inner());
    let delivered = ids.rooms.get(&room).map_or(0, |(count, _, _)| *count);
    format!("{}-{}", room.0, delivered + 1)
}

/// The id of the last match `conn` was sent the result of. See
/// [`note_result`].
pub fn match_id(conn: pes_world::ConnId) -> Option<String> {
    match_ids()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .last
        .get(&conn)
        .cloned()
}

#[derive(Default)]
struct MatchIds {
    /// Per room: how many results it has delivered, who holds the current
    /// one, and that result as it was sent.
    rooms: std::collections::HashMap<
        pes_world::ids::RoomId,
        (u64, std::collections::HashSet<pes_world::ConnId>, String),
    >,
    last: std::collections::HashMap<pes_world::ConnId, String>,
}

fn match_ids() -> &'static std::sync::Mutex<MatchIds> {
    static IDS: std::sync::OnceLock<std::sync::Mutex<MatchIds>> = std::sync::OnceLock::new();
    IDS.get_or_init(Default::default)
}

#[cfg(test)]
mod abnormal_end_tests {
    use super::*;

    fn abnormal(reason: &str) -> Option<MatchReport> {
        let mut m = KvMessage::new();
        m.set_text(crate::envelope::MSG, "CMD_SEND_ABNORMALEND")
            .set_text("reason", reason);
        report(&m)
    }

    #[test]
    fn quitting_is_giving_up_and_anything_else_is_no_contest() {
        assert_eq!(abnormal("GIVEUP"), Some(MatchReport::GaveUp));
        assert_eq!(abnormal("EXIT"), Some(MatchReport::GaveUp));
        assert_eq!(
            abnormal("DISCONN_P2P"),
            Some(MatchReport::Ended {
                reason: MatchEndReason::Abnormal
            })
        );
        assert_eq!(
            abnormal("SYNC_FAILED"),
            Some(MatchReport::Ended {
                reason: MatchEndReason::Abnormal
            })
        );
    }

    /// Nickname tags are earned by the client, which computes the ids and
    /// sends `CMD_SET_NICKNAME` (`pes2013_settings`); the server never puts
    /// one in a result. So a match nothing was recorded for (a friendly
    /// room's) hands out no tag through its result, and a recorded one hands
    /// out none either.
    #[test]
    fn no_result_carries_a_nickname_tag() {
        let friendly = game_add_point_with_sides(
            Some(Side::Home),
            MatchEndReason::Normal,
            &[],
            Some(ProfileId(1)),
            Some(ProfileId(2)),
        );
        let players = friendly.list("player_list").expect("players listed");
        assert!(players.iter().all(|p| p.num("nickname_id").is_none()));
    }

    /// Both players of one match hold one id; a result told again keeps it,
    /// and the next match in the room gets the next.
    #[test]
    fn a_match_id_is_shared_by_both_players_and_moves_on_per_match() {
        use pes_world::command::Message;
        use pes_world::ids::RoomId;
        use pes_world::ConnId;
        let result = |home_won: bool| Message::MatchResult {
            room: RoomId(9_901),
            winner: home_won.then_some(Side::Home),
            reason: MatchEndReason::Normal,
            score: Default::default(),
            home: None,
            away: None,
            lines: Vec::new(),
            session: None,
        };
        let (a, b) = (ConnId(9_901), ConnId(9_902));
        super::note_result(a, &result(false));
        super::note_result(b, &result(false));
        assert_eq!(super::match_id(a).as_deref(), Some("9901-1"));
        assert_eq!(super::match_id(b).as_deref(), Some("9901-1"));
        super::note_result(a, &result(false));
        assert_eq!(super::match_id(a).as_deref(), Some("9901-1"));
        super::note_result(b, &result(true));
        super::note_result(a, &result(true));
        assert_eq!(super::match_id(a).as_deref(), Some("9901-2"));
        assert_eq!(super::match_id(b).as_deref(), Some("9901-2"));
    }
}
