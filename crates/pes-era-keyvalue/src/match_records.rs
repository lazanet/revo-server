//! A player's match record as the key-value titles read it: the results
//! list, the numbers since last login, how often a player finishes, the
//! ranking, and the statistics on a player's card.
//!
//! Every reply here is rendered from the World's [`PlayerRecord`] or
//! [`Ranking`], which the World answers from what it counted as matches ended
//! (`pes_world::records`). Nothing is answered from configuration.
//!
//! # Where the shapes come from
//!
//! Read from the clients, with the decompiles saved under
//! `match-records.c`,
//! `match-records.txt` and
//! `game-results-decoder.c`. Each field's
//! grade is on the function that writes it: OBSERVED for a name, type and
//! nesting read from the client's parser, INFERRED for a meaning taken from a
//! name or from what the client computes with it, CHOSEN for a value this
//! server picks because nothing it keeps corresponds.

use pes_proto::KvMessage;
use pes_world::command::Command;
use pes_world::ids::wire_pid;
use pes_world::ids::ProfileId;
use pes_world::model::Side;
use pes_world::records::{MatchRecord, PlayerRecord, PlayerStats, RankEntry, RankOrder, Ranking};
use pes_world::ConnId;

use crate::envelope::{self, ResultCode};

/// A side's rating as a results list shows it: the rating that match left the
/// player with (`pes_world::standings`), or the unrated value for a match
/// stored before ratings were kept or that moved nobody.
fn rating_after(side: &pes_world::records::MatchSide) -> i64 {
    side.progress
        .map_or(i64::from(pes_world::standings::START_RATING), |p| {
            i64::from(p.rating_after)
        })
}

/// A reply naming its command, before the service stamps `rqid`.
fn named(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    m
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "YES"
    } else {
        "NO"
    }
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Home => "HOME",
        Side::Away => "AWAY",
    }
}

fn num(n: u32) -> i64 {
    i64::from(n)
}

/// `{score_1st, score_2nd, score_ex1st, score_ex2nd, score_pk}`, one side's
/// goals by period. The names and their order are the same in both titles
/// (OBSERVED: PES 2013 builds `score[j].score_` + `1st`..`pk`; PES 2021's
/// decoder compares the five literals at `0x142b02c70`..`0x142b02cb0` and
/// stores them in that order).
fn score_record(goals: &[u8; pes_world::model::PERIODS]) -> KvMessage {
    let mut r = KvMessage::new();
    for (key, goals) in [
        "score_1st",
        "score_2nd",
        "score_ex1st",
        "score_ex2nd",
        "score_pk",
    ]
    .iter()
    .zip(goals)
    {
        r.set_num(key, i64::from(*goals));
    }
    r
}

// --- PES 2013 ---

/// What PES 2013 calls a match between two players in its results list and
/// its match category: its enum table `0x32` reads `RANK_MATCH`,
/// `ML_RANK_MATCH`, `COMPE_MATCH`, `ML_COMPE_MATCH`, `COMMU_1VS1_FREE`,
/// `COMMU_MATCH` (OBSERVED, from the table in a dump of the running client).
/// **Chosen**: `RANK_MATCH` for every match, the one entry that is neither
/// Master League, a competition nor a community match.
const PES2013_CATEGORY: &str = "RANK_MATCH";

/// `gameend_reason` as the results list shows it.
///
/// READ: the list's result label (`0x6e8130`) switches on the reason's index
/// in table `0x21` (NORMAL_END, DISCONN_FORFEITED, OWNGOAL,
/// NORMAL_FORFEITED, NOGAME, GIVEUP) for indexes 0 to 4 only (`0x6e81f3`,
/// table `0x6e8288`): 0, 3 and 4 by the score, 1 "Wins/Losses
/// (Disconnection)", 2 "Wins/Losses (Void Match)", and anything above 4,
/// GIVEUP included, "Losses (PK)" (`0x1f70163`) for either player. OBSERVED
/// 2026-10-06: a Ranking Match the opponent gave up at 0-0 was listed to its
/// winner as "Losses (PK)". So a give-up is listed as a disconnection, the
/// nearest label the list has (CHOSEN); which of the two the client picks
/// follows the score (INFERRED), which [`listed_goals`] makes favour the
/// winner.
pub fn list_end_reason_2013(reason: pes_world::command::MatchEndReason) -> &'static str {
    match reason {
        pes_world::command::MatchEndReason::GaveUp => "DISCONN_FORFEITED",
        other => crate::pes2013_match::end_reason(other),
    }
}

/// The goals of `side` as PES 2013's results list shows them.
///
/// The list has no way to say who won except the score: its label for a
/// disconnection is one string for either result and a give-up falls to
/// "Losses (PK)" (READ, see [`list_end_reason_2013`]), and the result screen
/// that does carry a winner (`winner_side`) is not what this list reads. A
/// walk-out is booked with the score as it stood, so at a level score, or
/// with the leaver ahead, the list would show the winner no better than a
/// loss. CHOSEN: such a match is listed with the winner one goal ahead, in
/// the first period's column; the stored record and the ratings keep the real
/// score. What Konami's own list showed for a forfeit is not known.
fn listed_goals(m: &MatchRecord, side: Side) -> [u8; pes_world::model::PERIODS] {
    let mut goals = m.side(side).goals;
    let walked_out = matches!(
        m.reason,
        pes_world::command::MatchEndReason::GaveUp | pes_world::command::MatchEndReason::Forfeited
    );
    if let (true, Some(winner)) = (walked_out, m.winner) {
        let (mine, theirs) = (m.side(side).total(), m.side(side.other()).total());
        if winner == side && mine <= theirs {
            let owed = theirs - mine + 1;
            goals[0] = goals[0].saturating_add(owed.min(u32::from(u8::MAX)) as u8);
        }
    }
    goals
}

/// `CMD_GET_GAMERESULTS`, PES 2013.
///
/// OBSERVED, from the reply consumer `0x686a40`, which walks the list by
/// path: `rlist_num`, then per match `rlist[i].date` (number), `mode`,
/// `ex_type`, `pk_flag`, `no_match`, `match_category`, `gameend_reason`
/// (text, each through an enum table: `0x32`, `0x64` NO/YES for the three
/// flags, `0x21` for the reason), `score[j].score_*` for the two sides
/// (numbers), `team[j]` (numbers), and `player[k].name`, `is_restricted`,
/// `pid`, `has_guestplayer`, `rating`, `side` until a `name` is missing.
/// `side` goes through table `0x22`, HOME/AWAY, and places the player.
///
/// INFERRED: that `score[0]` and `team[0]` are the home side's, as PES
/// 2021's consumer uses them; that `ex_type` says extra time was played and
/// `pk_flag` penalties, from their names; that `date` is Unix seconds.
pub fn game_results_2013(record: &PlayerRecord) -> KvMessage {
    let mut reply = named("CMD_GET_GAMERESULTS");
    reply.set_num("rlist_num", record.matches.len() as i64);
    let entries = record
        .matches
        .iter()
        .map(|m| {
            let mut e = KvMessage::new();
            e.set_num("date", m.date);
            e.set_text("mode", PES2013_CATEGORY);
            e.set_text("ex_type", yes_no(m.extra_time()));
            e.set_text("pk_flag", yes_no(m.penalties()));
            e.set_text("no_match", yes_no(m.is_no_contest()));
            e.set_text("match_category", PES2013_CATEGORY);
            e.set_text("gameend_reason", list_end_reason_2013(m.reason));
            e.set_list(
                "score",
                vec![
                    score_record(&listed_goals(m, Side::Home)),
                    score_record(&listed_goals(m, Side::Away)),
                ],
            );
            e.set_num_array("team", &[team(m, Side::Home), team(m, Side::Away)]);
            // Every player on each side: the two captains, then the rest of a
            // team match, who take their side's rating (CHOSEN; only the
            // captains' progress is kept).
            let listed = |name: &str, pid: ProfileId, rating: i64, side: Side| {
                let mut p = KvMessage::new();
                p.set_text("name", name);
                p.set_text("is_restricted", "NO");
                p.set_num("pid", wire_pid(pid.get()));
                p.set_text("has_guestplayer", "NO");
                p.set_num("rating", rating);
                p.set_text("side", side_name(side));
                p
            };
            let mut players: Vec<KvMessage> = [Side::Home, Side::Away]
                .into_iter()
                .map(|side| {
                    let s = m.side(side);
                    listed(&s.name, s.profile, rating_after(s), side)
                })
                .collect();
            for side in [Side::Home, Side::Away] {
                for (pid, _) in m.extras.iter().filter(|(_, s)| *s == side) {
                    let name = record
                        .names
                        .iter()
                        .find(|(p, _)| p == pid)
                        .map_or("", |(_, n)| n.as_str());
                    players.push(listed(name, *pid, rating_after(m.side(side)), side));
                }
            }
            e.set_list("player", players);
            e
        })
        .collect();
    reply.set_list("rlist", entries);
    reply
}

/// How many ratings PES 2014's placement graph holds: its record stores at
/// most five (READ, setter 0xa22770 ignores an index of 5 or more) and the
/// screen's "Matches Left" is 6 minus the length of its point list, which
/// starts with one starting point (READ, 0x8f9d10; the list is seeded from
/// the table at 0x1b64b90, whose first value is 250).
pub const PLACEMENT_MATCHES: usize = 5;

/// Where the placement graph starts and how far it reaches. READ: the screen
/// draws each point as `value / 600.0` (0x8f9d10, constant at 0x1ac8e68) and
/// its seeded first point is 250.
const GRAPH_START: i64 = 250;
const GRAPH_TOP: i64 = 600;

/// `CMD_GET_BEGINNERRATING` for a ranking-match player: one `rating_list`
/// entry per ranked match the player has played, oldest first, at most
/// [`PLACEMENT_MATCHES`].
///
/// READ (0x164de90, handler 0xa6f920): the reply has `rqid`, `result`,
/// `rating_list`, an array of plain integers, and `rating_list_num`. The
/// client keeps the first five integers and counts the entries it read.
/// CHOSEN: an entry is the point the graph plots, the match's Elo change
/// applied to the graph's own starting point (250), kept inside the graph's
/// 0 to 600 range. Nothing reads the scale of the integers apart from that
/// division; the three tier rows are drawn by the client.
pub fn beginner_rating_2014(record: &PlayerRecord) -> KvMessage {
    let mut reply = named("CMD_GET_BEGINNERRATING");
    let start = i64::from(pes_world::standings::START_RATING);
    let points: Vec<i64> = record
        .matches
        .iter()
        .rev()
        .filter(|m| m.ranked)
        .filter_map(|m| {
            [Side::Home, Side::Away]
                .into_iter()
                .map(|side| m.side(side))
                .find(|s| s.profile == record.profile)
                .and_then(|s| s.progress)
        })
        .take(PLACEMENT_MATCHES)
        .map(|p| (GRAPH_START + i64::from(p.rating_after) - start).clamp(0, GRAPH_TOP))
        .collect();
    reply.set_num("rating_list_num", points.len() as i64);
    reply.set_num_array("rating_list", &points);
    reply
}

fn team(m: &MatchRecord, side: Side) -> i64 {
    m.side(side).team.map_or(0, i64::from)
}

/// `CMD_GET_LASTLOGINMATCHESRESULT`: the player's record as it stood at the
/// last login, next to the rank and rating now.
///
/// The ten names and their numeric type are OBSERVED (consumer `0x669b90`).
/// INFERRED from the names: `lost_before` is goals conceded and
/// `score_before` goals scored, the way `lostGoal` and `goal` are in
/// `CMD_GET_PLAYERINFO`.
///
/// **Chosen**: "before" is the record now. Nothing ends a match of a player
/// who is not connected, so the record at the last logout is the record at
/// this login; keeping a copy per player to say so would add nothing. The
/// rating is the World's (`pes_world::standings`).
pub fn last_login_2013(record: &PlayerRecord) -> KvMessage {
    let mut reply = named("CMD_GET_LASTLOGINMATCHESRESULT");
    let s = &record.stats;
    let rating = num(s.current_rating());
    for (field, value) in [
        ("match_before", num(s.played)),
        ("win_before", num(s.won)),
        ("draw_before", num(s.drawn)),
        ("lose_before", num(s.lost)),
        ("lost_before", num(s.goals_against)),
        ("score_before", num(s.goals_for)),
        ("rank_before", num(record.rank)),
        ("rank_after", num(record.rank)),
        ("rating_before", rating),
        ("rating_after", rating),
    ] {
        reply.set_num(field, value);
    }
    reply
}

/// How many of the player's last matches to measure `normalend_10_rate` over.
/// The number is in the field's name.
const RECENT: usize = 10;

/// `CMD_GET_NORMALEND_RATE`: the share of matches the player finished rather
/// than walked out of, over the last ten and over all, as a percentage.
///
/// Names and types OBSERVED (`corpus/pes2013/reference/command-schema.txt`).
/// Their meaning is INFERRED from the names. A player with no match has
/// walked out of none: 100. The `lastlogin_` pair repeats the current values,
/// for the reason [`last_login_2013`] gives.
pub fn finish_rate_2013(record: &PlayerRecord) -> KvMessage {
    let mut reply = named("CMD_GET_NORMALEND_RATE");
    let counted: Vec<&MatchRecord> = record
        .matches
        .iter()
        .filter(|m| !m.is_no_contest())
        .take(RECENT)
        .collect();
    let recent = if counted.is_empty() {
        100
    } else {
        let walked = counted
            .iter()
            .filter(|m| m.abandoned_by == Some(record.profile))
            .count();
        ((counted.len() - walked) * 100 / counted.len()) as i64
    };
    let all = i64::from(record.stats.finish_rate());
    reply.set_num("normalend_10_rate", recent);
    reply.set_num("normalend_all_rate", all);
    reply.set_num("lastlogin_normalend_10_rate", recent);
    reply.set_num("lastlogin_normalend_all_rate", all);
    reply
}

/// `CMD_GET_QUICKMATCHNUMBERS`: the Quick Match menu's data panel and Master
/// League's two counts.
///
/// READ: PES 2010's reader (`0x729fa0`) takes `rank_1vs1_num`, `rank_2vs2_num`
/// and `free_2vs2_num` as numbers, one per row of the panel (1 VS. 1 Ranking
/// Match, 2 VS. 2 Ranking Match, 2 VS. 2 Friendly Match; OBSERVED on the
/// screen, all zero while the reply carried none), and PES 2013's consumers
/// (`0x620d30`, `0x5c9690`) the same three plus `ml_match_num` and
/// `ml_coach_num`. INFERRED: they are the people in each mode at the moment,
/// not results. The client asks again every 30 seconds while the menu is up
/// (OBSERVED), which a lifetime total would not need, and Master League's
/// counts are queue sizes. The Master League counts stay zero (SEAM: Master
/// League Online has no queue here).
pub fn quick_match_numbers(numbers: &pes_world::command::QuickMatchNumbers) -> KvMessage {
    let mut reply = named("CMD_GET_QUICKMATCHNUMBERS");
    reply
        .set_num("rank_1vs1_num", i64::from(numbers.rank_1vs1))
        .set_num("rank_2vs2_num", i64::from(numbers.rank_2vs2))
        .set_num("free_2vs2_num", i64::from(numbers.free_2vs2))
        .set_num("ml_match_num", 0)
        .set_num("ml_coach_num", 0);
    reply
}

/// How many rows PES 2013 asks for and shows at most: its request always says
/// `records=100` and its parser stops at 100 rows (OBSERVED, `0x634100` and
/// `0x6343c0`).
pub const RANKING_PAGE: u32 = 100;

/// `CMD_GET_RANKING`'s request as a World command.
///
/// The client packs its question into one text field, `data`, as a query
/// string: `type=`, `&division=`, `&from=`, `&records=100`, `&pid=`, `&flag=`
/// (OBSERVED, the builder `0x634100`). `flag=1` is sent when the player asked
/// for their own position, and then the client looks for its own `pid` among
/// the rows it is sent (OBSERVED, `0x6339a0`), so the page holding that
/// player is the one to send.
///
/// `type` is the order, 1 to 7 (READ: the builder checks it against the
/// seven bytes at `0x14312a8` and sends nothing otherwise). The ranking
/// screen's Sort menu lists Rating, Wins, Draws, Losses, Matches,
/// Consecutive Wins and Win Rate (the message ids at `0x144203c`, built by
/// `0x6d4040`), and the task maps its sort index to `type` through the pairs
/// at `0x1431274` (`0x633880`): 0 to 6, 1 to 2, 2 to 3, 3 to 4, 4 to 1, 5 to
/// 5, 6 to 7. The task starts at index 0 and `type` 6 (`0x633f93`), so the
/// first entry, Rating, is 6, and the rest follow the menu's order
/// (INFERRED: the screen's write of the index was not found). Consecutive
/// Wins is read as the current run (CHOSEN; the client also has a "Most
/// Consecutive Wins" label). An unknown `type` reads as Rating.
///
/// **Chosen**: `division` selects nothing. This server keeps one ranking.
pub fn ranking_query(conn: ConnId, request: &KvMessage) -> Command {
    let ask = RankingAsk::from_query(request.text("data").unwrap_or(""));
    Command::GetRanking {
        conn,
        from: ask.from,
        count: ask.count,
        around: ask.around,
        order: ask.order,
    }
}

/// What one `CMD_GET_RANKING` asks for, read from its query string. See
/// [`ranking_query`] for each field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RankingAsk {
    pub from: u32,
    pub count: u32,
    pub around: Option<ProfileId>,
    pub order: RankOrder,
    /// PES 2010's weekly board: `weekid` names a past week (see
    /// [`crate::pes2010::weekly::period`]); `type` 9 to 15, with no `weekid`,
    /// is the current week in the columns of 1 to 7 (READ, 0x73bb60 adds 8).
    pub week: Option<Week>,
    /// A Division Rankings board: the client's division index, 0 (`D5`) to 4
    /// (`D1`), or `None` for every player. PES 2010, 2011 and 2012 send 4 to 0
    /// from their five division screens and 6 from all the others (READ:
    /// the builders 0x73bb60 and 0x5f0ad0 take it from the screen's mode).
    pub division: Option<u8>,
}

/// Which week a weekly ranking covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Week {
    Current,
    Period(i64),
}

impl Week {
    /// The `[start, end)` seconds the week covers at `now`.
    pub fn span(self, now: i64) -> (i64, i64) {
        match self {
            Week::Current => (crate::pes2010::weekly::week_start(now), i64::MAX),
            Week::Period(id) => crate::pes2010::weekly::period(id, now),
        }
    }
}

impl RankingAsk {
    /// From the query string itself, `type=6&division=4&from=0&...`.
    pub fn from_query(data: &str) -> Self {
        let pairs: Vec<(String, String)> = data
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Self::from_fields(&pairs)
    }

    /// From the same pairs already split, as an HTTP form arrives.
    pub fn from_fields(fields: &[(String, String)]) -> Self {
        let field = |key: &str| {
            fields
                .iter()
                .find(|(k, _)| k == key)
                .and_then(|(_, v)| v.trim().parse::<i64>().ok())
        };
        let count =
            field("records").map_or(RANKING_PAGE, |n| n.clamp(1, i64::from(RANKING_PAGE)) as u32);
        let from = field("from").map_or(0, |n| n.max(0) as u32);
        let around = match (field("flag"), field("pid")) {
            (Some(1), Some(pid)) => Some(ProfileId(pid as i32)),
            _ => None,
        };
        let kind = field("type");
        let week = match (field("weekid"), kind) {
            (Some(id), _) if id >= 0 => Some(Week::Period(id)),
            (_, Some(9..=15)) => Some(Week::Current),
            _ => None,
        };
        let kind = kind.map(|t| if (9..=15).contains(&t) { t - 8 } else { t });
        let order = match kind {
            Some(1) => RankOrder::Played,
            Some(2) => RankOrder::Won,
            Some(3) => RankOrder::Drawn,
            Some(4) => RankOrder::Lost,
            Some(5) => RankOrder::WinStreak,
            Some(7) => RankOrder::WinRate,
            _ => RankOrder::Rating,
        };
        let division = field("division")
            .filter(|d| (0..=4).contains(d))
            .map(|d| d as u8);
        Self {
            from,
            count,
            around,
            order,
            week,
            division,
        }
    }

    /// The ranked players this ask covers, best first: players with a match,
    /// narrowed to one division when the ask names one, in the order it names.
    ///
    /// The division is the rating's (`crate::pes2013_division::division_index`),
    /// the same rule as the board's own division column. CHOSEN: nothing
    /// establishes how Konami's server assigned PES 2010, 2011 or 2012 players
    /// to a division, and their lobbies report no division of their own.
    pub fn ranked(&self, players: &[RankEntry]) -> Vec<(ProfileId, PlayerStats)> {
        let mut ranked: Vec<(ProfileId, PlayerStats)> = players
            .iter()
            .filter(|e| e.stats.played > 0)
            .filter(|e| {
                self.division.is_none_or(|d| {
                    crate::pes2013_division::division_index(e.stats.current_rating()) == d
                })
            })
            .map(|e| (e.profile, e.stats))
            .collect();
        ranked.sort_by(|a, b| self.order.compare(a, b));
        ranked
    }
}

/// Where PES 2013's `RANK` url kind is served
/// (`crate::gateinfo::PES2013_URL_KINDS`); the path is this project's.
pub const RANKING_HTTP_PATH: &str = "/pes2013/ranking";

/// Where PES 2012's `RANK` url kind is served (this project's path). PES 2012
/// reads PES 2013's body (OBSERVED, its Overall and This Week's Rankings), so
/// the path only keeps its players and weeks apart from PES 2013's.
pub const RANKING_HTTP_PATH_2012: &str = "/pes2012/ranking";

/// The body PES 2013 fetches for `CMD_GET_RANKING`, or `None` for another
/// path.
///
/// READ (static, `pes13-online.bin`, 2026-10-05): this command never reaches
/// the lobby connection. The ranking task's builder (`0x634100`) looks up the
/// url list entry of kind index 0 (`0x53e1d0` on the list at `[0x16e98e8]`,
/// filled by the `CMD_GET_URLLIST` reader `0x54fdc0` through the kind table
/// at `0x1690828`, whose index 0 is `RANK`) and runs `strlen` on it with no
/// null check, then sends `uri` (that url) and `data` (the query string).
/// The network library's dispatcher gives `CMD_GET_RANKING` a handler of its
/// own (`0x10fa9ee`, constructor `0x12e3710`, vtable `0x15312a4`): it
/// requires both fields (`ERR_CLIENT_OPTFORMAT` otherwise), fetches `uri`
/// over HTTP with `data` as the body into a 64 KiB buffer (base `0x10e1b20`,
/// step `0x10e1970`), and writes the reply itself with
/// `result="NOERR", ranking_data="%s"` around the body (`0x12e36a0`, format
/// `0x14fd4b8`), or `result="ERR_CLIENT_SENDFAIL", ranking_data=""`.
///
/// So the body is the table [`ranking_2013_text`] renders, unwrapped. It
/// lands inside a quoted value the client then parses, which is why it may
/// hold no `"` or `\`; the table has neither. That the body goes out as a
/// POST is INFERRED from the call shape (url, buffer, body, body length),
/// the same as the `CMD_COMMON_HTTP` commands whose POSTs were observed;
/// the form is read the same way from either.
///
/// `players` is every ranked PES 2013 player, as the stored standings keep
/// them; the order the request names is applied here.
pub fn ranking_document_2013(
    path: &str,
    form: &[(String, String)],
    players: &[RankEntry],
    now: i64,
) -> Option<String> {
    if path != RANKING_HTTP_PATH && path != RANKING_HTTP_PATH_2012 {
        return None;
    }
    let ask = RankingAsk::from_fields(form);
    let ranked = if path == RANKING_HTTP_PATH_2012 {
        ask.ranked(players)
    } else {
        RankingAsk {
            division: None,
            ..ask
        }
        .ranked(players)
    };
    let name = |p: ProfileId| {
        players
            .iter()
            .find(|e| e.profile == p)
            .map(|e| e.name.clone())
            .unwrap_or_default()
    };
    let ranking = Ranking::page(&ranked, ask.from, ask.count, ask.around, name);
    // PES 2012's past week has PES 2011's header (READ, its parser 0x619680:
    // two dates, a placeholder, the total, then the rows); fed this one, the
    // dates showed 01/01 - 01/01 (OBSERVED).
    if path == RANKING_HTTP_PATH_2012 {
        if let Some(week @ Week::Period(_)) = ask.week {
            let (start, end) = week.span(now);
            return Some(total_count_line(&ranking_2010_week_text(
                &ranking,
                &ranking_date(start),
                &ranking_date(end),
            )));
        }
    }
    Some(ranking_2013_text(&ranking, &ranking_date(now)))
}

/// `CMD_GET_RANKING`: one text field, `ranking_data`, holding a table in
/// lines (OBSERVED, the consumer `0x634c30` and its two line parsers).
///
/// The parser `0x6343c0` reads line 1 as the number of ranked players
/// (lines count from 0; line 0 is skipped), line 2
/// as a date (six numbers, `YYYY/MM/DD HH:MM:SS`; the separators are
/// INFERRED from how the stream reader is called), skips lines 3 to 10, and
/// takes every later line as one row. Its alternative, `0x634810`, which the
/// client uses for one category, reads the count from line 3 and its rows
/// from line 4: the count is written on line 3 too, and lines 4 to 10 are
/// blank, which that parser drops as rows with the wrong number of columns.
///
/// The count line is two numbers. READ, `0x633e20`: a string stream does
/// `>> int >> char >> int` and the count is the second number; the read
/// succeeds only when neither fail nor bad is set, and anything else stores 0.
/// A bare `2` fails at the `char` (end of stream), which is the "Number of
/// Users 0" OBSERVED 2026-10-06: that label is the same count (`0x5ed820`
/// copies it to the list widget's `+0x1b0`, which `0x6d415b` formats). The
/// first number is read and dropped; it is sent as the page's row count and
/// the separator as `,` (both CHOSEN).
///
/// A row is exactly eighteen comma-separated columns or it is dropped
/// (OBSERVED, `0x6339a0`). Of those the client reads eleven:
///
/// | col | stored at | what it is |
/// |---|---|---|
/// | 0 | `+0x24` | rank from 1 (OBSERVED: the client pages to `(rank-1)/100*100`) |
/// | 1 | `+0x48` | pid (OBSERVED: compared with its own) |
/// | 2 | the row's text | name (OBSERVED) |
/// | 3 | not read | |
/// | 4 | `+0x34` | matches played (INFERRED: the divisor of a percentage) |
/// | 5 | `+0x28` | wins (INFERRED: `100 * col5 / col4`) |
/// | 6, 7 | `+0x2c`, `+0x30` | draws and losses (OBSERVED: the "W D L" page) |
/// | 8 | `+0x38` | consecutive wins (OBSERVED: the list's "Streak" page shows it) |
/// | 9 | `+0x1c`, a byte | the division, 5 when the column is empty (OBSERVED default) |
/// | 10 | `+0x20` | rating (INFERRED); the World's (`pes_world::standings`) |
///
/// Column 9 is INFERRED to be the client's division index, table `0x1d`'s
/// order (0 `D5` .. 4 `D1`, 5 `NONE`): the empty column's default is that
/// table's `NONE`, and the client's other division indexes use the same order
/// (`crate::pes2013_division::division_index`). It is the rating's division.
///
/// A name cannot hold the separators, so commas and line breaks in one are
/// sent as spaces (chosen). The text goes out with its line breaks as they
/// are; the client's writer escapes only `\` and `"` (OBSERVED, `0x5876d0`),
/// and neither can occur in this table.
pub fn ranking_2013(ranking: &Ranking, date: &str) -> KvMessage {
    let mut reply = named("CMD_GET_RANKING");
    reply.set_text("ranking_data", &ranking_2013_text(ranking, date));
    reply
}

/// The table [`ranking_2013`] carries, as text. See there for its lines and
/// columns.
pub fn ranking_2013_text(ranking: &Ranking, date: &str) -> String {
    let mut lines: Vec<String> = Vec::with_capacity(11 + ranking.entries.len());
    let count = format!("{},{}", ranking.entries.len(), ranking.total);
    lines.push(String::new());
    lines.push(count.clone());
    lines.push(date.to_string());
    lines.push(count);
    lines.extend(std::iter::repeat_n(String::new(), 7));
    for e in &ranking.entries {
        let s: &PlayerStats = &e.stats;
        let name: String = e
            .name
            .chars()
            .map(|c| {
                if matches!(c, ',' | '\n' | '\r' | '"' | '\\') {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        let mut columns: Vec<String> = vec![
            e.rank.to_string(),
            e.profile.get().to_string(),
            name,
            "0".into(),
            s.played.to_string(),
            s.won.to_string(),
            s.drawn.to_string(),
            s.lost.to_string(),
            s.win_streak.to_string(),
            crate::pes2013_division::division_index(s.current_rating()).to_string(),
            s.current_rating().to_string(),
        ];
        columns.resize(18, "0".into());
        lines.push(columns.join(","));
    }
    lines.join("\n")
}

/// Where PES 2010's `RANK` and `RANK_WEEK` url kinds are served (this
/// project's path; only the kinds are the client's).
pub const RANKING_HTTP_PATH_2010: &str = "/pes2010/ranking";

/// The body PES 2010 reads for `CMD_GET_RANKING`: the same network-library
/// command and the same 18-column rows as PES 2013's (READ, the row reader
/// `0x729290`), with a header of its own.
///
/// READ, `0x7297a0`: the text is split with `strtok` on `\n`, which drops
/// empty lines, so every header line has to hold something. The first line is
/// skipped (the switch is entered with -1: OBSERVED, with it missing the count
/// and date were unreadable and the first row was taken for the asker's own),
/// then `<count>/<total>` (the second number is kept), a date
/// `YYYY-MM-DD HH:MM:SS`, seven skipped lines, the asking player's own row (a
/// line that does not parse as a row is ignored) and every later line is a
/// row, at most 100. The division column is read as
/// `4 - n`, `5` meaning none; the columns are PES 2013's, whose layout
/// [`ranking_2013_text`] writes, and which this client's reader shares by
/// position (INFERRED from the shared reader; the screen is the check).
pub fn ranking_2010_text(ranking: &Ranking, date: &str) -> String {
    let mut lines: Vec<String> = vec![
        "0".to_string(),
        format!("{}/{}", ranking.entries.len(), ranking.total),
        date.replace('/', "-"),
    ];
    lines.extend(std::iter::repeat_n("0".to_string(), 8));
    for row in ranking_2013_text(ranking, date).lines().skip(11) {
        lines.push(row.to_string());
    }
    lines.join("\n")
}

/// `CMD_GET_RANKING` for PES 2010, or `None` for another path.
pub fn ranking_document_2010(
    path: &str,
    form: &[(String, String)],
    players: &[RankEntry],
    now: i64,
) -> Option<String> {
    if path != RANKING_HTTP_PATH_2010 {
        return None;
    }
    // OBSERVED (2026-10-22): a row's division column is labelled with the
    // client's own order (0 `D3C` up to 4 `D1`) as sent, the same index as
    // PES 2011 and the Division Rankings request. The `4 - n` the row
    // reader (0x729290) applies is undone by its label table, so no mirror
    // is sent: with it a 545 rated player showed as D2 and a 455 one as D1.
    Some(ranking_body_2010_family(form, players, now))
}

/// PES 2010's body and PES 2011's share their layouts; this builds them with
/// the division column as PES 2013 writes it.
fn ranking_body_2010_family(form: &[(String, String)], players: &[RankEntry], now: i64) -> String {
    let ask = RankingAsk::from_fields(form);
    let ranked = ask.ranked(players);
    let name = |p: ProfileId| {
        players
            .iter()
            .find(|e| e.profile == p)
            .map(|e| e.name.clone())
            .unwrap_or_default()
    };
    let ranking = Ranking::page(&ranked, ask.from, ask.count, ask.around, name);
    match ask.week {
        Some(week @ Week::Period(_)) => {
            let (start, end) = week.span(now);
            ranking_2010_week_text(&ranking, &ranking_date(start), &ranking_date(end))
        }
        _ => ranking_2010_text(&ranking, &ranking_date(now)),
    }
}

/// Where PES 2011's `RANK` and `RANK_WEEK` url kinds are served (this
/// project's path).
pub const RANKING_HTTP_PATH_2011: &str = "/pes2011/ranking";

/// `CMD_GET_RANKING` for PES 2011, or `None` for another path. READ (0x5f0e10,
/// 0x5f1260): PES 2010's two layouts and rows, read with `getline`, which
/// keeps empty lines, and the count line (see [`total_count_line`]). Its
/// screens ask the same way
/// as PES 2010's: `type` 9 to 15 for This Week's, `weekid=0` for Last
/// Week's (0x5905b0), which is [`crate::pes2010::weekly::period`]'s 0.
pub fn ranking_document_2011(
    path: &str,
    form: &[(String, String)],
    players: &[RankEntry],
    now: i64,
) -> Option<String> {
    if path != RANKING_HTTP_PATH_2011 {
        return None;
    }
    Some(total_count_line(&ranking_body_2010_family(
        form, players, now,
    )))
}

/// PES 2010's body with each `n/total` count line written `n,total`, PES
/// 2013's spelling. OBSERVED on PES 2012's past week: "3,3" showed
/// "Registered Players 3" and a bare "3" showed 0, as a bare total did on
/// every PES 2011 board.
fn total_count_line(body: &str) -> String {
    body.lines()
        .map(|line| match line.split_once('/') {
            Some((shown, total))
                if !shown.is_empty()
                    && shown.bytes().all(|b| b.is_ascii_digit())
                    && total.bytes().all(|b| b.is_ascii_digit()) =>
            {
                format!("{shown},{total}")
            }
            _ => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A past week's board for PES 2010. READ (0x729a70, which the client uses
/// for a period other than the current week): the end and start of the week
/// as `YYYY-MM-DD HH:MM:SS`, the player's own row (a placeholder here, as on
/// the other boards; `strtok` drops an empty line), `n/total`, then the same
/// 18-column rows.
pub fn ranking_2010_week_text(ranking: &Ranking, start: &str, end: &str) -> String {
    let mut lines: Vec<String> = vec![
        end.replace('/', "-"),
        start.replace('/', "-"),
        "0".to_string(),
        format!("{}/{}", ranking.entries.len(), ranking.total),
    ];
    for row in ranking_2013_text(ranking, end).lines().skip(11) {
        lines.push(row.to_string());
    }
    lines.join("\n")
}

/// Seconds since the Unix epoch as `YYYY/MM/DD HH:MM:SS`, in UTC.
pub fn ranking_date(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil-from-days, proleptic Gregorian.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}/{month:02}/{day:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

// --- PES 2021 ---

/// `rankmatch_stats`, the record on PES 2021's `CMD_GET_PLAYERINFO`.
///
/// OBSERVED, the decoder `0x141e39630`: the value is a nested document;
/// inside it `division` is text, `rating` a signed 32-bit number,
/// `max_weekly_point` and `current_weekly_point` unsigned, and the eight
/// counters numbers. `rating` is the World's (`pes_world::standings`).
/// `division` is left out: the table this command's converter reads it
/// through was not traced (the Online Divisions reply's was, see
/// `crate::pes2021_division`), and an absent key keeps the client's default
/// where a value outside the table would not.
pub fn rankmatch_stats(stats: &PlayerStats) -> KvMessage {
    let mut r = KvMessage::new();
    r.set_num("rating", num(stats.current_rating()))
        .set_num("match_num", num(stats.played))
        .set_num("win_num", num(stats.won))
        .set_num("lose_num", num(stats.lost))
        .set_num("draw_num", num(stats.drawn))
        .set_num("contWin_num", num(stats.win_streak))
        .set_num("contWinMax_num", num(stats.best_win_streak))
        .set_num("goal", num(stats.goals_for))
        .set_num("lostGoal", num(stats.goals_against));
    r
}

/// What PES 2021 calls a quick match in its results. READ: the per-match
/// converter (`0x14105c5d0`) looks `match_category` up in the 25-entry table
/// of getter `0x141b9f820` (`0x143800750`, filled at `0x14021a9e5`):
/// `RANK_MATCH`, `MYCLUB_RANK_MATCH`, `COMPE_MATCH`, `MYCLUB_COMPE_MATCH`, the
/// two `_COACH` kinds, `MYCLUB_VSCOM`, and on to `MYCLUB_MATCHDAY_COOP`; a
/// spelling not in it is index 0. It has no quick match, so a quick match is
/// `RANK_MATCH`, which the results list labels "Online Divisions" (OBSERVED
/// 2026-10-06 for a category the table lacks).
const PES2021_CATEGORY: &str = "RANK_MATCH";

/// `CMD_GET_GAMERESULTS`, PES 2021.
///
/// OBSERVED, the decoder `0x141c7efa0` and the per-match converter
/// `0x14105c5d0`: `rlist_num`, and `rlist`, a list of documents each holding
/// `date` (unsigned number), `player` (a list of documents: `pid`, `pname`
/// as the usual name record, `side` HOME/AWAY which places the player,
/// `is_com`, `is_follow`, `is_guest` compared with `YES`), `team` (a plain
/// array of numbers, `team[0]` home and `team[1]` away), `score` (a list of
/// two documents, home then away, each [`score_record`]), `match_category`
/// and `gameend_reason` (text, each through its table). The converter sums a
/// side's four periods and compares the sums, then the penalties, against
/// the requester's side to decide what the row shows; that is how it reads
/// who won.
///
/// Left out: `ex_type`, `pk_flag` and `no_match`, which the decoder keeps and
/// the converter never reads, and `cpu_level`, whose table was not read. An
/// absent key keeps the client's default.
pub fn game_results_2021(record: &PlayerRecord) -> KvMessage {
    let mut reply = named("CMD_GET_GAMERESULTS");
    reply.set_num("rlist_num", record.matches.len() as i64);
    let entries = record
        .matches
        .iter()
        .map(|m| {
            let mut e = KvMessage::new();
            e.set_num("date", m.date.max(0));
            e.set_list(
                "player",
                [Side::Home, Side::Away]
                    .into_iter()
                    .map(|side| {
                        let s = m.side(side);
                        let mut p = KvMessage::new();
                        p.set_num("pid", i64::from(s.profile.get() as u32));
                        p.set_record("pname", crate::pairing::player_name(&s.name));
                        p.set_text("side", side_name(side));
                        p.set_text("is_com", "NO");
                        p.set_text("is_follow", "NO");
                        p.set_text("is_guest", "NO");
                        p
                    })
                    .collect(),
            );
            e.set_num_array("team", &[team(m, Side::Home), team(m, Side::Away)]);
            e.set_list(
                "score",
                vec![score_record(&m.home.goals), score_record(&m.away.goals)],
            );
            e.set_text("match_category", PES2021_CATEGORY);
            e.set_text("gameend_reason", crate::pairing::end_reason(m.reason));
            e
        })
        .collect();
    reply.set_list("rlist", entries);
    reply
}

/// `CMD_GET_GAME_SCORE`, PES 2021: the score of the match the asker's room is
/// playing.
///
/// READ, the reply class `0x141ca84f0` and its decoder `0x141ca8e80`: `team`
/// is a growable array of numbers and `score` a growable array of documents,
/// each holding `score_1st`, `score_2nd`, `score_ex1st`, `score_ex2nd` and
/// `score_pk` as numbers (a document reads as the five numbers in that
/// order). INFERRED from the match record's own reply, which this mirrors:
/// entry 0 is the home side and entry 1 the away side. The request names only
/// `pid`, so the match is the one the asker's room is in (INFERRED). A player
/// in no room gets empty arrays.
///
/// CHOSEN: an unknown team is 0, as in the results list. PES 2021 reports its
/// score once, with the result, so the arrays read zeros while a match runs.
pub fn game_score_2021(score: Option<&pes_world::command::RoomScore>) -> KvMessage {
    let mut reply = named("CMD_GET_GAME_SCORE");
    match score {
        Some(s) => {
            reply.set_num_array(
                "team",
                &[
                    s.home_team.map_or(0, i64::from),
                    s.away_team.map_or(0, i64::from),
                ],
            );
            reply.set_list(
                "score",
                vec![score_record(&s.home_goals.0), score_record(&s.away_goals.0)],
            );
        }
        None => {
            reply.set_num_array("team", &[]);
            reply.set_list("score", Vec::new());
        }
    }
    reply
}

// --- PES 2017 ---

/// `CMD_GET_GAMERESULTS`, PES 2017.
///
/// OBSERVED, the decoder `0x3f77194`
/// (`game-results-decoder.c`): `rlist_num`, then per
/// match `rlist[i].date` (number), `ex_type`, `pk_flag`, `no_match` (text, PES 2013's same
/// three flags), `player` (a nested list, each entry `pid` (number), `name`, `side`, `is_com` -
/// `npid`, `xuid`, `xuid_one` and `cpu_level` are left out: this server's players are never
/// CPU-controlled and carry no Sony platform identity), `team` (numbers, home then away),
/// `score` (the same nested pair PES 2013 and PES 2021 send), `match_category`,
/// `gameend_reason`.
///
/// INFERRED: `match_category`'s and `gameend_reason`'s actual spellings, carried over from
/// PES 2013's read tables ([`PES2013_CATEGORY`], `crate::pes2013_match::end_reason`) because
/// this decoder stores whatever text arrives without comparing it to a table of its own, so
/// nothing here settles which strings a results screen expects.
pub fn game_results_2017(record: &PlayerRecord) -> KvMessage {
    game_results_2017_shape(record, false)
}

/// `CMD_GET_GAMERESULTS`, PES 2019: PES 2017's reply with each player's `pname` record.
///
/// OBSERVED (2026-10-31): the reply without `pname` made the client's own default name
/// text, "NotImplement", the name of both players of every row. A breakpoint on the entry
/// builder `0x1491aa240` (called from the results handler `0x148eeaf60` with the player
/// record's name string) showed that string already reading "NotImplement" at both of the
/// `pname` record's text fields on arrival, so the text is the decoder's default for an absent
/// `pname`, not something the team lookup produces. The decoder's field list
/// (`corpus/pes2019/reference/command-schema.txt`) has `pname`, `xuid_one`, `psn_user_id`
/// (`account_id`, `online_id`, `is_valid_cache`) and `is_deleted` under `player`.
pub fn game_results_2019(record: &PlayerRecord) -> KvMessage {
    game_results_2017_shape(record, true)
}

fn game_results_2017_shape(record: &PlayerRecord, with_pname: bool) -> KvMessage {
    let mut reply = named("CMD_GET_GAMERESULTS");
    reply.set_num("rlist_num", record.matches.len() as i64);
    let entries = record
        .matches
        .iter()
        .map(|m| {
            let mut e = KvMessage::new();
            e.set_num("date", m.date);
            e.set_text("ex_type", yes_no(m.extra_time()));
            e.set_text("pk_flag", yes_no(m.penalties()));
            e.set_text("no_match", yes_no(m.is_no_contest()));
            e.set_list(
                "player",
                [Side::Home, Side::Away]
                    .into_iter()
                    .map(|side| {
                        let s = m.side(side);
                        let mut p = KvMessage::new();
                        p.set_num("pid", wire_pid(s.profile.get()));
                        p.set_text("name", &s.name);
                        if with_pname {
                            p.set_record("pname", crate::pairing::player_name(&s.name));
                        }
                        p.set_text("side", side_name(side));
                        p.set_text("is_com", "NO");
                        p
                    })
                    .collect(),
            );
            e.set_num_array("team", &[team(m, Side::Home), team(m, Side::Away)]);
            e.set_list(
                "score",
                vec![score_record(&m.home.goals), score_record(&m.away.goals)],
            );
            e.set_text("match_category", PES2013_CATEGORY);
            e.set_text("gameend_reason", crate::pes2013_match::end_reason(m.reason));
            e
        })
        .collect();
    reply.set_list("rlist", entries);
    reply
}

/// Which results PES 2021 asks for, by `game_res_type`: `ALL`, `RANK`,
/// `MYCLUB`, `PESLEAGUE` (OBSERVED, the table at `0x143800ab0`). This
/// server's matches are quick matches, which belong to the first two; for
/// the others there is nothing to list and the request is left to the
/// handlers behind (chosen).
pub fn lists_quick_matches(request: &KvMessage) -> bool {
    matches!(
        request.text("game_res_type"),
        None | Some("") | Some("ALL") | Some("RANK")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PES 2011 reads the count line as PES 2013 writes it, in both layouts.
    #[test]
    fn pes2011_counts_its_ranking_as_pes2013_does() {
        let form = |q: &str| -> Vec<(String, String)> {
            q.split('&')
                .filter_map(|p| p.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let overall =
            ranking_document_2011(RANKING_HTTP_PATH_2011, &form("type=6&division=6"), &[], 0)
                .unwrap();
        assert_eq!(overall.lines().nth(1), Some("0,0"));
        let last = ranking_document_2011(
            RANKING_HTTP_PATH_2011,
            &form("type=6&division=6&weekid=0"),
            &[],
            0,
        )
        .unwrap();
        assert_eq!(last.lines().nth(3), Some("0,0"));
        assert!(ranking_document_2011("/elsewhere", &[], &[], 0).is_none());
    }

    fn division_players() -> Vec<RankEntry> {
        [(1, 500u32), (2, 650), (3, 850), (4, 660)]
            .into_iter()
            .map(|(id, rating)| RankEntry {
                rank: 0,
                profile: ProfileId(id),
                name: format!("p{id}"),
                stats: PlayerStats {
                    played: 3,
                    won: id as u32,
                    rating,
                    ..Default::default()
                },
            })
            .collect()
    }

    fn query(q: &str) -> Vec<(String, String)> {
        q.split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// Division Rankings: `division` 4..0 narrows PES 2010, 2011 and 2012 to
    /// that division, ranks restart at 1, and 6 (every other screen) keeps all.
    #[test]
    fn a_division_board_lists_that_division_only() {
        let players = division_players();
        for (path, doc) in [
            (RANKING_HTTP_PATH_2010, 0usize),
            (RANKING_HTTP_PATH_2011, 1),
            (RANKING_HTTP_PATH_2012, 2),
        ] {
            let ask = |q: &str| -> String {
                let form = query(q);
                match doc {
                    0 => ranking_document_2010(path, &form, &players, 0),
                    1 => ranking_document_2011(path, &form, &players, 0),
                    _ => ranking_document_2013(path, &form, &players, 0),
                }
                .unwrap()
            };
            let rows = |body: &str| -> Vec<String> {
                body.lines()
                    .filter(|l| l.split(',').count() == 18)
                    .map(|l| l.split(',').take(3).collect::<Vec<_>>().join(","))
                    .collect()
            };
            let all = ask("type=6&division=6&from=0&records=100&pid=1&flag=0");
            assert_eq!(rows(&all).len(), 4, "{path}");
            let d3 = ask("type=2&division=2&from=0&records=100&pid=1&flag=0");
            assert_eq!(rows(&d3), vec!["1,4,p4", "2,2,p2"], "{path}: {d3}");
            let d1 = ask("type=6&division=4&from=0&records=100&pid=1&flag=0");
            assert_eq!(rows(&d1), vec!["1,3,p3"], "{path}");
            let none = ask("type=6&division=3&from=0&records=100&pid=1&flag=0");
            assert!(rows(&none).is_empty(), "{path}");
        }
    }

    /// "Find my position" on a division board pages within the division.
    #[test]
    fn a_division_board_finds_the_player_within_it() {
        let ask = RankingAsk::from_query("type=6&division=2&from=0&records=1&pid=2&flag=1");
        let ranked = ask.ranked(&division_players());
        let page = Ranking::page(&ranked, ask.from, ask.count, ask.around, |_| String::new());
        assert_eq!(page.total, 2);
        assert_eq!(page.entries[0].profile, ProfileId(2));
        assert_eq!(page.entries[0].rank, 2);
    }

    /// PES 2010 and PES 2011 are both sent the rating's own division index.
    #[test]
    fn pes2010_gets_the_division_column_as_sent_to_2011() {
        let players = division_players();
        let form = query("type=6&division=4&from=0&records=100&pid=1&flag=0");
        let col9 = |body: String| -> String {
            body.lines()
                .find(|l| l.split(',').count() == 18)
                .unwrap()
                .split(',')
                .nth(9)
                .unwrap()
                .to_string()
        };
        assert_eq!(
            col9(ranking_document_2010(RANKING_HTTP_PATH_2010, &form, &players, 0).unwrap()),
            "4"
        );
        assert_eq!(
            col9(ranking_document_2011(RANKING_HTTP_PATH_2011, &form, &players, 0).unwrap()),
            "4"
        );
    }

    /// PES 2010 names a past week by `weekid` and the current week by a
    /// `type` 8 above the column's own.
    #[test]
    fn a_weekly_ranking_request_names_its_week() {
        let past =
            RankingAsk::from_query("type=2&division=6&from=0&records=100&weekid=1&pid=1&flag=0");
        assert_eq!(past.week, Some(Week::Period(1)));
        assert_eq!(past.order, RankOrder::Won);
        let current = RankingAsk::from_query("type=10&division=6&from=0&records=100&pid=1&flag=0");
        assert_eq!(current.week, Some(Week::Current));
        assert_eq!(current.order, RankOrder::Won);
        assert_eq!(RankingAsk::from_query("type=6&division=6").week, None);
    }
    use pes_proto::KvValue;
    use pes_world::command::MatchEndReason;
    use pes_world::ids::MatchId;
    use pes_world::model::Period;
    use pes_world::records::{MatchSide, RankEntry, RecordView};

    #[test]
    fn the_game_score_carries_a_team_and_five_periods_per_side() {
        use pes_world::command::RoomScore;
        use pes_world::model::PeriodGoals;
        let r = game_score_2021(Some(&RoomScore {
            home_team: Some(7),
            away_team: None,
            home_goals: PeriodGoals([1, 2, 0, 0, 3]),
            away_goals: PeriodGoals([0, 1, 0, 1, 0]),
        }));
        assert_eq!(r.command(), Some("CMD_GET_GAME_SCORE"));
        assert_eq!(r.array("team").map(<[_]>::len), Some(2));
        let score = r.list("score").unwrap();
        assert_eq!(score.len(), 2);
        assert_eq!(score[0].num("score_2nd"), Some(2));
        assert_eq!(score[0].num("score_pk"), Some(3));
        assert_eq!(score[1].num("score_ex2nd"), Some(1));
        let none = game_score_2021(None);
        assert!(none.list("score").is_none_or(<[_]>::is_empty));
    }

    fn record(view: RecordView) -> PlayerRecord {
        let side = |p: i32, goals| MatchSide {
            profile: ProfileId(p),
            name: format!("p{p}"),
            team: Some(10 + p as u16),
            goals,
            progress: None,
        };
        let played = MatchRecord {
            match_id: MatchId(1),
            date: 1_790_000_000,
            home: side(1, [1, 0, 1, 0, 0]),
            away: side(2, [0, 1, 0, 0, 0]),
            winner: Some(Side::Home),
            reason: MatchEndReason::Normal,
            abandoned_by: None,
            last_period: Period::ExtraFirst,
            duration: 0,
            started_at: 0,
            extras: Vec::new(),
            ranked: true,
            coop: None,
            season: 0,
            extra: None,
        };
        let mut walked = played.clone();
        walked.match_id = MatchId(2);
        walked.reason = MatchEndReason::GaveUp;
        walked.abandoned_by = Some(ProfileId(1));
        walked.winner = Some(Side::Away);
        PlayerRecord {
            view,
            profile: ProfileId(1),
            name: "p1".into(),
            stats: PlayerStats {
                played: 2,
                won: 1,
                lost: 1,
                goals_for: 4,
                goals_against: 2,
                disconnects: 1,
                ..Default::default()
            },
            rank: 3,
            matches: vec![walked, played],
            names: Vec::new(),
        }
    }

    fn placement_progress(after: u32) -> Option<pes_world::standings::Progress> {
        use pes_world::standings::{DivisionStanding, Finish, Progress};
        Some(Progress {
            finish: Finish::Win,
            rating_before: 500,
            rating_after: after,
            points: 3,
            standing: DivisionStanding::default(),
            shared: false,
            ladder_delta: 0,
        })
    }

    #[test]
    fn pes2014_placement_graph_lists_ranked_ratings_oldest_first() {
        let mut r = record(RecordView::BeginnerRating);
        // `matches` is newest first; add an unranked match that must not be
        // listed.
        r.matches[0].home.progress = placement_progress(484);
        r.matches[1].home.progress = placement_progress(516);
        let mut friendly = r.matches[1].clone();
        friendly.ranked = false;
        friendly.home.progress = placement_progress(900);
        r.matches.insert(0, friendly);
        let reply = beginner_rating_2014(&r);
        assert_eq!(reply.command(), Some("CMD_GET_BEGINNERRATING"));
        assert_eq!(reply.num("rating_list_num"), Some(2));
        // 250 + (516 - 500), then 250 + (484 - 500)
        assert_eq!(
            reply.array("rating_list").unwrap(),
            &[KvValue::Number(266), KvValue::Number(234)]
        );
    }

    #[test]
    fn pes2014_placement_graph_is_empty_before_a_ranked_match_and_capped_at_five() {
        let reply = beginner_rating_2014(&record(RecordView::BeginnerRating));
        assert_eq!(reply.num("rating_list_num"), Some(0));
        assert!(reply.array("rating_list").is_none_or(<[_]>::is_empty));
        let mut r = record(RecordView::BeginnerRating);
        let base = r.matches[0].clone();
        r.matches = (0..8)
            .map(|i| {
                let mut m = base.clone();
                m.home.progress = placement_progress(1000 + i);
                m
            })
            .collect();
        let reply = beginner_rating_2014(&r);
        assert_eq!(reply.num("rating_list_num"), Some(5));
        // clamped to the graph's top
        assert!(reply
            .array("rating_list")
            .unwrap()
            .iter()
            .all(|v| *v == KvValue::Number(600)));
    }

    #[test]
    fn pes2013_lists_each_match_by_the_paths_its_consumer_reads() {
        let reply = game_results_2013(&record(RecordView::MatchResults));
        assert_eq!(reply.num("rlist_num"), Some(2));
        let first = &reply.list("rlist").unwrap()[1];
        assert_eq!(first.text("ex_type"), Some("YES"));
        assert_eq!(first.text("gameend_reason"), Some("NORMAL_END"));
        let score = first.list("score").unwrap();
        assert_eq!(
            (
                score[0].num("score_1st"),
                score[0].num("score_ex1st"),
                score[1].num("score_2nd")
            ),
            (Some(1), Some(1), Some(1))
        );
        assert_eq!(first.array("team").map(|t| t.len()), Some(2));
        let players = first.list("player").unwrap();
        assert_eq!(
            (players[1].num("pid"), players[1].text("side")),
            (Some(2), Some("AWAY"))
        );
        // GIVEUP is past the list's five labelled reasons (read from the
        // client), so a give-up is listed as a disconnection.
        assert_eq!(
            reply.list("rlist").unwrap()[0].text("gameend_reason"),
            Some("DISCONN_FORFEITED")
        );
    }

    #[test]
    fn a_give_up_at_a_level_score_is_listed_won_for_the_winner_only() {
        let mut r = record(RecordView::MatchResults);
        let m = &mut r.matches[0];
        m.home.goals = [0; 5];
        m.away.goals = [0; 5];
        let reply = game_results_2013(&r);
        let score = reply.list("rlist").unwrap()[0]
            .list("score")
            .unwrap()
            .to_vec();
        let total = |s: &KvMessage| {
            [
                "score_1st",
                "score_2nd",
                "score_ex1st",
                "score_ex2nd",
                "score_pk",
            ]
            .iter()
            .filter_map(|k| s.num(k))
            .sum::<i64>()
        };
        // The record says the giver (home, profile 1) lost to away.
        assert!(
            total(&score[1]) > total(&score[0]),
            "the winner reads ahead"
        );
        // A give-up the giver was losing anyway is left as it was played,
        // and the stored record is untouched.
        assert_eq!(r.matches[0].away.total(), 0);
        let mut ahead = r.clone();
        ahead.matches[0].away.goals = [3, 0, 0, 0, 0];
        let reply = game_results_2013(&ahead);
        let score = reply.list("rlist").unwrap()[0]
            .list("score")
            .unwrap()
            .to_vec();
        assert_eq!((total(&score[0]), total(&score[1])), (0, 3));
    }

    #[test]
    fn the_results_list_names_every_player_of_a_team_match() {
        let mut r = record(RecordView::MatchResults);
        r.matches[1].extras = vec![(ProfileId(3), Side::Home), (ProfileId(4), Side::Away)];
        r.names = vec![(ProfileId(3), "p3".into()), (ProfileId(4), "p4".into())];
        let reply = game_results_2013(&r);
        let players = reply.list("rlist").unwrap()[1]
            .list("player")
            .unwrap()
            .to_vec();
        let seen: Vec<(i64, &str)> = players
            .iter()
            .map(|p| (p.num("pid").unwrap(), p.text("side").unwrap()))
            .collect();
        assert_eq!(
            seen,
            vec![(1, "HOME"), (2, "AWAY"), (3, "HOME"), (4, "AWAY")]
        );
        assert_eq!(players[3].text("name"), Some("p4"));
    }

    #[test]
    fn pes2019_players_carry_the_pname_record_the_decoder_reads() {
        let reply = game_results_2019(&record(RecordView::MatchResults));
        let first = &reply.list("rlist").unwrap()[1];
        let players = first.list("player").unwrap();
        let pname = players[1].record("pname").expect("pname record");
        assert_eq!(pname.text("name"), Some("p2"));
        assert_eq!(
            players[1]
                .record("pname")
                .and_then(|p| p.record("psn_user_id"))
                .and_then(|r| r.text("online_id")),
            Some("p2")
        );
        assert!(game_results_2017(&record(RecordView::MatchResults))
            .list("rlist")
            .unwrap()[1]
            .list("player")
            .unwrap()[1]
            .record("pname")
            .is_none());
    }

    #[test]
    fn pes2017_lists_each_match_with_a_flat_player_and_no_rating() {
        let reply = game_results_2017(&record(RecordView::MatchResults));
        assert_eq!(reply.num("rlist_num"), Some(2));
        let first = &reply.list("rlist").unwrap()[1];
        assert_eq!(first.text("ex_type"), Some("YES"));
        assert_eq!(first.text("gameend_reason"), Some("NORMAL_END"));
        let players = first.list("player").unwrap();
        assert_eq!(
            (players[1].num("pid"), players[1].text("side")),
            (Some(2), Some("AWAY"))
        );
        assert_eq!(players[1].text("is_com"), Some("NO"));
        assert!(
            players[1].get("rating").is_none(),
            "PES 2017's decoder has no rating field"
        );
        let score = first.list("score").unwrap();
        assert_eq!(
            (score[0].num("score_1st"), score[1].num("score_2nd")),
            (Some(1), Some(1))
        );
    }

    #[test]
    fn pes2013_last_login_and_finish_rate_come_from_the_record() {
        let r = record(RecordView::LastLogin);
        let last = last_login_2013(&r);
        assert_eq!(
            (
                last.num("match_before"),
                last.num("win_before"),
                last.num("score_before")
            ),
            (Some(2), Some(1), Some(4))
        );
        assert_eq!(
            (last.num("rank_before"), last.num("rank_after")),
            (Some(3), Some(3))
        );
        let rate = finish_rate_2013(&r);
        assert_eq!(
            rate.num("normalend_10_rate"),
            Some(50),
            "walked out of one of two"
        );
        assert_eq!(rate.num("normalend_all_rate"), Some(50));
    }

    #[test]
    fn pes2010_ranking_has_no_empty_line_for_strtok_to_drop() {
        let ranking = Ranking {
            total: 1,
            from: 0,
            entries: vec![RankEntry {
                rank: 1,
                profile: ProfileId(7),
                name: "a".into(),
                stats: PlayerStats {
                    played: 4,
                    won: 3,
                    drawn: 1,
                    ..Default::default()
                },
            }],
        };
        let text = ranking_2010_text(&ranking, "1970/01/01 00:00:00");
        let lines: Vec<&str> = text.split('\n').collect();
        assert!(lines.iter().all(|l| !l.is_empty()), "{lines:?}");
        assert_eq!((lines[1], lines[2]), ("1/1", "1970-01-01 00:00:00"));
        assert!(
            lines[11].starts_with("1,7,a,"),
            "the first row is line 11: {lines:?}"
        );
        assert_eq!(lines[11].split(',').count(), 18);
    }

    #[test]
    fn pes2013_ranking_is_the_table_its_parser_reads() {
        let ranking = Ranking {
            total: 1,
            from: 0,
            entries: vec![RankEntry {
                rank: 1,
                profile: ProfileId(7),
                name: "a,b".into(),
                stats: PlayerStats {
                    played: 4,
                    won: 3,
                    drawn: 1,
                    win_streak: 2,
                    ..Default::default()
                },
            }],
        };
        let reply = ranking_2013(&ranking, &ranking_date(0));
        let text = reply.text("ranking_data").unwrap().to_string();
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(
            (lines[1], lines[2], lines[3]),
            ("1,1", "1970/01/01 00:00:00", "1,1")
        );
        // The client's `>> int >> char >> int` (0x633e20): the count is the
        // number after the separator, and a bare number reads as 0.
        let count = |line: &str| -> Option<u32> {
            let digits = line.find(|c: char| !c.is_ascii_digit())?;
            line[..digits].parse::<i64>().ok()?;
            line[digits + 1..].trim().parse().ok()
        };
        assert_eq!(count(lines[1]), Some(1));
        assert_eq!(count("2"), None, "the 2026-10-06 shape, shown as 0 users");
        assert_eq!(lines.len(), 12);
        let row: Vec<&str> = lines[11].split(',').collect();
        assert_eq!(row.len(), 18);
        // Column 8 is the list's "Streak" page (observed on a retail client,
        // which showed 15 there for a 2-9-2 record while it held points).
        assert_eq!(&row[..9], &["1", "7", "a b", "0", "4", "3", "1", "0", "2"]);
    }

    #[test]
    fn the_ranking_url_serves_the_table_in_the_order_asked() {
        let entry = |p: i32, name: &str, played: u32, won: u32| RankEntry {
            rank: 0,
            profile: ProfileId(p),
            name: name.into(),
            stats: PlayerStats {
                played,
                won,
                ..Default::default()
            },
        };
        let players = vec![
            entry(1, "one", 2, 1),
            entry(2, "two", 5, 4),
            entry(3, "never", 0, 0),
        ];
        let form = |data: &str| -> Vec<(String, String)> {
            data.split('&')
                .filter_map(|p| p.split_once('='))
                .map(|(k, v)| (k.into(), v.into()))
                .collect()
        };
        // The ranking task reads this kind's url with no null check.
        assert!(crate::gateinfo::PES2013_URL_KINDS.contains(&("RANK", RANKING_HTTP_PATH)));
        assert_eq!(
            ranking_document_2013("/pes2013/other", &form("type=2"), &players, 0),
            None
        );
        let wins = ranking_document_2013(
            RANKING_HTTP_PATH,
            &form("type=2&division=5&from=0&records=100&pid=1&flag=0"),
            &players,
            0,
        )
        .expect("served");
        let lines: Vec<&str> = wins.split('\n').collect();
        assert_eq!(lines[1], "2,2", "a player with no match is not ranked");
        assert!(
            lines[11].starts_with("1,2,two,"),
            "most wins first: {}",
            lines[11]
        );
        assert!(lines[12].starts_with("2,1,one,"));
        assert!(
            !wins.contains('"') && !wins.contains('\\'),
            "the body lands inside a quoted value"
        );
        // The same table the lobby connection would carry.
        let mut ranked: Vec<(ProfileId, PlayerStats)> =
            players[..2].iter().map(|e| (e.profile, e.stats)).collect();
        ranked.sort_by(|a, b| RankOrder::Won.compare(a, b));
        let page = Ranking::page(&ranked, 0, 100, None, |p| {
            if p == ProfileId(1) {
                "one".into()
            } else {
                "two".into()
            }
        });
        assert_eq!(
            Some(wins),
            ranking_2013(&page, &ranking_date(0))
                .text("ranking_data")
                .map(str::to_string)
        );
    }

    #[test]
    fn a_ranking_request_pages_or_finds_the_player() {
        let mut req = KvMessage::new();
        req.set_text(
            "data",
            "type=6&division=4&from=200&records=100&pid=42&flag=0",
        );
        assert_eq!(
            ranking_query(ConnId(1), &req),
            Command::GetRanking {
                conn: ConnId(1),
                from: 200,
                count: 100,
                around: None,
                order: RankOrder::Rating
            }
        );
        req.set_text("data", "type=6&division=4&from=0&records=100&pid=42&flag=1");
        assert_eq!(
            ranking_query(ConnId(1), &req),
            Command::GetRanking {
                conn: ConnId(1),
                from: 0,
                count: 100,
                around: Some(ProfileId(42)),
                order: RankOrder::Rating
            }
        );
    }

    /// The Sort menu's seven keys, by the `type` each sends.
    #[test]
    fn a_ranking_request_names_its_order() {
        let order = |t: i64| {
            let mut req = KvMessage::new();
            req.set_text(
                "data",
                &format!("type={t}&division=6&from=0&records=100&pid=1&flag=0"),
            );
            match ranking_query(ConnId(1), &req) {
                Command::GetRanking { order, .. } => order,
                other => panic!("{other:?}"),
            }
        };
        let read: Vec<RankOrder> = (1..=7).map(order).collect();
        assert_eq!(
            read,
            [
                RankOrder::Played,
                RankOrder::Won,
                RankOrder::Drawn,
                RankOrder::Lost,
                RankOrder::WinStreak,
                RankOrder::Rating,
                RankOrder::WinRate
            ]
        );
    }

    #[test]
    fn dates_are_written_in_the_civil_calendar() {
        assert_eq!(ranking_date(1_790_000_000), "2026/09/21 14:13:20");
        assert_eq!(ranking_date(951_782_400), "2000/02/29 00:00:00");
    }

    #[test]
    fn pes2021_results_carry_players_teams_and_scores_by_side() {
        let reply = game_results_2021(&record(RecordView::MatchResults));
        let first = &reply.list("rlist").unwrap()[1];
        assert_eq!(first.num("date"), Some(1_790_000_000));
        assert_eq!(first.text("match_category"), Some("RANK_MATCH"));
        let players = first.list("player").unwrap();
        assert_eq!(
            players[0].record("pname").and_then(|p| p.text("name")),
            Some("p1")
        );
        assert_eq!(
            first
                .array("team")
                .unwrap()
                .iter()
                .filter_map(|v| v.as_i64())
                .collect::<Vec<_>>(),
            vec![11, 12]
        );
        assert_eq!(
            reply.list("rlist").unwrap()[0].text("gameend_reason"),
            Some("GIVEUP")
        );
    }

    #[test]
    fn pes2021_card_statistics_are_a_record_of_the_counters() {
        let s = rankmatch_stats(&record(RecordView::Profile).stats);
        assert_eq!(
            (s.num("match_num"), s.num("lose_num"), s.num("goal")),
            (Some(2), Some(1), Some(4))
        );
        assert!(s.get("division").is_none());
        assert_eq!(
            s.num("rating"),
            Some(i64::from(pes_world::standings::START_RATING)),
            "unrated reads as the start"
        );
        let rated = rankmatch_stats(&PlayerStats {
            rating: 612,
            ..Default::default()
        });
        assert_eq!(rated.num("rating"), Some(612));
    }

    /// Every PES 2013 read that shows a rating shows the World's: the results
    /// list the one each match left, the last-login pair and the ranking the
    /// current one.
    #[test]
    fn pes2013_ratings_are_the_worlds() {
        let mut r = record(RecordView::MatchResults);
        r.stats.rating = 530;
        let progress = pes_world::standings::Progress {
            finish: pes_world::standings::Finish::Win,
            rating_before: 514,
            rating_after: 530,
            points: 3,
            standing: Default::default(),
            shared: false,
            ladder_delta: 0,
        };
        r.matches[1].home.progress = Some(progress);
        let listed = game_results_2013(&r);
        let players = listed.list("rlist").unwrap()[1]
            .list("player")
            .unwrap()
            .to_vec();
        assert_eq!(
            (players[0].num("rating"), players[1].num("rating")),
            (Some(530), Some(500))
        );

        let last = last_login_2013(&r);
        assert_eq!(
            (last.num("rating_before"), last.num("rating_after")),
            (Some(530), Some(530))
        );

        let ranking = Ranking {
            total: 1,
            from: 0,
            entries: vec![RankEntry {
                rank: 1,
                profile: ProfileId(1),
                name: "p1".into(),
                stats: r.stats,
            }],
        };
        let table = ranking_2013(&ranking, "2026/09/21 14:13:20");
        let row = table
            .text("ranking_data")
            .unwrap()
            .lines()
            .nth(11)
            .unwrap()
            .to_string();
        assert_eq!(row.split(',').nth(10), Some("530"));
    }
}
