//! Master League Online for PES 2013: a player's club, squad and market
//! checklist, its match record and finances, its history, and the comments
//! players post to the news feed. Its game plans are the player's own records
//! and are kept by `crate::pes2013_settings`.
//!
//! What each command sends and reads is in docs/pes2013-live-commands.md
//! (Master League section), read from the client. The flow the client needs:
//! JOIN_ML_MODE succeeds; GET_ML_MYTEAM answers ERR_NOTFOUND until a team
//! exists; CREATE_ML_MYTEAM creates the team *and its squad*, because the very
//! next GET_ML_MYTEAM must say `team_status="CREATED"` and the next
//! GET_ML_MYTEAM_GAMEPLAYERLIST must list at least 16 players.
//!
//! # Where a club is kept
//!
//! As the player's own records are (see `crate::player_settings`): in the
//! shared [`PlayerSettings`], where every reply is read from, and through the
//! World as `Command::SaveProfileData`, whose `Event::ProfileDataSaved`
//! storage keeps and a new process seeds back before any connection arrives.
//! A club is one record, [`CLUB_KEY`], holding the team, its squad, its
//! checklist, its match record and its history, so every request that changes
//! a club stores exactly one record. The comments a player posts are a second
//! record, [`NEWS_KEY`], because the feed they make is read across players.
//!
//! # A Master League match
//!
//! An ML match rides the ordinary room and match path (the scene hands over to
//! the online match scene, `0x656d10`), so the result arrives as the World's
//! `Message::MatchResult` like any other. Which matches were ML ones is told
//! by the client itself: `CMD_SEND_ML_GAMEPLAYERS` is posted only when the ML
//! data object exists (`0x6460f0`, event 13, observed). A retail client posts
//! it about two seconds *after* the result push, as part of its post-match
//! reports (observed, two clients, 2026-10-02), so the two are paired in
//! either order: a result is held for its player until the report arrives, and
//! a report that comes first marks the player for the next result. Either way
//! the match is booked to the club once: record, points, funds. The booking happens while a
//! result is rendered, where no World command can be issued, so the club is
//! stored by the player's next Master League request (the post-match
//! `CMD_GET_ML_MATCHINCOME_INFO` is one, observed as the builder `0x69fc50`).
//!
//! # Evidence
//!
//! OBSERVED, from the client's parsers (docs/pes2013-live-commands.md and
//! decompiles of `0x5ced70`, `0x69a260`, `0x69f7b0`, `0x69f8c0`, `0x68b920`,
//! `0x68d900`): every field name and type sent here; `news_type` is one of
//! `COMMENT`, `REGULAR` (enum table `0x3c`) and `news_kind` one of the ten in
//! table `0x3b`; `event_type` is one of `TEAM_CREATE`, `TEAM_NAME`,
//! `TEAM_RESET`, `BUY`, `SELL`, `COMPE`, `RIVAL_RANK_CHAMP`; the client keeps
//! at most 100 comment news and 20 regular news.
//!
//! CHOSEN, where nothing in the client says what Konami used:
//! - A new or reset club starts with 500000 funds (the client itself sets its
//!   cached funds to 500000 after a reset, OBSERVED at 0x6a7240).
//! - The squad is the game's own Master League default squad: team 140,
//!   "MASTERLEAGUE DEFAULT", 28 fictional players (OBSERVED in dt04.img entry
//!   0x20, `corpus/pes2013/reference/rosters.tsv`; the client picks team
//!   2469 or 1416 instead for its Latin American and Japanese editions,
//!   0x9c9070). The base team the player picks is its kit and badge.
//!   PES 2011 and PES 2012 have the same team 140 with their own player ids
//!   (`corpus/pes2011/reference/rosters.tsv`, `corpus/pes2012/...`), and a
//!   club is given its own title's ([`roster_of`]).
//! - Every player is priced alike ([`PRICE`]) in the market, in the squad
//!   replies and in the player parameter file PES 2012's Sign Player screen
//!   lists from (`crate::ml_player_params`), rated [`OVERALL`], on a
//!   [`CONTRACT_TERM`] contract; there is no market simulation. PES 2011,
//!   PES 2012, PES 2013 and PES 2014 rate and price each player from the
//!   operator's install when `[pes2011] game_dir`, `[pes2012] game_dir`,
//!   `[pes2013] game_dir` or `[pes2014] game_dir` names one
//!   (`crate::pes2011_ratings`, `crate::pes2012_ratings`,
//!   `crate::pes2013_ratings`, `crate::pes2014_ratings`; PES 2014's costs
//!   are capacity points, see `crate::pes2014_ml`).
//! - A match pays [`WIN_INCOME`], [`DRAW_INCOME`] or [`LOSS_INCOME`] and costs
//!   [`WAGE`] per squad player; a win is worth 3 points and a draw 1. The
//!   ML rating the rankings order by is those points.
//! - A club signs at most [`WEEKLY_SIGNINGS`] players a week (Monday to Sunday
//!   UTC), and selling a player signed in the same week gives that signing
//!   back; selling anyone else does not. The squad stays between [`SQUAD_MIN`]
//!   and [`SQUAD_MAX`].
//! - A club that has played no match takes no place in a ranking or its
//!   totals and has no rank of its own to report. SEAM: the weekly rival
//!   rankings and their prize are not run (`http_document`), so there is no
//!   prize to withhold from a club that has not played; whatever runs them
//!   must take only clubs for which [`Club::played`] holds.
//! - Dates are Unix seconds, as this server's other PES 2013 dates are.
//! - A comment's `text` is the player or competition it is about, as decimal;
//!   its `name` is the club's name.
//! - SEAM: regular news (`REGULAR_NEWS_*`) is server-written in the client's
//!   design and nothing here writes any, so the REGULAR list is empty.
//!   Filling it means choosing the text of each kind.

use pes_world::ids::wire_pid;
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use pes_proto::{KvMessage, Title};
use pes_world::command::{MatchEndReason, Message};
use pes_world::model::Side;
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::player_settings::{self, Fields, PlayerSettings};
use crate::service::{ContextHandler, Fidelity};

pub const PES2013_ML_COMMANDS: &[&str] = &[
    "CMD_JOIN_ML_MODE",
    "CMD_LEAVE_ML_MODE",
    "CMD_GET_ML_MYTEAM",
    "CMD_CREATE_ML_MYTEAM",
    "CMD_RESET_ML_MYTEAM",
    "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST",
    "CMD_GET_ML_MYTEAM_PLAYER_RATING",
    "CMD_GET_ML_MARKET_CHECKLIST",
    "CMD_ADD_ML_MARKET_CHECKLIST",
    "CMD_DELETE_ML_MARKET_CHECKLIST",
    "CMD_SET_ML_MYTEAM_BASE",
    "CMD_SET_ML_MYTEAM_NAME",
    "CMD_SET_ML_MYTEAM_UNIFORMNUMBER",
    "CMD_GET_ML_TRADE_PLAYER",
    "CMD_BUY_ML_MARKET_GAMEPLAYER",
    "CMD_SELL_ML_MARKET_GAMEPLAYER",
    "CMD_EXTEND_ML_MARKET_GAMEPLAYER",
    "CMD_SEND_ML_GAMEPLAYERS",
    "CMD_SET_ML_MYTEAM_PLAYER_RATING",
    "CMD_SET_ML_NEWS_COMMENT_TEAM_CREATE",
    "CMD_SET_ML_NEWS_COMMENT_TEAM_RESET",
    "CMD_SET_ML_NEWS_COMMENT_BUY",
    "CMD_SET_ML_NEWS_COMMENT_SELL",
    "CMD_SET_ML_NEWS_COMMENT_COMPE_CHAMP",
    "CMD_SET_ML_NEWS_COMMENT_RIVAL_RANK_CHAMP",
    "CMD_GET_ML_NEWS_LIST",
    "CMD_GET_ML_MYRANKING",
    "CMD_GET_ML_MATCHRECORD",
    "CMD_GET_ML_MATCHEXPENSE",
    "CMD_GET_ML_MATCHINCOME_INFO",
    "CMD_GET_ML_EVENTLIST",
    "CMD_GET_ML_COMPE_PRIZE",
    // PES 2011 and 2012's own (`ML_GAMEPLAN`) and one PES 2013 names but never
    // sends (`ML_DIVISION`); see their arms in `answer`.
    "CMD_GET_ML_GAMEPLAN",
    "CMD_SET_ML_GAMEPLAN",
    "CMD_GET_ML_DIVISION",
    "CMD_GET_ML_DIVISIONUPDATE",
];

/// Commands PES 2011 sends over the lobby connection beyond the base list:
/// its whole market and ranking side, because its client has no HTTP command
/// kind (READ, the kinds in `pes2011.exe` are the four `CMD_COMMON_*` without
/// `_HTTP`). Their replies are in [`ml_document`] and the arms of `answer`.
const PES2011_ML_EXTRA: &[&str] = &[
    "CMD_REQWATCH_ML_MARKET_PRICE",
    "CMD_ACK_ML_MARKET_PRICE",
    "CMD_GET_ML_MARKET_GAMEPLAYERPRICEHISTORY",
    "CMD_GET_ML_MARKET_PRICERANKING",
    "CMD_GET_ML_MARKET_GAINRANKING",
    "CMD_GET_ML_MARKET_POPULARRANKING",
    "CMD_GET_ML_TRADEHISTORY",
    "CMD_GET_ML_MYTEAM_HISTORY",
    "CMD_GET_ML_GAMERESULTS",
    "CMD_SEARCH_ML",
    "CMD_SEARCH_ML_ALL",
    "CMD_SEARCH_ML_LEAGUE",
    "CMD_SEARCH_ML_NATIONAL",
    "CMD_GET_ML_RANKING",
    "CMD_GET_ML_RANKING_BYID",
    "CMD_GET_ML_DIVISIONRANKING",
    "CMD_GET_ML_DIVISIONRANKING_BYID",
    "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST_OLD",
    "CMD_GET_ML_REGULAREVENTLIST",
    "CMD_SET_ML_NEWS_COMMENT",
];

/// PES 2012's, which are the commands its command table keeps off HTTP
/// (READ: `CMD_COMMON_HTTP` holds the rankings, the market rankings, the
/// price history and the division rankings only).
const PES2012_ML_EXTRA: &[&str] = &[
    "CMD_REQWATCH_ML_MARKET_PRICE",
    "CMD_ACK_ML_MARKET_PRICE",
    "CMD_GET_ML_TRADEHISTORY",
    "CMD_GET_ML_MYTEAM_HISTORY",
    "CMD_GET_ML_GAMERESULTS",
    "CMD_SEARCH_ML",
    "CMD_SEARCH_ML_ALL",
    "CMD_SEARCH_ML_LEAGUE",
    "CMD_SEARCH_ML_NATIONAL",
    "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST_OLD",
    "CMD_GET_ML_REGULAREVENTLIST",
    "CMD_GET_ML_TEAM_TYPE_REVISION",
    "CMD_SET_ML_MYTEAM_TYPE",
];

/// What PES 2014 adds to PES 2013's list for the handler's own use: the two
/// league comment commands.
const PES2014_ML_EXTRA: &[&str] = &[
    "CMD_SET_ML_NEWS_COMMENT_NEW_LEAGUE",
    "CMD_SET_ML_NEWS_COMMENT_UNLOCK_LEAGUE_RECORD",
];

/// `PES2013_ML_COMMANDS` and `title`'s extras, as one list.
fn commands_of(title: Title) -> &'static [&'static str] {
    static PES2011: OnceLock<Vec<&'static str>> = OnceLock::new();
    static PES2012: OnceLock<Vec<&'static str>> = OnceLock::new();
    static PES2014: OnceLock<Vec<&'static str>> = OnceLock::new();
    let (cell, extra) = match title {
        Title::Pes2014 => (&PES2014, PES2014_ML_EXTRA),
        Title::Pes2011 => (&PES2011, PES2011_ML_EXTRA),
        Title::Pes2012 => (&PES2012, PES2012_ML_EXTRA),
        _ => return PES2013_ML_COMMANDS,
    };
    cell.get_or_init(|| PES2013_ML_COMMANDS.iter().chain(extra).copied().collect())
}

/// Requests that change the club record, and so store it.
const CHANGES_CLUB: &[&str] = &[
    "CMD_CREATE_ML_MYTEAM",
    "CMD_RESET_ML_MYTEAM",
    "CMD_ADD_ML_MARKET_CHECKLIST",
    "CMD_DELETE_ML_MARKET_CHECKLIST",
    "CMD_SET_ML_MYTEAM_BASE",
    "CMD_SET_ML_MYTEAM_NAME",
    "CMD_SET_ML_MYTEAM_UNIFORMNUMBER",
    "CMD_SET_ML_MYTEAM_TYPE",
    "CMD_BUY_ML_MARKET_GAMEPLAYER",
    "CMD_SELL_ML_MARKET_GAMEPLAYER",
    "CMD_EXTEND_ML_MARKET_GAMEPLAYER",
    "CMD_SET_ML_MYTEAM_PLAYER_RATING",
];

const NEWS_COMMENT_PREFIX: &str = "CMD_SET_ML_NEWS_COMMENT_";
/// PES 2011's one comment command, which carries only `comment` (READ,
/// builder state machine `0x64e5e0`): the later titles split it per kind.
const BARE_NEWS_COMMENT: &str = "CMD_SET_ML_NEWS_COMMENT";

/// The playing styles of PES 2012's Master League, as `team_type` spells them
/// (READ, the switch in `0x633bb0` and the table at `0x145d4e0`).
pub const TEAM_TYPES: [&str; 6] = [
    "BALANCE",
    "PHYSICAL",
    "SPEED",
    "TECHNIQUE",
    "SETPLAY",
    "TEAMWORK",
];

/// The `SaveProfileData` keys. **Chosen**; see `crate::player_settings`.
pub const CLUB_KEY: &str = "pes2013.ml.club";
pub const NEWS_KEY: &str = "pes2013.ml.news";
/// PES 2014's keys. They start with `crate::player_settings::PES2021`, which
/// is what makes a stored record come back under the unsigned player id this
/// title's logins use (`crate::player_settings::stored_pid`). **Chosen**.
pub const PES2014_CLUB_KEY: &str = "pes2021.pes2014.ml.club";
pub const PES2014_NEWS_KEY: &str = "pes2021.pes2014.ml.news";

fn club_key_of(title: Title) -> &'static str {
    if title == Title::Pes2014 {
        PES2014_CLUB_KEY
    } else {
        CLUB_KEY
    }
}
/// The Master League game plan PES 2011 and 2012 keep on the server.
/// **Chosen** key.
pub const GAMEPLAN_KEY: &str = "pes2011.ml.gameplan";
/// The size of that game plan in bytes (READ, PES 2011 `0x56f950`: any other
/// `gameplan_data_size` is ignored, and hex text that does not decode to this
/// many bytes is an error).
const GAMEPLAN_BYTES: i64 = 0x424;

/// Starting and reset funds. See the module note.
pub const START_FUNDS: i64 = 500_000;
/// Market price of any player. CHOSEN.
pub const PRICE: i64 = 100_000;
/// Each season's contract cost. CHOSEN.
pub const CONTRACT_PRICE: i64 = 5_000;
/// The European edition's Master League default squad. See the module note.
pub const DEFAULT_SQUAD_TEAM: i64 = 140;
/// Rating shown for any player. CHOSEN.
pub const OVERALL: i64 = 70;
/// Contract length; above 89 the client counts the player eligible. CHOSEN.
pub const CONTRACT_TERM: i64 = 900;
/// Players a club may sign in one week. INFERRED from the field's name and
/// the checklist item this was built for; the number is the one asked for.
/// The week runs Monday to Sunday UTC (CHOSEN).
pub const WEEKLY_SIGNINGS: i64 = 10;
/// The fewest players a club may be left with: the client refuses a squad
/// under 16 before a match (OBSERVED, module note).
pub const SQUAD_MIN: usize = 16;
/// The most players a club holds. CHOSEN: nothing read gives Konami's figure.
pub const SQUAD_MAX: usize = 40;
/// The most players a PES 2014 club holds. READ: the client's text for
/// `ERR_TEAM_MEMBER_FULL` (buy command error table entry at `0x1bf8524`, message
/// `0x20f007a`) says the maximum squad size permitted in My Team is 23, and the
/// Master League Online rules page says a team must have at least 16 players and
/// at most 23. The client compares nothing against 23 itself (no code was found
/// that does): the limit is the server's. The 32 of the offline Master League is
/// a different limit (its text says 32), and also what the Squad List screen can
/// draw (OBSERVED, one client: blank at 33 and 34 players).
pub const SQUAD_MAX_2014: usize = 23;

/// The most players a club of `title` holds.
pub fn squad_max(title: Title) -> usize {
    if title == Title::Pes2014 {
        SQUAD_MAX_2014
    } else {
        SQUAD_MAX
    }
}
const WEEK_SECONDS: i64 = 7 * 86_400;

/// The week `t` (Unix seconds) falls in. The epoch was a Thursday, so three
/// days are added to start a week on Monday.
fn week_of(t: i64) -> i64 {
    (t + 3 * 86_400).div_euclid(WEEK_SECONDS)
}
/// The signing window `t` falls in: its start and its end, both Unix
/// seconds, the end being the start of the next window. A club's
/// [`WEEKLY_SIGNINGS`] are counted inside one (CHOSEN: Monday 00:00 UTC to
/// the next Monday).
pub fn signing_window(t: i64) -> (i64, i64) {
    let start = week_of(t) * WEEK_SECONDS - 3 * 86_400;
    (start, start + WEEK_SECONDS)
}

/// What a match pays by result, and costs per squad player. CHOSEN.
pub const WIN_INCOME: i64 = 40_000;
pub const DRAW_INCOME: i64 = 25_000;
pub const LOSS_INCOME: i64 = 15_000;
pub const WAGE: i64 = 500;

/// Comment news the client keeps (`0x5ced70` is called with a cap of 100 for
/// COMMENT and 20 for REGULAR, OBSERVED at `0x5c9fd0`/`0x5ca120`).
pub const COMMENT_NEWS_MAX: usize = 100;
/// Comments kept per player. CHOSEN: enough that one busy player does not
/// crowd everyone else out of the 100 the client shows.
pub const NEWS_KEPT: usize = 20;
/// History entries kept per club. CHOSEN.
pub const EVENTS_KEPT: usize = 30;
/// Trades kept per club, and listed by `CMD_GET_ML_TRADEHISTORY`. CHOSEN.
pub const TRADES_KEPT: usize = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    pub gameplayer_id: i64,
    pub uniform_number: i64,
    pub rating: i64,
    pub games: i64,
}

/// A club's league record. `point` is what the rankings order by.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
    pub point: i64,
    pub win: i64,
    pub draw: i64,
    pub lose: i64,
    pub goals_for: i64,
    pub goals_against: i64,
    pub streak: i64,
    pub best_streak: i64,
}

/// One entry of a club's history, as `CMD_GET_ML_EVENTLIST` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub date: i64,
    pub kind: String,
    pub title: String,
}

/// One signing or sale, as `CMD_GET_ML_TRADEHISTORY` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trade {
    pub date: i64,
    pub sold: bool,
    pub gameplayer_id: i64,
    pub price: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Club {
    /// The player's own name, for the rankings, as it was when the club was
    /// last stored.
    pub owner: String,
    pub name: String,
    pub name_short: String,
    pub base_team_id: i64,
    /// PES 2012's playing style, one of [`TEAM_TYPES`]; empty until the
    /// player picks one, which the client shows as BALANCE.
    pub team_type: String,
    pub funds: i64,
    pub squad: Vec<Player>,
    pub checklist: Vec<i64>,
    pub record: Record,
    /// The last match's income and expense, for the post-match reads.
    pub last_income: i64,
    pub last_expense: i64,
    /// Players bought before the last match, and since it.
    pub last_purchases: i64,
    pub purchases: i64,
    /// The week the signings below were made in, and the players signed in it.
    pub signed_week: i64,
    pub signed: Vec<i64>,
    pub history: Vec<HistoryEntry>,
    /// The club's signings and sales, oldest first.
    pub trades: Vec<Trade>,
}

/// One comment a player posted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub id: i64,
    pub kind: String,
    pub text: String,
    pub comment: String,
}

fn now() -> i64 {
    crate::pes2013_match::now()
}

impl Club {
    /// What the squad costs against the club's total capacity: the sum of
    /// each player's cost in `title`'s market. Only PES 2014's Master League
    /// counts a squad this way (`crate::pes2014_ratings`).
    pub fn squad_cost(&self, title: Title) -> i64 {
        self.squad
            .iter()
            .map(|p| price_for_title(title, p.gameplayer_id))
            .sum()
    }

    #[cfg(test)]
    fn new(name: String, name_short: String, base_team_id: i64) -> Self {
        Self::of(Title::Pes2013, name, name_short, base_team_id)
    }

    fn of(title: Title, name: String, name_short: String, base_team_id: i64) -> Self {
        let mut squad = roster_of(title, DEFAULT_SQUAD_TEAM);
        // CHOSEN: a PES 2014 team starts with the default squad's players of
        // shirts 1 to 23, the most a team may hold; the default squad has 28.
        if title == Title::Pes2014 {
            squad.sort_by_key(|p| p.uniform_number);
            squad.truncate(squad_max(title));
        }
        Club {
            name,
            name_short,
            base_team_id,
            funds: START_FUNDS,
            squad,
            ..Default::default()
        }
    }

    /// Back to a new club's squad and funds, keeping the name, base team,
    /// record and history (`CMD_RESET_ML_MYTEAM`).
    pub fn reset(&mut self, title: Title) {
        let mut reset = Club::of(
            title,
            self.name.clone(),
            self.name_short.clone(),
            self.base_team_id,
        );
        reset.record = self.record.clone();
        reset.history = std::mem::take(&mut self.history);
        reset.remember("TEAM_RESET");
        *self = reset;
    }

    /// Whether the club has taken part in a match. Only such a club takes a
    /// place in a ranking.
    pub fn played(&self) -> bool {
        self.record.win + self.record.draw + self.record.lose > 0
    }

    /// Signings left in the week `t` falls in.
    pub fn signings_left(&self, t: i64) -> i64 {
        if self.signed_week == week_of(t) {
            (WEEKLY_SIGNINGS - self.signed.len() as i64).max(0)
        } else {
            WEEKLY_SIGNINGS
        }
    }

    /// Count a signing in the week `t` falls in, starting the week's tally
    /// afresh when it is a new one.
    pub fn note_signing(&mut self, t: i64, gameplayer_id: i64) {
        if self.signed_week != week_of(t) {
            self.signed_week = week_of(t);
            self.signed.clear();
        }
        self.signed.push(gameplayer_id);
    }

    /// Give back the signing a player sold in the week `t` falls in was
    /// made under, if he was signed that week.
    pub fn refund_signing(&mut self, t: i64, gameplayer_id: i64) -> bool {
        if self.signed_week != week_of(t) {
            return false;
        }
        match self.signed.iter().position(|id| *id == gameplayer_id) {
            Some(at) => {
                self.signed.remove(at);
                true
            }
            None => false,
        }
    }

    /// The club's total assets: its funds and its players at market price.
    pub fn resource(&self) -> i64 {
        self.funds + PRICE * self.squad.len() as i64
    }

    pub fn team_power(&self) -> i64 {
        OVERALL * self.squad.len() as i64
    }

    /// Record a trade for the trade history.
    fn note_trade(&mut self, sold: bool, gameplayer_id: i64, price: i64) {
        self.trades.push(Trade {
            date: now(),
            sold,
            gameplayer_id,
            price,
        });
        let excess = self.trades.len().saturating_sub(TRADES_KEPT);
        self.trades.drain(..excess);
    }

    fn remember(&mut self, kind: &str) {
        self.history.push(HistoryEntry {
            date: now(),
            kind: kind.to_string(),
            title: self.name.clone(),
        });
        let excess = self.history.len().saturating_sub(EVENTS_KEPT);
        self.history.drain(..excess);
    }

    /// Book a finished match: the goals each side scored, and how it ended
    /// for this club, which is not always the score's verdict (a match given
    /// up or forfeited has a winner whatever the score).
    pub fn book(&mut self, own: i64, other: i64, outcome: std::cmp::Ordering) {
        let r = &mut self.record;
        r.goals_for += own;
        r.goals_against += other;
        let income = match outcome {
            std::cmp::Ordering::Greater => {
                r.win += 1;
                r.point += 3;
                r.streak += 1;
                r.best_streak = r.best_streak.max(r.streak);
                WIN_INCOME
            }
            std::cmp::Ordering::Equal => {
                r.draw += 1;
                r.point += 1;
                r.streak = 0;
                DRAW_INCOME
            }
            std::cmp::Ordering::Less => {
                r.lose += 1;
                r.streak = 0;
                LOSS_INCOME
            }
        };
        let expense = WAGE * self.squad.len() as i64;
        self.funds = (self.funds + income - expense).max(0);
        self.last_income = income;
        self.last_expense = expense;
        self.last_purchases = self.purchases;
        self.purchases = 0;
    }

    /// The record as stored. Numbers are decimal text; the squad is
    /// `id:number:rating:games` per player, comma-separated.
    pub fn to_fields(&self) -> Fields {
        let squad = self
            .squad
            .iter()
            .map(|p| {
                format!(
                    "{}:{}:{}:{}",
                    p.gameplayer_id, p.uniform_number, p.rating, p.games
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let r = &self.record;
        let mut f = player_settings::fields(&[
            ("owner", self.owner.clone()),
            ("name", self.name.clone()),
            ("name_short", self.name_short.clone()),
            ("base_team_id", self.base_team_id.to_string()),
            ("team_type", self.team_type.clone()),
            ("funds", self.funds.to_string()),
            ("squad", squad),
            ("checklist", player_settings::join_numbers(&self.checklist)),
            ("point", r.point.to_string()),
            ("win", r.win.to_string()),
            ("draw", r.draw.to_string()),
            ("lose", r.lose.to_string()),
            ("goals_for", r.goals_for.to_string()),
            ("goals_against", r.goals_against.to_string()),
            ("streak", r.streak.to_string()),
            ("best_streak", r.best_streak.to_string()),
            ("last_income", self.last_income.to_string()),
            ("last_expense", self.last_expense.to_string()),
            ("last_purchases", self.last_purchases.to_string()),
            ("purchases", self.purchases.to_string()),
            ("signed_week", self.signed_week.to_string()),
            ("signed", player_settings::join_numbers(&self.signed)),
            ("history_num", self.history.len().to_string()),
        ]);
        for (i, e) in self.history.iter().enumerate() {
            f.push((format!("history.{i}.date"), e.date.to_string()));
            f.push((format!("history.{i}.type"), e.kind.clone()));
            f.push((format!("history.{i}.title"), e.title.clone()));
        }
        f.push(("trades_num".into(), self.trades.len().to_string()));
        for (i, t) in self.trades.iter().enumerate() {
            f.push((format!("trades.{i}.date"), t.date.to_string()));
            f.push((format!("trades.{i}.sold"), u8::from(t.sold).to_string()));
            f.push((format!("trades.{i}.id"), t.gameplayer_id.to_string()));
            f.push((format!("trades.{i}.price"), t.price.to_string()));
        }
        f
    }

    pub fn from_fields(fields: &Fields) -> Self {
        let text = |k: &str| {
            fields
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        let num = |k: &str| text(k).parse::<i64>().unwrap_or(0);
        let squad = text("squad")
            .split(',')
            .filter_map(|p| {
                let mut n = p.split(':').map(|v| v.parse::<i64>().ok());
                Some(Player {
                    gameplayer_id: n.next()??,
                    uniform_number: n.next()??,
                    rating: n.next().flatten().unwrap_or(0),
                    games: n.next().flatten().unwrap_or(0),
                })
            })
            .collect();
        let history = (0..num("history_num").max(0) as usize)
            .map(|i| HistoryEntry {
                date: num(&format!("history.{i}.date")),
                kind: text(&format!("history.{i}.type")),
                title: text(&format!("history.{i}.title")),
            })
            .collect();
        let trades = (0..num("trades_num").max(0) as usize)
            .map(|i| Trade {
                date: num(&format!("trades.{i}.date")),
                sold: num(&format!("trades.{i}.sold")) != 0,
                gameplayer_id: num(&format!("trades.{i}.id")),
                price: num(&format!("trades.{i}.price")),
            })
            .collect();
        Club {
            owner: text("owner"),
            name: text("name"),
            name_short: text("name_short"),
            base_team_id: num("base_team_id"),
            team_type: text("team_type"),
            funds: num("funds"),
            squad,
            checklist: player_settings::split_numbers(&text("checklist")),
            record: Record {
                point: num("point"),
                win: num("win"),
                draw: num("draw"),
                lose: num("lose"),
                goals_for: num("goals_for"),
                goals_against: num("goals_against"),
                streak: num("streak"),
                best_streak: num("best_streak"),
            },
            last_income: num("last_income"),
            last_expense: num("last_expense"),
            last_purchases: num("last_purchases"),
            purchases: num("purchases"),
            signed_week: num("signed_week"),
            signed: player_settings::split_numbers(&text("signed")),
            history,
            trades,
        }
    }
}

fn comments_to_fields(list: &[Comment]) -> Fields {
    let mut f = vec![("news_num".to_string(), list.len().to_string())];
    for (i, c) in list.iter().enumerate() {
        f.push((format!("news.{i}.id"), c.id.to_string()));
        f.push((format!("news.{i}.kind"), c.kind.clone()));
        f.push((format!("news.{i}.text"), c.text.clone()));
        f.push((format!("news.{i}.comment"), c.comment.clone()));
    }
    f
}

fn comments_from_fields(fields: &Fields) -> Vec<Comment> {
    let text = |k: &str| {
        fields
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let count = text("news_num").parse::<usize>().unwrap_or(0);
    (0..count)
        .map(|i| Comment {
            id: text(&format!("news.{i}.id")).parse().unwrap_or(0),
            kind: text(&format!("news.{i}.kind")),
            text: text(&format!("news.{i}.text")),
            comment: text(&format!("news.{i}.comment")),
        })
        .collect()
}

/// Players who sent `CMD_SEND_ML_GAMEPLAYERS` and whose result has not been
/// booked yet, and players whose club changed outside a request and still
/// has to be stored. Process-wide: both are cleared within a match's length.
#[derive(Debug, Default)]
struct InFlight {
    playing: HashSet<i64>,
    /// The last result rendered for each player, held until the player's
    /// `CMD_SEND_ML_GAMEPLAYERS` says whether it was a Master League match.
    results: std::collections::HashMap<i64, Message>,
    unsaved: HashSet<i64>,
    /// Each player's name, as the World last told a connection it selected.
    names: std::collections::HashMap<i64, String>,
}

fn in_flight() -> std::sync::MutexGuard<'static, InFlight> {
    static STATE: OnceLock<Mutex<InFlight>> = OnceLock::new();
    STATE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// A team's roster from `corpus/pes2013/reference/rosters.tsv`
/// (`team_id<TAB>gameplayer_id<TAB>uniform_number`, squad order).
pub fn roster(team_id: i64) -> Vec<Player> {
    roster_of(Title::Pes2013, team_id)
}

/// A team's roster in `title`'s own database. PES 2011 and PES 2012 number
/// their players differently from PES 2013, and a club whose squad names
/// players its client does not have hangs that client on the loading screen
/// after kick-off (OBSERVED, PES 2012, 2026-10-15).
pub fn roster_of(title: Title, team_id: i64) -> Vec<Player> {
    rosters_of(title)
        .get(&team_id)
        .map(|r| {
            r.iter()
                .map(|&(id, no)| Player {
                    gameplayer_id: id,
                    uniform_number: no,
                    rating: 0,
                    games: 0,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Bit 20 of a player id marks an edit-player slot and bit 24 an id the
/// client never looks up (READ, PES 2012 `0x4314d0`): neither names a player of
/// the base database.
const NOT_A_DATABASE_ID: i64 = (1 << 20) | (1 << 24);

/// Every distinct base-database player id in `title`'s rosters, ascending. The
/// catalog `crate::ml_player_params` serves. Edit-team rosters carry edit-slot
/// ids, which are left out: the client resolves them to its own, empty edit
/// slots.
pub(crate) fn all_player_ids(title: Title) -> Vec<i64> {
    let mut ids: Vec<i64> = rosters_of(title)
        .values()
        .flatten()
        .map(|&(id, _)| id)
        .filter(|&id| id > 0 && id & NOT_A_DATABASE_ID == 0)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The player ids of one team, in squad order, for the market's search by
/// team. Empty for no team or an unknown one.
fn team_ids(title: Title, team_id: Option<i64>) -> Vec<i64> {
    team_id
        .and_then(|t| rosters_of(title).get(&t))
        .map(|r| r.iter().map(|(id, _)| *id).collect())
        .unwrap_or_default()
}

type Rosters = std::collections::HashMap<i64, Vec<(i64, i64)>>;

static PES2014_ROSTERS: OnceLock<Rosters> = OnceLock::new();

/// Keep PES 2014's own squads, read from the operator's install as
/// `(team id, player id, shirt number)` in squad order. The first call wins;
/// the server calls it once at start-up. Without it PES 2014 uses PES 2013's
/// rosters, which name players PES 2014's database lacks.
pub fn set_pes2014_rosters(rows: impl IntoIterator<Item = (i64, i64, i64)>) {
    let mut map: Rosters = Default::default();
    for (team, id, no) in rows {
        map.entry(team).or_default().push((id, no));
    }
    let _ = PES2014_ROSTERS.set(map);
}

/// Whether PES 2014's squads come from its own install and not PES 2013's.
pub fn pes2014_rosters_are_own() -> bool {
    PES2014_ROSTERS.get().is_some()
}

/// Every base-game team's `(gameplayer_id, uniform_number)` pairs in `title`'s
/// own database.
fn rosters_of(title: Title) -> &'static Rosters {
    fn parse(tsv: &str) -> Rosters {
        let mut map: Rosters = Default::default();
        for line in tsv.lines() {
            if line.starts_with('#') {
                continue;
            }
            let mut f = line.split('\t').map(|v| v.trim().parse::<i64>());
            if let (Some(Ok(team)), Some(Ok(id)), Some(Ok(no))) = (f.next(), f.next(), f.next()) {
                map.entry(team).or_default().push((id, no));
            }
        }
        map
    }
    static PES2011: OnceLock<Rosters> = OnceLock::new();
    static PES2012: OnceLock<Rosters> = OnceLock::new();
    static PES2013: OnceLock<Rosters> = OnceLock::new();
    if title == Title::Pes2014 {
        if let Some(own) = PES2014_ROSTERS.get() {
            return own;
        }
    }
    let (cell, tsv) = match title {
        Title::Pes2011 => (
            &PES2011,
            include_str!("../../../corpus/pes2011/reference/rosters.tsv"),
        ),
        Title::Pes2012 => (
            &PES2012,
            include_str!("../../../corpus/pes2012/reference/rosters.tsv"),
        ),
        _ => (
            &PES2013,
            include_str!("../../../corpus/pes2013/reference/rosters.tsv"),
        ),
    };
    cell.get_or_init(|| parse(tsv))
}

/// Whether `title`'s client is the PES 2011 or PES 2012 one, whose replies
/// differ from PES 2013's in the ways the functions below handle.
fn is_2011_or_2012(title: Title) -> bool {
    matches!(title, Title::Pes2011 | Title::Pes2012)
}

/// What a signing costs on top of the player's price. PES 2011 has no
/// contracts at all: its client has no contract field and no extension
/// command (READ, `pes2011.exe`), so a signing there costs the price alone.
fn contract_price_for(title: Title) -> i64 {
    if title == Title::Pes2011 {
        0
    } else {
        CONTRACT_PRICE
    }
}

fn myteam_record(c: &Club, title: Title) -> KvMessage {
    let mut r = KvMessage::new();
    r.set_num("team_funds", c.funds);
    r.set_text("team_name", &c.name);
    r.set_text("team_name_short", &c.name_short);
    r.set_text(
        "ml_skill_level",
        crate::pes2013_division::ml_skill_level(c.record.point),
    );
    r.set_num("base_team_id", c.base_team_id);
    r.set_num("enable_buy_num", c.signings_left(now()));
    r.set_num("point", c.record.point);
    r.set_num("team_power", c.team_power());
    r.set_num("total_price_old", PRICE * c.squad.len() as i64);
    if is_2011_or_2012(title) {
        // READ: both clients take the club's division here as text in table
        // `0x27` (`ML_DIVISION_5` to `ML_DIVISION_1`) and store 0 without it,
        // and `team_resource` as the club's total assets, which the
        // returning-club summary shows (INFERRED from the name and from the
        // history list that charts it, `CMD_GET_ML_MYTEAM_HISTORY`).
        r.set_text("division", division_text(c.record.point));
        r.set_num("team_resource", c.resource());
    } else {
        r.set_num("team_resource", 0);
    }
    r.set_text("team_status", "CREATED");
    r
}

/// Table `0x27`'s spelling of the division a club's points put it in.
fn division_text(point: i64) -> &'static str {
    ML_DIVISIONS[usize::from(5 - crate::pes2013_division::ml_division(point))]
}

/// What `id` costs in `title`'s market. PES 2011 and PES 2012 price from the
/// rating of their own install when one was read (`crate::pes2011_ratings`,
/// `crate::pes2012_ratings`); every other title, and either of those without
/// an install, charges [`PRICE`].
pub(crate) fn price_for_title(title: Title, id: i64) -> i64 {
    match title {
        Title::Pes2011 => crate::pes2011_ratings::price_of(id),
        Title::Pes2012 => crate::pes2012_ratings::price_of(id),
        Title::Pes2013 => crate::pes2013_ratings::price_of(id),
        Title::Pes2014 => crate::pes2014_ratings::price_of(id),
        _ => PRICE,
    }
}

/// The rating `title`'s market reply carries for `id`; see [`price_for_title`].
fn overall_for_title(title: Title, id: i64) -> i64 {
    match title {
        Title::Pes2011 => crate::pes2011_ratings::overall_of(id),
        Title::Pes2012 => crate::pes2012_ratings::overall_of(id),
        Title::Pes2013 => crate::pes2013_ratings::overall_of(id),
        Title::Pes2014 => crate::pes2014_ratings::overall_of(id),
        _ => OVERALL,
    }
}

/// Market fields both the squad screen and the checklist read.
fn market_fields(e: &mut KvMessage, title: Title, id: i64) {
    let price = price_for_title(title, id);
    for key in [
        "market_price",
        "market_price_old",
        "buy_price",
        "market_price_max",
        "market_price_min",
    ] {
        e.set_num(key, price);
    }
    e.set_num("overall", overall_for_title(title, id));
    e.set_text("is_trade_stop", "NO");
    e.set_num("owner_num", crate::ml_player_params::OWNER_NUM);
    e.set_text("ml_condition", "NORMAL");
    match title {
        // READ: PES 2011's market list reader (`0x60e5d0`) and squad reader
        // (`0x609e70`) both require `trade_rate`, a percentage the client
        // charges on top of a purchase and takes off a sale. CHOSEN: 0, so
        // the price shown is the price paid.
        Title::Pes2011 => {
            e.set_num("trade_rate", 0);
        }
        // READ: PES 2012's market list reader (`0x6ab090`) requires
        // `condition_rhythm`, a number. CHOSEN: 2, the middle of the 0 to 4
        // scale the form arrows suggest (the scale itself is INFERRED).
        Title::Pes2012 => {
            e.set_num(
                "condition_rhythm",
                crate::ml_player_params::CONDITION_RHYTHM,
            );
        }
        _ => {}
    }
}

fn squad_entry(p: &Player, title: Title) -> KvMessage {
    let mut e = KvMessage::new();
    e.set_num("gameplayer_id", p.gameplayer_id);
    e.set_num("uniform_number", p.uniform_number);
    e.set_num("tiredness", 0);
    let mut injury = KvMessage::new();
    for key in [
        "part",
        "symptom",
        "level",
        "level_no_self_conscious",
        "mcount_left",
    ] {
        injury.set_num(key, 0);
    }
    e.set_record("injury", injury);
    e.set_num("contract_term", CONTRACT_TERM);
    e.set_num_array("contract_price_list", &[CONTRACT_PRICE; 3]);
    e.set_num("now_yellow_card_count", 0);
    e.set_num("now_red_card_count", 0);
    e.set_num("games", p.games);
    e.set_num("goal", 0);
    e.set_num("assist", 0);
    market_fields(&mut e, title, p.gameplayer_id);
    e
}

/// The `news_kind` a comment command posts (table `0x3b`, OBSERVED).
fn comment_kind(command: &str) -> Option<&'static str> {
    if command == BARE_NEWS_COMMENT {
        return Some("COMMENT_NEWS_FREE");
    }
    Some(match command.strip_prefix(NEWS_COMMENT_PREFIX)? {
        "TEAM_CREATE" => "COMMENT_NEWS_TEAM_CREATE",
        "TEAM_RESET" => "COMMENT_NEWS_TEAM_RESET",
        "BUY" => "COMMENT_NEWS_BUY",
        "SELL" => "COMMENT_NEWS_SELL",
        "COMPE_CHAMP" => "COMMENT_NEWS_COMPE_CHAMP",
        "RIVAL_RANK_CHAMP" => "COMMENT_NEWS_RIVAL_RANK_CHAMP",
        _ => return None,
    })
}

/// The `news_kind` PES 2014's comment commands post. READ: the client's
/// enumeration holds `COMMENT_NEWS_TEAM_CREATE`, `COMMENT_NEWS_JOIN_LEAGUE`,
/// `COMMENT_NEWS_UNLOCK_LEAGUE_ENTRY` and the `COMMENT_NEWS_UNLOCK_*` set, and
/// none of 2013's buy, sell, reset or free kinds. INFERRED, from the command
/// names: which of them each command posts.
fn comment_kind_2014(command: &str) -> Option<&'static str> {
    Some(match command.strip_prefix(NEWS_COMMENT_PREFIX)? {
        "TEAM_CREATE" => "COMMENT_NEWS_TEAM_CREATE",
        "NEW_LEAGUE" => "COMMENT_NEWS_JOIN_LEAGUE",
        "UNLOCK_LEAGUE_RECORD" => "COMMENT_NEWS_UNLOCK_LEAGUE_ENTRY",
        "COMPE_CHAMP" => "COMMENT_NEWS_UNLOCK_COMPE_CHAMP",
        _ => return None,
    })
}

/// 1 plus the number of clubs strictly ahead: tied clubs share a rank.
/// Table `0x36`, index order (READ; looked up nowhere in the client).
const ML_DIVISIONS: [&str; 6] = [
    "ML_DIVISION_5",
    "ML_DIVISION_4",
    "ML_DIVISION_3",
    "ML_DIVISION_2",
    "ML_DIVISION_1",
    "ML_DIVISION_NONE",
];

/// One club of a ranking, in the fields `CMD_GET_ML_RANKING`'s reader
/// `0x698590` takes, and for PES 2011 and PES 2012 the ones their readers add
/// (see [`ml_document`]).
fn ranking_entry(pid: i64, c: &Club, rank: i64, title: Title) -> KvMessage {
    let mut e = KvMessage::new();
    e.set_num("pid", pid);
    e.set_num("rank", rank);
    e.set_num("base_team_id", c.base_team_id);
    e.set_num("team_power", c.team_power());
    e.set_num("ml_rating", c.record.point);
    let mut rec = KvMessage::new();
    rec.set_num("win_num", c.record.win);
    rec.set_num("draw_num", c.record.draw);
    rec.set_num("lose_num", c.record.lose);
    e.set_record("match_rec", rec);
    e.set_num("con_win", c.record.streak);
    e.set_text("name", &c.owner);
    e.set_text("team_name", &c.name);
    if title == Title::Pes2014 {
        // READ: PES 2014's ranking row carries the club's skill level as
        // text. The owner's own name is not known to this handler on that
        // title's connections, so a club without one is listed by its name.
        e.set_text(
            "ml_skill_level",
            crate::pes2013_division::ml_skill_level(c.record.point),
        );
        if c.owner.is_empty() {
            e.set_text("name", &c.name);
        }
    }
    if is_2011_or_2012(title) {
        e.set_num("team_resource", c.resource());
        e.set_text("division", division_text(c.record.point));
        e.set_num("division_point", c.record.point);
    } else {
        e.set_num("team_resource", 0);
    }
    e
}

fn rank_of(values: &[i64], own: i64) -> i64 {
    1 + values.iter().filter(|v| **v > own).count() as i64
}

#[derive(Debug, Clone)]
pub struct Pes2013MlHandler {
    enabled: bool,
    /// The connection whose selected player every request acts for. See
    /// [`Pes2013MlHandler::with_connection`].
    own: crate::bridge::OwnConnection,
    /// The player the connection's login was admitted as, for a title whose
    /// connection never selects a profile (PES 2014). Wins over `own`.
    admitted: Option<crate::account::ConnectionIdentity>,
    store: PlayerSettings,
    /// Whose database a new club's squad comes from. See [`roster_of`].
    title: Title,
}

impl Default for Pes2013MlHandler {
    fn default() -> Self {
        Self {
            enabled: false,
            own: Default::default(),
            admitted: None,
            store: Default::default(),
            title: Title::Pes2013,
        }
    }
}

impl Pes2013MlHandler {
    /// Keep clubs in `store`, the deployment's shared player records.
    pub fn enabled(store: PlayerSettings) -> Self {
        Self {
            enabled: true,
            own: Default::default(),
            admitted: None,
            store,
            title: Title::Pes2013,
        }
    }

    /// Squads for `title`'s client. See [`roster_of`].
    pub fn for_title(mut self, title: Title) -> Self {
        self.title = title;
        self
    }

    /// Act for the player this connection selected. A club belongs to the
    /// player who created it, so the request's own `pid`, which the client
    /// could set to anyone, never decides whose club a request changes.
    pub fn with_connection(mut self, own: crate::bridge::OwnConnection) -> Self {
        self.own = own;
        self
    }

    /// Act for the player this connection's login was admitted as. See
    /// [`crate::account::ConnectionIdentity::pid`].
    pub fn with_identity(mut self, identity: crate::account::ConnectionIdentity) -> Self {
        self.admitted = Some(identity);
        self
    }

    /// The player a request on `conn` acts for.
    fn acting_pid(&self, conn: Option<ConnId>) -> Option<i64> {
        match &self.admitted {
            // The World's messages are rendered by the dispatcher's copy of
            // this handler, whose own identity is empty: the connection's
            // player is the one its login recorded process-wide.
            Some(identity) => conn
                .and_then(crate::pes2021_world::player_of)
                .or_else(|| identity.pid()),
            None => match conn {
                Some(conn) => crate::bridge::selected_profile(conn).map(|p| wire_pid(p.0)),
                None => self.own.player().map(|p| wire_pid(p.0)),
            },
        }
    }

    fn club_key(&self) -> &'static str {
        club_key_of(self.title)
    }

    fn news_key(&self) -> &'static str {
        if self.title == Title::Pes2014 {
            PES2014_NEWS_KEY
        } else {
            NEWS_KEY
        }
    }

    pub fn club(&self, pid: i64) -> Option<Club> {
        self.store
            .get(pid, self.club_key())
            .map(|f| Club::from_fields(&f))
    }

    pub(crate) fn keep(&self, pid: i64, club: &Club) {
        let mut club = club.clone();
        if let Some(name) = in_flight().names.get(&pid) {
            club.owner = name.clone();
        }
        if !self.store.save(pid, self.club_key(), club.to_fields()) {
            tracing::warn!(pid, "a Master League club could not be kept");
        }
    }

    fn comments(&self, pid: i64) -> Vec<Comment> {
        self.store
            .get(pid, self.news_key())
            .map(|f| comments_from_fields(&f))
            .unwrap_or_default()
    }

    /// Every club, by player.
    fn clubs(&self) -> Vec<(i64, Club)> {
        self.store
            .records(self.club_key())
            .into_iter()
            .map(|(pid, f)| (pid, Club::from_fields(&f)))
            .collect()
    }

    /// Say that `pid` is in a Master League match: its result is booked to the
    /// club when it arrives, or now if it already did. PES 2011 to PES 2013
    /// say it with `CMD_SEND_ML_GAMEPLAYERS`; PES 2014 does not send that and
    /// says it with the pre-match `CMD_GET_ML_CAPACITY_BONUS_LIST`
    /// ([`crate::pes2014_ml`]).
    pub fn expect_match(&self, pid: i64) {
        let held = in_flight().results.remove(&pid);
        in_flight().playing.insert(pid);
        if let Some(result) = held {
            self.book_result(pid, &result);
        }
    }

    /// Book a match result for `pid`, if that player was in a Master League
    /// match. See the module note.
    fn book_result(&self, pid: i64, message: &Message) {
        let Message::MatchResult {
            winner,
            reason,
            score,
            home,
            away,
            ..
        } = message
        else {
            return;
        };
        if !in_flight().playing.remove(&pid) {
            return;
        }
        let side = if home.map(|p| wire_pid(p.0)) == Some(pid) {
            Side::Home
        } else if away.map(|p| wire_pid(p.0)) == Some(pid) {
            Side::Away
        } else {
            return;
        };
        // A match that never produced a result books nothing.
        if matches!(reason, MatchEndReason::Abnormal) {
            return;
        }
        let Some(mut club) = self.club(pid) else {
            return;
        };
        let (h, a) = (i64::from(score.home), i64::from(score.away));
        let outcome = match winner {
            None => std::cmp::Ordering::Equal,
            Some(w) if *w == side => std::cmp::Ordering::Greater,
            Some(_) => std::cmp::Ordering::Less,
        };
        match side {
            Side::Home => club.book(h, a, outcome),
            Side::Away => club.book(a, h, outcome),
        }
        self.keep(pid, &club);
        in_flight().unsaved.insert(pid);
    }
}

fn error(request: &KvMessage, code: &str) -> KvMessage {
    let mut r = envelope::reply_to(request, ResultCode::NoErr);
    r.set_text(envelope::RESULT, code);
    r
}

impl ContextHandler for Pes2013MlHandler {
    fn context(&self) -> Context {
        Context::Menu
    }

    fn commands(&self) -> &'static [&'static str] {
        if self.enabled {
            commands_of(self.title)
        } else {
            &[]
        }
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        (self.enabled && commands_of(self.title).contains(&command)).then(|| {
            if command == "CMD_GET_ML_COMPE_PRIZE" {
                Fidelity::Partial
            } else {
                Fidelity::Full
            }
        })
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !self.enabled || !commands_of(self.title).contains(&command) {
            return None;
        }
        // Every Master League request carries the player's own pid, and the
        // club is the selected player's whatever that says. A connection that
        // has not selected one has no club to act on. Chosen: `ERR_REFUSED`,
        // this era's general refusal, since no retail client reaches Master
        // League before selecting a player.
        let Some(pid) = self.acting_pid(None) else {
            return Some(envelope::reply_to(request, ResultCode::Refused));
        };
        // Reads the client also makes about another player's club name it by
        // `pid` (`0x68dbe0`, `0x68d800`); anything that changes a club is the
        // asker's own.
        let about = request.num("pid").unwrap_or(pid);
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        let target = request.num("gameplayer_id");
        let mut club = self.club(pid);
        let before = club.clone();
        match command {
            "CMD_JOIN_ML_MODE" | "CMD_LEAVE_ML_MODE" => {}
            "CMD_SEND_ML_GAMEPLAYERS" => {
                self.expect_match(pid);
                club = self.club(pid);
            }
            c if c.starts_with(NEWS_COMMENT_PREFIX) || c == BARE_NEWS_COMMENT => {
                let kind = if self.title == Title::Pes2014 {
                    comment_kind_2014(c)?
                } else {
                    comment_kind(c)?
                };
                let about_what = match c {
                    "CMD_SET_ML_NEWS_COMMENT_BUY" | "CMD_SET_ML_NEWS_COMMENT_SELL" => target,
                    "CMD_SET_ML_NEWS_COMMENT_COMPE_CHAMP" => request.num("compe_id"),
                    _ => None,
                };
                // Ids only grow, across every player, so the feed sorts by
                // them and two comments never share one.
                let newest = self
                    .store
                    .records(self.news_key())
                    .iter()
                    .flat_map(|(_, f)| comments_from_fields(f))
                    .map(|c| c.id)
                    .max()
                    .unwrap_or(0);
                let mut mine = self.comments(pid);
                mine.push(Comment {
                    id: (newest + 1).max(now()),
                    kind: kind.to_string(),
                    text: about_what.map(|n| n.to_string()).unwrap_or_default(),
                    comment: request.text("comment").unwrap_or("").to_string(),
                });
                let excess = mine.len().saturating_sub(NEWS_KEPT);
                mine.drain(..excess);
                if !self
                    .store
                    .save(pid, self.news_key(), comments_to_fields(&mine))
                {
                    tracing::warn!(pid, "a Master League comment could not be kept");
                }
            }
            "CMD_GET_ML_MYTEAM" => match &club {
                Some(club) => {
                    reply.set_record("myteam", myteam_record(club, self.title));
                }
                None => return Some(error(request, "ERR_NOTFOUND")),
            },
            "CMD_CREATE_ML_MYTEAM" => {
                let mut new = Club::of(
                    self.title,
                    request.text("team_name").unwrap_or("").to_string(),
                    request.text("team_name_short").unwrap_or("").to_string(),
                    request.num("base_team_id").unwrap_or(0),
                );
                new.remember("TEAM_CREATE");
                club = Some(new);
            }
            "CMD_RESET_ML_MYTEAM" => {
                if let Some(c) = club.as_mut() {
                    c.reset(self.title);
                }
            }
            "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST" => {
                let squad = self.club(about).map(|c| c.squad).unwrap_or_default();
                reply.set_num("player_list_num", squad.len() as i64);
                reply.set_list(
                    "player_list",
                    squad.iter().map(|p| squad_entry(p, self.title)).collect(),
                );
                reply.set_num(
                    "active_user_num",
                    self.store.records(self.club_key()).len() as i64,
                );
            }
            "CMD_GET_ML_MYTEAM_PLAYER_RATING" => {
                let squad = club.as_ref().map(|c| c.squad.clone()).unwrap_or_default();
                reply.set_num("rating_num", squad.len() as i64);
                let list = squad
                    .iter()
                    .map(|p| {
                        let mut e = KvMessage::new();
                        e.set_num("gameplayer_id", p.gameplayer_id);
                        e.set_num("rating", p.rating);
                        e
                    })
                    .collect();
                reply.set_list("rating_list", list);
            }
            "CMD_GET_ML_MARKET_CHECKLIST" => {
                let ids = club
                    .as_ref()
                    .map(|c| c.checklist.clone())
                    .unwrap_or_default();
                reply.set_num("gameplayer_list_num", ids.len() as i64);
                let list = ids
                    .iter()
                    .map(|id| {
                        let mut e = KvMessage::new();
                        e.set_num("gameplayer_id", *id);
                        market_fields(&mut e, self.title, *id);
                        e.set_num("contract_price", CONTRACT_PRICE);
                        e
                    })
                    .collect();
                reply.set_list("gameplayer_list", list);
                reply.set_num("total_gameplayer_num", ids.len() as i64);
            }
            "CMD_ADD_ML_MARKET_CHECKLIST" | "CMD_DELETE_ML_MARKET_CHECKLIST" => {
                if let (Some(c), Some(id)) = (club.as_mut(), target) {
                    c.checklist.retain(|x| *x != id);
                    if command == "CMD_ADD_ML_MARKET_CHECKLIST" {
                        c.checklist.push(id);
                    }
                }
            }
            "CMD_SET_ML_MYTEAM_BASE" => {
                if let (Some(c), Some(base)) = (club.as_mut(), request.num("base_team_id")) {
                    c.base_team_id = base;
                }
            }
            "CMD_SET_ML_MYTEAM_NAME" => {
                if let Some(c) = club.as_mut() {
                    if let Some(n) = request.text("team_name") {
                        c.name = n.to_string();
                    }
                    if let Some(n) = request.text("team_name_short") {
                        c.name_short = n.to_string();
                    }
                    c.remember("TEAM_NAME");
                }
            }
            "CMD_SET_ML_MYTEAM_UNIFORMNUMBER" => {
                if let Some(c) = club.as_mut() {
                    for e in request.list("no_list").unwrap_or_default() {
                        if let (Some(id), Some(no)) =
                            (e.num("gameplayer_id"), e.num("uniform_number"))
                        {
                            if let Some(p) = c.squad.iter_mut().find(|p| p.gameplayer_id == id) {
                                p.uniform_number = no;
                            }
                        }
                    }
                }
            }
            "CMD_GET_ML_TRADE_PLAYER" => {
                let price = target.map_or(PRICE, |id| price_for_title(self.title, id));
                let mut t = KvMessage::new();
                t.set_num("market_price", price);
                t.set_num_array("contract_price_list", &[CONTRACT_PRICE; 3]);
                t.set_num("base_price", price);
                t.set_num("contract_price_base", CONTRACT_PRICE);
                t.set_num("owner_num", 1);
                t.set_num(
                    "active_team_num",
                    self.store.records(self.club_key()).len() as i64,
                );
                t.set_num("games", 0);
                t.set_num("rating_avg", 0);
                reply.set_record("trade_player", t);
            }
            // The refusals are names from each command's own list
            // (`command-errors.txt`); which of them the client gives a dialog
            // of its own is only partly read (`docs/pes2013-live-commands.md`:
            // trade stopped, insufficient funds and competition entry; the
            // rest refresh the club). SEAM: `ERR_TRADE_STOP` (no trade window
            // is ever closed) and `ERR_COMPE_ENTRY` (no Master League
            // competition is offered) are never sent, and `ERR_OVEREXTEND`
            // waits for contracts to be kept per player.
            "CMD_BUY_ML_MARKET_GAMEPLAYER" => {
                let Some(c) = club.as_mut() else {
                    return Some(error(request, "ERR_NOTFOUND"));
                };
                let t = now();
                let contract = contract_price_for(self.title);
                let price = target.map_or(PRICE, |id| price_for_title(self.title, id));
                if c.signings_left(t) == 0 {
                    return Some(error(request, "ERR_ENABLE_BUY_NUM"));
                }
                if c.squad.len() >= squad_max(self.title) {
                    return Some(error(request, "ERR_TEAM_MEMBER_FULL"));
                }
                // PES 2014 has no funds to spend: the funds field is the
                // club's total capacity, a signing adds the player's cost to
                // what the squad costs and the limit is the capacity itself.
                let by_capacity = self.title == Title::Pes2014;
                if by_capacity {
                    let held =
                        target.is_some_and(|id| c.squad.iter().any(|p| p.gameplayer_id == id));
                    if !held && c.squad_cost(self.title) + price > c.funds {
                        return Some(error(request, "ERR_OVER_COST_LIMIT"));
                    }
                } else if c.funds < price + contract {
                    return Some(error(request, "ERR_INSUFFICIENT_FUNDS"));
                }
                if let Some(id) = target {
                    if !c.squad.iter().any(|p| p.gameplayer_id == id) {
                        let no = (1..=99)
                            .find(|n| !c.squad.iter().any(|p| p.uniform_number == *n))
                            .unwrap_or(99);
                        c.squad.push(Player {
                            gameplayer_id: id,
                            uniform_number: no,
                            rating: 0,
                            games: 0,
                        });
                        if !by_capacity {
                            c.funds -= price + contract;
                        }
                        c.purchases += 1;
                        c.note_signing(t, id);
                        c.note_trade(false, id, price);
                        c.remember("BUY");
                    }
                }
                reply.set_num("market_price", price);
                reply.set_num("contract_price", contract);
                reply.set_num("enable_buy_num", c.signings_left(t));
                reply.set_num("team_funds", c.funds);
                if self.title == Title::Pes2011 {
                    reply.set_num("trade_rate", 0);
                }
            }
            "CMD_SELL_ML_MARKET_GAMEPLAYER" => {
                let Some(c) = club.as_mut() else {
                    return Some(error(request, "ERR_DATANOTFOUND"));
                };
                let t = now();
                let price = target.map_or(PRICE, |id| price_for_title(self.title, id));
                if let Some(id) = target {
                    if !c.squad.iter().any(|p| p.gameplayer_id == id) {
                        return Some(error(request, "ERR_DATANOTFOUND"));
                    }
                    if c.squad.len() <= SQUAD_MIN {
                        return Some(error(request, "ERR_TEAM_MEMBER_LACK"));
                    }
                    c.squad.retain(|p| p.gameplayer_id != id);
                    if self.title != Title::Pes2014 {
                        c.funds += price;
                    }
                    c.refund_signing(t, id);
                    c.note_trade(true, id, price);
                    c.remember("SELL");
                }
                reply.set_num("market_price", price);
                reply.set_num("enable_buy_num", c.signings_left(t));
                reply.set_num("team_funds", c.funds);
                if self.title == Title::Pes2011 {
                    reply.set_num("trade_rate", 0);
                }
            }
            "CMD_EXTEND_ML_MARKET_GAMEPLAYER" => {
                let Some(c) = club.as_mut() else {
                    return Some(error(request, "ERR_NOTFOUND"));
                };
                if target.is_some_and(|id| !c.squad.iter().any(|p| p.gameplayer_id == id)) {
                    return Some(error(request, "ERR_NOTFOUND"));
                }
                if c.funds < CONTRACT_PRICE {
                    return Some(error(request, "ERR_INSUFFICIENT_FUNDS"));
                }
                c.funds -= CONTRACT_PRICE;
                reply.set_num("contract_price", CONTRACT_PRICE);
                reply.set_num("team_funds", c.funds);
            }
            "CMD_SET_ML_MYTEAM_PLAYER_RATING" => {
                if let Some(c) = club.as_mut() {
                    for e in request.list("rating_list").unwrap_or_default() {
                        if let (Some(id), Some(r)) = (e.num("gameplayer_id"), e.num("rating")) {
                            if let Some(p) = c.squad.iter_mut().find(|p| p.gameplayer_id == id) {
                                p.rating = r;
                                p.games += 1;
                            }
                        }
                    }
                }
            }
            // Only comments are posted by players; see the module note on the
            // regular list.
            "CMD_GET_ML_NEWS_LIST" => {
                let mut list: Vec<(i64, Comment, String)> = Vec::new();
                if request.text("news_type") != Some("REGULAR") {
                    for (author, fields) in self.store.records(self.news_key()) {
                        let name = self.club(author).map(|c| c.name).unwrap_or_default();
                        list.extend(
                            comments_from_fields(&fields)
                                .into_iter()
                                .map(|c| (author, c, name.clone())),
                        );
                    }
                }
                list.sort_by_key(|e| std::cmp::Reverse(e.1.id));
                list.truncate(COMMENT_NEWS_MAX);
                reply.set_num("news_list_num", list.len() as i64);
                let entries = list
                    .into_iter()
                    .map(|(author, c, name)| {
                        let mut e = KvMessage::new();
                        e.set_num("id", c.id);
                        e.set_text("news_type", "COMMENT");
                        e.set_text("news_kind", &c.kind);
                        e.set_text("text", &c.text);
                        e.set_text("comment", &c.comment);
                        e.set_text("name", &name);
                        e.set_num("pid", author);
                        e
                    })
                    .collect();
                reply.set_list("news_list", entries);
            }
            // PES 2011's Master League game plan (READ, parser `0x56f950`):
            // `ERR_DATANOTFOUND` is the answer for a player who has not set
            // one, and any result but that or NOERR ends the mode with the
            // generic error (OBSERVED with ERR_REFUSED). NOERR carries
            // `gameplan_data_size` 1060 and `gameplan_data` as 2120 hex
            // characters, as `CMD_SET_ML_GAMEPLAN` sends them (`0x56e190`).
            "CMD_GET_ML_GAMEPLAN" => {
                let saved = self
                    .store
                    .get(pid, GAMEPLAN_KEY)
                    .and_then(|f| f.into_iter().find(|(k, _)| k == "data").map(|(_, v)| v))
                    .filter(|d| d.len() as i64 == 2 * GAMEPLAN_BYTES);
                match saved {
                    Some(data) => {
                        reply.set_num("gameplan_data_size", GAMEPLAN_BYTES);
                        reply.set_text("gameplan_data", &data);
                    }
                    None => {
                        reply.set_text(envelope::RESULT, "ERR_DATANOTFOUND");
                    }
                }
            }
            "CMD_SET_ML_GAMEPLAN" => {
                if let Some(data) = request
                    .text("gameplan_data")
                    .filter(|d| d.len() as i64 == 2 * GAMEPLAN_BYTES)
                    .filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    if !self.store.save(
                        pid,
                        GAMEPLAN_KEY,
                        vec![("data".to_string(), data.to_string())],
                    ) {
                        tracing::warn!(pid, "a Master League game plan could not be kept");
                    }
                }
            }
            // Every field is optional in PES 2011's reader (`0x64de60`, READ),
            // so the bare result serves. SEAM: the Master League divisions'
            // promotion points and next update are not modelled.
            // PES 2011 and PES 2012's Division Data. READ (PES 2011's reader
            // `0x64de60`, every field optional): `up_point` and `down_point`,
            // the points to go up and the floor to stay, `up_rank`,
            // `down_rank`, the club's `rank` in its division (key built at run
            // time from "rank", "." and "rank": `rank.rank`, OBSERVED: with it the
            // promotion text below goes away), and
            // `next_update_date` in unix seconds. READ (the dialog, `0x69d1f0`):
            // a rank at or above `up_rank` says "Now in a Promotion Spot!" and
            // one at or below `down_rank` warns of relegation. Divisions here
            // follow points alone, so no rank promotes (`up_rank` 0) and none
            // relegates (`down_rank` past the last club), and the next update
            // is now (CHOSEN).
            "CMD_GET_ML_DIVISION" => {
                let points = club.as_ref().map_or(0, |c| c.record.point);
                let floors = crate::pes2013_division::ML_DIVISION_FLOORS;
                let up = floors.iter().copied().find(|f| points < *f).unwrap_or(0);
                let down = floors.iter().copied().rfind(|f| points >= *f).unwrap_or(0);
                let division = crate::pes2013_division::ml_division(points);
                let rivals: Vec<i64> = self
                    .clubs()
                    .into_iter()
                    .map(|(_, c)| c.record.point)
                    .filter(|p| crate::pes2013_division::ml_division(*p) == division)
                    .collect();
                let mut rank = KvMessage::new();
                rank.set_num("rank", rank_of(&rivals, points));
                reply.set_num("up_point", up);
                reply.set_num("down_point", down);
                reply.set_num("up_rank", 0);
                reply.set_num("down_rank", rivals.len() as i64 + 1);
                reply.set_record("rank", rank);
                reply.set_num("next_update_date", now());
            }
            // Asked by PES 2011 and PES 2012 on entering the Master League
            // home with a club; any result but NOERR raises the error dialog
            // (OBSERVED, PES 2011). READ (PES 2011's reader `0x64d720`):
            // `is_update` text, "YES" for a change, and `div_before` and
            // `div_after` as division names. Divisions follow points and are
            // not run as seasons, so there is never a change to report.
            "CMD_GET_ML_DIVISIONUPDATE" => {
                let division = club
                    .as_ref()
                    .map_or(5, |c| crate::pes2013_division::ml_division(c.record.point));
                let name = ML_DIVISIONS[usize::from(5 - division)];
                reply.set_text("is_update", "NO");
                reply.set_text("div_before", name);
                reply.set_text("div_after", name);
            }
            // Every field is optional in its reader (`0x68b920`), so a player
            // without a club gets the bare result.
            "CMD_GET_ML_MYRANKING" => {
                // A club that has not played has no place yet.
                if let Some(own) = club.as_ref().filter(|c| c.played()) {
                    let all: Vec<_> = self
                        .clubs()
                        .into_iter()
                        .filter(|(_, c)| c.played())
                        .collect();
                    let total = all.len() as i64;
                    let power: Vec<i64> = all.iter().map(|(_, c)| c.team_power()).collect();
                    let funds: Vec<i64> = all.iter().map(|(_, c)| c.funds).collect();
                    let points: Vec<i64> = all.iter().map(|(_, c)| c.record.point).collect();
                    reply.set_num("teampower_rank", rank_of(&power, own.team_power()));
                    reply.set_num("teampower_total_rank_num", total);
                    reply.set_num("teamfunds_rank", rank_of(&funds, own.funds));
                    reply.set_num("teamfunds_total_rank_num", total);
                    reply.set_num("rating_rank", rank_of(&points, own.record.point));
                    reply.set_num("rating_total_rank_num", total);
                }
                // The day the summary is for, unix seconds (READ, PES 2011's
                // `0x64d160`); without it the client shows 01/01/1970.
                reply.set_num("date", now());
            }
            "CMD_GET_ML_MATCHRECORD" => {
                if let Some(c) = self.club(about) {
                    let r = &c.record;
                    let mut m = KvMessage::new();
                    m.set_num("win_num", r.win);
                    m.set_num("lose_num", r.lose);
                    m.set_num("draw_num", r.draw);
                    reply.set_record("match_record", m);
                    reply.set_num("consecutive_win", r.streak);
                    reply.set_num("consecutive_win_record", r.best_streak);
                    // Averages times 100, as the reader takes them.
                    let played = r.win + r.draw + r.lose;
                    let avg = |goals: i64| if played == 0 { 0 } else { goals * 100 / played };
                    reply.set_num("avr_get_goal", avg(r.goals_for));
                    reply.set_num("avr_loss_goal", avg(r.goals_against));
                }
            }
            // OBSERVED: the competition prize scene (`0x678220`, request at
            // `+0x188`, `svrtype` and `pid` only) reads the reply with
            // `0x677eb0`, every field required: `prize` and `team_funds`
            // (u32; the funds go into the club's cache, `[0x16ea008]+0x5a0`),
            // `compe_result` (table 0x16), `compe_name` and `my_pre_rank`
            // (i32). A missing field or an error refetches the club and ends
            // the mode with the fatal dialog `0x1fb00d2`.
            // SEAM: no Master League competition is offered (their lists are
            // empty, `crate::pes2013_compe`), so there is no prize: 0, the
            // club's own funds, `NON`, no name, rank 0.
            "CMD_GET_ML_COMPE_PRIZE" => {
                reply.set_num("prize", 0);
                reply.set_num("team_funds", club.as_ref().map_or(0, |c| c.funds));
                reply.set_text("compe_result", "NON");
                reply.set_text("compe_name", "");
                reply.set_num("my_pre_rank", 0);
            }
            "CMD_GET_ML_MATCHEXPENSE" => {
                reply.set_num(
                    "expense",
                    club.as_ref().map_or(0, |c| WAGE * c.squad.len() as i64),
                );
            }
            "CMD_GET_ML_MATCHINCOME_INFO" => {
                if let Some(c) = &club {
                    reply.set_num("income", c.last_income);
                    reply.set_num("prize_income", 0);
                    reply.set_num("yellowcard_count", 0);
                    reply.set_num("redcard_count", 0);
                    reply.set_num("purchase_count", c.last_purchases);
                    reply.set_num("team_funds", c.funds);
                    reply.set_num("fb_bonus", 0);
                    reply.set_num("derby_income", 0);
                    // PES 2011's reader (`0x64f180`) requires these seven, all
                    // unsigned, under its own names (READ); failing it, the
                    // client asks for its club and then shows "An error has
                    // occurred." (OBSERVED). PES 2012's reader is not read, and
                    // the extra keys cost a client that does not read them
                    // nothing.
                    if matches!(self.title, Title::Pes2011 | Title::Pes2012) {
                        reply.set_num("fee", 0);
                        reply.set_num("prize", 0);
                        reply.set_num("yellowcard_cnt", 0);
                        reply.set_num("redcard_cnt", 0);
                        reply.set_num("purchase_cnt", c.last_purchases.max(0));
                        // READ, PES 2012 (`0x6aa670`) and PES 2011's second
                        // reader: the card counts under these names.
                        reply.set_num("now_yellow_card_count", 0);
                        reply.set_num("now_red_card_count", 0);
                    }
                }
            }
            // The market side PES 2011 and PES 2012 send over the lobby
            // connection. Reader details are in the module's `ml_document`
            // note for the lists, and here for the rest.
            //
            // READ, PES 2011 `0x60ee80` and PES 2012 `0x6ad640`: the reply to
            // `CMD_REQWATCH_ML_MARKET_PRICE` needs `price` (u32), the price
            // the confirm dialog shows, and PES 2012 also `contract_price[0..3]`;
            // `ERR_COMPE_ENTRY` is its one named refusal. `CMD_ACK_ML_MARKET_PRICE`
            // is a bare acknowledgement.
            "CMD_REQWATCH_ML_MARKET_PRICE" => {
                reply.set_num(
                    "price",
                    target.map_or(PRICE, |id| price_for_title(self.title, id)),
                );
                if self.title == Title::Pes2012 {
                    reply.set_num_array("contract_price", &[CONTRACT_PRICE; 3]);
                }
            }
            "CMD_ACK_ML_MARKET_PRICE" => {}
            // READ, `0x611c30` (PES 2011) and the same keys in PES 2012:
            // `trade_history_num` and per trade `date`, `gameplayer_id`,
            // `trade_type` (`SELL`, anything else is a signing),
            // `gameplayer_sell_price` and `gameplayer_buy_price`, all
            // required. The client lists them in reverse of the order sent
            // (the loop at `0x611f00` walks the received vector from its
            // end), so they go oldest first (INFERRED: a history reads
            // newest first). CHOSEN: both prices are the trade's price, since
            // a player's price never moves.
            "CMD_GET_ML_TRADEHISTORY" => {
                let trades = club.as_ref().map(|c| c.trades.clone()).unwrap_or_default();
                reply.set_num("trade_history_num", trades.len() as i64);
                let list = trades
                    .iter()
                    .map(|t| {
                        let mut e = KvMessage::new();
                        e.set_num("date", t.date);
                        e.set_num("gameplayer_id", t.gameplayer_id);
                        e.set_text("trade_type", if t.sold { "SELL" } else { "BUY" });
                        e.set_num("gameplayer_sell_price", t.price);
                        e.set_num("gameplayer_buy_price", t.price);
                        e
                    })
                    .collect();
                reply.set_list("trade_history", list);
            }
            // READ, PES 2011 `0x6457e0`: `myteam_history_num` and per point
            // `history_id`, `division`, `team_resource` and `date`, each 0
            // when missing, charted as the club's assets over the day, week
            // or month the request's `type` names. SEAM: no series of the
            // club's assets is kept, so the chart is empty.
            "CMD_GET_ML_MYTEAM_HISTORY" => {
                reply.set_num("myteam_history_num", 0);
                reply.set_list("myteam_history", Vec::new());
            }
            // READ, PES 2011 `0x618840` and PES 2012: `rlist_num` and per
            // match its date, mode, players, teams and scores. SEAM: matches
            // are booked to the record only, not kept one by one, so the
            // list is empty.
            "CMD_GET_ML_GAMERESULTS" => {
                reply.set_num("rlist_num", 0);
                reply.set_list("rlist", Vec::new());
            }
            "CMD_GET_ML_MARKET_PRICERANKING"
            | "CMD_GET_ML_MARKET_GAINRANKING"
            | "CMD_GET_ML_MARKET_POPULARRANKING"
            | "CMD_GET_ML_MARKET_GAMEPLAYERPRICEHISTORY"
            | "CMD_GET_ML_RANKING"
            | "CMD_GET_ML_RANKING_BYID"
            | "CMD_GET_ML_DIVISIONRANKING"
            | "CMD_GET_ML_DIVISIONRANKING_BYID"
            | "CMD_SEARCH_ML"
            | "CMD_SEARCH_ML_ALL"
            | "CMD_SEARCH_ML_LEAGUE"
            | "CMD_SEARCH_ML_NATIONAL" => {
                let field = |k: &str| {
                    request
                        .text(k)
                        .map(str::to_string)
                        .or_else(|| request.num(k).map(|n| n.to_string()))
                };
                let me = request.num("target_pid").or(Some(about));
                ml_document(&self.store, self.title, command, me, &field, &mut reply);
            }
            // READ, PES 2011 `0x6453e0` and PES 2012 `0x6a0840`/`0x6a09d0`: the
            // request names a past point (`history_type` DAY, WEEK or MONTH
            // and `history_id` or `date`) and the reply is `player_list_num`
            // and `player_list[i].gameplayer_id`. SEAM: no past squads are
            // kept, so every point answers with the club's present squad.
            "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST_OLD" => {
                let squad = self.club(about).map(|c| c.squad).unwrap_or_default();
                reply.set_num("player_list_num", squad.len() as i64);
                reply.set_list(
                    "player_list",
                    squad.iter().map(|p| squad_entry(p, self.title)).collect(),
                );
            }
            // READ, PES 2011 `0x647810` (reply keys at `0x1311e40`) and PES
            // 2012 `0x6a1f09` (`0x14682c0`): `daily_event_num`,
            // `weekly_event_num`, `monthly_event_num` and one list for each,
            // `<period>_event_list[i]` with `event_date`, `title` and
            // `item_list[j].item_name`/`item_text`. SEAM: the periodic events
            // are the operator's to schedule and nothing here does, so all
            // three are empty.
            "CMD_GET_ML_REGULAREVENTLIST" => {
                for period in ["daily", "weekly", "monthly"] {
                    reply.set_num(&format!("{period}_event_num"), 0);
                    reply.set_list(&format!("{period}_event_list"), Vec::new());
                }
            }
            // READ, PES 2012 `0x638790`: `revision_param_list[i]` holds a
            // `team_type` and its six rating revisions. SEAM: Konami's
            // revisions are not known, so the list is empty and no style
            // changes a rating.
            "CMD_GET_ML_TEAM_TYPE_REVISION" => {
                reply.set_list("revision_param_list", Vec::new());
            }
            // READ, PES 2012 `0x633bb0`: `team_type`, one of [`TEAM_TYPES`];
            // `ERR_INVALIDARG` is the client's own name for another value.
            "CMD_SET_ML_MYTEAM_TYPE" => match request.text("team_type") {
                Some(t) if TEAM_TYPES.contains(&t) => {
                    if let Some(c) = club.as_mut() {
                        c.team_type = t.to_string();
                    }
                }
                _ => return Some(error(request, "ERR_INVALIDARG")),
            },
            "CMD_GET_ML_EVENTLIST" => {
                let history = self.club(about).map(|c| c.history).unwrap_or_default();
                reply.set_num("event_num", history.len() as i64);
                let list = history
                    .iter()
                    .rev()
                    .map(|h| {
                        let mut e = KvMessage::new();
                        e.set_num("event_date", h.date);
                        e.set_text("event_type", &h.kind);
                        e.set_text("title", &h.title);
                        e.set_list("item_list", Vec::new());
                        e
                    })
                    .collect();
                reply.set_list("event_list", list);
            }
            _ => return None,
        }
        if let Some(c) = club.filter(|c| before.as_ref() != Some(c)) {
            self.keep(pid, &c);
        }
        Some(reply)
    }

    /// Store what a request changed, through the World: the club when this
    /// request changed it or a match result did since it was last stored, a
    /// player's comments when this request posted one.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        let command = request.command()?;
        if !self.enabled || !commands_of(self.title).contains(&command) {
            return None;
        }
        let pid = self.acting_pid(Some(conn))?;
        let key = if command.starts_with(NEWS_COMMENT_PREFIX) || command == BARE_NEWS_COMMENT {
            self.news_key()
        } else if CHANGES_CLUB.contains(&command) || in_flight().unsaved.contains(&pid) {
            self.club_key()
        } else {
            return None;
        };
        let fields = self.store.get(pid, key)?;
        if key == self.club_key() {
            in_flight().unsaved.remove(&pid);
        }
        Some(Command::SaveProfileData {
            conn,
            key: key.to_string(),
            fields,
        })
    }

    /// Observes a result, or a player's name, on its way to a client; never
    /// renders anything.
    fn render_world_for(&self, conn: ConnId, message: &Message) -> Vec<KvMessage> {
        if !self.enabled {
            return Vec::new();
        }
        match message {
            Message::MatchResult { .. } => {
                if let Some(pid) = self.acting_pid(Some(conn)) {
                    if in_flight().playing.contains(&pid) {
                        self.book_result(pid, message);
                    } else {
                        in_flight().results.insert(pid, message.clone());
                    }
                }
            }
            Message::ProfileSelected { profile, name, .. } => {
                in_flight()
                    .names
                    .insert(wire_pid(profile.0), name.as_str().to_string());
            }
            _ => {}
        }
        Vec::new()
    }

    fn renders_per_connection(&self) -> bool {
        self.enabled
    }
}

/// Where PES 2013's Master League HTTP commands are served. Each has its own
/// url kind in `crate::gateinfo::PES2013_URL_KINDS`; the paths are this
/// project's.
pub const HTTP_PREFIX: &str = "/pes2013/ml/";
/// The same commands for PES 2012, under a path of their own so the reply can
/// take its client's shape. READ: PES 2012's command table (`CMD_COMMON_HTTP`,
/// 11 commands) sends the ranking, division ranking, market ranking and price
/// history commands over HTTP with these url kinds, and PES 2011's client has
/// no such kind at all, so its commands go over the lobby connection instead.
pub const HTTP_PREFIX_2012: &str = "/pes2012/ml/";

/// Clubs per page of `CMD_GET_ML_RANKING`. CHOSEN: the reader (`0x698590`)
/// takes as many as the list holds and pages on `start_index`.
pub const RANKING_PAGE: usize = 10;
/// Players in a market ranking. CHOSEN, for the same reason.
pub const MARKET_RANKING_LEN: usize = 20;
/// Players per page of a market search. CHOSEN: PES 2011's pager steps by the
/// number of players the last reply held and remembers the largest page seen
/// (READ, `0x6a2c20` and `0x6a2cc0`), so any size works.
pub const SEARCH_PAGE: usize = 10;

/// Every player id of `title`'s database that is on a team of its base game,
/// ascending. The market's universe: nothing else lists players by id.
fn market_universe(title: Title) -> Vec<i64> {
    let mut ids: Vec<i64> = rosters_of(title)
        .values()
        .flat_map(|r| r.iter().map(|(id, _)| *id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The reply fields of the Master League commands that ask the clubs as a
/// whole: rankings, the market's rankings, price history, and the market
/// search. They travel over HTTP in PES 2013 and PES 2012 and over the lobby
/// connection in PES 2011, with one set of rules, so one function writes them.
/// `me` is the club asked about (`pid`, or the asking player), `field` reads
/// the request's fields as text. Returns whether `command` is one of them.
///
/// - `CMD_GET_ML_RANKING` sends `start_index`, `order="ASC"` and
///   `rankall_kind` (`WIN`, `MATCH`, `TEAM_FUNDS`, `TEAM_POWER`, otherwise
///   `DIVISION_POINT`), built at `0x65ab60`. Its reader `0x698590` takes
///   `date`, `rank_list_num`, `total_rank_num` (u32) and per club `pid`,
///   `rank`, `base_team_id`, `team_resource`, `team_power`, `ml_rating`
///   (u32), `match_rec.win_num`/`draw_num`/`lose_num` and `con_win` (u16),
///   `name` and `team_name` (text). OBSERVED. Which rank `start_index` names
///   first is not read; CHOSEN, 1 is the top and 0 is taken as 1.
///   PES 2011's reader (`0x652a00`, `0x653370`) and PES 2012's take `date`,
///   `rank_list_num`, `total_rank_num` and per club `pid`, `rank`,
///   `base_team_id`, `division` (text, table `0x27`), `team_power` or
///   `team_resource`, `name` and `team_name`, PES 2012's also
///   `division_point`, `match_rec` and `con_win`; every field defaults to 0
///   when missing (READ). PES 2012 adds the kinds `THISWEEK_DIVISION_POINT`
///   and `LASTWEEK_DIVISION_POINT`; no week's points are kept, so both rank
///   by the league points (CHOSEN). `team_resource` is the club's assets
///   ([`Club::resource`], INFERRED) in the two older clients.
/// - `CMD_GET_ML_RANKING_BYID` (`rankall_kind`, `pid`) answers the page that
///   holds the club, and `ERR_NOTFOUND` for a club that has not played (both
///   clients name that result, READ).
/// - The market rankings share the reader `0x65e140`: `rank_list_num` (i32),
///   `date` (u32), and per player `gameplayer_id`, `market_price`,
///   `owner_num`, `market_price_this_week`, `market_price_last_week` (u32).
///   OBSERVED. PES 2011's (`0x615d00`, `0x616c90`, `0x617a50`) and PES 2012's
///   take the same names, each ranking only the fields of its own kind, and
///   rank ties by the price (the gain ranking by the weekly ratio). Prices
///   here never move (see [`PRICE`]), so all three order by how many clubs
///   own the player, most first.
/// - `CMD_GET_ML_MARKET_GAMEPLAYERHISTORY` (`gameplayer_id`) is read by
///   `0x694930`: `owner_num` and `history_num` (i32), `price_history`, and
///   `market_price`, `market_price_max`, `market_price_min` (i64). OBSERVED.
///   With no price movement there is no history to report. PES 2011 sends it
///   as `CMD_GET_ML_MARKET_GAMEPLAYERPRICEHISTORY` and reads `owner_num`,
///   `price_history_num` and `price_history[i]` (`0x60e280`); PES 2012 adds
///   `condition_rhythm[i]` beside `price_history[i]` (`0x6adb10`). READ.
/// - The market search (`CMD_SEARCH_ML`, `_ALL`, `_LEAGUE`, `_NATIONAL`)
///   answers with the market list reader's shape: `gameplayer_list_num`,
///   `gameplayer_list[i]` and `total_gameplayer_num` (READ, `0x60e5d0` and
///   `0x6ab090`; an entry missing any field is dropped). CHOSEN: the players
///   are the ones on the title's base-game teams; `_LEAGUE` and `_NATIONAL`
///   take the team named by `team_id` and `national` (INFERRED, the national
///   teams share the team id space); the name, position, height, age, foot,
///   rating and price filters of `CMD_SEARCH_ML` are not applied, because the
///   server holds no player attributes. SEAM: filling that in needs the
///   player database.
///
/// The rival rankings (`ML_RIVAL_RANK`: `_STATUS`, the ranking, `_LAST` and
/// `_BONUS`) are answered as a club that has not entered them. READ: the
/// status reader `0x664440` takes `is_first_login`, `is_rank_entry` and
/// `has_rank_last` as `TRUE`/other and `status` as one of `ENTRY`, `PENALTY`,
/// `INACTIVE`, `BEGINNER`, `LESS_RIVAL`, all optional; the ranking reader
/// `0x664d20` reads `rival_player_num`, `price_list`, `limit_time` and
/// `rank_list[{pid, rank, match_record{win_num, draw_num, lose_num}, name,
/// nick_name_id}]`; the bonus reader `0x6646d0` reads `income` and
/// `post_team_funds`. Without a url of this kind the club home showed "An
/// unexpected problem has occurred" on every entry (observed). CHOSEN: every
/// club is a `BEGINNER` with no rivals and no bonus; running the weekly
/// rankings themselves is a seam.
///
/// The division rankings (`ML_DIVISIONRANKING` and `_BYID`) are never sent by
/// PES 2013 for PC (READ, no code references either command's name,
/// `crate::pes2013_division`) and are read by PES 2011 (`0x651da0`) and PES
/// 2012: `date`, `rank_up`, `rank_down`, `rank_list_num`, `total_rank_num`,
/// `team_division` and per club `pid`, `rank`, `base_team_id`,
/// `match_rec.win_num`/`draw_num`/`lose_num`, `con_win`, `division_point`,
/// `name`, `team_name`; all default to 0 (READ). The request names the
/// division in `team_division` (`ML_DIVISION_5` to `ML_DIVISION_1`) or, for
/// `_BYID`, the club in `target_pid`. CHOSEN: the clubs of the division in
/// league points, with no promotion or relegation line (`rank_up` 0,
/// `rank_down` one past the last), and `_BYID` answers the page holding the
/// club.
///
/// `ML_MARKET_PLAYER_PARAM_SIZE` (PES 2013's HTTP spelling of the size command)
/// answers with the sizes of `crate::ml_player_params`'s file. PES 2012 asks
/// the lobby instead.
pub(crate) fn ml_document(
    store: &PlayerSettings,
    title: Title,
    command: &str,
    me: Option<i64>,
    field: &dyn Fn(&str) -> Option<String>,
    reply: &mut KvMessage,
) -> bool {
    let number = |k: &str| field(k).and_then(|v| v.trim().parse::<i64>().ok());
    let all_clubs: Vec<(i64, Club)> = store
        .records(club_key_of(title))
        .into_iter()
        .map(|(pid, f)| (pid, Club::from_fields(&f)))
        .collect();
    // A club that has not played takes no place in a ranking, so a new club
    // is not listed as a row of zero points tied for first. The market counts
    // every club's squad, and the asking club is found among all of them.
    let clubs: Vec<(i64, Club)> = all_clubs
        .iter()
        .filter(|(_, c)| c.played())
        .cloned()
        .collect();
    let owners = |id: i64| {
        all_clubs
            .iter()
            .filter(|(_, c)| c.squad.iter().any(|p| p.gameplayer_id == id))
            .count() as i64
    };
    match command {
        "CMD_GET_ML_RANKING" | "CMD_GET_ML_RANKING_BYID" => {
            let older = is_2011_or_2012(title);
            let kind = field("rankall_kind");
            let key = |c: &Club| -> i64 {
                match kind.as_deref() {
                    Some("WIN") => c.record.win,
                    Some("MATCH") => c.record.win + c.record.draw + c.record.lose,
                    Some("TEAM_FUNDS") if older => c.resource(),
                    Some("TEAM_FUNDS") => c.funds,
                    Some("TEAM_POWER") => c.team_power(),
                    _ => c.record.point,
                }
            };
            let values: Vec<i64> = clubs.iter().map(|(_, c)| key(c)).collect();
            let mut ordered: Vec<&(i64, Club)> = clubs.iter().collect();
            ordered.sort_by(|a, b| key(&b.1).cmp(&key(&a.1)).then(a.0.cmp(&b.0)));
            let first = if command == "CMD_GET_ML_RANKING_BYID" {
                let Some(at) = ordered.iter().position(|(pid, _)| Some(*pid) == me) else {
                    reply.set_text(envelope::RESULT, "ERR_NOTFOUND");
                    return true;
                };
                at / RANKING_PAGE * RANKING_PAGE + 1
            } else {
                number("start_index").unwrap_or(1).max(1) as usize
            };
            let page: Vec<KvMessage> = ordered
                .iter()
                .skip(first - 1)
                .take(RANKING_PAGE)
                .map(|(pid, c)| ranking_entry(*pid, c, rank_of(&values, key(c)), title))
                .collect();
            reply.set_num("date", now());
            reply.set_num("rank_list_num", page.len() as i64);
            reply.set_num("total_rank_num", clubs.len() as i64);
            reply.set_list("rank_list", page);
        }
        "CMD_GET_ML_DIVISIONRANKING" | "CMD_GET_ML_DIVISIONRANKING_BYID" => {
            let asked = field("team_division").and_then(|d| {
                ML_DIVISIONS
                    .iter()
                    .position(|n| *n == d)
                    .map(|i| 5 - i as u8)
            });
            let division = asked.unwrap_or_else(|| {
                all_clubs
                    .iter()
                    .find(|(pid, _)| Some(*pid) == me)
                    .map_or(5, |(_, c)| {
                        crate::pes2013_division::ml_division(c.record.point)
                    })
            });
            let mut ordered: Vec<&(i64, Club)> = clubs
                .iter()
                .filter(|(_, c)| crate::pes2013_division::ml_division(c.record.point) == division)
                .collect();
            ordered.sort_by(|a, b| b.1.record.point.cmp(&a.1.record.point).then(a.0.cmp(&b.0)));
            let values: Vec<i64> = ordered.iter().map(|(_, c)| c.record.point).collect();
            let first = if command == "CMD_GET_ML_DIVISIONRANKING_BYID" {
                let at = ordered
                    .iter()
                    .position(|(pid, _)| Some(*pid) == me)
                    .unwrap_or(0);
                at / RANKING_PAGE * RANKING_PAGE + 1
            } else {
                number("start_index").unwrap_or(1).max(1) as usize
            };
            let page: Vec<KvMessage> = ordered
                .iter()
                .skip(first - 1)
                .take(RANKING_PAGE)
                .map(|(pid, c)| ranking_entry(*pid, c, rank_of(&values, c.record.point), title))
                .collect();
            reply.set_num("date", now());
            reply.set_text("ml_division", ML_DIVISIONS[usize::from(5 - division)]);
            reply.set_text("team_division", ML_DIVISIONS[usize::from(5 - division)]);
            reply.set_num("rank_up", 0);
            reply.set_num("rank_down", ordered.len() as i64 + 1);
            reply.set_num("rank_list_num", page.len() as i64);
            reply.set_num("total_rank_num", ordered.len() as i64);
            reply.set_list("rank_list", page);
        }
        "CMD_GET_ML_MARKET_POPULARRANKING"
        | "CMD_GET_ML_MARKET_PRICERANKING"
        | "CMD_GET_ML_MARKET_GAINRANKING" => {
            let mut counted: Vec<(i64, i64)> = Vec::new();
            for (_, c) in &all_clubs {
                for p in &c.squad {
                    match counted.iter_mut().find(|(id, _)| *id == p.gameplayer_id) {
                        Some((_, n)) => *n += 1,
                        None => counted.push((p.gameplayer_id, 1)),
                    }
                }
            }
            counted.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            counted.truncate(MARKET_RANKING_LEN);
            reply.set_num("rank_list_num", counted.len() as i64);
            let list = counted
                .into_iter()
                .map(|(id, n)| {
                    let mut e = KvMessage::new();
                    e.set_num("gameplayer_id", id);
                    let price = price_for_title(title, id);
                    e.set_num("market_price", price);
                    e.set_num("owner_num", n);
                    e.set_num("market_price_this_week", price);
                    e.set_num("market_price_last_week", price);
                    e
                })
                .collect();
            reply.set_list("rank_list", list);
            reply.set_num("date", now());
        }
        "CMD_GET_ML_MARKET_GAMEPLAYERHISTORY" | "CMD_GET_ML_MARKET_GAMEPLAYERPRICEHISTORY" => {
            let id = number("gameplayer_id").unwrap_or(0);
            reply.set_num("owner_num", owners(id));
            if title == Title::Pes2011 {
                reply.set_num("price_history_num", 0);
            } else {
                reply.set_num("history_num", 0);
            }
            reply.set_num_array("price_history", &[]);
            if title == Title::Pes2012 {
                reply.set_num_array("condition_rhythm", &[]);
            }
            let price = price_for_title(title, id);
            reply.set_num("market_price", price);
            reply.set_num("market_price_max", price);
            reply.set_num("market_price_min", price);
        }
        "CMD_SEARCH_ML"
        | "CMD_SEARCH_ML_ALL"
        | "CMD_SEARCH_ML_LEAGUE"
        | "CMD_SEARCH_ML_NATIONAL" => {
            let mut ids: Vec<i64> = match command {
                "CMD_SEARCH_ML_LEAGUE" => team_ids(title, number("team_id")),
                "CMD_SEARCH_ML_NATIONAL" => team_ids(title, number("national")),
                _ => market_universe(title),
            };
            if field("order").as_deref() == Some("DESC") {
                ids.reverse();
            }
            let first = number("start_index").unwrap_or(1).max(1) as usize;
            let list: Vec<KvMessage> = ids
                .iter()
                .skip(first - 1)
                .take(SEARCH_PAGE)
                .map(|id| {
                    let mut e = KvMessage::new();
                    e.set_num("gameplayer_id", *id);
                    market_fields(&mut e, title, *id);
                    e.set_num("contract_price", CONTRACT_PRICE);
                    e.set_num("owner_num", owners(*id));
                    e
                })
                .collect();
            reply.set_num("gameplayer_list_num", list.len() as i64);
            reply.set_list("gameplayer_list", list);
            reply.set_num("total_gameplayer_num", ids.len() as i64);
        }
        // The size of the player parameter file, over HTTP in PES 2013 (the
        // client reads `file_size` and `uncompressed_file_size` as numbers; see
        // `crate::ml_player_params`). A title without the file says 0 and 0,
        // which the client takes as an empty list.
        "CMD_GET_ML_PLAYERPARAMSIZE" => {
            let (size, full) = crate::ml_player_params::file(title)
                .map_or((0, 0), |f| (f.file_size(), f.uncompressed));
            reply.set_num("file_size", size as i64);
            reply.set_num("uncompressed_file_size", full as i64);
        }
        "CMD_GET_ML_RIVAL_RANK_STATUS" => {
            reply.set_text("is_first_login", "FALSE");
            reply.set_text("is_rank_entry", "FALSE");
            reply.set_text("has_rank_last", "FALSE");
            reply.set_text("status", "BEGINNER");
        }
        "CMD_GET_ML_RIVAL_RANK" | "CMD_GET_ML_RIVAL_RANK_LAST" => {
            reply.set_num("rival_player_num", 0);
            reply.set_num("limit_time", 0);
            reply.set_num_array("price_list", &[]);
            reply.set_list("rank_list", Vec::new());
        }
        "CMD_GET_ML_RIVAL_RANK_BONUS" => {
            let funds = all_clubs
                .iter()
                .find(|(pid, _)| Some(*pid) == me)
                .map_or(0, |(_, c)| c.funds);
            reply.set_num("income", 0);
            reply.set_num("post_team_funds", funds);
        }
        _ => return false,
    }
    true
}

/// The reply record of one of the Master League's HTTP commands, for the
/// asset service to send as the body, or `None` for anything else. The
/// client POSTs the command's fields as a form whose `msg` names it
/// (OBSERVED for `CMD_GET_NICKNAME_COMPE`, `docs/pes2013-live-commands.md`
/// for the rest), and hands the body to the command's consumer as is. What
/// each reply holds is in [`ml_document`].
pub fn http_document(
    store: &PlayerSettings,
    path: &str,
    form: &[(String, String)],
) -> Option<String> {
    let (title, kind) = match path.strip_prefix(HTTP_PREFIX) {
        Some(kind) => (Title::Pes2013, kind),
        None => (Title::Pes2012, path.strip_prefix(HTTP_PREFIX_2012)?),
    };
    let field = |k: &str| form.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let command = match field("msg") {
        Some(msg) => msg,
        None => match kind {
            "ranking" => "CMD_GET_ML_RANKING".into(),
            "ranking_byid" => "CMD_GET_ML_RANKING_BYID".into(),
            "popularranking" => "CMD_GET_ML_MARKET_POPULARRANKING".into(),
            "priceranking" => "CMD_GET_ML_MARKET_PRICERANKING".into(),
            "gainranking" => "CMD_GET_ML_MARKET_GAINRANKING".into(),
            "gameplayerhistory" => "CMD_GET_ML_MARKET_GAMEPLAYERHISTORY".into(),
            "playerparamsize" => "CMD_GET_ML_PLAYERPARAMSIZE".into(),
            "rivalrank" => "CMD_GET_ML_RIVAL_RANK_STATUS".into(),
            "divisionranking" => "CMD_GET_ML_DIVISIONRANKING".into(),
            "divisionranking_byid" => "CMD_GET_ML_DIVISIONRANKING_BYID".into(),
            _ => return None,
        },
    };
    let me = field("pid")
        .or_else(|| field("target_pid"))
        .and_then(|v| v.trim().parse::<i64>().ok());
    let mut reply = KvMessage::new();
    reply.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    ml_document(store, title, &command, me, &field, &mut reply).then(|| reply.to_payload())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_signing_window_runs_monday_to_monday_utc() {
        // 2023-11-14 22:13 UTC, a Tuesday; the window began Monday the 13th.
        let (start, end) = signing_window(1_700_000_000);
        assert_eq!(start, 1_699_833_600);
        assert_eq!(end - start, 7 * 86_400);
        assert_eq!(signing_window(start), (start, end));
        assert_eq!(signing_window(end - 1), (start, end));
        assert_eq!(signing_window(end).0, end);
        // Agrees with the count a club keeps: a signing this window uses one.
        let mut c = Club::new("A".into(), "A".into(), 1);
        c.note_signing(1_700_000_000, 7);
        assert_eq!(c.signings_left(end - 1), WEEKLY_SIGNINGS - 1);
        assert_eq!(c.signings_left(end), WEEKLY_SIGNINGS);
    }

    use super::*;

    /// PES 2013 asks for the size of the player parameter file over HTTP, as a
    /// form naming the command, and reads two numbers.
    #[test]
    fn the_player_parameter_size_is_answered_over_http() {
        let store = PlayerSettings::default();
        let form = vec![
            ("msg".to_string(), "CMD_GET_ML_PLAYERPARAMSIZE".to_string()),
            ("pid".to_string(), "7".to_string()),
        ];
        let body = http_document(&store, "/pes2013/ml/playerparamsize", &form).expect("served");
        let reply = KvMessage::parse_payload(&body);
        let file = crate::ml_player_params::file(Title::Pes2013).unwrap();
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
        assert_eq!(reply.num("file_size"), Some(file.file_size() as i64));
        assert_eq!(
            reply.num("uncompressed_file_size"),
            Some(file.uncompressed as i64)
        );
        // The same without the form's `msg`, from the path alone.
        assert!(http_document(&store, "/pes2013/ml/playerparamsize", &[]).is_some());
    }

    /// The division rankings list only the asking club's division, ordered
    /// by points, and the club's skill level follows the same points.
    #[test]
    fn a_division_ranking_holds_the_clubs_of_one_division() {
        let store = PlayerSettings::default();
        let wins = |n: usize| {
            let mut c = Club::new(format!("W{n}"), "W".into(), 101);
            for _ in 0..n {
                c.book(1, 0, std::cmp::Ordering::Greater);
            }
            c
        };
        // 0 and 3 points are division 5, 15 and 18 division 4.
        for (pid, n) in [(1, 0), (2, 1), (3, 5), (4, 6)] {
            store.save(pid, CLUB_KEY, wins(n).to_fields());
        }
        let form = |pid: &str, msg: &str| {
            vec![
                ("pid".to_string(), pid.to_string()),
                ("msg".to_string(), msg.to_string()),
            ]
        };
        let ask = |pid: &str, msg: &str| {
            KvMessage::parse_payload(
                &http_document(&store, "/pes2013/ml/divisionranking", &form(pid, msg))
                    .expect("served"),
            )
        };
        let top = ask("3", "CMD_GET_ML_DIVISIONRANKING");
        assert_eq!(top.text("ml_division"), Some("ML_DIVISION_4"));
        let pids: Vec<_> = top
            .list("rank_list")
            .unwrap()
            .iter()
            .map(|e| e.num("pid").unwrap())
            .collect();
        assert_eq!(pids, [4, 3]);
        // Club 1 has not played: it asks from the bottom division but takes
        // no place in it.
        let bottom = ask("1", "CMD_GET_ML_DIVISIONRANKING_BYID");
        assert_eq!(bottom.text("ml_division"), Some("ML_DIVISION_5"));
        assert_eq!(bottom.num("total_rank_num"), Some(1));
        let rows = bottom.list("rank_list").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].num("pid"), rows[0].num("rank")),
            (Some(2), Some(1))
        );
        assert_eq!(
            myteam_record(&wins(5), Title::Pes2013).text("ml_skill_level"),
            Some("AMATEUR")
        );
        assert_eq!(
            myteam_record(&wins(0), Title::Pes2013).text("ml_skill_level"),
            Some("BEGINNER")
        );
    }

    #[test]
    fn a_club_survives_its_own_record() {
        let mut club = Club::new("Name, with comma".into(), "N:1".into(), 101);
        club.checklist = vec![3, 4];
        club.remember("TEAM_CREATE");
        club.book(2, 1, std::cmp::Ordering::Greater);
        assert_eq!(Club::from_fields(&club.to_fields()), club);
    }

    #[test]
    fn a_booked_match_moves_record_points_and_funds() {
        let mut club = Club::new("A".into(), "A".into(), 1);
        club.purchases = 2;
        club.book(3, 0, std::cmp::Ordering::Greater);
        club.book(1, 1, std::cmp::Ordering::Equal);
        club.book(0, 2, std::cmp::Ordering::Less);
        assert_eq!(
            (club.record.win, club.record.draw, club.record.lose),
            (1, 1, 1)
        );
        assert_eq!(club.record.point, 4);
        assert_eq!(club.record.best_streak, 1);
        let wages = 3 * WAGE * club.squad.len() as i64;
        assert_eq!(
            club.funds,
            START_FUNDS + WIN_INCOME + DRAW_INCOME + LOSS_INCOME - wages
        );
        assert_eq!((club.last_income, club.last_purchases), (LOSS_INCOME, 0));
    }

    #[test]
    fn the_rival_rankings_answer_every_command_of_their_kind() {
        let store = PlayerSettings::default();
        let form = |msg: &str| {
            vec![
                ("msg".to_string(), msg.to_string()),
                ("pid".to_string(), "1".to_string()),
            ]
        };
        let status = http_document(
            &store,
            "/pes2013/ml/rivalrank",
            &form("CMD_GET_ML_RIVAL_RANK_STATUS"),
        )
        .unwrap();
        assert!(status.contains("status=\"BEGINNER\""), "{status}");
        for msg in [
            "CMD_GET_ML_RIVAL_RANK",
            "CMD_GET_ML_RIVAL_RANK_LAST",
            "CMD_GET_ML_RIVAL_RANK_BONUS",
        ] {
            let doc = http_document(&store, "/pes2013/ml/rivalrank", &form(msg)).expect(msg);
            assert!(doc.contains("result=\"NOERR\""), "{msg}: {doc}");
        }
    }

    #[test]
    fn a_game_plan_is_not_found_until_set_then_returned() {
        let store = PlayerSettings::default();
        let own = crate::bridge::OwnConnection::default();
        own.set(ConnId(77));
        crate::bridge::note_selected(ConnId(77), pes_world::ProfileId(4242));
        let ml = Pes2013MlHandler::enabled(store).with_connection(own);
        let get = || {
            let mut r = KvMessage::new();
            r.set_text("msg", "CMD_GET_ML_GAMEPLAN");
            ml.answer(&r).unwrap()
        };
        assert_eq!(get().text("result"), Some("ERR_DATANOTFOUND"));
        let mut set = KvMessage::new();
        set.set_text("msg", "CMD_SET_ML_GAMEPLAN");
        set.set_num("gameplan_data_size", GAMEPLAN_BYTES);
        set.set_text("gameplan_data", &"0A".repeat(GAMEPLAN_BYTES as usize));
        assert_eq!(ml.answer(&set).unwrap().text("result"), Some("NOERR"));
        let got = get();
        assert_eq!(got.text("result"), Some("NOERR"));
        assert_eq!(got.num("gameplan_data_size"), Some(GAMEPLAN_BYTES));
        assert_eq!(got.text("gameplan_data").map(str::len), Some(2120));
    }

    /// PES 2011 reads the match income under its own names, every one
    /// required.
    #[test]
    fn pes2011_reads_the_match_income_under_its_own_names() {
        let store = PlayerSettings::default();
        let own = crate::bridge::OwnConnection::default();
        own.set(ConnId(79));
        crate::bridge::note_selected(ConnId(79), pes_world::ProfileId(4244));
        let ml = Pes2013MlHandler::enabled(store)
            .with_connection(own)
            .for_title(Title::Pes2011);
        let mut create = KvMessage::new();
        create.set_text("msg", "CMD_CREATE_ML_MYTEAM");
        create.set_num("base_team_id", 101);
        ml.answer(&create).unwrap();
        let mut ask = KvMessage::new();
        ask.set_text("msg", "CMD_GET_ML_MATCHINCOME_INFO");
        let reply = ml.answer(&ask).unwrap();
        for key in [
            "fee",
            "prize",
            "income",
            "yellowcard_cnt",
            "redcard_cnt",
            "purchase_cnt",
            "team_funds",
        ] {
            assert!(reply.num(key).is_some_and(|n| n >= 0), "{key}: {reply:?}");
        }
    }

    /// A club's squad comes from its own title's database: PES 2013's
    /// default squad is players PES 2012 does not have.
    #[test]
    fn a_new_club_is_given_its_own_titles_default_squad() {
        for title in [Title::Pes2011, Title::Pes2012, Title::Pes2013] {
            assert_eq!(roster_of(title, DEFAULT_SQUAD_TEAM).len(), 28, "{title:?}");
        }
        let store = PlayerSettings::default();
        let own = crate::bridge::OwnConnection::default();
        own.set(ConnId(78));
        crate::bridge::note_selected(ConnId(78), pes_world::ProfileId(4243));
        let ml = Pes2013MlHandler::enabled(store)
            .with_connection(own)
            .for_title(Title::Pes2012);
        let mut create = KvMessage::new();
        create.set_text("msg", "CMD_CREATE_ML_MYTEAM");
        create.set_text("team_name", "WEST MIDLANDS VILLAGE");
        create.set_num("base_team_id", 107);
        assert_eq!(ml.answer(&create).unwrap().text("result"), Some("NOERR"));
        let ids: Vec<i64> = ml
            .club(4243)
            .expect("a club")
            .squad
            .iter()
            .map(|p| p.gameplayer_id)
            .collect();
        let pes2012: Vec<i64> = roster_of(Title::Pes2012, DEFAULT_SQUAD_TEAM)
            .iter()
            .map(|p| p.gameplayer_id)
            .collect();
        assert_eq!(ids, pes2012);
        assert!(!ids.contains(&roster(DEFAULT_SQUAD_TEAM)[0].gameplayer_id));
    }

    #[test]
    fn every_comment_kind_is_in_the_clients_table() {
        for c in PES2013_ML_COMMANDS
            .iter()
            .filter(|c| c.starts_with(NEWS_COMMENT_PREFIX))
        {
            assert!(comment_kind(c).is_some(), "{c}");
        }
    }

    /// Ten signings a week, counted from Monday UTC; selling a player signed
    /// in the week gives his signing back, and selling any other does not.
    #[test]
    fn signings_are_counted_per_week_and_a_sale_refunds_that_weeks_signing() {
        // 2026-10-12 is a Monday; 2026-10-18 the Sunday after.
        let monday = 1_791_763_200;
        assert_eq!(week_of(monday), week_of(monday + 6 * 86_400 + 86_399));
        assert_ne!(week_of(monday), week_of(monday - 1));
        assert_ne!(week_of(monday), week_of(monday + 7 * 86_400));

        let mut club = Club::new("A".into(), "A".into(), 1);
        assert_eq!(club.signings_left(monday), WEEKLY_SIGNINGS);
        for id in 0..WEEKLY_SIGNINGS {
            club.note_signing(monday + id, 1_000 + id);
        }
        assert_eq!(club.signings_left(monday + 3 * 86_400), 0);
        // Sold: his signing comes back once, and only for him.
        assert!(club.refund_signing(monday, 1_003));
        assert!(!club.refund_signing(monday, 1_003));
        assert!(!club.refund_signing(monday, 5));
        assert_eq!(club.signings_left(monday), 1);
        // A new week starts with all ten, and a sale then refunds nothing
        // from the old one.
        let next = monday + 7 * 86_400;
        assert_eq!(club.signings_left(next), WEEKLY_SIGNINGS);
        assert!(!club.refund_signing(next, 1_000));
        club.note_signing(next, 2_000);
        assert_eq!(club.signed, vec![2_000]);
        assert_eq!(Club::from_fields(&club.to_fields()), club);
    }

    // ---- the market and the rankings, per title ----

    /// A handler for `title` whose connection `conn` is the player `pid`,
    /// with a created club.
    fn club_for(title: Title, conn: u64, pid: i32, store: &PlayerSettings) -> Pes2013MlHandler {
        let own = crate::bridge::OwnConnection::default();
        own.set(ConnId(conn));
        crate::bridge::note_selected(ConnId(conn), pes_world::ProfileId(pid));
        let ml = Pes2013MlHandler::enabled(store.clone())
            .with_connection(own)
            .for_title(title);
        let mut create = KvMessage::new();
        create.set_text("msg", "CMD_CREATE_ML_MYTEAM");
        create.set_text("team_name", "TESTERS");
        create.set_num("base_team_id", 101);
        ml.answer(&create).unwrap();
        ml
    }

    fn ask_ml(ml: &Pes2013MlHandler, command: &str, nums: &[(&str, i64)]) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text("msg", command);
        for (k, v) in nums {
            r.set_num(k, *v);
        }
        ml.answer(&r).expect(command)
    }

    /// A club that has played, so it takes a place in the rankings.
    fn play(ml: &Pes2013MlHandler, pid: i64, wins: i64) {
        let mut c = ml.club(pid).unwrap();
        for _ in 0..wins {
            c.book(2, 0, std::cmp::Ordering::Greater);
        }
        ml.keep(pid, &c);
    }

    /// Every key a market list entry needs, per title, from the readers
    /// `0x60e5d0` (PES 2011) and `0x6ab090` (PES 2012): one missing drops
    /// the entry.
    fn assert_market_entry(title: Title, e: &KvMessage, squad: bool) {
        let mut keys = vec![
            "gameplayer_id",
            "market_price",
            "market_price_old",
            "market_price_max",
            "market_price_min",
            "overall",
        ];
        match title {
            Title::Pes2011 => keys.push("trade_rate"),
            Title::Pes2012 => {
                keys.extend(["condition_rhythm", "owner_num"]);
                if !squad {
                    keys.push("contract_price");
                }
            }
            _ => {}
        }
        for k in keys {
            assert!(e.num(k).is_some(), "{title:?} {k}: {e:?}");
        }
        assert_eq!(e.text("is_trade_stop"), Some("NO"), "{title:?}");
    }

    #[test]
    fn the_market_search_and_checklist_carry_each_titles_required_keys() {
        for (title, conn, pid) in [
            (Title::Pes2011, 9_101, 9_101),
            (Title::Pes2012, 9_102, 9_102),
        ] {
            let ml = club_for(title, conn, pid, &PlayerSettings::default());
            for command in [
                "CMD_SEARCH_ML_ALL",
                "CMD_SEARCH_ML",
                "CMD_SEARCH_ML_LEAGUE",
                "CMD_SEARCH_ML_NATIONAL",
            ] {
                let reply = ask_ml(
                    &ml,
                    command,
                    &[("start_index", 1), ("team_id", 21), ("national", 21)],
                );
                let list = reply.list("gameplayer_list").expect(command);
                assert!(!list.is_empty(), "{title:?} {command}");
                assert_eq!(
                    reply.num("gameplayer_list_num"),
                    Some(list.len() as i64),
                    "{command}"
                );
                assert!(reply.num("total_gameplayer_num").unwrap() >= list.len() as i64);
                list.iter()
                    .for_each(|e| assert_market_entry(title, e, false));
            }
            // A page past the first starts further on and the total stays.
            let all = ask_ml(&ml, "CMD_SEARCH_ML_ALL", &[("start_index", 1)]);
            let next = ask_ml(&ml, "CMD_SEARCH_ML_ALL", &[("start_index", 11)]);
            assert_ne!(
                all.list("gameplayer_list").unwrap()[0].num("gameplayer_id"),
                next.list("gameplayer_list").unwrap()[0].num("gameplayer_id")
            );
            assert_eq!(
                all.num("total_gameplayer_num"),
                next.num("total_gameplayer_num")
            );
            // The checklist is the same reader.
            let id = all.list("gameplayer_list").unwrap()[0]
                .num("gameplayer_id")
                .unwrap();
            ask_ml(&ml, "CMD_ADD_ML_MARKET_CHECKLIST", &[("gameplayer_id", id)]);
            let checklist = ask_ml(&ml, "CMD_GET_ML_MARKET_CHECKLIST", &[]);
            let list = checklist.list("gameplayer_list").unwrap();
            assert_eq!(list.len(), 1);
            assert_market_entry(title, &list[0], false);
            // So is the squad the sell screen reads.
            let squad = ask_ml(&ml, "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST", &[]);
            for e in squad.list("player_list").unwrap() {
                assert_market_entry(title, e, true);
            }
        }
    }

    #[test]
    fn pes2011_signs_without_a_contract_and_pes2012_with_one() {
        for (title, conn, pid, cost) in [
            (Title::Pes2011, 9_103, 9_103, PRICE),
            (Title::Pes2012, 9_104, 9_104, PRICE + CONTRACT_PRICE),
        ] {
            let ml = club_for(title, conn, pid, &PlayerSettings::default());
            let before = ml.club(i64::from(pid)).unwrap().funds;
            let bought = ask_ml(
                &ml,
                "CMD_BUY_ML_MARKET_GAMEPLAYER",
                &[("gameplayer_id", 999_001)],
            );
            assert_eq!(bought.num("team_funds"), Some(before - cost), "{title:?}");
            assert_eq!(bought.num("market_price"), Some(PRICE));
            assert!(bought.num("enable_buy_num").is_some());
            assert_eq!(bought.num("trade_rate").is_some(), title == Title::Pes2011);
            let sold = ask_ml(
                &ml,
                "CMD_SELL_ML_MARKET_GAMEPLAYER",
                &[("gameplayer_id", 999_001)],
            );
            assert_eq!(sold.num("team_funds"), Some(before - cost + PRICE));
            assert_eq!(sold.num("trade_rate").is_some(), title == Title::Pes2011);
        }
    }

    #[test]
    fn the_price_watch_and_its_acknowledgement_are_answered() {
        for (title, conn, pid) in [
            (Title::Pes2011, 9_105, 9_105),
            (Title::Pes2012, 9_106, 9_106),
        ] {
            let ml = club_for(title, conn, pid, &PlayerSettings::default());
            let watch = ask_ml(&ml, "CMD_REQWATCH_ML_MARKET_PRICE", &[("gameplayer_id", 5)]);
            assert_eq!(watch.text("result"), Some("NOERR"));
            assert_eq!(watch.num("price"), Some(PRICE));
            assert_eq!(
                watch.array("contract_price").map(<[_]>::len),
                (title == Title::Pes2012).then_some(3)
            );
            let ack = ask_ml(&ml, "CMD_ACK_ML_MARKET_PRICE", &[("gameplayer_id", 5)]);
            assert_eq!(ack.text("result"), Some("NOERR"));
        }
    }

    #[test]
    fn the_trade_history_lists_each_signing_and_sale_with_every_key() {
        for (title, conn, pid) in [
            (Title::Pes2011, 9_107, 9_107),
            (Title::Pes2012, 9_108, 9_108),
        ] {
            let ml = club_for(title, conn, pid, &PlayerSettings::default());
            assert_eq!(
                ask_ml(&ml, "CMD_GET_ML_TRADEHISTORY", &[]).num("trade_history_num"),
                Some(0)
            );
            ask_ml(
                &ml,
                "CMD_BUY_ML_MARKET_GAMEPLAYER",
                &[("gameplayer_id", 999_002)],
            );
            ask_ml(
                &ml,
                "CMD_SELL_ML_MARKET_GAMEPLAYER",
                &[("gameplayer_id", 999_002)],
            );
            let reply = ask_ml(&ml, "CMD_GET_ML_TRADEHISTORY", &[]);
            assert_eq!(reply.num("trade_history_num"), Some(2));
            let list = reply.list("trade_history").unwrap();
            assert_eq!(list.len(), 2);
            assert_eq!(list[0].text("trade_type"), Some("BUY"));
            assert_eq!(list[1].text("trade_type"), Some("SELL"));
            for e in list {
                for k in [
                    "date",
                    "gameplayer_id",
                    "gameplayer_sell_price",
                    "gameplayer_buy_price",
                ] {
                    assert!(e.num(k).is_some(), "{title:?} {k}");
                }
            }
            // The history survives the club's record.
            let kept = Club::from_fields(&ml.club(i64::from(pid)).unwrap().to_fields());
            assert_eq!(kept.trades.len(), 2);
        }
    }

    #[test]
    fn the_price_history_is_answered_in_each_titles_names() {
        let ml = club_for(Title::Pes2011, 9_109, 9_109, &PlayerSettings::default());
        let reply = ask_ml(
            &ml,
            "CMD_GET_ML_MARKET_GAMEPLAYERPRICEHISTORY",
            &[("gameplayer_id", 5)],
        );
        for k in ["owner_num", "price_history_num"] {
            assert!(reply.num(k).is_some(), "{k}");
        }
        assert_eq!(reply.num("history_num"), None);
        // PES 2012 asks for it over HTTP, with `history_num` and the rhythm.
        let store = PlayerSettings::default();
        let form = vec![("gameplayer_id".to_string(), "5".to_string())];
        let body = http_document(&store, "/pes2012/ml/gameplayerhistory", &form).unwrap();
        let twelve = KvMessage::parse_payload(&body);
        assert_eq!(twelve.num("history_num"), Some(0));
        assert_eq!(twelve.num("price_history_num"), None);
        let body = http_document(&store, "/pes2013/ml/gameplayerhistory", &form).unwrap();
        let thirteen = KvMessage::parse_payload(&body);
        assert!(thirteen.array("condition_rhythm").is_none());
    }

    #[test]
    fn the_history_and_results_lists_are_answered_empty() {
        for (title, conn, pid) in [
            (Title::Pes2011, 9_110, 9_110),
            (Title::Pes2012, 9_111, 9_111),
        ] {
            let ml = club_for(title, conn, pid, &PlayerSettings::default());
            let history = ask_ml(&ml, "CMD_GET_ML_MYTEAM_HISTORY", &[]);
            assert_eq!(history.num("myteam_history_num"), Some(0));
            let results = ask_ml(&ml, "CMD_GET_ML_GAMERESULTS", &[]);
            assert_eq!(results.num("rlist_num"), Some(0));
        }
    }

    #[test]
    fn pes2011_and_pes2012_take_the_club_summary_in_their_own_fields() {
        for (title, conn, pid) in [
            (Title::Pes2011, 9_112, 9_112),
            (Title::Pes2012, 9_113, 9_113),
        ] {
            let ml = club_for(title, conn, pid, &PlayerSettings::default());
            let mine = ask_ml(&ml, "CMD_GET_ML_MYTEAM", &[]);
            let team = mine.record("myteam").unwrap();
            assert_eq!(team.text("division"), Some("ML_DIVISION_5"), "{title:?}");
            let club = ml.club(i64::from(pid)).unwrap();
            assert_eq!(team.num("team_resource"), Some(club.resource()));
            assert!(team.num("team_resource").unwrap() > club.funds);
        }
        let ml = club_for(Title::Pes2013, 9_114, 9_114, &PlayerSettings::default());
        let team = ask_ml(&ml, "CMD_GET_ML_MYTEAM", &[]);
        let team = team.record("myteam").unwrap();
        assert_eq!(team.num("team_resource"), Some(0));
        assert!(team.text("division").is_none());
    }

    #[test]
    fn pes2011_ranks_clubs_over_the_lobby_connection() {
        let store = PlayerSettings::default();
        let rich = club_for(Title::Pes2011, 9_115, 9_115, &store);
        let poor = club_for(Title::Pes2011, 9_116, 9_116, &store);
        let idle = club_for(Title::Pes2011, 9_117, 9_117, &store);
        play(&rich, 9_115, 3);
        play(&poor, 9_116, 1);
        let mut rank = KvMessage::new();
        rank.set_text("msg", "CMD_GET_ML_RANKING");
        rank.set_num("start_index", 1);
        rank.set_text("order", "ASC");
        rank.set_text("rankall_kind", "TEAM_POWER");
        let reply = idle.answer(&rank).unwrap();
        assert_eq!(reply.text("result"), Some("NOERR"));
        assert_eq!(reply.num("total_rank_num"), Some(2));
        assert_eq!(reply.num("rank_list_num"), Some(2));
        assert!(reply.num("date").is_some());
        let rows = reply.list("rank_list").unwrap();
        for e in rows {
            for k in ["pid", "rank", "base_team_id", "team_power", "team_resource"] {
                assert!(e.num(k).is_some(), "{k}");
            }
            assert!(e
                .text("division")
                .is_some_and(|d| d.starts_with("ML_DIVISION_")));
            assert!(e.text("name").is_some() && e.text("team_name").is_some());
        }
        // TEAM_FUNDS orders by the assets the rows show as `team_resource`.
        rank.set_text("rankall_kind", "TEAM_FUNDS");
        let funds = idle.answer(&rank).unwrap();
        let rows = funds.list("rank_list").unwrap();
        assert!(rows[0].num("team_resource") >= rows[1].num("team_resource"));
        // The page holding a club; a club that has not played is not found.
        let mut byid = KvMessage::new();
        byid.set_text("msg", "CMD_GET_ML_RANKING_BYID");
        byid.set_text("rankall_kind", "TEAM_POWER");
        byid.set_num("pid", 9_116);
        let found = idle.answer(&byid).unwrap();
        assert_eq!(found.text("result"), Some("NOERR"));
        assert_eq!(found.num("rank_list_num"), Some(2));
        byid.set_num("pid", 9_117);
        assert_eq!(
            idle.answer(&byid).unwrap().text("result"),
            Some("ERR_NOTFOUND")
        );
    }

    #[test]
    fn pes2011_division_rankings_name_the_division_in_the_request() {
        let store = PlayerSettings::default();
        let a = club_for(Title::Pes2011, 9_118, 9_118, &store);
        let b = club_for(Title::Pes2011, 9_119, 9_119, &store);
        play(&a, 9_118, 6);
        play(&b, 9_119, 1);
        // Eighteen points is division 4; one win is division 5.
        let mut ask = KvMessage::new();
        ask.set_text("msg", "CMD_GET_ML_DIVISIONRANKING");
        ask.set_num("start_index", 1);
        ask.set_text("team_division", "ML_DIVISION_4");
        let reply = a.answer(&ask).unwrap();
        assert_eq!(reply.text("team_division"), Some("ML_DIVISION_4"));
        for k in [
            "date",
            "rank_up",
            "rank_down",
            "rank_list_num",
            "total_rank_num",
        ] {
            assert!(reply.num(k).is_some(), "{k}");
        }
        assert_eq!(reply.num("total_rank_num"), Some(1));
        let row = &reply.list("rank_list").unwrap()[0];
        assert_eq!(row.num("pid"), Some(9_118));
        assert_eq!(row.num("division_point"), Some(18));
        assert!(row
            .record("match_rec")
            .is_some_and(|m| m.num("win_num") == Some(6)));
        // By id, the division is the club's own.
        let mut byid = KvMessage::new();
        byid.set_text("msg", "CMD_GET_ML_DIVISIONRANKING_BYID");
        byid.set_num("target_pid", 9_119);
        let reply = a.answer(&byid).unwrap();
        assert_eq!(reply.text("team_division"), Some("ML_DIVISION_5"));
        assert_eq!(reply.list("rank_list").unwrap()[0].num("pid"), Some(9_119));
    }

    #[test]
    fn pes2011_market_rankings_have_each_kinds_fields() {
        let ml = club_for(Title::Pes2011, 9_120, 9_120, &PlayerSettings::default());
        for (command, keys) in [
            (
                "CMD_GET_ML_MARKET_PRICERANKING",
                vec!["gameplayer_id", "market_price"],
            ),
            (
                "CMD_GET_ML_MARKET_GAINRANKING",
                vec![
                    "gameplayer_id",
                    "market_price_this_week",
                    "market_price_last_week",
                ],
            ),
            (
                "CMD_GET_ML_MARKET_POPULARRANKING",
                vec!["gameplayer_id", "owner_num"],
            ),
        ] {
            let reply = ask_ml(&ml, command, &[]);
            let list = reply.list("rank_list").unwrap();
            assert_eq!(reply.num("rank_list_num"), Some(list.len() as i64));
            assert!(!list.is_empty(), "{command}");
            for e in list {
                for k in &keys {
                    assert!(e.num(k).is_some(), "{command} {k}");
                }
            }
        }
    }

    #[test]
    fn pes2012_serves_its_rankings_over_http_with_its_own_fields() {
        let store = PlayerSettings::default();
        let a = club_for(Title::Pes2012, 9_121, 9_121, &store);
        let _b = club_for(Title::Pes2012, 9_122, 9_122, &store);
        play(&a, 9_121, 2);
        let form = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect::<Vec<_>>()
        };
        let ranking = KvMessage::parse_payload(
            &http_document(
                &store,
                "/pes2012/ml/ranking",
                &form(&[
                    ("start_index", "1"),
                    ("order", "ASC"),
                    ("rankall_kind", "THISWEEK_DIVISION_POINT"),
                ]),
            )
            .unwrap(),
        );
        let row = &ranking.list("rank_list").unwrap()[0];
        for k in [
            "pid",
            "rank",
            "base_team_id",
            "team_resource",
            "team_power",
            "division_point",
            "con_win",
        ] {
            assert!(row.num(k).is_some(), "{k}");
        }
        assert_eq!(row.text("division"), Some("ML_DIVISION_5"));
        assert!(row.record("match_rec").is_some());
        let byid = KvMessage::parse_payload(
            &http_document(
                &store,
                "/pes2012/ml/ranking_byid",
                &form(&[("rankall_kind", "DIVISION_POINT"), ("pid", "9121")]),
            )
            .unwrap(),
        );
        assert_eq!(byid.num("rank_list_num"), Some(1));
        let missing = KvMessage::parse_payload(
            &http_document(
                &store,
                "/pes2012/ml/ranking_byid",
                &form(&[("rankall_kind", "DIVISION_POINT"), ("pid", "9122")]),
            )
            .unwrap(),
        );
        assert_eq!(missing.text("result"), Some("ERR_NOTFOUND"));
        let division = KvMessage::parse_payload(
            &http_document(
                &store,
                "/pes2012/ml/divisionranking",
                &form(&[("start_index", "1"), ("team_division", "ML_DIVISION_5")]),
            )
            .unwrap(),
        );
        for k in ["rank_up", "rank_down", "total_rank_num"] {
            assert!(division.num(k).is_some(), "{k}");
        }
        // PES 2013's rows keep their shape.
        let thirteen = KvMessage::parse_payload(
            &http_document(
                &store,
                "/pes2013/ml/ranking",
                &form(&[("start_index", "1"), ("order", "ASC")]),
            )
            .unwrap(),
        );
        let row = &thirteen.list("rank_list").unwrap()[0];
        assert!(row.text("division").is_none());
        assert_eq!(row.num("team_resource"), Some(0));
    }

    #[test]
    fn each_title_answers_only_its_own_commands() {
        let mine = |title| {
            Pes2013MlHandler::enabled(PlayerSettings::default())
                .for_title(title)
                .commands()
        };
        assert!(!mine(Title::Pes2013).contains(&"CMD_SEARCH_ML_ALL"));
        assert!(!mine(Title::Pes2013).contains(&"CMD_GET_ML_RANKING"));
        assert!(mine(Title::Pes2011).contains(&"CMD_GET_ML_RANKING"));
        assert!(mine(Title::Pes2011).contains(&"CMD_GET_ML_MARKET_PRICERANKING"));
        assert!(mine(Title::Pes2012).contains(&"CMD_SEARCH_ML_ALL"));
        // PES 2012's rankings are HTTP commands, not lobby ones.
        assert!(!mine(Title::Pes2012).contains(&"CMD_GET_ML_RANKING"));
    }

    fn ask_text(ml: &Pes2013MlHandler, command: &str, texts: &[(&str, &str)]) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text("msg", command);
        for (k, v) in texts {
            r.set_text(k, v);
        }
        ml.answer(&r).expect(command)
    }

    #[test]
    fn the_event_commands_of_pes2011_and_pes2012_carry_the_keys_their_readers_take() {
        for (title, pid) in [(Title::Pes2011, 9_201), (Title::Pes2012, 9_202)] {
            let ml = club_for(title, pid as u64, pid, &PlayerSettings::default());
            let regular = ask_ml(
                &ml,
                "CMD_GET_ML_REGULAREVENTLIST",
                &[("pid", i64::from(pid))],
            );
            for period in ["daily", "weekly", "monthly"] {
                assert_eq!(regular.num(&format!("{period}_event_num")), Some(0));
                assert!(regular
                    .list(&format!("{period}_event_list"))
                    .is_some_and(<[_]>::is_empty));
            }
            let old = ask_text(
                &ml,
                "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST_OLD",
                &[("history_type", "WEEK")],
            );
            let list = old.list("player_list").unwrap();
            assert_eq!(old.num("player_list_num"), Some(list.len() as i64));
            assert!(!list.is_empty());
            assert!(list.iter().all(|e| e.num("gameplayer_id").is_some()));
            // The history the events list reads is the same club's.
            let events = ask_ml(&ml, "CMD_GET_ML_EVENTLIST", &[]);
            assert_eq!(events.num("event_num"), Some(1));
        }
    }

    #[test]
    fn pes2012_keeps_the_playing_style_and_refuses_an_unknown_one() {
        let ml = club_for(Title::Pes2012, 9_203, 9_203, &PlayerSettings::default());
        assert_eq!(ml.club(9_203).unwrap().team_type, "");
        for style in TEAM_TYPES {
            ask_text(&ml, "CMD_SET_ML_MYTEAM_TYPE", &[("team_type", style)]);
            assert_eq!(ml.club(9_203).unwrap().team_type, style);
        }
        let refused = ask_text(&ml, "CMD_SET_ML_MYTEAM_TYPE", &[("team_type", "ATTACK")]);
        assert_eq!(refused.text("result"), Some("ERR_INVALIDARG"));
        assert_eq!(ml.club(9_203).unwrap().team_type, "TEAMWORK");
        let revision = ask_ml(&ml, "CMD_GET_ML_TEAM_TYPE_REVISION", &[]);
        assert!(revision
            .list("revision_param_list")
            .is_some_and(<[_]>::is_empty));
        // PES 2011 has no such style.
        let eleven = club_for(Title::Pes2011, 9_204, 9_204, &PlayerSettings::default());
        let mut r = KvMessage::new();
        r.set_text("msg", "CMD_SET_ML_MYTEAM_TYPE");
        assert!(eleven.answer(&r).is_none());
    }

    #[test]
    fn pes2011_posts_a_bare_news_comment_and_lists_it() {
        let ml = club_for(Title::Pes2011, 9_205, 9_205, &PlayerSettings::default());
        ask_text(
            &ml,
            "CMD_SET_ML_NEWS_COMMENT",
            &[("comment", "Good window")],
        );
        let news = ask_text(&ml, "CMD_GET_ML_NEWS_LIST", &[("news_type", "COMMENT")]);
        let list = news.list("news_list").unwrap();
        assert!(list
            .iter()
            .any(|e| e.text("comment") == Some("Good window") && e.num("pid") == Some(9_205)));
        // PES 2013 has no bare command.
        let thirteen = club_for(Title::Pes2013, 9_206, 9_206, &PlayerSettings::default());
        let mut r = KvMessage::new();
        r.set_text("msg", "CMD_SET_ML_NEWS_COMMENT");
        r.set_text("comment", "x");
        assert!(thirteen.answer(&r).is_none());
    }
}
