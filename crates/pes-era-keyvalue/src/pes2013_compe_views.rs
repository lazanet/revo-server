//! PES 2013's views of a competition beyond the bracket: the player's own
//! qualifying results, the playoff's results, the champion, the teams chosen,
//! the round's matches, the titleholders and the scorer tables.
//!
//! # What the client reads
//!
//! OBSERVED (static, `pes13-online.bin`, read 2026-10-02). Every reader first
//! needs `result` to be NOERR (`0x589650`); a reader that fails sets the
//! league object's status `+0x14f4` to 0 for `ERR_DATABASE` and 2 for
//! anything else. Table fields are required. Outside Master League every
//! `team_name` is taken from the client's own data by `team_id` (`0x5ad490`)
//! and must not come out empty, so a team id must be a real team; the name is
//! sent anyway, as Master League reads it.
//!
//! - A player record (`0x5bb1a0`, used by the match list and my results):
//!   `pid` u32, `is_restricted` (`NO`/`YES`), `rating` u32, `team_id` u16,
//!   `name`, `skill_level` (table 0x61), `npid`, `team_name`, and `score[0]`
//!   (`0x5c2e70`: `score_1st`, `score_2nd`, `score_ex1st`, `score_ex2nd`,
//!   `score_pk`, i32).
//! - `CMD_GET_COMPLG_TEAMRANKING` (`0x5b5180`: `compe_id`; reader `0x5b51d0`):
//!   `rank_list_num` (at most 400), `rank_list[i]` = `team_id` u16, `user_num`
//!   u32. The entry scene (`0x60f1d0`) shows "no data" (`0x1fa0074`) for 0.
//! - `CMD_GET_COMPLG_COMMENDATION_DATA` (`0x5b81d0`: `compe_id`; `0x5b8230`):
//!   `compe_name`, `trophy` (table 0x17, the cup identifiers), `name`,
//!   `team_id`, `pid` (i32), `npid`, `team_name`; `cup_file_name` optional.
//!   The scene (`0x682280`) compares `pid` with the player's own. No record
//!   shows the generic error dialog (`0x20f000c`).
//! - `CMD_GET_COMPLG_PLAYOFF_RESULTS` (`0x5bb140`: `compe_id`; `0x5c0950`):
//!   `player_list_num` (at most 16), `compe_name`, `trophy`, `entry_count`
//!   (i32), `my_result` (table 0x16: `VICTORY`, `SECOND_PLACE`, `BEST_4`,
//!   `BEST_8`, `FINAL_ADVANCEMENT`, `SECOND_ROUND_EXIT`, `NON`), `my_pre_rank`
//!   (i32), `my_team_id` (u16), `team_name`, `player_list[i]` (`pid`,
//!   `last_result`, `team_id`, `npid`, `name`, `team_name`), then
//!   `game_result_1`..`game_result_4` as the bracket carries them.
//! - `CMD_GET_COMPLG_MYRESULTS` (`0x5ba8f0`, no fields; `0x5bfed0`):
//!   `match_result_num` (at most 20), `team_id`, `team_name`, `my_rank`
//!   (u16), `match_result_list[i]` = `date` u32, `gameend_reason` (table
//!   0x21), `home`, `away`. The cup's end scene (`0x6746c0`) shows
//!   `0x1fb000e` for none.
//! - `CMD_REQWATCHL_COMPLG_MATCHLIST` (`0x5b8790`/`0x5b87d0`, no fields;
//!   `0x5beb40`/`0x5bf090`): `match_count` (table 0x11), `match_list_num`
//!   (at most 8), `match_list[i]` = `match_id` u32, `game_phase` (table
//!   0x23), `home`, `away`.
//! - `CMD_GET_COMPLG_TITLEHOLDER` (`0x5ba010`: `is_ml_compe`; `0x5ba080`):
//!   `titleholder_num` (below 80), `titleholder_list[i]` = `start_time` i32,
//!   `team_id`, `pid`, `compe_name`, `name`, `trophy`, `npid`, `team_name`;
//!   `banner_file_name` and `cup_file_name` optional. The scene (`0x610cf0`)
//!   needs 1 to 79 entries, else dialog `0x20f0040`.
//! - `CMD_GET_COMPLG_GOALRANKING` / `_ASSISTRANKING` (`0x5b8890` / `0x5b8f50`:
//!   `compe_id`, `start_rank`, `get_count`, `get_pid`; `0x5b8970` /
//!   `0x5b9030`): `rank_num` (at most 1000), `start_rank`, `rank_count`,
//!   `rank_list[i]` = `rank`, `team_id`, `pid`, `score` (or `assist`), `npid`,
//!   `name`, `team_name`. Their scenes show "no data" (`0x1fa0074`) for none.
//!
//! # What this server answers
//!
//! From the World's competition record (running, or one of the last
//! finished it keeps). CHOSEN where the record says nothing: `is_restricted`
//! `NO`, `rating` 0, `skill_level` `BEGINNER`, `npid` empty, `last_result`
//! 0; a qualifying match's goals all in `score_1st` (the record keeps totals),
//! its `date` 0 and its `gameend_reason` `NORMAL_END`; a tie's `match_id` its
//! place in the round from 1 and its `game_phase` `END` once decided, `ENTRY`
//! before; a titleholder's `start_time` 0; `my_result` from how far the
//! player got (champion `VICTORY`, beaten in the final `SECOND_PLACE`, in the
//! semi-final `BEST_4`, in the quarter-final `BEST_8`, otherwise in the
//! playoff `FINAL_ADVANCEMENT`, out in qualifying `SECOND_ROUND_EXIT`, not
//! entered `NON`).
//!
//! SEAM: goal and assist tables are empty; the World does not keep who
//! scored (`CMD_ADD_SCORE`'s scorer goes no further than the score).

use pes_proto::KvMessage;
use pes_world::competition::{CompetitionRecord, CompetitionView};
use pes_world::model::PERIODS;
use pes_world::ProfileId;

use crate::envelope::{self, ResultCode};

pub const TEAMRANKING: &str = "CMD_GET_COMPLG_TEAMRANKING";
pub const COMMENDATION: &str = "CMD_GET_COMPLG_COMMENDATION_DATA";
pub const PLAYOFF_RESULTS: &str = "CMD_GET_COMPLG_PLAYOFF_RESULTS";
pub const MYRESULTS: &str = "CMD_GET_COMPLG_MYRESULTS";
pub const MATCHLIST: &str = "CMD_REQWATCHL_COMPLG_MATCHLIST";
pub const TITLEHOLDER: &str = "CMD_GET_COMPLG_TITLEHOLDER";
pub const GOALRANKING: &str = "CMD_GET_COMPLG_GOALRANKING";
pub const ASSISTRANKING: &str = "CMD_GET_COMPLG_ASSISTRANKING";

/// Answered in shape and empty; see the module's SEAM.
pub const EMPTY_FOR_WANT_OF_STATE: &[&str] = &[GOALRANKING, ASSISTRANKING];

/// The view a command asks the World for, and the competition it names (0:
/// the asker's).
pub fn view_of(request: &KvMessage) -> Option<(u32, CompetitionView)> {
    let compe = || {
        request
            .num("compe_id")
            .and_then(|c| u32::try_from(c).ok())
            .unwrap_or(0)
    };
    Some(match request.command()? {
        TEAMRANKING => (compe(), CompetitionView::TeamRanking),
        COMMENDATION => (compe(), CompetitionView::Commendation),
        PLAYOFF_RESULTS => (compe(), CompetitionView::PlayoffResults),
        MYRESULTS => (0, CompetitionView::MyResults),
        MATCHLIST => (0, CompetitionView::MatchList),
        TITLEHOLDER => (0, CompetitionView::Titleholders),
        _ => return None,
    })
}

/// The command a view answers.
pub fn command_of(view: CompetitionView) -> &'static str {
    match view {
        CompetitionView::TeamRanking => TEAMRANKING,
        CompetitionView::Commendation => COMMENDATION,
        CompetitionView::PlayoffResults => PLAYOFF_RESULTS,
        CompetitionView::MyResults => MYRESULTS,
        CompetitionView::MatchList => MATCHLIST,
        CompetitionView::Titleholders => TITLEHOLDER,
    }
}

/// The scorer tables, answered here: in shape, empty.
pub fn answer_locally(request: &KvMessage) -> Option<KvMessage> {
    let command = request.command()?;
    if !EMPTY_FOR_WANT_OF_STATE.contains(&command) {
        return None;
    }
    let mut reply = envelope::reply_to(request, ResultCode::NoErr);
    reply.set_num("rank_num", 0);
    reply.set_num("start_rank", request.num("start_rank").unwrap_or(1));
    reply.set_num("rank_count", 0);
    reply.set_list("rank_list", Vec::new());
    Some(reply)
}

fn named(command: &str, result: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, result);
    m
}

fn pid(p: ProfileId) -> i64 {
    i64::from(p.0 as u32)
}

fn compe_name(compe: u32) -> &'static str {
    crate::pes2013_compe::offer(compe).map_or("Online Cup", |o| o.name)
}

fn team_of(record: &CompetitionRecord, p: ProfileId) -> (i64, String) {
    record
        .entrant(p)
        .and_then(|e| e.team.as_ref())
        .map_or((0, String::new()), |t| (i64::from(t.id), t.name.clone()))
}

fn name_of(record: &CompetitionRecord, p: ProfileId) -> String {
    record
        .entrant(p)
        .map(|e| e.name.clone())
        .unwrap_or_default()
}

/// A player record as `0x5bb1a0` reads it.
fn player(record: &CompetitionRecord, p: ProfileId, goals: &[u8; PERIODS]) -> KvMessage {
    let (team_id, team_name) = team_of(record, p);
    let mut score = KvMessage::new();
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
        score.set_num(key, i64::from(*g));
    }
    let mut m = KvMessage::new();
    m.set_num("pid", pid(p));
    m.set_text("is_restricted", "NO");
    m.set_num("rating", 0);
    m.set_num("team_id", team_id);
    m.set_text("name", &name_of(record, p));
    m.set_text("skill_level", "BEGINNER");
    m.set_text("npid", "");
    m.set_text("team_name", &team_name);
    m.set_list("score", vec![score]);
    m
}

fn total_goals(goals: u32) -> [u8; PERIODS] {
    let mut g = [0; PERIODS];
    g[0] = goals.min(u32::from(u8::MAX)) as u8;
    g
}

/// How far `p` got, in table 0x16's words. See the module note.
pub fn my_result(record: &CompetitionRecord, p: ProfileId) -> &'static str {
    if record.entrant(p).is_none() {
        return "NON";
    }
    if record.champion() == Some(p) {
        return "VICTORY";
    }
    // Still qualifying: nothing is decided yet.
    if record.qualifying_open() {
        return "NON";
    }
    if !record.bracket().contains(&p) {
        return "SECOND_ROUND_EXIT";
    }
    let total = usize::from(record.rounds_total());
    let lost_in = record.rounds.iter().position(|round| {
        round
            .iter()
            .any(|t| t.has(p) && t.winner.is_some_and(|w| w != p))
    });
    match lost_in.map(|r| total - r) {
        Some(1) => "SECOND_PLACE",
        Some(2) => "BEST_4",
        Some(3) => "BEST_8",
        _ => "FINAL_ADVANCEMENT",
    }
}

/// Render the World's answer to a view.
pub fn render(
    view: CompetitionView,
    asker: Option<ProfileId>,
    records: &[CompetitionRecord],
) -> KvMessage {
    let command = command_of(view);
    let mut m = named(command, ResultCode::NoErr.as_str());
    let first = records.first();
    match view {
        CompetitionView::TeamRanking => {
            let mut counts: Vec<(i64, i64)> = Vec::new();
            for team in first
                .iter()
                .flat_map(|r| r.entrants.iter())
                .filter_map(|e| e.team.as_ref())
            {
                match counts.iter_mut().find(|(id, _)| *id == i64::from(team.id)) {
                    Some((_, n)) => *n += 1,
                    None => counts.push((i64::from(team.id), 1)),
                }
            }
            counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let list: Vec<KvMessage> = counts
                .into_iter()
                .take(400)
                .map(|(team_id, users)| {
                    let mut e = KvMessage::new();
                    e.set_num("team_id", team_id);
                    e.set_num("user_num", users);
                    e
                })
                .collect();
            m.set_num("rank_list_num", list.len() as i64);
            m.set_list("rank_list", list);
        }
        CompetitionView::Commendation => {
            let Some((record, champion)) = first.and_then(|r| Some((r, r.champion()?))) else {
                return named(command, "ERR_COMPE_NOTFOUND");
            };
            let (team_id, team_name) = team_of(record, champion);
            m.set_text("compe_name", compe_name(record.compe));
            m.set_text("trophy", crate::pes2013_compe::KIND);
            m.set_text("name", &name_of(record, champion));
            m.set_num("team_id", team_id);
            m.set_num("pid", pid(champion));
            m.set_text("npid", "");
            m.set_text("team_name", &team_name);
        }
        CompetitionView::PlayoffResults => {
            let Some(record) = first else {
                return named(command, "ERR_COMPE_NOTFOUND");
            };
            let bracket = crate::pes2013_compe::tournament(record);
            let me = asker.unwrap_or(ProfileId(0));
            let (team_id, team_name) = team_of(record, me);
            let rank = record
                .qualifying_table()
                .iter()
                .find(|r| r.profile == me)
                .map_or(0, |r| i64::from(r.rank));
            m.set_text("compe_name", compe_name(record.compe));
            m.set_text("trophy", crate::pes2013_compe::KIND);
            m.set_num("entry_count", record.entrants.len() as i64);
            m.set_text("my_result", my_result(record, me));
            m.set_num("my_pre_rank", rank);
            m.set_num("my_team_id", team_id);
            m.set_text("team_name", &team_name);
            let players = bracket.list("player_list").unwrap_or_default().to_vec();
            m.set_num("player_list_num", players.len() as i64);
            m.set_list("player_list", players);
            // Every round the bracket holds; one not reached yet goes out as
            // ties not played.
            for k in 1..=4u32 {
                let key = format!("game_result_{k}");
                let ties = bracket
                    .list(&key)
                    .map(<[KvMessage]>::to_vec)
                    .unwrap_or_else(|| {
                        (0..(16usize >> k))
                            .map(|_| {
                                let mut g = KvMessage::new();
                                g.set_text("is_end", "FALSE");
                                for side in ["home_pid", "away_pid", "win_pid"] {
                                    g.set_num(side, 0);
                                }
                                let mut zero = KvMessage::new();
                                for s in [
                                    "score_1st",
                                    "score_2nd",
                                    "score_ex1st",
                                    "score_ex2nd",
                                    "score_pk",
                                ] {
                                    zero.set_num(s, 0);
                                }
                                g.set_record("home_score", zero.clone());
                                g.set_record("away_score", zero);
                                g
                            })
                            .collect()
                    });
                m.set_list(&key, ties);
            }
        }
        CompetitionView::MyResults => {
            let me = asker.unwrap_or(ProfileId(0));
            let (team_id, team_name) = first.map_or((0, String::new()), |r| team_of(r, me));
            let rank = first
                .and_then(|r| {
                    r.qualifying_table()
                        .into_iter()
                        .find(|row| row.profile == me)
                })
                .map_or(0, |row| i64::from(row.rank));
            let list: Vec<KvMessage> = first
                .iter()
                .flat_map(|r| r.qualifying.iter().map(move |q| (r, q)))
                .filter(|(_, q)| q.home == me || q.away == me)
                .take(20)
                .map(|(r, q)| {
                    let mut e = KvMessage::new();
                    // CHOSEN: when the competition last moved, in seconds. The
                    // record keeps no time per match, and a 0 here is shown by
                    // PES 2017 as 01/01/1970 (OBSERVED).
                    e.set_num("date", r.active_at);
                    e.set_text("gameend_reason", "NORMAL_END");
                    e.set_record("home", player(r, q.home, &total_goals(q.home_goals)));
                    e.set_record("away", player(r, q.away, &total_goals(q.away_goals)));
                    e
                })
                .collect();
            m.set_num("match_result_num", list.len() as i64);
            m.set_num("team_id", team_id);
            m.set_text("team_name", &team_name);
            m.set_num("my_rank", rank);
            m.set_list("match_result_list", list);
        }
        CompetitionView::MatchList => {
            let round = first.map_or(0, |r| r.round());
            let rounds_total = first.map_or(1, |r| r.rounds_total());
            let place = 4u8.saturating_sub(rounds_total) + round.max(1);
            m.set_text("match_count", &format!("MATCH_{}", place.clamp(1, 4)));
            let list: Vec<KvMessage> = first
                .iter()
                .flat_map(|r| r.current().iter().enumerate().map(move |(i, t)| (r, i, t)))
                .take(8)
                .map(|(r, i, t)| {
                    let mut e = KvMessage::new();
                    e.set_num("match_id", i as i64 + 1);
                    e.set_text(
                        "game_phase",
                        if t.winner.is_some() { "END" } else { "ENTRY" },
                    );
                    e.set_record("home", player(r, t.home, &t.home_goals));
                    e.set_record("away", player(r, t.away, &t.away_goals));
                    e
                })
                .collect();
            m.set_num("match_list_num", list.len() as i64);
            m.set_list("match_list", list);
            m.set_text("list_type", "ADD");
        }
        CompetitionView::Titleholders => {
            let list: Vec<KvMessage> = records
                .iter()
                .filter_map(|r| Some((r, r.champion()?)))
                .take(79)
                .map(|(r, champion)| {
                    let (team_id, team_name) = team_of(r, champion);
                    let mut e = KvMessage::new();
                    e.set_num("start_time", 0);
                    e.set_num("team_id", team_id);
                    e.set_num("pid", pid(champion));
                    e.set_text("compe_name", compe_name(r.compe));
                    e.set_text("name", &name_of(r, champion));
                    e.set_text("trophy", crate::pes2013_compe::KIND);
                    e.set_text("npid", "");
                    e.set_text("team_name", &team_name);
                    e
                })
                .collect();
            m.set_num("titleholder_num", list.len() as i64);
            m.set_list("titleholder_list", list);
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_world::competition::{CompetitionTeam, Entrant, QualifyingMatch, Tie};

    fn entrant(p: i32, team: u16) -> Entrant {
        Entrant {
            profile: ProfileId(p),
            name: format!("p{p}"),
            team: Some(CompetitionTeam {
                id: team,
                name: format!("t{team}"),
                members: Vec::new(),
            }),
            out: false,
            withdrawn: false,
        }
    }

    /// A finished two-player cup: 1 beat 2 in the final after one
    /// qualifying match.
    fn finished() -> CompetitionRecord {
        let mut r = CompetitionRecord::new(1, 2);
        r.entrants = vec![entrant(1, 10), entrant(2, 10)];
        r.qualifying = vec![QualifyingMatch {
            home: ProfileId(1),
            away: ProfileId(2),
            home_goals: 2,
            away_goals: 1,
            winner: Some(ProfileId(1)),
        }];
        r.playoff = vec![ProfileId(1), ProfileId(2)];
        let mut tie = Tie::new(ProfileId(1), ProfileId(2));
        tie.winner = Some(ProfileId(1));
        r.rounds = vec![vec![tie]];
        r
    }

    #[test]
    fn how_far_each_player_got() {
        let r = finished();
        assert_eq!(my_result(&r, ProfileId(1)), "VICTORY");
        assert_eq!(my_result(&r, ProfileId(2)), "SECOND_PLACE");
        assert_eq!(my_result(&r, ProfileId(3)), "NON");
    }

    #[test]
    fn each_view_carries_its_readers_fields() {
        let r = vec![finished()];
        let me = Some(ProfileId(2));
        let required: &[(CompetitionView, &[&str])] = &[
            (
                CompetitionView::TeamRanking,
                &["rank_list_num", "rank_list"],
            ),
            (
                CompetitionView::Commendation,
                &[
                    "compe_name",
                    "trophy",
                    "name",
                    "team_id",
                    "pid",
                    "npid",
                    "team_name",
                ],
            ),
            (
                CompetitionView::PlayoffResults,
                &[
                    "player_list_num",
                    "compe_name",
                    "trophy",
                    "entry_count",
                    "my_result",
                    "my_pre_rank",
                    "my_team_id",
                    "team_name",
                    "player_list",
                    "game_result_1",
                    "game_result_2",
                    "game_result_3",
                    "game_result_4",
                ],
            ),
            (
                CompetitionView::MyResults,
                &[
                    "match_result_num",
                    "team_id",
                    "team_name",
                    "my_rank",
                    "match_result_list",
                ],
            ),
            (
                CompetitionView::MatchList,
                &["match_count", "match_list_num", "match_list"],
            ),
            (
                CompetitionView::Titleholders,
                &["titleholder_num", "titleholder_list"],
            ),
        ];
        for (view, fields) in required {
            let reply = render(*view, me, &r);
            assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{view:?}");
            for field in *fields {
                assert!(reply.get(field).is_some(), "{view:?} must send {field}");
            }
        }
        let mine = render(CompetitionView::MyResults, me, &r);
        let game = &mine.list("match_result_list").unwrap()[0];
        for key in [
            "pid",
            "is_restricted",
            "rating",
            "team_id",
            "name",
            "skill_level",
            "npid",
            "team_name",
            "score",
        ] {
            assert!(
                game.record("home").unwrap().get(key).is_some(),
                "home must carry {key}"
            );
        }
        assert_eq!(
            render(CompetitionView::TeamRanking, me, &r)
                .list("rank_list")
                .unwrap()[0]
                .num("user_num"),
            Some(2)
        );
        assert_eq!(
            render(CompetitionView::Titleholders, me, &r).num("titleholder_num"),
            Some(1)
        );
        assert_eq!(
            render(CompetitionView::Commendation, me, &[]).text(envelope::RESULT),
            Some("ERR_COMPE_NOTFOUND")
        );
    }
}
