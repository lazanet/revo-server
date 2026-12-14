//! PES 2021's Weekly eFootball League (myClub's weekly ranking): divisions,
//! seasons, promotion and demotion, and the season-end reward.
//! `docs/pes2021-community-myclub.md`, "Weekly divisions and seasons", is the
//! design.
//!
//! # What was read
//!
//! - The client's own words (English text pack `dt20_eng_x64.cpk`, id
//!   section `0x226` and `0x230`): "Ranking is reset every week, and you can
//!   earn rewards based on your final position" (`0x790134`); "You earned a
//!   Weekly eFootball League Group Rankings reward." (`0x2260274`); "You were
//!   relegated to Division %d due to a period of inactivity in Ranked Match."
//!   (`0x22602c5`); "No Group Rankings found. You will be registered for
//!   Group Rankings after entering Weekly eFootball League and playing a
//!   match." (`0x22602a3`); the group board's header "Division %1$d| Group
//!   %2$d| Rankings" (`0x2300351`). READ.
//! - `CMD_GET_MYCLUB_WEEKLY_RANKING_BASIC_INFO`'s `division` is looked up in
//!   `NONE D12 ... D1` (copy `0x141015780`, converter `0x141b9f6e0`) and
//!   shown as `13 - index` (`0x14102d230`), so `D12` is "Division 12" and
//!   `D1` "Division 1", the top. READ.
//! - The season-end screens (`0x140d0a530`, `0x140d0ac30`) run when
//!   `!is_beginner && is_join && is_season_end`; the reward dialog
//!   (`0x140ded9d0`) shows `reward` only when its `present_type` is `GP`
//!   and its outer `count` is not 0 (present converter `0x141014cd0`: type
//!   at `+0x80`, count at `+0x88`), and `is_group_rank_1st` earns GP
//!   achievement bit `0x10f` there. Closing it opens `dialogDivisionChange`
//!   (`0x140d0a8d0`), flagged when `division` is `D1` or the change is
//!   `PROMOTION`. `is_no_play_season` prints `0x22602c5` with the division
//!   (`0x140ded750`). READ.
//! - The inactivity text is not shown on its own. `is_no_play_season` is read
//!   by the division-change screen (`OnlineMyClubWeeklyRankingDivisionExchange`,
//!   step `0x140ded750`), which `0x140d0a8d0` creates when the reward dialog's
//!   event `dialogReward` fires, and that sequence is built only under the
//!   season-end gate above. A missed season therefore has to raise
//!   `is_season_end` too. READ for the screen and its creator; that the gate's
//!   flags are the reply's `is_beginner`, `is_join` and `is_season_end` is
//!   INFERRED from their order in the copy.
//! - The group board (`CMD_GET_MYCLUB_WEEKLY_RANKING` with
//!   `is_group_ranking`, decoder `0x141dbcac0`) prints the header from the
//!   board's `division` and `group_number` (`0x140d0bac0`) and lists
//!   `reward_list` as a rank and the reward's `count`, the sixteenth row as
//!   "%d or lower" (`0x140d0b4f0`). READ.
//!
//! # What is CHOSEN
//!
//! A season is a week (Monday 00:00 UTC, as the weekly points). Each
//! division is one group (`group_number` 1). A group is the players on the
//! league who played that week in that division, ranked by the week's
//! points, then by `pid`. At a season's end the top
//! [`WeeklySeason::promote_percent`] go up one division (at least the
//! first, in a group of two or more) and the bottom
//! [`WeeklySeason::demote_percent`] go down one; the rewards are GP, by rank,
//! credited to the wallet. A season is settled for a player the first time
//! its basic info is asked for after the week ends, from every wallet's
//! record of that week; a player on the league who played no match in the
//! week just ended goes down one division
//! ([`WeeklySeason::inactive_demotion`]). The news is told once.

use pes_proto::KvMessage;

use crate::pes2021_myclub_book::{Book, Economy, Origin, Present, Wallet, WALLET_KEY};
use crate::pes2021_myclub_catalogue::Catalogue;
use crate::pes2021_myclub_config::WeeklySeason;
use crate::pes2021_myclub_economy::{week_start, NO, YES};
use crate::player_settings::PlayerSettings;

/// Divisions, `D12` to `D1` (READ, table `0x143801b58`).
pub const DIVISIONS: i64 = 12;

/// Rows the board's reward panel holds (READ, `0x140d0b4f0`).
pub const REWARD_ROWS: usize = 16;

const WEEK: i64 = 7 * 86_400;

/// `division_change_type` (READ, table `0x143800db8`).
const CHANGES: [&str; 3] = ["NONE", "PROMOTION", "DEMOTION"];
const PROMOTION: i64 = 1;
const DEMOTION: i64 = 2;

pub fn validate(c: &WeeklySeason) -> Result<(), String> {
    if !(1..=DIVISIONS).contains(&c.start_division) {
        return Err(format!(
            "[myclub.weekly_season] start_division {}: between 1 and {DIVISIONS}",
            c.start_division
        ));
    }
    if !(0..=100).contains(&c.promote_percent) || !(0..=100).contains(&c.demote_percent) {
        return Err(
            "[myclub.weekly_season] promote_percent and demote_percent: between 0 and 100".into(),
        );
    }
    if c.rewards.len() > REWARD_ROWS {
        return Err(format!(
            "[myclub.weekly_season] rewards: at most {REWARD_ROWS}"
        ));
    }
    if c.rewards.windows(2).any(|w| w[0].rank >= w[1].rank)
        || c.rewards.iter().any(|r| r.rank < 1 || r.gp < 0)
    {
        return Err(
            "[myclub.weekly_season] rewards: ranks from 1, rising, and gp not negative".into(),
        );
    }
    Ok(())
}

/// A division as the client spells it: `D1` to `D12`.
pub fn wire(division: i64) -> String {
    format!("D{}", division.clamp(1, DIVISIONS))
}

/// A held division, or the start division for a player not yet placed.
pub fn placed(c: &WeeklySeason, division: i64) -> i64 {
    if division == 0 {
        c.start_division
    } else {
        division.clamp(1, DIVISIONS)
    }
}

/// Called as a wallet's points move to a new week: the week ending is kept
/// as `prev_*` for its season to be ranked later, and the new week is played
/// in the division the player now holds.
pub fn begin_week(c: &WeeklySeason, w: &mut Wallet, week: i64) {
    if w.week != 0 {
        w.prev_week = w.week;
        w.prev_point = w.weekly_point;
        w.prev_division = placed(c, w.week_division);
    }
    w.week = week;
    w.week_division = placed(c, w.weekly_division);
}

/// What a wallet played in `season`: its points and division. `None` for a
/// player off the league or with no match that week.
fn played_in(c: &WeeklySeason, w: &Wallet, season: i64) -> Option<(i64, i64)> {
    if w.weekly_out || season == 0 {
        return None;
    }
    if w.week == season {
        Some((w.weekly_point, placed(c, w.week_division)))
    } else if w.prev_week == season {
        Some((w.prev_point, placed(c, w.prev_division)))
    } else {
        None
    }
}

/// The GP a group rank earns.
pub fn reward_for(c: &WeeklySeason, rank: i64) -> i64 {
    c.rewards
        .iter()
        .find(|r| rank <= r.rank)
        .map_or(0, |r| r.gp)
}

/// Where rank `rank` of a group of `n` goes: -1 up a division, 1 down, 0 stays.
fn movement(c: &WeeklySeason, n: i64, rank: i64) -> i64 {
    if n < 2 {
        return 0;
    }
    let up = (n * c.promote_percent / 100).max(i64::from(c.promote_percent > 0));
    let down = n * c.demote_percent / 100;
    if rank <= up {
        -1
    } else if rank > n - down {
        1
    } else {
        0
    }
}

/// Settle what has ended for this player by `now`: the last week it played,
/// ranked in its group, or else a missed season. See the module note.
pub fn settle(econ: &Economy, store: &PlayerSettings, book: &mut Book, now: i64) {
    let c = &econ.catalogue.config.weekly_season;
    let current = week_start(now);
    let pid = book.pid;
    let w = &book.wallet;
    let season = [w.week, w.prev_week]
        .into_iter()
        .filter(|s| *s != 0 && *s < current)
        .max()
        .unwrap_or(0);
    if season > w.weekly_settled {
        if let Some((points, division)) = played_in(c, w, season) {
            let mut group: Vec<(i64, i64)> = store
                .every_beside(WALLET_KEY, pid)
                .into_iter()
                .filter(|(other, _)| *other != pid)
                .filter_map(|(other, f)| {
                    let (p, d) = played_in(c, &Wallet::from_fields(&f), season)?;
                    (d == division).then_some((other, p))
                })
                .collect();
            group.push((pid, points));
            group.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let n = group.len() as i64;
            let rank = group
                .iter()
                .position(|(p, _)| *p == pid)
                .map_or(n, |i| i as i64 + 1);
            let next = (division + movement(c, n, rank)).clamp(1, DIVISIONS);
            let gp = reward_for(c, rank);
            let w = &mut book.wallet;
            w.season_change = match next.cmp(&division) {
                std::cmp::Ordering::Less => PROMOTION,
                std::cmp::Ordering::Greater => DEMOTION,
                std::cmp::Ordering::Equal => 0,
            };
            w.weekly_division = next;
            w.season_end = true;
            w.season_reward = gp;
            w.season_first = rank == 1 && n >= 2;
            w.weekly_settled = season;
            if gp > 0 {
                w.gp += gp;
                book.ledger(
                    econ.catalogue.config.history_keep,
                    now,
                    "REWARD",
                    ("GP", 0, gp),
                    ("", 0, 0),
                );
            }
            tracing::info!(
                pid,
                season,
                rank,
                group = n,
                from = division,
                to = next,
                gp,
                "myclub weekly season settled"
            );
        } else {
            book.wallet.weekly_settled = season;
        }
    } else {
        let last = current - WEEK;
        let w = &mut book.wallet;
        let on_league = !w.weekly_out && (w.week != 0 || w.prev_week != 0);
        if c.inactive_demotion
            && on_league
            && w.weekly_settled < last
            && season != 0
            && season < last
        {
            let from = placed(c, w.weekly_division);
            w.weekly_settled = last;
            if from < DIVISIONS {
                w.weekly_division = from + 1;
                // The inactivity text is the division-change screen's, which
                // only the season-end sequence opens (READ, see the module
                // note), so the missed season is a season end as well.
                w.season_no_play = true;
                w.season_end = true;
                w.season_change = DEMOTION;
                w.season_reward = 0;
                w.season_first = false;
                tracing::info!(
                    pid,
                    season = last,
                    from,
                    to = from + 1,
                    "myclub weekly season not played; demoted"
                );
            }
        }
    }
    let w = &mut book.wallet;
    if w.week == current {
        w.week_division = placed(c, w.weekly_division);
    }
}

/// The reward a season's end shows, as `reward{present}` reads it: GP, the
/// one kind the reward dialog shows (READ, `0x140ded9d0`).
fn reward_present(cat: &Catalogue, gp: i64, season: i64) -> KvMessage {
    let present = Present {
        id: 0,
        kind: crate::pes2021_myclub_presents::GP,
        entity: 0,
        count: gp,
        level: 1,
        term: 0,
        grade: 0,
        category: 0,
        skill_id: 0,
        item_type: 0,
        item_variation: 0,
        deadline: 0,
        origin: Origin::Weekly as i64,
        origin_ref: season,
    };
    crate::pes2021_myclub_presents::present_record(cat, &present)
}

/// `CMD_GET_MYCLUB_WEEKLY_RANKING_BASIC_INFO` (READ, decoder `0x141c9bc70`):
/// `basic_info{eura_url, is_beginner, is_join, is_rejected, is_season_end,
/// reward{present}, division, division_change_type, is_no_play_season,
/// is_group_rank_1st}`. The season is settled first ([`settle`]); a season
/// end and a missed season are told once and then cleared. On the board is
/// `is_join`, off it `is_rejected` (CHOSEN, as
/// `crate::pes2021_myclub_economy::weekly_entry`); `is_beginner` is `NO`
/// (CHOSEN: no rookie period is kept) and `eura_url` is left out.
pub fn basic_info(
    econ: &Economy,
    store: &PlayerSettings,
    book: &mut Book,
    now: i64,
    reply: &mut KvMessage,
) {
    settle(econ, store, book, now);
    let c = &econ.catalogue.config.weekly_season;
    let w = &mut book.wallet;
    let out = w.weekly_out;
    let mut info = KvMessage::new();
    info.set_text("is_beginner", NO)
        .set_text("is_join", if out { NO } else { YES })
        .set_text("is_rejected", if out { YES } else { NO })
        .set_text("is_season_end", if w.season_end { YES } else { NO })
        .set_text("division", &wire(placed(c, w.weekly_division)))
        .set_text(
            "division_change_type",
            CHANGES[if w.season_end {
                w.season_change as usize
            } else {
                0
            }],
        )
        .set_text("is_no_play_season", if w.season_no_play { YES } else { NO })
        .set_text(
            "is_group_rank_1st",
            if w.season_end && w.season_first {
                YES
            } else {
                NO
            },
        );
    if w.season_end && w.season_reward > 0 {
        info.set_record(
            "reward",
            reward_present(&econ.catalogue, w.season_reward, w.weekly_settled),
        );
    }
    w.season_end = false;
    w.season_no_play = false;
    w.season_change = 0;
    w.season_reward = 0;
    w.season_first = false;
    reply.set_record("basic_info", info);
}

/// The weekly board's rows for the week starting `week`: each player on the
/// league who played that week, with its points. With `group_of`, only the
/// group (division) that player played that week in, and that division.
/// `week` may be the week just ended, which each wallet keeps as `prev_*`
/// once its player has played the next one.
pub struct Board {
    pub division: Option<i64>,
    pub rows: Vec<(i64, i64)>,
}

pub fn board(c: &WeeklySeason, store: &PlayerSettings, week: i64, group_of: Option<i64>) -> Board {
    board_where(c, store, week, group_of, |_| true)
}

/// [`board`] over the players `keep` accepts, so a title's board lists its
/// own players only.
pub fn board_where(
    c: &WeeklySeason,
    store: &PlayerSettings,
    week: i64,
    group_of: Option<i64>,
    keep: impl Fn(i64) -> bool,
) -> Board {
    let wallets: Vec<(i64, Wallet)> = store
        .every(WALLET_KEY)
        .into_iter()
        .filter(|(pid, _)| keep(*pid))
        .map(|(pid, f)| (pid, Wallet::from_fields(&f)))
        .collect();
    let division = group_of.map(|pid| {
        wallets
            .iter()
            .find(|(p, _)| *p == pid)
            .map_or(c.start_division, |(_, w)| {
                if w.week == week {
                    placed(c, w.week_division)
                } else if w.prev_week == week {
                    placed(c, w.prev_division)
                } else {
                    placed(c, w.weekly_division)
                }
            })
    });
    let rows = wallets
        .iter()
        .filter_map(|(pid, w)| {
            let (points, d) = played_in(c, w, week)?;
            division
                .is_none_or(|want| want == d)
                .then_some((*pid, points))
        })
        .collect();
    Board { division, rows }
}

/// The board's `reward_list`: `{rank, reward{present}}` per configured row.
pub fn reward_rows(cat: &Catalogue) -> Vec<KvMessage> {
    cat.config
        .weekly_season
        .rewards
        .iter()
        .map(|r| {
            let mut row = KvMessage::new();
            row.set_num("rank", r.rank)
                .set_record("reward", reward_present(cat, r.gp, 0));
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pes2021_myclub_catalogue::test_database;
    use crate::pes2021_myclub_config::MyclubConfig;

    /// Monday 2026-09-28 00:00 UTC.
    const W: i64 = 1_790_553_600;

    fn economy() -> Economy {
        let config = MyclubConfig {
            enabled: true,
            ..Default::default()
        };
        Economy::with_seed(
            Catalogue::build(config, &test_database(4, 22), None).expect("a catalogue"),
            1,
        )
    }

    /// A wallet that played `week` in `division` and scored `points`.
    fn played(store: &PlayerSettings, pid: i64, week: i64, division: i64, points: i64) {
        let w = Wallet {
            week,
            week_division: division,
            weekly_division: division,
            weekly_point: points,
            ..Default::default()
        };
        store.save(pid, WALLET_KEY, w.to_fields());
    }

    fn info(econ: &Economy, store: &PlayerSettings, book: &mut Book, now: i64) -> KvMessage {
        let mut reply = KvMessage::new();
        basic_info(econ, store, book, now, &mut reply);
        reply.record("basic_info").expect("basic_info").clone()
    }

    /// Five players in Division 12 and five in Division 11 play a week; the
    /// next week each is ranked in its own group: the first goes up with the
    /// top reward, the last goes down (at the bottom, it stays), and the news
    /// is told once.
    #[test]
    fn a_season_ends_with_promotion_demotion_and_rewards() {
        let econ = economy();
        assert_eq!(validate(&econ.catalogue.config.weekly_season), Ok(()));
        let store = PlayerSettings::default();
        for (pid, points) in [(1, 9), (2, 6), (3, 3), (4, 3), (5, 0)] {
            played(&store, pid, W, 12, points);
        }
        for (pid, points) in [(6, 30), (7, 0), (8, 10), (9, 5), (10, 2)] {
            played(&store, pid, W, 11, points);
        }
        let next = W + WEEK + 3_600;

        let mut first = Book::load(&store, 1);
        let gp = first.wallet.gp;
        let news = info(&econ, &store, &mut first, next);
        assert_eq!(news.text("is_season_end"), Some("YES"));
        assert_eq!(news.text("division"), Some("D11"));
        assert_eq!(news.text("division_change_type"), Some("PROMOTION"));
        assert_eq!(
            news.text("is_group_rank_1st"),
            Some("YES"),
            "first of five, ahead of Division 11's own first"
        );
        let reward = news.record("reward").expect("a reward");
        assert_eq!(
            (reward.text("present_type"), reward.num("count")),
            (Some("GP"), Some(10_000))
        );
        assert_eq!(first.wallet.gp, gp + 10_000);
        let again = info(&econ, &store, &mut first, next + 60);
        assert_eq!(
            (
                again.text("is_season_end"),
                again.text("division_change_type")
            ),
            (Some("NO"), Some("NONE"))
        );
        assert!(again.record("reward").is_none());
        assert_eq!(again.text("division"), Some("D11"), "the division is kept");

        let mut last = Book::load(&store, 5);
        let news = info(&econ, &store, &mut last, next);
        assert_eq!(
            (news.text("division"), news.text("division_change_type")),
            (Some("D12"), Some("NONE")),
            "the bottom holds"
        );
        assert_eq!(
            news.record("reward").map(|r| r.num("count")),
            Some(Some(3_000)),
            "fifth"
        );

        let mut third = Book::load(&store, 3);
        assert_eq!(
            info(&econ, &store, &mut third, next).text("division_change_type"),
            Some("NONE"),
            "3 and 4 tie; 3 is third by pid"
        );

        let mut down = Book::load(&store, 7);
        let news = info(&econ, &store, &mut down, next);
        assert_eq!(
            (news.text("division"), news.text("division_change_type")),
            (Some("D12"), Some("DEMOTION"))
        );
        assert_eq!(news.text("is_group_rank_1st"), Some("NO"));
    }

    /// A player who played the week before last and not last week goes down
    /// a division, told once; a player new to the league does not.
    #[test]
    fn a_season_not_played_costs_a_division_once() {
        let econ = economy();
        let store = PlayerSettings::default();
        played(&store, 1, W, 10, 6);
        let mut book = Book::load(&store, 1);
        info(&econ, &store, &mut book, W + WEEK);
        assert_eq!(
            book.wallet.weekly_division, 10,
            "alone in its group: no move"
        );
        let later = W + 2 * WEEK + 60;
        let news = info(&econ, &store, &mut book, later);
        assert_eq!(
            (news.text("is_no_play_season"), news.text("division")),
            (Some("YES"), Some("D11"))
        );
        assert_eq!(
            (
                news.text("is_season_end"),
                news.text("division_change_type")
            ),
            (Some("YES"), Some("DEMOTION")),
            "the dialog sits behind the season-end sequence"
        );
        assert!(news.record("reward").is_none());
        let news = info(&econ, &store, &mut book, later + 60);
        assert_eq!(
            (news.text("is_no_play_season"), news.text("division")),
            (Some("NO"), Some("D11"))
        );

        let mut fresh = Book::load(&store, 2);
        begin_week(
            &econ.catalogue.config.weekly_season,
            &mut fresh.wallet,
            week_start(later),
        );
        let news = info(&econ, &store, &mut fresh, later);
        assert_eq!(
            (news.text("is_no_play_season"), news.text("division")),
            (Some("NO"), Some("D12"))
        );
    }

    /// The group board lists the asker's division this week and nobody else.
    #[test]
    fn the_group_board_is_the_askers_division() {
        let c = WeeklySeason::default();
        let store = PlayerSettings::default();
        played(&store, 1, W, 12, 9);
        played(&store, 2, W, 11, 6);
        played(&store, 3, W, 12, 3);
        played(&store, 4, W - WEEK, 12, 3);
        let group = board(&c, &store, W, Some(3));
        assert_eq!(
            (group.division, group.rows),
            (Some(12), vec![(1, 9), (3, 3)])
        );
        let all = board(&c, &store, W, None);
        assert_eq!((all.division, all.rows.len()), (None, 3));
        assert_eq!(
            board(&c, &store, W, Some(99)).division,
            Some(12),
            "unknown: the start division"
        );
    }

    /// Last week's board, as the season-end screens ask for it: a player who
    /// has played since keeps that week as `prev_*`, one who has not keeps it
    /// as his week; both are listed with that week's points and division.
    #[test]
    fn last_weeks_board_lists_who_played_it() {
        let c = WeeklySeason::default();
        let store = PlayerSettings::default();
        played(&store, 1, W - WEEK, 12, 6);
        let moved_on = Wallet {
            week: W,
            week_division: 11,
            weekly_division: 11,
            weekly_point: 3,
            prev_week: W - WEEK,
            prev_point: 0,
            prev_division: 12,
            ..Default::default()
        };
        store.save(2, WALLET_KEY, moved_on.to_fields());
        let last = board(&c, &store, W - WEEK, Some(2));
        assert_eq!(last.division, Some(12), "the division he played it in");
        let mut rows = last.rows;
        rows.sort();
        assert_eq!(rows, vec![(1, 6), (2, 0)]);
        assert_eq!(
            board(&c, &store, W, Some(2)).rows,
            vec![(2, 3)],
            "this week, in his new division"
        );
    }

    #[test]
    fn a_group_moves_its_top_up_and_its_bottom_down() {
        let c = WeeklySeason::default();
        let moved: Vec<i64> = (1..=10).map(|r| movement(&c, 10, r)).collect();
        assert_eq!(moved, vec![-1, -1, 0, 0, 0, 0, 0, 0, 1, 1]);
        assert_eq!(
            (movement(&c, 2, 1), movement(&c, 2, 2)),
            (-1, 0),
            "two players: the first goes up"
        );
        assert_eq!(
            movement(&c, 1, 1),
            0,
            "a group of one is not ranked against anybody"
        );
    }

    #[test]
    fn rewards_cover_the_ranks_up_to_their_own() {
        let c = WeeklySeason::default();
        let gp: Vec<i64> = [1, 2, 3, 4, 10, 11, 100, 101]
            .iter()
            .map(|r| reward_for(&c, *r))
            .collect();
        assert_eq!(
            gp,
            vec![10_000, 5_000, 5_000, 3_000, 3_000, 1_000, 1_000, 0]
        );
    }

    #[test]
    fn a_division_is_spelled_from_the_top() {
        assert_eq!((wire(1), wire(12)), ("D1".to_string(), "D12".to_string()));
        let c = WeeklySeason::default();
        assert_eq!(placed(&c, 0), 12, "not placed: the start division");
        assert!(validate(&WeeklySeason {
            start_division: 13,
            ..c.clone()
        })
        .is_err());
        let mut bad = c.clone();
        bad.rewards.reverse();
        assert!(validate(&bad).is_err());
    }
}
