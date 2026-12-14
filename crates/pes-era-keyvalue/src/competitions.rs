//! Competitions an operator schedules for PES 2017 and PES 2021: events
//! (`COMPEV`), eFootball League competitions (`PESLEAGUE`) and Matchdays, and
//! what each player has done in them.
//!
//! Konami ran these from its own calendar. Nothing about a particular event is
//! a fact about the game, so every one of them comes from the deployment's
//! configuration (`[[events]]`, `[[efootball_league]]` and `[[matchday]]` in
//! `revoserver.toml`) and this module only holds the shape. What the client
//! needs from it, and where each reply field comes from, is in
//! `docs/pes-online-events-and-myclub.md`.
//!
//! # What is kept per player
//!
//! Entries and standings are player records in [`PlayerSettings`], saved
//! through the World as `Command::SaveProfileData` and read back at start-up,
//! the way game plans and quick-match filters are (`crate::player_settings`).
//! A table is every player's record under one competition's key, sorted,
//! kept to the players of the asking title ([`PlayerSettings::every_in`]): the
//! PES 2017 to PES 2021 titles share these keys because they number their
//! players the same way, but a player's pid differs per title, so one title's
//! table never lists another's. The keys are **chosen** and start with
//! `pes2021.`.
//!
//! # Enumerations
//!
//! A competition's kind, entry type, difficulty and so on are strings the
//! client converts back into an index against a table in its own binary, and a
//! spelling missing from the table becomes the table's default. So a schedule
//! is checked against the spellings below when it is loaded
//! ([`Schedule::check`]), and a typo stops the server instead of showing a
//! player the wrong competition. The tables are read from PES 2021
//! (`corpus/pes2021/reference/enum-tables.txt`); which reply field each one
//! serves is read from the converter that compares them
//! (`corpus/pes2021/reference/enum-converters.txt`), and each constant says
//! whether that link is OBSERVED or INFERRED. PES 2017's binary contains the
//! same spellings; that it uses them for the same fields is INFERRED.

use std::sync::{Arc, RwLock};

use crate::player_settings::{Fields, PlayerSettings};

/// `compe_kind`: OBSERVED, table `0x1438020c0`, compared by the event list and
/// event info converters (`0x1410c9730`, `0x1410cb780`) at the member the
/// decoder stores `compe_kind` in.
pub const COMPE_KINDS: &[&str] = &["ONEMATCH", "KO", "LEAGUE", "COMEVENT", "EXHIBITION"];
/// `entry_type`: OBSERVED, table `0x143800dd0`, same converters.
pub const ENTRY_TYPES: &[&str] = &[
    "NOTYPE",
    "NATIONAL",
    "CLUB",
    "TEAMSPIRIT",
    "TEAMSTRENGTH",
    "COACH",
];
/// `difficulty`: OBSERVED, table `0x1438020e8`, same converters.
pub const DIFFICULTIES: &[&str] = &[
    "COMPE_DIFFICULTY_NONE",
    "COMPE_DIFFICULTY_1",
    "COMPE_DIFFICULTY_2",
    "COMPE_DIFFICULTY_3",
    "COMPE_DIFFICULTY_4",
    "COMPE_DIFFICULTY_5",
];
/// `compe_mode`, which every event request carries: INFERRED. Table
/// `0x143801520` is the only one the event list's request converter
/// (`0x1410cb650`) uses besides the list kinds, and its two names match the
/// two kinds of event the menus offer (against players, against the computer).
pub const EVENT_MODES: &[&str] = &["EVENT", "COM"];
/// `compe_cpu_level`: INFERRED. Table `0x143801ce8` is the client's computer
/// difficulty, used by a dozen converters; the event converters were not seen
/// comparing this member, so the link is by name.
pub const CPU_LEVELS: &[&str] = &[
    "VERYEASY", "EASY", "NORMAL", "HARD", "VERYHARD", "HARDEST", "LEGEND",
];
/// `compe_list_kind`: OBSERVED, table `0x1438010c0`, the event list request's
/// converter (`0x1410cb650`). The client sends one and reads it back.
pub const LIST_KINDS: &[&str] = &["NOW_PLAY", "NOW_WATCH", "OLD_ALL", "OLD_MY", "SCHEDULE"];
/// An event's `status`: INFERRED. Table `0x143800e50` and the next one are
/// the only two a single converter (`0x1410d45c0`) compares, and the event
/// main menu's reply has exactly two enumerated fields besides `cpu_level`;
/// which table is which rests on the names.
pub const EVENT_IN_PROGRESS: &str = "PROGRESS";
pub const EVENT_ENDED: &str = "END";
/// An event's `compe_result`: INFERRED, table `0x1438013c0`, as above.
pub const RESULT_NONE: &str = "NORESULT";
pub const RESULT_CLEARED: &str = "FINISHWIN";
pub const RESULT_FAILED: &str = "FINISHLOSE";
/// An eFootball League competition's `match_type`: OBSERVED, table
/// `0x143801df0`, compared by the competition list converter (`0x1410a8730`)
/// at the member the decoder stores `match_type` in.
pub const LEAGUE_MATCH_TYPES: &[&str] = &[
    "PES_LEAGUE_MATCH_1VS1",
    "PES_LEAGUE_MATCH_1VS1_RANDOM",
    "PES_LEAGUE_MATCH_3VS3",
    "PES_LEAGUE_MATCH_1VS1_LOBBY",
];
/// A Matchday's `match_type`: INFERRED. Table `0x1438016a8` is compared by
/// the converter (`0x1410605f0`) that also compares the next three tables, a
/// Matchday overview's enumerations, but its member offsets were not tied to
/// the decoder's, so which field is which rests on the names.
pub const MATCHDAY_MATCH_TYPES: &[&str] = &["SINGLE_MATCH", "COOP_MATCH"];
/// A Matchday's `squad_type`: INFERRED, table `0x143801a70`, as above.
pub const MATCHDAY_SQUAD_TYPES: &[&str] = &["MATCHDAY_SQUAD_SPECIAL", "MATCHDAY_SQUAD_MYCLUB"];
/// A Matchday's `group_type`: INFERRED from the names, table `0x1438008f8`,
/// converter `0x14105e920`.
pub const MATCHDAY_GROUP_TYPES: &[&str] = &[
    "MATCHDAY_GROUP_TYPE_TEAM",
    "MATCHDAY_GROUP_TYPE_LEAGUE",
    "MATCHDAY_GROUP_TYPE_NATIONAL",
    "MATCHDAY_GROUP_TYPE_OTHER",
];
/// A Matchday's `rating_rank`: INFERRED, table `0x143802260`, the converter
/// of `match_type` above.
pub const MATCHDAY_RATING_RANKS: &[&str] = &[
    "MATCHDAY_RATING_RANK_NONE",
    "MATCHDAY_RATING_RANK_ACADEMY",
    "MATCHDAY_RATING_RANK_PRO",
    "MATCHDAY_RATING_RANK_ELITE",
];
/// A Matchday side, as `entry_matchday_group` and `joined_matchday_group`
/// carry it: INFERRED from the names, table `0x143801060`, compared by
/// `0x14105ffd0` and `0x14108d690`.
pub const MATCHDAY_GROUP_NONE: &str = "MATCHDAY_GROUP_NONE";
pub const MATCHDAY_GROUP_A: &str = "MATCHDAY_GROUP_A";
pub const MATCHDAY_GROUP_B: &str = "MATCHDAY_GROUP_B";
/// `matchday_progress`: INFERRED from the names, table `0x143801ae8`,
/// converter `0x14105e7f0`.
/// Only the two a hosted group stage reaches are used; see the Matchday notes
/// in `crate::pes2021_events`.
pub const MATCHDAY_PROGRESS_GROUP_MATCH: &str = "MATCHDAY_PROGRESS_GROUP_MATCH";
pub const MATCHDAY_PROGRESS_RESULT: &str = "MATCHDAY_PROGRESS_RESULT";
/// `event_category`: INFERRED from the names. Table `0x143802938` (one
/// converter, `0x141062830`) names exactly the four kinds of competition the
/// category list counts; the converter was not traced to the list.
pub const CATEGORY_EVENT: &str = "MYCLUB_EVENT_COMPE";
pub const CATEGORY_VSCOM: &str = "MYCLUB_VSCOM_COMPE";
pub const CATEGORY_LEAGUE: &str = "MYCLUB_PESLEAGUE";
pub const CATEGORY_MATCHDAY: &str = "MYCLUB_MATCHDAY";
/// The category of the online cups of `[[competitions]]`, the one What's On
/// lists in PES 2018 and PES 2019.
pub const CATEGORY_CUP: &str = "COMPE";

/// One event (`COMPEV`). Every optional number is sent only when set, so the
/// client keeps its own default for what the operator did not say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Event {
    pub id: i64,
    /// One of [`EVENT_MODES`].
    pub mode: String,
    /// One of [`COMPE_KINDS`].
    pub kind: String,
    pub name: String,
    /// Seconds since the Unix epoch. That the client's `compe_start_time` and
    /// `compe_end_time` are in these units is INFERRED from their names and
    /// from the clan lists' `date`; no capture shows one.
    pub start: i64,
    pub end: i64,
    /// One of [`ENTRY_TYPES`].
    pub entry_type: String,
    pub entry_national_id: Option<i64>,
    pub entry_team_id: Option<i64>,
    pub entry_player_num: Option<i64>,
    pub entry_teamspirit_min: Option<i64>,
    pub entry_teamspirit_max: Option<i64>,
    pub entry_teamstrength_min: Option<i64>,
    pub entry_teamstrength_max: Option<i64>,
    pub entry_coach_id: Option<i64>,
    /// One of [`CPU_LEVELS`], for an event against the computer.
    pub cpu_level: Option<String>,
    /// One of [`DIFFICULTIES`].
    pub difficulty: Option<String>,
    pub add_limit_vscom_win_rate: Option<i64>,
    pub add_limit_rating_min: Option<i64>,
    pub add_limit_rating_max: Option<i64>,
    pub add_limit_match_num_min: Option<i64>,
    pub add_limit_match_num_max: Option<i64>,
    pub squad_bonus: bool,
    pub coop: bool,
    pub locked: bool,
    /// Matches a run of the event lasts. Zero means a run never ends.
    pub clear_match_num: i64,
    /// League points a run needs to count as cleared.
    pub clear_win_point: i64,
    pub ball_id: Option<i64>,
    /// An event that has to be cleared before this one opens.
    pub precondition: Option<i64>,
    /// When a search for an opponent is allowed, inside `start..end`. Empty
    /// means any time in that span. See [`Window`].
    pub windows: Vec<Window>,
    /// Players allowed to enter. Empty is open to everyone.
    pub invite: Vec<i64>,
}

const MINUTES_PER_DAY: i64 = 24 * 60;
const MINUTES_PER_WEEK: i64 = 7 * MINUTES_PER_DAY;

/// A repeating matchmaking window: it opens at `start_minute` (UTC, minutes
/// after midnight) on each day set in `days` and stays open for `minutes`.
/// CHOSEN: the client's event records carry only an overall start and end, so
/// nothing establishes how Konami limited matchmaking inside an event; this
/// format is the server's own. A window may run past midnight, and past
/// Sunday into Monday.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// Bit 0 is Monday, bit 6 Sunday.
    pub days: u8,
    pub start_minute: u32,
    pub minutes: u32,
}

/// Monday to Friday, Saturday and Sunday, every day.
pub const DAYS_ALL: u8 = 0b111_1111;
pub const DAYS_WEEKEND: u8 = 0b110_0000;

impl Window {
    /// Minutes since Monday 00:00 UTC of the week `at` falls in. The epoch
    /// was a Thursday.
    fn week_minute(at: i64) -> i64 {
        let minutes = at.div_euclid(60);
        (minutes + 3 * MINUTES_PER_DAY).rem_euclid(MINUTES_PER_WEEK)
    }

    /// Whether `at` (Unix seconds) is inside the window.
    pub fn contains(&self, at: i64) -> bool {
        let now = Self::week_minute(at);
        (0..7).filter(|d| self.days & (1 << d) != 0).any(|d| {
            let open = d * MINUTES_PER_DAY + i64::from(self.start_minute);
            (now - open).rem_euclid(MINUTES_PER_WEEK) < i64::from(self.minutes)
        })
    }

    /// The first moment at or after `at` this window opens, or `at` itself
    /// when it is open.
    pub fn next_open(&self, at: i64) -> i64 {
        if self.contains(at) {
            return at;
        }
        let now = Self::week_minute(at);
        let wait = (0..7)
            .filter(|d| self.days & (1 << d) != 0)
            .map(|d| {
                let open = d * MINUTES_PER_DAY + i64::from(self.start_minute);
                (open - now).rem_euclid(MINUTES_PER_WEEK)
            })
            .min()
            .unwrap_or(0);
        // Whole minutes ahead of the minute `at` is in.
        at - at.rem_euclid(60) + wait * 60
    }
}

/// Why a search is refused, and so which of the client's results answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    /// Before the event starts, or between two windows.
    Before,
    /// The event is over.
    After,
}

impl Closed {
    /// `ERR_COMMAND_BLOCKED` for both, which is the client's own row for
    /// `CMD_START_MATCHING` that reads "This feature is currently unavailable.
    /// Please refer to Online Information" (READ,
    /// `corpus/pes2021/reference/error-dialogs.txt`). The names that say this
    /// exactly, `ERR_COMPE_BEFORE_MATCHTIME` and `ERR_COMPE_AFTER_MATCHTIME`,
    /// have no row for any command, so they would show the generic failure
    /// dialog. Using the blocked result for an event search is CHOSEN.
    pub fn result(self) -> &'static str {
        "ERR_COMMAND_BLOCKED"
    }
}

impl Event {
    /// Whether a search for an opponent is allowed at `at`.
    pub fn may_search(&self, at: i64) -> Result<(), Closed> {
        if at < self.start {
            return Err(Closed::Before);
        }
        if self.end <= at {
            return Err(Closed::After);
        }
        if self.windows.is_empty() || self.windows.iter().any(|w| w.contains(at)) {
            return Ok(());
        }
        Err(Closed::Before)
    }

    /// Where matchmaking stands at `at`: the moment the open stretch ends, or
    /// the next opening. `None` when the event is over or no window opens
    /// before it ends.
    pub fn matchmaking(&self, at: i64) -> Option<Matchmaking> {
        if self.end <= at {
            return None;
        }
        let from = at.max(self.start);
        if self.windows.is_empty() {
            return Some(if at < self.start {
                Matchmaking::Opens(self.start)
            } else {
                Matchmaking::Open
            });
        }
        let opens = self.windows.iter().map(|w| w.next_open(from)).min()?;
        if opens >= self.end {
            return None;
        }
        Some(if opens == from && self.may_search(from).is_ok() {
            Matchmaking::Open
        } else {
            Matchmaking::Opens(opens)
        })
    }

    /// Whether `pid` may enter.
    pub fn admits(&self, pid: i64) -> bool {
        self.invite.is_empty() || self.invite.contains(&pid)
    }
}

/// See [`Event::matchmaking`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matchmaking {
    Open,
    Opens(i64),
}

/// One eFootball League competition (`PESLEAGUE`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct League {
    pub id: i64,
    pub name: String,
    /// One of [`LEAGUE_MATCH_TYPES`].
    pub match_type: String,
    /// Played with myClub squads rather than clubs of the game's own.
    pub myclub: bool,
    /// Seconds since the Unix epoch, as for [`Event::start`].
    pub start_date: i64,
    pub end_date: i64,
    pub entry_limit_date: i64,
    pub match_end_date: i64,
    pub entry_user_max: Option<i64>,
    /// Shown by the overview screen; plain text.
    pub overview: String,
    /// Shown by the reward screen; plain text. Rewards themselves are not
    /// given, see the seams in `crate::pes2021_events`.
    pub reward_info: String,
    /// The clubs a player may enter with. Empty leaves the choice open.
    pub team_ids: Vec<i64>,
    /// Matches a player plays for the competition to count them.
    pub regulation_match_num: Option<i64>,
    /// The matching windows the one-on-one main menu shows.
    pub matching_first_date: Option<i64>,
    pub matching_time: Option<i64>,
    pub matching_interval: Option<i64>,
    pub ball_id: Option<i64>,
    /// Where the entry dialog's Terms of Use link goes. Unset, the client
    /// opens `http://error/` (observed); the player can still accept.
    pub eula_url: Option<String>,
}

/// One side of a Matchday.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchdayGroup {
    pub name: String,
    pub description: String,
    pub team_ids: Vec<i64>,
}

/// One Matchday. The group stage is hosted; the pick-up final is not (see
/// `crate::pes2021_events`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matchday {
    pub id: i64,
    pub name: String,
    /// One of [`MATCHDAY_MATCH_TYPES`].
    pub match_type: String,
    /// One of [`MATCHDAY_SQUAD_TYPES`].
    pub squad_type: String,
    /// One of [`MATCHDAY_GROUP_TYPES`].
    pub group_type: String,
    /// One of [`MATCHDAY_RATING_RANKS`].
    pub rating_rank: String,
    /// Seconds since the Unix epoch.
    pub start_date: i64,
    pub entry_limit_date: i64,
    pub end_group_match_date: i64,
    pub pickup_member_date: i64,
    pub end_date: i64,
    pub entry_user_max: Option<i64>,
    pub group_a: MatchdayGroup,
    pub group_b: MatchdayGroup,
    pub ball_id: Option<i64>,
}

/// Every competition a deployment runs. Shared by every connection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Schedule {
    pub events: Vec<Event>,
    pub leagues: Vec<League>,
    pub matchdays: Vec<Matchday>,
}

/// A schedule shared between the connections of one deployment, replaceable
/// while the server runs. A reader takes [`SharedSchedule::current`] once per
/// request and works on that snapshot, so a replacement never changes a
/// request half way.
#[derive(Debug, Clone, Default)]
pub struct SharedSchedule(Arc<RwLock<Arc<Schedule>>>);

impl SharedSchedule {
    pub fn new(schedule: Schedule) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(schedule))))
    }

    /// Make `schedule` what every later request reads.
    pub fn replace(&self, schedule: Schedule) {
        let mut slot = self.0.write().unwrap_or_else(|e| e.into_inner());
        *slot = Arc::new(schedule);
    }

    pub fn current(&self) -> Arc<Schedule> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl PartialEq for SharedSchedule {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.current() == other.current()
    }
}

impl Eq for SharedSchedule {}

fn one_of(what: &str, id: i64, value: &str, allowed: &[&str]) -> Result<(), String> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(format!(
            "{what} {id}: {value:?} is not one of the client's spellings: {}",
            allowed.join(", ")
        ))
    }
}

impl Schedule {
    /// Refuse a schedule the client could not read as intended: an
    /// enumeration it does not know, a competition id used twice within its
    /// kind, a window that ends before it starts.
    pub fn check(&self) -> Result<(), String> {
        let mut ids = std::collections::BTreeSet::new();
        for e in &self.events {
            if !ids.insert(e.id) {
                return Err(format!("event {} is defined twice", e.id));
            }
            one_of("event", e.id, &e.mode, EVENT_MODES)?;
            one_of("event", e.id, &e.kind, COMPE_KINDS)?;
            one_of("event", e.id, &e.entry_type, ENTRY_TYPES)?;
            if let Some(level) = &e.cpu_level {
                one_of("event", e.id, level, CPU_LEVELS)?;
            }
            if let Some(d) = &e.difficulty {
                one_of("event", e.id, d, DIFFICULTIES)?;
            }
            if e.end <= e.start {
                return Err(format!("event {} ends before it starts", e.id));
            }
            for w in &e.windows {
                if w.days == 0
                    || w.days > DAYS_ALL
                    || w.start_minute >= 1440
                    || w.minutes == 0
                    || i64::from(w.minutes) > MINUTES_PER_WEEK
                {
                    return Err(format!(
                        "event {}: a matchmaking window needs at least one day, a start inside the day and a length of 1 minute to a week",
                        e.id
                    ));
                }
            }
        }
        ids.clear();
        for l in &self.leagues {
            if !ids.insert(l.id) {
                return Err(format!(
                    "eFootball League competition {} is defined twice",
                    l.id
                ));
            }
            one_of(
                "eFootball League competition",
                l.id,
                &l.match_type,
                LEAGUE_MATCH_TYPES,
            )?;
            if l.end_date <= l.start_date {
                return Err(format!(
                    "eFootball League competition {} ends before it starts",
                    l.id
                ));
            }
        }
        ids.clear();
        for m in &self.matchdays {
            if !ids.insert(m.id) {
                return Err(format!("matchday {} is defined twice", m.id));
            }
            one_of("matchday", m.id, &m.match_type, MATCHDAY_MATCH_TYPES)?;
            one_of("matchday", m.id, &m.squad_type, MATCHDAY_SQUAD_TYPES)?;
            one_of("matchday", m.id, &m.group_type, MATCHDAY_GROUP_TYPES)?;
            one_of("matchday", m.id, &m.rating_rank, MATCHDAY_RATING_RANKS)?;
            let order = [
                m.start_date,
                m.entry_limit_date,
                m.end_group_match_date,
                m.end_date,
            ];
            if order.windows(2).any(|w| w[1] < w[0]) {
                return Err(format!(
                    "matchday {}: start, entry limit, end of group matches and end must be in that order",
                    m.id
                ));
            }
        }
        Ok(())
    }

    pub fn event(&self, id: i64) -> Option<&Event> {
        self.events.iter().find(|e| e.id == id)
    }

    pub fn league(&self, id: i64) -> Option<&League> {
        self.leagues.iter().find(|l| l.id == id)
    }

    pub fn matchday(&self, id: i64) -> Option<&Matchday> {
        self.matchdays.iter().find(|m| m.id == id)
    }
}

/// Seconds since the Unix epoch. The World has no clock, so competitions ask
/// here.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

// --- Player records --------------------------------------------------------

/// Which event a player is running in a mode (`EVENT` or `COM`): `compe_id`
/// and `compe_cpu_level`. A player leaving keeps the record with id 0, since
/// [`PlayerSettings`] has no removal and a stored 0 reads as "none".
pub fn event_entry_key(mode: &str) -> String {
    format!("pes2021.compev.entry.{mode}")
}

/// A player's rating in one event, kept apart from the World's ratings so an
/// event's board starts level for everyone entered.
pub fn event_rating_key(event: i64) -> String {
    format!("pes2021.compev.rating.{event}")
}

/// A player's run of one event.
pub fn event_progress_key(event: i64) -> String {
    format!("pes2021.compev.progress.{event}")
}

/// The eFootball League competition a player is entered in.
pub const LEAGUE_ENTRY_KEY: &str = "pes2021.pesleague.entry";

/// A player's standing in one eFootball League competition.
pub fn league_standing_key(league: i64) -> String {
    format!("pes2021.pesleague.standing.{league}")
}

/// A player's side and points in one Matchday.
pub fn matchday_entry_key(matchday: i64) -> String {
    format!("pes2021.matchday.{matchday}")
}

/// A field of a stored record, as a number.
pub fn num(fields: &Fields, name: &str) -> Option<i64> {
    fields
        .iter()
        .find(|(k, _)| k == name)
        .and_then(|(_, v)| v.parse().ok())
}

/// A field of a stored record, as text.
pub fn text<'a>(fields: &'a Fields, name: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// How one match went for the player reporting it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchOutcome {
    pub scored: i64,
    pub conceded: i64,
}

impl MatchOutcome {
    /// League points for it: three a win, one a draw. CHOSEN, the same rule the
    /// World's own ranking uses (`pes_world::records::PlayerStats::points`).
    pub fn points(self) -> i64 {
        match self.scored.cmp(&self.conceded) {
            std::cmp::Ordering::Greater => 3,
            std::cmp::Ordering::Equal => 1,
            std::cmp::Ordering::Less => 0,
        }
    }
}

/// A player's record in a league-style table: an eFootball League standing,
/// or a Matchday entry's points.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Standing {
    pub name: String,
    pub team_id: i64,
    pub points: i64,
    pub won: i64,
    pub drawn: i64,
    pub lost: i64,
    pub scored: i64,
    pub conceded: i64,
    /// Wins in a row up to the last match.
    pub streak: i64,
    /// When the standing last changed.
    pub updated: i64,
}

impl Standing {
    pub fn played(&self) -> i64 {
        self.won + self.drawn + self.lost
    }

    pub fn apply(&mut self, outcome: MatchOutcome, at: i64) {
        match outcome.points() {
            3 => {
                self.won += 1;
                self.streak += 1;
            }
            1 => {
                self.drawn += 1;
                self.streak = 0;
            }
            _ => {
                self.lost += 1;
                self.streak = 0;
            }
        }
        self.points += outcome.points();
        self.scored += outcome.scored;
        self.conceded += outcome.conceded;
        self.updated = at;
    }

    pub fn to_fields(&self) -> Fields {
        let mut out = vec![("name".to_string(), self.name.clone())];
        for (k, v) in [
            ("team_id", self.team_id),
            ("points", self.points),
            ("won", self.won),
            ("drawn", self.drawn),
            ("lost", self.lost),
            ("scored", self.scored),
            ("conceded", self.conceded),
            ("streak", self.streak),
            ("updated", self.updated),
        ] {
            out.push((k.to_string(), v.to_string()));
        }
        out
    }

    pub fn from_fields(fields: &Fields) -> Self {
        let n = |k: &str| num(fields, k).unwrap_or(0);
        Self {
            name: text(fields, "name").unwrap_or_default().to_string(),
            team_id: n("team_id"),
            points: n("points"),
            won: n("won"),
            drawn: n("drawn"),
            lost: n("lost"),
            scored: n("scored"),
            conceded: n("conceded"),
            streak: n("streak"),
            updated: n("updated"),
        }
    }
}

/// Every player under `key`, best first: points, then goal difference, then
/// goals scored, then fewer matches, then the lower id so equal records always
/// list the same way. CHOSEN: nothing establishes Konami's tie-break. Only the
/// players of `title` (`Title::as_str`) are listed.
pub fn table(store: &PlayerSettings, key: &str, title: &str) -> Vec<(i64, Standing, Fields)> {
    let mut rows: Vec<(i64, Standing, Fields)> = store
        .every_in(key, title)
        .into_iter()
        .map(|(pid, f)| (pid, Standing::from_fields(&f), f))
        .collect();
    rows.sort_by(|(pa, a, _), (pb, b, _)| {
        b.points
            .cmp(&a.points)
            .then((b.scored - b.conceded).cmp(&(a.scored - a.conceded)))
            .then(b.scored.cmp(&a.scored))
            .then(a.played().cmp(&b.played()))
            .then(pa.cmp(pb))
    });
    rows
}

/// A player's rating in one event: the World's Elo ([`pes_world::standings::elo`],
/// K 32, from 500), run per event so each board starts level. CHOSEN; no
/// client reads it, so it is served on the web page only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRating {
    pub name: String,
    pub rating: u32,
    pub won: i64,
    pub drawn: i64,
    pub lost: i64,
    pub updated: i64,
}

impl Default for EventRating {
    fn default() -> Self {
        Self {
            name: String::new(),
            rating: pes_world::standings::START_RATING,
            won: 0,
            drawn: 0,
            lost: 0,
            updated: 0,
        }
    }
}

impl EventRating {
    pub fn played(&self) -> i64 {
        self.won + self.drawn + self.lost
    }

    /// Apply one match against an opponent rated `theirs`.
    pub fn apply(&mut self, outcome: MatchOutcome, theirs: u32, at: i64) {
        use pes_world::standings::Finish;
        let finish = match outcome.scored.cmp(&outcome.conceded) {
            std::cmp::Ordering::Greater => {
                self.won += 1;
                Finish::Win
            }
            std::cmp::Ordering::Equal => {
                self.drawn += 1;
                Finish::Draw
            }
            std::cmp::Ordering::Less => {
                self.lost += 1;
                Finish::Loss
            }
        };
        self.rating = pes_world::standings::elo(self.rating, theirs, finish);
        self.updated = at;
    }

    pub fn to_fields(&self) -> Fields {
        let mut out = vec![("name".to_string(), self.name.clone())];
        for (k, v) in [
            ("rating", i64::from(self.rating)),
            ("won", self.won),
            ("drawn", self.drawn),
            ("lost", self.lost),
            ("updated", self.updated),
        ] {
            out.push((k.to_string(), v.to_string()));
        }
        out
    }

    pub fn from_fields(fields: &Fields) -> Self {
        let n = |k: &str| num(fields, k).unwrap_or(0);
        Self {
            name: text(fields, "name").unwrap_or_default().to_string(),
            rating: u32::try_from(n("rating")).unwrap_or(0).max(1),
            won: n("won"),
            drawn: n("drawn"),
            lost: n("lost"),
            updated: n("updated"),
        }
    }
}

/// Every rated player of one event, best first: rating, then more wins, then
/// fewer matches, then the lower id. CHOSEN. Only the players of `title`.
pub fn event_board(store: &PlayerSettings, event: i64, title: &str) -> Vec<(i64, EventRating)> {
    sorted_board(store.every_in(&event_rating_key(event), title))
}

/// [`event_board`] over every title's players, for the one page (the web
/// events page) that is not scoped to a title.
pub fn event_board_all(store: &PlayerSettings, event: i64) -> Vec<(i64, EventRating)> {
    sorted_board(store.every(&event_rating_key(event)))
}

fn sorted_board(records: Vec<(i64, Fields)>) -> Vec<(i64, EventRating)> {
    let mut rows: Vec<(i64, EventRating)> = records
        .into_iter()
        .map(|(pid, f)| (pid, EventRating::from_fields(&f)))
        .collect();
    rows.sort_by(|(pa, a), (pb, b)| {
        b.rating
            .cmp(&a.rating)
            .then(b.won.cmp(&a.won))
            .then(a.played().cmp(&b.played()))
            .then(pa.cmp(pb))
    });
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event() -> Event {
        Event {
            id: 1,
            mode: "EVENT".into(),
            kind: "LEAGUE".into(),
            name: "Cup".into(),
            start: 10,
            end: 20,
            entry_type: "NOTYPE".into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_spelling_the_client_does_not_know_is_refused() {
        let mut schedule = Schedule {
            events: vec![event()],
            ..Default::default()
        };
        assert_eq!(schedule.check(), Ok(()));
        schedule.events[0].kind = "Cup".into();
        assert!(schedule.check().unwrap_err().contains("ONEMATCH"));
    }

    #[test]
    fn a_table_orders_by_points_then_goal_difference() {
        let store = PlayerSettings::default();
        let key = league_standing_key(3);
        let mut a = Standing::default();
        a.apply(
            MatchOutcome {
                scored: 1,
                conceded: 0,
            },
            1,
        );
        let mut b = Standing::default();
        b.apply(
            MatchOutcome {
                scored: 4,
                conceded: 0,
            },
            1,
        );
        let mut c = Standing::default();
        c.apply(
            MatchOutcome {
                scored: 0,
                conceded: 0,
            },
            1,
        );
        for pid in 1..=3 {
            store.tag_title(pid, "pes2021");
        }
        store.save(1, &key, a.to_fields());
        store.save(2, &key, b.to_fields());
        store.save(3, &key, c.to_fields());
        let order: Vec<i64> = table(&store, &key, "pes2021")
            .into_iter()
            .map(|(pid, _, _)| pid)
            .collect();
        assert_eq!(order, [2, 1, 3]);
    }

    /// One title's table lists that title's players only; a player with no
    /// title tag is in none.
    #[test]
    fn a_table_lists_only_the_asking_titles_players() {
        let store = PlayerSettings::default();
        let key = league_standing_key(9);
        for (pid, title) in [(1, "pes2017"), (2, "pes2021"), (3, "pes2019")] {
            store.tag_title(pid, title);
        }
        for pid in 1..=4 {
            store.save(pid, &key, Standing::default().to_fields());
            store.save(
                pid,
                &event_rating_key(9),
                EventRating::default().to_fields(),
            );
        }
        let pids = |title: &str| -> Vec<i64> {
            table(&store, &key, title)
                .into_iter()
                .map(|(pid, _, _)| pid)
                .collect()
        };
        assert_eq!(pids("pes2017"), [1]);
        assert_eq!(pids("pes2021"), [2]);
        assert_eq!(pids("pes2018"), Vec::<i64>::new());
        assert_eq!(event_board(&store, 9, "pes2019").len(), 1);
        assert_eq!(event_board_all(&store, 9).len(), 4);
    }

    /// 2026-10-12 was a Monday.
    const MONDAY: i64 = 1_791_763_200;

    fn at(day: i64, hour: i64, minute: i64) -> i64 {
        MONDAY + day * 86_400 + hour * 3_600 + minute * 60
    }

    #[test]
    fn the_test_calendar_starts_on_a_monday() {
        assert_eq!(Window::week_minute(MONDAY), 0);
    }

    #[test]
    fn a_daily_window_is_open_only_inside_its_hours() {
        let w = Window {
            days: DAYS_ALL,
            start_minute: 18 * 60,
            minutes: 120,
        };
        assert!(!w.contains(at(2, 17, 59)));
        assert!(w.contains(at(2, 18, 0)));
        assert!(w.contains(at(2, 19, 59)));
        assert!(!w.contains(at(2, 20, 0)), "the end is exclusive");
    }

    #[test]
    fn a_window_runs_across_midnight() {
        let w = Window {
            days: 1 << 2, // Wednesday
            start_minute: 23 * 60,
            minutes: 180,
        };
        assert!(w.contains(at(2, 23, 30)));
        assert!(w.contains(at(3, 1, 59)), "Thursday's first two hours");
        assert!(!w.contains(at(3, 2, 0)));
        assert!(!w.contains(at(2, 22, 59)));
    }

    #[test]
    fn a_window_runs_across_the_end_of_the_week() {
        let w = Window {
            days: DAYS_WEEKEND,
            start_minute: 22 * 60,
            minutes: 240,
        };
        // Sunday 22:00 to Monday 02:00, then again the week after.
        assert!(w.contains(at(6, 23, 0)));
        assert!(w.contains(at(7, 1, 59)));
        assert!(!w.contains(at(7, 2, 0)));
        assert!(w.contains(at(13, 23, 0)));
        assert!(!w.contains(at(3, 23, 0)), "Thursday is not a weekend day");
    }

    #[test]
    fn a_weekend_window_next_opens_on_saturday() {
        let w = Window {
            days: DAYS_WEEKEND,
            start_minute: 18 * 60,
            minutes: 60,
        };
        assert_eq!(w.next_open(at(1, 12, 0)), at(5, 18, 0));
        assert_eq!(w.next_open(at(5, 18, 30)), at(5, 18, 30), "open now");
        assert_eq!(w.next_open(at(6, 19, 0)), at(5 + 7, 18, 0));
    }

    fn windowed() -> Event {
        Event {
            start: at(0, 0, 0),
            end: at(14, 0, 0),
            windows: vec![Window {
                days: DAYS_ALL,
                start_minute: 20 * 60,
                minutes: 60,
            }],
            ..event()
        }
    }

    #[test]
    fn a_search_is_allowed_only_inside_a_window_and_the_events_span() {
        let e = windowed();
        assert_eq!(e.may_search(at(1, 20, 30)), Ok(()));
        assert_eq!(e.may_search(at(1, 21, 0)), Err(Closed::Before));
        assert_eq!(e.may_search(at(-1, 20, 30)), Err(Closed::Before));
        assert_eq!(e.may_search(at(14, 20, 30)), Err(Closed::After));
        let mut open = windowed();
        open.windows.clear();
        assert_eq!(open.may_search(at(1, 3, 0)), Ok(()));
        assert_eq!(Closed::Before.result(), "ERR_COMMAND_BLOCKED");
        assert_eq!(Closed::After.result(), "ERR_COMMAND_BLOCKED");
    }

    #[test]
    fn matchmaking_reports_the_next_opening_inside_the_span() {
        let e = windowed();
        assert_eq!(e.matchmaking(at(1, 20, 5)), Some(Matchmaking::Open));
        assert_eq!(
            e.matchmaking(at(1, 21, 5)),
            Some(Matchmaking::Opens(at(2, 20, 0)))
        );
        assert_eq!(
            e.matchmaking(at(-3, 0, 0)),
            Some(Matchmaking::Opens(at(0, 20, 0)))
        );
        assert_eq!(
            e.matchmaking(at(13, 21, 5)),
            None,
            "no window opens before the end"
        );
        assert_eq!(e.matchmaking(at(14, 1, 0)), None);
    }

    #[test]
    fn an_invite_list_admits_only_those_on_it() {
        let mut e = event();
        assert!(e.admits(5), "an empty list is open");
        e.invite = vec![7, 8];
        assert!(e.admits(7));
        assert!(!e.admits(5));
    }

    #[test]
    fn a_window_that_cannot_open_is_refused_at_start_up() {
        let mut e = windowed();
        let mut schedule = Schedule {
            events: vec![e.clone()],
            ..Default::default()
        };
        assert_eq!(schedule.check(), Ok(()));
        e.windows[0].days = 0;
        schedule.events = vec![e.clone()];
        assert!(schedule.check().unwrap_err().contains("window"));
        e.windows[0].days = DAYS_ALL;
        e.windows[0].minutes = 0;
        schedule.events = vec![e];
        assert!(schedule.check().is_err());
    }

    #[test]
    fn the_event_board_orders_by_rating_then_wins_then_fewer_matches() {
        let store = PlayerSettings::default();
        let key = event_rating_key(9);
        let rated = |rating: u32, won: i64, lost: i64| EventRating {
            name: String::new(),
            rating,
            won,
            drawn: 0,
            lost,
            updated: 0,
        };
        store.save(1, &key, rated(520, 2, 1).to_fields());
        store.save(2, &key, rated(540, 1, 0).to_fields());
        store.save(3, &key, rated(520, 2, 0).to_fields());
        store.save(4, &key, rated(520, 2, 0).to_fields());
        store.save(5, &event_rating_key(10), rated(900, 9, 0).to_fields());
        let order: Vec<i64> = event_board_all(&store, 9)
            .into_iter()
            .map(|(p, _)| p)
            .collect();
        assert_eq!(
            order,
            [2, 3, 4, 1],
            "another event's rating is not on this board"
        );
    }

    #[test]
    fn a_rating_moves_by_elo_against_the_opponent() {
        let mut r = EventRating::default();
        let win = MatchOutcome {
            scored: 2,
            conceded: 0,
        };
        r.apply(win, 500, 10);
        assert_eq!((r.rating, r.won, r.updated), (516, 1, 10));
        r.apply(
            MatchOutcome {
                scored: 0,
                conceded: 1,
            },
            500,
            11,
        );
        assert_eq!(r.lost, 1);
        assert_eq!(r.rating, 499);
        assert_eq!(EventRating::from_fields(&r.to_fields()), r);
    }
}
