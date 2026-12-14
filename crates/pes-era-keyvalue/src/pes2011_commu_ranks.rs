//! Community rankings and match results for PES 2011 and PES 2012.
//!
//! READ (2026-10-19) from `pes2011.exe` and a dump of `pes2012.exe`, request
//! builders and reply parsers (slot tables, every key required):
//!
//! - `CMD_GET_COMMU_MEMBERRANKING` sends `ranking_type`, one of the twenty
//!   `USER_RANK_*` names (PES 2012 adds `index`), and reads `data_num` (PES
//!   2011 accepts at most 32), `date` and `ranking_list`, each row `disp_rank`,
//!   `value` and `member_info`, a player record.
//! - `CMD_GET_COMMU_TEAMRANKING` sends `ranking_type`, one of the ten
//!   `TEAM_RANK_*` names, and reads `data_num` (at most 20), `date` and
//!   `ranking_list`, each row `team_id`, `disp_rank` and `value`.
//! - `CMD_GET_COMMU_MEMBERSRESULTS` (`pid`) and `CMD_GET_COMMU_TEAMRESULTS`
//!   (`team_id`) read `stats`, one record of `match_count`, `win_count`,
//!   `lose_count`, `draw_count`, `win_average`, `possession_average`,
//!   `league_win_count`, `cup_win_count`, the four `continuous_*`, the two
//!   `*_combination_max` and eight one-element lists (`score_get`,
//!   `score_lost`, `assist`, `foul`, `yellow_card`, `red_card`, `shot`,
//!   `suffer_shot`), each `total_count` and `average`.
//! - `CMD_GET_COMMU_MEMBERSRESULTS_VS` (`commu_id`, `base_pid`, `oppo_pid`,
//!   `uri`) and `CMD_GET_COMMU_TEAMRESULTS_VS` read `stats` with the first six
//!   counts and four of the lists (`score_get`, `score_lost`, `shot`,
//!   `suffer_shot`).
//!
//! # What this server answers
//!
//! CHOSEN, since the World keeps no goals, shots or possession per player
//! (only a result per match): a member's counts are their record against the
//! other members of the community the connection made current
//! (`crate::pes2013_commu_stats`, the same tally PES 2013's versus results
//! read). `win_average` is the share of wins in hundredths of a percent,
//! INFERRED from PES 2013's reader, which prints its value divided by 100.
//! Every other count and average is 0. The member ranking orders members by
//! the chosen count (the `AVR_WIN` one by `win_average`) and gives every
//! other `USER_RANK_*` kind a row per member with value 0. The team ranking
//! and team results have no data: a result carries no team the match was
//! played with, so they are empty or zero.
//!
//! The goals, shots and possession of a member's results come from
//! `CMD_SET_COMMU_MATCHINFO`, which each client sends after a community match
//! with six numbers (`possession_average_h`, `shot_h`, `suffer_shot_h` and the
//! three for `_a`; READ, builders `0x5fb100` in PES 2011 and `0x632801` in PES
//! 2012). Which side the sender was is the side the match's result gave it
//! (the connection's last result), so the sender's own numbers are booked
//! with the goals it scored and conceded: [`Totals`], kept per player under
//! [`STATS_KEY`]. `average` is the total over the matches in hundredths
//! (INFERRED, as `win_average`); `possession_average` is the mean of the
//! numbers sent, taken as percent (INFERRED).

use pes_proto::KvMessage;

use crate::envelope::{self, ResultCode};
use crate::pes2011_commu_league::Who;
use crate::pes2013_commu_stats::{self as stats, Tally};
use crate::player_settings::PlayerSettings;

pub const MEMBER_RANKING: &str = "CMD_GET_COMMU_MEMBERRANKING";
pub const TEAM_RANKING: &str = "CMD_GET_COMMU_TEAMRANKING";
pub const MEMBERS_RESULTS: &str = "CMD_GET_COMMU_MEMBERSRESULTS";
pub const MEMBERS_RESULTS_VS: &str = "CMD_GET_COMMU_MEMBERSRESULTS_VS";
pub const TEAM_RESULTS: &str = "CMD_GET_COMMU_TEAMRESULTS";
pub const TEAM_RESULTS_VS: &str = "CMD_GET_COMMU_TEAMRESULTS_VS";
pub const MATCH_INFO: &str = "CMD_SET_COMMU_MATCHINFO";
/// Where a player's match totals are kept. CHOSEN.
pub const STATS_KEY: &str = "pes2013.cmatchstats";

/// The commands PES 2011 and PES 2012 are served here.
pub const COMMANDS: &[&str] = &[
    MEMBER_RANKING,
    TEAM_RANKING,
    MEMBERS_RESULTS,
    MEMBERS_RESULTS_VS,
    TEAM_RESULTS,
    TEAM_RESULTS_VS,
    MATCH_INFO,
];

/// The most member rows a page carries (PES 2011's parser refuses more than
/// 32; PES 2012's is kept to the same). READ / CHOSEN.
pub const MEMBER_ROWS: usize = 32;

fn player_record(pid: i64, name: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("pid", pid);
    m.set_text("name", name);
    m.set_num("manner", 0);
    m.set_text("is_restricted", "NO");
    m.set_text("division", "NONE");
    m.set_num("rating", 0);
    m.set_text("status", "LOGOUT");
    m.set_text("lang", "ANY");
    m.set_num("index", 0);
    m.set_text("npid", "");
    m
}

/// A `{total_count, average}` record: `total` over `matches`, the average in
/// hundredths.
fn average(total: i64, matches: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("total_count", total);
    m.set_num(
        "average",
        if matches == 0 {
            0
        } else {
            total * 100 / matches
        },
    );
    m
}

/// What a player's community matches added up to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub matches: i64,
    pub goals: i64,
    pub conceded: i64,
    pub shots: i64,
    pub shots_against: i64,
    pub possession: i64,
}

impl Totals {
    const FIELDS: [&'static str; 6] = ["m", "gf", "ga", "s", "sa", "p"];

    fn read(fields: &[(String, String)]) -> Self {
        let get = |name: &str| {
            fields
                .iter()
                .find(|(k, _)| k == name)
                .and_then(|(_, v)| v.parse().ok())
                .unwrap_or(0)
        };
        Self {
            matches: get("m"),
            goals: get("gf"),
            conceded: get("ga"),
            shots: get("s"),
            shots_against: get("sa"),
            possession: get("p"),
        }
    }

    fn fields(&self) -> crate::player_settings::Fields {
        let values = [
            self.matches,
            self.goals,
            self.conceded,
            self.shots,
            self.shots_against,
            self.possession,
        ];
        Self::FIELDS
            .iter()
            .zip(values)
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
}

/// The totals of `pid`.
pub fn totals(store: &PlayerSettings, pid: i64) -> Totals {
    store
        .get(pid, STATS_KEY)
        .map(|f| Totals::read(&f))
        .unwrap_or_default()
}

/// The last result a connection received: `(sender was home, goals for,
/// goals against)`.
type Pending = std::collections::HashMap<pes_world::ConnId, (bool, i64, i64)>;

fn pending() -> std::sync::MutexGuard<'static, Pending> {
    static PENDING: std::sync::OnceLock<std::sync::Mutex<Pending>> = std::sync::OnceLock::new();
    PENDING
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Note the result `conn` just received, for the match numbers it sends next.
pub fn note_result(conn: pes_world::ConnId, home: bool, goals: i64, conceded: i64) {
    pending().insert(conn, (home, goals, conceded));
}

/// Forget a connection.
pub fn forget(conn: pes_world::ConnId) {
    pending().remove(&conn);
}

/// Book the numbers of a `CMD_SET_COMMU_MATCHINFO` against the result the
/// connection received. Nothing when it received none.
pub fn apply_info(
    store: &PlayerSettings,
    who: &Who,
    conn: pes_world::ConnId,
    request: &KvMessage,
) -> Option<crate::player_settings::Fields> {
    if request.command()? != MATCH_INFO {
        return None;
    }
    let (home, goals, conceded) = pending().remove(&conn)?;
    let side = if home { "h" } else { "a" };
    let n = |name: &str| number(request, &format!("{name}_{side}")).unwrap_or(0);
    let mut t = totals(store, who.player);
    t.matches += 1;
    t.goals += goals;
    t.conceded += conceded;
    t.shots += n("shot");
    t.shots_against += n("suffer_shot");
    t.possession += n("possession_average");
    let fields = t.fields();
    store
        .save(who.player, STATS_KEY, fields.clone())
        .then_some(fields)
}

fn win_average(t: Tally) -> i64 {
    let played = t.win + t.draw + t.lose;
    if played == 0 {
        0
    } else {
        t.win * 10_000 / played
    }
}

/// A `stats` record. `long` is the member and team results' record, short
/// the versus one.
fn stats_record(t: Tally, long: bool, own: Totals) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("match_count", t.win + t.draw + t.lose);
    m.set_num("win_count", t.win);
    m.set_num("lose_count", t.lose);
    m.set_num("draw_count", t.draw);
    m.set_num("win_average", win_average(t));
    m.set_num(
        "possession_average",
        if own.matches == 0 {
            0
        } else {
            own.possession / own.matches
        },
    );
    let lists: &[&str] = if long {
        for key in [
            "league_win_count",
            "cup_win_count",
            "continuous_win_current",
            "continuous_win_max",
            "continuous_lose_current",
            "continuous_lose_max",
            "best_combination_max",
            "total_combination_max",
        ] {
            m.set_num(key, 0);
        }
        &[
            "score_get",
            "score_lost",
            "assist",
            "foul",
            "yellow_card",
            "red_card",
            "shot",
            "suffer_shot",
        ]
    } else {
        &["score_get", "score_lost", "shot", "suffer_shot"]
    };
    for key in lists {
        let total = match *key {
            "score_get" => own.goals,
            "score_lost" => own.conceded,
            "shot" => own.shots,
            "suffer_shot" => own.shots_against,
            _ => 0,
        };
        m.set_list(key, vec![average(total, own.matches)]);
    }
    m
}

fn number(request: &KvMessage, key: &str) -> Option<i64> {
    request
        .num(key)
        .or_else(|| request.text(key)?.trim().parse().ok())
}

/// The tally of `pid` against the other members of `commu`.
fn against_members(store: &PlayerSettings, pid: i64, commu: Option<i64>) -> Tally {
    match commu {
        Some(c) => stats::community_tally(store, pid, c),
        None => stats::total_tally(store, pid),
    }
}

/// The member a ranking row of `kind` sorts by.
fn value_of(kind: &str, t: Tally) -> i64 {
    match kind {
        "USER_RANK_CNT_MATCH" => t.win + t.draw + t.lose,
        "USER_RANK_CNT_WIN" => t.win,
        "USER_RANK_CNT_LOSE" => t.lose,
        "USER_RANK_CNT_DRAW" => t.draw,
        "USER_RANK_AVR_WIN" => win_average(t),
        _ => 0,
    }
}

/// The reply to one of [`COMMANDS`], or `None` for any other command.
pub fn answer(store: &PlayerSettings, who: &Who, request: &KvMessage) -> Option<KvMessage> {
    let command = request.command()?;
    if !COMMANDS.contains(&command) {
        return None;
    }
    let mut reply = envelope::reply_to(request, ResultCode::NoErr);
    match command {
        MEMBER_RANKING => {
            let kind = request.text("ranking_type").unwrap_or_default();
            let members = who
                .commu
                .map(|c| stats::members(store, c))
                .unwrap_or_default();
            let mut rows: Vec<(i64, String, i64)> = members
                .into_iter()
                .map(|(pid, name)| {
                    (
                        pid,
                        name,
                        value_of(kind, against_members(store, pid, who.commu)),
                    )
                })
                .collect();
            rows.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
            let skip = number(request, "index").unwrap_or(0).max(0) as usize;
            let mut rank = 0;
            let mut last = None;
            let list: Vec<KvMessage> = rows
                .iter()
                .enumerate()
                .map(|(i, (pid, name, value))| {
                    if last != Some(*value) {
                        rank = i as i64 + 1;
                        last = Some(*value);
                    }
                    let mut m = KvMessage::new();
                    m.set_num("disp_rank", rank);
                    m.set_num("value", *value);
                    m.set_list("member_info", vec![player_record(*pid, name)]);
                    m
                })
                .skip(skip)
                .take(MEMBER_ROWS)
                .collect();
            reply.set_num("data_num", list.len() as i64);
            reply.set_num("date", who.now);
            reply.set_list("ranking_list", list);
        }
        TEAM_RANKING => {
            reply.set_num("data_num", 0);
            reply.set_num("date", who.now);
            reply.set_list("ranking_list", Vec::new());
        }
        MEMBERS_RESULTS => {
            let pid = number(request, "pid").unwrap_or(who.player);
            reply.set_list(
                "stats",
                vec![stats_record(
                    against_members(store, pid, who.commu),
                    true,
                    totals(store, pid),
                )],
            );
        }
        MEMBERS_RESULTS_VS => {
            let base = number(request, "base_pid").unwrap_or(who.player);
            let oppo = number(request, "oppo_pid").unwrap_or(0);
            reply.set_list(
                "stats",
                vec![stats_record(
                    stats::tally(store, base, oppo),
                    false,
                    Totals::default(),
                )],
            );
        }
        TEAM_RESULTS => {
            reply.set_list(
                "stats",
                vec![stats_record(Tally::default(), true, Totals::default())],
            );
        }
        TEAM_RESULTS_VS => {
            reply.set_list(
                "stats",
                vec![stats_record(Tally::default(), false, Totals::default())],
            );
        }
        // MATCH_INFO: the numbers are booked by `apply_info`.
        _ => {}
    }
    Some(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_proto::Title;

    fn who() -> Who {
        Who {
            title: Title::Pes2011,
            player: 1,
            commu: None,
            owner: None,
            now: 5,
        }
    }

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, 1)
            .set_text(envelope::MSG, command);
        m
    }

    #[test]
    fn every_record_has_the_keys_the_parser_requires() {
        let store = PlayerSettings::default();
        let long = answer(&store, &who(), &request(MEMBERS_RESULTS)).unwrap();
        let stats = &long.list("stats").unwrap()[0];
        for key in [
            "match_count",
            "win_count",
            "lose_count",
            "draw_count",
            "win_average",
            "possession_average",
            "league_win_count",
            "cup_win_count",
            "continuous_win_current",
            "continuous_win_max",
            "continuous_lose_current",
            "continuous_lose_max",
            "best_combination_max",
            "total_combination_max",
        ] {
            assert!(stats.num(key).is_some(), "{key}");
        }
        for key in [
            "score_get",
            "score_lost",
            "assist",
            "foul",
            "yellow_card",
            "red_card",
            "shot",
            "suffer_shot",
        ] {
            let list = stats.list(key).unwrap();
            assert_eq!(list.len(), 1, "{key}");
            assert!(list[0].num("total_count").is_some() && list[0].num("average").is_some());
        }
        let short = answer(&store, &who(), &request(MEMBERS_RESULTS_VS)).unwrap();
        assert!(short.list("stats").unwrap()[0].list("shot").is_some());
        let ranking = answer(&store, &who(), &request(TEAM_RANKING)).unwrap();
        assert_eq!(ranking.num("data_num"), Some(0));
        assert_eq!(ranking.num("date"), Some(5));
    }

    fn match_info(possession: i64, shot: i64, suffer: i64) -> KvMessage {
        let mut m = request(MATCH_INFO);
        for side in ["h", "a"] {
            m.set_num(&format!("possession_average_{side}"), possession);
            m.set_num(&format!("shot_{side}"), shot);
            m.set_num(&format!("suffer_shot_{side}"), suffer);
        }
        m
    }

    #[test]
    fn match_numbers_are_booked_against_the_last_result_and_read_back() {
        let store = PlayerSettings::default();
        let conn = pes_world::ConnId(9_001);
        // No result received: nothing to book against.
        assert!(apply_info(&store, &who(), conn, &match_info(55, 7, 3)).is_none());
        note_result(conn, true, 2, 1);
        let fields = apply_info(&store, &who(), conn, &match_info(60, 7, 3)).unwrap();
        assert!(!fields.is_empty());
        // The pending result is consumed by one set of numbers.
        assert!(apply_info(&store, &who(), conn, &match_info(60, 7, 3)).is_none());
        note_result(conn, false, 0, 1);
        apply_info(&store, &who(), conn, &match_info(40, 5, 9)).unwrap();
        let t = totals(&store, 1);
        assert_eq!(
            t,
            Totals {
                matches: 2,
                goals: 2,
                conceded: 2,
                shots: 12,
                shots_against: 12,
                possession: 100,
            }
        );
        let long = answer(&store, &who(), &request(MEMBERS_RESULTS)).unwrap();
        let stats = &long.list("stats").unwrap()[0];
        assert_eq!(stats.num("possession_average"), Some(50));
        assert_eq!(stats.list("shot").unwrap()[0].num("total_count"), Some(12));
        assert_eq!(
            stats.list("score_get").unwrap()[0].num("total_count"),
            Some(2)
        );
        forget(conn);
    }

    #[test]
    fn a_win_average_is_hundredths_of_a_percent() {
        let t = Tally {
            win: 1,
            draw: 1,
            lose: 2,
        };
        assert_eq!(win_average(t), 2500);
        assert_eq!(win_average(Tally::default()), 0);
    }
}
