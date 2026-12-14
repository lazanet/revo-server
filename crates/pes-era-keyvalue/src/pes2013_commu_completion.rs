//! PES 2013's community Group Completion: the teams a community's members
//! have won a Ranking Match with, page by page per league.
//!
//! # What the client sends and shows
//!
//! READ (static, `pes13-online.bin`, 2026-10-04, unless marked):
//!
//! - `CMD_GET_COMMU_TEAMCOMPLETEINFO` (`0x5643e0`) sends `league_category`
//!   only, the scene's league index (`+0x2ef8`, 0..19) through enum table
//!   0x28; the community is the current one. The reader (`0x564450`) keeps
//!   `league_num` (`+0xb210`), sets a flag (`+0xddd8`) when `team_list_num`
//!   is 0, requires a non-empty `league_name` (`+0xb1a8`) and reads up to 100
//!   `team_list[i]` through `0x59f990`: `pid` (uint32), `name` (text, 96
//!   bytes kept) and `team_id` (uint32), 0x70 bytes each from `+0xb218`.
//! - The scene (`0x579d50`) copies each entry into a row (`0x576eb0`, 0x74
//!   bytes): `team_id`, `pid`, the name, a flag that is set when `pid` is not
//!   0 and another when `pid` is the viewer's own (`0x5612a0`). Selecting a
//!   row whose first flag is set offers "User Details" (`0x6b80e0`,
//!   `0x1f7002e`). So a page lists every team of its league, a locked one
//!   with `pid` 0, and an unlocked one with the member who unlocked it.
//! - An empty `team_list` on the first page shows "Unable to access
//!   database." (`0x57a180` -> `0x20f000c`); on later pages that league is
//!   skipped. The page counter `+0x2ef0` counts pages with teams, and a page
//!   past `league_num` shows the same message (`0x57a35a`).
//! - The help text (`dt05_e.img`, `0x79008c`, `0x790098`, `0x7a008f`): "A
//!   team is unlocked every time a member of your Community wins a match using
//!   a new team", "record wins in Ranking Match using all available teams",
//!   and Group Completion Data shows "which teams have already been unlocked
//!   by the Community as a whole as well as the names of the members who
//!   actually unlocked them". The completion rate is "what proportion of
//!   teams out of all those available in Ranking Match the Community members
//!   have managed to record wins with" (`0x790096`).
//!
//! # What this server keeps
//!
//! A Ranking Match is a match the World ranked: its result carries a
//! [`pes_world::standings::ResultLine`] for each side, with the side's team
//! (`CMD_SET_GAMETEAM`) and how it finished. Each player whose connection
//! receives a win keeps, in their versus record
//! (`crate::pes2013_commu_stats::VERSUS_KEY`), the team and when they first
//! won with it ([`WON_PREFIX`]). CHOSEN: a community's unlocked teams are
//! those any current member has won with, each credited to the member who won
//! with it first (then the lower pid); there is one season, so nothing resets.
//!
//! # Each league's teams
//!
//! A page needs every team of its league, locked ones included. The client
//! takes them from its own database (READ: `CMD_GET_COMMU_TEAMCOMPLETEINFO`'s
//! builder `0x5643e0` is the only user of enum table 0x28, so the client never
//! maps a category to teams itself; the server's list is shown as sent). The
//! operator's install has the lists: `pes_gamedata::pes2013::team_groups`
//! reads the client's team groups out of `img/dt04.img`, and
//! [`load_leagues`] gives each category the groups [`CATEGORY_GROUPS`] names.
//! A category with no group (the DLC and J. League ones) stays empty, and the
//! client steps over an empty page after the first. `team_complete_rate`
//! stays 0: what scale the screen reads it on is not read.

use pes_world::ids::wire_pid;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, OnceLock};

use pes_proto::KvMessage;
use pes_world::command::{MatchEndReason, Message};
use pes_world::standings::Finish;

use crate::pes2013_commu_stats::{self, VERSUS_KEY};
use crate::player_settings::PlayerSettings;

/// The prefix of a versus record's field that keeps a team its player has
/// won a Ranking Match with: `"<prefix><team id>"`, its value the Unix second
/// of the first such win. CHOSEN.
pub const WON_PREFIX: &str = "wonteam:";

/// The most entries a page carries. READ: the reader refuses more than 100.
pub const LIST_MAX: usize = 100;

/// Keep, for `pid`, the team of a Ranking Match `pid` won, as the result
/// their own connection receives tells it. Every winner on a side is credited
/// with its team, not only the side's leader.
pub fn book(store: &PlayerSettings, pid: i64, message: &Message, now: i64) {
    let Message::MatchResult {
        reason,
        lines,
        session,
        ..
    } = message
    else {
        return;
    };
    if matches!(reason, MatchEndReason::Abnormal) {
        return;
    }
    // A result carries a line for each side's leader only. A member who is
    // not one wins with its side's team all the same, so its side is taken
    // from the session's member list.
    let side = lines
        .iter()
        .find(|l| wire_pid(l.profile.0) == pid)
        .map(|l| l.side)
        .or_else(|| {
            session
                .as_ref()?
                .sides
                .iter()
                .find(|(p, _)| wire_pid(p.0) == pid)
                .map(|(_, side)| *side)
        });
    let Some(team) = side
        .and_then(|side| {
            lines
                .iter()
                .find(|l| l.side == side && l.progress.finish == Finish::Win)
        })
        .and_then(|l| l.team)
    else {
        return;
    };
    let field = format!("{WON_PREFIX}{team}");
    let mut fields = store.get(pid, VERSUS_KEY).unwrap_or_default();
    if fields.iter().any(|(k, _)| *k == field) {
        return;
    }
    fields.push((field, now.to_string()));
    if store.save(pid, VERSUS_KEY, fields) {
        pes2013_commu_stats::mark_unsaved(pid);
    }
}

/// The teams `pid` has won a Ranking Match with, each with when first.
pub fn won(store: &PlayerSettings, pid: i64) -> BTreeMap<u32, i64> {
    store
        .get(pid, VERSUS_KEY)
        .unwrap_or_default()
        .iter()
        .filter_map(|(k, v)| {
            Some((
                k.strip_prefix(WON_PREFIX)?.parse().ok()?,
                v.parse().unwrap_or(0),
            ))
        })
        .collect()
}

/// `commu_id`'s unlocked teams, each with the member who unlocked it.
pub fn unlocked(store: &PlayerSettings, commu_id: i64) -> BTreeMap<u32, (i64, String)> {
    let mut first: BTreeMap<u32, (i64, i64, String)> = BTreeMap::new();
    for (pid, name) in pes2013_commu_stats::members(store, commu_id) {
        for (team, at) in won(store, pid) {
            let candidate = (at, pid, name.clone());
            match first.get(&team) {
                Some(held) if (held.0, held.1) <= (at, pid) => {}
                _ => {
                    first.insert(team, candidate);
                }
            }
        }
    }
    first
        .into_iter()
        .map(|(team, (_, pid, name))| (team, (pid, name)))
        .collect()
}

/// How many teams `commu_id` has unlocked: the community record's and the
/// standing's `complete_num` (INFERRED from the name and the help text).
pub fn complete_num(store: &PlayerSettings, commu_id: i64) -> i64 {
    unlocked(store, commu_id).len() as i64
}

/// How many of `commu_id`'s unlocked teams `pid` unlocked: a member's
/// contribution `complete_num` (INFERRED, as [`complete_num`]).
pub fn member_complete_num(store: &PlayerSettings, commu_id: i64, pid: i64) -> i64 {
    unlocked(store, commu_id)
        .values()
        .filter(|(p, _)| *p == pid)
        .count() as i64
}

/// `team_complete_rate`: the share of the Ranking Match teams `commu_id`
/// has unlocked, in hundredths of a percent. READ: the season results scene
/// takes the standing's `team_complete_rate` as an integer and divides it by
/// 100.0 (`0x5a9ca0`, the double at `0x1544648`), and the Season Results
/// screen prints "Group completion rate" (`0x2bc02c2`) with `%3.1f%`
/// (`0x6bcbf0`, text `0x2bc02f8`), so 5000 shows "50.0%". The teams
/// "available in Ranking Match" (help text `0x790096`) are every team of
/// every category a source gave (CHOSEN); with none known the rate is 0.
pub fn complete_rate(store: &PlayerSettings, commu_id: i64) -> i64 {
    let all: std::collections::BTreeSet<u32> = leagues()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .flatten()
        .copied()
        .collect();
    if all.is_empty() {
        return 0;
    }
    let done = unlocked(store, commu_id)
        .keys()
        .filter(|t| all.contains(t))
        .count();
    (done as i64 * 10_000 / all.len() as i64).min(10_000)
}

fn leagues() -> &'static Mutex<HashMap<String, Vec<u32>>> {
    static LEAGUES: OnceLock<Mutex<HashMap<String, Vec<u32>>>> = OnceLock::new();
    LEAGUES.get_or_init(Default::default)
}

/// The client's team groups each `league_category` (enum table 0x28, in its
/// order) lists, by the group index of `pes_gamedata::pes2013`.
///
/// INFERRED by name against what the client calls each group (`0x51bcc0`)
/// and what each holds: enum 0 to 8 run in the same order as groups 7 to 15
/// (English, French, Italian, Dutch, Spanish, Portuguese and Brazilian
/// leagues, then the two leagues of invented clubs, "PES League" for
/// `EMPTY_ORG` and "WE League" for `WE`); `OTHER_EU` is group 16 ("Other
/// European Teams"); the four nation categories are groups 0, 1, 2 with 3
/// (the client's own Americas composite, `0x1186cd0`) and 4. `LIBERTA` is
/// group 18, 34 Latin American clubs that no other group or composite holds,
/// the weakest row. `J_LEAGUE_1`, `J_LEAGUE_2`, `LIBERTA_2013`, `DLC_A` and
/// `DLC_B` name downloadable content the base install does not have (CHOSEN
/// empty).
pub const CATEGORY_GROUPS: [(&str, &[usize]); 20] = [
    ("PREMIER", &[7]),
    ("LIGUE1", &[8]),
    ("CELIE_A", &[9]),
    ("EREDIVISIE", &[10]),
    ("LIGA_ESPANOLA", &[11]),
    ("PORTUGAL", &[12]),
    ("BRAZIL", &[13]),
    ("EMPTY_ORG", &[14]),
    ("WE", &[15]),
    ("J_LEAGUE_1", &[]),
    ("J_LEAGUE_2", &[]),
    ("LIBERTA", &[18]),
    ("LIBERTA_2013", &[]),
    ("DLC_A", &[]),
    ("DLC_B", &[]),
    ("OTHER_EU", &[16]),
    ("UEFA_NATION", &[0]),
    ("CAF_NATION", &[1]),
    ("AMERICA", &[2, 3]),
    ("AFC_NATION", &[4]),
];

/// Give every category its teams from the install's team groups (group `i`
/// at `groups[i]`). Returns how many categories got a list.
pub fn load_leagues(groups: &[Vec<u16>]) -> usize {
    let mut filled = 0;
    for (category, wanted) in CATEGORY_GROUPS {
        let teams: Vec<u32> = wanted
            .iter()
            .filter_map(|g| groups.get(*g))
            .flatten()
            .map(|id| u32::from(*id))
            .collect();
        if !teams.is_empty() {
            set_league_teams(category, teams);
            filled += 1;
        }
    }
    filled
}

/// Every team of the league `category` names (enum table 0x28, as the client
/// sends `league_category`), in the order a page lists them.
pub fn set_league_teams(category: &str, teams: Vec<u32>) {
    leagues()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(category.to_string(), teams);
}

/// The teams of `category`, if a source gave them.
pub fn league_teams(category: &str) -> Option<Vec<u32>> {
    leagues()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(category)
        .cloned()
}

/// One page's `team_list`: every team of the league, an unlocked one with
/// its member, a locked one with `pid` 0. Empty while the league's teams are
/// not known.
pub fn team_list(store: &PlayerSettings, commu_id: i64, category: &str) -> Vec<KvMessage> {
    let Some(teams) = league_teams(category) else {
        return Vec::new();
    };
    let unlocked = unlocked(store, commu_id);
    teams
        .into_iter()
        .take(LIST_MAX)
        .map(|team| {
            let (pid, name) = unlocked.get(&team).cloned().unwrap_or((0, String::new()));
            let mut e = KvMessage::new();
            e.set_num("pid", pid);
            e.set_text("name", &name);
            e.set_num("team_id", i64::from(team));
            e
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_world::ids::{ProfileId, RoomId};
    use pes_world::model::{Score, Side};
    use pes_world::session_room::{SessionKey, SessionKind, SessionMatch};
    use pes_world::standings::{DivisionStanding, Progress, ResultLine};

    fn line(profile: i32, side: Side, team: u16, finish: Finish) -> ResultLine {
        ResultLine {
            profile: ProfileId(profile),
            side,
            team: Some(team),
            progress: Progress {
                finish,
                rating_before: 1000,
                rating_after: 1000,
                points: 0,
                standing: DivisionStanding::default(),
                shared: false,
                ladder_delta: 0,
            },
            stats: Default::default(),
        }
    }

    /// Players 1 and 3 are home, 2 and 4 away; 1 and 2 lead their sides.
    fn team_result() -> Message {
        Message::MatchResult {
            room: RoomId(1),
            winner: Some(Side::Home),
            reason: MatchEndReason::Normal,
            score: Score { home: 1, away: 0 },
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            lines: vec![
                line(1, Side::Home, 11, Finish::Win),
                line(2, Side::Away, 22, Finish::Loss),
            ],
            session: Some(SessionMatch {
                key: SessionKey {
                    kind: SessionKind::TeamFreeMatch,
                    friends: false,
                    community: 7,
                },
                recorded: None,
                sides: vec![
                    (ProfileId(1), Side::Home),
                    (ProfileId(2), Side::Away),
                    (ProfileId(3), Side::Home),
                    (ProfileId(4), Side::Away),
                ],
                opponent: None,
            }),
        }
    }

    #[test]
    fn every_winner_of_a_side_unlocks_its_team_and_the_losers_unlock_nothing() {
        let store = PlayerSettings::default();
        let result = team_result();
        for pid in 1..=4 {
            book(&store, pid, &result, 1_790_000_000);
        }
        let teams = |pid| won(&store, pid).keys().copied().collect::<Vec<_>>();
        assert_eq!(teams(1), vec![11], "the leader");
        assert_eq!(teams(3), vec![11], "a member who leads nothing");
        assert!(teams(2).is_empty());
        assert!(teams(4).is_empty());
    }
}
