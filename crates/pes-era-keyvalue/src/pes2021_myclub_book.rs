//! One player's myClub economy records, and the service that changes them.
//!
//! Kept in [`PlayerSettings`] like the team and squads
//! (`crate::pes2021_myclub`), under keys CHOSEN with the `pes2021.myclub.`
//! prefix, and written through the World as `Command::SaveProfileData`:
//!
//! | Key | Holds |
//! |-|-|
//! | `wallet` | balances, progress status, first-time flags, id counters, the vs COM ladder and counters, the ledger's sequence |
//! | `cards.N` | up to [`CARDS_PER_RECORD`] cards, one line each |
//! | `coaches` | the managers held, one line each |
//! | `match` | the vs COM opponent issued, and the bonus and experience of the last result until the client collects them |
//! | `history` | the last `history_keep` ledger lines |
//! | `agents` | how many times the player used each agent |
//! | `scouts` | the scouts held, one stack per line |
//! | `presents` | the present box, one present per line, and the operator grants already delivered |
//! | `items` | the items held, by type and variation |
//! | `achievements` | per category: progress, milestones received, unread |
//! | `store` | eFootball point exchanges per product |
//! | `staff` | the trainers held, one per line, and the next trainer id |
//!
//! None of this is a wire format; it only has to survive storage.
//!
//! # Atomicity
//!
//! One action changes several records (a result changes the wallet, the cards,
//! `match` and `history`). [`Book`] loads them, the action changes the copy,
//! and the handler hands [`Book::changes`], with any team and squad records the
//! same action changed, to `PlayerSettings::save_all`, which keeps all of them
//! or none. The handler then sends the World the same records as one chain
//! of `Command::Both`, which the World applies as one outcome and storage
//! writes as one batch.

use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use crate::pes2021_myclub_auctions::AuctionHouse;
use crate::pes2021_myclub_catalogue::{Catalogue, Outcome};
use crate::player_settings::{self, Fields, PlayerSettings};

pub const WALLET_KEY: &str = "pes2021.myclub.wallet";
pub const COACHES_KEY: &str = "pes2021.myclub.coaches";
pub const MATCH_KEY: &str = "pes2021.myclub.match";
pub const HISTORY_KEY: &str = "pes2021.myclub.history";
pub const AGENTS_KEY: &str = "pes2021.myclub.agents";
pub const SCOUTS_KEY: &str = "pes2021.myclub.scouts";
pub const PRESENTS_KEY: &str = "pes2021.myclub.presents";
pub const ITEMS_KEY: &str = "pes2021.myclub.items";
pub const ACHIEVEMENTS_KEY: &str = "pes2021.myclub.achievements";
pub const STORE_KEY: &str = "pes2021.myclub.store";
pub const STAFF_KEY: &str = "pes2021.myclub.staff";

pub fn cards_key(n: usize) -> String {
    format!("pes2021.myclub.cards.{n}")
}

/// Cards in one record. CHOSEN: a line is under 80 bytes, so a record stays
/// near 8 KB, far inside `player_settings::MAX_VALUE_LEN`.
pub const CARDS_PER_RECORD: usize = 100;
/// Card records a player may use. CHOSEN: bounds `inventory_max` at 1,000.
pub const CARD_RECORDS: usize = 10;

/// First id handed to a vs COM opponent's members. CHOSEN, far above any id a
/// player's own sequence reaches, so a result's lists never confuse the two
/// (whether the client needs these unique at all is unknown U4).
pub const COM_UID_BASE: i64 = 900_000_000;

/// Results kept for the Records tab. OBSERVED: the tab's strip is titled
/// "Last 20 Results".
pub const LAST_RESULTS: usize = 20;

/// The balances and counters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wallet {
    pub gp: i64,
    /// myClub Coins, which the client calls `pes_point`. All free.
    pub coins: i64,
    /// eFootball points.
    pub efp: i64,
    pub progress: String,
    pub first_memberlist_seen: bool,
    pub first_agent_multiple_seen: bool,
    pub next_card: i64,
    pub next_coach: i64,
    pub com_level: String,
    /// Positive: consecutive wins; negative: consecutive losses.
    pub com_streak: i64,
    pub com_matches: i64,
    pub com_wins: i64,
    pub com_draws: i64,
    pub com_losses: i64,
    pub com_cont_win: i64,
    pub com_cont_win_max: i64,
    pub com_goals: i64,
    pub com_conceded: i64,
    pub won_once: bool,
    /// myClub matches against other players credited.
    pub online_matches: i64,
    pub ledger_seq: i64,
    /// The tutorial's scouts were granted.
    pub tutorial_scouts: bool,
    pub next_present: i64,
    /// The login bonus: the day last given (days since the Unix epoch,
    /// shifted by the reset hour; 0 for never) and its place in the cycle,
    /// from 0.
    pub login_day: i64,
    pub login_index: i64,
    /// The week the weekly points count (its Monday 00:00 UTC, Unix
    /// seconds), the points, the best week's, each before the last match,
    /// and whether the player left the weekly ranking.
    pub week: i64,
    pub weekly_point: i64,
    pub weekly_old: i64,
    pub weekly_best: i64,
    pub weekly_best_old: i64,
    pub weekly_out: bool,
    /// The weekly league's division, 1 the top to 12 (`D1` to `D12`); 0 for
    /// a player not yet placed. See `crate::pes2021_myclub_weekly`.
    pub weekly_division: i64,
    /// The division `week` is played in, kept as the week starts.
    pub week_division: i64,
    /// The week before `week` the player played in: its Monday, points and
    /// division, kept when a new week starts so the season can still be
    /// ranked after it.
    pub prev_week: i64,
    pub prev_point: i64,
    pub prev_division: i64,
    /// The last season (a week's Monday) settled for this player.
    pub weekly_settled: i64,
    /// The season-end news not yet told: the end itself, its division change
    /// (0 none, 1 promotion, 2 demotion), the GP reward, a group's first
    /// place, and a demotion for a season not played.
    pub season_end: bool,
    pub season_change: i64,
    pub season_reward: i64,
    pub season_first: bool,
    pub season_no_play: bool,
    /// The last [`LAST_RESULTS`] myClub results, newest first.
    pub last_results: Vec<LastResult>,
}

impl Wallet {
    /// A stored wallet record, as [`Book::load`] reads it.
    pub fn from_fields(f: &Fields) -> Self {
        let n = |k: &str| field(f, k).and_then(|v| v.parse().ok()).unwrap_or(0);
        Self {
            gp: n("gp"),
            coins: n("coins"),
            efp: n("efp"),
            progress: field(f, "progress").unwrap_or_default(),
            first_memberlist_seen: n("first_memberlist") != 0,
            first_agent_multiple_seen: n("first_agent_multiple") != 0,
            next_card: n("next_card").max(1),
            next_coach: n("next_coach").max(1),
            com_level: field(f, "com_level").unwrap_or_default(),
            com_streak: n("com_streak"),
            com_matches: n("com_matches"),
            com_wins: n("com_wins"),
            com_draws: n("com_draws"),
            com_losses: n("com_losses"),
            com_cont_win: n("com_cont_win"),
            com_cont_win_max: n("com_cont_win_max"),
            com_goals: n("com_goals"),
            com_conceded: n("com_conceded"),
            won_once: n("won_once") != 0,
            online_matches: n("online_matches"),
            ledger_seq: n("ledger_seq"),
            tutorial_scouts: n("tutorial_scouts") != 0,
            next_present: n("next_present").max(1),
            login_day: n("login_day"),
            login_index: n("login_index"),
            week: n("week"),
            weekly_point: n("weekly_point"),
            weekly_old: n("weekly_old"),
            weekly_best: n("weekly_best"),
            weekly_best_old: n("weekly_best_old"),
            weekly_out: n("weekly_out") != 0,
            weekly_division: n("weekly_division"),
            week_division: n("week_division"),
            prev_week: n("prev_week"),
            prev_point: n("prev_point"),
            prev_division: n("prev_division"),
            weekly_settled: n("weekly_settled"),
            season_end: n("season_end") != 0,
            season_change: n("season_change"),
            season_reward: n("season_reward"),
            season_first: n("season_first") != 0,
            season_no_play: n("season_no_play") != 0,
            last_results: field(f, "last_results")
                .map(|t| parse_results(&t))
                .unwrap_or_default(),
        }
    }

    /// A finished myClub match, kept for the Records tab.
    pub fn record_result(&mut self, result: LastResult) {
        self.last_results.insert(0, result);
        self.last_results.truncate(LAST_RESULTS);
    }

    /// The record [`Self::from_fields`] reads.
    pub fn to_fields(&self) -> Fields {
        let b = |v: bool| i64::from(v).to_string();
        player_settings::fields(&[
            ("gp", self.gp.to_string()),
            ("coins", self.coins.to_string()),
            ("efp", self.efp.to_string()),
            ("progress", self.progress.clone()),
            ("first_memberlist", b(self.first_memberlist_seen)),
            ("first_agent_multiple", b(self.first_agent_multiple_seen)),
            ("next_card", self.next_card.to_string()),
            ("next_coach", self.next_coach.to_string()),
            ("com_level", self.com_level.clone()),
            ("com_streak", self.com_streak.to_string()),
            ("com_matches", self.com_matches.to_string()),
            ("com_wins", self.com_wins.to_string()),
            ("com_draws", self.com_draws.to_string()),
            ("com_losses", self.com_losses.to_string()),
            ("com_cont_win", self.com_cont_win.to_string()),
            ("com_cont_win_max", self.com_cont_win_max.to_string()),
            ("com_goals", self.com_goals.to_string()),
            ("com_conceded", self.com_conceded.to_string()),
            ("won_once", b(self.won_once)),
            ("online_matches", self.online_matches.to_string()),
            ("ledger_seq", self.ledger_seq.to_string()),
            ("tutorial_scouts", b(self.tutorial_scouts)),
            ("next_present", self.next_present.to_string()),
            ("login_day", self.login_day.to_string()),
            ("login_index", self.login_index.to_string()),
            ("week", self.week.to_string()),
            ("weekly_point", self.weekly_point.to_string()),
            ("weekly_old", self.weekly_old.to_string()),
            ("weekly_best", self.weekly_best.to_string()),
            ("weekly_best_old", self.weekly_best_old.to_string()),
            ("weekly_out", b(self.weekly_out)),
            ("weekly_division", self.weekly_division.to_string()),
            ("week_division", self.week_division.to_string()),
            ("prev_week", self.prev_week.to_string()),
            ("prev_point", self.prev_point.to_string()),
            ("prev_division", self.prev_division.to_string()),
            ("weekly_settled", self.weekly_settled.to_string()),
            ("season_end", b(self.season_end)),
            ("season_change", self.season_change.to_string()),
            ("season_reward", self.season_reward.to_string()),
            ("season_first", b(self.season_first)),
            ("season_no_play", b(self.season_no_play)),
            ("last_results", results_line(&self.last_results)),
        ])
    }
}

/// One finished myClub match, for the Records tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastResult {
    /// Unix seconds.
    pub at: i64,
    pub outcome: Outcome,
    /// The player was the home side.
    pub home: bool,
    /// Team ids, home then away.
    pub teams: [i64; 2],
    /// Goals over every period but penalties, home then away.
    pub goals: [i64; 2],
    pub pk: [i64; 2],
    /// The COM's level for a vs COM match; empty for another player.
    pub com_level: String,
    /// The other player's `pid`; 0 for the COM or when the report names none.
    pub opponent: i64,
    /// The `gameend_reason` spelling.
    pub end: String,
}

impl LastResult {
    /// The other side's team id.
    pub fn opponent_team(&self) -> i64 {
        self.teams[usize::from(self.home)]
    }

    /// `W,at,H,home team,away team,home goals,away goals,home pk,away pk,opponent,level,end`.
    pub fn line(&self) -> String {
        let letter = match self.outcome {
            Outcome::Win => 'W',
            Outcome::Draw => 'D',
            Outcome::Loss => 'L',
        };
        format!(
            "{letter},{},{},{},{},{},{},{},{},{},{},{}",
            self.at,
            if self.home { 'H' } else { 'A' },
            self.teams[0],
            self.teams[1],
            self.goals[0],
            self.goals[1],
            self.pk[0],
            self.pk[1],
            self.opponent,
            word(&self.com_level),
            word(&self.end),
        )
    }

    pub fn parse(line: &str) -> Option<Self> {
        let p: Vec<&str> = line.split(',').collect();
        if p.len() != 12 {
            return None;
        }
        let n = |i: usize| p[i].parse::<i64>().ok();
        Some(Self {
            outcome: match p[0] {
                "W" => Outcome::Win,
                "D" => Outcome::Draw,
                "L" => Outcome::Loss,
                _ => return None,
            },
            at: n(1)?,
            home: match p[2] {
                "H" => true,
                "A" => false,
                _ => return None,
            },
            teams: [n(3)?, n(4)?],
            goals: [n(5)?, n(6)?],
            pk: [n(7)?, n(8)?],
            opponent: n(9)?,
            com_level: p[10].to_string(),
            end: p[11].to_string(),
        })
    }
}

/// An enumeration spelling as it may be kept in a line: letters, digits and
/// underscores only, so a client's text cannot break the record.
fn word(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(32)
        .collect()
}

pub fn results_line(results: &[LastResult]) -> String {
    results
        .iter()
        .map(LastResult::line)
        .collect::<Vec<_>>()
        .join(";")
}

pub fn parse_results(line: &str) -> Vec<LastResult> {
    line.split(';')
        .filter_map(LastResult::parse)
        .take(LAST_RESULTS)
        .collect()
}

fn field(f: &Fields, name: &str) -> Option<String> {
    f.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
}

/// How a card came to a player. Recorded for the ledger and the operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Starter = 1,
    Rental = 2,
    Agent = 3,
    Present = 4,
    Scout = 5,
    Trade = 6,
}

/// One card: an instance of a catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub uid: i64,
    pub gid: i64,
    pub exp: i64,
    /// Matches left on the contract.
    pub term: i64,
    pub games: i64,
    pub goals: i64,
    pub assists: i64,
    pub rating_sum: i64,
    pub rating_n: i64,
    pub protected: bool,
    pub rental: bool,
    pub add_skill: i64,
    pub source: i64,
    pub at: i64,
    /// Position ratings a Position Trainer raised to the maximum: bit `i`
    /// for parameter index `i` (1 to 13,
    /// `pes_gamedata::pesdb::POSITION_RATING`). Zero for a card as the
    /// database has it.
    pub positions: i64,
    /// Tactical prowess per Team Instruction option, in
    /// `crate::pes2021_myclub_items::CONCEPT_FIELDS` order, once Tactical
    /// Training has set it; empty before.
    pub concept: Vec<i64>,
}

impl Card {
    fn line(&self) -> String {
        let mut v = vec![
            self.uid,
            self.gid,
            self.exp,
            self.term,
            self.games,
            self.goals,
            self.assists,
            self.rating_sum,
            self.rating_n,
            i64::from(self.protected),
            i64::from(self.rental),
            self.add_skill,
            self.source,
            self.at,
            self.positions,
        ];
        v.extend(&self.concept);
        player_settings::join_numbers(&v)
    }

    fn parse(line: &str) -> Option<Self> {
        let v = player_settings::split_numbers(line);
        if v.len() < 14 {
            return None;
        }
        Some(Self {
            uid: v[0],
            gid: v[1],
            exp: v[2],
            term: v[3],
            games: v[4],
            goals: v[5],
            assists: v[6],
            rating_sum: v[7],
            rating_n: v[8],
            protected: v[9] != 0,
            rental: v[10] != 0,
            add_skill: v[11],
            source: v[12],
            at: v[13],
            // Absent on a line written before Position Trainers kept their
            // effect.
            positions: v.get(14).copied().unwrap_or(0),
            // Absent on a line written before Tactical Training.
            concept: v.get(15..).map(<[i64]>::to_vec).unwrap_or_default(),
        })
    }
}

/// A trainer: a card converted into experience. `base_player_info` is the
/// card as the client described it when converting it; the numbers the
/// server knows (the card's ids, level and overall) are its own, the rest
/// (positions, foot, abilities, style, nation, club) is kept as the client
/// sent it, for display only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trainer {
    pub id: i64,
    pub uid: i64,
    pub base_id: i64,
    pub gid: i64,
    pub level: i64,
    pub overall: i64,
    pub nation: i64,
    pub club: i64,
    pub exp: i64,
    pub registered_position: String,
    pub positions: Vec<String>,
    pub foot: String,
    pub ability: Vec<i64>,
    pub play_style: String,
}

/// A client spelling kept in storage: a plain word of at most 32 bytes.
/// Anything else is dropped, so stored lines keep their separators.
pub fn plain_word(text: &str) -> String {
    if text.len() <= 32 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        text.to_string()
    } else {
        String::new()
    }
}

impl Trainer {
    fn line(&self) -> String {
        let numbers = player_settings::join_numbers(&[
            self.id,
            self.uid,
            self.base_id,
            self.gid,
            self.level,
            self.overall,
            self.nation,
            self.club,
            self.exp,
        ]);
        let ability = self
            .ability
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        format!(
            "{numbers};{};{};{};{ability};{}",
            self.registered_position,
            self.positions.join(" "),
            self.foot,
            self.play_style
        )
    }

    fn parse(line: &str) -> Option<Self> {
        let parts: Vec<&str> = line.split(';').collect();
        if parts.len() != 6 {
            return None;
        }
        let v = player_settings::split_numbers(parts[0]);
        if v.len() != 9 {
            return None;
        }
        Some(Self {
            id: v[0],
            uid: v[1],
            base_id: v[2],
            gid: v[3],
            level: v[4],
            overall: v[5],
            nation: v[6],
            club: v[7],
            exp: v[8],
            registered_position: plain_word(parts[1]),
            positions: parts[2]
                .split(' ')
                .filter(|p| !p.is_empty())
                .map(plain_word)
                .collect(),
            foot: plain_word(parts[3]),
            ability: parts[4].split(' ').filter_map(|a| a.parse().ok()).collect(),
            play_style: plain_word(parts[5]),
        })
    }
}

/// A stack of identical scouts. The client keys a held scout by `agent_id`
/// and `grade` (READ, lookup `0x141032910`), so a stack is one of each pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldScout {
    pub agent_id: i64,
    /// An index into `crate::pes2021_myclub_scouts::SKILL_CATEGORIES`.
    pub category: i64,
    pub skill_id: i64,
    pub grade: i64,
    pub count: i64,
}

impl HeldScout {
    fn line(&self) -> String {
        player_settings::join_numbers(&[
            self.agent_id,
            self.category,
            self.skill_id,
            self.grade,
            self.count,
        ])
    }

    fn parse(line: &str) -> Option<Self> {
        let v = player_settings::split_numbers(line);
        (v.len() == 5).then(|| Self {
            agent_id: v[0],
            category: v[1],
            skill_id: v[2],
            grade: v[3],
            count: v[4],
        })
    }
}

/// Where a present came from, which also gives its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// `[[myclub.presents]]`; the reference is the grant's id.
    Grant = 1,
    /// The login bonus; the reference is the day of the cycle, from 1.
    LoginBonus = 2,
    /// A myClub match; the reference is the `[[myclub.match_presents]]` index.
    Match = 3,
    /// The weekly league's season-end reward; the reference is the season's
    /// Monday.
    Weekly = 4,
    /// An auction won; the reference is the lot's `product_id`.
    Auction = 5,
}

/// One present in the box. Every field the wire record carries is kept so a
/// present stays what it was when it arrived, whatever the config says later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Present {
    pub id: i64,
    /// An index into `crate::pes2021_myclub_catalogue::PRESENT_TYPES`.
    pub kind: i64,
    pub entity: i64,
    pub count: i64,
    pub level: i64,
    /// Matches.
    pub term: i64,
    pub grade: i64,
    /// An index into `crate::pes2021_myclub_scouts::SKILL_CATEGORIES`.
    pub category: i64,
    pub skill_id: i64,
    /// Indexes into the item tables.
    pub item_type: i64,
    pub item_variation: i64,
    /// Unix seconds.
    pub deadline: i64,
    pub origin: i64,
    pub origin_ref: i64,
}

impl Present {
    fn line(&self) -> String {
        player_settings::join_numbers(&[
            self.id,
            self.kind,
            self.entity,
            self.count,
            self.level,
            self.term,
            self.grade,
            self.category,
            self.skill_id,
            self.item_type,
            self.item_variation,
            self.deadline,
            self.origin,
            self.origin_ref,
        ])
    }

    fn parse(line: &str) -> Option<Self> {
        let v = player_settings::split_numbers(line);
        (v.len() == 14).then(|| Self {
            id: v[0],
            kind: v[1],
            entity: v[2],
            count: v[3],
            level: v[4],
            term: v[5],
            grade: v[6],
            category: v[7],
            skill_id: v[8],
            item_type: v[9],
            item_variation: v[10],
            deadline: v[11],
            origin: v[12],
            origin_ref: v[13],
        })
    }
}

/// One achievement category's state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Achievement {
    pub value: i64,
    pub received: i64,
    pub is_new: bool,
}

/// One manager held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldCoach {
    pub uid: i64,
    pub cid: i64,
    pub term: i64,
    pub at: i64,
    /// Management Skills added by boosts.
    pub management_add: i64,
    /// Familiarity (％) once a boost set it; 0 keeps the manager's own.
    pub familiarity: i64,
    /// Contract Extension Option points earned while this manager ran the
    /// main squad, by match category: division (Ranked Match and Online
    /// Challenge Cup), sim, vs COM. See
    /// `crate::pes2021_myclub_economy::coach_norma`.
    pub points: [i64; 3],
}

/// What the last finished match left for the client to collect, and the
/// opponent issued for the next one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchState {
    pub opponent_team: i64,
    /// `HOME` or `AWAY`: the side the player was given.
    pub side: String,
    pub cpu_level: String,
    /// A result is waiting for `CMD_GET_MYCLUB_GAME_BONUS`.
    pub bonus_pending: bool,
    pub gain_gp: i64,
    pub base_gp: i64,
    pub result: String,
    pub old_cpu: String,
    pub new_cpu: String,
    pub first_win: bool,
    pub match_num: i64,
    /// `(uid, experience gained, experience before)`.
    pub exp: Vec<(i64, i64, i64)>,
    /// The scout the last result left, shown by `CMD_GET_MYCLUB_GAME_BONUS`
    /// (its `count` is 1).
    pub scout: Option<HeldScout>,
}

impl MatchState {
    fn from_fields(f: &Fields) -> Self {
        let n = |k: &str| field(f, k).and_then(|v| v.parse().ok()).unwrap_or(0);
        let exp = field(f, "exp")
            .unwrap_or_default()
            .split(';')
            .filter_map(|e| {
                let v = player_settings::split_numbers(e);
                (v.len() == 3).then(|| (v[0], v[1], v[2]))
            })
            .collect();
        Self {
            opponent_team: n("opponent_team"),
            side: field(f, "side").unwrap_or_default(),
            cpu_level: field(f, "cpu_level").unwrap_or_default(),
            bonus_pending: n("bonus_pending") != 0,
            gain_gp: n("gain_gp"),
            base_gp: n("base_gp"),
            result: field(f, "result").unwrap_or_default(),
            old_cpu: field(f, "old_cpu").unwrap_or_default(),
            new_cpu: field(f, "new_cpu").unwrap_or_default(),
            first_win: n("first_win") != 0,
            match_num: n("match_num"),
            exp,
            scout: field(f, "scout").as_deref().and_then(HeldScout::parse),
        }
    }

    fn to_fields(&self) -> Fields {
        let exp = self
            .exp
            .iter()
            .map(|(u, g, p)| player_settings::join_numbers(&[*u, *g, *p]))
            .collect::<Vec<_>>()
            .join(";");
        player_settings::fields(&[
            ("opponent_team", self.opponent_team.to_string()),
            ("side", self.side.clone()),
            ("cpu_level", self.cpu_level.clone()),
            ("bonus_pending", i64::from(self.bonus_pending).to_string()),
            ("gain_gp", self.gain_gp.to_string()),
            ("base_gp", self.base_gp.to_string()),
            ("result", self.result.clone()),
            ("old_cpu", self.old_cpu.clone()),
            ("new_cpu", self.new_cpu.clone()),
            ("first_win", i64::from(self.first_win).to_string()),
            ("match_num", self.match_num.to_string()),
            ("exp", exp),
            ("scout", self.scout.map(|s| s.line()).unwrap_or_default()),
        ])
    }
}

/// One ledger line: what came in and what went out. `kind` is a
/// `history_data_kind` spelling (table `0x143802a90`), the `*_type`s
/// `data_type` ones (table `0x143802a18`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerLine {
    pub seq: i64,
    pub at: i64,
    pub kind: String,
    pub in_type: String,
    pub in_entity: i64,
    pub in_count: i64,
    pub out_type: String,
    pub out_entity: i64,
    pub out_count: i64,
}

impl LedgerLine {
    fn line(&self) -> String {
        format!(
            "{},{},{},{},{},{},{},{},{}",
            self.seq,
            self.at,
            self.kind,
            self.in_type,
            self.in_entity,
            self.in_count,
            self.out_type,
            self.out_entity,
            self.out_count
        )
    }

    fn parse(line: &str) -> Option<Self> {
        let p: Vec<&str> = line.split(',').collect();
        if p.len() != 9 {
            return None;
        }
        let n = |i: usize| p[i].parse::<i64>().ok();
        Some(Self {
            seq: n(0)?,
            at: n(1)?,
            kind: p[2].to_string(),
            in_type: p[3].to_string(),
            in_entity: n(4)?,
            in_count: n(5)?,
            out_type: p[6].to_string(),
            out_entity: n(7)?,
            out_count: n(8)?,
        })
    }
}

/// A player's records, loaded for one action and changed in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    pub pid: i64,
    pub wallet: Wallet,
    pub cards: Vec<Card>,
    pub coaches: Vec<HeldCoach>,
    pub matches: MatchState,
    pub history: Vec<LedgerLine>,
    /// Uses per agent id.
    pub agent_uses: std::collections::BTreeMap<i64, i64>,
    /// Agents whose draw rates the player has opened, which the agent list
    /// reports as `is_draw_checked`.
    pub agents_checked: std::collections::BTreeSet<i64>,
    pub scouts: Vec<HeldScout>,
    /// The present box, oldest first.
    pub presents: Vec<Present>,
    /// Operator grants already delivered to the box.
    pub granted: std::collections::BTreeSet<i64>,
    /// Items held, by `(item_type, item_variation)` index.
    pub items: std::collections::BTreeMap<(i64, i64), i64>,
    /// Per achievement category index: progress, milestones received, and
    /// whether a milestone was reached since the list was last read.
    pub achievements: std::collections::BTreeMap<i64, Achievement>,
    /// eFootball point exchanges per `product_id`.
    pub store_uses: std::collections::BTreeMap<i64, i64>,
    /// Trainers held, oldest first.
    pub trainers: Vec<Trainer>,
    /// The id the next trainer gets.
    pub next_trainer: i64,
    /// How many card records the player held when loaded, so a shrinking
    /// inventory empties the records it no longer fills.
    card_records: usize,
    /// Set by [`Self::reset`]: the card records are written even when the
    /// inventory was already empty, so none outlives its club.
    cards_rewritten: bool,
    original: Option<Box<Book>>,
}

impl Book {
    pub fn load(store: &PlayerSettings, pid: i64) -> Self {
        let wallet = store
            .get(pid, WALLET_KEY)
            .map(|f| Wallet::from_fields(&f))
            .unwrap_or_else(|| Wallet {
                next_card: 1,
                next_coach: 1,
                next_present: 1,
                ..Default::default()
            });
        let mut cards = Vec::new();
        let mut card_records = 0;
        for n in 0..CARD_RECORDS {
            if let Some(text) = store.field(pid, &cards_key(n), "cards") {
                card_records = n + 1;
                cards.extend(text.lines().filter_map(Card::parse));
            }
        }
        let coaches = store
            .field(pid, COACHES_KEY, "coaches")
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let v = player_settings::split_numbers(l);
                // Four numbers before the manager items, six before the
                // extension points, nine since.
                matches!(v.len(), 4 | 6 | 9).then(|| HeldCoach {
                    uid: v[0],
                    cid: v[1],
                    term: v[2],
                    at: v[3],
                    management_add: v.get(4).copied().unwrap_or(0),
                    familiarity: v.get(5).copied().unwrap_or(0),
                    points: [6, 7, 8].map(|i| v.get(i).copied().unwrap_or(0)),
                })
            })
            .collect();
        let matches = store
            .get(pid, MATCH_KEY)
            .map(|f| MatchState::from_fields(&f))
            .unwrap_or_default();
        let history = store
            .field(pid, HISTORY_KEY, "lines")
            .unwrap_or_default()
            .lines()
            .filter_map(LedgerLine::parse)
            .collect();
        let agent_uses = store
            .field(pid, AGENTS_KEY, "uses")
            .unwrap_or_default()
            .split(';')
            .filter_map(|e| {
                let v = player_settings::split_numbers(e);
                (v.len() == 2).then(|| (v[0], v[1]))
            })
            .collect();
        let agents_checked = player_settings::split_numbers(
            &store.field(pid, AGENTS_KEY, "checked").unwrap_or_default(),
        )
        .into_iter()
        .collect();
        let scouts = store
            .field(pid, SCOUTS_KEY, "scouts")
            .unwrap_or_default()
            .lines()
            .filter_map(HeldScout::parse)
            .collect();
        let presents = store
            .field(pid, PRESENTS_KEY, "presents")
            .unwrap_or_default()
            .lines()
            .filter_map(Present::parse)
            .collect();
        let granted = player_settings::split_numbers(
            &store
                .field(pid, PRESENTS_KEY, "granted")
                .unwrap_or_default(),
        )
        .into_iter()
        .collect();
        let items = store
            .field(pid, ITEMS_KEY, "items")
            .unwrap_or_default()
            .split(';')
            .filter_map(|e| {
                let v = player_settings::split_numbers(e);
                (v.len() == 3).then(|| ((v[0], v[1]), v[2]))
            })
            .collect();
        let achievements = store
            .field(pid, ACHIEVEMENTS_KEY, "lines")
            .unwrap_or_default()
            .split(';')
            .filter_map(|e| {
                let v = player_settings::split_numbers(e);
                (v.len() == 4).then(|| {
                    (
                        v[0],
                        Achievement {
                            value: v[1],
                            received: v[2],
                            is_new: v[3] != 0,
                        },
                    )
                })
            })
            .collect();
        let store_uses = store
            .field(pid, STORE_KEY, "uses")
            .unwrap_or_default()
            .split(';')
            .filter_map(|e| {
                let v = player_settings::split_numbers(e);
                (v.len() == 2).then(|| (v[0], v[1]))
            })
            .collect();
        let trainers = store
            .field(pid, STAFF_KEY, "staff")
            .unwrap_or_default()
            .lines()
            .filter_map(Trainer::parse)
            .collect();
        let next_trainer = store
            .field(pid, STAFF_KEY, "next")
            .and_then(|n| n.trim().parse().ok())
            .unwrap_or(1);
        let mut book = Self {
            pid,
            wallet,
            cards,
            coaches,
            matches,
            history,
            agent_uses,
            agents_checked,
            scouts,
            presents,
            granted,
            items,
            achievements,
            store_uses,
            trainers,
            next_trainer,
            card_records,
            cards_rewritten: false,
            original: None,
        };
        book.original = Some(Box::new(book.clone()));
        book
    }

    /// Whether the player has a club with an economy at all.
    pub fn exists(&self) -> bool {
        !self.wallet.progress.is_empty()
    }

    pub fn card(&self, uid: i64) -> Option<&Card> {
        self.cards.iter().find(|c| c.uid == uid)
    }

    pub fn card_mut(&mut self, uid: i64) -> Option<&mut Card> {
        self.cards.iter_mut().find(|c| c.uid == uid)
    }

    pub fn add_card(&mut self, gid: i64, term: i64, source: Source, now: i64) -> i64 {
        let uid = self.wallet.next_card.max(1);
        self.wallet.next_card = uid + 1;
        self.cards.push(Card {
            uid,
            gid,
            exp: 0,
            term,
            games: 0,
            goals: 0,
            assists: 0,
            rating_sum: 0,
            rating_n: 0,
            protected: false,
            rental: source == Source::Rental,
            add_skill: 0,
            source: source as i64,
            at: now,
            positions: 0,
            concept: Vec::new(),
        });
        uid
    }

    pub fn add_coach(&mut self, cid: i64, term: i64, now: i64) -> i64 {
        let uid = self.wallet.next_coach.max(1);
        self.wallet.next_coach = uid + 1;
        self.coaches.push(HeldCoach {
            uid,
            cid,
            term,
            at: now,
            management_add: 0,
            familiarity: 0,
            points: [0; 3],
        });
        uid
    }

    /// Append a ledger line, keeping the last `keep`. The server log keeps
    /// every line, so an operator can answer "my draw vanished" past the ring.
    #[allow(clippy::too_many_arguments)]
    pub fn ledger(
        &mut self,
        keep: usize,
        now: i64,
        kind: &str,
        came_in: (&str, i64, i64),
        went_out: (&str, i64, i64),
    ) {
        self.wallet.ledger_seq += 1;
        let line = LedgerLine {
            seq: self.wallet.ledger_seq,
            at: now,
            kind: kind.to_string(),
            in_type: came_in.0.to_string(),
            in_entity: came_in.1,
            in_count: came_in.2,
            out_type: went_out.0.to_string(),
            out_entity: went_out.1,
            out_count: went_out.2,
        };
        tracing::info!(pid = self.pid, ledger = %line.line(), "myclub ledger");
        self.history.push(line);
        if self.history.len() > keep {
            let drop = self.history.len() - keep;
            self.history.drain(..drop);
        }
    }

    /// The records this action changed, as they will be stored.
    pub fn changes(&self) -> Vec<(String, Fields)> {
        let blank = Book {
            pid: self.pid,
            wallet: Wallet {
                next_card: 1,
                next_coach: 1,
                next_present: 1,
                ..Default::default()
            },
            cards: Vec::new(),
            coaches: Vec::new(),
            matches: MatchState::default(),
            history: Vec::new(),
            agent_uses: Default::default(),
            agents_checked: Default::default(),
            scouts: Vec::new(),
            presents: Vec::new(),
            granted: Default::default(),
            items: Default::default(),
            achievements: Default::default(),
            store_uses: Default::default(),
            trainers: Vec::new(),
            next_trainer: 1,
            card_records: 0,
            cards_rewritten: false,
            original: None,
        };
        let before = self.original.as_deref().unwrap_or(&blank);
        let mut out = Vec::new();
        if self.wallet != before.wallet {
            out.push((WALLET_KEY.to_string(), self.wallet.to_fields()));
        }
        if self.cards != before.cards || self.cards_rewritten {
            let chunks: Vec<&[Card]> = self.cards.chunks(CARDS_PER_RECORD).collect();
            for n in 0..chunks.len().max(self.card_records) {
                let text = chunks
                    .get(n)
                    .map(|c| c.iter().map(Card::line).collect::<Vec<_>>().join("\n"))
                    .unwrap_or_default();
                out.push((cards_key(n), player_settings::fields(&[("cards", text)])));
            }
        }
        if self.coaches != before.coaches {
            let text = self
                .coaches
                .iter()
                .map(|k| {
                    let [d, s, v] = k.points;
                    player_settings::join_numbers(&[
                        k.uid,
                        k.cid,
                        k.term,
                        k.at,
                        k.management_add,
                        k.familiarity,
                        d,
                        s,
                        v,
                    ])
                })
                .collect::<Vec<_>>()
                .join("\n");
            out.push((
                COACHES_KEY.to_string(),
                player_settings::fields(&[("coaches", text)]),
            ));
        }
        if self.matches != before.matches {
            out.push((MATCH_KEY.to_string(), self.matches.to_fields()));
        }
        if self.agent_uses != before.agent_uses || self.agents_checked != before.agents_checked {
            let uses = self
                .agent_uses
                .iter()
                .map(|(id, n)| player_settings::join_numbers(&[*id, *n]))
                .collect::<Vec<_>>()
                .join(";");
            let checked = player_settings::join_numbers(
                &self.agents_checked.iter().copied().collect::<Vec<_>>(),
            );
            out.push((
                AGENTS_KEY.to_string(),
                player_settings::fields(&[("uses", uses), ("checked", checked)]),
            ));
        }
        if self.scouts != before.scouts {
            let text = self
                .scouts
                .iter()
                .map(HeldScout::line)
                .collect::<Vec<_>>()
                .join("\n");
            out.push((
                SCOUTS_KEY.to_string(),
                player_settings::fields(&[("scouts", text)]),
            ));
        }
        if self.presents != before.presents || self.granted != before.granted {
            let text = self
                .presents
                .iter()
                .map(Present::line)
                .collect::<Vec<_>>()
                .join("\n");
            let granted =
                player_settings::join_numbers(&self.granted.iter().copied().collect::<Vec<_>>());
            out.push((
                PRESENTS_KEY.to_string(),
                player_settings::fields(&[("presents", text), ("granted", granted)]),
            ));
        }
        if self.items != before.items {
            let text = self
                .items
                .iter()
                .filter(|(_, n)| **n > 0)
                .map(|((t, v), n)| player_settings::join_numbers(&[*t, *v, *n]))
                .collect::<Vec<_>>()
                .join(";");
            out.push((
                ITEMS_KEY.to_string(),
                player_settings::fields(&[("items", text)]),
            ));
        }
        if self.achievements != before.achievements {
            let text = self
                .achievements
                .iter()
                .map(|(c, a)| {
                    player_settings::join_numbers(&[*c, a.value, a.received, i64::from(a.is_new)])
                })
                .collect::<Vec<_>>()
                .join(";");
            out.push((
                ACHIEVEMENTS_KEY.to_string(),
                player_settings::fields(&[("lines", text)]),
            ));
        }
        if self.store_uses != before.store_uses {
            let text = self
                .store_uses
                .iter()
                .map(|(id, n)| player_settings::join_numbers(&[*id, *n]))
                .collect::<Vec<_>>()
                .join(";");
            out.push((
                STORE_KEY.to_string(),
                player_settings::fields(&[("uses", text)]),
            ));
        }
        if self.trainers != before.trainers || self.next_trainer != before.next_trainer {
            let text = self
                .trainers
                .iter()
                .map(Trainer::line)
                .collect::<Vec<_>>()
                .join("\n");
            out.push((
                STAFF_KEY.to_string(),
                player_settings::fields(&[
                    ("staff", text),
                    ("next", self.next_trainer.to_string()),
                ]),
            ));
        }
        if self.history != before.history {
            let text = self
                .history
                .iter()
                .map(LedgerLine::line)
                .collect::<Vec<_>>()
                .join("\n");
            out.push((
                HISTORY_KEY.to_string(),
                player_settings::fields(&[("lines", text)]),
            ));
        }
        out
    }

    /// Every economy record emptied, for `CMD_RESET_MYCLUB_TEAM`. Card
    /// records keep their keys with no cards, so storage forgets them too.
    pub fn reset(&mut self) {
        let records = self.card_records;
        *self = Book {
            pid: self.pid,
            wallet: Wallet {
                next_card: self.wallet.next_card,
                next_coach: self.wallet.next_coach,
                next_present: self.wallet.next_present,
                ..Default::default()
            },
            cards: Vec::new(),
            coaches: Vec::new(),
            matches: MatchState::default(),
            history: Vec::new(),
            agent_uses: Default::default(),
            agents_checked: Default::default(),
            scouts: Vec::new(),
            presents: Vec::new(),
            // Grants stay delivered: a reset club does not collect them twice.
            granted: std::mem::take(&mut self.granted),
            items: Default::default(),
            // Achievements stay, so a reset club does not collect them twice.
            achievements: std::mem::take(&mut self.achievements),
            // Exchange limits count the player, not the club.
            store_uses: std::mem::take(&mut self.store_uses),
            trainers: Vec::new(),
            next_trainer: self.next_trainer,
            card_records: records,
            cards_rewritten: records > 0,
            original: self.original.take(),
        };
    }
}

/// The catalogue, shared by every connection, with the lock that serialises
/// every economy action and the server's own random source.
#[derive(Debug)]
pub struct Economy {
    pub catalogue: Catalogue,
    lock: Mutex<()>,
    rng: Mutex<u64>,
    /// Records the HTTP commands changed, per `pid`, waiting for that
    /// player's menu connection to hand them to the World.
    outbox: Mutex<std::collections::HashMap<i64, Vec<(String, Fields)>>>,
    /// The auction house (`crate::pes2021_myclub_auctions`), changed under
    /// [`Self::lock`] like every player's records.
    auctions: Mutex<AuctionHouse>,
    /// What an operator changed over the catalogue while running
    /// (`crate::pes2021_myclub_tuning`).
    pub(crate) live: RwLock<crate::pes2021_myclub_tuning::Live>,
}

impl Economy {
    pub fn new(catalogue: Catalogue) -> Self {
        let mut seed = [0u8; 8];
        let _ = getrandom::fill(&mut seed);
        Self::with_seed(catalogue, u64::from_le_bytes(seed))
    }

    /// A fixed random sequence, for tests.
    pub fn with_seed(catalogue: Catalogue, seed: u64) -> Self {
        Self {
            catalogue,
            lock: Mutex::new(()),
            rng: Mutex::new(seed | 1),
            outbox: Mutex::default(),
            auctions: Mutex::default(),
            live: RwLock::default(),
        }
    }

    /// Held around read, compute and save. One lock for every player:
    /// actions are short, and the TCP and HTTP paths can act for one player at
    /// once, which a per-player lock would also have to cover.
    pub fn lock(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Keep records an HTTP command saved for the World. A later save of the
    /// same key replaces the earlier one, so the World gets the newest.
    pub fn post(&self, pid: i64, saves: Vec<(String, Fields)>) {
        let mut outbox = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
        let held = outbox.entry(pid).or_default();
        for (key, fields) in saves {
            held.retain(|(k, _)| *k != key);
            held.push((key, fields));
        }
    }

    /// The auction house. Taken after [`Self::lock`].
    pub fn auctions(&self) -> MutexGuard<'_, AuctionHouse> {
        self.auctions.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Put back the house a previous process kept
    /// (`crate::pes2021_myclub_auctions::SETTING_KEY`).
    pub fn restore_auctions(&self, stored: &str) {
        *self.auctions() = AuctionHouse::parse(stored);
    }

    /// The records waiting for `pid`, taken.
    pub fn collect(&self, pid: i64) -> Vec<(String, Fields)> {
        self.outbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&pid)
            .unwrap_or_default()
    }

    /// A number below `n` (xorshift64*). Not a draw anyone can predict from
    /// outside; nothing here has to match Konami's.
    pub fn below(&self, n: usize) -> usize {
        if n <= 1 {
            return 0;
        }
        let mut s = self.rng.lock().unwrap_or_else(|e| e.into_inner());
        *s ^= *s >> 12;
        *s ^= *s << 25;
        *s ^= *s >> 27;
        (s.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % n
    }
}

/// An [`Economy`] shared by every connection, compared by identity like
/// [`PlayerSettings`].
#[derive(Debug, Clone)]
pub struct SharedEconomy(pub Arc<Economy>);

impl PartialEq for SharedEconomy {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for SharedEconomy {}

impl std::ops::Deref for SharedEconomy {
    type Target = Economy;
    fn deref(&self) -> &Economy {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_results_keep_twenty_newest_first_and_round_trip() {
        let mut w = Wallet::default();
        assert_eq!(
            w.to_fields()
                .iter()
                .find(|(k, _)| k == "last_results")
                .map(|(_, v)| v.as_str()),
            Some("")
        );
        let result = |n: i64| LastResult {
            at: 1_790_000_000 + n,
            outcome: [Outcome::Win, Outcome::Draw, Outcome::Loss][n as usize % 3],
            home: n % 2 == 0,
            teams: [100 + n, 200 + n],
            goals: [n % 4, 1],
            pk: [0, 0],
            com_level: if n % 5 == 0 {
                String::new()
            } else {
                "NORMAL".into()
            },
            opponent: if n % 5 == 0 { 41 } else { 0 },
            end: "NORMAL_END".into(),
        };
        for n in 1..=25 {
            w.record_result(result(n));
        }
        assert_eq!(w.last_results.len(), LAST_RESULTS);
        assert_eq!(w.last_results[0], result(25));
        assert_eq!(w.last_results[19], result(6));
        assert_eq!(
            result(6).opponent_team(),
            206,
            "home: the away team is the opponent's"
        );
        assert_eq!(result(7).opponent_team(), 107);
        let back = Wallet::from_fields(&w.to_fields());
        assert_eq!(back.last_results, w.last_results);
        let mut odd = result(1);
        odd.end = "NORMAL,END;X".into();
        let mut kept = Wallet::default();
        kept.record_result(odd);
        assert_eq!(
            Wallet::from_fields(&kept.to_fields()).last_results[0].end,
            "NORMALENDX",
            "a separator never reaches the line"
        );
        let broken = player_settings::fields(&[(
            "last_results",
            "X,1;W,2,H,1,2,0,0,0,0,0,,NORMAL_END".into(),
        )]);
        assert_eq!(Wallet::from_fields(&broken).last_results.len(), 1);
    }

    #[test]
    fn a_book_round_trips_through_its_records() {
        let store = PlayerSettings::default();
        let mut book = Book::load(&store, 7);
        assert!(!book.exists());
        book.wallet.progress = "PROGRESS_MEMBER_CHANGE".into();
        book.wallet.gp = 1234;
        for n in 0..150 {
            book.add_card(1000 + n, 10, Source::Starter, 99);
        }
        book.add_coach(6, 10, 99);
        book.matches.exp = vec![(1, 150, 0), (2, 150, 40)];
        book.ledger(2, 99, "REWARD", ("GP", 0, 10), ("", 0, 0));
        book.ledger(2, 99, "REWARD", ("GP", 0, 20), ("", 0, 0));
        book.ledger(2, 99, "REWARD", ("GP", 0, 30), ("", 0, 0));
        let changes = book.changes();
        assert!(
            changes.iter().any(|(k, _)| k == "pes2021.myclub.cards.1"),
            "150 cards take two records"
        );
        assert!(store.save_all(7, &changes));
        let back = Book::load(&store, 7);
        assert_eq!(back.wallet, book.wallet);
        assert_eq!(back.cards, book.cards);
        assert_eq!(back.coaches, book.coaches);
        assert_eq!(back.matches, book.matches);
        assert_eq!(back.history.len(), 2, "the ring keeps the last two");
        assert_eq!(back.history[1].in_count, 30);
        assert!(back.changes().is_empty(), "nothing changed since loading");
    }

    #[test]
    fn a_shrinking_inventory_empties_the_records_it_left() {
        let store = PlayerSettings::default();
        let mut book = Book::load(&store, 8);
        for n in 0..120 {
            book.add_card(n, 1, Source::Starter, 0);
        }
        assert!(store.save_all(8, &book.changes()));
        let mut book = Book::load(&store, 8);
        book.cards.truncate(5);
        let changes = book.changes();
        assert_eq!(
            changes
                .iter()
                .filter(|(k, _)| k.starts_with("pes2021.myclub.cards."))
                .count(),
            2
        );
        assert!(store.save_all(8, &changes));
        assert_eq!(Book::load(&store, 8).cards.len(), 5);
    }

    #[test]
    fn a_reset_writes_out_an_empty_inventory() {
        let store = PlayerSettings::default();
        let mut book = Book::load(&store, 9);
        book.wallet.progress = "PROGRESS_CONTINUE_MYCLUB".into();
        book.add_card(1, 1, Source::Starter, 0);
        assert!(store.save_all(9, &book.changes()));
        let mut book = Book::load(&store, 9);
        book.reset();
        assert!(store.save_all(9, &book.changes()));
        let back = Book::load(&store, 9);
        assert!(back.cards.is_empty() && !back.exists());
        assert_eq!(back.wallet.next_card, 2, "ids are never reused");
    }
}
