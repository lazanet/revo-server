//! PES 2013's community standings: season points, divisions, season ranks
//! and member contributions, from the versus results this server keeps.
//!
//! # What the client asks and shows
//!
//! OBSERVED (static, `pes13-online.bin`, read 2026-10-02):
//!
//! - The Season Rankings scene's request object (`0x572810`) sends one of four
//!   commands by its mode (`+0x194`): 0 `CMD_GET_COMMU_OVERALLRANKING`, 1
//!   `CMD_GET_COMMU_TEAMRANK_TOP100`, 2 `CMD_GET_COMMU_TOTALOVERALLRANKING`, 3
//!   `CMD_GET_COMMU_PLAYEREVALUATIONRANKING`. `commu_type` is the current
//!   community's type (the community service's `+0x2049c`, enum table 0xb:
//!   `DEFAULT_COMMU`, `OWNER_COMMU`); for a home city (`DEFAULT_COMMU`) the
//!   scene sets the division to index 5 of enum table 7, `DIVISION_NO`
//!   (`0x5728d6`). An owner community's division comes from the scene.
//! - After a reply the scene copies the rows (`0x573610`) and, with none,
//!   goes to its state 14 (`0x5739e0`), which shows message `0x1fa0074`,
//!   "Unable to obtain Ranking Data." (`0x573a79` -> `0x573820`). So an empty
//!   board and a failed one look the same to a player, and a board here is
//!   never empty while a community of the kind asked about is known.
//! - The Season Records scene's past-season list shows "Data not found."
//!   (`0x3df0017`, state 7, `0x579aef`) when `season_result_list_num` is 0,
//!   which is right while no season has ended.
//! - Group Completion (`CMD_GET_COMMU_TEAMCOMPLETEINFO`, reader `0x564450`)
//!   sets a flag when `team_list_num` is 0, and the scene (`0x57a35a` ->
//!   `0x57a180`) shows message `0x20f000c`, "Unable to access database.", on
//!   its first page when that flag is set. On later pages it skips such a
//!   league. After a page with teams it shows the same message when
//!   `league_num` is below the number of pages it has shown (`0x57a384`).
//!   READ 2026-10-04: `team_list` holds every team of the league asked
//!   about, a locked one with `pid` 0, and `league_num` counts the leagues.
//!   The teams unlocked are kept by `crate::pes2013_commu_completion`; the
//!   leagues' teams are not known, so the page stays empty (SEAM, see
//!   there).
//!
//! # What this server computes
//!
//! CHOSEN, since nothing establishes Konami's rules:
//!
//! - The communities ranked are the home cities chosen by any player
//!   (`DEFAULT_COMMU`) and every World group this process has seen described
//!   (`OWNER_COMMU`, `crate::pes2013_commu_stats::known_groups`; the joined
//!   list every login asks for describes a player's own community).
//! - A community's `one_match_stats` is the sum of its members' records
//!   against every opponent (`crate::pes2013_commu_stats::total_tally`), so a
//!   match between two members counts once as a win and once as a loss.
//!   `mlo_match_stats` and `team_match_stats` are zero: SEAM, the versus
//!   record does not say which mode a match was.
//! - Points are [`POINTS_WIN`] a win and [`POINTS_DRAW`] a draw. There is one
//!   season (`crate::pes2013_commu_reads::SEASON`), so `season_point` and
//!   `total_point` are the same number.
//! - A home city's division is `DIVISION_NO`, as the client itself asks for
//!   one. An owner community's is `DIVISION_5` until its points reach the
//!   floors in [`DIVISION_FLOORS`].
//! - `season_rank` is the community's place among those of its type by
//!   points, then wins, then id; a ranking board ranks the communities it
//!   lists the same way.
//! - A member's contribution is their own points as a share of the
//!   community's, in percent, and `contribution_rank` their place among the
//!   members by points.

use std::collections::BTreeMap;

use crate::pes2013_commu::{
    default_commu_city, DEFAULT_COMMU_BASE, DEFAULT_COMMU_KEY, DEFAULT_COMMU_NAME,
};
use crate::pes2013_commu_stats::{self, Tally};
use crate::player_settings::PlayerSettings;

/// Enum table 0xb, index order. OBSERVED.
pub const COMMU_TYPES: [&str; 2] = ["DEFAULT_COMMU", "OWNER_COMMU"];
/// Enum table 7, index order: the bottom division first. OBSERVED.
pub const COMMU_DIVISIONS: [&str; 6] = [
    "DIVISION_5",
    "DIVISION_4",
    "DIVISION_3",
    "DIVISION_2",
    "DIVISION_1",
    "DIVISION_NO",
];

/// Points for a win and for a draw. CHOSEN.
pub const POINTS_WIN: i64 = 3;
pub const POINTS_DRAW: i64 = 1;

/// The fewest points of `DIVISION_4` to `DIVISION_1`. CHOSEN.
pub const DIVISION_FLOORS: [i64; 4] = [30, 90, 180, 300];

/// One community as the standings see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub commu_id: i64,
    pub name: String,
    pub commu_type: &'static str,
    pub division: &'static str,
    /// Members by pid, with the name each was described with.
    pub members: BTreeMap<i64, String>,
    pub tally: Tally,
    /// Its Inter Community Matches (the team-rank matching between two
    /// `TEAM_RANK_MATCH` sessions), as its members keep them
    /// (`pes2013_commu_stats::inter_community_tally`).
    pub inter_community: Tally,
    pub points: i64,
    /// Place among the communities of the same type, from 1.
    pub rank: usize,
}

impl Standing {
    /// The record's and the top-100 board's `win_average`: the Inter
    /// Community Match win rate in hundredths of a percent. READ: the
    /// community list (`0x6b10c9`) and the community's own screen
    /// (`0x6a95be`) divide it by 100.0 and print it `%3.1f` under "Inter
    /// Community Match Win Rate" (`0x2bc02d4`), and every value the ranking
    /// board (`0x6b4100`) shows as a decimal is divided by 100.0 the same
    /// way. 0 while [`Self::inter_community`] is empty, as
    /// `team_rank_match_num` is.
    pub fn win_average(&self) -> i64 {
        hundredths_won(self.inter_community)
    }

    /// The record's `team_rank_match_num`, "Inter Community Match".
    pub fn inter_community_matches(&self) -> i64 {
        games(self.inter_community)
    }
}

fn games(t: Tally) -> i64 {
    t.win + t.draw + t.lose
}

/// Wins as hundredths of a percent of the games played: 10000 for all won.
pub fn hundredths_won(t: Tally) -> i64 {
    let games = games(t);
    if games == 0 {
        0
    } else {
        t.win * 10_000 / games
    }
}

pub fn points(t: Tally) -> i64 {
    t.win * POINTS_WIN + t.draw * POINTS_DRAW
}

/// A member's `win_average` on the member match ranking
/// (`CMD_GET_COMMU_MATCH_RANK`): wins per hundred of their 1 VS 1 games in
/// the community. CHOSEN scale: which of the ranking board's two formats
/// (`0x6b4100`: divided by 100 and `%3.1f`, or `%d` as it is) shows this
/// ranking is not read, so the value stays a whole percent.
pub fn win_average(t: Tally) -> i64 {
    let games = games(t);
    if games == 0 {
        0
    } else {
        t.win * 100 / games
    }
}

/// An owner community's division for its points.
pub fn division(points: i64) -> &'static str {
    COMMU_DIVISIONS[DIVISION_FLOORS.iter().take_while(|f| points >= **f).count()]
}

fn sum(a: Tally, b: Tally) -> Tally {
    Tally {
        win: a.win + b.win,
        draw: a.draw + b.draw,
        lose: a.lose + b.lose,
    }
}

/// Every known community, each type ranked within itself, best first.
pub fn standings(store: &PlayerSettings) -> Vec<Standing> {
    let mut cities = std::collections::BTreeSet::new();
    for (_, fields) in store.records(DEFAULT_COMMU_KEY) {
        if let Some(city) = fields
            .iter()
            .find(|(k, _)| k == "city_id")
            .and_then(|(_, v)| v.parse::<i64>().ok())
        {
            cities.insert(DEFAULT_COMMU_BASE + city);
        }
    }
    let groups = pes2013_commu_stats::known_groups();
    let mut all: Vec<Standing> = cities
        .iter()
        .filter(|id| default_commu_city(**id).is_some())
        .map(|id| (*id, DEFAULT_COMMU_NAME.to_string()))
        .chain(groups)
        .map(|(commu_id, name)| {
            let members = pes2013_commu_stats::members(store, commu_id);
            let tally = members.keys().fold(Tally::default(), |t, pid| {
                sum(t, pes2013_commu_stats::total_tally(store, *pid))
            });
            let points = points(tally);
            let city = default_commu_city(commu_id).is_some();
            Standing {
                commu_id,
                name,
                commu_type: if city { COMMU_TYPES[0] } else { COMMU_TYPES[1] },
                division: if city {
                    COMMU_DIVISIONS[5]
                } else {
                    division(points)
                },
                members,
                tally,
                inter_community: pes2013_commu_stats::inter_community_tally(store, commu_id),
                points,
                rank: 0,
            }
        })
        .collect();
    all.sort_by(|a, b| {
        (
            a.commu_type,
            std::cmp::Reverse(a.points),
            std::cmp::Reverse(a.tally.win),
            a.commu_id,
        )
            .cmp(&(
                b.commu_type,
                std::cmp::Reverse(b.points),
                std::cmp::Reverse(b.tally.win),
                b.commu_id,
            ))
    });
    let mut place = 0;
    let mut kind = "";
    for s in &mut all {
        if s.commu_type != kind {
            kind = s.commu_type;
            place = 0;
        }
        place += 1;
        s.rank = place;
    }
    all
}

/// One community's standing, if it is known.
pub fn standing_of(store: &PlayerSettings, commu_id: i64) -> Option<Standing> {
    standings(store)
        .into_iter()
        .find(|s| s.commu_id == commu_id)
}

/// One member's contribution: their points and their share of the
/// community's, in percent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contribution {
    pub pid: i64,
    pub name: String,
    pub tally: Tally,
    pub points: i64,
    pub rate: i64,
    /// Place among the members, from 1.
    pub rank: usize,
}

/// The members of `standing` by contribution, best first.
pub fn contributions(store: &PlayerSettings, standing: &Standing) -> Vec<Contribution> {
    let mut rows: Vec<Contribution> = standing
        .members
        .iter()
        .map(|(pid, name)| {
            let tally = pes2013_commu_stats::total_tally(store, *pid);
            let points = points(tally);
            let rate = if standing.points > 0 {
                points * 100 / standing.points
            } else {
                0
            };
            Contribution {
                pid: *pid,
                name: name.clone(),
                tally,
                points,
                rate,
                rank: 0,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        (std::cmp::Reverse(a.points), a.pid).cmp(&(std::cmp::Reverse(b.points), b.pid))
    });
    for (i, r) in rows.iter_mut().enumerate() {
        r.rank = i + 1;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn divisions_climb_with_points() {
        let d: Vec<_> = [0, 29, 30, 90, 180, 300, 10_000]
            .iter()
            .map(|p| division(*p))
            .collect();
        assert_eq!(
            d,
            [
                "DIVISION_5",
                "DIVISION_5",
                "DIVISION_4",
                "DIVISION_3",
                "DIVISION_2",
                "DIVISION_1",
                "DIVISION_1"
            ]
        );
        assert_eq!(
            points(Tally {
                win: 2,
                draw: 1,
                lose: 4
            }),
            7
        );
        assert_eq!(
            win_average(Tally {
                win: 1,
                draw: 1,
                lose: 2
            }),
            25
        );
        assert_eq!(win_average(Tally::default()), 0);
        // The record's scale: 2 of 3 won is 66.6 on the client's screen.
        assert_eq!(
            hundredths_won(Tally {
                win: 2,
                draw: 0,
                lose: 1
            }),
            6666
        );
        assert_eq!(
            hundredths_won(Tally {
                win: 1,
                draw: 0,
                lose: 0
            }),
            10_000
        );
        assert_eq!(hundredths_won(Tally::default()), 0);
    }
}
