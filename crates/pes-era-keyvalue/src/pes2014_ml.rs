//! Master League Online for PES 2014: a player's team, squad and market
//! checklist, its league entry and capacity, its match record, and the
//! rankings the client fetches over HTTP.
//!
//! The team, squad, checklist, record and history are PES 2013's
//! ([`crate::pes2013_ml`]): PES 2014's decoders read the same names for the
//! same things in `CMD_CREATE_ML_MYTEAM`, `CMD_GET_ML_MYTEAM_GAMEPLAYERLIST`,
//! the checklist, the signing and sale replies and the news list, so those
//! commands run through that handler and only the reply is shaped for 2014.
//! What 2014 adds (a league a team enters, a capacity, a team power level,
//! per-league statistics) is kept beside the club under [`STATE_KEY`].
//!
//! # Evidence
//!
//! READ, from the generated reply decoders of the client image (a decoder
//! looks each key up in the reply document and tests its type first, so a
//! number sent as text, or text as a number, is not read): every field name,
//! its nesting, and whether it is text or a number, for the commands in
//! [`COMMANDS`]. Text fields are all enumerations or free text; the
//! enumeration members are READ from the client's tables:
//!
//! - league: `LEAGUE_PREMIERE`, `LEAGUE_A`, `LEAGUE_B`, `LEAGUE_C`,
//!   `LEAGUE_NONE`, and for coach mode a `_COACH` form of each but none;
//! - team power level: `TEAM_POWER_LV1` to `TEAM_POWER_LV5`;
//! - capacity level: `CAPACITY_LV1` to `CAPACITY_LV5`;
//! - skill level: `BEGINNER` to `SUPERSTAR`, the ladder PES 2013 uses;
//! - news kind: the members listed at `comment_kind_2014` in
//!   [`crate::pes2013_ml`].
//!
//! READ, and OBSERVED on a client: `capacity` is what the squad costs (the
//! club home's "Total Costs"), `total_capacity` the limit ("Total Asset
//! Points", `CMD_GET_ML_USER_INFO`), and a player's cost is the number the
//! Sign Player list and the squad and checklist replies' `gameplayer_cost`
//! carry for him. The buy reply's `capacity` and the sale reply's are the
//! squad's cost afterwards (the handlers copy it into the field the home
//! screen shows, 0xa92880 and 0xa92d00); a total above the limit makes the
//! client refuse with "The total cost of players in your team has exceeded
//! your Total Asset Points" (seen when the sale reply carried a larger number
//! than the limit). Buying past the limit is `ERR_OVER_COST_LIMIT`, a name
//! PES 2013's buy command lacks. `crate::pes2014_ratings` prices the players.
//!
//! INFERRED, from the names alone: which statistics type
//! (`rating_type`) a list entry carries (`ML_MATCH`, the member of that
//! table for a plain Master League match), and the news kind each league
//! comment posts.
//!
//! CHOSEN, where nothing in the client says what Konami used:
//! - The limit is the club's funds field: a new club starts at 500000, a
//!   signing does not change it and a match pays into it, as PES 2013's funds
//!   grow. The squad's cost is derived from the squad, never stored.
//! - Every league admits any team ([`ENTRY_CAPACITY`], [`LIMIT_CAPACITY`]); a
//!   team's league is the one it created itself in or changed to.
//! - The team power level is the band of the club's summed player rating in
//!   [`POWER_BORDERS`]; the capacity level is a band of its funds.
//! - A club starts with the Master League default squad, team 140, cut to the
//!   players of shirts 1 to 23, the most a team may hold. READ in a
//!   retail install: PES 2014's own team 140 holds the same 28 players with
//!   the same ids and shirt numbers as PES 2013's, all in its player table.
//!   With `[pes2014] game_dir` set, the squads, the market's player list and
//!   the search by team come from that install's own database
//!   (`pes_gamedata::pes2014::rosters`); without it they fall back to PES
//!   2013's rosters, 3,292 of whose 7,971 ids PES 2014 lacks.
//!
//! A team per league. READ (client): the Change League screen (the
//! `OnlineMlLeagueSelect` scene, `0x90a970`) tells a first participation in a
//! league from a return by counting the achievements the client holds for that
//! league (`0xa188c0`, `0x958630`). A first participation shows the text "You
//! will move to %s with your current lineup" and sends `CMD_CREATE_ML_MYTEAM`;
//! a return shows "Move to %s and load your My Team data from %s" and sends
//! `CMD_CHANGE_ML_LEAGUE`. Both dialogs say the old league's team is saved on
//! the server with its lineup as it stands and loaded in that state on a return,
//! and the squad, my-team and plan requests carry a `league`. So each league
//! keeps its own team (lineup, record, name, style) while the Total Asset
//! Points ("Your current Total Assets ... To play in %s your points total must
//! be %d or more") belong to the player. CHOSEN: this server also keeps the
//! signing tally, the history, the trades and the favourites across leagues.
//! The achievement lists are empty (SEAM), so the client always takes the
//! first-participation path and sends the create; a create for a player who
//! already has a team is a move: the old league's team is stored under its
//! league ([`slot_key`]), a league visited before comes back as it was and a new
//! one starts with the current lineup and an empty record. The active league's
//! team stays under [`PES2014_CLUB_KEY`], where the boards, the pairing and the
//! panel read it, so those show the league the team is in now.
//!
//! SEAM, answered with an empty list and a zero count: the achievements of a
//! league, the capacity fill and bonus lists, the player transfer notices,
//! the beginner and position ratings, and the match history
//! (`CMD_GET_ML_GAMERESULTS`), which nothing records per club.

use pes_proto::{KvMessage, Title};
use pes_world::Command;
use pes_world::ConnId;

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::pes2013_ml::{Club, Pes2013MlHandler, PES2014_CLUB_KEY};
use crate::player_settings::{self, PlayerSettings};
use crate::service::{ContextHandler, Fidelity};

/// Where a team's PES 2014 state is kept. Starts with the prefix that stores
/// the record under the unsigned player id (see [`PES2014_CLUB_KEY`]).
pub const STATE_KEY: &str = "pes2021.pes2014.ml.state";

/// The leagues a team can enter, in the order the client lists them.
pub const LEAGUES: [&str; 4] = ["LEAGUE_PREMIERE", "LEAGUE_A", "LEAGUE_B", "LEAGUE_C"];
pub const LEAGUE_NONE: &str = "LEAGUE_NONE";
/// What a league admits. CHOSEN: every team.
pub const ENTRY_CAPACITY: i64 = 0;
pub const LIMIT_CAPACITY: i64 = 99_999_999;

/// Summed player rating that makes each team power level, as `(level, lowest,
/// highest)`. CHOSEN.
pub const POWER_BORDERS: [(i64, i64, i64); 5] = [
    (1, 0, 1_399),
    (2, 1_400, 1_799),
    (3, 1_800, 2_199),
    (4, 2_200, 2_599),
    (5, 2_600, 999_999),
];

/// The rating type of an ordinary Master League match. INFERRED.
pub const RATING_TYPE: &str = "ML_MATCH";

/// Every command this handler answers.
pub const COMMANDS: &[&str] = &[
    "CMD_JOIN_ML_MODE",
    "CMD_LEAVE_ML_MODE",
    "CMD_GET_ML_MYTEAM",
    "CMD_CREATE_ML_MYTEAM",
    "CMD_RESET_ML_MYTEAM",
    "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST",
    "CMD_GET_ML_MARKET_CHECKLIST",
    "CMD_ADD_ML_MARKET_CHECKLIST",
    "CMD_DELETE_ML_MARKET_CHECKLIST",
    "CMD_SET_ML_MYTEAM_BASE",
    "CMD_SET_ML_MYTEAM_NAME",
    "CMD_SET_ML_MYTEAM_UNIFORMNUMBER",
    "CMD_SET_ML_MYTEAM_PLAYER_RATING",
    "CMD_BUY_ML_MARKET_GAMEPLAYER",
    "CMD_SELL_ML_MARKET_GAMEPLAYER",
    "CMD_SEND_ML_GAMEPLAYERS",
    "CMD_SET_ML_NEWS_COMMENT_TEAM_CREATE",
    "CMD_SET_ML_NEWS_COMMENT_COMPE_CHAMP",
    "CMD_SET_ML_NEWS_COMMENT_NEW_LEAGUE",
    "CMD_SET_ML_NEWS_COMMENT_UNLOCK_LEAGUE_RECORD",
    "CMD_GET_ML_NEWS_LIST",
    "CMD_GET_ML_MATCHRECORD",
    "CMD_CHANGE_ML_LEAGUE",
    "CMD_GET_ML_LEAGUE_LIST",
    "CMD_GET_ML_LEAGUE_STATS",
    "CMD_GET_ML_USER_INFO",
    "CMD_GET_ML_MATCH_RESULT",
    "CMD_GET_ML_FILL_CAPACITY",
    "CMD_GET_ML_CAPACITY_BONUS_LIST",
    "CMD_GET_ML_ACHIEVEMENT",
    "CMD_GET_ML_SEARCH_PLAYER",
    "CMD_GET_ML_GAMERESULTS",
    "CMD_GET_BEGINNERRATING",
    "CMD_GET_POSITION_RATING",
    "CMD_GET_PLAYER_TRANSFER",
];

/// Where the team a player left in `league` is kept. **Chosen**; starts with the
/// active team's key, so it is stored under the unsigned player id too.
pub fn slot_key(league: &str) -> String {
    format!("{PES2014_CLUB_KEY}.{}", base_league(league))
}

/// A league without its coach mode suffix.
fn base_league(token: &str) -> &str {
    token.strip_suffix("_COACH").unwrap_or(token)
}

/// The team a player has in a league entered from `active`: what is global
/// (funds, signing tally, history, trades, favourites, owner) stays, and what
/// belongs to the league (lineup, record, name, style, base team) comes from
/// `saved`, or from `active` with an empty record when `saved` is none.
fn team_in_league(active: &Club, saved: Option<&Club>) -> Club {
    let mut next = active.clone();
    match saved {
        Some(s) => {
            next.name = s.name.clone();
            next.name_short = s.name_short.clone();
            next.base_team_id = s.base_team_id;
            next.team_type = s.team_type.clone();
            next.squad = s.squad.clone();
            next.record = s.record.clone();
        }
        None => next.record = Default::default(),
    }
    next
}

/// Commands that change what [`STATE_KEY`] holds.
const CHANGES_STATE: &[&str] = &["CMD_CREATE_ML_MYTEAM", "CMD_CHANGE_ML_LEAGUE"];

/// What a team has entered, kept beside the club.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub league: String,
    pub license: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            league: LEAGUE_NONE.to_string(),
            license: false,
        }
    }
}

impl State {
    fn to_fields(&self) -> player_settings::Fields {
        player_settings::fields(&[
            ("league", self.league.clone()),
            ("license", (self.license as u8).to_string()),
        ])
    }

    fn from_fields(fields: &player_settings::Fields) -> Self {
        let get = |k: &str| fields.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        State {
            league: get("league").unwrap_or(LEAGUE_NONE).to_string(),
            license: get("license") == Some("1"),
        }
    }
}

/// A request field that is a yes: `YES` as text, or a nonzero number.
fn yes(request: &KvMessage, key: &str) -> bool {
    request.text(key) == Some("YES") || request.num(key).is_some_and(|n| n != 0)
}

/// Whether `token` is a league the client's table has.
fn is_league(token: &str) -> bool {
    token == LEAGUE_NONE
        || LEAGUES
            .iter()
            .any(|l| token == *l || token.strip_suffix("_COACH") == Some(l))
}

/// The team power level of a summed player rating.
pub fn power_level(team_power: i64) -> i64 {
    POWER_BORDERS
        .iter()
        .find(|(_, low, high)| (*low..=*high).contains(&team_power))
        .map_or(1, |(level, _, _)| *level)
}

/// The capacity level of a club's funds. CHOSEN: a band per 200000.
pub fn capacity_level(funds: i64) -> i64 {
    (funds / 200_000 + 1).clamp(1, 5)
}

#[derive(Debug, Clone)]
pub struct Pes2014Ml {
    enabled: bool,
    inner: Pes2013MlHandler,
    store: PlayerSettings,
    identity: Option<crate::account::ConnectionIdentity>,
}

impl PartialEq for Pes2014Ml {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Pes2014Ml {}

impl Pes2014Ml {
    /// Serves `title`'s Master League from `store`; for any title but PES 2014
    /// it answers nothing.
    pub fn new(title: Title, store: PlayerSettings) -> Self {
        let enabled = title == Title::Pes2014;
        let mut inner = Pes2013MlHandler::default();
        if enabled {
            inner = Pes2013MlHandler::enabled(store.clone()).for_title(Title::Pes2014);
        }
        Self {
            enabled,
            inner,
            store,
            identity: None,
        }
    }

    /// Act for the player the connection's login was admitted as.
    pub fn with_identity(mut self, identity: crate::account::ConnectionIdentity) -> Self {
        self.inner = self.inner.with_identity(identity.clone());
        self.identity = Some(identity);
        self
    }

    fn state(&self, pid: i64) -> State {
        self.store
            .get(pid, STATE_KEY)
            .map(|f| State::from_fields(&f))
            .unwrap_or_default()
    }

    fn keep_state(&self, pid: i64, state: &State) {
        if !self.store.save(pid, STATE_KEY, state.to_fields()) {
            tracing::warn!(pid, "a Master League league entry could not be kept");
        }
    }

    /// Teams that have entered `league`.
    fn entered(&self, league: &str) -> i64 {
        let states = self.store.records(STATE_KEY);
        let here = |pid: i64| {
            states
                .iter()
                .find(|(p, _)| *p == pid)
                .is_some_and(|(_, f)| base_league(&State::from_fields(f).league) == league)
        };
        let active = states
            .iter()
            .filter(|(_, f)| base_league(&State::from_fields(f).league) == league)
            .count();
        let left = self
            .store
            .records(&slot_key(league))
            .iter()
            .filter(|(pid, _)| !here(*pid))
            .count();
        (active + left) as i64
    }

    /// Move `pid`'s team into `league`, storing the one it leaves. False when
    /// the player has no team.
    fn move_to_league(&self, pid: i64, league: &str) -> bool {
        let Some(active) = self.inner.club(pid) else {
            return false;
        };
        let mut state = self.state(pid);
        let (from, to) = (base_league(&state.league).to_string(), base_league(league));
        if from != to && from != LEAGUE_NONE && to != LEAGUE_NONE {
            if !self.store.save(pid, &slot_key(&from), active.to_fields()) {
                tracing::warn!(pid, "a Master League team of a league could not be kept");
            }
            let saved = self
                .store
                .get(pid, &slot_key(to))
                .map(|f| Club::from_fields(&f));
            self.inner
                .keep(pid, &team_in_league(&active, saved.as_ref()));
        }
        state.league = league.to_string();
        self.keep_state(pid, &state);
        true
    }

    /// The team `pid` has in `league`: the active one, or the one stored for a
    /// league it left.
    fn club_in(&self, pid: i64, league: &str, active: Option<Club>, state: &State) -> Option<Club> {
        if base_league(league) == base_league(&state.league) {
            return active;
        }
        self.store
            .get(pid, &slot_key(league))
            .map(|f| Club::from_fields(&f))
    }

    fn league_data(&self, league: &str) -> KvMessage {
        let mut d = KvMessage::new();
        d.set_text("league", league);
        d.set_num("entry_capacity", ENTRY_CAPACITY);
        d.set_num("limit_capacity", LIMIT_CAPACITY);
        d.set_num("entry_user_num", self.entered(league));
        d
    }

    /// 1 plus the clubs that have played and hold more points.
    fn rank(&self, own: &Club) -> i64 {
        1 + self
            .store
            .records(PES2014_CLUB_KEY)
            .iter()
            .map(|(_, f)| Club::from_fields(f))
            .filter(|c| c.played() && c.record.point > own.record.point)
            .count() as i64
    }

    fn stats(&self, club: &Club, league: &str) -> KvMessage {
        let r = &club.record;
        let mut s = KvMessage::new();
        s.set_text("rating_type", RATING_TYPE);
        s.set_text("league", league);
        s.set_num("game_count", r.win + r.draw + r.lose);
        s.set_num("rating", r.point);
        s.set_num("rating_max", r.point);
        s.set_num("rating_min", 0);
        s.set_text(
            "skill_level",
            crate::pes2013_division::ml_skill_level(r.point),
        );
        s.set_num("win", r.win);
        s.set_num("draw", r.draw);
        s.set_num("lose", r.lose);
        s.set_num("win_s", r.streak);
        s.set_num("win_s_max", r.best_streak);
        s.set_num("goals_scored", r.goals_for);
        s.set_num("goals_conceded", r.goals_against);
        s.set_num("rank", if club.played() { self.rank(club) } else { 0 });
        s
    }

    fn myteam(&self, club: &Club, state: &State) -> KvMessage {
        let mut t = KvMessage::new();
        t.set_num("team_resource", club.resource());
        t.set_text("team_name", &club.name);
        t.set_text("team_name_short", &club.name_short);
        t.set_num("base_team_id", club.base_team_id);
        t.set_num("purchase_count", club.purchases);
        t.set_text(
            "team_type",
            if club.team_type.is_empty() {
                "BALANCE"
            } else {
                &club.team_type
            },
        );
        t.set_text("team_status", "CREATED");
        t.set_num("total_price_old", club.squad_cost(Title::Pes2014));
        t.set_num("team_power", club.team_power());
        t.set_num("capacity", club.squad_cost(Title::Pes2014));
        t.set_num("team_title_number", 0);
        t.set_text("entry_league", &state.league);
        t.set_record("entry_league_data", self.league_data(&state.league));
        t.set_text("is_license", if state.license { "YES" } else { "NO" });
        t.set_text(
            "team_power_lv",
            &format!("TEAM_POWER_LV{}", power_level(club.team_power())),
        );
        t
    }

    /// The replies that need nothing from PES 2013's handler.
    fn own(&self, command: &str, request: &KvMessage, pid: i64) -> Option<KvMessage> {
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        let club = self.inner.club(pid);
        let state = self.state(pid);
        match command {
            "CMD_GET_ML_MYTEAM" => match request
                .text("league")
                .filter(|l| is_league(l) && *l != LEAGUE_NONE)
                .and_then(|l| self.club_in(pid, l, club.clone(), &state).map(|c| (l, c)))
                .or_else(|| club.clone().map(|c| (state.league.as_str(), c)))
            {
                Some((league, c)) => {
                    let mut shown = state.clone();
                    shown.league = league.to_string();
                    reply.set_record("myteam", self.myteam(&c, &shown));
                }
                None => {
                    reply.set_text(envelope::RESULT, "ERR_NOTFOUND");
                }
            },
            "CMD_CHANGE_ML_LEAGUE" => {
                let league = request.text("league").filter(|l| is_league(l));
                match league {
                    Some(league) if self.move_to_league(pid, league) => {}
                    _ => {
                        reply.set_text(envelope::RESULT, "ERR_DATABASE");
                    }
                }
            }
            // A create for a player who has a team is a move into the league
            // the create names (module note); the first create is PES 2013's.
            "CMD_CREATE_ML_MYTEAM" if club.is_some() => {
                if let Some(league) = request.text("league").filter(|l| is_league(l)) {
                    self.move_to_league(pid, league);
                }
                let mut state = self.state(pid);
                state.license = yes(request, "is_license");
                self.keep_state(pid, &state);
            }
            "CMD_GET_ML_LEAGUE_LIST" => {
                reply.set_list(
                    "league_data_list",
                    LEAGUES.iter().map(|l| self.league_data(l)).collect(),
                );
            }
            "CMD_GET_ML_USER_INFO" => {
                let c = club.unwrap_or_default();
                reply.set_text("entry_league", &state.league);
                reply.set_num("total_capacity", c.funds);
                reply.set_text(
                    "capacity_lv",
                    &format!("CAPACITY_LV{}", capacity_level(c.funds)),
                );
                reply.set_list(
                    "team_power_lv_border_list",
                    POWER_BORDERS
                        .iter()
                        .map(|(level, low, high)| {
                            let mut e = KvMessage::new();
                            e.set_text("team_power_lv", &format!("TEAM_POWER_LV{level}"));
                            e.set_num("border_min", *low);
                            e.set_num("border_max", *high);
                            e
                        })
                        .collect(),
                );
                reply.set_num(
                    "enable_buy_num",
                    c.signings_left(crate::pes2013_match::now()),
                );
            }
            "CMD_GET_ML_LEAGUE_STATS" => {
                let league = request
                    .text("league")
                    .filter(|l| is_league(l))
                    .unwrap_or(&state.league)
                    .to_string();
                // OBSERVED: the club home asks with `LEAGUE_NONE`, meaning the
                // team's own league, and an empty list there leaves the client
                // on a blank stadium. A league the player has no team in gets
                // one entry with an empty record.
                let team = club.as_ref().map(|c| {
                    if league == LEAGUE_NONE {
                        c.clone()
                    } else {
                        self.club_in(pid, &league, club.clone(), &state)
                            .unwrap_or_default()
                    }
                });
                let list = team
                    .iter()
                    .map(|c| self.stats(c, &league))
                    .collect::<Vec<_>>();
                reply.set_list("stats_list", list);
            }
            "CMD_GET_ML_MATCH_RESULT" => {
                let c = club.unwrap_or_default();
                reply.set_num("get_capacity", (c.last_income - c.last_expense).max(0));
                reply.set_num("total_capacity", c.funds);
                reply.set_num(
                    "enable_buy_num",
                    c.signings_left(crate::pes2013_match::now()),
                );
                reply.set_num("purchase_count", c.last_purchases);
                reply.set_list("capacity_bonus_list", Vec::new());
                reply.set_record("stats", self.stats(&c, &state.league));
            }
            "CMD_GET_ML_CAPACITY_BONUS_LIST" => {
                reply.set_num("capacity_win", crate::pes2013_ml::WIN_INCOME);
                reply.set_num("capacity_draw", crate::pes2013_ml::DRAW_INCOME);
                reply.set_num("capacity_lose", crate::pes2013_ml::LOSS_INCOME);
                reply.set_list("capacity_bonus_list", Vec::new());
            }
            "CMD_GET_ML_FILL_CAPACITY" => {
                reply.set_list("fill_capacity_list", Vec::new());
            }
            "CMD_GET_ML_ACHIEVEMENT" => {
                let league = request
                    .text("league")
                    .filter(|l| is_league(l))
                    .unwrap_or(&state.league);
                let mut e = KvMessage::new();
                e.set_text("league", league);
                e.set_list("achievement_list", Vec::new());
                reply.set_list("league_achievement_list", vec![e]);
            }
            "CMD_GET_ML_MATCHRECORD" => {
                let c = club.unwrap_or_default();
                let r = &c.record;
                let record = |win: i64, lose: i64, draw: i64| {
                    let mut m = KvMessage::new();
                    m.set_num("win_num", win);
                    m.set_num("lose_num", lose);
                    m.set_num("draw_num", draw);
                    m
                };
                // Every match is booked as a quick match; no Master League
                // competition is run, so its record is empty.
                reply.set_record("match_record", record(r.win, r.lose, r.draw));
                reply.set_record("quick_record", record(r.win, r.lose, r.draw));
                reply.set_record("compe_record", record(0, 0, 0));
                reply.set_num("consecutive_win", r.streak);
                reply.set_num("consecutive_win_record", r.best_streak);
                let played = r.win + r.draw + r.lose;
                let avg = |goals: i64| if played == 0 { 0 } else { goals * 100 / played };
                reply.set_num("avr_get_goal", avg(r.goals_for));
                reply.set_num("avr_loss_goal", avg(r.goals_against));
            }
            "CMD_GET_ML_SEARCH_PLAYER" => {
                let list: Vec<KvMessage> = crate::pes2013_ml::all_player_ids(Title::Pes2014)
                    .into_iter()
                    .take(20)
                    .map(|id| {
                        let mut e = KvMessage::new();
                        e.set_num("gameplayer_id", id);
                        e.set_num(
                            "market_price",
                            crate::pes2013_ml::price_for_title(Title::Pes2014, id),
                        );
                        e.set_text("is_trade_stop", "NO");
                        e.set_num("trade_stop_date", 0);
                        e.set_num("trade_stop_term", 0);
                        e
                    })
                    .collect();
                reply.set_num("player_list_num", list.len() as i64);
                reply.set_list("player_list", list);
            }
            "CMD_GET_ML_GAMERESULTS" => {
                reply.set_num("game_res_num", 0);
                reply.set_list("game_res_list", Vec::new());
            }
            "CMD_GET_BEGINNERRATING" => {
                reply.set_num("rating_list_num", 0);
                reply.set_list("rating_list", Vec::new());
            }
            "CMD_GET_POSITION_RATING" => {
                reply.set_list("pos_rating_list", Vec::new());
            }
            "CMD_GET_PLAYER_TRANSFER" => {
                reply.set_list("player_transfers", Vec::new());
                reply.set_num("player_transfer_count", 0);
            }
            _ => return None,
        }
        Some(reply)
    }

    /// PES 2013's reply, shaped for what PES 2014's decoder reads on top.
    fn adapt(&self, command: &str, request: &KvMessage, pid: i64, reply: &mut KvMessage) {
        if reply.text(envelope::RESULT) != Some("NOERR") {
            return;
        }
        let club = self.inner.club(pid);
        match command {
            "CMD_CREATE_ML_MYTEAM" => {
                let mut state = self.state(pid);
                if let Some(league) = request.text("league").filter(|l| is_league(l)) {
                    state.league = league.to_string();
                }
                state.license = yes(request, "is_license");
                self.keep_state(pid, &state);
            }
            "CMD_BUY_ML_MARKET_GAMEPLAYER" | "CMD_SELL_ML_MARKET_GAMEPLAYER" => {
                if let Some(c) = &club {
                    reply.set_num("capacity", c.squad_cost(Title::Pes2014));
                }
            }
            "CMD_GET_ML_MARKET_CHECKLIST" => {
                let entries: Vec<KvMessage> = reply
                    .list("gameplayer_list")
                    .unwrap_or_default()
                    .iter()
                    .map(|e| {
                        let mut e = e.clone();
                        if let Some(id) = e.num("gameplayer_id") {
                            e.set_num("gameplayer_cost", crate::pes2014_ratings::price_of(id));
                        }
                        e
                    })
                    .collect();
                reply.set_list("gameplayer_list", entries);
            }
            "CMD_GET_ML_MYTEAM_GAMEPLAYERLIST" => {
                let state = self.state(pid);
                let squad = self.inner.club(pid).map(|c| c.squad).unwrap_or_default();
                let entries: Vec<KvMessage> = reply
                    .list("player_list")
                    .unwrap_or_default()
                    .iter()
                    .map(|e| {
                        let mut e = e.clone();
                        let id = e.num("gameplayer_id");
                        let player = squad.iter().find(|p| Some(p.gameplayer_id) == id);
                        e.set_num("rating", player.map_or(0, |p| p.rating));
                        e.set_num("before_games", 0);
                        e.set_num("amount", 1);
                        if let Some(id) = id {
                            e.set_num("gameplayer_cost", crate::pes2014_ratings::price_of(id));
                        }
                        e
                    })
                    .collect();
                reply.set_list("player_list", entries);
                reply.set_text("league", &state.league);
            }
            _ => {}
        }
    }
}

impl ContextHandler for Pes2014Ml {
    fn context(&self) -> Context {
        Context::Menu
    }

    fn commands(&self) -> &'static [&'static str] {
        if self.enabled {
            COMMANDS
        } else {
            &[]
        }
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        (self.enabled && COMMANDS.contains(&command)).then_some(match command {
            "CMD_GET_ML_ACHIEVEMENT"
            | "CMD_GET_ML_FILL_CAPACITY"
            | "CMD_GET_ML_CAPACITY_BONUS_LIST"
            | "CMD_GET_ML_GAMERESULTS"
            | "CMD_GET_BEGINNERRATING"
            | "CMD_GET_POSITION_RATING"
            | "CMD_GET_PLAYER_TRANSFER" => Fidelity::Partial,
            _ => Fidelity::Full,
        })
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !self.enabled || !COMMANDS.contains(&command) {
            return None;
        }
        // The club is the admitted player's whatever the request's own `pid`
        // says. A connection that has not logged in has none.
        let Some(pid) = self.identity.as_ref().and_then(|i| i.pid()) else {
            return Some(envelope::reply_to(request, ResultCode::Refused));
        };
        // OBSERVED (PES 2014, two clients, `ML_RANK` quick match): each client
        // asks for the bonus list naming its opponent (`vs_pid`) once the pair
        // is made and before kick-off, and never sends
        // `CMD_SEND_ML_GAMEPLAYERS`, which is what PES 2011 to 2013 mark a
        // Master League match with. So this request is the mark.
        if command == "CMD_GET_ML_CAPACITY_BONUS_LIST"
            && request.num("vs_pid").is_some_and(|p| p != 0)
        {
            self.inner.expect_match(pid);
        }
        if let Some(reply) = self.own(command, request, pid) {
            return Some(reply);
        }
        let mut reply = self.inner.answer(request)?;
        self.adapt(command, request, pid, &mut reply);
        Some(reply)
    }

    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        let command = request.command()?;
        if !self.enabled || !COMMANDS.contains(&command) {
            return None;
        }
        let club = self.inner.world_side_effect(conn, request);
        if !CHANGES_STATE.contains(&command) {
            return club;
        }
        let Some(pid) = self.identity.as_ref().and_then(|i| i.pid()) else {
            return club;
        };
        // The state, the active team (a move rewrites it, and the inner
        // handler stores it only for its own commands) and every league's
        // stored team, so a restart finds what a move left.
        let mut keys = vec![STATE_KEY.to_string()];
        if club.is_none() {
            keys.push(PES2014_CLUB_KEY.to_string());
        }
        keys.extend(LEAGUES.iter().map(|l| slot_key(l)));
        keys.into_iter()
            .filter_map(|key| {
                let fields = self.store.get(pid, &key)?;
                Some(Command::SaveProfileData { conn, key, fields })
            })
            .chain(club)
            .reduce(|a, b| Command::Both(Box::new(a), Box::new(b)))
    }

    fn render_world_for(
        &self,
        conn: ConnId,
        message: &pes_world::command::Message,
    ) -> Vec<KvMessage> {
        self.inner.render_world_for(conn, message)
    }

    fn renders_per_connection(&self) -> bool {
        self.enabled
    }
}

/// A club as the pairing push introduces it to the opponent: the team name
/// (`team_name`), its base team (`base_team_id`) and its power level
/// (`team_power_lv`). `None` for a player with no club.
///
/// OBSERVED, PES 2014 client: the pre-match panel of a Master League quick
/// match draws each member's `team_name` as the box title and `team_power_lv`
/// as "Team Strength Level"; with the generic record's empty name and
/// `TEAM_POWER_NONE` it drew "NotImplement" and "Lv0".
pub fn pairing_team(store: &PlayerSettings, pid: i64) -> Option<(String, i64, String)> {
    let club = store
        .get(pid, PES2014_CLUB_KEY)
        .map(|f| Club::from_fields(&f))?;
    Some((
        club.name.clone(),
        club.base_team_id,
        format!("TEAM_POWER_LV{}", power_level(club.team_power())),
    ))
}

/// The Master League part of a player's card (`CMD_GET_PLAYERINFO`), when the
/// player has a team.
///
/// READ: PES 2014's card decoder (0x16ad400) reads, beside the 2010-2013 card,
/// `league`, `capacity`, `total_capacity`, `capacity_lv` and `team_power_lv`
/// as text or numbers as named here, the club's `team_name`, `base_team_id`,
/// `team_power`, `team_funds` and `team_resource`, and `ml_team_record`, a list
/// of the club's statistics. CHOSEN: one record, the club's whole record;
/// `capacity` is the squad's cost and `total_capacity` the club's limit.
pub fn write_card(store: &PlayerSettings, pid: i64, reply: &mut KvMessage) {
    let Some(club) = store
        .get(pid, PES2014_CLUB_KEY)
        .map(|f| Club::from_fields(&f))
    else {
        return;
    };
    let state = store
        .get(pid, STATE_KEY)
        .map(|f| State::from_fields(&f))
        .unwrap_or_default();
    let r = &club.record;
    reply.set_text("league", &state.league);
    reply.set_num("capacity", club.squad_cost(Title::Pes2014));
    reply.set_num("total_capacity", club.funds);
    reply.set_text(
        "capacity_lv",
        &format!("CAPACITY_LV{}", capacity_level(club.funds)),
    );
    reply.set_text(
        "team_power_lv",
        &format!("TEAM_POWER_LV{}", power_level(club.team_power())),
    );
    reply.set_text("team_name", &club.name);
    reply.set_num("base_team_id", club.base_team_id);
    reply.set_num("team_power", club.team_power());
    reply.set_num("team_funds", club.funds);
    reply.set_num("team_resource", club.resource());
    let mut record = KvMessage::new();
    record.set_num("rating", r.point);
    record.set_text(
        "skill_level",
        crate::pes2013_division::ml_skill_level(r.point),
    );
    record.set_num("win", r.win);
    record.set_num("lose", r.lose);
    record.set_num("draw", r.draw);
    record.set_num("win_s", r.streak);
    record.set_num("win_s_max", r.best_streak);
    record.set_num("goal", r.goals_for);
    record.set_num("lost_goal", r.goals_against);
    record.set_num("rating_ranking", 0);
    reply.set_list("ml_team_record", vec![record]);
}
