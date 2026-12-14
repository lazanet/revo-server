//! PES 2017's myClub cards: a starter squad from the operator's own PES 2017
//! database, the card and manager lists, the main squad's cards, vs COM
//! opponents and results, and the Records strip. Answered by
//! `crate::pes2021_myclub` for a PES 2017 connection when `[myclub]
//! pes2017_game_dir` names an install.
//!
//! PES 2021's economy (`crate::pes2021_myclub_economy`) is not reused: PES
//! 2017's cards have no `gameplayer_unique_id` (a card is its player's
//! `gameplayer_id`) and no abilities on the wire, its player ids are its own
//! database's, and no price, reward or contract of its own has been read.
//! What is hosted here is what a club needs to field a squad and keep its
//! results, plus the GP economy of `crate::pes2017_myclub_market` (a balance,
//! vs COM rewards, the manager and agent markets, selling and renewing).
//! Coins, scouts and the auction house are not hosted.
//!
//! # Shapes, READ from the decoders
//!
//! Found through each `Cmd<Name>Result` class's vtable (slot 2 of the second
//! vtable, as for `CMD_GET_MYCLUB_DIVISION_INFO`'s `0x3feb24f`):
//!
//! - `CMD_GET_MYCLUB_GAMEPLAYERLIST`, `0x3f8598d`: `gameplayer_list`, a list
//!   of records (216 bytes each in the client) of `gameplayer_id`, `games`,
//!   `goal`, `assist`, `injury` (a record of `part`, `symptom`, `level`,
//!   `level_no_self_conscious`, `mcount_left`), `tiredness`,
//!   `contract_term`, `gameplayer_cost`, `rating`, `concept` (a record of
//!   the fourteen tactics values), `is_rental`, `sell_gp`, `contract_gp`,
//!   `contract_pes_point`, `uniform_number`, `level_info` (a record of
//!   `level`, `level_limit`, `exp_total`, `exp_current_level`,
//!   `exp_to_next_level`), `is_protected`, `redcard_info_list`; then
//!   `gameplayer_list_num` and `gameplayer_list_max`.
//! - `CMD_GET_MYCLUB_MAIN_SQUAD`, `0x3f3d697`: `squad` (a record of
//!   `squad_id`, `name`, `member_list` of `gameplayer_id`, `uniform_number`,
//!   `player_level`, then `member_num`, `is_entry_compe`, `coach_id_list`,
//!   `gameplan_data_size`, `gameplan_data`), `gameplayer_list` (the card
//!   records above), `gameplayer_list_num`, `coach_list` (records of
//!   `coach_id`, `contract_term`, the two concepts, `formation_data`,
//!   `overall`, `management`, `adaptability`, `adaptability_rate`, the three
//!   prices, the three `current_point_*`, `is_use_variable_formation`,
//!   `is_coach_texture_use`), `coach_list_num`.
//! - `CMD_GET_MYCLUB_COACHLIST`, `0x3f82e3c`: `coach_list` of the same
//!   records, `coach_list_num`.
//! - `CMD_GET_MYCLUB_SQUADLIST`, `0x3f7a00f`: `squad_list` of the `squad`
//!   records, `squad_list_num`, `main_squad_id`, `cloud_squad_id`.
//! - `CMD_GET_MYCLUB_MAINMENU_INFO`, `0x3f358a3`: counters, then
//!   `com_result_list` (records of `team_id`, `com_level`, `oppo_level`,
//!   `game_result`, which defaults to `LOSE`) and `game_result_wdl` (records
//!   of `team_id` and `game_result`, `LOSE` by default), PES 2021's shape.
//! - `CMD_GET_MYCLUB_VSCOM_OPPONENT`, `0x3ffe51c`: `side`, `cpu_level`,
//!   `team_name`, `team_name_short`, `base_team_id`, `team_data` (the
//!   `squad` record), `pes_pname`, `gametime`, `concept_data` and
//!   `team_name_commentary_id`, PES 2021's shape.
//!
//! What the client does with each value beyond decoding it is not read
//! here; where PES 2021's handler for the same field was read, its meaning
//! is carried over and marked INFERRED.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use pes_proto::{KvMessage, KvValue};

use crate::envelope::{self, ResultCode};
use crate::pes2021_myclub_book::{parse_results, results_line, LastResult, LAST_RESULTS};
use crate::pes2021_myclub_catalogue::Outcome;
use crate::pes2021_myclub_economy::{reported_score, winner};
use crate::player_settings::{self, Fields, PlayerSettings};

/// Cards a starter squad holds: eleven and seven substitutes. CHOSEN, the
/// size PES 2021's starter squad has (`crate::pes2021_myclub_catalogue`).
pub const SQUAD_SIZE: usize = 18;
/// `gameplayer_list_max`. CHOSEN.
pub const INVENTORY_MAX: i64 = 300;
/// A card's contract in matches. CHOSEN, and it does not run down: nothing
/// here can renew a PES 2017 contract, so one that ran out would leave the
/// club unable to field a squad for good.
pub const CONTRACT_MATCHES: i64 = 50;
/// `contract_term` per match on the wire. INFERRED from PES 2021, where the
/// card screens divide by 90 (`crate::pes2021_myclub_economy::wire_term`).
pub const TERM_PER_MATCH: i64 = 90;
/// The COM's level when nothing else names one. CHOSEN; the client sends
/// `NORMAL` in its own main menu request.
pub const DEFAULT_CPU_LEVEL: &str = "NORMAL";

/// `scout_agent_max` in `CMD_GET_MYCLUB_USER_INFO`: how many scouts a club
/// may hold. READ: the reply's decoder (`0x3ffc322`) keeps it as a number
/// (result object `+0x114`). Without it the client takes the club's slots as
/// none and refuses vs COM before sending anything, "You have no slots
/// available for another Scout" (OBSERVED; the flow's `2_scout_max` exit of
/// `ProcessCheckMatchSquadVsCom`). That this value is the one compared is
/// INFERRED from that and from the run after it was sent. The number is
/// CHOSEN: no scouts are handed out here, so any positive count leaves room.
pub const SCOUT_SLOTS: i64 = 100;

/// The record keys. CHOSEN; `pes2017.` keeps them apart from PES 2021's,
/// whose player ids are another database's.
pub const CARDS_KEY: &str = "pes2017.myclub.cards";
pub const RECORD_KEY: &str = "pes2017.myclub.record";

/// Which title's cards these are. The record shapes and the storage keys
/// differ; the rest (a starter squad of a club's first eighteen players,
/// vs COM, the Records strip) is shared. PES 2019 and PES 2020 are the
/// `gameplayer_unique_id` generation (`crate::pes2019_myclub`). PES 2018 is
/// PES 2017's card record plus the fields its own decoders add (READ in
/// `corpus/pes2018/reference/command-schema.txt`: `default_overall` on a
/// card, `coach_unique_id` on a manager, and no `gameplayer_unique_id` or
/// `default_rarity`, which only PES 2019's schema reads).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Gen {
    /// PES 2015: cards carry `position` and `overall` and no `level_info`, a
    /// squad names one `coach_id`, and `CMD_GET_MYCLUB_MAIN_SQUAD` sends one
    /// `coach` record (READ in `corpus/pes2015/reference/command-schema.txt`).
    Pes2015,
    /// PES 2016: PES 2017's card and squad records, without `is_protected`
    /// and the red card fields; market agents carry `rarity` where PES
    /// 2017's carry `grade` (READ in `corpus/pes2016/reference`).
    Pes2016,
    #[default]
    Pes2017,
    Pes2018,
    Pes2019,
    Pes2020,
}

impl Gen {
    pub fn title(self) -> pes_proto::Title {
        match self {
            Gen::Pes2015 => pes_proto::Title::Pes2015,
            Gen::Pes2016 => pes_proto::Title::Pes2016,
            Gen::Pes2017 => pes_proto::Title::Pes2017,
            Gen::Pes2018 => pes_proto::Title::Pes2018,
            Gen::Pes2019 => pes_proto::Title::Pes2019,
            Gen::Pes2020 => pes_proto::Title::Pes2020,
        }
    }

    pub fn from_title(title: pes_proto::Title) -> Option<Self> {
        [
            Gen::Pes2015,
            Gen::Pes2016,
            Gen::Pes2017,
            Gen::Pes2018,
            Gen::Pes2019,
            Gen::Pes2020,
        ]
        .into_iter()
        .find(|g| g.title() == title)
    }

    /// The cards and the manager. CHOSEN, per title, like [`CARDS_KEY`].
    pub fn cards_key(self) -> &'static str {
        match self {
            Gen::Pes2015 => "pes2015.myclub.cards",
            Gen::Pes2016 => "pes2016.myclub.cards",
            Gen::Pes2017 => CARDS_KEY,
            Gen::Pes2018 => "pes2018.myclub.cards",
            Gen::Pes2019 => "pes2019.myclub.cards",
            Gen::Pes2020 => "pes2020.myclub.cards",
        }
    }

    /// The vs COM record and Last 20 strip.
    pub fn record_key(self) -> &'static str {
        match self {
            Gen::Pes2015 => "pes2015.myclub.record",
            Gen::Pes2016 => "pes2016.myclub.record",
            Gen::Pes2017 => RECORD_KEY,
            Gen::Pes2018 => "pes2018.myclub.record",
            Gen::Pes2019 => "pes2019.myclub.record",
            Gen::Pes2020 => "pes2020.myclub.record",
        }
    }

    /// Whether a card carries `gameplayer_unique_id` and `default_rarity`:
    /// PES 2019's schema reads them, PES 2018's does not.
    pub fn unique_ids(self) -> bool {
        matches!(self, Gen::Pes2019 | Gen::Pes2020)
    }

    /// Whether the manager market sells agents as flat tiles to buy and hold
    /// before using (`CMD_BUY_MYCLUB_MARKET_AGENT`, a `gameplayer` reply): READ
    /// in PES 2017's and PES 2018's schemas, which list the buy command and
    /// `CMD_USE_MYCLUB_AGENT` reading `gameplayer`. PES 2019's use command
    /// reads `gameplayer_list` and sends `use_pes_point`, and its market tiles
    /// nest an `agent` record.
    pub fn flat_agents(self) -> bool {
        matches!(
            self,
            Gen::Pes2015 | Gen::Pes2016 | Gen::Pes2017 | Gen::Pes2018
        )
    }

    /// Whether a manager carries `coach_unique_id` and a squad
    /// `coach_unique_id_list`: PES 2018's schema is the first to read them.
    pub fn coach_unique_ids(self) -> bool {
        matches!(self, Gen::Pes2018 | Gen::Pes2019 | Gen::Pes2020)
    }

    /// Whether a card carries `default_overall`, read from PES 2018 on.
    fn default_overall(self) -> bool {
        matches!(self, Gen::Pes2018 | Gen::Pes2019 | Gen::Pes2020)
    }

    /// PES 2015 and PES 2016, whose market manager tiles and agent tiles
    /// carry the values their decoders read (`overall`, `management`,
    /// `adaptability`, `name_jp`) although they sell agents flat.
    pub fn early(self) -> bool {
        matches!(self, Gen::Pes2015 | Gen::Pes2016)
    }

    /// Whether the squad record names its manager as one `coach_id` and the
    /// main squad sends one `coach` record: PES 2015's decoders (READ).
    pub fn single_coach(self) -> bool {
        self == Gen::Pes2015
    }

    /// The agent `type` text the Top Agent list filters on. PES 2015 (READ,
    /// `0xb357a0`, table `0x1d36930`): `FREE`, `PAY` or `SPECIAL`, the
    /// Top Agent list (`OnlineMyClubAgentListPay`, constructor `0xa71870`)
    /// taking only `PAY` and `SPECIAL`; an agent with no `type` counted as
    /// `FREE` and left the list empty (OBSERVED, and fixed by sending `PAY`).
    /// PES 2016 (READ, table `0x1e88b20`): `SCOUT`, `TOP` or `SPECIAL`;
    /// `TOP` is CHOSEN for the Top Agent tile, not yet run on a client. Both
    /// decoders read `rarity` as a number, sent as 0.
    pub fn agent_class(self) -> Option<&'static str> {
        match self {
            Gen::Pes2015 => Some("PAY"),
            Gen::Pes2016 => Some("TOP"),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Gen::Pes2015 => "PES 2015",
            Gen::Pes2016 => "PES 2016",
            Gen::Pes2017 => "PES 2017",
            Gen::Pes2018 => "PES 2018",
            Gen::Pes2019 => "PES 2019",
            Gen::Pes2020 => "PES 2020",
        }
    }
}

/// The commands answered here, for a PES 2017 connection with a catalogue.
/// `CMD_GET_MYCLUB_MAIN_SQUAD` is `crate::pes2021_myclub`'s, which adds
/// [`squad_cards`] to it, and `CMD_GET_GAMERESULTS` is answered for
/// `game_res_type` `MYCLUB` only.
pub const COMMANDS: &[&str] = &[
    "CMD_GET_MYCLUB_GAMEPLAYERLIST",
    "CMD_GET_MYCLUB_COACHLIST",
    "CMD_GET_MYCLUB_MAINMENU_INFO",
    "CMD_GET_MYCLUB_COM_MATCH_INFO",
    "CMD_GET_MYCLUB_VSCOM_OPPONENT",
    "CMD_SET_MYCLUB_VSCOM_GAMERESULT",
    "CMD_GET_MYCLUB_DEFAULT_COACHLIST",
    "CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST",
    "CMD_GET_MYCLUB_MARKET_COACHLIST",
    "CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE",
    "CMD_BUY_MYCLUB_MARKET_COACH",
    "CMD_SELL_MYCLUB_GAMEPLAYER",
    "CMD_SELL_MYCLUB_COACH",
    "CMD_EXTEND_MYCLUB_GAMEPLAYER",
    "CMD_EXTEND_MYCLUB_COACH",
    "CMD_UPDATE_MYCLUB_COACH_CONTRACT",
    "CMD_GET_MYCLUB_MARKET_AGENTLIST",
    "CMD_BUY_MYCLUB_MARKET_AGENT",
    "CMD_USE_MYCLUB_AGENT",
    "CMD_GET_MYCLUB_AGENTLIST",
    "CMD_GET_MYCLUB_AGENT_DRAW_RATE",
];

/// How many managers and loan players club creation offers. CHOSEN: the
/// client's lists scroll, and Konami's own counts are not known.
pub const STARTER_OFFERS: usize = 5;

/// The manager values the client's reply decoders read (READ, PES 2018
/// decoder of `CMD_GET_MYCLUB_DEFAULT_COACHLIST` at `0x141a7bc80`:
/// `overall`, `management`, `adaptability` and `adaptability_rate` as
/// integers). The database holds no such values, so the numbers are CHOSEN:
/// `CoachConfig`'s defaults for `overall` (the Leadership column),
/// `management` (Management Skills) and `adaptability_rate` (thousandths of
/// a percent), and the same 50 as `management` for `adaptability` (the
/// Adaptability column; OBSERVED on PES 2018 that `adaptability_rate` alone
/// leaves that column at 0 while the other two columns show their values).
pub(crate) const COACH_OVERALL: i64 = 70;
pub(crate) const COACH_MANAGEMENT: i64 = 50;
pub(crate) const COACH_ADAPTABILITY: i64 = 50;
pub(crate) const COACH_ADAPTABILITY_RATE: i64 = 60_000;

/// How long a loan offer stays open, in seconds. CHOSEN, as PES 2021's
/// (`crate::pes2021_myclub_economy`).
const OFFER_SECONDS: i64 = 30 * 86_400;

/// A club a squad can be made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Club {
    pub id: i64,
    pub name: String,
    pub short_name: String,
    /// Its manager, when `Coach.bin` holds the one `Team.bin` names.
    pub coach: Option<i64>,
    /// Players and shirt numbers in the database's squad order.
    pub members: Vec<(i64, i64)>,
}

/// What a PES 2017 database gives myClub, built once at start-up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalogue {
    pub gen: Gen,
    pub players: HashMap<i64, String>,
    pub coaches: BTreeSet<i64>,
    pub clubs: BTreeMap<i64, Club>,
    /// Prices and rewards, `[myclub.card_economy]`. CHOSEN.
    pub terms: crate::pes2021_myclub_config::CardEconomy,
    /// What an operator changed about the agents since start-up.
    pub tuning: crate::pes2017_myclub_tuning::CardTuning,
    /// The clubs with [`SQUAD_SIZE`] players, in id order: the starter
    /// squads and the vs COM opponents.
    pub full: Vec<i64>,
}

pub type Shared = Arc<Catalogue>;

/// A title's card catalogue, built when it is first needed.
///
/// A catalogue holds every player and club of one title's database, 12 to 17
/// MB resident each on a real install, and a small VM that serves several
/// titles should pay for the ones a client has actually asked for. The loader
/// runs on the first [`get`](Self::get), under a `OnceLock`, so concurrent
/// first callers wait for one load rather than starting several. A load that
/// fails is logged once and the title then answers as if it had no cards
/// until the process restarts.
pub struct CardSource {
    gen: Gen,
    loader: Box<dyn Fn() -> Result<Catalogue, String> + Send + Sync>,
    cell: std::sync::OnceLock<Option<Shared>>,
    prefetching: std::sync::atomic::AtomicBool,
    /// Shared with the catalogue once it loads, so a tuning made before the
    /// first client connects is already in force.
    tuning: crate::pes2017_myclub_tuning::CardTuning,
}

impl std::fmt::Debug for CardSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CardSource")
            .field("gen", &self.gen)
            .field("loaded", &self.is_loaded())
            .finish()
    }
}

/// Identity: two sources are equal when they are the same one, which is what
/// the configuration that holds them needs to compare.
impl PartialEq for CardSource {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Eq for CardSource {}

impl CardSource {
    /// A catalogue built already.
    pub fn ready(catalogue: Shared) -> Arc<Self> {
        let cell = std::sync::OnceLock::new();
        let gen = catalogue.gen;
        let tuning = catalogue.tuning.clone();
        let _ = cell.set(Some(catalogue));
        Arc::new(Self {
            gen,
            loader: Box::new(|| Err("already built".into())),
            cell,
            prefetching: std::sync::atomic::AtomicBool::new(true),
            tuning,
        })
    }

    /// A catalogue built by `loader` on first use.
    pub fn lazy(
        gen: Gen,
        loader: impl Fn() -> Result<Catalogue, String> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            gen,
            loader: Box::new(loader),
            cell: std::sync::OnceLock::new(),
            prefetching: std::sync::atomic::AtomicBool::new(false),
            tuning: Default::default(),
        })
    }

    /// The agent tunings of this title, usable before the catalogue loads.
    pub fn tuning(&self) -> &crate::pes2017_myclub_tuning::CardTuning {
        &self.tuning
    }

    /// The generation this source builds for, known without loading.
    pub fn gen(&self) -> Gen {
        self.gen
    }

    pub fn is_loaded(&self) -> bool {
        self.cell.get().is_some()
    }

    /// The catalogue, loading it on the first call. `None` when the load failed.
    pub fn get(&self) -> Option<&Shared> {
        self.cell
            .get_or_init(|| match (self.loader)() {
                Ok(catalogue) => Some(Arc::new(catalogue.with_tuning(self.tuning.clone()))),
                Err(e) => {
                    tracing::error!(title = ?self.gen.title(), error = %e, "the myClub cards did not load; this title serves none");
                    None
                }
            })
            .as_ref()
    }

    /// True for exactly one caller until the catalogue is loaded: the one that
    /// should start a background [`get`](Self::get) so the first card command
    /// finds it built.
    pub fn claim_prefetch(&self) -> bool {
        !self
            .prefetching
            .swap(true, std::sync::atomic::Ordering::AcqRel)
    }
}

impl Catalogue {
    /// The same catalogue priced by `terms`.
    pub fn with_terms(mut self, terms: crate::pes2021_myclub_config::CardEconomy) -> Self {
        self.tuning.configure(&terms.agents);
        self.terms = terms;
        self
    }

    /// The same catalogue read through `tuning`, which is how the panel's
    /// handle reaches a catalogue that loads after it was made.
    pub fn with_tuning(mut self, tuning: crate::pes2017_myclub_tuning::CardTuning) -> Self {
        tuning.configure(&self.terms.agents);
        self.tuning = tuning;
        self
    }

    pub fn build(db: &pes_gamedata::pes2017::Database) -> Result<Self, String> {
        Self::build_for(Gen::Pes2017, db)
    }

    /// `db` read for `gen`'s title; every title's database is in
    /// [`pes_gamedata::pes2017::Database`]'s shape.
    pub fn build_for(gen: Gen, db: &pes_gamedata::pes2017::Database) -> Result<Self, String> {
        let players: HashMap<i64, String> = db
            .players
            .iter()
            .map(|p| (i64::from(p.id), p.name.clone()))
            .collect();
        let coaches: BTreeSet<i64> = db.coaches.iter().map(|c| i64::from(c.id)).collect();
        let mut squads: HashMap<u32, Vec<(u8, i64, i64)>> = HashMap::new();
        for a in &db.assignments {
            if players.contains_key(&i64::from(a.player_id)) {
                squads.entry(a.team_id).or_default().push((
                    a.rank,
                    i64::from(a.player_id),
                    i64::from(a.number),
                ));
            }
        }
        let mut clubs = BTreeMap::new();
        for t in &db.teams {
            let mut members = squads.remove(&t.id).unwrap_or_default();
            members.sort_by_key(|(rank, gid, _)| (*rank, *gid));
            let coach = Some(i64::from(t.coach_id)).filter(|c| coaches.contains(c));
            clubs.insert(
                i64::from(t.id),
                Club {
                    id: i64::from(t.id),
                    name: t.name.clone(),
                    short_name: t.short_name.clone(),
                    coach,
                    members: members
                        .into_iter()
                        .map(|(_, gid, number)| (gid, number))
                        .collect(),
                },
            );
        }
        let full: Vec<i64> = clubs
            .values()
            .filter(|c| c.members.len() >= SQUAD_SIZE)
            .map(|c| c.id)
            .collect();
        if full.is_empty() {
            return Err(format!(
                "no team in the {} database has {SQUAD_SIZE} players",
                gen.name()
            ));
        }
        Ok(Self {
            gen,
            players,
            coaches,
            clubs,
            terms: Default::default(),
            tuning: Default::default(),
            full,
        })
    }

    /// The club `n` picks, spread over [`Self::full`]. CHOSEN: a fixed mix
    /// of `n` rather than a draw, so a player's starter squad and opponents
    /// do not depend on anything but the player and its record.
    fn pick(&self, n: i64) -> &Club {
        &self.clubs[&self.full[self.pick_index(n)]]
    }

    fn pick_index(&self, n: i64) -> usize {
        let i = (n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33;
        i as usize % self.full.len()
    }

    /// The [`Self::full`] clubs from `n`'s pick on, wrapping once.
    fn clubs_from(&self, n: i64) -> impl Iterator<Item = &Club> {
        let start = self.pick_index(n);
        (0..self.full.len()).map(move |k| &self.clubs[&self.full[(start + k) % self.full.len()]])
    }
}

/// The club a PES 2017 player's own team is based on (`base_team_id`):
/// the stored one when PES 2017's database has it, else the club its
/// starter squad came from (CHOSEN). A club made in PES 2021 keeps PES
/// 2021's id, which PES 2017's `Team.bin` may not hold: Anderlecht, 174,
/// is not among its 501 teams (READ, this install). With it the client
/// left its own side empty, every slot of `CMD_SEND_MATCH_TEAM_INFO`'s
/// `starting_order` zero and the COM's filled, and a vs COM match ended
/// in `LOAD_TIMEOUT` a minute into loading (OBSERVED); that the unknown
/// team is the cause is INFERRED from the COM side, named by a PES 2017
/// id, being the one that loaded.
pub fn base_team(cat: &Catalogue, pid: i64, stored: Option<i64>) -> i64 {
    stored
        .filter(|id| cat.clubs.contains_key(id))
        .unwrap_or_else(|| cat.pick(pid).id)
}

/// One card. A PES 2017 card is its player: there is no unique id beside
/// `gameplayer_id` (READ, the decoders above).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub gid: i64,
    pub number: i64,
    pub games: i64,
    pub goals: i64,
    pub assists: i64,
}

/// What a player's PES 2017 club holds besides its squads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Club17 {
    pub gen: Gen,
    pub cards: Vec<Card>,
    pub coach: Option<i64>,
    pub com_matches: i64,
    pub com_wins: i64,
    pub com_draws: i64,
    pub com_losses: i64,
    pub cont_win: i64,
    pub cont_win_max: i64,
    pub goals_for: i64,
    pub goals_against: i64,
    pub results: Vec<LastResult>,
    /// The vs COM opponent last issued and not yet settled: its club, the
    /// player's side and the COM's level. A result with none is a resend.
    pub opponent: i64,
    pub side: String,
    pub cpu_level: String,
    /// GP, once the club has earned or spent any; `None` is the starting
    /// balance (`Self::balance`).
    pub gp: Option<i64>,
    /// Managers bought on the market, beside [`Self::coach`].
    pub bought: Vec<i64>,
    /// Matches added to a card's or a manager's contract by renewals, by
    /// `gameplayer_id` and `coach_id`.
    pub card_extra: BTreeMap<i64, i64>,
    pub coach_extra: BTreeMap<i64, i64>,
    /// Agents held (PES 2017 buys them, then uses them) and uses so far, by
    /// `agent_id`.
    pub agents: BTreeMap<i64, i64>,
    pub agent_uses: BTreeMap<i64, i64>,
    /// Cards drawn from agents, which moves the next draw (CHOSEN).
    pub draws: i64,
    /// Cards and managers a squad names. Not kept: the caller fills it
    /// before each command so that nothing a squad fields is sold.
    pub fielded_cards: Vec<i64>,
    pub fielded_coaches: Vec<i64>,
}

/// `k:v` pairs, one `,`-separated string, and back.
fn pairs_text(m: &BTreeMap<i64, i64>) -> String {
    m.iter()
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join(",")
}

fn pairs_of(text: &str) -> BTreeMap<i64, i64> {
    text.split(',')
        .filter_map(|p| {
            let (k, v) = p.split_once(':')?;
            Some((k.parse().ok()?, v.parse().ok()?))
        })
        .collect()
}

fn num(f: &Fields, name: &str) -> i64 {
    f.iter()
        .find(|(k, _)| k == name)
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0)
}

fn text(f: &Fields, name: &str) -> String {
    f.iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.clone())
        .unwrap_or_default()
}

impl Club17 {
    pub fn load(store: &PlayerSettings, pid: i64) -> Self {
        Self::load_for(Gen::Pes2017, store, pid)
    }

    pub fn load_for(gen: Gen, store: &PlayerSettings, pid: i64) -> Self {
        let cards = store.get(pid, gen.cards_key()).unwrap_or_default();
        let record = store.get(pid, gen.record_key()).unwrap_or_default();
        Self {
            gen,
            cards: text(&cards, "cards")
                .lines()
                .filter_map(|l| {
                    let v: Vec<i64> = l.split(',').filter_map(|n| n.parse().ok()).collect();
                    (v.len() == 5).then(|| Card {
                        gid: v[0],
                        number: v[1],
                        games: v[2],
                        goals: v[3],
                        assists: v[4],
                    })
                })
                .collect(),
            coach: Some(num(&cards, "coach")).filter(|c| *c != 0),
            com_matches: num(&record, "com_matches"),
            com_wins: num(&record, "com_wins"),
            com_draws: num(&record, "com_draws"),
            com_losses: num(&record, "com_losses"),
            cont_win: num(&record, "cont_win"),
            cont_win_max: num(&record, "cont_win_max"),
            goals_for: num(&record, "goals_for"),
            goals_against: num(&record, "goals_against"),
            results: parse_results(&text(&record, "results")),
            opponent: num(&record, "opponent"),
            side: text(&record, "side"),
            cpu_level: text(&record, "cpu_level"),
            gp: cards
                .iter()
                .find(|(k, _)| k == "gp")
                .and_then(|(_, v)| v.parse().ok()),
            bought: player_settings::split_numbers(&text(&cards, "bought")),
            card_extra: pairs_of(&text(&cards, "card_extra")),
            coach_extra: pairs_of(&text(&cards, "coach_extra")),
            agents: pairs_of(&text(&cards, "agents")),
            agent_uses: pairs_of(&text(&cards, "agent_uses")),
            draws: num(&cards, "draws"),
            fielded_cards: Vec::new(),
            fielded_coaches: Vec::new(),
        }
    }

    pub fn cards_fields(&self) -> Fields {
        let lines: Vec<String> = self
            .cards
            .iter()
            .map(|c| {
                format!(
                    "{},{},{},{},{}",
                    c.gid, c.number, c.games, c.goals, c.assists
                )
            })
            .collect();
        let mut f = player_settings::fields(&[
            ("cards", lines.join("\n")),
            ("coach", self.coach.unwrap_or(0).to_string()),
            ("bought", player_settings::join_numbers(&self.bought)),
            ("card_extra", pairs_text(&self.card_extra)),
            ("coach_extra", pairs_text(&self.coach_extra)),
            ("agents", pairs_text(&self.agents)),
            ("agent_uses", pairs_text(&self.agent_uses)),
            ("draws", self.draws.to_string()),
        ]);
        if let Some(gp) = self.gp {
            f.push(("gp".to_string(), gp.to_string()));
        }
        f
    }

    /// The GP balance: the starting amount until the club has earned or
    /// spent any.
    pub fn balance(&self, cat: &Catalogue) -> i64 {
        self.gp.unwrap_or(cat.terms.start_gp)
    }

    /// Every manager held: the first, then the bought ones.
    pub fn coach_ids(&self) -> Vec<i64> {
        let mut ids: Vec<i64> = self.coach.into_iter().collect();
        for c in &self.bought {
            if !ids.contains(c) {
                ids.push(*c);
            }
        }
        ids
    }

    /// A card's contract in matches.
    pub fn card_matches(&self, gid: i64) -> i64 {
        CONTRACT_MATCHES + self.card_extra.get(&gid).copied().unwrap_or(0)
    }

    /// A manager's contract in matches.
    pub fn coach_matches(&self, coach: i64) -> i64 {
        CONTRACT_MATCHES + self.coach_extra.get(&coach).copied().unwrap_or(0)
    }

    pub fn record_fields(&self) -> Fields {
        let word = |s: &str| {
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                .take(32)
                .collect::<String>()
        };
        player_settings::fields(&[
            ("com_matches", self.com_matches.to_string()),
            ("com_wins", self.com_wins.to_string()),
            ("com_draws", self.com_draws.to_string()),
            ("com_losses", self.com_losses.to_string()),
            ("cont_win", self.cont_win.to_string()),
            ("cont_win_max", self.cont_win_max.to_string()),
            ("goals_for", self.goals_for.to_string()),
            ("goals_against", self.goals_against.to_string()),
            ("results", results_line(&self.results)),
            ("opponent", self.opponent.to_string()),
            ("side", word(&self.side)),
            ("cpu_level", word(&self.cpu_level)),
        ])
    }

    pub fn card(&self, gid: i64) -> Option<&Card> {
        self.cards.iter().find(|c| c.gid == gid)
    }

    fn cpu_level(&self) -> &str {
        if self.cpu_level.is_empty() {
            DEFAULT_CPU_LEVEL
        } else {
            &self.cpu_level
        }
    }
}

/// A new club's grant: the cards of one club's first [`SQUAD_SIZE`]
/// players and its manager, and a squad of them. CHOSEN: PES 2017's own
/// starter rules are not known, and a real club's squad in its own order
/// is one the client can field as it stands. Returns the club the cards came
/// from and the squad's members as `crate::pes2021_myclub` keeps them.
pub fn grant_starter(cat: &Catalogue, pid: i64, club: &mut Club17) -> (i64, Vec<KvMessage>) {
    let from = cat.pick(pid);
    club.cards = from
        .members
        .iter()
        .take(SQUAD_SIZE)
        .map(|(gid, number)| Card {
            gid: *gid,
            number: *number,
            games: 0,
            goals: 0,
            assists: 0,
        })
        .collect();
    club.coach = from.coach;
    (
        from.id,
        club.cards
            .iter()
            .map(|c| member_record_for(club.gen, c))
            .collect(),
    )
}

/// One squad member as `squad.member_list` is read.
pub fn member_record(card: &Card) -> KvMessage {
    member_record_for(Gen::Pes2017, card)
}

/// The rarity every card carries. CHOSEN: the lowest, as a starter's cards
/// are. READ: PES 2019's client has the same five `PLAYER_RARITY_*` spellings
/// as PES 2021 (`0x14268a0e8` to `0x14268a160`).
pub const STARTER_RARITY: &str = "PLAYER_RARITY_WHITE";
/// `default_overall` of a card. CHOSEN: the abilities of PES 2019's player
/// records are not decoded, so no card's overall is known; the client shows
/// its own database's abilities for a card that sends no `parameters`.
pub const DEFAULT_OVERALL: i64 = 70;

pub fn member_record_for(gen: Gen, card: &Card) -> KvMessage {
    let mut m = KvMessage::new();
    if gen.unique_ids() {
        m.set_num("gameplayer_unique_id", card.gid);
    }
    m.set_num("gameplayer_id", card.gid)
        .set_num("uniform_number", card.number)
        .set_num("player_level", 1);
    if gen.unique_ids() {
        m.set_text("default_rarity", STARTER_RARITY);
    }
    m
}

/// One card as `gameplayer_list` is read. Level 1 of 1 (CHOSEN: no growth
/// is hosted), no injury, no price.
pub fn card_record(card: &Card) -> KvMessage {
    card_record_for(Gen::Pes2017, card)
}

/// A card for `gen`. The unique-id generation has no card but its player, so
/// `gameplayer_unique_id` is the player's id (CHOSEN: unique within a club,
/// which holds one card per player).
pub fn card_record_for(gen: Gen, card: &Card) -> KvMessage {
    card_record_with(gen, card, CONTRACT_MATCHES)
}

/// A card of `club`, with the contract its renewals have made.
pub fn card_record_of(club: &Club17, card: &Card) -> KvMessage {
    card_record_with(club.gen, card, club.card_matches(card.gid))
}

fn card_record_with(gen: Gen, card: &Card, matches: i64) -> KvMessage {
    let mut level = KvMessage::new();
    level
        .set_num("level", 1)
        .set_num("level_limit", 1)
        .set_num("exp_total", 0)
        .set_num("exp_current_level", 0)
        .set_num("exp_to_next_level", 0);
    let mut m = KvMessage::new();
    if gen.unique_ids() {
        m.set_num("gameplayer_unique_id", card.gid);
    }
    m.set_num("gameplayer_id", card.gid)
        .set_num("games", card.games)
        .set_num("goal", card.goals)
        .set_num("assist", card.assists)
        .set_num("tiredness", 0)
        .set_num("contract_term", matches * TERM_PER_MATCH)
        .set_num("gameplayer_cost", 0)
        .set_num("rating", 0)
        .set_text("is_rental", "NO")
        .set_num("sell_gp", 0)
        .set_num("contract_gp", 0)
        .set_num("contract_pes_point", 0)
        .set_num("uniform_number", card.number)
        .set_record("level_info", level)
        .set_text("is_protected", "NO");
    if gen.default_overall() {
        m.set_num("default_overall", DEFAULT_OVERALL);
    }
    if gen == Gen::Pes2015 {
        // `overall` is the card's displayed rating. The ability bytes of the
        // database are not decoded for this generation, so it is the same
        // CHOSEN value for every card; `position` is left out for the same
        // reason (its value type is not read).
        m.set_num("overall", DEFAULT_OVERALL);
    }
    if gen.unique_ids() {
        m.set_text("default_rarity", STARTER_RARITY);
    }
    m
}

/// One manager as `coach_list` is read. The tactics and `formation_data`
/// are left out: INFERRED from PES 2021, whose client takes a held
/// manager's formations from its own database when `formation_data` is
/// empty (`crate::pes2021_myclub_economy::coach_record`).
pub fn coach_record(coach: i64) -> KvMessage {
    coach_record_for(Gen::Pes2017, coach)
}

pub fn coach_record_for(gen: Gen, coach: i64) -> KvMessage {
    coach_record_with(gen, coach, CONTRACT_MATCHES)
}

/// A manager of `club`, with the contract its renewals have made.
pub fn coach_record_of(club: &Club17, coach: i64) -> KvMessage {
    coach_record_with(club.gen, coach, club.coach_matches(coach))
}

fn coach_record_with(gen: Gen, coach: i64, matches: i64) -> KvMessage {
    let mut m = KvMessage::new();
    if gen.coach_unique_ids() {
        m.set_num("coach_unique_id", coach);
    }
    m.set_num("coach_id", coach)
        .set_num("contract_term", matches)
        .set_num("overall", COACH_OVERALL)
        .set_num("management", COACH_MANAGEMENT)
        .set_num("adaptability", COACH_ADAPTABILITY)
        .set_num("adaptability_rate", COACH_ADAPTABILITY_RATE)
        .set_num("sell_gp", 0)
        .set_num("contract_gp", 0)
        .set_num("contract_pes_point", 0)
        .set_num("current_point_division", 0)
        .set_num("current_point_sim", 0)
        .set_num("current_point_vscom", 0);
    m
}

/// `CMD_GET_MYCLUB_DEFAULT_COACHLIST`, the managers club creation offers
/// (`default_coach_list[{coach_id, gp, pes_point, ...}]`, READ from the PES
/// 2019 schema): the managers of the clubs from the player's starter club
/// on, free (CHOSEN). The database gives only their ids; the client draws
/// the rest of a manager from its own data.
pub fn default_coach_list(cat: &Catalogue, pid: i64, reply: &mut KvMessage) {
    let mut seen = BTreeSet::new();
    let list: Vec<KvMessage> = cat
        .clubs_from(pid)
        .filter_map(|c| c.coach)
        .filter(|id| seen.insert(*id))
        .take(STARTER_OFFERS)
        .map(|id| {
            let mut m = KvMessage::new();
            m.set_num("coach_id", id)
                .set_num("gp", 0)
                .set_num("pes_point", 0)
                .set_num("overall", COACH_OVERALL)
                .set_num("management", COACH_MANAGEMENT)
                .set_num("adaptability", COACH_ADAPTABILITY)
                .set_num("adaptability_rate", COACH_ADAPTABILITY_RATE)
                .set_text("is_locked", "NO");
            m
        })
        .collect();
    reply.set_num("default_coach_list_num", list.len() as i64);
    reply.set_list("default_coach_list", list);
}

/// `CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST`, the loan players club
/// creation offers (`rental_gameplayer_list[{gameplayer, gp, pes_point,
/// open_date, close_date}]`, READ from the PES 2019 schema): the first
/// players of the club after the starter's, free (CHOSEN). An offer holds
/// no card yet, so its unique id is the player id, and the choice comes
/// back in `CMD_CREATE_MYCLUB_TEAM` as `rental_gameplayer_id`.
pub fn default_rental_list(cat: &Catalogue, pid: i64, now: i64, reply: &mut KvMessage) {
    let from = cat
        .clubs_from(pid)
        .nth(1)
        .or_else(|| cat.clubs_from(pid).next());
    let list: Vec<KvMessage> = from
        .into_iter()
        .flat_map(|c| c.members.iter())
        .take(STARTER_OFFERS)
        .map(|(gid, number)| {
            let card = Card {
                gid: *gid,
                number: *number,
                games: 0,
                goals: 0,
                assists: 0,
            };
            let mut player = card_record_for(cat.gen, &card);
            player.set_text("is_rental", "YES");
            let mut m = KvMessage::new();
            m.set_record("gameplayer", player);
            m.set_num("gp", 0)
                .set_num("pes_point", 0)
                .set_num("open_date", now)
                .set_num("close_date", now + OFFER_SECONDS);
            m
        })
        .collect();
    reply.set_num("rental_gameplayer_list_num", list.len() as i64);
    reply.set_list("rental_gameplayer_list", list);
}

fn coach_list(club: &Club17, reply: &mut KvMessage) {
    let list: Vec<KvMessage> = club
        .coach_ids()
        .into_iter()
        .map(|c| coach_record_of(club, c))
        .collect();
    reply.set_num("coach_list_num", list.len() as i64);
    reply.set_list("coach_list", list);
}

/// The cards `members` names, in that order, and the manager: what
/// `CMD_GET_MYCLUB_MAIN_SQUAD` sends beside its `squad`.
pub fn squad_cards(club: &Club17, members: &[KvMessage], reply: &mut KvMessage) {
    let cards: Vec<KvMessage> = members
        .iter()
        .filter_map(|m| m.num("gameplayer_id"))
        .filter_map(|gid| club.card(gid))
        .map(|c| card_record_of(club, c))
        .collect();
    reply.set_num("gameplayer_list_num", cards.len() as i64);
    reply.set_list("gameplayer_list", cards);
    coach_list(club, reply);
    if club.gen.single_coach() {
        if let Some(coach) = club.coach_ids().first() {
            reply.set_record("coach", coach_record_of(club, *coach));
        }
    }
}

/// The match length a vs COM match is sent with, in minutes.
const VSCOM_GAMETIME_MINUTES: i64 = 5;

/// The vs COM opponent: another club's first [`SQUAD_SIZE`] players, the
/// COM at home. CHOSEN: the club rotates with the matches played. INFERRED
/// from PES 2021 (`crate::pes2021_myclub_economy::vscom_opponent`, READ
/// there): `side` is the COM's, and the player takes the other.
fn vscom_opponent(cat: &Catalogue, pid: i64, club: &mut Club17, reply: &mut KvMessage) {
    let from = cat.pick(pid.wrapping_add((club.com_matches + 1).wrapping_mul(7919)));
    let members: Vec<KvMessage> = from
        .members
        .iter()
        .take(SQUAD_SIZE)
        .map(|(gid, number)| {
            member_record_for(
                club.gen,
                &Card {
                    gid: *gid,
                    number: *number,
                    games: 0,
                    goals: 0,
                    assists: 0,
                },
            )
        })
        .collect();
    let mut team = KvMessage::new();
    team.set_num("squad_id", 1)
        .set_text("name", &from.name)
        .set_num("member_num", members.len() as i64);
    team.set_list("member_list", members);
    if club.gen.single_coach() {
        if let Some(coach) = from.coach {
            team.set_num("coach_id", coach);
        }
    }
    if club.gen.early() {
        // READ (PES 2015's decoder, `0x17fad80`): `pes_pname` is a record whose
        // `name` is the HOME side's player name on the matchmaking screen,
        // "NotImplement" when absent (OBSERVED); and `gametime` a top-level
        // number the match length comes from. Without it a vs COM match ran
        // on the game's own length (OBSERVED: a clock past 30 minutes after
        // 14 of play, far above the 5 minute minimum). Minutes, as in PES
        // 2017's `game_env`, and the minimum of 5 are CHOSEN.
        let mut pname = KvMessage::new();
        pname.set_text("name", &from.name);
        reply
            .set_record("pes_pname", pname)
            .set_num("gametime", VSCOM_GAMETIME_MINUTES);
    }
    let level = club.cpu_level().to_string();
    reply
        .set_text("side", "HOME")
        .set_text("cpu_level", &level)
        .set_text("team_name", &from.name)
        .set_text("team_name_short", &from.short_name)
        .set_num("base_team_id", from.id)
        .set_record("team_data", team);
    club.opponent = from.id;
    club.side = "AWAY".to_string();
    club.cpu_level = level;
}

/// The player's side in a vs COM report, from its `team` list (home first)
/// when the opponent's club is in exactly one place.
fn own_side(request: &KvMessage, opponent: i64) -> Option<&'static str> {
    let teams: Vec<i64> = request
        .array("team")?
        .iter()
        .filter_map(KvValue::as_i64)
        .collect();
    match teams.as_slice() {
        [home, away] if *home == opponent && *away != opponent => Some("AWAY"),
        [home, away] if *away == opponent && *home != opponent => Some("HOME"),
        _ => None,
    }
}

/// A finished vs COM match. Only a result for an opponent this server issued
/// and has not settled counts: INFERRED from PES 2021, whose client resends
/// its last vs COM result each time it enters myClub (OBSERVED there).
/// Returns whether it was kept.
fn vscom_result(cat: &Catalogue, club: &mut Club17, request: &KvMessage, now: i64) -> bool {
    if club.side.is_empty() || club.opponent == 0 {
        return false;
    }
    // A match that never loaded reports both teams as 0 (OBSERVED: with
    // `gameend_reason` `LOAD_TIMEOUT`, and once as `NORMAL_END` on entering
    // myClub after one). It is settled without a result: recorded, it put a
    // 0-0 draw against no club on the Last 20 strip. CHOSEN.
    let teams = request
        .array("team")
        .map(|t| t.iter().filter_map(KvValue::as_i64).collect::<Vec<_>>());
    if teams.as_deref() == Some(&[0, 0][..])
        || request.text("gameend_reason") == Some("LOAD_TIMEOUT")
    {
        club.opponent = 0;
        club.side.clear();
        return true;
    }
    let side = own_side(request, club.opponent).unwrap_or(if club.side == "HOME" {
        "HOME"
    } else {
        "AWAY"
    });
    let outcome = match winner(request.text("winner_side")) {
        None => Outcome::Draw,
        Some(w) if w == side => Outcome::Win,
        Some(_) => Outcome::Loss,
    };
    let reward = match outcome {
        Outcome::Win => cat.terms.reward_win,
        Outcome::Draw => cat.terms.reward_draw,
        Outcome::Loss => cat.terms.reward_loss,
    };
    club.gp = Some(club.balance(cat) + reward);
    let home = side == "HOME";
    let teams = match request
        .array("team")
        .map(|t| t.iter().filter_map(KvValue::as_i64).collect::<Vec<_>>())
    {
        Some(t) if t.len() == 2 => [t[0], t[1]],
        _ if home => [0, club.opponent],
        _ => [club.opponent, 0],
    };
    let (goals, pk) = reported_score(request).unwrap_or(([0, 0], [0, 0]));
    let (mine, theirs) = if home {
        (goals[0], goals[1])
    } else {
        (goals[1], goals[0])
    };
    club.goals_for += mine;
    club.goals_against += theirs;
    club.com_matches += 1;
    match outcome {
        Outcome::Win => {
            club.com_wins += 1;
            club.cont_win += 1;
            club.cont_win_max = club.cont_win_max.max(club.cont_win);
        }
        Outcome::Draw => {
            club.com_draws += 1;
            club.cont_win = 0;
        }
        Outcome::Loss => {
            club.com_losses += 1;
            club.cont_win = 0;
        }
    }
    let played: Vec<i64> = request
        .list("gameplayer_played_info_list")
        .map(|l| {
            l.iter()
                .filter(|m| m.num("play_time").is_none_or(|t| t > 0))
                .filter_map(|m| m.num("gameplayer_id"))
                .collect()
        })
        .unwrap_or_default();
    let scorers = |key: &str| -> Vec<i64> {
        match request.get(key) {
            Some(KvValue::List(l)) => l.iter().filter_map(|m| m.num("gameplayer_id")).collect(),
            Some(KvValue::Array(a)) => a.iter().filter_map(KvValue::as_i64).collect(),
            _ => Vec::new(),
        }
    };
    let (goal_list, assist_list) = (scorers("goal_player_list"), scorers("assist_player_list"));
    for card in club.cards.iter_mut() {
        if played.contains(&card.gid) {
            card.games += 1;
        }
        card.goals += goal_list.iter().filter(|g| **g == card.gid).count() as i64;
        card.assists += assist_list.iter().filter(|g| **g == card.gid).count() as i64;
    }
    let result = LastResult {
        at: now,
        outcome,
        home,
        teams,
        goals,
        pk,
        com_level: club.cpu_level().to_string(),
        opponent: 0,
        end: request
            .text("gameend_reason")
            .filter(|r| !r.is_empty())
            .unwrap_or("NORMAL_END")
            .to_string(),
    };
    club.results.insert(0, result);
    club.results.truncate(LAST_RESULTS);
    club.opponent = 0;
    club.side.clear();
    true
}

/// `game_result_wdl`: every kept result, newest first, as the opponent's
/// club and the outcome (INFERRED from PES 2021, where the strip shows the
/// opponent's crest beside the mark).
fn results_wdl(club: &Club17) -> Vec<KvMessage> {
    club.results
        .iter()
        .map(|r| {
            let mut m = KvMessage::new();
            m.set_num("team_id", r.opponent_team())
                .set_text("game_result", r.outcome.wire());
            m
        })
        .collect()
}

/// Answer `command` for the player's club, changing `club` as it does.
/// `None` for a command this module does not answer.
pub fn answer(
    cat: &Catalogue,
    pid: i64,
    club: &mut Club17,
    command: &str,
    request: &KvMessage,
    mut reply: KvMessage,
    now: i64,
) -> Option<KvMessage> {
    match command {
        "CMD_GET_MYCLUB_GAMEPLAYERLIST" => {
            let cards: Vec<KvMessage> =
                club.cards.iter().map(|c| card_record_of(club, c)).collect();
            reply
                .set_num("gameplayer_list_num", cards.len() as i64)
                .set_num("gameplayer_list_max", INVENTORY_MAX);
            reply.set_list("gameplayer_list", cards);
        }
        "CMD_GET_MYCLUB_COACHLIST" => coach_list(club, &mut reply),
        "CMD_GET_MYCLUB_DEFAULT_COACHLIST" => default_coach_list(cat, pid, &mut reply),
        "CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST" => {
            default_rental_list(cat, pid, now, &mut reply)
        }
        "CMD_GET_MYCLUB_MAINMENU_INFO" => {
            let com: Vec<KvMessage> = club
                .results
                .iter()
                .filter(|r| !r.com_level.is_empty())
                .map(|r| {
                    let mut m = KvMessage::new();
                    m.set_num("team_id", r.opponent_team())
                        .set_text("com_level", &r.com_level)
                        .set_text("game_result", r.outcome.wire());
                    m
                })
                .collect();
            reply
                .set_num("com_countWin_num", club.cont_win)
                .set_num("com_match_num", club.com_matches)
                .set_text("cpu_level", club.cpu_level())
                .set_num("com_result_list_num", com.len() as i64);
            if cat.gen == Gen::Pes2018 {
                for (k, v) in crate::pes2021_events::menu_flags(now).iter() {
                    if let pes_proto::KvValue::Text(t) = v {
                        reply.set_text(k, t);
                    }
                }
            }
            if !com.is_empty() {
                reply.set_list("com_result_list", com);
            }
            let wdl = results_wdl(club);
            if !wdl.is_empty() {
                reply.set_list("game_result_wdl", wdl);
            }
        }
        "CMD_GET_MYCLUB_COM_MATCH_INFO" => {
            let mut stats = KvMessage::new();
            stats
                .set_num("match_num", club.com_matches)
                .set_num("win_num", club.com_wins)
                .set_num("lose_num", club.com_losses)
                .set_num("draw_num", club.com_draws)
                .set_num("contWin_num", club.cont_win)
                .set_num("contWinMax_num", club.cont_win_max)
                .set_num("goal", club.goals_for)
                .set_num("lostGoal", club.goals_against);
            reply.set_record("match_stats", stats);
        }
        "CMD_GET_MYCLUB_VSCOM_OPPONENT" => vscom_opponent(cat, pid, club, &mut reply),
        "CMD_SET_MYCLUB_VSCOM_GAMERESULT" => {
            let side = club.side.clone();
            vscom_result(cat, club, request, now);
            let mut data = KvMessage::new();
            data.set_num("pid", pid);
            if !side.is_empty() {
                data.set_text("side", &side);
            }
            reply.set_record("player_data", data);
            if let Some(reason) = request.text("gameend_reason") {
                reply.set_text("gameend_reason", reason);
            }
        }
        _ => {
            return crate::pes2017_myclub_market::answer(
                cat, pid, club, command, request, reply, now,
            )
        }
    }
    Some(reply)
}

/// `CMD_GET_GAMERESULTS` with `game_res_type` `MYCLUB`: the kept results in
/// `crate::match_records::game_results_2017`'s shape, the player under the
/// club's name and the COM as the other side. `match_category`
/// `MYCLUB_VSCOM` is INFERRED from PES 2021's category table; PES 2017's
/// decoder keeps the text without a table.
pub fn game_results(request: &KvMessage, pid: i64, club: &Club17, name: &str) -> KvMessage {
    let mut reply = envelope::reply_to(request, ResultCode::NoErr);
    let rows: Vec<KvMessage> = club
        .results
        .iter()
        .map(|r| {
            let me = |side: &str| {
                let mut p = KvMessage::new();
                p.set_num("pid", pid)
                    .set_text("name", name)
                    .set_text("side", side)
                    .set_text("is_com", "NO");
                p
            };
            let com = |side: &str| {
                let mut p = KvMessage::new();
                p.set_num("pid", 0)
                    .set_text("name", "")
                    .set_text("side", side);
                if r.com_level.is_empty() {
                    p.set_text("is_com", "NO");
                } else {
                    p.set_text("is_com", "YES")
                        .set_text("cpu_level", &r.com_level);
                }
                p
            };
            let players = if r.home {
                vec![me("HOME"), com("AWAY")]
            } else {
                vec![com("HOME"), me("AWAY")]
            };
            let score = |side: usize| {
                let mut s = KvMessage::new();
                s.set_num("score_1st", r.goals[side])
                    .set_num("score_2nd", 0)
                    .set_num("score_ex1st", 0)
                    .set_num("score_ex2nd", 0)
                    .set_num("score_pk", r.pk[side]);
                s
            };
            let mut e = KvMessage::new();
            e.set_num("date", r.at.max(0))
                .set_text("ex_type", "NO")
                .set_text("pk_flag", if r.pk != [0, 0] { "YES" } else { "NO" })
                .set_text("no_match", "NO");
            e.set_list("player", players);
            e.set_num_array("team", &r.teams);
            e.set_list("score", vec![score(0), score(1)]);
            e.set_text(
                "match_category",
                if r.com_level.is_empty() {
                    "MYCLUB_RANK_MATCH"
                } else {
                    "MYCLUB_VSCOM"
                },
            );
            e.set_text("gameend_reason", &r.end);
            e
        })
        .collect();
    reply.set_num("rlist_num", rows.len() as i64);
    reply.set_list("rlist", rows);
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalogue() -> Catalogue {
        let db =
            pes_gamedata::pes2017::Database::parse(&pes_gamedata::pes2017::fixture::files(3, 20))
                .expect("parses");
        Catalogue::build(&db).expect("builds")
    }

    /// Manager Info draws Leadership (`overall`), Management Skills and
    /// Adaptability from these fields, which PES 2017's own `coach_list`
    /// decoder reads (`corpus/pes2017/reference/command-schema.txt`), so a
    /// manager sent without them reads 0 in each.
    #[test]
    fn a_held_and_an_offered_manager_carry_the_skill_fields_manager_info_reads() {
        let cat = catalogue();
        let held = coach_record(5100);
        let mut reply = KvMessage::new();
        default_coach_list(&cat, 1, &mut reply);
        let offers = reply.list("default_coach_list").expect("offers");
        assert!(!offers.is_empty());
        for m in std::iter::once(&held).chain(offers.iter()) {
            for key in ["overall", "management", "adaptability", "adaptability_rate"] {
                assert!(m.num(key).is_some_and(|n| n > 0), "{key} is sent");
            }
        }
    }

    #[test]
    fn a_club_lists_its_players_in_squad_order_with_its_manager() {
        let cat = catalogue();
        let club = &cat.clubs[&100];
        assert_eq!(club.members.len(), 20);
        // The fixture ranks its players in reverse.
        assert_eq!(club.members[0], (100_019, 20));
        assert_eq!(club.coach, Some(5100));
        assert_eq!(cat.full, vec![100, 101, 102]);
    }

    #[test]
    fn a_database_with_no_full_club_is_refused() {
        let db =
            pes_gamedata::pes2017::Database::parse(&pes_gamedata::pes2017::fixture::files(2, 5))
                .expect("parses");
        assert!(Catalogue::build(&db).unwrap_err().contains("18"));
    }

    #[test]
    fn the_starter_is_one_clubs_first_eighteen_and_the_records_round_trip() {
        let cat = catalogue();
        let mut club = Club17::default();
        let (from, members) = grant_starter(&cat, 141_458_799, &mut club);
        assert_eq!(club.cards.len(), SQUAD_SIZE);
        assert_eq!(members.len(), SQUAD_SIZE);
        assert_eq!(club.cards[0].gid, cat.clubs[&from].members[0].0);
        assert_eq!(club.coach, cat.clubs[&from].coach);
        assert_eq!(members[0].num("gameplayer_id"), Some(club.cards[0].gid));

        let store = PlayerSettings::default();
        assert!(store.save(1, CARDS_KEY, club.cards_fields()));
        assert!(store.save(1, RECORD_KEY, club.record_fields()));
        assert_eq!(Club17::load(&store, 1), club);
    }

    #[test]
    fn a_card_carries_what_the_decoder_reads() {
        let card = card_record(&Card {
            gid: 7,
            number: 10,
            games: 2,
            goals: 1,
            assists: 0,
        });
        assert_eq!(card.num("gameplayer_id"), Some(7));
        assert_eq!(
            card.num("contract_term"),
            Some(CONTRACT_MATCHES * TERM_PER_MATCH)
        );
        assert_eq!(
            card.record("level_info").and_then(|l| l.num("level")),
            Some(1)
        );
        assert!(
            card.get("gameplayer_unique_id").is_none(),
            "PES 2017 has no unique id"
        );
    }

    fn result(winner_side: &str, team: [i64; 2], score: [i64; 2]) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text("msg", "CMD_SET_MYCLUB_VSCOM_GAMERESULT")
            .set_num("rqid", 3);
        r.set_text("winner_side", winner_side)
            .set_num_array("team", &team);
        let side = |g: i64| {
            let mut s = KvMessage::new();
            s.set_num("score_1st", g);
            s
        };
        r.set_list("score", vec![side(score[0]), side(score[1])]);
        r.set_text("gameend_reason", "NORMAL_END");
        r
    }

    #[test]
    fn a_vs_com_match_issued_is_kept_once_and_fills_the_strip() {
        let cat = catalogue();
        let mut club = Club17::default();
        grant_starter(&cat, 5, &mut club);
        let req = |c: &str| {
            let mut r = KvMessage::new();
            r.set_text("msg", c).set_num("rqid", 1);
            r
        };
        let reply = envelope::reply_to(&req("CMD_GET_MYCLUB_VSCOM_OPPONENT"), ResultCode::NoErr);
        let opp = answer(
            &cat,
            5,
            &mut club,
            "CMD_GET_MYCLUB_VSCOM_OPPONENT",
            &req("x"),
            reply,
            0,
        )
        .expect("answered");
        let com = opp.num("base_team_id").expect("a club");
        assert_eq!(opp.text("side"), Some("HOME"));
        assert_eq!(
            opp.record("team_data")
                .and_then(|t| t.list("member_list"))
                .map(|l| l.len()),
            Some(SQUAD_SIZE)
        );

        // The COM at home won 2-1.
        let report = result("WINNER_HOME", [com, 999], [2, 1]);
        let reply = envelope::reply_to(&report, ResultCode::NoErr);
        answer(
            &cat,
            5,
            &mut club,
            "CMD_SET_MYCLUB_VSCOM_GAMERESULT",
            &report,
            reply.clone(),
            100,
        )
        .expect("answered");
        assert_eq!(
            (
                club.com_matches,
                club.com_losses,
                club.goals_for,
                club.goals_against
            ),
            (1, 1, 1, 2)
        );
        // The same report again, as on the next entry: not counted twice.
        answer(
            &cat,
            5,
            &mut club,
            "CMD_SET_MYCLUB_VSCOM_GAMERESULT",
            &report,
            reply,
            200,
        )
        .expect("answered");
        assert_eq!(club.com_matches, 1);

        let menu = answer(
            &cat,
            5,
            &mut club,
            "CMD_GET_MYCLUB_MAINMENU_INFO",
            &req("x"),
            KvMessage::new(),
            0,
        )
        .expect("answered");
        let wdl = menu.list("game_result_wdl").expect("the strip");
        assert_eq!(wdl.len(), 1);
        assert_eq!(wdl[0].num("team_id"), Some(com));
        assert_eq!(wdl[0].text("game_result"), Some("LOSE"));
        assert_eq!(menu.num("com_match_num"), Some(1));

        let mut ask = req("CMD_GET_GAMERESULTS");
        ask.set_text("game_res_type", "MYCLUB");
        let list = game_results(&ask, 5, &club, "AND");
        assert_eq!(list.num("rlist_num"), Some(1));
        let row = &list.list("rlist").expect("rows")[0];
        assert_eq!(row.array("team").map(|t| t.len()), Some(2));
        let players = row.list("player").expect("players");
        assert_eq!(players[0].text("is_com"), Some("YES"));
        assert_eq!(players[1].num("pid"), Some(5));
    }

    #[test]
    fn the_main_squad_carries_its_members_cards_and_the_manager() {
        let cat = catalogue();
        let mut club = Club17::default();
        let (_, members) = grant_starter(&cat, 9, &mut club);
        let mut reply = KvMessage::new();
        squad_cards(&club, &members[..11], &mut reply);
        assert_eq!(reply.num("gameplayer_list_num"), Some(11));
        assert_eq!(
            reply.list("gameplayer_list").expect("cards")[0].num("gameplayer_id"),
            members[0].num("gameplayer_id")
        );
        assert_eq!(reply.num("coach_list_num"), Some(1));
    }
}
