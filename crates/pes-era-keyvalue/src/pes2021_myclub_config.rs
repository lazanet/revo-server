//! `[myclub]`: what a deployment that hosts PES 2021's myClub economy
//! configures. See `docs/pes2021-community-myclub.md`, section 3.
//!
//! Every value here is CHOSEN: Konami's own prices, rates and rewards are not
//! facts about the client, and none has been read from it. Every key has a
//! default, so `enabled = true` and a `game_dir` give a working economy, and
//! the defaults are generous so a fresh server is playable. Rates are weights,
//! not percentages. Validation against the loaded database and the client's
//! own enumerations happens when the catalogue is built
//! (`crate::pes2021_myclub_catalogue`), so a typo stops the start.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct MyclubConfig {
    /// Off: today's behaviour, purchases refused as unaffordable and no cards.
    pub enabled: bool,
    /// An install; reads `Data/dt10_x64.cpk` and the update packs.
    pub game_dir: String,
    /// Or a directory holding an extracted `common/etc/pesdb`.
    pub pesdb_dir: String,
    /// A PES 2017 install. Set, PES 2017 clubs get a starter squad of cards
    /// from its own database and keep their vs COM results
    /// (`crate::pes2017_myclub`), whether or not [`Self::enabled`] is.
    pub pes2017_game_dir: String,
    /// Or the directory `revoserver --extract-gamedata pes2017` wrote, in place of the install.
    pub pes2017_pesdb_dir: String,
    /// A PES 2015 install. Set, PES 2015 clubs get a starter squad of cards
    /// and a manager from its own database (`Data/dt10.cpk` and the update
    /// pack `download/DpFileList.bin` names), in the record shapes PES 2015's
    /// decoders read (`crate::pes2017_myclub::Gen::Pes2015`).
    pub pes2015_game_dir: String,
    /// Or the directory `revoserver --extract-gamedata pes2015` wrote, in place of the install.
    pub pes2015_pesdb_dir: String,
    /// A PES 2016 install (`Data/dt10_win.cpk`), as [`Self::pes2015_game_dir`].
    pub pes2016_game_dir: String,
    /// Or the directory `revoserver --extract-gamedata pes2016` wrote, in place of the install.
    pub pes2016_pesdb_dir: String,
    /// A PES 2018 install. Set, PES 2018 clubs get a starter squad of cards
    /// and a manager from its own database, in PES 2017's record shape plus
    /// the fields PES 2018's decoders add (`crate::pes2017_myclub::Gen`).
    pub pes2018_game_dir: String,
    /// Or the directory `revoserver --extract-gamedata pes2018` wrote, in place of the install.
    pub pes2018_pesdb_dir: String,
    /// A PES 2019 install. Set, PES 2019 clubs get a starter squad of cards
    /// and a manager from its own database, as PES 2017's do
    /// (`crate::pes2017_myclub`, `docs/pes2019-bringup.md`).
    pub pes2019_game_dir: String,
    /// Or the directory `revoserver --extract-gamedata pes2019` wrote, in place of the install.
    pub pes2019_pesdb_dir: String,
    /// A PES 2020 install, as [`Self::pes2019_game_dir`].
    pub pes2020_game_dir: String,
    /// Or the directory `revoserver --extract-gamedata pes2020` wrote, in place of the install.
    pub pes2020_pesdb_dir: String,
    /// The GP economy of the PES 2017, 2019 and 2020 card catalogues:
    /// starting balance, match rewards, prices. See
    /// `crate::pes2017_myclub_market`.
    pub card_economy: CardEconomy,
    /// A TSV of `gameplayer_id<TAB>overall`, read at start-up. The player
    /// database's abilities are not read (unknown U2), so this is the only
    /// source of overall other than [`Self::default_overall`].
    pub overall_overrides: String,
    /// Every player's overall where no override gives one.
    pub default_overall: i64,
    /// Cards a player may hold; sent as `gameplayer_list_max`.
    pub inventory_max: usize,
    /// Managers a player may hold.
    pub coaches_max: usize,
    /// Ledger lines kept per player; the server log keeps everything.
    pub history_keep: usize,
    pub start: Start,
    pub rarity: RarityBands,
    pub levels: Levels,
    pub contracts: Contracts,
    pub rewards: Rewards,
    pub starter: Starter,
    pub pools: Vec<PoolConfig>,
    /// Managers with their own values, and the manager market: the managers
    /// listed here are the ones on sale. One not listed takes
    /// [`CoachConfig::default`]'s; with none listed, the market offers every
    /// `MyclubCoach.bin` manager.
    pub coaches: Vec<CoachConfig>,
    /// Agents: operator-defined draws from a pool. Empty, with
    /// [`Self::default_market`] on, takes the default set.
    pub agents: Vec<AgentConfig>,
    /// On: an empty [`Self::agents`] takes a default set of agents drawing
    /// from every player in the database, and an empty [`Self::store`] a
    /// default set of item products
    /// (`crate::pes2021_myclub_catalogue::fill_default_market`). Off: empty
    /// stays empty.
    pub default_market: bool,
    /// Days the manager market's listing runs before `end_time`. The listing
    /// itself does not rotate; the client is only told when it would.
    pub coach_market_days: i64,
    /// Days an agent without `closes` runs. The client prints the time left
    /// before `agent_end_time` on the agent's tile, so an agent with no end
    /// is shown ending at the next multiple of this many days since the Unix
    /// epoch (a Thursday, 00:00 UTC, for 7); the agent stays open after it.
    pub agent_market_days: i64,
    /// The free agent of the new-club tutorial.
    pub tutorial_agent: TutorialAgent,
    pub scouts: Scouts,
    /// Presents a player's box may hold; a grant past it waits for room.
    pub presents_max: usize,
    /// Days a present waits in the box before it is gone, when its grant
    /// names no deadline.
    pub present_days: i64,
    /// Operator grants, delivered to the present box of every player they
    /// name the next time that player opens it.
    pub presents: Vec<GrantConfig>,
    /// Presents a finished myClub match leaves in the box.
    pub match_presents: Vec<MatchPresentConfig>,
    pub login_bonus: LoginBonus,
    /// Achievements: milestones per category, each with its present. Only
    /// the categories listed are shown and counted.
    pub achievements: Vec<AchievementConfig>,
    /// The eFootball point exchange: products priced in eFootball points.
    /// Empty keeps the store category closed (`docs/pes2021-community-myclub.md`,
    /// "The eFootball point store").
    pub store: Vec<ProductConfig>,
    /// Weekly points: what each finished myClub match adds to the week's
    /// total that the weekly ranking board ranks.
    pub weekly_points: ByResult<i64>,
    /// The weekly league's seasons: divisions, promotion and demotion, and
    /// rewards. See `crate::pes2021_myclub_weekly`.
    pub weekly_season: WeeklySeason,
    /// What the manager items raise. See `crate::pes2021_myclub_items`.
    pub manager_items: ManagerItems,
    /// What a Tactical Training item does. See
    /// `crate::pes2021_myclub_items::use_tactical_training`.
    pub tactical_training: TacticalTraining,
    /// Trades of duplicates. See `crate::pes2021_myclub_trades`.
    pub trades: Trades,
    /// Trainers: cards converted into experience for other cards.
    pub trainers: Trainers,
    /// The managers' Contract Extension Option. See
    /// `crate::pes2021_myclub_economy::coach_norma`.
    pub coach_norma: CoachNorma,
    /// The auction house. Off by default. See
    /// `crate::pes2021_myclub_auctions`.
    pub auctions: Auctions,
    /// The Loan Contract market. See
    /// `crate::pes2021_myclub_economy::rental_market`.
    pub loans: Loans,
}

/// The auction house (`docs/pes2021-community-myclub.md`, "Running auctions
/// server-side"). Every value is CHOSEN: the client holds none of them.
/// Times are in minutes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Auctions {
    pub enabled: bool,
    /// A new round of lots opens at every multiple of this many minutes
    /// since the Unix epoch.
    pub interval_minutes: i64,
    /// Lots a round opens.
    pub lots_per_round: usize,
    /// How long the 1st Round runs.
    pub first_round_minutes: i64,
    /// How long the Final Round runs after it.
    pub final_round_minutes: i64,
    /// Weights of a lot's grade, one to five stars.
    pub grades: [i64; 5],
    /// A lot's starting price by grade.
    pub start_price: [i64; 5],
    /// The share of lots, in percent, that are a Special Scout for one
    /// player; the rest are club scouts.
    pub special_percent: i64,
    /// Bidders one auction takes.
    pub max_bidders: usize,
    /// Auctions a Watch List holds, besides the ones bid on.
    pub watch_max: usize,
    /// Finished auctions kept for the rankings, the latest prices and the
    /// players' lists.
    pub keep_closed: usize,
}

impl Default for Auctions {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_minutes: 360,
            lots_per_round: 5,
            first_round_minutes: 1440,
            final_round_minutes: 120,
            grades: [0, 0, 60, 30, 10],
            start_price: [1_000, 2_000, 5_000, 10_000, 20_000],
            special_percent: 20,
            max_bidders: 30,
            watch_max: 50,
            keep_closed: 100,
        }
    }
}

/// The managers' Contract Extension Option: the points a manager earns in
/// each match category while running the main squad, and the target that
/// meets the option in that category. A target of 0 is never met.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct CoachNorma {
    /// Ranked Match and the Online Challenge Cup.
    pub division: i64,
    /// Ranked Match (Sim).
    pub sim: i64,
    /// vs COM and the vs COM Challenge Cup.
    pub vscom: i64,
    /// Points per finished match, in its category.
    pub points: ByResult<i64>,
}

impl Default for CoachNorma {
    fn default() -> Self {
        Self {
            division: 30,
            sim: 30,
            vscom: 30,
            points: ByResult {
                win: 3,
                draw: 1,
                loss: 0,
            },
        }
    }
}

impl CoachNorma {
    /// The targets in the order the client keeps them: division, sim, vs COM.
    pub fn targets(&self) -> [i64; 3] {
        [self.division, self.sim, self.vscom]
    }
}

/// The weekly league's seasons (`docs/pes2021-community-myclub.md`, "Weekly
/// divisions and seasons"). A season is one week; each division is one
/// group, ranked by the week's points.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct WeeklySeason {
    /// The division a player starts in, 1 (the top) to 12.
    pub start_division: i64,
    /// The share of a group promoted at a season's end, in percent of its
    /// players rounded down, and at least the first place in a group of two
    /// or more.
    pub promote_percent: i64,
    /// The share of a group demoted, in percent rounded down, from the
    /// bottom. A player is never both.
    pub demote_percent: i64,
    /// A player on the league who played no match in the last season goes
    /// down one division.
    pub inactive_demotion: bool,
    /// GP by group rank, best ranks first: each covers the ranks after the
    /// one before it up to its own `rank`. At most 16, the rows the board
    /// shows; ranks past the last get nothing.
    pub rewards: Vec<WeeklyReward>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct WeeklyReward {
    pub rank: i64,
    pub gp: i64,
}

/// What one manager item adds: a Management Skills Boost
/// (`IMPROVE_MANAGEMENT`) to Management Skills, a Familiarity Boost
/// (`IMPROVE_TEAM_ADAPTABILITY_RATE`) to Familiarity (％). The caps, 1,200
/// and 120％, are the client's own (READ, `crate::pes2021_myclub_items`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct ManagerItems {
    pub management: i64,
    /// Thousandths of a percent, as `adaptability_rate`: 10,000 is 10％.
    pub familiarity: i64,
}

/// The Loan Contract market: who is offered, at what price, for how many
/// matches. All CHOSEN; nothing in the client says what Konami offered.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Loans {
    /// `gameplayer_id`s; empty offers the first player past the 18 of each
    /// starter and vs COM club, up to ten.
    pub players: Vec<i64>,
    pub gp: i64,
    pub coins: i64,
    /// Matches on a loan's contract. The client's own confirmation says
    /// "The duration of contract is set at 10 matches (Non-extendable)"
    /// whatever this is (READ, text `0x226010a`), hence 10.
    pub contract: i64,
}

impl Default for Loans {
    fn default() -> Self {
        Self {
            players: Vec::new(),
            gp: 1_000,
            coins: 20,
            contract: 10,
        }
    }
}

/// The players three duplicates can be traded for.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Trades {
    /// A `[[myclub.pools]]` name; empty for every player in the database.
    /// Either way only players of the duplicates' rarity are offered.
    pub pool: String,
}

/// Tactical Training: what one item adds to each of a squad member's 14
/// Team Instruction values, and where a card the server never trained
/// starts. Both CHOSEN.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct TacticalTraining {
    pub step: i64,
    pub base: i64,
}

impl Default for TacticalTraining {
    fn default() -> Self {
        Self { step: 10, base: 0 }
    }
}

impl Default for ManagerItems {
    fn default() -> Self {
        Self {
            management: 50,
            familiarity: 10_000,
        }
    }
}

impl Default for WeeklySeason {
    fn default() -> Self {
        let r = |rank, gp| WeeklyReward { rank, gp };
        Self {
            start_division: 12,
            promote_percent: 20,
            demote_percent: 20,
            inactive_demotion: true,
            rewards: vec![r(1, 10_000), r(3, 5_000), r(10, 3_000), r(100, 1_000)],
        }
    }
}

/// One product of the eFootball point exchange.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct ProductConfig {
    /// Unique and positive.
    pub product_id: i64,
    pub name: String,
    pub title: String,
    pub body: String,
    /// eFootball points.
    pub price: i64,
    /// A `PLAYER`, `RENTAL_PLAYER` or `ITEM`, the kinds the client's
    /// exchange shows.
    pub present: PresentConfig,
    /// Exchanges per player; 0 is unlimited.
    pub limit: i64,
    pub opens: Option<crate::moment::Moment>,
    pub closes: Option<crate::moment::Moment>,
}

/// One achievement category. `category` is a spelling of the client's table
/// (`docs/pes2021-community-myclub.md`, "Achievements").
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct AchievementConfig {
    pub category: String,
    /// Rising targets, at most 20.
    pub milestones: Vec<MilestoneConfig>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct MilestoneConfig {
    pub target: i64,
    pub present: PresentConfig,
}

fn default_achievements() -> Vec<AchievementConfig> {
    let gp = |n| PresentConfig::currency("GP", n);
    let coins = |n| PresentConfig::currency("PES_POINT", n);
    let a = |category: &str, steps: Vec<(i64, PresentConfig)>| AchievementConfig {
        category: category.into(),
        milestones: steps
            .into_iter()
            .map(|(target, present)| MilestoneConfig { target, present })
            .collect(),
    };
    vec![
        a(
            "PLAY_VSCOM_MATCH",
            vec![(1, gp(5_000)), (10, coins(50)), (50, coins(100))],
        ),
        a(
            "PLAY_RANK_MATCH",
            vec![(1, gp(5_000)), (10, coins(50)), (50, coins(100))],
        ),
        a("GET_PLAYER_BY_AGENT", vec![(1, gp(3_000)), (10, coins(30))]),
        a("GET_PLAYER_BY_SCOUT", vec![(1, gp(3_000)), (10, coins(30))]),
        a("GET_COACH", vec![(1, gp(3_000))]),
        a(
            "EXTEND_PLAYER_CONTRACT",
            vec![
                (1, gp(2_000)),
                (20, PresentConfig::item("EXTEND_PLAYER", 1)),
            ],
        ),
        a("RECV_PRESENT", vec![(1, gp(1_000)), (10, coins(20))]),
        a("SET_CLOUD_MATCH_SQUAD", vec![(1, gp(1_000))]),
        a("CHECK_TACTICS_COMPARISON_MENU", vec![(1, gp(1_000))]),
        a("GET_JUST_ONE_PLAYER_BY_SCOUT", vec![(1, gp(2_000))]),
        a("PERFECT_TEAM_SPIRIT", vec![(1, coins(20))]),
    ]
}

/// The login bonus: a cycle of presents, one a day, the first time a player
/// opens myClub that day. `docs/pes2021-community-myclub.md`, "Login bonus".
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct LoginBonus {
    pub enabled: bool,
    /// The hour, UTC, a new day starts.
    pub reset_hour: i64,
    /// Day 1 first; at most 9, the tiles the client's screen draws.
    pub days: Vec<PresentConfig>,
}

impl Default for LoginBonus {
    fn default() -> Self {
        let gp = |n| PresentConfig::currency("GP", n);
        Self {
            enabled: true,
            reset_hour: 0,
            days: vec![
                gp(1_000),
                gp(2_000),
                PresentConfig::currency("PES_POINT", 10),
                gp(3_000),
                PresentConfig::item("EXTEND_PLAYER", 1),
                gp(5_000),
                PresentConfig::currency("PES_POINT", 30),
            ],
        }
    }
}

/// One present: what it gives. `docs/pes2021-community-myclub.md` section
/// 1.10. `present_type` is a spelling of table `0x143801010`; which of the
/// other keys a type reads is listed beside each.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct PresentConfig {
    /// `GP`, `PES_POINT` (myClub Coins), `E_FOOTBALL_POINT`, `PLAYER`,
    /// `RENTAL_PLAYER`, `COACH`, `SCOUT` or `ITEM`. `AGENT` and `UNIFORM` are
    /// the client's too but are not hosted.
    pub present_type: String,
    /// The `gameplayer_id` of a `PLAYER` or `RENTAL_PLAYER`, the `coach_id`
    /// of a `COACH`, the one player of a `SPECIAL` `SCOUT`.
    pub entity_id: i64,
    /// The amount of a currency, items of an `ITEM`, scouts of a `SCOUT`.
    pub count: i64,
    /// A player's level.
    pub level: i64,
    /// Matches on a player's or a manager's contract; 0 takes
    /// `[myclub.contracts] length`.
    pub contract: i64,
    /// A `SCOUT`'s stars, 1 to 5.
    pub grade: i64,
    /// A `SCOUT`'s `TEAM` (its `skill_id` a club), or `SPECIAL` or
    /// `SPECIAL_AGENT` (`entity_id` its one player).
    pub skill_category: String,
    pub skill_id: i64,
    /// An `ITEM`'s `item_type` (table `0x1438017f0`) and `item_variation`
    /// (table `0x143801cc8`).
    pub item_type: String,
    pub item_variation: String,
}

impl Default for PresentConfig {
    fn default() -> Self {
        Self {
            present_type: String::new(),
            entity_id: 0,
            count: 1,
            level: 1,
            contract: 0,
            grade: 1,
            skill_category: String::new(),
            skill_id: 0,
            item_type: String::new(),
            item_variation: "NONE".into(),
        }
    }
}

impl PresentConfig {
    pub fn currency(kind: &str, count: i64) -> Self {
        Self {
            present_type: kind.into(),
            count,
            ..Default::default()
        }
    }

    pub fn item(item_type: &str, count: i64) -> Self {
        Self {
            present_type: "ITEM".into(),
            item_type: item_type.into(),
            count,
            ..Default::default()
        }
    }
}

/// An operator grant.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct GrantConfig {
    /// Unique and positive; a player receives each grant once.
    pub id: i64,
    /// The `pid`s it is for; empty for every player with a club.
    pub pids: Vec<i64>,
    pub title: String,
    pub body: String,
    /// Delivered from this moment.
    pub opens: Option<crate::moment::Moment>,
    /// Gone from the box, received or not, at this moment.
    pub deadline: Option<crate::moment::Moment>,
    pub present: PresentConfig,
}

/// A present left by every `every`th finished myClub match, vs COM and
/// online counted together.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct MatchPresentConfig {
    pub every: i64,
    pub title: String,
    pub present: PresentConfig,
}

impl Default for MatchPresentConfig {
    fn default() -> Self {
        Self {
            every: 5,
            title: String::new(),
            present: PresentConfig::item("EXTEND_PLAYER", 1),
        }
    }
}

/// Scouts: `docs/pes2021-community-myclub.md` section 1.4. The client holds
/// no scout table (none in `common/etc/pesdb`), so the scouts this server
/// hands out are generated: one per club and grade (specialist field
/// `TEAM`), and the tutorial's Special Scout. Every value is CHOSEN.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Scouts {
    /// Rarity weights by the set's grade, 1 to 5 stars. A set's grade is the
    /// mean of its scouts' grades, rounded (the client's own help text says
    /// so). Only rarities the candidates hold are drawn.
    pub rates: [Rates; 5],
    /// GP a scout sells for, by grade.
    pub sell_gp: [i64; 5],
    /// Chance in percent that a finished myClub match leaves a scout.
    pub award_chance: ByResult<i64>,
    /// Weights of an awarded scout's grade, 1 to 5 stars.
    pub award_grades: [i64; 5],
    /// The tutorial's three scouts: a Special Scout for one player and two
    /// club scouts of his club, which together narrow the list to him.
    pub tutorial: bool,
}

impl Default for Scouts {
    fn default() -> Self {
        let r = |white, bronze, silver, gold, black| Rates {
            white,
            bronze,
            silver,
            gold,
            black,
        };
        Self {
            rates: [
                r(60, 30, 10, 0, 0),
                r(30, 45, 20, 5, 0),
                r(10, 40, 35, 12, 3),
                r(0, 20, 45, 27, 8),
                r(0, 0, 30, 45, 25),
            ],
            sell_gp: [100, 300, 1_000, 3_000, 10_000],
            award_chance: ByResult {
                win: 100,
                draw: 100,
                loss: 100,
            },
            award_grades: [50, 30, 14, 5, 1],
            tutorial: true,
        }
    }
}

/// The agent the new-club tutorial's step `PROGRESS_CONTRACT_SPECIAL_AGENT`
/// has the player use "without spending any myClub Coins". While a player is
/// at that step and has not used it, the agent list holds it alone. Its coin
/// price is 0, which is what lets the client's Status Check enable "Pay with
/// myClub Coins" on an empty wallet; the client itself disables paying with
/// GP and buying coins during the tutorial. See
/// `docs/pes2021-community-myclub.md` section 1.3.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct TutorialAgent {
    /// Off: the tutorial lists the configured agents, which it cannot pay
    /// for on a new club's wallet.
    pub enabled: bool,
    /// An `agent_id` no `[[myclub.agents]]` entry uses.
    pub id: i64,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    /// A `[[myclub.pools]]` name. Empty: the starter pool, or the players of
    /// every starter club when there is none.
    pub pool: String,
    /// The GP price the tile shows. The agent list draws a tile only for an
    /// agent with a price, so it is not 0; the client does not offer GP
    /// during the tutorial, and the coin price is always 0.
    pub gp: i64,
    pub draws: i64,
    pub rates: Rates,
}

impl Default for TutorialAgent {
    fn default() -> Self {
        Self {
            enabled: true,
            id: 900_001,
            name: "Special Agent".into(),
            kind: "SA_SINGLE".into(),
            pool: String::new(),
            gp: 10_000,
            draws: 1,
            rates: Rates {
                white: 1,
                bronze: 1,
                silver: 1,
                gold: 1,
                black: 1,
            },
        }
    }
}

/// One agent. `docs/pes2021-community-myclub.md` section 1.3.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct AgentConfig {
    pub id: i64,
    pub name: String,
    /// `SA_RANDOM_BOX`, `SA_COMP_BOX`, `SA_SINGLE` or `TA_SINGLE` (table
    /// `0x143801e48`). Every type draws the same way here: boxes are not
    /// built, so a box agent draws with replacement.
    #[serde(rename = "type")]
    pub kind: String,
    /// A `[[myclub.pools]]` name.
    pub pool: String,
    /// Price in GP; 0 means not sold for GP.
    pub gp: i64,
    /// Price in coins; 0 means not sold for coins.
    pub coins: i64,
    /// Cards one use draws (`get_player_num`).
    pub draws: i64,
    /// Weights per rarity; a rarity left out is never drawn.
    pub rates: Rates,
    pub opens: Option<crate::moment::Moment>,
    pub closes: Option<crate::moment::Moment>,
    /// Uses per player; 0 is unlimited.
    pub limit: i64,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            kind: String::new(),
            pool: String::new(),
            gp: 0,
            coins: 0,
            draws: 1,
            rates: Rates::default(),
            opens: None,
            closes: None,
            limit: 0,
        }
    }
}

/// One agent the PES 2017, 2019 and 2020 card catalogues sell.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct CardAgent {
    pub id: i64,
    pub name: String,
    /// GP to buy (PES 2017) or to use (PES 2019, 2020).
    pub gp: i64,
    /// Players one use draws.
    pub draws: i64,
}

impl Default for CardAgent {
    fn default() -> Self {
        Self {
            id: 1,
            name: "Standard Agent".into(),
            gp: 5_000,
            draws: 1,
        }
    }
}

/// `[myclub.card_economy]`: GP for the title catalogues of
/// `crate::pes2017_myclub`. Every value is CHOSEN; no price or reward of
/// Konami's has been read for these titles. Coins are not hosted: a purchase
/// paid in coins is refused as unaffordable.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct CardEconomy {
    /// A club's GP until its first change.
    pub start_gp: i64,
    /// GP a finished vs COM match pays, by result.
    pub reward_win: i64,
    pub reward_draw: i64,
    pub reward_loss: i64,
    /// GP a sold player pays.
    pub player_sell_gp: i64,
    /// GP to renew one player's contract, and the matches that adds.
    pub player_extend_gp: i64,
    pub extend_matches: i64,
    /// GP a manager costs on the market, and the share of it a sold manager
    /// pays back, in percent.
    pub coach_gp: i64,
    pub coach_sell_percent: i64,
    /// GP to renew a manager's contract, and the matches that adds. The same
    /// matches are added by `CMD_UPDATE_MYCLUB_COACH_CONTRACT`, free.
    pub coach_extend_gp: i64,
    pub coach_extend_matches: i64,
    /// Managers a club may hold.
    pub coaches_max: usize,
    /// Managers on the market: this many, from the lowest `coach_id` up.
    pub market_coaches: usize,
    /// Days the market's listing runs before the client is told it ends.
    pub market_days: i64,
    pub agents: Vec<CardAgent>,
}

impl Default for CardEconomy {
    fn default() -> Self {
        Self {
            start_gp: 100_000,
            reward_win: 2_500,
            reward_draw: 1_500,
            reward_loss: 1_000,
            player_sell_gp: 500,
            player_extend_gp: 300,
            extend_matches: 10,
            coach_gp: 5_000,
            coach_sell_percent: 50,
            coach_extend_gp: 1_000,
            coach_extend_matches: 10,
            coaches_max: 20,
            market_coaches: 30,
            market_days: 7,
            agents: vec![CardAgent::default()],
        }
    }
}

/// Draw weights by rarity, each 0 unless given.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Rates {
    pub white: i64,
    pub bronze: i64,
    pub silver: i64,
    pub gold: i64,
    pub black: i64,
}

impl Default for MyclubConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            game_dir: String::new(),
            pesdb_dir: String::new(),
            pes2017_game_dir: String::new(),
            pes2017_pesdb_dir: String::new(),
            pes2015_game_dir: String::new(),
            pes2015_pesdb_dir: String::new(),
            pes2016_game_dir: String::new(),
            pes2016_pesdb_dir: String::new(),
            pes2018_game_dir: String::new(),
            pes2018_pesdb_dir: String::new(),
            pes2019_game_dir: String::new(),
            pes2019_pesdb_dir: String::new(),
            pes2020_game_dir: String::new(),
            pes2020_pesdb_dir: String::new(),
            card_economy: CardEconomy::default(),
            overall_overrides: String::new(),
            default_overall: 70,
            inventory_max: 300,
            coaches_max: 50,
            history_keep: 100,
            start: Start::default(),
            rarity: RarityBands::default(),
            levels: Levels::default(),
            contracts: Contracts::default(),
            rewards: Rewards::default(),
            starter: Starter::default(),
            pools: Vec::new(),
            coaches: Vec::new(),
            agents: Vec::new(),
            default_market: true,
            coach_market_days: 7,
            agent_market_days: 7,
            tutorial_agent: TutorialAgent::default(),
            scouts: Scouts::default(),
            presents_max: 200,
            present_days: 30,
            presents: Vec::new(),
            match_presents: vec![MatchPresentConfig {
                title: "Contract Renewal Ticket".into(),
                ..Default::default()
            }],
            login_bonus: LoginBonus::default(),
            achievements: default_achievements(),
            store: Vec::new(),
            weekly_points: ByResult {
                win: 3,
                draw: 1,
                loss: 0,
            },
            weekly_season: WeeklySeason::default(),
            manager_items: ManagerItems::default(),
            tactical_training: TacticalTraining::default(),
            trades: Trades::default(),
            trainers: Trainers::default(),
            coach_norma: CoachNorma::default(),
            auctions: Auctions::default(),
            loans: Loans::default(),
        }
    }
}

/// Trainers (`docs/pes2021-community-myclub.md`, "Trainers"): what a card
/// converted into a trainer is worth, and what the special trainer items
/// (`SPECIAL_TRAINING_COACH`) give.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Trainers {
    /// Trainers a player may hold.
    pub max: usize,
    /// Experience a trainer gives, by the rarity of the card it was.
    pub exp: ByRarity<i64>,
    /// Added for each level the card had above 1.
    pub exp_per_level: i64,
    /// Experience of a special trainer item, by variation: `SMALL`,
    /// `MEDIUM`, `LARGE`.
    pub item_exp: [i64; 3],
}

impl Default for Trainers {
    fn default() -> Self {
        Self {
            max: 100,
            exp: ByRarity {
                white: 300,
                bronze: 500,
                silver: 1_000,
                gold: 2_000,
                black: 4_000,
            },
            exp_per_level: 20,
            item_exp: [1_000, 3_000, 6_000],
        }
    }
}

/// Balances a new club starts with.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Start {
    pub gp: i64,
    pub coins: i64,
    pub efp: i64,
}

impl Default for Start {
    fn default() -> Self {
        Self {
            gp: 100_000,
            coins: 0,
            efp: 0,
        }
    }
}

/// One value per rarity.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ByRarity<T> {
    pub white: T,
    pub bronze: T,
    pub silver: T,
    pub gold: T,
    pub black: T,
}

impl<T: Copy> ByRarity<T> {
    pub fn get(&self, r: crate::pes2021_myclub_catalogue::Rarity) -> T {
        use crate::pes2021_myclub_catalogue::Rarity::*;
        match r {
            White => self.white,
            Bronze => self.bronze,
            Silver => self.silver,
            Gold => self.gold,
            Black => self.black,
        }
    }
}

/// One value per match result.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ByResult<T> {
    pub win: T,
    pub draw: T,
    pub loss: T,
}

impl<T: Copy> ByResult<T> {
    pub fn get(&self, r: crate::pes2021_myclub_catalogue::Outcome) -> T {
        use crate::pes2021_myclub_catalogue::Outcome::*;
        match r {
            Win => self.win,
            Draw => self.draw,
            Loss => self.loss,
        }
    }
}

/// The lowest overall of each rarity; below `bronze` is white.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct RarityBands {
    pub black: i64,
    pub gold: i64,
    pub silver: i64,
    pub bronze: i64,
}

impl Default for RarityBands {
    fn default() -> Self {
        Self {
            black: 85,
            gold: 80,
            silver: 75,
            bronze: 70,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Levels {
    /// Level cap by rarity.
    pub cap: ByRarity<i64>,
    /// Experience from level 1 to 2; each later step needs
    /// `exp_per_level * exp_growth^(level-1)`.
    pub exp_per_level: i64,
    pub exp_growth: f64,
    pub exp_per_match: ByResult<i64>,
    /// The share a card that came on from the bench earns. Reserved: which
    /// cards started is not read from a result report yet, so every card that
    /// played earns the full amount.
    pub exp_bench: f64,
}

impl Default for Levels {
    fn default() -> Self {
        Self {
            cap: ByRarity {
                white: 30,
                bronze: 35,
                silver: 40,
                gold: 45,
                black: 50,
            },
            exp_per_level: 100,
            exp_growth: 1.08,
            exp_per_match: ByResult {
                win: 150,
                draw: 120,
                loss: 100,
            },
            exp_bench: 0.5,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Contracts {
    /// Matches a renewal adds.
    pub length: i64,
    pub renew_gp: ByRarity<i64>,
    pub renew_gp_per_level: i64,
    pub renew_coins: ByRarity<i64>,
    pub sell_gp: ByRarity<i64>,
    /// `[lowest overall, gameplayer_cost]`, highest band first.
    pub cost_by_overall: Vec<[i64; 2]>,
}

impl Default for Contracts {
    fn default() -> Self {
        Self {
            length: 10,
            renew_gp: ByRarity {
                white: 300,
                bronze: 600,
                silver: 1200,
                gold: 2500,
                black: 5000,
            },
            renew_gp_per_level: 50,
            renew_coins: ByRarity {
                white: 10,
                bronze: 20,
                silver: 40,
                gold: 60,
                black: 100,
            },
            sell_gp: ByRarity {
                white: 500,
                bronze: 1000,
                silver: 3000,
                gold: 8000,
                black: 20000,
            },
            cost_by_overall: vec![[85, 10], [80, 7], [75, 4], [70, 2], [0, 1]],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Rewards {
    pub gp: ByResult<i64>,
    pub coins: ByResult<i64>,
    pub efp: ByResult<i64>,
    /// Online matches pay this much more than vs COM.
    pub online_factor: f64,
    /// The COM levels a player moves through, from the client's
    /// `cpu_level` spellings.
    pub com_ladder: Vec<String>,
    pub com_start: String,
    /// Consecutive wins to move up a level.
    pub com_promote_after: i64,
    /// Consecutive losses to move down.
    pub com_demote_after: i64,
    /// Clubs vs COM draws its opponent from. Empty: every club with at least
    /// 18 assigned players.
    pub com_teams: Vec<i64>,
}

impl Default for Rewards {
    fn default() -> Self {
        Self {
            gp: ByResult {
                win: 2500,
                draw: 1500,
                loss: 1000,
            },
            coins: ByResult {
                win: 0,
                draw: 0,
                loss: 0,
            },
            efp: ByResult {
                win: 50,
                draw: 30,
                loss: 20,
            },
            online_factor: 1.5,
            com_ladder: [
                "VERYEASY", "EASY", "NORMAL", "HARD", "VERYHARD", "HARDEST", "LEGEND",
            ]
            .map(String::from)
            .to_vec(),
            com_start: "NORMAL".into(),
            com_promote_after: 3,
            com_demote_after: 3,
            com_teams: Vec::new(),
        }
    }
}

/// What `CMD_CREATE_MYCLUB_TEAM` grants.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Starter {
    /// A pool to draw 18 cards from. Empty: the 18 first players, in squad
    /// order, of one club from [`Self::teams`]. A club's own squad is the
    /// default because it holds goalkeepers and every line in lineup order,
    /// where 18 random draws need not; a draw only puts a goalkeeper first
    /// (see `crate::pes2021_myclub_economy::starter_ids`).
    pub pool: String,
    /// Clubs a starter squad can be. Empty: every club with at least 18
    /// assigned players.
    pub teams: Vec<i64>,
    /// Matches on each starter card's contract.
    pub contract: i64,
    /// Managers offered at creation, by `coach_id`. Empty: every
    /// `MyclubCoach.bin` manager.
    pub coaches: Vec<i64>,
    /// Players offered on loan at creation, by `gameplayer_id`, each a
    /// goalkeeper: the new-club tutorial swaps the loan with the squad's
    /// goalkeeper (READ). Empty: from each of the first five starter clubs,
    /// the first goalkeeper past that club's 18 in squad order (see
    /// `crate::pes2021_myclub_catalogue::Catalogue::starter_rentals`).
    pub rentals: Vec<i64>,
    /// Matches on the loan.
    pub rental_contract: i64,
}

impl Default for Starter {
    fn default() -> Self {
        Self {
            pool: String::new(),
            teams: Vec::new(),
            contract: 10,
            coaches: Vec::new(),
            rentals: Vec::new(),
            rental_contract: 5,
        }
    }
}

/// A named set of players, by filters. Every filter given must hold.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct PoolConfig {
    pub name: String,
    /// `[lowest, highest]`, inclusive.
    pub overall: Option<[i64; 2]>,
    pub teams: Vec<i64>,
    pub ids: Vec<i64>,
    pub exclude: Vec<i64>,
}

/// One manager's values.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct CoachConfig {
    /// A `coach_id` as the client knows it: a `Coach.bin` id as it is, or a
    /// `MyclubCoach.bin` id with bit 19 set (6 is 524294; see
    /// `pes_gamedata::pesdb::MYCLUB_COACH_ID_BIT`).
    pub id: i64,
    pub gp: i64,
    pub coins: i64,
    pub contract: i64,
    pub overall: i64,
    pub management: i64,
    /// Familiarity (％) in thousandths of a percent, as the wire carries it
    /// (`crate::pes2021_myclub_items::FAMILIARITY_MAX`): 60,000 is 60％.
    pub adaptability_rate: i64,
}

impl Default for CoachConfig {
    fn default() -> Self {
        Self {
            id: 0,
            gp: 20_000,
            coins: 0,
            contract: 10,
            overall: 70,
            management: 50,
            adaptability_rate: 60_000,
        }
    }
}
