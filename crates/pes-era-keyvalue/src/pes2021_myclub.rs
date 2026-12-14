//! The part of myClub that is the player's own: its team, its squads, its
//! shirt numbers. PES 2017 and PES 2021.
//!
//! myClub is built on cards Konami's server handed out: players drawn from
//! agents and scouts, coaches bought, contracts extended with currency sold for
//! money. None of that catalogue exists anywhere this server can read, and
//! `docs/pes-online-events-and-myclub.md` classifies each command by what it
//! needs. What is left, and hosted here, is what the player decides about its
//! own club: the name, base club and hometown given at creation, the squads it
//! builds (members exactly as the client sent them), which squad is the main
//! one, and the shirt numbers it fixes. Each is a player record in
//! [`PlayerSettings`], kept through the World as `Command::SaveProfileData`.
//! Game plans per squad stay with `crate::pes2021_settings`, which already
//! keeps them; a squad's listing reads them from there.
//!
//! # Where the shapes come from
//!
//! Reply nesting is OBSERVED in PES 2021's decoders
//! (`myclub-decoders.txt`). PES 2017's
//! field names are observed in its schema and every reply to it is cut down to
//! them (`crate::pes2021_events::retain_read`); the nesting is INFERRED from
//! PES 2021's. Request nesting is not read: a member list is taken as a list of
//! records, or as one record, or flat on the request, whichever arrives.
//!
//! # Defaults for what is not hosted
//!
//! A command that spends currency (its request carries `use_pes_point` or
//! `tender_gp`, read from the client's own schema) is refused with the
//! client's own insufficient-funds result, `ERR_INSUFFICIENT_PES_POINT` when
//! paying with coins and `ERR_INSUFFICIENT_GP` otherwise,
//! `ERR_INSUFFICIENT_TENDER_GP` for an auction bid (the names are OBSERVED in
//! both clients). CHOSEN: this server reports both balances as zero, so a
//! purchase really cannot be afforded, and a refusal the client has a dialog
//! for is a better answer than an acknowledgement with no player in it.
//! `CMD_CHECK_MYCLUB_STORE` says the store is closed (`NO`, the client's
//! yes/no spelling). Everything else not hosted falls through to the schema
//! acknowledgement (`crate::schema`), which reads as an empty list.
//!
//! # With `[myclub] enabled` (PES 2021 only)
//!
//! A catalogue built from the operator's own game database exists, and
//! `crate::pes2021_myclub_economy` answers the commands it lists: a new club
//! is granted balances, a manager and a starter squad of cards; the card and
//! manager lists, the main squad's cards, the first-time flags, the main menu
//! counters and the vs COM loop come from the player's records
//! (`crate::pes2021_myclub_book`). Those commands are changed in the answer,
//! all records together or none, and the side effect hands the same records
//! to the World. A spend the economy does not host yet is still refused as
//! unaffordable, now against a balance that is not zero: a seam until the
//! command it belongs to is built.
//!
//! # With `[myclub] pes2017_game_dir` (PES 2017 only)
//!
//! `crate::pes2017_myclub` gives a PES 2017 club a starter squad of cards
//! from that install's database, answers the card and manager lists, adds
//! the main squad's cards to its reply, and keeps vs COM results for the
//! Records strip. PES 2017's squads are kept apart from PES 2021's
//! ([`SQUADS_KEY_2017`]).

use std::sync::Arc;

use pes_proto::{KvMessage, KvValue, Title};
use pes_world::{Command, ConnId};

use crate::competitions::{num, text as field};
use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::pes2021_events::retain_read;
use crate::pes2021_myclub_achievements as achievements;
use crate::pes2021_myclub_book::{Book, SharedEconomy};
use crate::pes2021_myclub_economy as economy;
use crate::pes2021_myclub_presents as presents;
use crate::pes2021_myclub_scouts as scouts;
use crate::player_settings::{self, Fields, PlayerSettings};
use crate::service::{ContextHandler, Fidelity};

/// The records a squad change makes, and the id it creates if any.
type Change = (Vec<(String, Fields)>, Option<i64>);

const YES: &str = "YES";
const NO: &str = "NO";

/// Squads a player may keep. CHOSEN: bounds what one player stores.
pub const MAX_SQUADS: usize = 10;
/// Members a squad keeps. CHOSEN: a match squad and its bench fit well inside.
pub const MAX_MEMBERS: usize = 40;
/// Shirt numbers a player may fix. CHOSEN.
pub const MAX_NUMBERS: usize = 64;

/// The record keys. CHOSEN; see `crate::player_settings`.
pub const TEAM_KEY: &str = "pes2021.myclub.team";
pub const SQUADS_KEY: &str = "pes2021.myclub.squads";
pub const NUMBERS_KEY: &str = "pes2021.myclub.numbers";

/// The records `CMD_RESET_MYCLUB_TEAM` empties for `title`: the club, its
/// squad list, and a card title's cards and record. PES 2021's economy
/// records are emptied separately (`Book::reset`).
pub fn reset_records(
    title: Title,
    gen: Option<crate::pes2017_myclub::Gen>,
) -> Vec<(String, Fields)> {
    let mut saves = vec![
        (TEAM_KEY.to_string(), Vec::new()),
        (
            squads_key_of(title).to_string(),
            Squads::default().to_fields(),
        ),
    ];
    if let Some(gen) = gen {
        saves.push((gen.cards_key().to_string(), Vec::new()));
        saves.push((gen.record_key().to_string(), Vec::new()));
    }
    saves
}

/// The squad list record of `title`'s club.
pub fn squads_key_of(title: Title) -> &'static str {
    match title {
        Title::Pes2017 => SQUADS_KEY_2017,
        Title::Pes2018 => SQUADS_KEY_2018,
        Title::Pes2019 => SQUADS_KEY_2019,
        Title::Pes2020 => SQUADS_KEY_2020,
        _ => SQUADS_KEY,
    }
}

pub fn squad_key(id: i64) -> String {
    format!("pes2021.myclub.squad.{id}")
}

/// PES 2017's squads and fixed numbers, kept apart from PES 2021's (CHOSEN):
/// the two titles number their players from different databases. Each title
/// now has its own `pid` (`crate::account::title_pid`), so the club itself
/// ([`TEAM_KEY`]: its name, hometown and base) is also one per title.
pub const SQUADS_KEY_2017: &str = "pes2017.myclub.squads";
pub const NUMBERS_KEY_2017: &str = "pes2017.myclub.numbers";

pub fn squad_key_2017(id: i64) -> String {
    format!("pes2017.myclub.squad.{id}")
}

/// PES 2018's, apart from both (CHOSEN, for the same reason): its myClub
/// commands read like PES 2017's (INFERRED: 46 of its 91 myClub commands have
/// exactly PES 2017's request and reply fields and only 15 PES 2021's), but
/// its card database is its own.
pub const SQUADS_KEY_2018: &str = "pes2018.myclub.squads";
pub const NUMBERS_KEY_2018: &str = "pes2018.myclub.numbers";

pub const SQUADS_KEY_2019: &str = "pes2019.myclub.squads";
pub const NUMBERS_KEY_2019: &str = "pes2019.myclub.numbers";

pub fn squad_key_2019(id: i64) -> String {
    format!("pes2019.myclub.squad.{id}")
}

pub const SQUADS_KEY_2020: &str = "pes2020.myclub.squads";
pub const NUMBERS_KEY_2020: &str = "pes2020.myclub.numbers";

pub fn squad_key_2020(id: i64) -> String {
    format!("pes2020.myclub.squad.{id}")
}

pub fn squad_key_2018(id: i64) -> String {
    format!("pes2018.myclub.squad.{id}")
}

/// The commands hosted here.
pub const COMMANDS: &[&str] = &[
    "CMD_CREATE_MYCLUB_TEAM",
    "CMD_SET_MYCLUB_TEAM_NAME",
    "CMD_SET_MYCLUB_TEAM_BASE",
    "CMD_SET_MYCLUB_HOMETOWN",
    "CMD_SET_MYCLUB_ADD_UNIFORM_ID",
    "CMD_SET_MYCLUB_ICONIC_MOMENT_VIEW",
    "CMD_RESET_MYCLUB_TEAM",
    "CMD_GET_MYCLUB_USER_INFO",
    "CMD_CREATE_MYCLUB_SQUAD",
    "CMD_COPY_MYCLUB_SQUAD",
    "CMD_DELETE_MYCLUB_SQUAD",
    "CMD_SET_MYCLUB_SQUAD_NAME",
    "CMD_SET_MYCLUB_SQUAD_GAMEPLAYER",
    "CMD_SET_MYCLUB_SQUAD_COACH",
    "CMD_SET_MYCLUB_MAIN_SQUAD",
    "CMD_SET_MYCLUB_CLOUD_SQUAD",
    "CMD_GET_MYCLUB_SQUADLIST",
    "CMD_GET_MYCLUB_MAIN_SQUAD",
    "CMD_GET_MYCLUB_CLOUD_SQUADID",
    "CMD_SET_MYCLUB_PLAYER_NUMBER_FIXATION",
    "CMD_GET_MYCLUB_PLAYER_NUMBER_FIXATION",
    // Answered with `result` alone, which is everything their readers take;
    // claimed so the answer is a decision and not a fallback.
    "CMD_FINISH_SEASON",
    "CMD_FINISH_MYCLUB_SEASON",
    // PES 2017 only (the schema keeps it from PES 2021); see
    // [`myclub_division_2017`].
    "CMD_GET_MYCLUB_DIVISION_INFO",
    "CMD_SEND_MYCLUB_READ_ACHIEVEMENTLIST",
    "CMD_SET_MYCLUB_ACHIEVEMENT",
    "CMD_SEND_MYCLUB_MATCH_RATING",
    "CMD_LEAVE_MYCLUB_AUCTION_SCOUT_DETAIL",
    "CMD_CHECK_MYCLUB_STORE",
];

/// One entry of PES 2017's myClub `division_info`, the reply to
/// `CMD_GET_MYCLUB_DIVISION_INFO`.
///
/// READ, the decoder `0x3feb24f`: unlike the Online Divisions reply, where
/// `division_info` is one record (decoder `0x3fccac2`), here it is a list of
/// records, each with the Online Divisions keys: `division`, the three
/// thresholds and `other_match_num` (numbers), `match_record` (a record of
/// `win_count`, `draw_count`, `lose_count`, `win_s_max`, `rating`) and
/// `match_history_list`. OBSERVED: this entry sent as one record crashed the
/// client as it entered myClub. Which entry the client takes for what is not
/// read; myClub has a played season and a Sim (manager) one
/// (`OnlineMyClubMainChoiceMatchSeason`, `...SeasonSim`) and
/// `CMD_FINISH_MYCLUB_SEASON` names `is_coach`, so two entries are sent, the
/// same (CHOSEN).
///
/// OBSERVED 2026-10-06: answered with `result` alone, every myClub entry
/// showed "Season Results" ("The season is now over", Divisions `?`, 0
/// points needed) and "You have been promoted to Division 11", sent
/// `CMD_FINISH_MYCLUB_SEASON`, and entered myClub again from the start, for
/// ever. INFERRED from those screens: an absent `other_match_num` (0 matches
/// left) ends the season, and 0 points against an absent `promotion_point`
/// promotes. CHOSEN: the bottom division, `D12`, with the World's default
/// season rule (`pes_world::standings::DivisionRules`), no match played and
/// so the whole season left. No PES 2017 myClub match is credited, so the
/// season never ends.
fn myclub_division_2017() -> KvMessage {
    let rules = pes_world::standings::DivisionRules::default();
    let mut record = KvMessage::new();
    for key in [
        "win_count",
        "draw_count",
        "lose_count",
        "win_s_max",
        "rating",
    ] {
        record.set_num(key, 0);
    }
    let mut info = KvMessage::new();
    info.set_text(
        "division",
        &crate::pes2021_division::division_name(pes_world::standings::MAX_DIVISIONS),
    )
    .set_num("demotion_point", i64::from(rules.relegation_points))
    .set_num("promotion_point", i64::from(rules.promotion_points))
    .set_num(
        "doublerank_promotion_point",
        i64::from(rules.double_promotion_points),
    )
    .set_num("other_match_num", i64::from(rules.season_matches))
    .set_record("match_record", record);
    info
}

/// Fields of a squad member the decoders read, in their order (OBSERVED,
/// `CMD_GET_MYCLUB_SQUADLIST` decoder `0x141ccaf20`).
const MEMBER_FIELDS: &[&str] = &[
    "gameplayer_unique_id",
    "gameplayer_id",
    "uniform_number",
    "player_level",
    "parameters",
    "default_rarity",
];

/// How many coach slots PES 2018's own team record holds. READ: the match
/// team-info builder (`0x140df15a0`) walks three slots of the club's team
/// object (offsets `+0x664`, `+0x668`, `+0x66c`) and dereferences each
/// slot's coach record without a null test, after testing the first only; a
/// squad whose `coach_id_list` named one manager left the other two at 0 and
/// the client faulted reading `+0x14` of null the moment myClub VS COM was
/// opened (OBSERVED, 2026-10-23, three runs).
const COACH_SLOTS: usize = 3;

/// Fill a squad's coach list to [`COACH_SLOTS`] with other managers of the
/// install's own database, so every slot names a record the client holds.
/// CHOSEN: the next ids after the last one named, wrapping; which managers a
/// real club carries in the other slots is not known.
fn pad_coaches(ids: &mut Vec<i64>, all: &std::collections::BTreeSet<i64>) {
    let Some(&last) = ids.last() else { return };
    let after = all
        .range(last + 1..)
        .chain(all.range(..last))
        .copied()
        .filter(|c| !ids.contains(c))
        .collect::<Vec<_>>();
    for c in after {
        if ids.len() >= COACH_SLOTS {
            break;
        }
        ids.push(c);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pes2021MyClub {
    title: Title,
    store: PlayerSettings,
    identity: Option<crate::account::ConnectionIdentity>,
    /// `[myclub] enabled`: cards, balances and vs COM. `None` keeps every
    /// command as the module note describes.
    economy: Option<SharedEconomy>,
    /// The records the last answer kept, for the side effect that follows it
    /// to send the World. Changes are made when the request is answered, so
    /// the reply can carry what they produced (a card drawn, a balance), and
    /// the side effect only hands the same records on.
    pending: Pending,
    /// Set by a search for a myClub match against another player, until its
    /// result is credited. See [`Self::observe_online`].
    myclub_match: Window,
    /// The auction house as the last answer left it, for the side effect to
    /// keep as a server setting (`crate::pes2021_myclub_auctions`).
    pending_house: PendingHouse,
    /// Set once this connection has asked for its refunds itself, which the
    /// client does on entering myClub (OBSERVED): a refund pushed before that
    /// reaches no toast and would be lost. See [`Self::follow_up`].
    refund_watch: RefundWatch,
    /// The same connection's competitions, so a vs COM result credits the
    /// `COM` event being played.
    competitions: Competitions,
    /// This title's cards (PES 2017, 2019 or 2020), from `[myclub]
    /// pes2017_game_dir` and its siblings. See [`crate::pes2017_myclub`].
    cards: Option<Arc<crate::pes2017_myclub::CardSource>>,
}

/// Per connection, like [`Pending`].
#[derive(Debug, Clone, Default)]
struct RefundWatch(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl PartialEq for RefundWatch {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for RefundWatch {}

/// Compared by identity, like [`Pending`].
#[derive(Debug, Clone, Default)]
struct Competitions(Option<crate::pes2021_events::Pes2021Competitions>);

impl PartialEq for Competitions {
    fn eq(&self, other: &Self) -> bool {
        self.0.is_none() == other.0.is_none()
    }
}

impl Eq for Competitions {}

/// Per connection, like [`Pending`].
#[derive(Debug, Clone, Default)]
struct PendingHouse(std::sync::Arc<std::sync::Mutex<Option<String>>>);

impl PendingHouse {
    fn set(&self, house: Option<String>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = house;
    }

    fn take(&self) -> Option<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

impl PartialEq for PendingHouse {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for PendingHouse {}

/// The insufficient-funds result for a command that spends currency, from what
/// its request carries in `title`'s own schema.
pub fn spend_refusal_of(title: Title, command: &str) -> Option<&'static str> {
    if !command.contains("MYCLUB") {
        return None;
    }
    let schema = crate::schema::for_title(title)?.get(command)?;
    let sends = |name: &str| schema.sends.iter().any(|s| s == name);
    if sends("tender_gp") {
        Some("ERR_INSUFFICIENT_TENDER_GP")
    } else if sends("use_pes_point") {
        Some("ERR_INSUFFICIENT_GP")
    } else {
        None
    }
}

/// Whether `econ` answers `command`: the economy's commands, and the auction
/// house's when `[myclub.auctions] enabled`.
fn economy_hosts(econ: &SharedEconomy, command: &str) -> bool {
    economy::COMMANDS.contains(&command)
        || (econ.catalogue.config.auctions.enabled
            && crate::pes2021_myclub_auctions::COMMANDS.contains(&command))
}

/// Per connection, like [`Pending`].
#[derive(Debug, Clone, Default)]
struct Window(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Window {
    fn set(&self, on: bool) {
        self.0.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    fn take(&self) -> bool {
        self.0.swap(false, std::sync::atomic::Ordering::Relaxed)
    }
}

impl PartialEq for Window {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Window {}

/// The `matching_type` of a myClub match against another player: table
/// `0x1438011f0`'s `MYCLUB_RANK` (READ as a spelling; the co-op search fills
/// the field from that table through getter `0x141b9fa80`,
/// `docs/pes2021-coop.md`, and a Quick Match search was OBSERVED sending its
/// `OC_QUICK`). That a myClub online match's `CMD_START_MATCHING` sends
/// `MYCLUB_RANK` is INFERRED (unknown U8); a live run confirms it.
pub const MYCLUB_RANK: &str = "MYCLUB_RANK";

/// Per connection: a handler is built for each.
#[derive(Debug, Clone, Default)]
struct Pending(std::sync::Arc<std::sync::Mutex<Vec<(String, Fields)>>>);

impl Pending {
    fn set(&self, saves: Vec<(String, Fields)>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = saves;
    }

    fn take(&self) -> Vec<(String, Fields)> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl PartialEq for Pending {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Pending {}

fn text(request: &KvMessage, key: &str) -> Option<String> {
    player_settings::text_of(request, key)
}

fn set(fields: &mut Fields, name: &str, value: String) {
    match fields.iter_mut().find(|(k, _)| k == name) {
        Some((_, v)) => *v = value,
        None => fields.push((name.to_string(), value)),
    }
}

/// One stored value, written so it goes back out in the type it came in.
/// Not a wire format: it only has to survive storage. `#` a number, `$` text,
/// `[` a list of numbers.
fn encode_value(value: &KvValue) -> Option<String> {
    Some(match value {
        KvValue::Number(n) => format!("#{n}"),
        KvValue::Text(t) => format!("${}", t.replace(['\t', '\n'], " ")),
        KvValue::Array(values) => format!(
            "[{}",
            player_settings::join_numbers(
                &values.iter().filter_map(|v| v.as_i64()).collect::<Vec<_>>(),
            )
        ),
        _ => return None,
    })
}

fn decode_value(record: &mut KvMessage, key: &str, stored: &str) {
    if let Some(n) = stored.strip_prefix('#') {
        record.set_num(key, n.parse().unwrap_or(0));
    } else if let Some(t) = stored.strip_prefix('$') {
        record.set_text(key, t);
    } else if let Some(list) = stored.strip_prefix('[') {
        record.set_num_array(key, &player_settings::split_numbers(list));
    }
}

/// The members a squad save carries, each as the fields the client sent.
fn members_of(request: &KvMessage) -> Vec<KvMessage> {
    match request.get("member_list") {
        Some(KvValue::List(members)) => members.clone(),
        Some(KvValue::Record(member)) => vec![member.clone()],
        _ => {
            // Flat on the request: one member, if it names a player at all.
            if request.get("gameplayer_id").is_some() {
                vec![request.clone()]
            } else {
                Vec::new()
            }
        }
    }
}

fn encode_members(members: &[KvMessage]) -> String {
    members
        .iter()
        .take(MAX_MEMBERS)
        .map(|m| {
            MEMBER_FIELDS
                .iter()
                .filter_map(|k| Some(format!("{k}={}", encode_value(m.get(k)?)?)))
                .collect::<Vec<_>>()
                .join("\t")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode_members(stored: &str) -> Vec<KvMessage> {
    stored
        .lines()
        .filter(|l| !l.is_empty())
        .map(|line| {
            let mut m = KvMessage::new();
            for part in line.split('\t') {
                if let Some((k, v)) = part.split_once('=') {
                    decode_value(&mut m, k, v);
                }
            }
            m
        })
        .collect()
}

/// The squads a player holds: their ids, the main and cloud squad, and the
/// next id to hand out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Squads {
    ids: Vec<i64>,
    main: i64,
    cloud: i64,
    next: i64,
}

impl Squads {
    fn from_fields(f: &Fields) -> Self {
        Self {
            ids: field(f, "ids")
                .map(player_settings::split_numbers)
                .unwrap_or_default(),
            main: num(f, "main").unwrap_or(0),
            cloud: num(f, "cloud").unwrap_or(0),
            next: num(f, "next").unwrap_or(1).max(1),
        }
    }

    fn to_fields(&self) -> Fields {
        player_settings::fields(&[
            ("ids", player_settings::join_numbers(&self.ids)),
            ("main", self.main.to_string()),
            ("cloud", self.cloud.to_string()),
            ("next", self.next.to_string()),
        ])
    }

    /// A new squad's id, or `None` when the player holds [`MAX_SQUADS`].
    fn allocate(&mut self) -> Option<i64> {
        if self.ids.len() >= MAX_SQUADS {
            return None;
        }
        let id = self.next.max(1);
        self.next = id + 1;
        self.ids.push(id);
        if self.main == 0 {
            self.main = id;
        }
        Some(id)
    }
}

impl Pes2021MyClub {
    pub fn new(title: Title, store: PlayerSettings) -> Self {
        Self {
            title,
            store,
            identity: None,
            economy: None,
            pending: Pending::default(),
            myclub_match: Window::default(),
            pending_house: PendingHouse::default(),
            refund_watch: RefundWatch::default(),
            competitions: Competitions::default(),
            cards: None,
        }
    }

    /// Host the cards of `catalogue`, when it was built for this title (or
    /// for a wire title this chain serves, PES 2015 and PES 2016 on PES
    /// 2017's chain).
    pub fn with_cards(mut self, cards: Option<Arc<crate::pes2017_myclub::CardSource>>) -> Self {
        if cards
            .as_ref()
            .is_some_and(|c| c.gen().title().chain_title() == self.title)
        {
            self.cards = cards;
        }
        self
    }

    /// The card generation this connection serves: the catalogue's, which
    /// for PES 2015 and PES 2016 is not the chain title's.
    fn card_gen(&self) -> Option<crate::pes2017_myclub::Gen> {
        self.cards
            .as_ref()
            .map(|c| c.gen())
            .or_else(|| crate::pes2017_myclub::Gen::from_title(self.title))
    }

    fn squads_key(&self) -> &'static str {
        squads_key_of(self.title)
    }

    fn numbers_key(&self) -> &'static str {
        match self.title {
            Title::Pes2017 => NUMBERS_KEY_2017,
            Title::Pes2018 => NUMBERS_KEY_2018,
            Title::Pes2019 => NUMBERS_KEY_2019,
            Title::Pes2020 => NUMBERS_KEY_2020,
            _ => NUMBERS_KEY,
        }
    }

    fn squad_key(&self, id: i64) -> String {
        match self.title {
            Title::Pes2017 => squad_key_2017(id),
            Title::Pes2018 => squad_key_2018(id),
            Title::Pes2019 => squad_key_2019(id),
            Title::Pes2020 => squad_key_2020(id),
            _ => squad_key(id),
        }
    }

    fn gameplan_key(&self, id: i64) -> String {
        crate::pes2021_settings::squad_gameplan_key_for(self.title, id)
    }

    /// Host the economy from `economy`'s catalogue. PES 2021 only: PES 2017's
    /// card records differ (see [`Self::with_cards`]).
    pub fn with_economy(mut self, economy: Option<SharedEconomy>) -> Self {
        if self.title == Title::Pes2021 {
            self.economy = economy;
        }
        self
    }

    /// The connection's competitions handler (it shares its state with this
    /// clone), for crediting `COM` events.
    pub fn with_competitions(
        mut self,
        competitions: crate::pes2021_events::Pes2021Competitions,
    ) -> Self {
        self.competitions = Competitions(Some(competitions));
        self
    }

    /// Answer reads for the connection's admitted player, as
    /// `crate::pes2021_settings` does.
    pub fn with_identity(mut self, identity: crate::account::ConnectionIdentity) -> Self {
        self.identity = Some(identity);
        self
    }

    fn known(&self, command: &str) -> bool {
        crate::schema::for_title(self.title).is_some_and(|s| s.contains_key(command))
    }

    fn claims(&self, command: &str) -> bool {
        self.known(command)
            && (COMMANDS.contains(&command)
                || self.spend_refusal(command).is_some()
                || self
                    .economy
                    .as_ref()
                    .is_some_and(|e| economy_hosts(e, command))
                || (self.cards.is_some() && crate::pes2017_myclub::COMMANDS.contains(&command)))
    }

    /// The insufficient-funds result for a command that spends currency, from
    /// what its request carries in the client's own schema.
    fn spend_refusal(&self, command: &str) -> Option<&'static str> {
        spend_refusal_of(self.title, command)
    }

    fn pid(&self, request: &KvMessage) -> Option<i64> {
        match &self.identity {
            Some(identity) => identity.pid(),
            None => request.num("pid"),
        }
    }

    fn squads(&self, pid: i64) -> Squads {
        self.store
            .get(pid, self.squads_key())
            .map(|f| Squads::from_fields(&f))
            .unwrap_or_default()
    }

    /// One squad as the squad list (`squad_list[]`) and the main squad
    /// (`squad`) read it.
    fn squad_record(&self, pid: i64, id: i64) -> Option<KvMessage> {
        let f = self.store.get(pid, &self.squad_key(id))?;
        let members = field(&f, "members").map(decode_members).unwrap_or_default();
        let mut m = KvMessage::new();
        m.set_num("squad_id", id)
            .set_text("name", field(&f, "name").unwrap_or(""));
        m.set_num("member_num", members.len() as i64);
        m.set_list("member_list", members);
        for list in ["coach_id_list", "coach_unique_id_list"] {
            if let Some(ids) = field(&f, list) {
                m.set_num_array(list, &player_settings::split_numbers(ids));
            }
        }
        let plan = self.gameplan_key(id);
        if let (Some(size), Some(data)) = (
            self.store.field(pid, &plan, "gameplan_data_size"),
            self.store.field(pid, &plan, "gameplan_data"),
        ) {
            m.set_num("gameplan_data_size", size.parse().unwrap_or(0))
                .set_text("gameplan_data", &data);
        }
        Some(m)
    }

    /// [`Self::squad_record`] as the client is told it. PES 2018's coach lists
    /// are padded to [`COACH_SLOTS`] managers (see there); the stored squad,
    /// which what is held and what may be sold are decided from, is not.
    fn squad_record_wire(&self, pid: i64, id: i64) -> Option<KvMessage> {
        let mut m = self.squad_record(pid, id)?;
        if self.cards.as_ref().is_some_and(|c| c.gen().single_coach()) {
            if let Some(first) = player_settings::numbers_of(&m, "coach_id_list").first() {
                m.set_num("coach_id", *first);
            }
        }
        if self.title == Title::Pes2018 {
            if let Some(cat) = self.cards.as_ref().and_then(|c| c.get()) {
                for list in ["coach_id_list", "coach_unique_id_list"] {
                    let mut ids = player_settings::numbers_of(&m, list);
                    if !ids.is_empty() {
                        pad_coaches(&mut ids, &cat.coaches);
                        m.set_num_array(list, &ids);
                    }
                }
            }
        }
        Some(m)
    }

    fn answer_read(&self, command: &str, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        if command == "CMD_GET_MYCLUB_DIVISION_INFO" {
            let division = myclub_division_2017();
            reply.set_list("division_info", vec![division.clone(), division]);
            return reply;
        }
        let Some(pid) = self.pid(request) else {
            return reply;
        };
        match command {
            "CMD_GET_MYCLUB_USER_INFO" => {
                let Some(team) = self.store.get(pid, TEAM_KEY).filter(|f| !f.is_empty()) else {
                    // The new-club answer the economy gives (OBSERVED on PES
                    // 2021, which then runs club creation). PES 2017, 2019
                    // and 2020 read `progress_status` and hold the same
                    // `PROGRESS_*` table (READ); without it PES 2019 left
                    // myClub on its own (OBSERVED).
                    reply.set_num("gp", 0).set_num("pes_point", 0).set_text(
                        "progress_status",
                        crate::pes2021_myclub_catalogue::PROGRESS[0],
                    );
                    return reply;
                };
                // Currency CHOSEN at zero: nothing here runs an economy.
                // A club past creation continues (the economy overrides this
                // with its own stage). Without `progress_status` PES 2020
                // took index 0 and left myClub after entering it (READ,
                // `docs/pes2020-myclub-entry.md`; OBSERVED exit).
                reply.set_num("gp", 0).set_num("pes_point", 0).set_text(
                    "progress_status",
                    crate::pes2021_myclub_catalogue::PROGRESS[5],
                );
                for key in ["team_name", "team_name_short"] {
                    if let Some(v) = field(&team, key) {
                        reply.set_text(key, v);
                    }
                }
                for key in [
                    "base_team_id",
                    "team_name_commentary_id",
                    "select_add_uniform_id",
                ] {
                    if let Some(v) = num(&team, key) {
                        reply.set_num(key, v);
                    }
                }
                if field(&team, "home_town_name").is_some() {
                    let mut town = KvMessage::new();
                    if let Some(n) = num(&team, "home_town_nation_id") {
                        town.set_num("nation_id", n);
                    }
                    town.set_text("label", field(&team, "home_town_label").unwrap_or(""))
                        .set_text("name", field(&team, "home_town_name").unwrap_or(""));
                    reply.set_record("home_town", town);
                }
                if let Some(v) = field(&team, "is_iconic_moment_view") {
                    reply.set_text("is_iconic_moment_view", v);
                }
            }
            "CMD_GET_MYCLUB_SQUADLIST" => {
                let squads = self.squads(pid);
                let list: Vec<KvMessage> = squads
                    .ids
                    .iter()
                    .filter_map(|id| self.squad_record_wire(pid, *id))
                    .collect();
                reply.set_num("squad_list_num", list.len() as i64);
                reply.set_list("squad_list", list);
                reply
                    .set_num("main_squad_id", squads.main)
                    .set_num("cloud_squad_id", squads.cloud);
            }
            "CMD_GET_MYCLUB_MAIN_SQUAD" => {
                // Another player's, when the request names one.
                let whose = request.num("target_pid").filter(|p| *p != 0).unwrap_or(pid);
                let main = self.squads(whose).main;
                if let Some(squad) = self.squad_record_wire(whose, main) {
                    reply.set_record("squad", squad);
                }
            }
            "CMD_GET_MYCLUB_CLOUD_SQUADID" => {
                reply.set_num("squad_id", self.squads(pid).cloud);
            }
            "CMD_GET_MYCLUB_PLAYER_NUMBER_FIXATION" => {
                let pairs = self
                    .store
                    .field(pid, self.numbers_key(), "numbers")
                    .map(|t| player_settings::split_numbers(&t))
                    .unwrap_or_default();
                let list: Vec<KvMessage> = pairs
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| {
                        let mut m = KvMessage::new();
                        m.set_num("player_id", p[0]).set_num("number", p[1]);
                        m
                    })
                    .collect();
                reply.set_num("player_number_list_num", list.len() as i64);
                reply.set_list("player_number_list", list);
            }
            "CMD_CHECK_MYCLUB_STORE" => {
                reply
                    .set_text("is_enable_myclub_coin", NO)
                    .set_text("is_enable_subscription", NO)
                    .set_text("is_enable", NO);
            }
            _ => {}
        }
        reply
    }

    /// The records a change makes, and the reply's own result when it is
    /// refused. `CREATE`/`COPY` also return the new squad's id.
    fn change(&self, pid: i64, command: &str, request: &KvMessage) -> Result<Change, &'static str> {
        let mut team = self.store.get(pid, TEAM_KEY).unwrap_or_default();
        let mut squads = self.squads(pid);
        let squad_of = |id: Option<i64>| -> Result<i64, &'static str> {
            id.filter(|id| squads.ids.contains(id))
                .ok_or("ERR_SQUAD_NOTFOUND")
        };
        let saves = match command {
            "CMD_CREATE_MYCLUB_TEAM"
            | "CMD_SET_MYCLUB_TEAM_NAME"
            | "CMD_SET_MYCLUB_TEAM_BASE"
            | "CMD_SET_MYCLUB_HOMETOWN"
            | "CMD_SET_MYCLUB_ADD_UNIFORM_ID"
            | "CMD_SET_MYCLUB_ICONIC_MOMENT_VIEW" => {
                for (from, to) in [
                    ("team_name", "team_name"),
                    ("team_name_short", "team_name_short"),
                    ("base_team_id", "base_team_id"),
                    ("team_name_commentary_id", "team_name_commentary_id"),
                    ("coach_id", "coach_id"),
                    ("rental_gameplayer_id", "rental_gameplayer_id"),
                    ("nation_id", "home_town_nation_id"),
                    ("label", "home_town_label"),
                    ("name", "home_town_name"),
                    ("add_uniform_id", "select_add_uniform_id"),
                    ("is_iconic_moment_view", "is_iconic_moment_view"),
                ] {
                    // The hometown's fields arrive in a `home_town` record or
                    // flat; request nesting is not read.
                    let value = request
                        .record("home_town")
                        .and_then(|r| text(r, from))
                        .or_else(|| text(request, from));
                    if let Some(v) = value {
                        set(&mut team, to, v);
                    }
                }
                vec![(TEAM_KEY.to_string(), team)]
            }
            "CMD_RESET_MYCLUB_TEAM" => reset_records(self.title, self.card_gen()),
            "CMD_CREATE_MYCLUB_SQUAD" | "CMD_COPY_MYCLUB_SQUAD" => {
                let mut squad = if command == "CMD_COPY_MYCLUB_SQUAD" {
                    let from = squad_of(request.num("copy_squad_id"))?;
                    self.store
                        .get(pid, &self.squad_key(from))
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                let id = squads.allocate().ok_or("ERR_TOOMANYRECORDS")?;
                set(
                    &mut squad,
                    "name",
                    text(request, "name").unwrap_or_default(),
                );
                for (from, to) in [
                    ("coach_id", "coach_id_list"),
                    ("coach_unique_id", "coach_unique_id_list"),
                ] {
                    if let Some(coach) = request.num(from) {
                        set(&mut squad, to, coach.to_string());
                    }
                }
                let mut saves = vec![
                    (self.squad_key(id), squad),
                    (self.squads_key().to_string(), squads.to_fields()),
                ];
                if command == "CMD_COPY_MYCLUB_SQUAD" {
                    let plan = self.gameplan_key(request.num("copy_squad_id").unwrap_or(0));
                    if let Some(p) = self.store.get(pid, &plan) {
                        saves.push((self.gameplan_key(id), p));
                    }
                }
                return Ok((saves, Some(id)));
            }
            "CMD_DELETE_MYCLUB_SQUAD" => {
                let id = squad_of(request.num("squad_id"))?;
                squads.ids.retain(|s| *s != id);
                for held in [&mut squads.main, &mut squads.cloud] {
                    if *held == id {
                        *held = squads.ids.first().copied().unwrap_or(0);
                    }
                }
                vec![(self.squads_key().to_string(), squads.to_fields())]
            }
            "CMD_SET_MYCLUB_SQUAD_NAME"
            | "CMD_SET_MYCLUB_SQUAD_GAMEPLAYER"
            | "CMD_SET_MYCLUB_SQUAD_COACH" => {
                let id = squad_of(request.num("squad_id"))?;
                let mut squad = self.store.get(pid, &self.squad_key(id)).unwrap_or_default();
                let mut saves = Vec::new();
                match command {
                    "CMD_SET_MYCLUB_SQUAD_NAME" => set(
                        &mut squad,
                        "name",
                        text(request, "name").unwrap_or_default(),
                    ),
                    "CMD_SET_MYCLUB_SQUAD_GAMEPLAYER" => {
                        set(&mut squad, "members", encode_members(&members_of(request)))
                    }
                    _ => {
                        if let Some(coach) = request.num("coach_unique_id") {
                            set(&mut squad, "coach_unique_id_list", coach.to_string());
                        }
                        // The same plan `CMD_SET_MYCLUB_SQUAD_GAMEPLAN` keeps.
                        if let (Some(size), Some(data)) = (
                            request.num("gameplan_data_size"),
                            request.text("gameplan_data"),
                        ) {
                            saves.push((
                                self.gameplan_key(id),
                                player_settings::fields(&[
                                    ("gameplan_data_size", size.to_string()),
                                    ("gameplan_data", data.to_string()),
                                ]),
                            ));
                        }
                    }
                }
                saves.insert(0, (self.squad_key(id), squad));
                saves
            }
            "CMD_SET_MYCLUB_MAIN_SQUAD" => {
                squads.main = squad_of(request.num("squad_id"))?;
                vec![(self.squads_key().to_string(), squads.to_fields())]
            }
            "CMD_SET_MYCLUB_CLOUD_SQUAD" => {
                squads.cloud = squad_of(request.num("cloud_squad_id"))?;
                vec![(self.squads_key().to_string(), squads.to_fields())]
            }
            "CMD_SET_MYCLUB_PLAYER_NUMBER_FIXATION" => {
                let entries: Vec<KvMessage> = match request.get("player_number_list") {
                    Some(KvValue::List(l)) => l.clone(),
                    Some(KvValue::Record(r)) => vec![r.clone()],
                    _ => vec![request.clone()],
                };
                let pairs: Vec<i64> = entries
                    .iter()
                    .filter_map(|e| Some([e.num("player_id")?, e.num("number")?]))
                    .take(MAX_NUMBERS)
                    .flatten()
                    .collect();
                vec![(
                    self.numbers_key().to_string(),
                    player_settings::fields(&[("numbers", player_settings::join_numbers(&pairs))]),
                )]
            }
            _ => Vec::new(),
        };
        Ok((saves, None))
    }
}

/// The club creation requests after the club is first stored, during which
/// no starter squad is granted (see `Pes2021MyClub::answer_cards`).
const CREATION_STEPS: [&str; 3] = [
    "CMD_GET_MYCLUB_DEFAULT_COACHLIST",
    "CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST",
    "CMD_CREATE_MYCLUB_TEAM",
];

impl Pes2021MyClub {
    /// A PES 2017 club's starter squad, once: when the club exists and holds
    /// no PES 2017 card. The squad becomes the main and the Cloud Match
    /// squad when the player has none (CHOSEN), named after the club.
    fn starter_cards(
        &self,
        cat: &crate::pes2017_myclub::Catalogue,
        pid: i64,
    ) -> Vec<(String, Fields)> {
        use crate::pes2017_myclub as cards;
        let Some(team) = self.store.get(pid, TEAM_KEY).filter(|f| !f.is_empty()) else {
            return Vec::new();
        };
        let mut club = cards::Club17::load_for(cat.gen, &self.store, pid);
        if !club.cards.is_empty() {
            return Vec::new();
        }
        let (from, members) = cards::grant_starter(cat, pid, &mut club);
        // The manager and the loan player chosen in club creation, when the
        // database has them (`CMD_CREATE_MYCLUB_TEAM`'s `coach_id` and
        // `rental_gameplayer_id`, READ from the PES 2019 schema).
        if let Some(coach) = num(&team, "coach_id").filter(|id| cat.coaches.contains(id)) {
            club.coach = Some(coach);
        }
        if let Some(gid) = num(&team, "rental_gameplayer_id")
            .filter(|id| cat.players.contains_key(id) && club.card(*id).is_none())
        {
            club.cards.push(cards::Card {
                gid,
                number: 0,
                games: 0,
                goals: 0,
                assists: 0,
            });
        }
        tracing::info!(
            pid,
            from,
            cards = club.cards.len(),
            "pes2017 myclub starter squad granted"
        );
        let mut saves = vec![(cat.gen.cards_key().to_string(), club.cards_fields())];
        let mut squads = self.squads(pid);
        if squads.ids.is_empty() {
            let id = squads.allocate().expect("an empty list has room");
            squads.cloud = id;
            let mut squad = player_settings::fields(&[
                ("name", field(&team, "team_name").unwrap_or("").to_string()),
                ("members", encode_members(&members)),
            ]);
            if let Some(coach) = club.coach {
                set(&mut squad, "coach_id_list", coach.to_string());
                if cat.gen.coach_unique_ids() {
                    set(&mut squad, "coach_unique_id_list", coach.to_string());
                }
            }
            saves.push((self.squad_key(id), squad));
            saves.push((self.squads_key().to_string(), squads.to_fields()));
        }
        saves
    }

    /// Every claimed command from a PES 2017 connection that has a card
    /// catalogue: the starter squad first, then [`crate::pes2017_myclub`]'s
    /// commands, the rest as without one, and the main squad with its cards.
    fn answer_cards(
        &self,
        cat: &crate::pes2017_myclub::Catalogue,
        command: &str,
        request: &KvMessage,
        reply: KvMessage,
    ) -> KvMessage {
        use crate::pes2017_myclub as cards;
        let Some(pid) = self.pid(request) else {
            let mut reply = reply;
            reply.set_text(envelope::RESULT, "ERR_NOPLAYER");
            return reply;
        };
        // Club creation stores the club at its name step, before the
        // manager and loan player are chosen (OBSERVED, PES 2020); granted
        // then, the squad had the starter club's manager and no loan player.
        let mut saves = if CREATION_STEPS.contains(&command) {
            Vec::new()
        } else {
            self.starter_cards(cat, pid)
        };
        if !saves.is_empty() && !self.store.save_all(pid, &saves) {
            saves.clear();
        }
        let mut club = cards::Club17::load_for(cat.gen, &self.store, pid);
        (club.fielded_cards, club.fielded_coaches) = self.fielded(pid);
        let before = club.clone();
        let reply = if let Some(reply) = cards::answer(
            cat,
            pid,
            &mut club,
            command,
            request,
            reply.clone(),
            crate::competitions::now(),
        ) {
            if club != before {
                let changed = vec![
                    (cat.gen.cards_key().to_string(), club.cards_fields()),
                    (cat.gen.record_key().to_string(), club.record_fields()),
                ];
                if self.store.save_all(pid, &changed) {
                    saves.extend(changed);
                }
            }
            // A vs COM result settled inside a `COM` event counts for the
            // event's run, as on the PES 2021 economy path. CHOSEN: the
            // same, since this path keeps the result in the club record and
            // never reached the competitions handler (OBSERVED, PES 2020:
            // three results stored as club losses, the event stayed 0/1).
            if command == "CMD_SET_MYCLUB_VSCOM_GAMERESULT" && club.com_matches > before.com_matches
            {
                if let (Some(compe), Some(last)) = (&self.competitions.0, club.results.first()) {
                    use crate::pes2021_myclub_catalogue::Outcome;
                    let (scored, conceded) = match last.outcome {
                        Outcome::Win => (1, 0),
                        Outcome::Draw => (0, 0),
                        Outcome::Loss => (0, 1),
                    };
                    let credit = compe.credit_com(
                        pid,
                        crate::competitions::MatchOutcome { scored, conceded },
                        crate::competitions::now(),
                    );
                    if !credit.is_empty() && self.store.save_all(pid, &credit) {
                        saves.extend(credit);
                    }
                }
            }
            reply
        } else if is_change(command) {
            let mut reply = reply;
            match self.change(pid, command, request) {
                Err(result) => {
                    reply.set_text(envelope::RESULT, result);
                }
                Ok((changed, squad)) => {
                    let kept: Vec<(String, Fields)> = changed
                        .into_iter()
                        .filter(|(key, fields)| self.store.save(pid, key, fields.clone()))
                        .collect();
                    saves.extend(kept);
                    if let Some(squad) = squad {
                        reply.set_num("squad_id", squad);
                    }
                }
            }
            reply
        } else {
            let mut reply = self.answer_read(command, request, reply);
            if command == "CMD_GET_MYCLUB_USER_INFO" {
                if !cat.gen.unique_ids() {
                    reply.set_num("scout_agent_max", cards::SCOUT_SLOTS);
                }
                if reply.get("team_name").is_some() {
                    reply.set_num("gp", club.balance(cat));
                    reply.set_num(
                        "base_team_id",
                        cards::base_team(cat, pid, reply.num("base_team_id")),
                    );
                }
            }
            if command == "CMD_GET_MYCLUB_MAIN_SQUAD" {
                let members: Vec<KvMessage> = reply
                    .record("squad")
                    .and_then(|s| s.list("member_list"))
                    .map(<[KvMessage]>::to_vec)
                    .unwrap_or_default();
                cards::squad_cards(&club, &members, &mut reply);
            }
            reply
        };
        self.pending.set(saves);
        retain_read(cat.gen.title(), command, reply)
    }

    /// `CMD_GET_GAMERESULTS` for PES 2017's myClub results; any other kind
    /// is the World's.
    fn myclub_results_cards(&self, request: &KvMessage) -> Option<KvMessage> {
        if request.text("game_res_type") != Some("MYCLUB") {
            return None;
        }
        let pid = request
            .num("pid")
            .filter(|p| *p != 0)
            .or_else(|| self.pid(request))?;
        let club = crate::pes2017_myclub::Club17::load(&self.store, pid);
        let name = self
            .store
            .field(pid, TEAM_KEY, "team_name")
            .unwrap_or_default();
        Some(crate::pes2017_myclub::game_results(
            request, pid, &club, &name,
        ))
    }

    /// Keep each record that fits, as a change outside the economy always
    /// has, and hand them to the side effect.
    fn keep_each(&self, pid: i64, saves: Vec<(String, Fields)>) {
        let kept = saves
            .into_iter()
            .filter(|(key, fields)| self.store.save(pid, key, fields.clone()))
            .collect();
        self.pending.set(kept);
    }

    /// The uids of a stored squad's members, in order.
    fn member_uids(&self, pid: i64, squad: i64) -> Vec<i64> {
        self.squad_record(pid, squad)
            .and_then(|s| {
                s.list("member_list").map(|l| {
                    l.iter()
                        .filter_map(|m| m.num("gameplayer_unique_id"))
                        .collect()
                })
            })
            .unwrap_or_default()
    }

    /// The manager running the main squad: the first of its
    /// `coach_unique_id_list`.
    fn main_coach(&self, pid: i64) -> Option<i64> {
        let squad = self.squad_record(pid, self.squads(pid).main)?;
        player_settings::numbers_of(&squad, "coach_unique_id_list")
            .first()
            .copied()
    }

    /// The `gameplayer_id`s and manager ids any squad names, which a card
    /// catalogue's market does not sell. The unique-id generation's squads
    /// name the same numbers under `coach_unique_id_list`.
    fn fielded(&self, pid: i64) -> (Vec<i64>, Vec<i64>) {
        let mut cards = Vec::new();
        let mut coaches = Vec::new();
        for id in self.squads(pid).ids {
            if let Some(squad) = self.squad_record(pid, id) {
                cards.extend(
                    squad
                        .list("member_list")
                        .unwrap_or_default()
                        .iter()
                        .filter_map(|m| m.num("gameplayer_id")),
                );
                for key in ["coach_id_list", "coach_unique_id_list"] {
                    coaches.extend(player_settings::numbers_of(&squad, key));
                }
            }
        }
        (cards, coaches)
    }

    /// Every card and every manager any of the player's squads names, which
    /// are not sold out from under it.
    fn in_squads(&self, pid: i64) -> (Vec<i64>, Vec<i64>) {
        let mut cards = Vec::new();
        let mut coaches = Vec::new();
        for id in self.squads(pid).ids {
            cards.extend(self.member_uids(pid, id));
            if let Some(squad) = self.squad_record(pid, id) {
                coaches.extend(player_settings::numbers_of(&squad, "coach_unique_id_list"));
            }
        }
        (cards, coaches)
    }

    /// The myClub window for matches against other players: a search with
    /// [`MYCLUB_RANK`] opens it, any other search closes it, and the next
    /// `CMD_SEND_GAME_RESULT` inside it is credited to the reporting
    /// player's economy and closes it. Neither command is answered here: the
    /// World link answers both, and the records this keeps go to the World
    /// beside its match record, as the competitions' credits do.
    fn observe_online(&self, command: &str, request: &KvMessage) {
        let Some(econ) = &self.economy else { return };
        match command {
            "CMD_START_MATCHING" => self
                .myclub_match
                .set(request.text("matching_type") == Some(MYCLUB_RANK)),
            "CMD_SEND_GAME_RESULT" => {
                if !self.myclub_match.take() {
                    return;
                }
                let now = crate::competitions::now();
                let (Some(pid), Some(report)) =
                    (self.pid(request), economy::online_report(request, now))
                else {
                    return;
                };
                let _held = econ.lock();
                let mut book = Book::load(&self.store, pid);
                if !book.exists() {
                    return;
                }
                let main = self.member_uids(pid, self.squads(pid).main);
                let coach = self.main_coach(pid);
                economy::online_result(econ, &mut book, report, &main, coach, now);
                let saves = book.changes();
                if self.store.save_all(pid, &saves) {
                    self.pending.set(saves);
                }
            }
            _ => {}
        }
    }

    /// `CMD_GET_GAMERESULTS` for the myClub results (`game_res_type`
    /// `MYCLUB`), from the economy's records; every other kind is the World's
    /// (`crate::match_records::lists_quick_matches`). The player's own row is
    /// named by the club's name (CHOSEN: no player name is kept here).
    fn myclub_results(&self, request: &KvMessage) -> Option<KvMessage> {
        if request.text("game_res_type") != Some("MYCLUB") {
            return None;
        }
        let econ = self.economy.as_ref()?;
        // The request names whose results; a client viewing its own sends
        // its own pid (OBSERVED).
        let pid = request
            .num("pid")
            .filter(|p| *p != 0)
            .or_else(|| self.pid(request))?;
        let _held = econ.lock();
        let book = Book::load(&self.store, pid);
        let name = self
            .store
            .field(pid, TEAM_KEY, "team_name")
            .unwrap_or_default();
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        economy::game_results(&book, &name, &mut reply);
        Some(reply)
    }

    /// A command the economy answers or extends. Everything it changes, the
    /// economy's records and the team's and squads' alike, is kept in one
    /// batch or not at all (see `crate::pes2021_myclub_book`).
    fn answer_economy(
        &self,
        econ: &SharedEconomy,
        pid: i64,
        command: &str,
        request: &KvMessage,
        reply: KvMessage,
    ) -> KvMessage {
        let _held = econ.lock();
        let mut book = Book::load(&self.store, pid);
        let mut reply = reply;
        let mut saves: Vec<(String, Fields)> = Vec::new();
        // The auction house closes its due rounds and pays what it owes this
        // player before anything else is answered, so every reply's `gp`
        // already holds his refunds. A refusal or a failed save puts the
        // house back as it was.
        let mut house = econ
            .catalogue
            .config
            .auctions
            .enabled
            .then(|| econ.auctions());
        let before = house.as_deref().cloned();
        if let Some(h) = house.as_deref_mut() {
            let now = crate::competitions::now();
            h.tick(econ, now);
            if book.exists() {
                h.settle(econ, &mut book, now);
            }
        }
        let restore = |house: &mut Option<
            std::sync::MutexGuard<'_, crate::pes2021_myclub_auctions::AuctionHouse>,
        >| {
            if let (Some(h), Some(b)) = (house.as_deref_mut(), before.clone()) {
                *h = b;
            }
        };
        if let Err(result) = self.economy_step(
            econ,
            pid,
            command,
            request,
            &mut book,
            &mut reply,
            &mut saves,
            house.as_deref_mut(),
        ) {
            restore(&mut house);
            reply.set_text(envelope::RESULT, result);
            return reply;
        }
        saves.extend(book.changes());
        if !saves.is_empty() {
            if self.store.save_all(pid, &saves) {
                self.pending.set(saves);
            } else {
                // Nothing kept, so nothing the reply describes happened.
                restore(&mut house);
                let mut refused = envelope::reply_to(request, ResultCode::NoErr);
                refused.set_text(envelope::RESULT, "ERR_TOOMANYRECORDS");
                return refused;
            }
        }
        if let Some(h) = house.as_deref_mut() {
            self.pending_house.set(h.take_dirty().then(|| h.render()));
        }
        reply
    }

    #[allow(clippy::too_many_arguments)]
    fn economy_step(
        &self,
        econ: &SharedEconomy,
        pid: i64,
        command: &str,
        request: &KvMessage,
        book: &mut Book,
        reply: &mut KvMessage,
        saves: &mut Vec<(String, Fields)>,
        house: Option<&mut crate::pes2021_myclub_auctions::AuctionHouse>,
    ) -> Result<(), &'static str> {
        use crate::pes2021_myclub_catalogue::PROGRESS;
        let cat = &econ.catalogue;
        let now = crate::competitions::now();
        let has_team = self.store.get(pid, TEAM_KEY).is_some_and(|f| !f.is_empty());
        match command {
            "CMD_GET_MYCLUB_USER_INFO" => {
                *reply = self.answer_read(command, request, std::mem::take(reply));
                if !has_team {
                    // The client's new-club branch (unknown U5: which value it
                    // tests is not read; this is the table's first).
                    reply
                        .set_num("gp", 0)
                        .set_num("pes_point", 0)
                        .set_text("progress_status", PROGRESS[0]);
                } else {
                    // A club that used the tutorial agent before the server
                    // followed the client to the scout step (see
                    // `economy::use_agent`) is moved there now.
                    let agent_used = cat
                        .tutorial_agent
                        .as_ref()
                        .is_some_and(|t| book.agent_uses.get(&t.id).is_some_and(|n| *n > 0));
                    if book.wallet.progress == PROGRESS[2] && agent_used {
                        book.wallet.progress = PROGRESS[3].to_string();
                    }
                    // A club made before the economy was enabled holds no
                    // wallet; it is shown as a continuing club with nothing.
                    let status = if book.exists() {
                        book.wallet.progress.as_str()
                    } else {
                        PROGRESS[PROGRESS.len() - 1]
                    };
                    reply
                        .set_num("gp", book.wallet.gp)
                        .set_num("pes_point", book.wallet.coins)
                        .set_text("progress_status", status);
                }
                // READ: the user info handler (`0x14110cf60`) copies these
                // into the same state `CMD_GET_MYCLUB_COACH_CONTRACT_NORMA`
                // fills, so both answer the same targets.
                let [d, s, v] = cat.config.coach_norma.targets();
                reply
                    .set_num("norma_point_division", d)
                    .set_num("norma_point_sim", s)
                    .set_num("norma_point_vscom", v);
            }
            "CMD_SEND_MYCLUB_PROGRESS_STATUS" => {
                let next = economy::next_progress(request.text("status").unwrap_or(""));
                // Kept as the step the player is now at, which is what
                // `progress_status` reports next time. CHOSEN (U5).
                if book.exists() {
                    book.wallet.progress = next.to_string();
                }
                reply.set_text("next_status", next);
            }
            "CMD_GET_MYCLUB_DEFAULT_COACHLIST" => economy::default_coach_list(cat, reply),
            "CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST" => {
                economy::default_rental_list(cat, now, reply)
            }
            "CMD_GET_MYCLUB_RENTAL_GAMEPLAYERLIST" => economy::rental_market(cat, now, reply),
            "CMD_CREATE_MYCLUB_TEAM" => {
                let (team, _) = self.change(pid, command, request)?;
                saves.extend(team);
                if !book.exists() {
                    let (uids, coach) = economy::grant_new_club(
                        econ,
                        book,
                        request.num("coach_id"),
                        request.num("rental_gameplayer_id"),
                        now,
                    );
                    let mut squads = self.squads(pid);
                    // A player already at MAX_SQUADS keeps its squads and
                    // still gets its cards.
                    if let Some(id) = squads.allocate() {
                        squads.main = id;
                        let members: Vec<KvMessage> = uids
                            .iter()
                            .filter_map(|u| book.card(*u))
                            .map(|c| economy::member_record(cat, c))
                            .collect();
                        let mut squad = player_settings::fields(&[
                            ("name", text(request, "team_name").unwrap_or_default()),
                            ("members", encode_members(&members)),
                        ]);
                        if let Some((cid, uid)) = coach {
                            set(&mut squad, "coach_id_list", cid.to_string());
                            set(&mut squad, "coach_unique_id_list", uid.to_string());
                        }
                        saves.push((squad_key(id), squad));
                        saves.push((SQUADS_KEY.to_string(), squads.to_fields()));
                    }
                    scouts::grant_tutorial(econ, book, now);
                }
            }
            "CMD_RESET_MYCLUB_TEAM" => {
                let (team, _) = self.change(pid, command, request)?;
                saves.extend(team);
                book.reset();
            }
            "CMD_GET_MYCLUB_IS_FIRST_MEMBERLIST" | "CMD_GET_MYCLUB_IS_FIRST_AGENT_MULTIPLE" => {
                let exists = book.exists();
                let seen = if command.ends_with("MEMBERLIST") {
                    &mut book.wallet.first_memberlist_seen
                } else {
                    &mut book.wallet.first_agent_multiple_seen
                };
                reply.set_text("is_first", if *seen { economy::NO } else { economy::YES });
                if exists {
                    *seen = true;
                }
            }
            "CMD_GET_MYCLUB_MAINMENU_INFO" => {
                presents::deliver(econ, book, now);
                economy::mainmenu_info(econ, book, reply);
                // INFERRED by name: the flag the report list's "new
                // report(s)" dialog stands for (`docs/pes2021-community-myclub.md`).
                let changed = house.as_ref().is_some_and(|h| h.has_reports(pid));
                reply.set_text(
                    "is_auction_state_changed",
                    if changed { economy::YES } else { economy::NO },
                );
            }
            c if crate::pes2021_myclub_auctions::COMMANDS.contains(&c) => {
                let house = house.ok_or("ERR_REFUSED")?;
                crate::pes2021_myclub_auctions::answer(
                    econ,
                    house,
                    &self.store,
                    book,
                    c,
                    request,
                    now,
                    reply,
                    saves,
                )?;
            }
            "CMD_GET_MYCLUB_PRESENTLIST" => presents::present_list(econ, book, now, reply),
            "CMD_GET_MYCLUB_LOGIN_BONUS" => presents::login_bonus(econ, book, now, reply),
            "CMD_GET_MYCLUB_ACHIEVEMENTLIST" => achievements::achievement_list(econ, book, reply),
            "CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS" => {
                achievements::receive(econ, book, request, now, reply)
            }
            "CMD_SET_MYCLUB_ACHIEVEMENT" => achievements::set_achievement(econ, book, request),
            "CMD_SEND_MYCLUB_READ_ACHIEVEMENTLIST" => achievements::read(book, request),
            "CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST" => {
                crate::pes2021_myclub_store::store_list(econ, book, now, reply)
            }
            "CMD_GET_MYCLUB_ITEMLIST" => presents::item_list(econ, book, reply),
            "CMD_ENTRY_MYCLUB_WEEKLY_RANKING" => economy::weekly_entry(book, request),
            "CMD_GET_MYCLUB_WEEKLYPOINT_RESULT" => economy::weekly_point_result(book, now, reply),
            "CMD_GET_MYCLUB_WEEKLY_RANKING_BASIC_INFO" => {
                crate::pes2021_myclub_weekly::basic_info(econ, &self.store, book, now, reply)
            }
            // The bits and the GP they pay are kept in one batch, so a bit
            // is never held without its GP or paid twice.
            "CMD_SET_GP_ACHIEVEMENT" => {
                use crate::pes2021_settings as settings;
                let held = settings::held_achievement_words(&self.store, Some(pid));
                let words = settings::merge_achievement_words(held.clone(), request);
                let gp = crate::pes2021_gp_achievements::payout(&held, &words);
                if gp > 0 {
                    book.wallet.gp += gp;
                    book.ledger(
                        cat.config.history_keep,
                        now,
                        "REWARD",
                        ("GP", 0, gp),
                        ("", 0, 0),
                    );
                }
                if words != held {
                    saves.push((
                        settings::GP_ACHIEVEMENT_KEY.to_string(),
                        player_settings::fields(&[(
                            "all_achievement_bit_array",
                            player_settings::join_numbers(&words),
                        )]),
                    ));
                }
                reply
                    .set_num("all_gp", book.wallet.gp)
                    .set_num_array("all_achievement_bit_array", &words);
            }
            "CMD_EXTEND_MYCLUB_ITEM_GAMEPLAYER" => {
                presents::extend_with_ticket(econ, book, request, now, reply)?
            }
            "CMD_USE_MYCLUB_ITEM_RECOVERY" => {
                presents::use_recovery(econ, book, request, now, reply)?
            }
            "CMD_USE_MYCLUB_MANAGEMENT_ITEM" => {
                crate::pes2021_myclub_items::use_management(econ, book, request, now, reply)?
            }
            "CMD_USE_MYCLUB_ADAPTABILITY_RATE_ITEM" => {
                crate::pes2021_myclub_items::use_familiarity(econ, book, request, now, reply)?
            }
            "CMD_USE_MYCLUB_ADD_SKILL_ITEM" => {
                crate::pes2021_myclub_items::use_skill(econ, book, request, now, reply)?
            }
            "CMD_USE_MYCLUB_ADD_POSITION_APTITUDE_ITEM" => {
                crate::pes2021_myclub_items::use_position(econ, book, request, now, reply)?
            }
            "CMD_GET_MYCLUB_GAMEPLAYERLIST" => economy::gameplayer_list(cat, book, reply),
            "CMD_GET_MYCLUB_COACHLIST" => economy::coach_list(cat, book, reply),
            "CMD_GET_MYCLUB_MAIN_SQUAD" => {
                *reply = self.answer_read(command, request, std::mem::take(reply));
                let whose = request.num("target_pid").filter(|p| *p != 0).unwrap_or(pid);
                let theirs = if whose == pid {
                    book.clone()
                } else {
                    Book::load(&self.store, whose)
                };
                // Nothing beside a squad that is not there: a squad reply for
                // a player with no club has crashed the client before.
                if let Some(mut squad) = reply.record("squad").cloned() {
                    let members: Vec<KvMessage> = squad
                        .list("member_list")
                        .unwrap_or_default()
                        .iter()
                        .map(|m| {
                            m.num("gameplayer_unique_id")
                                .and_then(|u| theirs.card(u))
                                .map_or_else(|| m.clone(), |c| economy::member_record(cat, c))
                        })
                        .collect();
                    let uids: Vec<i64> = members
                        .iter()
                        .filter_map(|m| m.num("gameplayer_unique_id"))
                        .collect();
                    squad.set_list("member_list", members);
                    let coach_uids = player_settings::numbers_of(&squad, "coach_unique_id_list");
                    reply.set_record("squad", squad);
                    economy::squad_cards(cat, &theirs, &uids, &coach_uids, reply);
                    if let Some(team) = self.store.get(whose, TEAM_KEY) {
                        if let Some(name) = field(&team, "team_name") {
                            reply.set_text("team_name", name);
                        }
                        if let Some(base) = num(&team, "base_team_id") {
                            reply.set_num("base_team_id", base);
                        }
                    }
                }
            }
            "CMD_SET_MYCLUB_SQUAD_GAMEPLAYER" => {
                if !economy::unowned_members(book, &members_of(request)).is_empty() {
                    return Err("ERR_PLAYERNOTEXIST");
                }
                let (squad, _) = self.change(pid, command, request)?;
                saves.extend(squad);
            }
            "CMD_GET_MYCLUB_VSCOM_OPPONENT" => economy::vscom_opponent(econ, book, reply),
            "CMD_SET_MYCLUB_VSCOM_GAMERESULT" => {
                // The client resends its last vs COM result each time it
                // enters myClub (observed, before and after a club exists), and
                // refusing it stops the entry with C_UZNR_0095 (observed). Only
                // a result for an opponent this server issued and has not yet
                // settled counts; any other is acknowledged and dropped
                // (chosen), so a resend never pays twice.
                let mut side = std::mem::take(&mut book.matches.side);
                if !side.is_empty() {
                    if let Some(own) = economy::own_side(request, book.matches.opponent_team) {
                        side = own.to_string();
                    }
                }
                if book.exists() && !side.is_empty() {
                    let main = self.member_uids(pid, self.squads(pid).main);
                    let coach = self.main_coach(pid);
                    let outcome =
                        economy::vscom_result(econ, book, &side, request, &main, coach, now);
                    if let Some(compe) = &self.competitions.0 {
                        use crate::pes2021_myclub_catalogue::Outcome;
                        let (scored, conceded) = match outcome {
                            Outcome::Win => (1, 0),
                            Outcome::Draw => (0, 0),
                            Outcome::Loss => (0, 1),
                        };
                        saves.extend(compe.credit_com(
                            pid,
                            crate::competitions::MatchOutcome { scored, conceded },
                            now,
                        ));
                    }
                }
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
            "CMD_GET_MYCLUB_GAME_BONUS" => economy::game_bonus(econ, book, reply),
            "CMD_GET_MYCLUB_GAMEPLAYER_EXPERIENCE" => economy::experience(cat, book, reply),
            "CMD_GET_MYCLUB_COM_MATCH_INFO" => economy::com_match_info(book, now, reply),
            "CMD_SEND_MYCLUB_MATCH_RATING" => economy::fold_ratings(book, request),
            "CMD_EXTEND_MYCLUB_GAMEPLAYER" => {
                economy::extend_cards(econ, book, request, now, reply)?
            }
            "CMD_SELL_MYCLUB_GAMEPLAYER" => {
                let (cards, _) = self.in_squads(pid);
                economy::sell_cards(econ, book, request, &cards, now, reply)?
            }
            "CMD_SET_MYCLUB_PROTECTED_ENABLE" => economy::protect(book, request, true)?,
            "CMD_SET_MYCLUB_PROTECTED_DISABLE" => economy::protect(book, request, false)?,
            "CMD_GET_MYCLUB_MARKET_COACHLIST" => economy::market_coach_list(econ, now, reply),
            "CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE" => {
                economy::coach_available(econ, book, request, reply)
            }
            "CMD_BUY_MYCLUB_MARKET_COACH" => economy::buy_coach(econ, book, request, now, reply)?,
            "CMD_RENT_MYCLUB_GAMEPLAYER" => economy::rent(econ, book, request, now, reply)?,
            "CMD_EXTEND_MYCLUB_COACH" => economy::extend_coach(econ, book, request, now, reply)?,
            "CMD_SELL_MYCLUB_COACH" => {
                let (_, coaches) = self.in_squads(pid);
                economy::sell_coach(econ, book, request, &coaches, now, reply)?
            }
            "CMD_GET_MYCLUB_MARKET_AGENTLIST" => economy::market_agent_list(econ, book, now, reply),
            "CMD_GET_MYCLUB_AGENT_DRAW_RATE" => {
                economy::draw_rate(econ, book, request, now, reply)?
            }
            "CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST" => {
                economy::procurable(econ, request, now, reply)
            }
            "CMD_GET_MYCLUB_COACH_CONTRACT_NORMA" => {
                economy::coach_norma(econ, book, request, reply)
            }
            "CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_RARITY" => {
                crate::pes2021_myclub_trades::procurable(econ, request, reply)
            }
            "CMD_TRADE_MYCLUB_GAMEPLAYER" => {
                let (cards, _) = self.in_squads(pid);
                crate::pes2021_myclub_trades::trade(econ, book, request, &cards, now, reply)?
            }
            "CMD_USE_MYCLUB_AGENT" => economy::use_agent(econ, book, request, now, reply)?,
            "CMD_GET_MYCLUB_SCOUTLIST" => {
                scouts::grant_tutorial(econ, book, now);
                scouts::scout_list(econ, book, reply);
            }
            "CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT" => {
                scouts::procurable(econ, book, request, reply)
            }
            "CMD_GET_MYCLUB_PROCURABLE_SCOUTLIST_GAMEPLAYER" => {
                scouts::for_player(econ, book, request, reply)
            }
            "CMD_USE_MYCLUB_SCOUT" => scouts::use_scouts(econ, book, request, now, reply)?,
            "CMD_SELL_MYCLUB_SCOUT" => scouts::sell(econ, book, request, now, reply)?,
            "CMD_GET_MYCLUB_STAFF_LIST" => crate::pes2021_myclub_trainers::staff_list(book, reply),
            "CMD_CREATE_MYCLUB_STAFF" => {
                let (cards, _) = self.in_squads(pid);
                crate::pes2021_myclub_trainers::create(econ, book, request, &cards, now, reply)?
            }
            "CMD_USE_MYCLUB_STAFF" => {
                crate::pes2021_myclub_trainers::use_staff(econ, book, request, now, reply)?
            }
            "CMD_USE_MYCLUB_TACTICAL_TRAINING" => {
                let squad = request
                    .num("squad_id")
                    .unwrap_or_else(|| self.squads(pid).main);
                let members = self.member_uids(pid, squad);
                crate::pes2021_myclub_items::use_tactical_training(
                    econ, book, request, &members, now, reply,
                )?
            }
            "CMD_GET_OFFMODE_PLAYER_PARAMETERLIST" => {
                crate::pes2021_myclub_items::offmode_parameters(econ, book, request, reply)
            }
            _ => {}
        }
        Ok(())
    }
}

fn is_change(command: &str) -> bool {
    !(command.starts_with("CMD_GET_") || command == "CMD_CHECK_MYCLUB_STORE")
}

impl ContextHandler for Pes2021MyClub {
    fn context(&self) -> Context {
        Context::Menu
    }

    fn serves(&self, _context: Context) -> bool {
        false
    }

    fn commands(&self) -> &'static [&'static str] {
        COMMANDS
    }

    fn all_commands(&self) -> Vec<&'static str> {
        let mut out: Vec<&'static str> =
            COMMANDS.iter().copied().filter(|c| self.known(c)).collect();
        if let Some(schema) = crate::schema::for_title(self.title) {
            out.extend(
                schema
                    .keys()
                    .map(String::as_str)
                    .filter(|c| self.spend_refusal(c).is_some()),
            );
        }
        out
    }

    /// The squad and team replies send every field whose value the player
    /// set; the card data beside them is Konami's (see the module doc).
    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        self.claims(command).then_some(Fidelity::Partial)
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        self.observe_online(command, request);
        if command == "CMD_GET_GAMERESULTS" {
            // The Records page of the unique-id generation keeps the
            // handling it had without cards: its `CMD_GET_GAMERESULTS`
            // shape was not read.
            return match &self.cards {
                Some(cards) if !cards.gen().unique_ids() => self.myclub_results_cards(request),
                _ => self.myclub_results(request),
            };
        }
        if !self.claims(command) {
            return None;
        }
        self.pending.take();
        self.pending_house.take();
        if command == "CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP"
            && request.num(envelope::RQID) != Some(0)
        {
            self.refund_watch
                .0
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        if let Some(econ) = self.economy.as_ref().filter(|e| economy_hosts(e, command)) {
            let reply = match self.pid(request) {
                Some(pid) => self.answer_economy(econ, pid, command, request, reply),
                None => {
                    reply.set_text(envelope::RESULT, "ERR_NOPLAYER");
                    reply
                }
            };
            return Some(retain_read(self.title, command, reply));
        }
        // A card catalogue hosts its own GP economy, which refuses a short
        // balance itself (`crate::pes2017_myclub_market`).
        let hosted = self.cards.is_some() && crate::pes2017_myclub::COMMANDS.contains(&command);
        if let Some(refusal) = self.spend_refusal(command).filter(|_| !hosted) {
            let coins = text(request, "use_pes_point").as_deref() == Some(YES);
            reply.set_text(
                envelope::RESULT,
                if coins {
                    "ERR_INSUFFICIENT_PES_POINT"
                } else {
                    refusal
                },
            );
            return Some(reply);
        }
        if let Some(cat) = self.cards.as_ref().and_then(|c| c.get()) {
            return Some(self.answer_cards(cat, command, request, reply));
        }
        let reply = if is_change(command) {
            match self
                .pid(request)
                .map(|pid| (pid, self.change(pid, command, request)))
            {
                None => {
                    reply.set_text(envelope::RESULT, "ERR_NOPLAYER");
                    reply
                }
                Some((_, Err(result))) => {
                    reply.set_text(envelope::RESULT, result);
                    reply
                }
                Some((pid, Ok((saves, squad)))) => {
                    self.keep_each(pid, saves);
                    if let Some(squad) = squad {
                        reply.set_num("squad_id", squad);
                    }
                    reply
                }
            }
        } else {
            self.answer_read(command, request, reply)
        };
        Some(retain_read(self.title, command, reply))
    }

    /// The auction house's two pushes, sent behind the connection's
    /// heartbeat: `CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL` once the lot the
    /// player's detail screen shows has changed, and
    /// `CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP` once GP was returned to him,
    /// after this connection has itself asked for its refunds (on entering
    /// myClub): before that a pushed refund would reach no toast.
    ///
    /// OBSERVED 2026-10-07, two retail clients: neither command is ever sent
    /// as a request while the screens are open. The client sends the
    /// refund watch once on entering myClub and the detail watch not at all,
    /// so a reply per request reached nobody and an outbid player's screen
    /// and GP header stayed as they were. Both are therefore pushed (`rqid`
    /// 0, routed by `msgid` like every push of this generation) with the
    /// reply each request would have had. The heartbeat, every 30 s on the
    /// same connection (OBSERVED), is the only request the client sends
    /// while it waits; riding on it is CHOSEN, and so is the delay it gives.
    fn follow_up(&self, request: &KvMessage, _reply: &KvMessage) -> Vec<KvMessage> {
        if request.command() != Some("CMD_SEND_HEARTBEAT") || self.economy.is_none() {
            return Vec::new();
        }
        let Some(pid) = self.identity.as_ref().and_then(|i| i.pid()) else {
            return Vec::new();
        };
        let (mut saves, mut house, mut out) = (Vec::new(), None, Vec::new());
        let mut watches = vec![(
            "CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL",
            "update_auction_scout_detail",
        )];
        if self
            .refund_watch
            .0
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            watches.push((
                "CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP",
                "refunded_gp_list",
            ));
        }
        for (command, carries) in watches {
            let mut ask = KvMessage::new();
            ask.set_text(envelope::MSG, command)
                .set_num(envelope::RQID, 0)
                .set_num("pid", pid);
            let Some(reply) = self.answer(&ask) else {
                continue;
            };
            saves.extend(self.pending.take());
            house = self.pending_house.take().or(house);
            if reply.get(carries).is_some() && reply.text(envelope::RESULT) == Some("NOERR") {
                out.push(reply);
            }
        }
        // Kept for the heartbeat's side effect, which follows this.
        self.pending.set(saves);
        self.pending_house.set(house);
        out
    }

    /// Hands the World the records the answer just kept, as one chain,
    /// after any the player's HTTP commands left in the economy's outbox
    /// (`crate::pes2021_myclub_presents`), which are older.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        let posted = match (&self.economy, self.pid(request)) {
            (Some(econ), Some(pid)) => econ.collect(pid),
            _ => Vec::new(),
        };
        let house = self.pending_house.take().map(|value| Command::SaveSetting {
            key: crate::pes2021_myclub_auctions::SETTING_KEY.to_string(),
            value,
        });
        let mut commands = posted
            .into_iter()
            .chain(self.pending.take())
            .map(|(key, fields)| Command::SaveProfileData { conn, key, fields })
            .chain(house);
        let first = commands.next()?;
        Some(commands.fold(first, |acc, next| {
            Command::Both(Box::new(acc), Box::new(next))
        }))
    }
}

#[cfg(test)]
mod coach_slot_tests {
    use super::{pad_coaches, COACH_SLOTS};
    use std::collections::BTreeSet;

    #[test]
    fn a_squad_with_one_manager_is_padded_to_the_slots_the_client_walks() {
        let all: BTreeSet<i64> = [5, 100316, 100400, 100500].into_iter().collect();
        let mut ids = vec![100316];
        pad_coaches(&mut ids, &all);
        assert_eq!(ids, vec![100316, 100400, 100500]);
        assert_eq!(ids.len(), COACH_SLOTS);
    }

    #[test]
    fn the_padding_wraps_and_never_repeats_a_manager() {
        let all: BTreeSet<i64> = [5, 6, 100316].into_iter().collect();
        let mut ids = vec![100316];
        pad_coaches(&mut ids, &all);
        assert_eq!(ids, vec![100316, 5, 6]);
        let mut small = vec![5];
        pad_coaches(&mut small, &[5].into_iter().collect());
        assert_eq!(small, vec![5]);
    }

    #[test]
    fn an_empty_list_stays_empty() {
        let mut ids: Vec<i64> = Vec::new();
        pad_coaches(&mut ids, &[1, 2, 3].into_iter().collect());
        assert!(ids.is_empty());
    }
}
