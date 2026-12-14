//! PES6's Competition: the lobby menu's Join and Result, and the competition
//! server the client moves to once it has entered. `docs/pes6-competition.md`
//! holds the layouts and the client addresses they were read from.
//!
//! A PES6 competition is one of the World's competitions (see
//! `pes_world::competition`): entrants, their teams, the qualifying table and
//! the quick matches that fill it are the World's. This module is the PES6
//! wire around it: the `0x91xx`-`0x94xx` requests of the lobby service and the
//! `0x81xx` requests of the competition server, which is this same service on
//! the same port.
//!
//! What is CHOSEN here rather than read: the competitions offered
//! ([`builtin`]), their rules ([`RULES`]), the default match time
//! ([`DEFAULT_MATCH_MINUTES`]), that every team may be picked at a cost of
//! one star ([`team_tables`]), and a schedule of one UTC day.

use pes_proto::Packet;
use pes_runtime::PacketBuf;
use pes_world::competition::{
    CompetitionAnswer, CompetitionOp, CompetitionQuery, CompetitionRecord, CompetitionTeam,
    CompetitionUpdate, CompetitionView, Standing,
};
use pes_world::ids::{ConnId, ProfileId};
use pes_world::Command;

/// List competitions (READ, `0x9101` status, `0x9102` entries, `0x9103` end).
pub const LIST: u16 = 0x9100;
pub const LIST_INFO: u16 = 0x9104;
/// One competition's details, by id.
pub const DETAIL: u16 = 0x9200;
/// Which competition the player has entered.
pub const ENTRY_STATE: u16 = 0x9300;
pub const ENTRY_TEXT: u16 = 0x9310;
pub const LEAVE: u16 = 0x9312;
/// The Join dialog's Yes, before [`ENTER`].
pub const JOIN_CHECK: u16 = 0x9320;
/// Enter a competition: u32 id, u16.
pub const ENTER: u16 = 0x9330;
/// The Result menu's list.
pub const RESULT_LIST: u16 = 0x9410;

/// The competition server's requests.
pub const SESSION: u16 = 0x8100;
pub const OPEN: u16 = 0x8102;
pub const PLAY: u16 = 0x810a;
pub const REGISTER_ONE: u16 = 0x8110;
pub const REGISTER_THREE: u16 = 0x8112;
pub const UNREGISTER: u16 = 0x8114;
pub const RECORD: u16 = 0x8120;
pub const SQUAD: u16 = 0x8122;
pub const MATCH_RESULTS: u16 = 0x8130;

/// Status the client reads as "not entered" on `0x9301` and `0x9321`
/// (OBSERVED: the Join list and the Join dialog go on as for a player with
/// no entry).
const NOT_ENTERED: i32 = -800;
/// `0x9331` status that sends an entrant with no team to the team screen
/// (READ, `0xa86940` maps it to 5, which `0xa954df` turns into team
/// registration; OBSERVED).
const SELECT_TEAM: i32 = -814;
/// Status for a refusal the client has no specific code for (CHOSEN).
const REFUSED: i32 = -1;

/// A competition this server runs.
///
/// `compe`, `name`, `capacity` and `own_team` are what the client lists and
/// plays (READ, see [`list_entry`], [`detail`]). The rest is the operator's:
/// `open` is a master switch, and the two windows say when entries are taken
/// and when matches may be played. CHOSEN: the client has no field for an
/// entry window, so it is enforced here, and the list and detail status byte
/// is the open or closed mark it does read.
#[derive(Debug, Clone, PartialEq)]
pub struct Cup {
    pub compe: u32,
    pub name: String,
    pub capacity: u8,
    /// The entrant loads their own Master League team instead of picking three
    /// clubs: the tenth rule byte is zero (READ, see [`RULES`]).
    pub own_team: bool,
    /// This cup's match time in minutes, one of [`MATCH_MINUTES`]. `None`
    /// takes the server's.
    pub match_minutes: Option<u8>,
    /// Off refuses every entry and every play request, and lists the cup as
    /// closed.
    pub open: bool,
    /// Unix seconds. Entries are taken from `entry_from` up to, not
    /// including, `entry_until`; an absent bound is no bound.
    pub entry_from: Option<i64>,
    pub entry_until: Option<i64>,
    /// Unix seconds. Matches may be played in the same half-open range. The
    /// range is also the start and end the client is sent, in place of the
    /// current UTC day, so its own phase display follows it (READ, see
    /// [`window`]).
    pub match_from: Option<i64>,
    pub match_until: Option<i64>,
}

fn within(now: i64, from: Option<i64>, until: Option<i64>) -> bool {
    from.is_none_or(|f| now >= f) && until.is_none_or(|u| now < u)
}

impl Cup {
    /// A cup that is always open, as the built-in ones are.
    pub fn new(compe: u32, name: &str, capacity: u8, own_team: bool) -> Self {
        Cup {
            compe,
            name: name.to_owned(),
            capacity,
            own_team,
            match_minutes: None,
            open: true,
            entry_from: None,
            entry_until: None,
            match_from: None,
            match_until: None,
        }
    }

    pub fn entry_open(&self, now: i64) -> bool {
        self.open && within(now, self.entry_from, self.entry_until)
    }

    pub fn match_open(&self, now: i64) -> bool {
        self.open && within(now, self.match_from, self.match_until)
    }

    /// The mark the list draws: a circle while either an entry or a match is
    /// allowed, an X otherwise.
    pub fn listed_open(&self, now: i64) -> bool {
        self.entry_open(now) || self.match_open(now)
    }

    /// The start and end sent to the client.
    fn schedule(&self, now: u64) -> (u32, u32) {
        let (start, end) = window(now);
        let clamp = |v: i64| v.clamp(0, i64::from(u32::MAX)) as u32;
        (
            self.match_from.map_or(start, clamp),
            self.match_until.map_or(end, clamp),
        )
    }
}

/// CHOSEN. The ids are apart from PES 2013's offers, since one World holds
/// every title's competitions; the sizes are the ones a bracket comes out
/// even at. Always open: the starting set of a deployment that defines none.
pub fn builtin() -> Vec<Cup> {
    vec![
        Cup::new(601, "Two-Player Cup", 2, false),
        Cup::new(602, "Four-Player Cup", 4, false),
        Cup::new(603, "Eight-Player Cup", 8, false),
        Cup::new(604, "Sixteen-Player Cup", 16, false),
        Cup::new(605, "Master League Cup", 2, true),
    ]
}

/// A built-in cup, for checks that run before the operator's set exists.
pub fn offer(compe: u32) -> Option<Cup> {
    builtin().into_iter().find(|o| o.compe == compe)
}

/// The ids a cup may have.
pub const COMPE_IDS: std::ops::RangeInclusive<u32> = 601..=699;

/// What is wrong with a set of cups, if anything. The one check the start-up
/// path and the panel both run.
pub fn validate(cups: &[Cup]) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for c in cups {
        let id = c.compe;
        if !COMPE_IDS.contains(&id) || !seen.insert(id) {
            return Err(format!(
                "cup {id}: the id must be unique, from {} to {}",
                COMPE_IDS.start(),
                COMPE_IDS.end()
            ));
        }
        if c.name.trim().is_empty() || c.name.len() > 63 || !c.name.is_ascii() {
            return Err(format!(
                "cup {id}: the name must be 1 to 63 characters of plain ASCII"
            ));
        }
        if !matches!(c.capacity, 2 | 4 | 8 | 16) {
            return Err(format!("cup {id}: places must be 2, 4, 8 or 16"));
        }
        if let Some(m) = c.match_minutes {
            if !MATCH_MINUTES.contains(&m) {
                return Err(format!(
                    "cup {id}: match time {m} is not one of {MATCH_MINUTES:?}"
                ));
            }
        }
        for (what, from, until) in [
            ("entry", c.entry_from, c.entry_until),
            ("match", c.match_from, c.match_until),
        ] {
            if let (Some(f), Some(u)) = (from, until) {
                if u <= f {
                    return Err(format!("cup {id}: the {what} window ends before it starts"));
                }
            }
        }
    }
    Ok(())
}

/// The live set of cups, replaced as a whole by the panel. Cloned handles
/// share it.
#[derive(Debug, Clone)]
pub struct SharedCups(std::sync::Arc<std::sync::RwLock<std::sync::Arc<Vec<Cup>>>>);

impl Default for SharedCups {
    fn default() -> Self {
        Self::new(builtin())
    }
}

impl SharedCups {
    pub fn new(cups: Vec<Cup>) -> Self {
        Self(std::sync::Arc::new(std::sync::RwLock::new(
            std::sync::Arc::new(cups),
        )))
    }

    pub fn current(&self) -> std::sync::Arc<Vec<Cup>> {
        self.0.read().expect("no panic holds this lock").clone()
    }

    /// Swap the set in. Nothing is checked here; callers run [`validate`].
    pub fn replace(&self, cups: Vec<Cup>) {
        *self.0.write().expect("no panic holds this lock") = std::sync::Arc::new(cups);
    }

    pub fn get(&self, compe: u32) -> Option<Cup> {
        self.current().iter().find(|c| c.compe == compe).cloned()
    }
}

/// The cup this connection last entered or was told it had entered (0 is
/// none). A copy starts with the same value and no link to the original, so
/// one connection's profile never shows another's.
#[derive(Debug, Default)]
pub struct EnteredCup(std::sync::atomic::AtomicU32);

impl Clone for EnteredCup {
    fn clone(&self) -> Self {
        Self(std::sync::atomic::AtomicU32::new(self.get().unwrap_or(0)))
    }
}

impl EnteredCup {
    pub fn get(&self) -> Option<u32> {
        match self.0.load(std::sync::atomic::Ordering::Relaxed) {
            0 => None,
            c => Some(c),
        }
    }

    pub fn set(&self, compe: Option<u32>) {
        self.0
            .store(compe.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
    }
}

/// The match times a cup can have, in minutes (READ). The detail's byte at
/// `+0x18`, the one after the games byte at `+0x14`, is a number of minutes,
/// not an index: `0xa5bb10` turns it into the option number 1 to 5 for 10, 15,
/// 20, 25 and 30, and every other value, 5 included, into 0 (a switch over
/// the byte at `0x3beafe4`). Option 0 is therefore the 5 minute entry, the
/// game's shortest. INFERRED: that option 0 is 5 minutes; the screen text for
/// it was not seen, and 10 was OBSERVED to show as "Match Time 10 min.".
pub const MATCH_MINUTES: [u8; 6] = [5, 10, 15, 20, 25, 30];

/// The match time every cup announces unless configured otherwise. CHOSEN:
/// 5, the shortest the game has, since test matches should be short.
pub const DEFAULT_MATCH_MINUTES: u8 = 5;

/// The games byte of `0x9202` (detail `+0x14`, READ `0xb77cf0`, read back by
/// `0xa5b8c0`). OBSERVED: 3 is shown as "3 games"; its meaning beyond that
/// is not read.
const GAMES: u8 = 3;

/// The eleven rule bytes of `0x9202`, in wire order. CHOSEN: every value 2
/// (the client showed no chat during play, normal time limit, 2 pauses,
/// random condition and a five-star team limit, OBSERVED; which byte is which
/// line is not read, the getters that consume them are reached through
/// obfuscated calls), with the tenth non-zero, which makes the entrant pick
/// three clubs rather than load a Master League team (READ, stored at detail
/// `+0x194` and tested by `0xa5b940`; OBSERVED both ways). None of the
/// eleven is the match time (READ, see [`MATCH_MINUTES`]); the earlier belief
/// that value 2 meant 10 minutes came from the games and minutes bytes sent
/// next to them. Readers seen: `+0x6e` is tested for zero (`0xa5bb90`), `+0x6f`
/// is returned as is (`0xa5bbb0`), `+0x80` is tested for zero (`0xa5bbd0`),
/// `+0x185` for the value 1 (`0xa5bbf0`), `+0x190` for zero (`0xa5b960`); no
/// reader of the other four was found, and extra time, penalty kicks and the
/// limit team are not among the named ones.
pub const RULES: [u8; 11] = [2; 11];

/// Index into [`RULES`] of the byte stored at detail `+0x194`. Zero makes the
/// team screen open "Load Master League Data" (OBSERVED), and the client then
/// registers that team alone with `0x8110` under team id `0xdd`, its roster
/// taken from the client's own Master League slot `0x126` (READ: `0xa87190`
/// sends ids `0xdd` and `0xde` to `0xfd` through `0xa87110`, which reads slot
/// `0x126` with the same (u16 player, u8 shirt) rows as any club; `0xa55df0`
/// accepts `0xdd` only while `0xa5b940` sees this byte as zero).
pub const OWN_TEAM_RULE: usize = 9;

/// `0x8104`: 27 bytes of the teams that may be picked, a bit per team from
/// the most significant, then each of 202 teams' cost in stars (READ,
/// `0xb72e80`, `0xa55df0`, `0xaac7e0`). CHOSEN: every team, one star each.
pub fn team_tables() -> Vec<u8> {
    let mut b = vec![0xff; 27];
    b.extend_from_slice(&[1; 202]);
    b
}

/// Where the competition server is, as the client dials it from the
/// detail's last two fields (READ, `0xa89a33`).
#[derive(Debug, Clone)]
pub struct Server {
    pub ip: String,
    pub port: u16,
    /// Match time of a cup that has no entry in [`Self::cup_match_minutes`].
    /// One of [`MATCH_MINUTES`].
    pub match_minutes: u8,
    /// Per-cup match time, `(competition id, minutes)`.
    pub cup_match_minutes: Vec<(u32, u8)>,
    /// The cups on offer. Shared with the panel, which replaces them.
    pub cups: SharedCups,
    /// The cup this connection is in, for the requests that carry no id.
    pub entered: EnteredCup,
}

impl Server {
    /// A server at `ip:port` whose cups all use [`DEFAULT_MATCH_MINUTES`].
    pub fn new(ip: &str, port: u16) -> Self {
        Server {
            ip: ip.to_owned(),
            port,
            match_minutes: DEFAULT_MATCH_MINUTES,
            cup_match_minutes: Vec::new(),
            cups: SharedCups::default(),
            entered: EnteredCup::default(),
        }
    }

    /// The match time the detail of cup `compe` announces. A value that is
    /// not one of [`MATCH_MINUTES`] falls back to the default, since the
    /// client maps any other value to its first option (READ, see
    /// [`MATCH_MINUTES`]) and an operator typo should not change which one.
    pub fn minutes_for(&self, cup: &Cup) -> u8 {
        let m = cup.match_minutes.unwrap_or_else(|| {
            self.cup_match_minutes
                .iter()
                .find(|(c, _)| *c == cup.compe)
                .map_or(self.match_minutes, |(_, m)| *m)
        });
        if MATCH_MINUTES.contains(&m) {
            m
        } else {
            DEFAULT_MATCH_MINUTES
        }
    }
}

fn status(v: i32) -> [u8; 4] {
    v.to_be_bytes()
}

fn padded(text: &str, len: usize) -> Vec<u8> {
    let mut b = vec![0u8; len];
    let n = text.len().min(len.saturating_sub(1));
    b[..n].copy_from_slice(&text.as_bytes()[..n]);
    b
}

fn be_u32(body: &[u8], at: usize) -> Option<u32> {
    body.get(at..at + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn be_u16(body: &[u8], at: usize) -> Option<u16> {
    body.get(at..at + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
}

/// The schedule's start and end as Unix seconds. CHOSEN: the current UTC
/// day, or cycles of `PES6_COMPE_CYCLE_MINUTES` minutes, a test knob for
/// reaching a competition's end on retail clients in less time.
///
/// The client derives its phase from these and its own clock (READ,
/// `0xa52b00`): before the start plus the detail's first minutes byte it is
/// open (5), then played (6) until the end less the second minutes byte, then
/// closing (7), and from the end over (8), when its Ranking screen asks for a
/// ranking; before that it says "Rankings have yet to be determined"
/// (OBSERVED).
fn window(now: u64) -> (u32, u32) {
    let cycle = std::env::var("PES6_COMPE_CYCLE_MINUTES")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|m| (15..=1440).contains(m))
        .map_or(86_400, |m| m * 60);
    let start = now - now % cycle;
    (start as u32, (start + cycle - 60) as u32)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The list and detail status byte: 5 is open, drawn as a circle and taken
/// by the Join rule (READ, `0xab37b0`; OBSERVED). CHOSEN: a competition is 5
/// unless the operator closed it (see [`Cup`]), since a value above 5 shuts
/// its own entrants out as well (READ, `0xab5640` refuses status 6 before it
/// looks at the entry), and the World refuses a newcomer to a full one.
const OPEN_STATUS: u8 = 5;
/// Drawn as an X: entries closed (OBSERVED).
const CLOSED_STATUS: u8 = 6;

/// The status byte of a cup: open while an entry or a match is allowed. A
/// cup outside both windows is closed, and the client then shuts its own
/// entrants out too (READ, `0xab5640`), which is the point of closing it.
fn status_byte(o: &Cup, now: u64) -> u8 {
    if o.listed_open(now as i64) {
        OPEN_STATUS
    } else {
        CLOSED_STATUS
    }
}

/// One `0x9102` entry (READ, parser `0xb77b10`).
fn list_entry(o: &Cup, entrants: usize, now: u64) -> Vec<u8> {
    let (start, end) = o.schedule(now);
    let mut e = Vec::with_capacity(90);
    e.extend_from_slice(&o.compe.to_be_bytes());
    e.extend(padded(&o.name, 64));
    e.extend_from_slice(&start.to_be_bytes());
    e.extend_from_slice(&end.to_be_bytes());
    e.push(status_byte(o, now));
    e.extend_from_slice(&(entrants as u16).to_be_bytes());
    e.extend_from_slice(&u16::from(o.capacity).to_be_bytes());
    e.extend_from_slice(&[0; 5]);
    e.extend_from_slice(&[0; 4]);
    e
}

/// The `0x9202` detail, 122 bytes (READ, parser `0xb77cf0`).
fn detail(o: &Cup, entrants: usize, server: &Server, now: u64) -> Vec<u8> {
    let (start, end) = o.schedule(now);
    let mut d = Vec::with_capacity(122);
    d.extend_from_slice(&o.compe.to_be_bytes());
    d.extend(padded(&o.name, 64));
    d.extend_from_slice(&start.to_be_bytes());
    d.extend_from_slice(&end.to_be_bytes());
    d.extend_from_slice(&[0; 5]);
    // The middle byte is the status the Join rule reads; the other two are
    // the values a probe was accepted with (OBSERVED, meaning unread).
    d.extend_from_slice(&[0, status_byte(o, now), 5]);
    d.extend_from_slice(&u16::from(o.capacity).to_be_bytes());
    d.extend_from_slice(&(entrants as u16).to_be_bytes());
    // The games byte (OBSERVED) and the match time in minutes (READ).
    d.extend_from_slice(&[GAMES, server.minutes_for(o)]);
    d.extend_from_slice(&0u16.to_be_bytes());
    d.extend_from_slice(&0u16.to_be_bytes());
    let mut rules = RULES;
    if o.own_team {
        rules[OWN_TEAM_RULE] = 0;
    }
    d.extend_from_slice(&rules);
    d.extend(padded(&server.ip, 15));
    d.extend_from_slice(&server.port.to_be_bytes());
    d
}

/// A squad as the World keeps it: [`CompetitionTeam::members`] holds the
/// three team ids on its first line and one line per player after, team
/// index, player id and shirt number. The World hands it back unread.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Squad {
    pub teams: [u16; 3],
    /// (team index, player id, shirt number).
    pub players: Vec<(u8, u16, u8)>,
}

impl Squad {
    fn to_team(&self) -> CompetitionTeam {
        let mut members = vec![format!(
            "{} {} {}",
            self.teams[0], self.teams[1], self.teams[2]
        )];
        members.extend(
            self.players
                .iter()
                .map(|(t, id, shirt)| format!("{t} {id} {shirt}")),
        );
        CompetitionTeam {
            id: self.teams[0],
            name: String::new(),
            members,
        }
    }

    fn from_team(team: &CompetitionTeam) -> Self {
        let nums = |line: &String| -> Vec<u32> {
            line.split(' ').filter_map(|n| n.parse().ok()).collect()
        };
        let mut squad = Squad::default();
        let mut lines = team.members.iter();
        if let Some(first) = lines.next() {
            for (slot, id) in squad.teams.iter_mut().zip(nums(first)) {
                *slot = id as u16;
            }
        }
        squad.players = lines
            .filter_map(|l| match nums(l)[..] {
                [t, id, shirt] => Some((t as u8, id as u16, shirt as u8)),
                _ => None,
            })
            .collect();
        squad
    }

    /// The players of the team at `index`.
    fn of(&self, index: u8) -> impl Iterator<Item = &(u8, u16, u8)> {
        self.players.iter().filter(move |p| p.0 == index)
    }
}

/// Read a squad from `0x8110` (u16 team, u16 n, n x (u16 player, u8 shirt))
/// or `0x8112` (three u16 teams, three u16 counts, then each team's players
/// the same way). READ, senders `0xb72450` and `0xb725b0`; OBSERVED for
/// `0x8112`.
pub fn parse_squad(id: u16, body: &[u8]) -> Option<Squad> {
    let mut squad = Squad::default();
    let (counts, mut at) = if id == REGISTER_ONE {
        squad.teams = [be_u16(body, 0)?, u16::MAX, u16::MAX];
        (vec![be_u16(body, 2)?], 4)
    } else {
        for (i, slot) in squad.teams.iter_mut().enumerate() {
            *slot = be_u16(body, i * 2)?;
        }
        (
            vec![be_u16(body, 6)?, be_u16(body, 8)?, be_u16(body, 10)?],
            12,
        )
    };
    for (t, n) in counts.into_iter().enumerate() {
        for _ in 0..n {
            squad
                .players
                .push((t as u8, be_u16(body, at)?, *body.get(at + 2)?));
            at += 3;
        }
    }
    Some(squad)
}

/// `0x8121`, the entrant's record (READ, parser `0xb72840`): i32 profile,
/// 64-byte name, three u16 teams, u8 selected team, 48 bytes, i32, u16, four
/// u16, u16 n, n x (u16 player, u8 shirt). The players are the first team's.
fn record_body(profile: ProfileId, name: &str, squad: &Squad) -> Vec<u8> {
    let players: Vec<_> = squad.of(0).take(40).collect();
    let mut r = Vec::new();
    r.extend_from_slice(&profile.get().to_be_bytes());
    r.extend(padded(name, 64));
    for t in squad.teams {
        r.extend_from_slice(&t.to_be_bytes());
    }
    r.push(0);
    r.extend_from_slice(&[0; 48]);
    r.extend_from_slice(&0i32.to_be_bytes());
    for _ in 0..5 {
        r.extend_from_slice(&0u16.to_be_bytes());
    }
    r.extend_from_slice(&(players.len() as u16).to_be_bytes());
    for (_, id, shirt) in players {
        r.extend_from_slice(&id.to_be_bytes());
        r.push(*shirt);
    }
    r
}

/// `0x8123`, a line per player of the record (READ, parser `0xb72a00`): u16,
/// 28 bytes, u16. Zero is a player with nothing against them: below two at
/// `+0x1f` and no state the game's own check refuses (OBSERVED: 23 such
/// players pass Play game's count of seven).
fn squad_body(squad: &Squad) -> Vec<u8> {
    let n = squad.of(0).take(40).count();
    vec![0u8; n * 32]
}

/// Rows `0x8131` carries at most (READ, `0xb72af0` caps the count at 10).
const RESULT_ROWS: usize = 10;

/// `0x8131`, the asker's qualifying matches (READ, parser `0xb72af0`, row
/// accessors `0xa87a50`-`0xa87bd0`, drawn by `0xab14e0`): i32 (zero, OBSERVED
/// as "No game data" when nothing follows), u16, u8 n, then n rows of u16
/// points, u16 own team, u8 own goals, i32 opponent's profile (a row is shown
/// only when it is non-zero, `0xa89360`), 48-byte opponent name, u16
/// opponent's team, u8 opponent's goals, i32, u8. The two goal bytes give
/// the row's win, draw or loss mark (READ, `0xa893a0`); that the first u16 is
/// the points the match earned is INFERRED from its place in the drawer's
/// arguments. The client shows the rows newest first, reversing the list it
/// is sent (READ, `0xa88c80`), so they are sent oldest first.
fn match_results_body(record: Option<&CompetitionRecord>, asker: Option<ProfileId>) -> Vec<u8> {
    let mut b = status(0).to_vec();
    let (Some(record), Some(me)) = (record, asker) else {
        return b;
    };
    let team_of = |p: ProfileId| {
        record
            .entrant(p)
            .and_then(|e| e.team.as_ref())
            .map_or(0, |t| t.id)
    };
    let name_of = |p: ProfileId| record.entrant(p).map_or(String::new(), |e| e.name.clone());
    let rows: Vec<_> = record
        .qualifying
        .iter()
        .filter(|m| m.home == me || m.away == me)
        .collect();
    let rows = &rows[rows.len().saturating_sub(RESULT_ROWS)..];
    b.extend_from_slice(&0u16.to_be_bytes());
    b.push(rows.len() as u8);
    for m in rows {
        let home = m.home == me;
        let (mine, theirs) = if home {
            (m.home_goals, m.away_goals)
        } else {
            (m.away_goals, m.home_goals)
        };
        let opponent = if home { m.away } else { m.home };
        let points = match m.winner {
            Some(w) if w == me => pes_world::competition::WIN_POINTS,
            Some(_) => 0,
            None => pes_world::competition::DRAW_POINTS,
        };
        b.extend_from_slice(&(points as u16).to_be_bytes());
        b.extend_from_slice(&team_of(me).to_be_bytes());
        b.push(mine.min(255) as u8);
        b.extend_from_slice(&opponent.get().to_be_bytes());
        b.extend(padded(&name_of(opponent), 48));
        b.extend_from_slice(&team_of(opponent).to_be_bytes());
        b.push(theirs.min(255) as u8);
        b.extend_from_slice(&0i32.to_be_bytes());
        b.push(0);
    }
    b
}

/// Requests answered here without the World: what this server decides
/// alone, and the acknowledgements whose content goes to the World through
/// [`side_effect`].
pub fn handle_directly(packet: &Packet, out: &mut PacketBuf, server: &Server) -> bool {
    let at = now() as i64;
    match packet.id {
        LIST_INFO => out.push(LIST_INFO + 1, &status(0)),
        // An id this server does not offer, a cup that is closed, or one
        // whose entry window is not now: the refusal the client already
        // shows for a full competition.
        ENTER
            if !be_u32(&packet.body, 0)
                .and_then(|c| server.cups.get(c))
                .is_some_and(|c| c.entry_open(at)) =>
        {
            let mut b = status(REFUSED).to_vec();
            b.extend_from_slice(&[0; 16]);
            out.push(ENTER + 1, &b);
        }
        // Unread screen: a status and sixteen bytes of text (READ, `0xb78230`).
        ENTRY_TEXT => {
            let mut b = status(0).to_vec();
            b.extend_from_slice(&[0; 16]);
            out.push(ENTRY_TEXT + 1, &b);
        }
        // OBSERVED: "not entered" here moves the Join dialog on to `0x9330`.
        JOIN_CHECK => {
            out.push(JOIN_CHECK + 1, &status(NOT_ENTERED));
            out.push(JOIN_CHECK + 3, &status(0));
        }
        // READ, `0xb723d0`: a status, then the id `0x8100` carried, or the
        // client turns the reply into -266.
        SESSION => {
            let mut b = status(0).to_vec();
            b.extend_from_slice(packet.body.get(..4).unwrap_or(&[0; 4]));
            out.push(SESSION + 1, &b);
        }
        // OBSERVED: the client waits for the empty `0x8105` after the two.
        OPEN => {
            out.push(OPEN + 1, &status(0));
            out.push(OPEN + 2, &team_tables());
            out.push(OPEN + 3, &[]);
        }
        // READ, `0xa58afc`: completes Play game's wait; the client then
        // starts a quick match in the competition's lobby (OBSERVED).
        // The request has no body, so the cup is the one this connection
        // entered; with none known, a play is allowed while any cup allows it.
        PLAY => {
            let allowed = match server.entered.get().and_then(|c| server.cups.get(c)) {
                Some(cup) => cup.match_open(at),
                None => server.cups.current().iter().any(|c| c.match_open(at)),
            };
            out.push(PLAY + 1, &status(if allowed { 0 } else { REFUSED }));
        }
        REGISTER_ONE | REGISTER_THREE | UNREGISTER => out.push(packet.id + 1, &status(0)),
        _ => return false,
    }
    true
}

/// The World's part of a request [`handle_directly`] answered.
pub fn side_effect(conn: ConnId, packet: &Packet) -> Option<Command> {
    match packet.id {
        REGISTER_ONE | REGISTER_THREE => {
            parse_squad(packet.id, &packet.body).map(|squad| Command::SetCompetitionTeam {
                conn,
                team: squad.to_team(),
            })
        }
        // The squad a returning entrant registered on an earlier visit:
        // `0x8121` fills the client's table whenever it arrives (READ,
        // `0xa58c13` -> `0xa89670`), and Play game counts it.
        OPEN => Some(Command::DescribeCompetition {
            conn,
            query: CompetitionQuery::Team(ProfileId(0)),
        }),
        _ => None,
    }
}

/// Requests the World answers. `None` for an id this module does not own.
pub fn parse(conn: ConnId, packet: &Packet, server: &Server) -> Option<Option<Command>> {
    let body = &packet.body;
    let describe = |query| Some(Command::DescribeCompetition { conn, query });
    Some(match packet.id {
        LIST => describe(CompetitionQuery::Standings(
            server.cups.current().iter().map(|o| o.compe).collect(),
        )),
        DETAIL => be_u32(body, 0).and_then(|c| describe(CompetitionQuery::Info(c))),
        ENTRY_STATE => describe(CompetitionQuery::MyEntry),
        LEAVE => Some(Command::LeaveCompetition { conn }),
        // An id this server does not offer is refused in `handle_directly`.
        ENTER => {
            be_u32(body, 0)
                .and_then(|c| server.cups.get(c))
                .map(|o| Command::EnterCompetition {
                    conn,
                    compe: o.compe,
                    capacity: o.capacity,
                    keep_places: true,
                    ends_at: Some(i64::from(o.schedule(now()).1) + 60),
                })
        }
        RESULT_LIST => describe(CompetitionQuery::Records {
            compe: 0,
            view: CompetitionView::PlayoffResults,
        }),
        MATCH_RESULTS => describe(CompetitionQuery::Records {
            compe: 0,
            view: CompetitionView::MyResults,
        }),
        RECORD | SQUAD => describe(CompetitionQuery::Team(ProfileId(
            be_u32(body, 0).map_or(0, |v| v as i32),
        ))),
        _ => return None,
    })
}

/// Render the World's competition messages for PES6.
pub fn render(update: &CompetitionUpdate, server: &Server, out: &mut PacketBuf) {
    match update {
        CompetitionUpdate::Answer(answer) => render_answer(answer, server, out),
        CompetitionUpdate::Entered { compe, select_team } => {
            server.entered.set(Some(*compe));
            let mut b = status(if *select_team { SELECT_TEAM } else { 0 }).to_vec();
            b.extend(padded(&server.ip, 16));
            out.push(ENTER + 1, &b);
        }
        CompetitionUpdate::Left => {
            server.entered.set(None);
            out.push(LEAVE + 1, &status(0))
        }
        CompetitionUpdate::Refused { op, .. } => match op {
            CompetitionOp::Enter => {
                let mut b = status(REFUSED).to_vec();
                b.extend_from_slice(&[0; 16]);
                out.push(ENTER + 1, &b);
            }
            CompetitionOp::Leave => out.push(LEAVE + 1, &status(REFUSED)),
            // Not entered: an empty record leaves the client's table as its
            // own registration filled it.
            CompetitionOp::Team => {}
            // Answered directly; see `handle_directly`.
            CompetitionOp::SetTeam => {}
            CompetitionOp::Bracket | CompetitionOp::CurrentRound | CompetitionOp::Qualifying => {}
        },
        // Answered directly; see `handle_directly`.
        CompetitionUpdate::TeamSet => {}
        // CHOSEN: nothing PES6 is known to read is pushed for these.
        CompetitionUpdate::PlayerCount { .. }
        | CompetitionUpdate::RoundStarting { .. }
        | CompetitionUpdate::MatchEnded { .. }
        | CompetitionUpdate::QualifyingEnded { .. }
        | CompetitionUpdate::Ended { .. } => {}
    }
}

fn standing_entry(s: &Standing, server: &Server, now: u64) -> Option<Vec<u8>> {
    server
        .cups
        .get(s.compe)
        .map(|o| list_entry(&o, s.entrants, now))
}

fn render_answer(answer: &CompetitionAnswer, server: &Server, out: &mut PacketBuf) {
    let now = now();
    match answer {
        CompetitionAnswer::Standings(list) => {
            out.push(LIST + 1, &status(0));
            let entries: Vec<u8> = list
                .iter()
                .filter_map(|s| standing_entry(s, server, now))
                .flatten()
                .collect();
            out.push(LIST + 2, &entries);
            out.push(LIST + 3, &status(0));
        }
        CompetitionAnswer::Info(s) => {
            let Some(o) = server.cups.get(s.compe) else {
                out.push(DETAIL + 1, &status(REFUSED));
                out.push(DETAIL + 3, &status(0));
                return;
            };
            out.push(DETAIL + 1, &status(0));
            out.push(DETAIL + 2, &detail(&o, s.entrants, server, now));
            out.push(DETAIL + 3, &status(0));
        }
        // READ, parser `0xb78000`: u8, u32, u8 state, u32 competition, u32,
        // u32. State 2 sends the client through `0x8102` on the competition
        // server (READ, `0xa89990`; OBSERVED), which this server also uses to
        // hand a returning entrant its squad (see `side_effect`).
        CompetitionAnswer::MyEntry(entered) => {
            match entered.filter(|c| server.cups.get(*c).is_some()) {
                None => {
                    server.entered.set(None);
                    out.push(ENTRY_STATE + 1, &status(NOT_ENTERED));
                    out.push(ENTRY_STATE + 3, &status(0));
                }
                Some(compe) => {
                    server.entered.set(Some(compe));
                    out.push(ENTRY_STATE + 1, &status(0));
                    let mut b = vec![0u8];
                    b.extend_from_slice(&0u32.to_be_bytes());
                    b.push(2);
                    b.extend_from_slice(&compe.to_be_bytes());
                    b.extend_from_slice(&0u32.to_be_bytes());
                    b.extend_from_slice(&0u32.to_be_bytes());
                    out.push(ENTRY_STATE + 2, &b);
                    out.push(ENTRY_STATE + 3, &status(0));
                }
            }
        }
        // The competition-server connection is a new one, so this answer to
        // `0x8102` is where it learns which cup its player is in; Play game
        // checks that cup's match window.
        CompetitionAnswer::Team {
            compe,
            profile,
            name,
            team: Some(team),
        } => {
            server.entered.set(Some(*compe));
            let squad = Squad::from_team(team);
            out.push(RECORD + 1, &record_body(*profile, name, &squad));
            out.push(SQUAD + 1, &squad_body(&squad));
        }
        CompetitionAnswer::Team {
            compe, team: None, ..
        } => server.entered.set(Some(*compe)),
        CompetitionAnswer::Records {
            view: CompetitionView::MyResults,
            asker,
            records,
        } => out.push(
            MATCH_RESULTS + 1,
            &match_results_body(records.first(), *asker),
        ),
        // The Result menu's list, the `0x9102` entry layout (READ, the same
        // parser `0xb77b10` reads `0x9412`): the asker's competition. The
        // status byte is the closed one (CHOSEN; which value lists a
        // competition as having results is not read).
        CompetitionAnswer::Records {
            view: CompetitionView::PlayoffResults,
            records,
            ..
        } => {
            out.push(RESULT_LIST + 1, &status(0));
            let entries: Vec<u8> = records
                .iter()
                .filter_map(|r| {
                    server.cups.get(r.compe).map(|o| {
                        let mut e = list_entry(&o, r.entrants.len(), now);
                        e[76] = CLOSED_STATUS;
                        e
                    })
                })
                .flatten()
                .collect();
            if !entries.is_empty() {
                out.push(RESULT_LIST + 2, &entries);
            }
            out.push(RESULT_LIST + 3, &status(0));
        }
        CompetitionAnswer::Bracket(_)
        | CompetitionAnswer::CurrentRound { .. }
        | CompetitionAnswer::Qualifying { .. }
        | CompetitionAnswer::Records { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_team_squad_round_trips_through_the_world_team() {
        let mut body = Vec::new();
        for t in [52u16, 53, 54] {
            body.extend_from_slice(&t.to_be_bytes());
        }
        for n in [2u16, 1, 0] {
            body.extend_from_slice(&n.to_be_bytes());
        }
        for (id, shirt) in [(3747u16, 0u8), (664, 29), (1260, 3)] {
            body.extend_from_slice(&id.to_be_bytes());
            body.push(shirt);
        }
        let squad = parse_squad(REGISTER_THREE, &body).expect("parses");
        assert_eq!(squad.teams, [52, 53, 54]);
        assert_eq!(
            squad.players,
            vec![(0, 3747, 0), (0, 664, 29), (1, 1260, 3)]
        );
        assert_eq!(Squad::from_team(&squad.to_team()), squad);
    }

    #[test]
    fn record_carries_the_first_teams_players() {
        let squad = Squad {
            teams: [52, 53, 54],
            players: vec![(0, 3747, 0), (1, 1260, 3), (0, 664, 29)],
        };
        let r = record_body(ProfileId(3), "player1", &squad);
        assert_eq!(&r[..4], &3i32.to_be_bytes());
        assert_eq!(&r[68..74], &[0, 52, 0, 53, 0, 54]);
        // 4 + 64 + 6 + 1 + 48 + 4 + 10, then the count.
        assert_eq!(&r[137..139], &2u16.to_be_bytes());
        assert_eq!(&r[139..], &[0x0e, 0xa3, 0, 0x02, 0x98, 29]);
        assert_eq!(squad_body(&squad).len(), 2 * 32);
    }

    #[test]
    fn detail_is_122_bytes_with_the_server_last() {
        let server = Server::new("192.168.0.149", 20200);
        let d = detail(&builtin()[0], 1, &server, 1_700_000_000);
        assert_eq!(d.len(), 122);
        assert_eq!(&d[105..118], b"192.168.0.149");
        assert_eq!(&d[120..], &20200u16.to_be_bytes());
        // The status byte the Join rule reads.
        assert_eq!(d[82], OPEN_STATUS);
        assert_eq!(&d[94..105], &RULES);
    }

    #[test]
    fn the_detail_carries_the_match_time_in_minutes_after_the_games_byte() {
        // Offsets: 4 id, 64 name, 8 window, 5, 3 status bytes, 2 capacity,
        // 2 entrants, then the games byte and the minutes byte.
        const GAMES_AT: usize = 88;
        let mut server = Server::new("10.0.0.1", 20200);
        for o in &builtin() {
            let d = detail(o, 0, &server, 1_700_000_000);
            assert_eq!(d[GAMES_AT], 3);
            assert_eq!(d[GAMES_AT + 1], 5, "default is the shortest match time");
        }
        server.match_minutes = 15;
        server.cup_match_minutes = vec![(602, 30), (603, 7)];
        let minutes = |compe: u32| {
            let o = offer(compe).unwrap();
            detail(&o, 0, &server, 1_700_000_000)[GAMES_AT + 1]
        };
        assert_eq!(minutes(601), 15, "no entry: the server default");
        assert_eq!(minutes(602), 30, "a cup's own value");
        assert_eq!(minutes(603), 5, "a value the game has no option for");
        // None of the rule bytes is the match time.
        let d = detail(&builtin()[0], 0, &server, 1_700_000_000);
        assert_eq!(&d[94..105], &RULES);
    }

    #[test]
    fn match_results_rows_are_the_askers_qualifying_matches() {
        use pes_world::competition::{Entrant, QualifyingMatch};
        let entrant = |id: i32, name: &str, team: u16| Entrant {
            profile: ProfileId(id),
            name: name.into(),
            team: Some(CompetitionTeam {
                id: team,
                name: String::new(),
                members: Vec::new(),
            }),
            out: false,
            withdrawn: false,
        };
        let mut record = CompetitionRecord::new(601, 2);
        record.entrants = vec![entrant(3, "player1", 52), entrant(4, "second", 53)];
        record.qualifying.push(QualifyingMatch {
            home: ProfileId(3),
            away: ProfileId(4),
            home_goals: 2,
            away_goals: 1,
            winner: Some(ProfileId(3)),
        });
        let b = match_results_body(Some(&record), Some(ProfileId(4)));
        assert_eq!(&b[..7], &[0, 0, 0, 0, 0, 0, 1]);
        let row = &b[7..];
        assert_eq!(row.len(), 65);
        assert_eq!(
            &row[..5],
            &[0, 0, 0, 53, 1],
            "no points, own team, own goals"
        );
        assert_eq!(&row[5..9], &3i32.to_be_bytes());
        assert_eq!(&row[9..16], b"player1");
        assert_eq!(&row[57..60], &[0, 52, 2]);
        assert_eq!(match_results_body(None, Some(ProfileId(4))), vec![0; 4]);
    }

    #[test]
    fn a_master_league_registration_is_one_team_with_the_reserved_id() {
        let mut body = Vec::new();
        body.extend_from_slice(&0xddu16.to_be_bytes());
        body.extend_from_slice(&2u16.to_be_bytes());
        for (id, shirt) in [(3747u16, 1u8), (664, 29)] {
            body.extend_from_slice(&id.to_be_bytes());
            body.push(shirt);
        }
        let squad = parse_squad(REGISTER_ONE, &body).expect("parses");
        assert_eq!(squad.teams, [0xdd, u16::MAX, u16::MAX]);
        assert_eq!(squad.players, vec![(0, 3747, 1), (0, 664, 29)]);
        assert_eq!(Squad::from_team(&squad.to_team()), squad);
        let r = record_body(ProfileId(3), "player1", &squad);
        assert_eq!(&r[68..70], &0xddu16.to_be_bytes());
        assert_eq!(&r[137..139], &2u16.to_be_bytes());
    }

    #[test]
    fn only_the_master_league_cup_zeroes_the_own_team_rule() {
        let server = Server::new("192.168.0.149", 20200);
        for o in &builtin() {
            let d = detail(o, 0, &server, 1_700_000_000);
            let byte = d[94 + OWN_TEAM_RULE];
            assert_eq!(byte == 0, o.own_team, "{}", o.name);
            assert_eq!(d.len(), 122);
        }
        assert_eq!(builtin().iter().filter(|o| o.own_team).count(), 1);
    }

    fn enter_reply_status(server: &Server, compe: u32) -> Vec<u8> {
        let mut out = PacketBuf::new();
        let mut body = compe.to_be_bytes().to_vec();
        body.extend_from_slice(&[0, 0]);
        let packet = Packet::new(ENTER, 0, body);
        if handle_directly(&packet, &mut out, server) {
            let (id, b) = out.iter().next().expect("a reply");
            assert_eq!(id, ENTER + 1);
            b[..4].to_vec()
        } else {
            Vec::new()
        }
    }

    #[test]
    fn a_closed_cup_or_one_outside_its_entry_window_refuses_entry() {
        let server = Server::new("10.0.0.1", 20200);
        assert!(
            enter_reply_status(&server, 601).is_empty(),
            "open: the World decides"
        );
        assert_eq!(enter_reply_status(&server, 999), status(REFUSED));
        let mut cups = builtin();
        cups[0].open = false;
        cups[1].entry_until = Some(1);
        cups[2].entry_from = Some(i64::MAX);
        server.cups.replace(cups);
        for compe in [601, 602, 603] {
            assert_eq!(
                enter_reply_status(&server, compe),
                status(REFUSED),
                "{compe}"
            );
        }
        assert!(enter_reply_status(&server, 604).is_empty());
    }

    #[test]
    fn the_list_marks_a_cup_outside_both_windows_closed_and_sends_its_window() {
        let mut cup = Cup::new(606, "Night Cup", 4, false);
        assert_eq!(list_entry(&cup, 0, 1_700_000_000)[76], OPEN_STATUS);
        cup.match_from = Some(1_800_000_000);
        cup.match_until = Some(1_800_003_600);
        cup.entry_until = Some(1_800_000_000);
        let e = list_entry(&cup, 0, 1_700_000_000);
        assert_eq!(&e[68..72], &1_800_000_000u32.to_be_bytes());
        assert_eq!(&e[72..76], &1_800_003_600u32.to_be_bytes());
        assert_eq!(
            e[76], OPEN_STATUS,
            "entries are open before the match window"
        );
        let after = list_entry(&cup, 0, 1_900_000_000);
        assert_eq!(after[76], CLOSED_STATUS);
        cup.open = false;
        assert_eq!(list_entry(&cup, 0, 1_700_000_000)[76], CLOSED_STATUS);
    }

    #[test]
    fn play_is_refused_outside_the_entered_cups_match_window() {
        let server = Server::new("10.0.0.1", 20200);
        let play = |server: &Server| {
            let mut out = PacketBuf::new();
            assert!(handle_directly(
                &Packet::new(PLAY, 0, vec![]),
                &mut out,
                server
            ));
            let reply = out.iter().next().map(|(_, b)| b[..4].to_vec()).unwrap();
            reply
        };
        assert_eq!(play(&server), status(0));
        let mut cups = builtin();
        cups[1].match_until = Some(1);
        server.cups.replace(cups);
        server.entered.set(Some(602));
        assert_eq!(play(&server), status(REFUSED));
        server.entered.set(Some(601));
        assert_eq!(play(&server), status(0));
    }

    #[test]
    fn the_competition_connection_learns_its_cup_from_the_squad_answer() {
        let server = Server::new("10.0.0.1", 20200);
        assert_eq!(server.entered.get(), None);
        let answer = CompetitionUpdate::Answer(Box::new(CompetitionAnswer::Team {
            compe: 602,
            profile: ProfileId(7),
            name: "a".into(),
            team: None,
        }));
        render(&answer, &server, &mut PacketBuf::new());
        assert_eq!(server.entered.get(), Some(602));
    }

    #[test]
    fn validation_names_the_problem() {
        assert!(validate(&builtin()).is_ok());
        let one = |f: &dyn Fn(&mut Cup)| {
            let mut c = Cup::new(606, "Night Cup", 4, false);
            f(&mut c);
            validate(&[c])
        };
        assert!(one(&|_| {}).is_ok());
        assert!(one(&|c| c.compe = 5).is_err());
        assert!(one(&|c| c.name = " ".into()).is_err());
        assert!(one(&|c| c.capacity = 3).is_err());
        assert!(one(&|c| c.match_minutes = Some(7)).is_err());
        assert!(one(&|c| {
            c.entry_from = Some(10);
            c.entry_until = Some(10);
        })
        .is_err());
        let twice = vec![Cup::new(606, "A", 2, false), Cup::new(606, "B", 2, false)];
        assert!(validate(&twice).is_err());
    }

    #[test]
    fn list_entry_is_90_bytes() {
        assert_eq!(list_entry(&builtin()[2], 3, 0).len(), 90);
    }
}
