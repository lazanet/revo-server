//! Events, eFootball League competitions and Matchdays for PES 2017 and PES
//! 2021, from an operator's schedule ([`crate::competitions`]).
//!
//! Each list and description is answered from the schedule. Each entry, and
//! each result a player reports while playing in one of these modes, is a
//! player record kept in [`PlayerSettings`] and through the World as
//! `Command::SaveProfileData`, so it survives a restart. A table is every
//! entered player's record, sorted ([`crate::competitions::table`]).
//!
//! # Where the shapes come from
//!
//! Every reply's nesting is OBSERVED in PES 2021's decoders, read with
//! `tools/pes2021-decoder-nesting.py` into
//! `events-decoders.txt`; which reply field
//! compares against which enumeration is in [`crate::competitions`]. PES 2017
//! has the event commands and `CMD_GET_PESLEAGUE_MAINMENU_INFO` only. Its field
//! names are observed in its own schema; that they nest as PES 2021's do is
//! INFERRED, and every PES 2017 reply is cut down to the names its schema
//! lists ([`retain_read`]), so nothing it never reads is sent.
//!
//! A field is sent only when this server has something true to say about it:
//! an operator setting, a count, or the player's own record. What neither the
//! schedule nor a player's play establishes (banner files, rewards, clan
//! information, squad ratings) is left out, so the client keeps its own
//! default.
//!
//! # Which results count
//!
//! A player is playing a competition between its `CMD_JOIN_*_MODE` and
//! `CMD_LEAVE_*_MODE` (INFERRED from the names; the client sends the pair
//! around each mode's menus). A `CMD_SEND_GAME_RESULT` reported in that time
//! is credited to the competition the player is entered in, from the report's
//! own `side`, `home_score` and `away_score`, to the reporting player only.
//! CHOSEN: three points a win and one a draw, for eFootball League standings,
//! Matchday points and an event run's `win_point` alike. The World link keeps
//! the same request as its match record, so the two are handed to the World
//! together ([`Alongside`]).
//!
//! The report's `side` is taken to be `HOME` or `AWAY` (INFERRED: those are the
//! names of the client's side table `0x143801660`, and the pairing push sends
//! them); a number 0 or 1 is read the same way. PES 2021 was seen sending
//! `CMD_SEND_GAME_RESULT` from the uploading player only after one match
//! (`docs/pes2021-matching-sequence.md`), and from both after another, so a
//! player who does not report is not credited. That is the first thing a
//! real-client run should check.
//!
//! # Seams
//!
//! Commands of these modes that are not hosted are answered here with a named
//! reason and the default below, rather than falling through to the schema
//! acknowledgement unexplained. Each one's classification is in
//! `docs/pes-online-events-and-myclub.md`.
//!
//! - Rewards (`CMD_GET_PESLEAGUE_COMPE_REWARD_LIST`,
//!   `CMD_GET_MATCHDAY_ACHIEVEMENT_REWARD`, `CMD_GET_MATCHDAY_WATCH_MATCH_REWARD`):
//!   Konami's present catalogue. `result` alone, an empty list.
//! - The Matchday final (`CMD_START_MATCHDAY_PICKUP_MATCHING`,
//!   `CMD_START_MATCHDAY_ENTRY_PICKUP_MATCH`, `CMD_CANCEL_MATCHDAY_ENTRY_PICKUP_MATCH`,
//!   `CMD_SET_MATCHDAY_START_WATCH_MATCH`, `CMD_GET_MATCHDAY_FINAL_RESULT_INFO`,
//!   `CMD_GET_WATCHING_MATCH_LIST`, `CMD_SEND_WATCHING_RESULT`): the pick-up
//!   match and its broadcast need a server-side match feed nothing here
//!   describes. The main menu never reports a pick-up phase, so the client is
//!   not sent there; if it asks anyway, `result` alone.
//! - Qualification (`CMD_GET_PESLEAGUE_COMPE_PARTICIPATION_RIGHT`), co-op
//!   event progress (`CMD_SYNC_COMPEV_PROGRESS`) and the eFootball League main
//!   menu's flags (`CMD_GET_PESLEAGUE_MAINMENU_INFO`: `division`, `new_result`,
//!   and PES 2017's match counters): unknown semantics, `result` alone.

use std::sync::{Arc, Mutex};

use pes_proto::{KvMessage, KvValue, Title};
use pes_runtime::parked::{Correlation, Parked};
use pes_world::command::Message;
use pes_world::{Command, ConnId};

use crate::competitions::{self as comp, MatchOutcome, SharedSchedule, Standing};
use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::player_settings::{self, Fields, PlayerSettings};
use crate::service::{ContextHandler, Fidelity};

const YES: &str = "YES";
const NO: &str = "NO";

fn yes(b: bool) -> &'static str {
    if b {
        YES
    } else {
        NO
    }
}

/// Result names the client has (OBSERVED in its result tables,
/// `corpus/pes2021/reference/enum-tables.txt`). Which refusal uses which is
/// CHOSEN among the names the client's command table lists for the command,
/// so each shows its own text (`corpus/pes2021/reference/error-dialogs.txt`).
const ERR_COMPE_NOTFOUND: &str = "ERR_COMPE_NOTFOUND";
const ERR_COMPE_BEFORE_ENTRYTIME: &str = "ERR_COMPE_BEFORE_ENTRYTIME";
const ERR_COMPE_AFTER_ENTRYTIME: &str = "ERR_COMPE_AFTER_ENTRYTIME";
const ERR_COMPE_FULL: &str = "ERR_COMPE_FULL";
const ERR_NOPLAYER: &str = "ERR_NOPLAYER";

/// Rankings and lists return at most this many rows at once. CHOSEN; every
/// one of these requests sends `start_index` and reads `list_max`, so the
/// client pages.
pub const PAGE: usize = 50;

pub const EVENT_COMMANDS: &[&str] = &[
    "CMD_GET_COMPEV_LIST",
    "CMD_GET_COMPEV_INFO",
    "CMD_GET_COMPEV_MAINMENU_INFO",
    "CMD_GET_COMPEV_MYENTRY_COMPEID",
    "CMD_JOIN_COMPEV",
    "CMD_LEAVE_COMPEV",
    "CMD_REENTRY_COMPEV",
    "CMD_JOIN_COMPEV_MODE",
    "CMD_LEAVE_COMPEV_MODE",
    "CMD_GET_EVENT_CATEGORY_LIST",
];

pub const LEAGUE_COMMANDS: &[&str] = &[
    "CMD_GET_PESLEAGUE_1VS1_MAINMENU_INFO",
    "CMD_GET_PESLEAGUE_MAINMENU_INFO",
    "CMD_GET_PESLEAGUE_COMPE_LIST",
    "CMD_GET_PESLEAGUE_COMPE_INFO",
    "CMD_GET_PESLEAGUE_COMPE_OVERVIEW_INFO",
    "CMD_GET_PESLEAGUE_COMPE_REWARD_INFO",
    "CMD_GET_PESLEAGUE_COMPE_TEAM_LIST",
    "CMD_GET_PESLEAGUE_COMPE_RANKING",
    "CMD_GET_PESLEAGUE_COMPE_RANKING_BYID",
    "CMD_GET_PESLEAGUE_COMPE_RESULT_LIST",
    "CMD_JOIN_PESLEAGUE_COMPE",
    "CMD_LEAVE_PESLEAGUE_COMPE",
    "CMD_JOIN_PESLEAGUE_COMPE_MODE",
    "CMD_LEAVE_PESLEAGUE_COMPE_MODE",
];

pub const MATCHDAY_COMMANDS: &[&str] = &[
    "CMD_GET_MATCHDAY_LIST",
    "CMD_GET_MATCHDAY_INFO",
    "CMD_GET_MATCHDAY_MAINMENU_INFO",
    "CMD_GET_MATCHDAY_RANKING",
    "CMD_GET_MATCHDAY_RANKING_BYID",
    "CMD_JOIN_MATCHDAY",
    "CMD_LEAVE_MATCHDAY",
    "CMD_JOIN_MATCHDAY_MODE",
    "CMD_LEAVE_MATCHDAY_MODE",
];

/// The not-hosted commands of these modes and why; see the module's seams.
pub const SEAMS: &[(&str, &str)] = &[
    (
        "CMD_GET_PESLEAGUE_COMPE_REWARD_LIST",
        "rewards are Konami's present catalogue",
    ),
    (
        "CMD_GET_MATCHDAY_ACHIEVEMENT_REWARD",
        "rewards are Konami's present catalogue",
    ),
    (
        "CMD_GET_MATCHDAY_WATCH_MATCH_REWARD",
        "rewards are Konami's present catalogue",
    ),
    (
        "CMD_START_MATCHDAY_PICKUP_MATCHING",
        "the Matchday final is not hosted",
    ),
    (
        "CMD_START_MATCHDAY_ENTRY_PICKUP_MATCH",
        "the Matchday final is not hosted",
    ),
    (
        "CMD_CANCEL_MATCHDAY_ENTRY_PICKUP_MATCH",
        "the Matchday final is not hosted",
    ),
    (
        "CMD_SET_MATCHDAY_START_WATCH_MATCH",
        "the Matchday final is not hosted",
    ),
    (
        "CMD_GET_MATCHDAY_FINAL_RESULT_INFO",
        "the Matchday final is not hosted",
    ),
    (
        "CMD_GET_WATCHING_MATCH_LIST",
        "the Matchday final is not hosted",
    ),
    (
        "CMD_SEND_WATCHING_RESULT",
        "the Matchday final is not hosted",
    ),
    (
        "CMD_GET_PESLEAGUE_COMPE_PARTICIPATION_RIGHT",
        "qualification rights are not modelled",
    ),
    (
        "CMD_SYNC_COMPEV_PROGRESS",
        "co-op event progress is not modelled",
    ),
];

/// The competition a connection is playing, between a `CMD_JOIN_*_MODE` and
/// its `CMD_LEAVE_*_MODE`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Playing {
    /// An event mode, `EVENT` or `COM`.
    Event(String),
    League,
    Matchday,
}

#[derive(Debug, Clone)]
pub struct Pes2021Competitions {
    title: Title,
    schedule: SharedSchedule,
    store: PlayerSettings,
    identity: Option<crate::account::ConnectionIdentity>,
    accounts: Option<crate::account::AccountStore>,
    /// Per connection, like the handler: a profile is built per connection.
    playing: Arc<Mutex<Option<Playing>>>,
}

impl PartialEq for Pes2021Competitions {
    fn eq(&self, other: &Self) -> bool {
        self.title == other.title && self.schedule == other.schedule && self.store == other.store
    }
}

impl Eq for Pes2021Competitions {}

/// The schedule the event handler serves, kept so `CMD_GET_MYCLUB_MAINMENU_INFO`
/// can say which myClub tiles have something behind them.
static MENU_SCHEDULE: Mutex<Option<SharedSchedule>> = Mutex::new(None);

/// PES 2018's myClub main menu tells the client whether the Online Challenge
/// Cup and Competitions tiles lead anywhere: `exist_online_challenge` and
/// `exist_online_challenge_not_cleared` for events in `EVENT` mode,
/// `exist_compe` and `exist_compe_joinnable` for the others (field names READ
/// in the image; that the tiles are those two is INFERRED from the greyed
/// tiles OBSERVED while all four were absent). Cleared state is per player and
/// not known here, so an open event counts as not cleared (CHOSEN).
pub fn menu_flags(now: i64) -> KvMessage {
    let schedule = MENU_SCHEDULE
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(SharedSchedule::current));
    menu_flags_for(schedule.as_deref(), now)
}

fn menu_flags_for(schedule: Option<&comp::Schedule>, now: i64) -> KvMessage {
    let mut m = KvMessage::new();
    let open = |event_mode: bool| {
        schedule.as_ref().is_some_and(|s| {
            s.events
                .iter()
                .any(|e| e.start <= now && now < e.end && (e.mode == "EVENT") == event_mode)
        })
    };
    m.set_text("exist_online_challenge", yes(open(true)))
        .set_text("exist_online_challenge_not_cleared", yes(open(true)))
        .set_text("exist_compe", yes(open(false)))
        .set_text("exist_compe_joinnable", yes(open(false)));
    m
}

impl Pes2021Competitions {
    pub fn new(title: Title, schedule: SharedSchedule, store: PlayerSettings) -> Self {
        if title == Title::Pes2018 {
            if let Ok(mut g) = MENU_SCHEDULE.lock() {
                *g = Some(schedule.clone());
            }
        }
        Self {
            title,
            schedule,
            store,
            identity: None,
            accounts: None,
            playing: Default::default(),
        }
    }

    /// Answer for the player this connection's login admitted, and name it
    /// from the account store in tables. Without these a request's `pid` is
    /// trusted and a player is listed by number, which only a bare handler in
    /// a test gets.
    pub fn with_identity(
        mut self,
        identity: crate::account::ConnectionIdentity,
        accounts: crate::account::AccountStore,
    ) -> Self {
        self.identity = Some(identity);
        self.accounts = Some(accounts);
        self
    }

    fn claims(&self, command: &str) -> bool {
        let known = crate::schema::for_title(self.title).is_some_and(|s| s.contains_key(command));
        known
            && (EVENT_COMMANDS.contains(&command)
                || LEAGUE_COMMANDS.contains(&command)
                || MATCHDAY_COMMANDS.contains(&command)
                || SEAMS.iter().any(|(c, _)| *c == command))
    }

    fn pid(&self, request: &KvMessage) -> Option<i64> {
        match &self.identity {
            Some(identity) => identity.pid(),
            None => {
                let pid = request.num("pid")?;
                self.store.tag_title(pid, self.wire_title().as_str());
                Some(pid)
            }
        }
    }

    /// The title this connection plays on the wire, which tags its players
    /// and picks the tables it lists (`self.title` is the handlers' chain
    /// title, shared by PES 2015 and PES 2016 with PES 2017).
    fn wire_title(&self) -> Title {
        self.identity.as_ref().map_or(self.title, |i| i.title())
    }

    fn name(&self, pid: i64) -> String {
        self.identity
            .as_ref()
            .and_then(|i| i.get())
            .and_then(|platform| self.accounts.as_ref()?.name_of(&platform))
            .unwrap_or_else(|| pid.to_string())
    }

    fn record(&self, pid: Option<i64>, key: &str) -> Option<Fields> {
        self.store.get(pid?, key)
    }

    /// `CMD_GET_PESLEAGUE_MAINMENU_INFO` (request `mode`, table
    /// `0x143800a68`: `NORMAL MYCLUB PESLEAGUE MYCLUB_PESLEAGUE`, READ,
    /// prepare `0x1410a2e00`). READ, handler `0x1410a2ee0` (command object
    /// `CommandObjectCmdGetPesLgMainMenuInfo`): `division` is looked up in
    /// the 13-entry table of getter `0x141b9f6e0`, `NONE D12 ... D1`, the same
    /// the Weekly eFootball League's basic info uses, and kept at the league
    /// state's `+0x30` (an unknown spelling reads as `NONE`); `new_result` is
    /// compared with `YES` and kept at `+0x34`. CHOSEN: a myClub mode answers
    /// the player's weekly myClub division (`crate::pes2021_myclub_weekly`;
    /// that the menu means that division is INFERRED from the shared table),
    /// every other mode `NONE`; `new_result` is `NO`, since what counts as a
    /// new result is not read.
    ///
    /// READ where `division` is used: the eFootball League competition list
    /// (`OnlinePesLgCompeList`, constructor `0x140db1550`) copies the state's
    /// division index to its `+0x268`, and the entry builder (`0x140db1deb`)
    /// compares it with an entry's two limits (`entry_limit_division_min` and
    /// `_max` of `CMD_GET_PESLEAGUE_COMPE_LIST`, kept at entry `+0x50` and
    /// `+0x54`) when the entry's limit flag (`+0x4c`, INFERRED to be
    /// `entry_limit_division`) is set: outside the range the entry gets state
    /// 1 instead of open. The main menu itself shows no division text there.
    /// This server sends no limit, so every entry stays open whatever the
    /// division is.
    fn league_mainmenu(
        &self,
        pid: Option<i64>,
        request: &KvMessage,
        mut reply: KvMessage,
    ) -> KvMessage {
        let myclub = matches!(
            text(request, "mode").as_deref(),
            Some("MYCLUB" | "MYCLUB_PESLEAGUE")
        );
        let division = if myclub {
            self.record(pid, crate::pes2021_myclub_book::WALLET_KEY)
                .and_then(|w| {
                    w.iter()
                        .find(|(k, _)| k == "weekly_division")
                        .and_then(|(_, v)| v.parse::<i64>().ok())
                })
                .filter(|d| (1..=crate::pes2021_myclub_weekly::DIVISIONS).contains(d))
        } else {
            None
        };
        reply.set_text(
            "division",
            &division.map_or_else(|| "NONE".to_string(), |d| format!("D{d}")),
        );
        reply.set_text("new_result", "NO");
        reply
    }
}

/// A request's text field, whether sent as text or a number.
fn text(request: &KvMessage, key: &str) -> Option<String> {
    player_settings::text_of(request, key)
}

/// Drop every field the title's decoder for `command` does not read. A field
/// name absent from the schema is one this title never looks for anywhere in
/// that reply, so sending it would only be a guess on the wire.
pub fn retain_read(title: Title, command: &str, message: KvMessage) -> KvMessage {
    let Some(schema) = crate::schema::for_title(title).and_then(|s| s.get(command)) else {
        return message;
    };
    let read: std::collections::HashSet<&str> =
        schema.reads.iter().map(|(n, _)| n.as_str()).collect();
    filter(&message, &read)
}

fn filter(message: &KvMessage, read: &std::collections::HashSet<&str>) -> KvMessage {
    let mut out = KvMessage::new();
    for (key, value) in message.iter() {
        if !read.contains(key) && !matches!(key, "msg" | "msgid" | "rqid" | "result") {
            continue;
        }
        match value {
            KvValue::Number(n) => {
                out.set_num(key, *n);
            }
            KvValue::Bool(b) => {
                out.set_bool(key, *b);
            }
            KvValue::Text(t) => {
                out.set_text(key, t);
            }
            KvValue::Record(r) => {
                out.set_record(key, filter(r, read));
            }
            KvValue::List(l) => {
                out.set_list(key, l.iter().map(|r| filter(r, read)).collect());
            }
            KvValue::Array(a) => {
                out.set_array(key, a.clone());
            }
        }
    }
    out
}

// --- Events ----------------------------------------------------------------

/// One event as the list and the info read it: `compe_list[]` and
/// `compe_data.compe_info` have the same fields in the same order.
fn event_record(
    title: Title,
    e: &comp::Event,
    entrants: usize,
    cleared: bool,
    locked: bool,
) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("compe_kind", &e.kind)
        .set_num("compe_id", e.id)
        .set_num("compe_start_time", e.start)
        .set_num("compe_end_time", e.end)
        .set_text("compe_name", &e.name)
        .set_text("entry_type", &e.entry_type);
    for (key, value) in [
        ("entry_national_id", e.entry_national_id),
        ("entry_team_id", e.entry_team_id),
        ("entry_player_num", e.entry_player_num),
        ("entry_teamspirit_min", e.entry_teamspirit_min),
        ("entry_teamspirit_max", e.entry_teamspirit_max),
        ("entry_teamstrength_min", e.entry_teamstrength_min),
        ("entry_teamstrength_max", e.entry_teamstrength_max),
        ("entry_coach_id", e.entry_coach_id),
    ] {
        if let Some(v) = value {
            m.set_num(key, v);
        }
    }
    // INFERRED: the number of players taking part, beside the entry limits.
    m.set_num("player_num", entrants as i64);
    if let Some(level) = &e.cpu_level {
        m.set_text("compe_cpu_level", level);
    }
    for (key, value) in [
        ("add_limit_vscom_win_rate", e.add_limit_vscom_win_rate),
        ("add_limit_rating_min", e.add_limit_rating_min),
        ("add_limit_rating_max", e.add_limit_rating_max),
        ("add_limit_match_num_min", e.add_limit_match_num_min),
        ("add_limit_match_num_max", e.add_limit_match_num_max),
    ] {
        if let Some(v) = value {
            m.set_num(key, v);
        }
    }
    // PES 2018 and PES 2019 compare the club's matches and rating with these
    // limits and read an absent one as 0, so the entry dialog refuses with
    // "You are not eligible to enter this competition" (OBSERVED, PES 2019:
    // "Matches 0 or lower"; the list showed Ineligible until rating and
    // match limits were sent). Unlimited is a large number (CHOSEN; no
    // spelling of "none" was read).
    if matches!(title, Title::Pes2018 | Title::Pes2019) {
        for (key, value, unlimited) in [
            ("add_limit_rating_min", e.add_limit_rating_min, 0),
            ("add_limit_rating_max", e.add_limit_rating_max, 999_999),
            (
                "add_limit_match_num_max",
                e.add_limit_match_num_max,
                999_999,
            ),
        ] {
            if value.is_none() {
                m.set_num(key, unlimited);
            }
        }
    }
    // PES 2018 and PES 2019 read a `status` of the record, an element of the
    // competition status table (`NOCREATE` to `DELETED`, READ in both
    // images' enum registration, the table PES 2013's cups use). That an
    // open event is `ENTRY` is INFERRED from the cups' `ENTRY` showing the
    // entry menu; without one the list reads "Ineligible" and Enter is
    // refused (OBSERVED, PES 2019).
    if matches!(title, Title::Pes2018 | Title::Pes2019) {
        let now = comp::now();
        m.set_text(
            "status",
            if now < e.start {
                "CREATED"
            } else if now < e.end {
                "ENTRY"
            } else {
                "END"
            },
        );
    }
    m.set_text("is_squad_bonus", yes(e.squad_bonus))
        .set_text("is_cleared", yes(cleared))
        .set_text("is_coop_match", yes(e.coop))
        .set_text("is_locked", yes(locked));
    if let Some(d) = &e.difficulty {
        m.set_text("difficulty", d);
    }
    m
}

/// A player's run of an event.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Run {
    ended: bool,
    cleared_this_run: bool,
    win_point: i64,
    games: i64,
    clear_count: i64,
}

impl Run {
    fn from_fields(f: &Fields) -> Self {
        Self {
            ended: comp::text(f, "status") == Some(comp::EVENT_ENDED),
            cleared_this_run: comp::text(f, "compe_result") == Some(comp::RESULT_CLEARED),
            win_point: comp::num(f, "win_point").unwrap_or(0),
            games: comp::num(f, "progress_game_count").unwrap_or(0),
            clear_count: comp::num(f, "clear_count").unwrap_or(0),
        }
    }

    fn to_fields(&self) -> Fields {
        let result = match (self.ended, self.cleared_this_run) {
            (false, _) => comp::RESULT_NONE,
            (true, true) => comp::RESULT_CLEARED,
            (true, false) => comp::RESULT_FAILED,
        };
        player_settings::fields(&[
            (
                "status",
                if self.ended {
                    comp::EVENT_ENDED
                } else {
                    comp::EVENT_IN_PROGRESS
                }
                .to_string(),
            ),
            ("compe_result", result.to_string()),
            ("win_point", self.win_point.to_string()),
            ("progress_game_count", self.games.to_string()),
            ("clear_count", self.clear_count.to_string()),
        ])
    }

    /// A fresh run, keeping how often the event was cleared before.
    fn restart(&self) -> Self {
        Self {
            clear_count: self.clear_count,
            ..Self::default()
        }
    }

    /// Count one match. A run ends after the event's `clear_match_num`
    /// matches, cleared when it reached `clear_win_point`. CHOSEN, from the
    /// names: nothing establishes how Konami judged a run.
    fn apply(&mut self, event: &comp::Event, outcome: MatchOutcome) {
        if self.ended {
            return;
        }
        self.games += 1;
        self.win_point += outcome.points();
        if event.clear_match_num > 0 && self.games >= event.clear_match_num {
            self.ended = true;
            self.cleared_this_run = self.win_point >= event.clear_win_point;
            if self.cleared_this_run {
                self.clear_count += 1;
            }
        }
    }
}

impl Pes2021Competitions {
    fn run(&self, pid: Option<i64>, event: i64) -> Option<Run> {
        self.record(pid, &comp::event_progress_key(event))
            .map(|f| Run::from_fields(&f))
    }

    fn entrants(&self, key: &str) -> usize {
        self.store.every_in(key, self.wire_title().as_str()).len()
    }

    fn event_locked(&self, pid: Option<i64>, e: &comp::Event) -> bool {
        e.locked
            || e.precondition
                .is_some_and(|before| !self.run(pid, before).is_some_and(|r| r.clear_count > 0))
    }

    fn event_entry(&self, pid: Option<i64>, mode: &str) -> Option<(i64, Fields)> {
        let fields = self.record(
            pid,
            &comp::event_entry_key(player_settings::key_word(mode)?),
        )?;
        let id = comp::num(&fields, "compe_id").filter(|id| *id != 0)?;
        Some((id, fields))
    }

    fn compev_list(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let schedule = self.schedule.current();
        let pid = self.pid(request);
        let now = comp::now();
        let kind = text(request, "compe_list_kind").unwrap_or_else(|| "NOW_PLAY".to_string());
        let mode = text(request, "compe_mode");
        // INFERRED from the kinds' names: what is running, what is to come,
        // what has ended, and what has ended that the player took part in.
        // Watching is not hosted, so there is nothing to watch.
        let events: Vec<KvMessage> = schedule
            .events
            .iter()
            .filter(|e| mode.as_deref().is_none_or(|m| m == e.mode))
            .filter(|e| match kind.as_str() {
                "NOW_PLAY" => e.start <= now && now < e.end,
                "SCHEDULE" => now < e.start,
                "OLD_ALL" => e.end <= now,
                "OLD_MY" => e.end <= now && self.run(pid, e.id).is_some(),
                _ => false,
            })
            .map(|e| {
                let run = self.run(pid, e.id);
                event_record(
                    self.wire_title(),
                    e,
                    self.entrants(&comp::event_progress_key(e.id)),
                    run.is_some_and(|r| r.clear_count > 0),
                    self.event_locked(pid, e),
                )
            })
            .collect();
        reply.set_text("compe_list_kind", &kind);
        reply.set_num("compe_num", events.len() as i64);
        reply.set_list("compe_list", events);
        reply
    }

    fn compev_info(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let schedule = self.schedule.current();
        let pid = self.pid(request);
        let Some(e) = request.num("compe_id").and_then(|id| schedule.event(id)) else {
            return reject(reply, ERR_COMPE_NOTFOUND);
        };
        let run = self.run(pid, e.id);
        let mut data = KvMessage::new();
        data.set_record(
            "compe_info",
            event_record(
                self.wire_title(),
                e,
                self.entrants(&comp::event_progress_key(e.id)),
                run.as_ref().is_some_and(|r| r.clear_count > 0),
                self.event_locked(pid, e),
            ),
        );
        data.set_num("clear_match_num", e.clear_match_num)
            .set_num("clear_win_point", e.clear_win_point);
        if let Some(ball) = e.ball_id {
            data.set_num("usable_ball_id", ball);
        }
        if let Some(before) = e.precondition {
            data.set_num("precondition_compe_id", before);
            if let Some(b) = schedule.event(before) {
                data.set_text("precondition_compe_name", &b.name);
            }
        }
        // Whether clearing this event opens another. INFERRED from the name.
        let opens = schedule
            .events
            .iter()
            .any(|other| other.precondition == Some(e.id));
        data.set_text("is_exist_unlocked_compe_by_cleared", yes(opens));
        reply.set_record("compe_data", data);
        reply
    }

    fn compev_mainmenu(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let schedule = self.schedule.current();
        // Another player's run when the request names one (`target_pid`).
        let pid = request
            .num("target_pid")
            .filter(|p| *p != 0)
            .or_else(|| self.pid(request));
        let Some(id) = request.num("compe_id") else {
            return reply;
        };
        if let Some(run) = self.run(pid, id) {
            let fields = run.to_fields();
            for (k, v) in &fields {
                match k.as_str() {
                    "status" | "compe_result" => reply.set_text(k, v),
                    _ => reply.set_num(k, v.parse().unwrap_or(0)),
                };
            }
            let mode = schedule
                .event(id)
                .map(|e| e.mode.clone())
                .unwrap_or_default();
            if let Some(level) = self
                .event_entry(pid, &mode)
                .and_then(|(_, f)| comp::text(&f, "compe_cpu_level").map(str::to_string))
            {
                reply.set_text("cpu_level", &level);
            }
        }
        reply
    }

    /// PES 2018's main menu reply: the run's status and an empty match
    /// history (CHOSEN: what the history lists is unread).
    fn compev_mainmenu_log(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let pid = request
            .num("target_pid")
            .filter(|p| *p != 0)
            .or_else(|| self.pid(request));
        let Some(id) = request.num("compe_id") else {
            return reply;
        };
        let Some(run) = self.run(pid, id) else {
            return reply;
        };
        let fields = run.to_fields();
        let mut log = KvMessage::new();
        if let Some(status) = comp::text(&fields, "status") {
            log.set_text("status", status);
        }
        log.set_list("match_history", Vec::new());
        reply.set_record("compe_log", log);
        reply.set_num("cleared_count", run.clear_count);
        reply
    }

    fn compev_myentry(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let pid = self.pid(request);
        let mode = text(request, "compe_mode").unwrap_or_default();
        reply.set_text("compe_mode", &mode);
        if let Some((id, fields)) = self.event_entry(pid, &mode) {
            reply.set_num("compe_id", id);
            if let Some(level) = comp::text(&fields, "compe_cpu_level").filter(|l| !l.is_empty()) {
                reply.set_text("compe_cpu_level", level);
            }
            if let Some(run) = self.run(pid, id) {
                reply.set_num("progress_game_count", run.games);
            }
        }
        reply
    }

    /// Why joining `id` in `mode` is refused, if it is.
    ///
    /// The names are the ones the client's table lists for the command
    /// (READ): `CMD_JOIN_COMPEV` has both entry-time results, `CMD_REENTRY_COMPEV`
    /// only the closing one, so a re-entry before the start is "not found". No
    /// row of either command names an invitation, so a player the event does
    /// not admit is told there is no such competition, as for a locked event.
    fn join_refusal(
        &self,
        pid: Option<i64>,
        mode: &str,
        id: Option<i64>,
        reentry: bool,
    ) -> Option<&'static str> {
        let schedule = self.schedule.current();
        pid?;
        let Some(e) = id.and_then(|id| schedule.event(id)) else {
            return Some(ERR_COMPE_NOTFOUND);
        };
        if e.mode != mode {
            return Some(ERR_COMPE_NOTFOUND);
        }
        let now = comp::now();
        if now < e.start {
            return Some(if reentry {
                ERR_COMPE_NOTFOUND
            } else {
                ERR_COMPE_BEFORE_ENTRYTIME
            });
        }
        if e.end <= now {
            return Some(ERR_COMPE_AFTER_ENTRYTIME);
        }
        if self.event_locked(pid, e) || !pid.is_some_and(|p| e.admits(p)) {
            return Some(ERR_COMPE_NOTFOUND);
        }
        None
    }

    /// Whether the event this connection is playing has matchmaking closed
    /// now. Only an `EVENT` run is gated: it is the one played against other
    /// players. CHOSEN: any `CMD_START_MATCHING` sent between
    /// `CMD_JOIN_COMPEV_MODE` and its leave is taken to be that event's
    /// search, since the client's `matching_type` table has no event value
    /// (`docs/pes-online-events-and-myclub.md`).
    pub fn search_refusal(&self, request: &KvMessage) -> Option<comp::Closed> {
        let schedule = self.schedule.current();
        let playing = self.playing.lock().ok().and_then(|p| p.clone())?;
        let Playing::Event(mode) = playing else {
            return None;
        };
        if mode != "EVENT" {
            return None;
        }
        let pid = self.pid(request);
        let (id, _) = self.event_entry(pid, &mode)?;
        schedule.event(id)?.may_search(comp::now()).err()
    }

    /// The rating record an `EVENT` result changes: Elo against the opponent
    /// the World paired this player with, or against a fresh player when the
    /// pairing is gone. CHOSEN. Each player's report rates that player alone,
    /// so the second to report meets an opponent already moved by the first;
    /// the difference is under one point at K 32 for any ordinary gap.
    fn rate_event(&self, pid: i64, outcome: MatchOutcome, now: i64) -> Option<(String, Fields)> {
        let (id, _) = self.event_entry(Some(pid), "EVENT")?;
        let key = comp::event_rating_key(id);
        let theirs = crate::pes2021_world::opponent_of(pid)
            .and_then(|opp| self.store.get(opp, &key))
            .map_or(pes_world::standings::START_RATING, |f| {
                comp::EventRating::from_fields(&f).rating
            });
        let mut mine = self
            .store
            .get(pid, &key)
            .map(|f| comp::EventRating::from_fields(&f))
            .unwrap_or_default();
        mine.name = self.name(pid);
        mine.apply(outcome, theirs, now);
        Some((key, mine.to_fields()))
    }

    fn category_list(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let schedule = self.schedule.current();
        let pid = self.pid(request);
        let now = comp::now();
        let mut rows = Vec::new();
        // INFERRED: a category per kind of competition, counting the open
        // ones and, for events, the open ones the player has not cleared.
        for (category, mode) in [
            (comp::CATEGORY_EVENT, "EVENT"),
            (comp::CATEGORY_VSCOM, "COM"),
        ] {
            let open: Vec<&comp::Event> = schedule
                .events
                .iter()
                .filter(|e| e.mode == mode && e.start <= now && now < e.end)
                .collect();
            if open.is_empty() {
                continue;
            }
            let not_cleared = open
                .iter()
                .filter(|e| !self.run(pid, e.id).is_some_and(|r| r.clear_count > 0))
                .count();
            let mut row = KvMessage::new();
            row.set_text("event_category", category)
                .set_num("open_event_num", open.len() as i64)
                .set_num("not_cleared_event_num", not_cleared as i64)
                .set_num(
                    "recent_event_start_time",
                    open.iter().map(|e| e.start).max().unwrap_or(0),
                );
            rows.push(row);
        }
        let leagues: Vec<&comp::League> = schedule
            .leagues
            .iter()
            .filter(|l| l.start_date <= now && now < l.end_date)
            .collect();
        if !leagues.is_empty() {
            let mut row = KvMessage::new();
            row.set_text("event_category", comp::CATEGORY_LEAGUE)
                .set_num("open_event_num", leagues.len() as i64)
                .set_num(
                    "recent_event_start_time",
                    leagues.iter().map(|l| l.start_date).max().unwrap_or(0),
                );
            rows.push(row);
        }
        let matchdays: Vec<&comp::Matchday> = schedule
            .matchdays
            .iter()
            .filter(|m| m.start_date <= now && now < m.end_date)
            .collect();
        if !matchdays.is_empty() {
            let mut row = KvMessage::new();
            row.set_text("event_category", comp::CATEGORY_MATCHDAY)
                .set_num("open_event_num", matchdays.len() as i64)
                .set_num(
                    "recent_event_start_time",
                    matchdays.iter().map(|m| m.start_date).max().unwrap_or(0),
                );
            rows.push(row);
        }
        // The online cups of `[[competitions]]` are the `COMPE` category, which
        // What's On (`is_myclub` `NO`) lists. INFERRED: the client's category
        // spellings (`MYCLUB_VSCOM_COMPE`, `MYCLUB_EVENT_COMPE`, `MYCLUB_COMPE`,
        // `MYCLUB_PESLEAGUE`, `COMPE`, `PESLEAGUE`, READ at `0x14268b7f8` in
        // PES 2019) pair the myClub ones with their own and leave `COMPE` for
        // the cups; the count and start time are as for the other rows.
        if matches!(self.title, Title::Pes2018 | Title::Pes2019)
            && request.text("is_myclub") == Some("NO")
        {
            let open: Vec<_> = crate::pes2013_compe::configured_offers()
                .into_iter()
                .filter(|o| {
                    o.window
                        .is_some_and(|(start, end)| start <= now && now < end)
                })
                .collect();
            if !open.is_empty() {
                let mut row = KvMessage::new();
                row.set_text("event_category", comp::CATEGORY_CUP)
                    .set_num("open_event_num", open.len() as i64)
                    .set_num("not_cleared_event_num", open.len() as i64)
                    .set_num(
                        "recent_event_start_time",
                        open.iter()
                            .filter_map(|o| o.window)
                            .map(|w| w.0)
                            .max()
                            .unwrap_or(0),
                    );
                rows.push(row);
            }
        }
        reply.set_list("event_category_list", rows);
        reply
    }
}

// --- eFootball League ------------------------------------------------------

/// One competition as the list reads it (`compe_list[]`) and, without the
/// player's own flags, as `compe_data` of the info reads it.
fn league_record(l: &comp::League, entrants: usize, now: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("compe_id", l.id)
        .set_text("compe_name", &l.name)
        .set_text("is_myclub", yes(l.myclub))
        .set_text("match_type", &l.match_type)
        .set_num("start_date", l.start_date)
        .set_num("end_date", l.end_date)
        .set_num("entry_limit_date", l.entry_limit_date)
        .set_num("match_end_date", l.match_end_date)
        .set_num("entry_user_num", entrants as i64);
    if let Some(max) = l.entry_user_max {
        m.set_num("entry_user_max", max);
    }
    m.set_text("is_end", yes(l.end_date <= now));
    // CHOSEN: the competition's own id, since this server has one id per
    // competition where Konami's apparently had two.
    m.set_num("compe_db_id", l.id);
    m
}

fn rank_row(rank: usize, pid: i64, s: &Standing, me: Option<i64>) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("pid", pid)
        .set_text("entry_name", &s.name)
        .set_num("team_id", s.team_id)
        .set_num("point", s.points)
        .set_num("rank", rank as i64)
        .set_num("win_count", s.won)
        .set_num("draw_count", s.drawn)
        .set_num("lose_count", s.lost)
        .set_num("match_num", s.played())
        .set_num("get_score", s.scored)
        .set_num("lose_score", s.conceded)
        .set_num("diff_score", s.scored - s.conceded)
        .set_num("recode_date", s.updated)
        .set_num("continuous_win", s.streak)
        .set_text("is_mydata", yes(me == Some(pid)));
    m
}

impl Pes2021Competitions {
    fn league_entry(&self, pid: Option<i64>) -> Option<(i64, Fields)> {
        let fields = self.record(pid, comp::LEAGUE_ENTRY_KEY)?;
        let id = comp::num(&fields, "compe_id").filter(|id| *id != 0)?;
        Some((id, fields))
    }

    fn league_list(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let schedule = self.schedule.current();
        let pid = self.pid(request);
        let now = comp::now();
        let entered = self.league_entry(pid).map(|(id, _)| id);
        let start = request.num("start_index").unwrap_or(0).max(0) as usize;
        // `is_end` and `is_join_only` in the request: INFERRED as "list ended
        // competitions" and "list only the one I entered".
        let ended = text(request, "is_end").as_deref() == Some(YES);
        let joined_only = text(request, "is_join_only").as_deref() == Some(YES);
        let all: Vec<&comp::League> = schedule
            .leagues
            .iter()
            .filter(|l| (l.end_date <= now) == ended)
            .filter(|l| !joined_only || entered == Some(l.id))
            .collect();
        let rows: Vec<KvMessage> = all
            .iter()
            .skip(start)
            .take(PAGE)
            .map(|l| {
                let mut r = league_record(l, self.entrants(&comp::league_standing_key(l.id)), now);
                r.set_text("is_entry", yes(entered == Some(l.id)));
                r
            })
            .collect();
        if let Some(mode) = text(request, "mode") {
            reply.set_text("mode", &mode);
        }
        reply.set_list("compe_list", rows);
        reply.set_num("list_num", all.len().saturating_sub(start).min(PAGE) as i64);
        reply.set_num("list_max", all.len() as i64);
        reply
    }

    fn league_info(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let schedule = self.schedule.current();
        let pid = self.pid(request);
        let Some(l) = request.num("compe_id").and_then(|id| schedule.league(id)) else {
            return reject(reply, ERR_COMPE_NOTFOUND);
        };
        let mut data = league_record(
            l,
            self.entrants(&comp::league_standing_key(l.id)),
            comp::now(),
        );
        data.set_text("is_exist_overview_info", yes(!l.overview.is_empty()))
            .set_text("is_exist_participation_right", NO)
            .set_text("is_exist_rewardInfo", yes(!l.reward_info.is_empty()));
        if let Some(ball) = l.ball_id {
            data.set_num("use_ball_id", ball);
        }
        reply.set_record("compe_data", data);
        // READ (`0x141befa29`): a top-level string the entry dialog opens.
        if let Some(url) = &l.eula_url {
            reply.set_text("eula_url", url);
        }
        let entry = self.league_entry(pid).filter(|(id, _)| *id == l.id);
        reply.set_text("entry_compe", yes(entry.is_some()));
        if let Some(team) = entry.and_then(|(_, f)| comp::num(&f, "team_id")) {
            reply.set_num("team_id", team);
        }
        reply
    }

    fn league_ranking(
        &self,
        request: &KvMessage,
        mut reply: KvMessage,
        around_me: bool,
    ) -> KvMessage {
        let schedule = self.schedule.current();
        let me = self.pid(request);
        let Some(l) = request.num("compe_id").and_then(|id| schedule.league(id)) else {
            return reject(reply, ERR_COMPE_NOTFOUND);
        };
        let rows = comp::table(
            &self.store,
            &comp::league_standing_key(l.id),
            self.wire_title().as_str(),
        );
        let view = request
            .num("view_num")
            .filter(|n| *n > 0)
            .map_or(PAGE, |n| (n as usize).min(PAGE));
        // BYID asks for the rows around the asker (INFERRED from the name and
        // from its request carrying no start index).
        let start = if around_me {
            rows.iter()
                .position(|(pid, _, _)| Some(*pid) == me)
                .map_or(0, |i| i.saturating_sub(view / 2))
        } else {
            request.num("start_index").unwrap_or(0).max(0) as usize
        };
        let list: Vec<KvMessage> = rows
            .iter()
            .enumerate()
            .skip(start)
            .take(view)
            .map(|(i, (pid, s, _))| rank_row(i + 1, *pid, s, me))
            .collect();
        reply.set_num("list_num", list.len() as i64);
        reply.set_list("rank_list", list);
        reply.set_num("list_max", rows.len() as i64);
        reply.set_num(
            "update_date",
            rows.iter().map(|(_, s, _)| s.updated).max().unwrap_or(0),
        );
        reply
    }

    fn league_one_on_one(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let schedule = self.schedule.current();
        let pid = self.pid(request);
        let Some(l) = request.num("compe_id").and_then(|id| schedule.league(id)) else {
            return reject(reply, ERR_COMPE_NOTFOUND);
        };
        for (key, value) in [
            ("matching_first_date", l.matching_first_date),
            ("matching_time", l.matching_time),
            ("matching_interval", l.matching_interval),
            ("regulation_match_num", l.regulation_match_num),
        ] {
            if let Some(v) = value {
                reply.set_num(key, v);
            }
        }
        reply.set_num("compe_end_time", l.end_date);
        // READ (`0x1410be4a0`, the reply's handler): `rank_type` is looked up in
        // the two-entry table `POINT RATING` (`0x143800a28`) and kept in the
        // 1 vs 1 menu's state; an absent or unknown spelling reads as `POINT`.
        // CHOSEN: `POINT`, because the standings here are points.
        reply.set_text("rank_type", "POINT");
        if let Some(fields) = self.record(pid, &comp::league_standing_key(l.id)) {
            let s = Standing::from_fields(&fields);
            reply
                .set_num("team_id", s.team_id)
                .set_num("point", s.points)
                .set_num("win_count", s.won)
                .set_num("lose_count", s.lost)
                .set_num("draw_count", s.drawn)
                .set_num("match_num", s.played());
        }
        reply
    }

    /// Competitions that have ended that the player played in.
    fn league_results(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let schedule = self.schedule.current();
        let pid = self.pid(request);
        let now = comp::now();
        let only = request.num("compe_id").filter(|id| *id != 0);
        let mut list = Vec::new();
        for l in schedule
            .leagues
            .iter()
            .filter(|l| l.end_date <= now && only.is_none_or(|id| id == l.id))
        {
            let rows = comp::table(
                &self.store,
                &comp::league_standing_key(l.id),
                self.wire_title().as_str(),
            );
            let Some(rank) = rows.iter().position(|(p, _, _)| Some(*p) == pid) else {
                continue;
            };
            let mut r = KvMessage::new();
            r.set_num("compe_id", l.id)
                .set_text("compe_name", &l.name)
                .set_num("start_date", l.start_date)
                .set_num("end_date", l.end_date)
                .set_num("player_rank", rank as i64 + 1)
                .set_num("entry_user_num", rows.len() as i64);
            list.push(r);
        }
        reply.set_list("result_list", list);
        reply
    }
}

// --- Matchday ----------------------------------------------------------------

fn group_record(g: &comp::MatchdayGroup) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num_array("team_list", &g.team_ids)
        .set_num("team_list_num", g.team_ids.len() as i64)
        .set_text("group_name", &g.name)
        .set_text("group_desc", &g.description)
        .set_text("is_entry_restricted", NO);
    m
}

impl Pes2021Competitions {
    fn matchday_entry(&self, pid: Option<i64>, id: i64) -> Option<Fields> {
        self.record(pid, &comp::matchday_entry_key(id))
            .filter(|f| comp::text(f, "group").is_some_and(|g| g != comp::MATCHDAY_GROUP_NONE))
    }

    /// One Matchday as the list reads it (`compe_list[]`) and the info reads it
    /// (`compe_info.info_overview`).
    fn matchday_record(&self, m: &comp::Matchday, pid: Option<i64>, now: i64) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_num("compe_id", m.id)
            .set_text("compe_name", &m.name)
            .set_text("is_disp_compe_name", YES)
            .set_record("group_info_a", group_record(&m.group_a))
            .set_record("group_info_b", group_record(&m.group_b))
            .set_text("match_type", &m.match_type)
            .set_text("squad_type", &m.squad_type)
            .set_text("group_type", &m.group_type)
            .set_text("rating_rank", &m.rating_rank)
            .set_num("start_date", m.start_date)
            .set_num("entry_limit_date", m.entry_limit_date)
            .set_num("end_group_match_date", m.end_group_match_date)
            .set_num("pickup_member_date", m.pickup_member_date)
            .set_num("end_date", m.end_date)
            .set_num(
                "entry_user_num",
                self.entrants(&comp::matchday_entry_key(m.id)) as i64,
            );
        if let Some(max) = m.entry_user_max {
            r.set_num("entry_user_max", max);
        }
        r.set_text("is_end", yes(m.end_date <= now))
            .set_text("is_entry", yes(self.matchday_entry(pid, m.id).is_some()))
            .set_num("compe_db_id", m.id)
            .set_text("is_possible_watch", NO);
        r
    }

    fn matchday_list(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let schedule = self.schedule.current();
        let pid = self.pid(request);
        let now = comp::now();
        let start = request.num("start_index").unwrap_or(0).max(0) as usize;
        let all = &schedule.matchdays;
        let rows: Vec<KvMessage> = all
            .iter()
            .skip(start)
            .take(PAGE)
            .map(|m| self.matchday_record(m, pid, now))
            .collect();
        reply.set_num("list_num", rows.len() as i64);
        reply.set_list("compe_list", rows);
        reply.set_num("list_max", all.len() as i64);
        reply
    }

    fn matchday_info(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let schedule = self.schedule.current();
        let pid = self.pid(request);
        let Some(m) = request.num("compe_id").and_then(|id| schedule.matchday(id)) else {
            return reject(reply, ERR_COMPE_NOTFOUND);
        };
        let mut info = KvMessage::new();
        info.set_record("info_overview", self.matchday_record(m, pid, comp::now()));
        info.set_num("compe_db_id", m.id);
        // CHOSEN: no terms of use of its own. Left out, the client asks the
        // player to accept terms and opens `eula_url`, which with no url is
        // `http://error/` in the Steam browser (observed, retail client).
        info.set_text("is_check_eula", NO);
        if let Some(ball) = m.ball_id {
            info.set_num("ball_id", ball);
        }
        let entry = self.matchday_entry(pid, m.id);
        info.set_text(
            "joined_matchday_group",
            entry
                .as_ref()
                .and_then(|f| comp::text(f, "group"))
                .unwrap_or(comp::MATCHDAY_GROUP_NONE),
        );
        if let Some(team) = entry.as_ref().and_then(|f| comp::num(f, "team_id")) {
            info.set_num("team_id", team);
        }
        reply.set_record("compe_info", info);
        reply
    }

    fn matchday_mainmenu(&self, request: &KvMessage, mut reply: KvMessage) -> KvMessage {
        let schedule = self.schedule.current();
        let pid = self.pid(request);
        let Some(m) = request.num("compe_id").and_then(|id| schedule.matchday(id)) else {
            return reject(reply, ERR_COMPE_NOTFOUND);
        };
        let rows = comp::table(
            &self.store,
            &comp::matchday_entry_key(m.id),
            self.wire_title().as_str(),
        );
        let total = |group: &str| -> i64 {
            rows.iter()
                .filter(|(_, _, f)| comp::text(f, "group") == Some(group))
                .map(|(_, s, _)| s.points)
                .sum()
        };
        // The group stage is hosted and the pick-up final is not, so a
        // Matchday goes from its group matches straight to its result.
        let progress = if comp::now() < m.end_group_match_date {
            comp::MATCHDAY_PROGRESS_GROUP_MATCH
        } else {
            comp::MATCHDAY_PROGRESS_RESULT
        };
        let mut group = KvMessage::new();
        if let Some(i) = rows.iter().position(|(p, _, _)| Some(*p) == pid) {
            group
                .set_num("matchday_point", rows[i].1.points)
                .set_num("matchday_rank", i as i64 + 1);
        }
        group
            .set_num("matchday_ranking_user_num", rows.len() as i64)
            .set_num(
                "total_matchday_point_group_a",
                total(comp::MATCHDAY_GROUP_A),
            )
            .set_num(
                "total_matchday_point_group_b",
                total(comp::MATCHDAY_GROUP_B),
            );
        let mut info = KvMessage::new();
        info.set_text("matchday_progress", progress)
            .set_record("group_match_info", group);
        if progress == comp::MATCHDAY_PROGRESS_RESULT {
            // READ: `group_result` is looked up in `WIN DRAW LOSE` (table
            // `0x143800eb8`), so an absent value reads as `WIN` for everyone.
            // CHOSEN: the player's group against the other on the group
            // stage's point totals, since no pick-up match decides it. The
            // final's reward and the pick-up reward are `NO` and `NONE`
            // (tables `0x143802118`; the reward lists are the operator's
            // present catalogue, not modelled).
            let mine = self
                .matchday_entry(pid, m.id)
                .and_then(|f| comp::text(&f, "group").map(str::to_string));
            let (a, b) = (total(comp::MATCHDAY_GROUP_A), total(comp::MATCHDAY_GROUP_B));
            let result = match mine.as_deref() {
                Some(g)
                    if (g == comp::MATCHDAY_GROUP_A && a > b)
                        || (g == comp::MATCHDAY_GROUP_B && b > a) =>
                {
                    "WIN"
                }
                Some(_) if a != b => "LOSE",
                _ => "DRAW",
            };
            info.set_text("group_result", result)
                .set_text("is_final_reward", NO)
                .set_text("is_get_final_reward", NO)
                .set_text("pickup_reward_type", "MATCHDAY_PICKUP_REWARD_NONE");
        }
        reply.set_record("mainmenu_info", info);
        reply
    }

    fn matchday_ranking(
        &self,
        request: &KvMessage,
        mut reply: KvMessage,
        around_me: bool,
    ) -> KvMessage {
        let schedule = self.schedule.current();
        let me = self.pid(request);
        let Some(m) = request.num("compe_id").and_then(|id| schedule.matchday(id)) else {
            return reject(reply, ERR_COMPE_NOTFOUND);
        };
        let rows = comp::table(
            &self.store,
            &comp::matchday_entry_key(m.id),
            self.wire_title().as_str(),
        );
        let view = request
            .num("view_num")
            .filter(|n| *n > 0)
            .map_or(PAGE, |n| (n as usize).min(PAGE));
        let start = if around_me {
            rows.iter()
                .position(|(pid, _, _)| Some(*pid) == me)
                .map_or(0, |i| i.saturating_sub(view / 2))
        } else {
            request.num("start_index").unwrap_or(0).max(0) as usize
        };
        let list: Vec<KvMessage> = rows
            .iter()
            .enumerate()
            .skip(start)
            .take(view)
            .map(|(i, (pid, s, _))| {
                // The element's `pname` is a user record, `pid` and a name
                // record (OBSERVED nesting, decoder `0x141c038d0`).
                let mut user = KvMessage::new();
                user.set_num("pid", *pid)
                    .set_record("pname", crate::pairing::player_name(&s.name));
                let mut row = KvMessage::new();
                row.set_record("pname", user)
                    .set_text("entry_name", &s.name)
                    .set_num("team_id", s.team_id)
                    .set_num("rank", i as i64 + 1)
                    .set_num("matchday_point", s.points)
                    .set_num("recode_date", s.updated);
                row
            })
            .collect();
        reply.set_num("list_num", list.len() as i64);
        reply.set_list("rank_list", list);
        reply.set_num("list_max", rows.len() as i64);
        reply.set_num(
            "update_date",
            rows.iter().map(|(_, s, _)| s.updated).max().unwrap_or(0),
        );
        reply
    }
}

fn reject(mut reply: KvMessage, result: &str) -> KvMessage {
    reply.set_text(envelope::RESULT, result);
    reply
}

/// Seams answered once each per process get a log line naming why.
fn seam_reported() -> &'static Mutex<std::collections::BTreeSet<&'static str>> {
    static REPORTED: std::sync::OnceLock<Mutex<std::collections::BTreeSet<&'static str>>> =
        std::sync::OnceLock::new();
    REPORTED.get_or_init(Default::default)
}

/// How a `CMD_SEND_GAME_RESULT` went for the player who sent it.
pub fn reported_outcome(request: &KvMessage) -> Option<MatchOutcome> {
    // A match that ended abnormally is not a result. CHOSEN: the clients
    // report a match called off for inactivity with its 0-0 and
    // `abnormalend_reason` `NO_OPERATION` (observed), and crediting it made
    // a called-off match a league draw. Absent or `NOERR` is a finished match.
    if request
        .text("abnormalend_reason")
        .is_some_and(|r| r != "NOERR")
    {
        return None;
    }
    let home = request.num("home_score")?;
    let away = request.num("away_score")?;
    let side = match request.get("side")? {
        KvValue::Text(t) => t.to_ascii_uppercase(),
        KvValue::Number(0) => "HOME".to_string(),
        KvValue::Number(1) => "AWAY".to_string(),
        _ => return None,
    };
    match side.as_str() {
        "HOME" => Some(MatchOutcome {
            scored: home,
            conceded: away,
        }),
        "AWAY" => Some(MatchOutcome {
            scored: away,
            conceded: home,
        }),
        _ => None,
    }
}

impl ContextHandler for Pes2021Competitions {
    fn context(&self) -> Context {
        Context::Menu
    }

    fn serves(&self, _context: Context) -> bool {
        false
    }

    fn commands(&self) -> &'static [&'static str] {
        EVENT_COMMANDS
    }

    fn all_commands(&self) -> Vec<&'static str> {
        EVENT_COMMANDS
            .iter()
            .chain(LEAGUE_COMMANDS)
            .chain(MATCHDAY_COMMANDS)
            .chain(SEAMS.iter().map(|(c, _)| c))
            .copied()
            .filter(|c| self.claims(c))
            .collect()
    }

    /// Hosted commands send every field this server can say something true
    /// about, and leave the rest (banners, rewards) to the client's defaults;
    /// seams are partial by definition.
    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        if !self.claims(command) {
            return None;
        }
        Some(if SEAMS.iter().any(|(c, _)| *c == command) {
            Fidelity::Partial
        } else {
            Fidelity::Full
        })
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let schedule = self.schedule.current();
        let command = request.command()?;
        // Not one of this handler's commands: the search belongs to the
        // matchmaking handlers behind it, and is only refused here while the
        // event being played has matchmaking closed.
        if command == "CMD_START_MATCHING" {
            let closed = self.search_refusal(request)?;
            return Some(reject(
                envelope::reply_to(request, ResultCode::NoErr),
                closed.result(),
            ));
        }
        if !self.claims(command) {
            return None;
        }
        let reply = envelope::reply_to(request, ResultCode::NoErr);
        let pid = self.pid(request);
        let reply = match command {
            "CMD_GET_COMPEV_LIST" => self.compev_list(request, reply),
            "CMD_GET_COMPEV_INFO" => self.compev_info(request, reply),
            // PES 2017's main menu reads a match log of a different shape,
            // whose nesting is unread; it keeps the bare acknowledgement.
            // PES 2019's schema equals PES 2020's (READ), so it takes the
            // flat reply below.
            // PES 2018 reads the log record `compe_log` (`status`,
            // `match_history`) and `cleared_count` (READ in its image).
            "CMD_GET_COMPEV_MAINMENU_INFO" if self.wire_title() == Title::Pes2018 => {
                self.compev_mainmenu_log(request, reply)
            }
            "CMD_GET_COMPEV_MAINMENU_INFO"
                if self.title.is_2017_dialect() && self.wire_title() != Title::Pes2019 =>
            {
                reply
            }
            "CMD_GET_COMPEV_MAINMENU_INFO" => self.compev_mainmenu(request, reply),
            "CMD_GET_COMPEV_MYENTRY_COMPEID" => self.compev_myentry(request, reply),
            "CMD_JOIN_COMPEV" => {
                let mode = text(request, "compe_mode").unwrap_or_default();
                match self.join_refusal(pid, &mode, request.num("compe_id"), false) {
                    Some(err) => reject(reply, if pid.is_none() { ERR_NOPLAYER } else { err }),
                    None => reply,
                }
            }
            "CMD_REENTRY_COMPEV" => {
                let id = request.num("compe_id");
                let mode = id
                    .and_then(|id| schedule.event(id))
                    .map(|e| e.mode.clone())
                    .unwrap_or_default();
                match self.join_refusal(pid, &mode, id, true) {
                    Some(err) => reject(reply, err),
                    None => reply,
                }
            }
            "CMD_GET_EVENT_CATEGORY_LIST" => self.category_list(request, reply),
            "CMD_GET_PESLEAGUE_1VS1_MAINMENU_INFO" => self.league_one_on_one(request, reply),
            "CMD_GET_PESLEAGUE_MAINMENU_INFO"
                if matches!(self.title, Title::Pes2018 | Title::Pes2020 | Title::Pes2021) =>
            {
                self.league_mainmenu(pid, request, reply)
            }
            "CMD_GET_PESLEAGUE_COMPE_LIST" => self.league_list(request, reply),
            "CMD_GET_PESLEAGUE_COMPE_INFO" => self.league_info(request, reply),
            "CMD_GET_PESLEAGUE_COMPE_OVERVIEW_INFO" | "CMD_GET_PESLEAGUE_COMPE_REWARD_INFO" => {
                match request.num("compe_id").and_then(|id| schedule.league(id)) {
                    Some(l) if command.ends_with("OVERVIEW_INFO") => {
                        let mut r = reply;
                        r.set_text("overview_info", &l.overview);
                        r
                    }
                    Some(l) => {
                        let mut r = reply;
                        r.set_text("reward_info", &l.reward_info);
                        r
                    }
                    None => reject(reply, ERR_COMPE_NOTFOUND),
                }
            }
            "CMD_GET_PESLEAGUE_COMPE_TEAM_LIST" => {
                match request.num("compe_id").and_then(|id| schedule.league(id)) {
                    Some(l) => {
                        let mut r = reply;
                        r.set_num_array("team_list", &l.team_ids)
                            .set_num("team_list_num", l.team_ids.len() as i64);
                        r
                    }
                    None => reject(reply, ERR_COMPE_NOTFOUND),
                }
            }
            "CMD_GET_PESLEAGUE_COMPE_RANKING" => self.league_ranking(request, reply, false),
            "CMD_GET_PESLEAGUE_COMPE_RANKING_BYID" => self.league_ranking(request, reply, true),
            "CMD_GET_PESLEAGUE_COMPE_RESULT_LIST" => self.league_results(request, reply),
            "CMD_JOIN_PESLEAGUE_COMPE" => {
                match request.num("compe_id").and_then(|id| schedule.league(id)) {
                    None => reject(reply, ERR_COMPE_NOTFOUND),
                    Some(l) => {
                        let now = comp::now();
                        let key = comp::league_standing_key(l.id);
                        let already = self.record(pid, &key).is_some();
                        if pid.is_none() {
                            reject(reply, ERR_NOPLAYER)
                        } else if now < l.start_date {
                            reject(reply, ERR_COMPE_BEFORE_ENTRYTIME)
                        } else if l.entry_limit_date <= now {
                            reject(reply, ERR_COMPE_AFTER_ENTRYTIME)
                        } else if !already
                            && l.entry_user_max
                                .is_some_and(|max| self.entrants(&key) as i64 >= max)
                        {
                            reject(reply, ERR_COMPE_FULL)
                        } else {
                            reply
                        }
                    }
                }
            }
            "CMD_GET_MATCHDAY_LIST" => self.matchday_list(request, reply),
            "CMD_GET_MATCHDAY_INFO" => self.matchday_info(request, reply),
            "CMD_GET_MATCHDAY_MAINMENU_INFO" => self.matchday_mainmenu(request, reply),
            "CMD_GET_MATCHDAY_RANKING" => self.matchday_ranking(request, reply, false),
            "CMD_GET_MATCHDAY_RANKING_BYID" => self.matchday_ranking(request, reply, true),
            "CMD_JOIN_MATCHDAY" => {
                match request.num("compe_id").and_then(|id| schedule.matchday(id)) {
                    None => reject(reply, ERR_COMPE_NOTFOUND),
                    Some(m) => {
                        let group = text(request, "entry_matchday_group").unwrap_or_default();
                        let now = comp::now();
                        let key = comp::matchday_entry_key(m.id);
                        if pid.is_none() {
                            reject(reply, ERR_NOPLAYER)
                        } else if group != comp::MATCHDAY_GROUP_A && group != comp::MATCHDAY_GROUP_B
                        {
                            reject(reply, envelope::ResultCode::Refused.as_str())
                        } else if now < m.start_date {
                            reject(reply, ERR_COMPE_BEFORE_ENTRYTIME)
                        } else if m.entry_limit_date <= now {
                            reject(reply, ERR_COMPE_AFTER_ENTRYTIME)
                        } else if self.matchday_entry(pid, m.id).is_none()
                            && m.entry_user_max
                                .is_some_and(|max| self.entrants(&key) as i64 >= max)
                        {
                            reject(reply, ERR_COMPE_FULL)
                        } else {
                            reply
                        }
                    }
                }
            }
            // READ (decoder `0x141c5ab70`): `final_result_info` is one record of
            // the pick-up match's score, its penalty score, whether a watch
            // recording exists and the end reason. No pick-up match is hosted,
            // so it says so: no score, no recording, and `NOMATCH`, the last
            // of the end-reason table `0x143802998` (the table is INFERRED to
            // be this field's; its converter was not tied to the offset).
            "CMD_GET_MATCHDAY_FINAL_RESULT_INFO" => {
                let mut info = KvMessage::new();
                info.set_num("score_group_a", 0)
                    .set_num("score_group_b", 0)
                    .set_num("score_pk_group_a", 0)
                    .set_num("score_pk_group_b", 0)
                    .set_text("is_exist_watch_match_data", NO)
                    .set_text("gameend_reason", "NOMATCH");
                let mut r = reply;
                r.set_record("final_result_info", info);
                r
            }
            // READ (decoder `0x141c1cdb0`): `participation_right` is a list of
            // competitions the player holds a right to (`need_match_num`,
            // `need_point`, `player_point`, `is_get`, and for a clan
            // competition the clan's name and owner). This server grants no
            // such right, so the list is empty.
            "CMD_GET_PESLEAGUE_COMPE_PARTICIPATION_RIGHT" => {
                let mut r = reply;
                r.set_list("participation_right", Vec::new());
                r
            }
            // Mode changes, leaving, and seams: `result` alone.
            c => {
                if let Some((name, why)) = SEAMS.iter().find(|(s, _)| *s == c) {
                    if seam_reported().lock().is_ok_and(|mut r| r.insert(name)) {
                        tracing::info!(title = %self.title, command = c, why, "a competition command that is not hosted");
                    }
                }
                reply
            }
        };
        Some(retain_read(self.title, command, reply))
    }

    /// Keep what a request changes, for the connection's own player.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        let schedule = self.schedule.current();
        let command = request.command()?;
        // The mode is followed for every request, including the ones this
        // handler does not otherwise claim.
        match command {
            "CMD_JOIN_COMPEV_MODE" => {
                self.set_playing(Some(Playing::Event(text(request, "compe_mode")?)))
            }
            "CMD_LEAVE_COMPEV_MODE"
            | "CMD_LEAVE_PESLEAGUE_COMPE_MODE"
            | "CMD_LEAVE_MATCHDAY_MODE" => self.set_playing(None),
            "CMD_JOIN_PESLEAGUE_COMPE_MODE" => self.set_playing(Some(Playing::League)),
            "CMD_JOIN_MATCHDAY_MODE" => self.set_playing(Some(Playing::Matchday)),
            _ => {}
        }
        if !self.claims(command) && command != "CMD_SEND_GAME_RESULT" {
            return None;
        }
        let pid = crate::pes2021_world::player_of(conn)?;
        let now = comp::now();
        let saves: Vec<(String, Fields)> = match command {
            "CMD_JOIN_COMPEV" => {
                let mode = text(request, "compe_mode")?;
                let id = request.num("compe_id")?;
                if self
                    .join_refusal(Some(pid), &mode, Some(id), false)
                    .is_some()
                {
                    return None;
                }
                let entry = player_settings::fields(&[
                    ("compe_id", id.to_string()),
                    (
                        "compe_cpu_level",
                        text(request, "compe_cpu_level").unwrap_or_default(),
                    ),
                ]);
                let mut saves = vec![(
                    comp::event_entry_key(player_settings::key_word(&mode)?),
                    entry,
                )];
                // A run that ended starts again; one in progress carries on.
                let run = self.run(Some(pid), id);
                if run.as_ref().is_none_or(|r| r.ended) {
                    saves.push((
                        comp::event_progress_key(id),
                        run.unwrap_or_default().restart().to_fields(),
                    ));
                }
                saves
            }
            "CMD_REENTRY_COMPEV" => {
                let id = request.num("compe_id")?;
                let e = schedule.event(id)?;
                if self
                    .join_refusal(Some(pid), &e.mode, Some(id), true)
                    .is_some()
                {
                    return None;
                }
                let run = self.run(Some(pid), id).unwrap_or_default().restart();
                vec![(comp::event_progress_key(id), run.to_fields())]
            }
            "CMD_LEAVE_COMPEV" => {
                let mode = text(request, "compe_mode")?;
                vec![(
                    comp::event_entry_key(player_settings::key_word(&mode)?),
                    player_settings::fields(&[("compe_id", "0".into())]),
                )]
            }
            "CMD_JOIN_PESLEAGUE_COMPE" => {
                let l = schedule.league(request.num("compe_id")?)?;
                if now < l.start_date || l.entry_limit_date <= now {
                    return None;
                }
                let key = comp::league_standing_key(l.id);
                let mut saves = vec![(
                    comp::LEAGUE_ENTRY_KEY.to_string(),
                    player_settings::fields(&[
                        ("compe_id", l.id.to_string()),
                        ("team_id", request.num("team_id").unwrap_or(0).to_string()),
                    ]),
                )];
                if self.store.get(pid, &key).is_none() {
                    if l.entry_user_max
                        .is_some_and(|max| self.entrants(&key) as i64 >= max)
                    {
                        return None;
                    }
                    let standing = Standing {
                        name: self.name(pid),
                        team_id: request.num("team_id").unwrap_or(0),
                        updated: now,
                        ..Standing::default()
                    };
                    saves.push((key, standing.to_fields()));
                }
                saves
            }
            "CMD_LEAVE_PESLEAGUE_COMPE" => {
                vec![(
                    comp::LEAGUE_ENTRY_KEY.to_string(),
                    player_settings::fields(&[("compe_id", "0".into())]),
                )]
            }
            "CMD_JOIN_MATCHDAY" => {
                let m = schedule.matchday(request.num("compe_id")?)?;
                let group = text(request, "entry_matchday_group")?;
                if (group != comp::MATCHDAY_GROUP_A && group != comp::MATCHDAY_GROUP_B)
                    || now < m.start_date
                    || m.entry_limit_date <= now
                {
                    return None;
                }
                let key = comp::matchday_entry_key(m.id);
                let held = self.store.get(pid, &key);
                if held.is_none()
                    && m.entry_user_max
                        .is_some_and(|max| self.entrants(&key) as i64 >= max)
                {
                    return None;
                }
                // A side once chosen is kept with its points; joining again
                // only changes the club.
                let mut standing = held.as_ref().map(Standing::from_fields).unwrap_or_default();
                standing.name = self.name(pid);
                standing.team_id = request.num("team_id").unwrap_or(standing.team_id);
                standing.updated = now;
                let group = held
                    .as_ref()
                    .and_then(|f| {
                        comp::text(f, "group")
                            .filter(|g| *g != comp::MATCHDAY_GROUP_NONE)
                            .map(str::to_string)
                    })
                    .unwrap_or(group);
                let mut fields = standing.to_fields();
                fields.push(("group".to_string(), group));
                let mut saves = vec![(key, fields)];
                // The join carries the side's special game plan, and the
                // client asks for it back with `CMD_GET_MATCHDAY_SP_GAMEPLAN`
                // straight after (observed); it is kept where
                // `CMD_SET_MATCHDAY_SP_GAMEPLAN` keeps it, under the same names.
                if let (Some(size), Some(data)) = (
                    request.num("sp_gameplan_data_size"),
                    text(request, "sp_gameplan_data"),
                ) {
                    let members = player_settings::numbers_of(request, "sp_member_list");
                    saves.push((
                        crate::pes2021_settings::sp_gameplan_key(m.id),
                        player_settings::fields(&[
                            ("gameplan_data_size", size.to_string()),
                            ("gameplan_data", data.to_string()),
                            ("sp_member_list", player_settings::join_numbers(&members)),
                        ]),
                    ));
                }
                saves
            }
            "CMD_SEND_GAME_RESULT" => self.credit(pid, request, now),
            _ => Vec::new(),
        };
        let mut commands = saves
            .into_iter()
            .filter(|(key, fields)| self.store.save(pid, key, fields.clone()))
            .map(|(key, fields)| Command::SaveProfileData { conn, key, fields });
        let first = commands.next()?;
        Some(commands.fold(first, |acc, next| {
            Command::Both(Box::new(acc), Box::new(next))
        }))
    }

    fn forget(&self, _conn: ConnId) {
        self.set_playing(None);
    }
}

impl Pes2021Competitions {
    fn set_playing(&self, playing: Option<Playing>) {
        if let Ok(mut p) = self.playing.lock() {
            *p = playing;
        }
    }

    fn credit_event(
        &self,
        pid: i64,
        mode: &str,
        outcome: MatchOutcome,
        now: i64,
    ) -> Vec<(String, Fields)> {
        let schedule = self.schedule.current();
        let Some((id, _)) = self.event_entry(Some(pid), mode) else {
            return Vec::new();
        };
        let (Some(e), Some(mut run)) = (schedule.event(id), self.run(Some(pid), id)) else {
            return Vec::new();
        };
        if !(e.start <= now && now < e.end) || run.ended {
            return Vec::new();
        }
        run.apply(e, outcome);
        vec![(comp::event_progress_key(id), run.to_fields())]
    }

    /// A vs COM match's result (`CMD_SET_MYCLUB_VSCOM_GAMERESULT`) for the
    /// `COM` event this connection is playing, if any: the records it
    /// changes. The myClub economy knows the side the player took
    /// (`CMD_GET_MYCLUB_VSCOM_OPPONENT`) and so the outcome; an event run
    /// counts points only (`Run::apply`), so the outcome is enough. That a
    /// `COM` event's matches report through that command is INFERRED
    /// (`docs/pes-online-events-and-myclub.md`).
    pub fn credit_com(&self, pid: i64, outcome: MatchOutcome, now: i64) -> Vec<(String, Fields)> {
        match self.playing.lock().ok().and_then(|p| p.clone()) {
            Some(Playing::Event(mode)) if mode == "COM" => {
                self.credit_event(pid, &mode, outcome, now)
            }
            _ => Vec::new(),
        }
    }

    /// The records a reported result changes, for the competition the
    /// connection is playing.
    fn credit(&self, pid: i64, request: &KvMessage, now: i64) -> Vec<(String, Fields)> {
        let schedule = self.schedule.current();
        let Some(outcome) = reported_outcome(request) else {
            return Vec::new();
        };
        let playing = self.playing.lock().ok().and_then(|p| p.clone());
        match playing {
            Some(Playing::Event(mode)) => {
                let mut saves = self.credit_event(pid, &mode, outcome, now);
                if mode == "EVENT" && !saves.is_empty() {
                    saves.extend(self.rate_event(pid, outcome, now));
                }
                saves
            }
            Some(Playing::League) => {
                let Some((id, _)) = self.league_entry(Some(pid)) else {
                    return Vec::new();
                };
                let Some(l) = schedule.league(id) else {
                    return Vec::new();
                };
                if !(l.start_date <= now && now < l.match_end_date.max(l.end_date)) {
                    return Vec::new();
                }
                let key = comp::league_standing_key(id);
                let Some(held) = self.store.get(pid, &key) else {
                    return Vec::new();
                };
                let mut standing = Standing::from_fields(&held);
                standing.apply(outcome, now);
                vec![(key, standing.to_fields())]
            }
            Some(Playing::Matchday) => {
                // The Matchday whose group stage is running and that the
                // player is entered in.
                let Some(m) = schedule.matchdays.iter().find(|m| {
                    m.start_date <= now
                        && now < m.end_group_match_date
                        && self.matchday_entry(Some(pid), m.id).is_some()
                }) else {
                    return Vec::new();
                };
                let key = comp::matchday_entry_key(m.id);
                let Some(held) = self.store.get(pid, &key) else {
                    return Vec::new();
                };
                let mut standing = Standing::from_fields(&held);
                standing.apply(outcome, now);
                let mut fields = standing.to_fields();
                fields.push((
                    "group".to_string(),
                    comp::text(&held, "group").unwrap_or_default().to_string(),
                ));
                vec![(key, fields)]
            }
            None => Vec::new(),
        }
    }
}

/// Two handlers where the first's side effects happen as well as the
/// second's, not instead of them.
///
/// A [`crate::service::Chain`] gives a request to the first handler that
/// claims its side effect. Competitions need a request the World link already
/// claims (`CMD_SEND_GAME_RESULT`, its match record) to also update a standing,
/// so this composes the two: the second's command, then the first's, as one
/// `Command::Both`. Everything else is the chain's first-wins rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alongside<A, B> {
    pub first: A,
    pub second: B,
}

impl<A: ContextHandler, B: ContextHandler> Alongside<A, B> {
    pub fn new(first: A, second: B) -> Self {
        Self { first, second }
    }
}

impl<A: ContextHandler, B: ContextHandler> ContextHandler for Alongside<A, B> {
    fn context(&self) -> Context {
        self.second.context()
    }

    fn serves(&self, context: Context) -> bool {
        self.first.serves(context) || self.second.serves(context)
    }

    fn commands(&self) -> &'static [&'static str] {
        self.second.commands()
    }

    fn all_commands(&self) -> Vec<&'static str> {
        let mut out = self.first.all_commands();
        for c in self.second.all_commands() {
            if !out.contains(&c) {
                out.push(c);
            }
        }
        out
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        self.first
            .fidelity(command)
            .or_else(|| self.second.fidelity(command))
    }

    fn settled(&self) -> Vec<&'static str> {
        let mut out = self.first.settled();
        out.extend(self.second.settled());
        out
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        self.first
            .answer(request)
            .or_else(|| self.second.answer(request))
    }

    fn follow_up(&self, request: &KvMessage, reply: &KvMessage) -> Vec<KvMessage> {
        let first = self.first.follow_up(request, reply);
        if first.is_empty() {
            self.second.follow_up(request, reply)
        } else {
            first
        }
    }

    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        self.first
            .world_command(conn, request)
            .or_else(|| self.second.world_command(conn, request))
    }

    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        let theirs = self.second.world_side_effect(conn, request);
        let mine = self.first.world_side_effect(conn, request);
        match (theirs, mine) {
            (Some(a), Some(b)) => Some(Command::Both(Box::new(a), Box::new(b))),
            (a, b) => a.or(b),
        }
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        let first = self.first.render_world(message);
        if first.is_empty() {
            self.second.render_world(message)
        } else {
            first
        }
    }

    fn render_world_for(&self, conn: ConnId, message: &Message) -> Vec<KvMessage> {
        let first = self.first.render_world_for(conn, message);
        if first.is_empty() {
            self.second.render_world_for(conn, message)
        } else {
            first
        }
    }

    fn renders_per_connection(&self) -> bool {
        self.first.renders_per_connection() || self.second.renders_per_connection()
    }

    fn routes_to_world(&self) -> bool {
        self.first.routes_to_world() || self.second.routes_to_world()
    }

    fn forget(&self, conn: ConnId) {
        self.first.forget(conn);
        self.second.forget(conn);
    }

    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        match self.first.correlation(parked, message) {
            pes_runtime::parked::UNCORRELATED => self.second.correlation(parked, message),
            c => c,
        }
    }
}

#[cfg(test)]
mod what_s_on {
    use super::*;
    use crate::pes2013_compe::{configure, Offer};

    fn categories(title: Title, is_myclub: &str) -> Vec<String> {
        let events =
            Pes2021Competitions::new(title, SharedSchedule::default(), PlayerSettings::default());
        let mut request = KvMessage::new();
        request.set_text("is_myclub", is_myclub);
        events
            .category_list(&request, KvMessage::new())
            .list("event_category_list")
            .unwrap_or_default()
            .iter()
            .filter_map(|r| r.text("event_category").map(str::to_owned))
            .collect()
    }

    #[test]
    fn the_configured_cups_are_the_compe_category_of_pes2018_and_pes2019() {
        configure(vec![Offer {
            compe: 101,
            name: "Test Cup",
            capacity: 2,
            window: Some((0, i64::MAX / 2)),
        }]);
        for title in [Title::Pes2018, Title::Pes2019] {
            assert_eq!(categories(title, "NO"), ["COMPE"], "{title:?}");
            assert!(categories(title, "YES").is_empty(), "{title:?}");
        }
        assert!(categories(Title::Pes2021, "NO").is_empty());
        configure(Vec::new());
        assert!(categories(Title::Pes2019, "NO").is_empty());
    }

    #[test]
    fn pes2018_and_pes2019_events_carry_an_unlimited_match_count() {
        let event = comp::Event::default();
        for title in [Title::Pes2018, Title::Pes2019] {
            let m = event_record(title, &event, 0, false, false);
            assert_eq!(m.num("add_limit_match_num_max"), Some(999_999), "{title:?}");
            assert_eq!(m.num("add_limit_rating_max"), Some(999_999), "{title:?}");
            assert_eq!(m.num("add_limit_rating_min"), Some(0), "{title:?}");
        }
        let m = event_record(Title::Pes2020, &event, 0, false, false);
        assert_eq!(m.num("add_limit_match_num_max"), None);
        let limited = comp::Event {
            add_limit_match_num_max: Some(5),
            ..comp::Event::default()
        };
        let m = event_record(Title::Pes2019, &limited, 0, false, false);
        assert_eq!(m.num("add_limit_match_num_max"), Some(5));
    }

    #[test]
    fn menu_flags_follow_the_open_events_of_the_schedule() {
        let now = comp::now();
        let schedule = SharedSchedule::new(comp::Schedule {
            events: vec![comp::Event {
                id: 1,
                mode: "EVENT".into(),
                start: now - 10,
                end: now + 10,
                ..comp::Event::default()
            }],
            ..comp::Schedule::default()
        });
        // The served menu reads a process-wide schedule that other tests
        // replace in parallel, so the flags are checked on this one directly.
        let current = schedule.current();
        let m = menu_flags_for(Some(&current), now);
        assert_eq!(m.text("exist_online_challenge"), Some("YES"));
        assert_eq!(m.text("exist_compe"), Some("NO"));
        assert_eq!(
            menu_flags_for(Some(&current), now + 100).text("exist_online_challenge"),
            Some("NO")
        );
    }
}
