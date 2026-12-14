//! The pages PES6's in-game ranking and group menus fetch.
//!
//! The client asks for their addresses on `0x2200` and is given seven, one per
//! kind of page (`pes_service_gate::binary::ranking_url_list`). It does not
//! render a web page. Each is fetched by the client's own raw-socket HTTP
//! layer (`FUN_00ace5a0`) and the body is parsed as delimited text into a
//! fixed C struct; anything that does not parse is the "An error has
//! occurred" dialog. What the parser takes, all **observed** from the client's
//! image (PES6 dump 2026-09-30, `tools/ghidra/README.md` pipeline):
//!
//! * The reply must start `HTTP/` and carry status 200 (`0xacd250`; any other
//!   status `n` is reported as error `-10000 - n`). Headers run to the first
//!   empty line and are otherwise ignored. The body is read until the server
//!   closes the connection, into a buffer of `0xb000` bytes shared with the
//!   headers, and a reply that fills it is an error (`0xacd0d0`).
//! * The body is lines. `\r` is dropped, `\n` ends a line, and **empty lines
//!   are skipped** wherever the parser reads one (`0xaccf90`, `0xacd650`,
//!   `0xacd730`), so no line may be empty. A few header lines are one number,
//!   or `a/b`; every record is a fixed count of comma-separated fields
//!   (`0xaccff0`), and a field is cut at its next comma, so text fields must
//!   not contain one.
//! * Every page starts with a page-specific run of header lines and then
//!   exactly as many record lines as the header's count says, at most 100.
//!   Fewer lines than the count is an error (`-5`, `0xacd730`).
//! * Each record is checked as it is parsed and a failed check fails the whole
//!   page: text lengths, and for the player and group rankings that the
//!   played count equals the sum of the three result counts and the longest
//!   streak does not exceed the first of them. The individual rules are with
//!   [`players`], [`groups`], [`board`] and [`invites`] below.
//!
//! An earlier version of this module answered HTML. The player ranking's
//! parser reads ten header lines, so an HTML page failed it ("An error has
//! occurred"), and the board's reads one number, which `<html>...` parses as
//! zero: a board with no rows.
//!
//! What each field *means* on screen is not established: the parsers store
//! values and the code that draws them was only followed far enough to see
//! that points are 0 to 1000 (the accessors reject more), that the first of
//! the three result counts is wins (`wins * 3 + draws` is computed from them
//! for the cup table) and that a rank of 1 is special-cased. The player
//! ranking's value columns are the exception: which record field each draws
//! is read (see [`players`]). Field roles below are labelled **chosen** where
//! they rest on nothing more.
//!
//! Points are the fixed-binary profile's own scale
//! (`pes_world::records::PlayerStats::fixed_points`), so the ranking agrees
//! with what the game shows on a profile.

use std::collections::HashMap;

use pes_storage_sqlite::SqliteStorage;
use pes_world::ids::ProfileId;
use pes_world::records::{division_thresholds, PlayerStats};

/// Where the pages are served, under the web panel.
pub const PREFIX: &str = "/ranking/";

/// What PES5 puts in front of [`PREFIX`].
pub const PES5_PREFIX: &str = "/pes5ec";

/// Where PES5 asks for one player's page (READ, `0xb18070` and the request
/// table at `0xb18104`).
pub const PES5_PLAYER_INFO_PATH: &str = "/pes5ec/pinfo/send_player_info.html";

/// A week, for the weekly rankings.
const WEEK: i64 = 7 * 24 * 60 * 60;

/// Rows a page carries when the client's own `records=` is absent or zero,
/// and at most. The client's parsers cap a count at 100 (`0xacd3f0`,
/// `0xacdc70`), and its record buffers hold no more.
const SHOWN: usize = 100;

/// The most body bytes sent. The client reads headers and body into `0xb000`
/// (45056) bytes and fails when they fill it (observed, `0xacd0d0`); this
/// leaves room for the status line and headers.
const BODY_BUDGET: usize = 40_000;

/// A name field's longest length: the parsers accept 1 to 48 bytes
/// (observed, `0xacd900`, `0xacdf30`).
const NAME_MAX: usize = 48;

/// A comment field's longest length: 256 bytes (observed, `0xacdf30`).
const COMMENT_MAX: usize = 256;

/// A page's own `from`/`records` pair, read from the client's POST body.
///
/// **Observed** field names, read from the client's image: the player
/// ranking body is `type=%d&division=%d&from=%d&records=%d&pid=%d&flag=%d`
/// (built at `0xace830`), the group ranking body
/// `type=%d&from=%d&records=%d&gid=%d&flag=%d` (`0xace8e0`), the group board
/// `pid=%d&from=%d&records=%d` (`0xace950`), and the invite list
/// `from=%d&records=%d` (`0xace980`). All four share `from` and `records`.
struct Page {
    from: usize,
    records: usize,
}

impl Page {
    fn parse(query: &HashMap<String, String>) -> Self {
        let get = |k: &str| query.get(k).and_then(|v| v.parse::<usize>().ok());
        let records = get("records")
            .filter(|&n| n > 0)
            .map(|n| n.min(SHOWN))
            .unwrap_or(SHOWN);
        Self {
            from: get("from").unwrap_or(0),
            records,
        }
    }

    /// Where the page starts in `len` rows. A start at or past the end falls
    /// back to the first row: a page with no records makes the client show
    /// its empty-ranking state (observed: count 0 and "Rankings have yet to
    /// be determined"), and nothing read from the client says what a start
    /// past the end should mean (chosen).
    fn start(&self, len: usize) -> usize {
        if self.from >= len {
            0
        } else {
            self.from
        }
    }

    fn slice<'a, T>(&self, rows: &'a [T]) -> &'a [T] {
        let start = self.start(rows.len());
        let end = (start + self.records).min(rows.len());
        &rows[start..end]
    }
}

/// One text field: cut to `max` bytes at a character boundary, with the
/// characters the client's field splitter would misread (the comma, line
/// breaks, other control characters) replaced by spaces.
fn text(value: &str, max: usize) -> String {
    let mut out = String::new();
    for c in value.chars() {
        let c = if c == ',' || c.is_control() { ' ' } else { c };
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    out
}

/// A name field. The client requires at least one byte, which is also the
/// only way a line can avoid being empty.
fn name_field(value: &str) -> String {
    let t = text(value, NAME_MAX);
    if t.trim().is_empty() {
        "-".into()
    } else {
        t
    }
}

/// `YYYY/MM/DD HH:MM:SS` for a Unix time, the shape every time field is read
/// in. **Observed**: the client's date reader (`0xa92a40`) takes fixed
/// character positions (year 0-3, month 5-6, day 8-9, hour 11-12, minute
/// 14-15, second 17-18), converts through a Unix time with a zone offset and
/// formats it back (`0xa94590`, `0xa92b70`: `%4.4d/%2.2d/%2.2d %2.2d:%2.2d:%2.2d`),
/// then splits that on any non-digit (`0xaab3f0`, under 20 bytes). A string
/// that is not in this shape reads as hour 0, minute 0.
fn stamp(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    // Civil-from-days, the proleptic Gregorian calendar.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}/{month:02}/{day:02} {:02}:{:02}:{:02}",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

/// Titles whose players these pages list: the PES6 client and the WE2007
/// build of the same game (chosen: the two share the exe lineage and the
/// URL list; nothing else reads these pages).
const TITLES: [pes_proto::Title; 2] = [pes_proto::Title::Pes6, pes_proto::Title::We2007];

/// Titles whose players PES5's own page lists: the pool PES5 ranks in
/// (`pes_world::records::ranking_pool`).
const PES5_TITLES: [pes_proto::Title; 3] = [
    pes_proto::Title::Pes5,
    pes_proto::Title::We9,
    pes_proto::Title::We9Le,
];

/// Profiles tagged (`Event::ProfileTitled`) with one of [`TITLES`]. Profile
/// ids are one counter across every title served, so without this a PES6
/// ranking lists PES 2013 and PES 2021 players. A profile not yet tagged is
/// left out until its player next selects it.
fn scope(storage: &SqliteStorage) -> std::collections::HashSet<ProfileId> {
    scope_of(storage, &TITLES)
}

fn scope_of(
    storage: &SqliteStorage,
    titles: &[pes_proto::Title],
) -> std::collections::HashSet<ProfileId> {
    storage
        .profile_titles()
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, t)| titles.iter().any(|x| x.as_str() == t))
        .map(|(p, _)| ProfileId(p))
        .collect()
}

/// The page called `name`, as the body of the reply, or `None` for a name that
/// is not one of `pes_service_gate::binary::RANKING_PAGES`.
///
/// `query` is the client's own POST body (or a browser's query string),
/// parsed as `key=value` pairs; see [`Page`] for which keys each page sends.
#[cfg(test)]
pub fn page(
    storage: &SqliteStorage,
    name: &str,
    query: &HashMap<String, String>,
    now: i64,
) -> Option<String> {
    page_ranked(
        storage,
        name,
        query,
        now,
        pes_world::records::RankTies::default(),
    )
}

/// [`page`], ranking players who share a rank under `ties`.
pub fn page_ranked(
    storage: &SqliteStorage,
    name: &str,
    query: &HashMap<String, String>,
    now: i64,
    ties: pes_world::records::RankTies,
) -> Option<String> {
    let page = Page::parse(query);
    let number = |k: &str| query.get(k).and_then(|v| v.parse::<i32>().ok());
    let division = query
        .get("division")
        .and_then(|v| v.parse::<u8>().ok())
        .filter(|&d| d < ALL_DIVISIONS);
    // `type` 8 to 15 is the weekly band of the getrank request; see
    // [`WEEKLY_TYPES`].
    let window = match number("type") {
        Some(t) if WEEKLY_TYPES.contains(&t) => Some(now - WEEK),
        _ => None,
    };
    Some(match name {
        "we10getrank.html" => players(
            storage,
            window,
            Layout::Getrank,
            division,
            number("pid"),
            &page,
            now,
            ties,
        ),
        // PES5 asks for no weekly band; every `type` is the whole record.
        "we9getrank.html" => players(
            storage,
            None,
            Layout::Pes5,
            division,
            number("pid"),
            &page,
            now,
            ties,
        ),
        "we10RankingWeek.html" => players(
            storage,
            Some(now - WEEK),
            Layout::Week,
            division,
            number("pid"),
            &page,
            now,
            ties,
        ),
        "we10getgrprank.html" => groups(storage, None, number("gid"), &page, now),
        "we10GrpRankingWeek.html" => groups(storage, Some(now - WEEK), number("gid"), &page, now),
        "we10RankingCup.html" => cup(storage, query, number("evid"), number("pid"), now),
        "we9RankingCup.html" => pes5_cup(),
        "we9RankingGoal.html" => pes5_scorers("Goals"),
        "we9RankingAss.html" => pes5_scorers("Assists"),
        "we10getgrpboard.html" => board(storage, now, &page),
        "we10getgrpinvitelist.html" => invites(storage, &page),
        _ => return None,
    })
}

/// Join lines with the newline the client splits on.
fn lines(parts: impl IntoIterator<Item = String>) -> String {
    let mut out = String::new();
    for p in parts {
        out.push_str(&p);
        out.push_str("\r\n");
    }
    out
}

/// Keep records while they fit the body budget, so an over-long page is a
/// shorter one and not the client's buffer-full error. The count in the
/// header is taken from what is kept.
fn fit(records: Vec<String>, header_reserve: usize) -> Vec<String> {
    fit_in(records, header_reserve, BODY_BUDGET)
}

fn fit_in(records: Vec<String>, header_reserve: usize, budget: usize) -> Vec<String> {
    let mut used = header_reserve;
    records
        .into_iter()
        .take(SHOWN)
        .take_while(|r| {
            used += r.len() + 2;
            used <= budget
        })
        .collect()
}

/// Every player's record, whole or counted from matches since `since`.
fn records(storage: &SqliteStorage, since: Option<i64>) -> HashMap<ProfileId, PlayerStats> {
    records_of(storage, since, &TITLES)
}

fn records_of(
    storage: &SqliteStorage,
    since: Option<i64>,
    titles: &[pes_proto::Title],
) -> HashMap<ProfileId, PlayerStats> {
    let scope = scope_of(storage, titles);
    let out: std::collections::HashSet<i32> = storage
        .unranked_profiles()
        .unwrap_or_default()
        .into_iter()
        .collect();
    let mut all = records_all(storage, since);
    all.retain(|p, _| scope.contains(p) && !out.contains(&p.get()));
    all
}

fn records_all(storage: &SqliteStorage, since: Option<i64>) -> HashMap<ProfileId, PlayerStats> {
    match since {
        None => storage
            .all_profile_stats()
            .unwrap_or_default()
            .into_iter()
            .map(|(p, s)| (ProfileId(p), s))
            .collect(),
        Some(since) => {
            let mut stats: HashMap<ProfileId, PlayerStats> = HashMap::new();
            for m in storage.recent_matches(usize::MAX >> 1).unwrap_or_default() {
                if m.date < since {
                    continue;
                }
                for p in [m.home.profile, m.away.profile] {
                    stats.entry(p).or_default().apply(&m, p);
                }
            }
            stats
        }
    }
}

#[allow(dead_code)] // used by tests only
fn names(storage: &SqliteStorage) -> HashMap<ProfileId, String> {
    names_of(storage, &TITLES)
}

fn names_of(storage: &SqliteStorage, titles: &[pes_proto::Title]) -> HashMap<ProfileId, String> {
    let scope = scope_of(storage, titles);
    storage
        .all_profiles()
        .unwrap_or_default()
        .into_iter()
        .map(|(p, n)| (ProfileId(p), n))
        .filter(|(p, _)| scope.contains(p))
        .collect()
}

/// Result counts as the client stores them (16 bits each), with the played
/// count derived from the clamped values: the client fails a record whose
/// played count is not exactly their sum (observed, `0xacd900`).
fn results(won: u32, drawn: u32, lost: u32) -> (u16, u16, u16, u32) {
    let c = |v: u32| v.min(u32::from(u16::MAX)) as u16;
    let (w, d, l) = (c(won), c(drawn), c(lost));
    (w, d, l, u32::from(w) + u32::from(d) + u32::from(l))
}

/// 1-based ranks with ties sharing the first place's rank, under `ties`.
fn rank_all(rows: &[(ProfileId, PlayerStats)], ties: pes_world::records::RankTies) -> Vec<usize> {
    let mut out = Vec::with_capacity(rows.len());
    let mut rank = 1;
    let mut last = None;
    for (i, (_, s)) in rows.iter().enumerate() {
        let key = ties.key(s);
        if last != Some(key) {
            rank = i + 1;
            last = Some(key);
        }
        out.push(rank);
    }
    out
}

/// The `division` a getrank request sends for every division. **Read**: the
/// screen's division index goes through the table at `0xe85810`
/// (`0xaeafe0`), which maps index 0 to 5, 1 to 4, and so on to 5 to 0; the
/// Overall and Weekly Rankings screens sent 5 (observed, 2026-10-04). The
/// other five values are the record's own 0 to 4 division, 4 the top
/// (`0xaeb370` returns 4 for the highest threshold), which is
/// [`division_of`]'s numbering.
const ALL_DIVISIONS: u8 = 5;

/// The getrank `type` values that ask for the last week. **Read**: the type
/// comes from a table at `0xe857b0` of eight rows `(key, a, b)` with
/// `b = a + 8`; `0xad0800` sends the `a` column (0 to 7) and `0xad0900` the
/// `b` column (8 to 15). **Observed** (2026-10-04, one session): Overall
/// Rankings sent `type=6` and Weekly Rankings `type=8`, both to
/// `we10getrank.html`, so both are parsed by the ten-line header and the
/// 88-byte record below. That the `b` band means "last week" is
/// **inferred** from that one pair of requests; what the low three bits
/// select is not read.
const WEEKLY_TYPES: std::ops::RangeInclusive<i32> = 8..=15;

/// Which of the two player-ranking parsers a page is written for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// `we10getrank.html`: ten header lines (`0xacda60`), 88-byte records
    /// (`0xacd900`).
    Getrank,
    /// `we10RankingWeek.html`: three header lines (`0xacde20`), 72-byte
    /// records (`0xacdce0`).
    Week,
    /// PES5's `we9getrank.html`; see [`PES5_BODY_BUDGET`] for the page.
    Pes5,
}

// PES5's player ranking, READ from `pes5.exe` (2026-10-06). The request is
// `POST http://pes5web.winning-eleven.net/pes5ec/ranking/we9getrank.html`
// (`0x840609`; the host, `/pes5ec/` and the page are three strings at
// `0xb18054`, `0xb18070`, `0xb1807c`) with the body
// `type=%d&division=%d&from=%d&records=%d&pid=%d` (`0x8404ce`, records at
// most 100). The reply shares PES6's shape with a smaller record:
//
// * Headers and body together must fit `0x2800` bytes (`0x8408d0` fails
//   past it), the status line must carry 200, and lines end at `\n`
//   (`0x83f460`; empty lines are skipped).
// * Ten header lines, one parser each from the table at `0xaed20c`: a
//   filler (`0x4751d0` reads nothing), `count/total` (`0x83f610`), a date of
//   at most 31 bytes read as six numbers (`0x83f690`, `0x4c39f0`), four
//   division thresholds (`0x83f6d0`; `0x4c3da0` gives a record the division
//   icon its points reach), five lines of three numbers (`0x83f750`; the
//   forecast's boundaries, see [`PES5_FORECAST_LINES`]), and the player's
//   own row of four fields, a name and three numbers (`0x83f840`: the
//   forecast reads the points at `+0x6c` and the division at `+0x70`, READ
//   `0x4d2cb0`; the fourth, sent as the rank, is read by nothing).
// * Then exactly `count` records (`0x840800` reads that many and fails on
//   fewer, into 100 slots), ten comma-separated fields each (`0x83f550`,
//   split with `strtok`, so no field may be empty): rank and profile id
//   (i32, getters `0x4c3ca0`, `0x4c3d50`), the name (into 16 bytes,
//   `0x4c3cf0`), points (i32, `0x4c3eb0`, compared to the thresholds),
//   played (i32, `0x4c3ff0`), wins, draws and losses (u16, `0x4c3f00` to
//   `0x4c3fa0`; `0x4c4040` divides by their sum for the win ratio), a u16
//   (`0x4c40c0`, sent as the longest win streak after PES6's record), and a
//   u16 division shown only on the all-divisions list (`0x4c3e30`, when the
//   request's division is 5).

/// PES5's receive buffer is `0x2800` bytes for headers and body (READ,
/// `0x8408d0`); this leaves room for the status line and headers.
const PES5_BODY_BUDGET: usize = 9_000;

/// The third numbers of `we9getrank.html`'s five three-number header lines,
/// which are the promotion/relegation forecast's boundaries.
///
/// READ (`pes5.exe`): `0x83f750` stores each line's three numbers at `+0x1c`,
/// `+0x28`, `+0x34`, `+0x40` and `+0x4c` of the page's header; the only code
/// that reads them is `0x4d2cb0`, which hands the forecast screen the third
/// number of lines 5, 4, 3 and 2 as a descending table `T[0..4]` with
/// `T[4] = 0`, and the own row's points and division (`+0x6c`, `+0x70`,
/// slot `4 - division`). With ten or more games played (the player's own
/// record on the page), `0x4d1ff0` predicts the highest slot `i` (from 3 up
/// to 1) whose `T[i]` the points do not exceed, else slot 0; `0x4d23b0`
/// shows promotion when the points exceed `T[slot]` (always in the bottom
/// slot) and relegation when they do not exceed `T[slot + 1]`; `0x4d2030`
/// places the player on a bar between the two edges of the band, raising
/// `T[0]` to the points when they are higher; `0x4d21a0` draws `T[0..3]` as
/// the boundary points. Lines 1's numbers and the first two of every line
/// are read by nothing.
///
/// So `T[1..3]` are the points above which a player is in division 4, 3 and
/// 2: one below this server's thresholds (`pes_world::model::division_of`:
/// 750, 600, 450), so "more than" is "at least" there. `T[0]` is the top of
/// the scale, the points cap (CHOSEN). The client has no edge between
/// division 1 and Amateur (`T[4]` is always 0), so a player under 250
/// points with ten games is forecast division 1 where this server keeps
/// them in Amateur.
const PES5_FORECAST_LINES: [u32; 5] = [0, 449, 599, 749, 1000];

/// PES5's record and own-row names land in 16-byte fields (READ, `0x4c3cf0`
/// cuts the record's at 16).
const PES5_NAME_MAX: usize = 16;

/// The ranked list: `we10getrank.html` (both the Overall and the Weekly
/// Rankings screens, told apart by `window`), and `we10RankingWeek.html`.
///
/// Getrank header (`0xacda60`; its ten lines are driven by the table at
/// `0xbb4e20`, one parser per line, read in this order): a filler line (its
/// parser, `0x970490`, is `xor eax,eax; ret`, so the text is never read),
/// `count/total` (`0xacd3f0`: the count, clamped to 0 to 100, is how many
/// record lines the client then reads, and the total is kept for the screen's
/// player count, read back by `0xaeb110`; `0xaeb1e0` returns the number of
/// records actually parsed), the "info as of"
/// time as a date string (`0xaeb070` and `0xaeb0c0` read its hour and minute;
/// a string that is not a date reads as 0:00, which is what the client showed
/// for the text "Ranking"), four ascending thresholds (`250,450,600,750`,
/// the divisions' own; `0xaeb370` compares each record's field 9 against them
/// to pick a division icon), five `a,b,c` lines (chosen zero; the
/// parser stores three numbers each at `0xacd480`; none of the screen's
/// native getters, `0xaeb010` to `0xaeb8a0`, reads them, so what they are is
/// left to the screen's script data, which is not in the executable), the
/// requesting player's own row
/// `name,points,division,division,rank` (`0xacd580`; the two divisions and
/// the points are range-checked, 0 to 4 and 0 to 1000), then the records.
/// Week header (`0xacde20`): the period's start and end as dates
/// (`0xaeb820`, `0xaeb860`) and the count.
///
/// Record, twelve comma-separated fields. **Read**, where each lands
/// (`0xacd900` for getrank, `0xacdce0` for the week page) and which cell
/// draws it:
///
/// | Field | Getrank | Week | Sent |
/// |-|-|-|-|
/// | 0 | `+0x00` rank | `+0x08` | rank |
/// | 1 | `+0x04` | `+0x0c` | profile id |
/// | 2 | `+0x24` name, 1 to 48 bytes | `+0x14` | name |
/// | 3 | `+0x08` u32, drawn by `0xad7900` | `+0x10` | points |
/// | 4 | `+0x0c` played, must be 5 + 6 + 7 | checked | played |
/// | 5, 6, 7 | `+0x10`..`+0x18` | `+0x02`..`+0x06` | wins, draws, losses |
/// | 8 | `+0x1c` u16, at most field 5 | checked | longest win streak |
/// | 9 | `+0x22` u16, 0 to 1000, drawn by `0xad77d0` | division, under 5 | see below |
/// | 10 | `+0x1e` u16, 0 to 1000, no getter | 0 to 1000, not kept | points |
/// | 11 | `+0x20` division, under 5 | 0 to 1000, not kept | see below |
///
/// The getrank list draws one value column from two column sets at
/// `0xe85498`: cell id `0x24` is `0xad77d0` (field 9) in the first set,
/// beside wins, draws and losses, and `0xad7900` (field 3) in the second,
/// beside played, win ratio and streak (`0xad7a90` picks the set). Observed
/// on a retail client (2026-10-04): the column headed Rating showed field 9
/// and the one headed Points showed field 3. So field 9 is the rating and
/// field 3 the points. Field 9 is also what `0xaeb370` compares against the
/// header's thresholds for the division icon; that the icon then follows
/// the rating is a consequence, not a choice (the thresholds stay the points
/// thresholds, chosen: nothing read gives rating thresholds).
#[allow(clippy::too_many_arguments)] // one argument per query parameter of the page
fn players(
    storage: &SqliteStorage,
    window: Option<i64>,
    layout: Layout,
    division: Option<u8>,
    pid: Option<i32>,
    page: &Page,
    now: i64,
    ties: pes_world::records::RankTies,
) -> String {
    let titles: &[pes_proto::Title] = if layout == Layout::Pes5 {
        &PES5_TITLES
    } else {
        &TITLES
    };
    let names = names_of(storage, titles);
    // Rating and division belong to the player, not to the period: they come
    // from the whole record even on a weekly page.
    let whole = records_of(storage, None, titles);
    let lifetime = |p: &ProfileId| whole.get(p).cloned().unwrap_or_default();
    let in_window = match window {
        None => whole.clone(),
        Some(since) => records_of(storage, Some(since), titles),
    };
    let name_of = |p: &ProfileId| {
        let n = names.get(p).map(String::as_str).unwrap_or("?");
        if layout == Layout::Pes5 {
            name_field(&text(n, PES5_NAME_MAX))
        } else {
            name_field(n)
        }
    };
    let everyone: Vec<(ProfileId, PlayerStats)> = in_window
        .into_iter()
        .filter(|(_, s)| s.played > 0)
        .collect();
    let mut rows: Vec<(ProfileId, PlayerStats)> = match division {
        Some(d) => everyone
            .into_iter()
            .filter(|(p, _)| lifetime(p).fixed_division().min(4) == d)
            .collect(),
        None => everyone,
    };
    rows.sort_by_key(|(p, s)| (std::cmp::Reverse((s.fixed_points(), s.play_seconds)), p.0));
    let ranked = rank_all(&rows, ties);
    let total = rows.len();
    let first = page.start(rows.len());

    let records: Vec<String> = page
        .slice(&rows)
        .iter()
        .enumerate()
        .map(|(i, (p, s))| {
            let rank = ranked[first + i];
            let points = s.fixed_points().min(1000);
            let all_time = lifetime(p);
            let rating = all_time.current_rating().min(1000);
            let div = all_time.fixed_division().min(4);
            let (w, d, l, played) = results(s.won, s.drawn, s.lost);
            let streak = s.best_win_streak.min(u32::from(w));
            let who = name_of(p);
            let tail = match layout {
                Layout::Getrank => format!("{rating},{points},{div}"),
                Layout::Week => format!("{div},{points},{points}"),
                Layout::Pes5 => format!("{div}"),
            };
            format!(
                "{rank},{},{who},{points},{played},{w},{d},{l},{streak},{tail}",
                p.0
            )
        })
        .collect();
    let kept = if layout == Layout::Pes5 {
        fit_in(records, 512, PES5_BODY_BUDGET)
    } else {
        fit(records, 512)
    };
    let n = kept.len();

    let head: Vec<String> = match layout {
        Layout::Week => vec![stamp(now - WEEK), stamp(now), n.to_string()],
        Layout::Pes5 => {
            let me = pid
                .map(ProfileId)
                .and_then(|p| {
                    let pos = rows.iter().position(|(q, _)| *q == p)?;
                    names.get(&p)?;
                    let points = rows[pos].1.fixed_points().min(1000);
                    let div = lifetime(&p).fixed_division().min(4);
                    Some(format!("{},{points},{div},{}", name_of(&p), ranked[pos]))
                })
                .unwrap_or_else(|| "-,0,0,0".into());
            let mut h = vec![
                "0".to_string(),
                format!("{n}/{total}"),
                stamp(now),
                division_thresholds().map(|t| t.to_string()).join(","),
            ];
            h.extend(PES5_FORECAST_LINES.iter().map(|top| format!("0,0,{top}")));
            h.push(me);
            let mut body = String::new();
            for line in h.into_iter().chain(kept) {
                body.push_str(&line);
                body.push('\n');
            }
            return body;
        }
        Layout::Getrank => {
            let me = pid
                .map(ProfileId)
                .and_then(|p| {
                    let pos = rows.iter().position(|(q, _)| *q == p)?;
                    let points = rows[pos].1.fixed_points().min(1000);
                    let div = lifetime(&p).fixed_division().min(4);
                    Some(format!(
                        "{},{points},{div},{div},{}",
                        name_field(names.get(&p)?),
                        ranked[pos]
                    ))
                })
                .unwrap_or_else(|| "-,0,0,0,0".into());
            let mut h = vec![
                "0".to_string(),
                format!("{n}/{total}"),
                stamp(now),
                division_thresholds().map(|t| t.to_string()).join(","),
            ];
            h.extend(std::iter::repeat_n("0,0,0".to_string(), 5));
            h.push(me);
            h
        }
    };
    lines(head.into_iter().chain(kept))
}

struct GroupRow {
    id: i32,
    name: String,
    comment: String,
    recruit_comment: String,
    recruiting: bool,
    owner: u32,
    members: usize,
    points: u32,
    won: u32,
    drawn: u32,
    lost: u32,
}

/// Every group with its members' results summed, best first. The client
/// rejects a group's points field above 1000, so a group carries the mean of
/// its members' points, which is on the same scale (chosen).
fn group_rows(storage: &SqliteStorage, since: Option<i64>) -> Vec<GroupRow> {
    let stats = records(storage, since);
    let scoped = scope(storage);
    let owners: HashMap<u32, Vec<ProfileId>> = storage
        .all_profile_owners()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| scoped.contains(&ProfileId(p.profile)))
        .fold(HashMap::new(), |mut m, p| {
            m.entry(p.user).or_default().push(ProfileId(p.profile));
            m
        });
    let members = storage.all_group_members().unwrap_or_default();
    let mut rows: Vec<GroupRow> = storage
        .all_groups()
        .unwrap_or_default()
        .into_iter()
        .filter(|g| owners.contains_key(&g.owner))
        .map(|g| {
            let accounts: Vec<u32> = members
                .iter()
                .filter(|(gid, _, _)| *gid == g.group)
                .map(|(_, u, _)| *u)
                .collect();
            let mut row = GroupRow {
                id: g.group,
                name: g.name,
                comment: g.comment,
                recruit_comment: g.recruit_comment,
                recruiting: g.recruiting != 0,
                owner: g.owner,
                members: accounts.len(),
                points: 0,
                won: 0,
                drawn: 0,
                lost: 0,
            };
            let mut counted = 0u32;
            for s in accounts
                .iter()
                .flat_map(|u| owners.get(u).into_iter().flatten())
                .filter_map(|p| stats.get(p))
            {
                row.points += s.fixed_points();
                row.won += s.won;
                row.drawn += s.drawn;
                row.lost += s.lost;
                counted += 1;
            }
            row.points = row.points.checked_div(counted).map_or(0, |p| p.min(1000));
            row
        })
        .collect();
    rows.sort_by(|a, b| b.points.cmp(&a.points).then_with(|| a.name.cmp(&b.name)));
    rows
}

/// The group ranking: `we10getgrprank.html` for all time,
/// `we10GrpRankingWeek.html` for the last week.
///
/// All time (`0xace080`): a filler line, `count/total`, a date (inferred by
/// analogy with the player ranking, whose header parser is the same), the
/// asking group's own `name,rank` (`0xacde70`), then records. Weekly
/// (`0xace230`): the period's start and end as dates and the count.
///
/// Record (`0xacdf30`, `0xace120`): rank, group id (chosen), name, points,
/// played, wins, draws, losses, members (chosen), a 0 to 1000 field (points
/// again, chosen), and for the all-time page a comment of up to 256 bytes.
/// Played must equal the sum of the three results, as for players.
fn groups(
    storage: &SqliteStorage,
    since: Option<i64>,
    gid: Option<i32>,
    page: &Page,
    now: i64,
) -> String {
    let rows = group_rows(storage, since);
    let weekly = since.is_some();
    let total = rows.len();
    let first = page.start(rows.len());
    let kept = fit(
        page.slice(&rows)
            .iter()
            .enumerate()
            .map(|(i, g)| {
                let (w, d, l, played) = results(g.won, g.drawn, g.lost);
                let base = format!(
                    "{},{},{},{},{played},{w},{d},{l},{},{}",
                    first + i + 1,
                    g.id,
                    name_field(&g.name),
                    g.points,
                    g.members,
                    g.points
                );
                if weekly {
                    base
                } else {
                    format!("{base},{}", text(&g.comment, COMMENT_MAX))
                }
            })
            .collect(),
        512,
    );
    let n = kept.len();
    let head: Vec<String> = if weekly {
        vec![stamp(now - WEEK), stamp(now), n.to_string()]
    } else {
        let own = gid
            .and_then(|g| rows.iter().position(|r| r.id == g))
            .map(|pos| format!("{},{}", name_field(&rows[pos].name), pos + 1))
            .unwrap_or_else(|| "-,0".into());
        vec!["0".into(), format!("{n}/{total}"), stamp(now), own]
    };
    lines(head.into_iter().chain(kept))
}

/// Most records the cup page sends (READ, `0xacdc40` clamps the count to
/// 100).
const CUP_RECORDS_MAX: usize = 100;

/// The cup page: a PES6 Competition's qualifying table (READ, parser
/// `0xacdc40`, body `evid=%d&limit=%d&offset=%d&pid=%d&flag=%d` from
/// `0xace870`; `docs/pes6-competition.md`, "The Ranking fetch"). The header is
/// `count/total`, a date and `a/b` with `a` the asker's rank (0 when absent)
/// and `b` the entrants; then one line per entrant of 13
/// comma-separated fields: rank, profile id, name, three u16 (zero, meaning
/// not read), wins, losses, draws, goals for, goals against, a u32 and a u16
/// (zero, meaning not read). The client derives played, points and goal
/// difference itself. `evid` names the competition; one that names none
/// falls back to the asker's (CHOSEN, since which id the client sends is not
/// observed).
///
/// The second line is stored as a title (`0xacd800`, at most 31 bytes) but the
/// client only reads it as the "Info as of" date, and for the player's own
/// competition it gates the whole page (READ): `0xaafe30` parses it
/// (`0xaab3f0`, under 20 bytes, up to six integers split on any separator),
/// builds a time with `mktime` (`0xaafd80`) and reports "ready" only when that
/// time is at least 900 s after the competition's start from the `0x9202`
/// detail (`0xa88640`, the u32 at record `+4`). Not ready makes the row count
/// (`0xab0520`) and the total (`0xaaff40`, the list object's `+0x1c`) read 0,
/// and a zero total makes the list view raise "Rankings have yet to be
/// determined" (`0xad0b90` state 0 to 1, dialog `0x1fb000d` from `0xad0b40`).
/// A title that is not a date fails `mktime` (-1) and is never ready. The
/// date is the request time (CHOSEN). The gate takes the month as zero-based
/// (`tm_mon` is the second integer unadjusted), so it lands a month late
/// against the real clock and is satisfied from the start on (INFERRED).
fn cup(
    storage: &SqliteStorage,
    query: &HashMap<String, String>,
    evid: Option<i32>,
    pid: Option<i32>,
    now: i64,
) -> String {
    let get = |k: &str| query.get(k).and_then(|v| v.parse::<usize>().ok());
    let limit = get("limit")
        .filter(|&n| n > 0)
        .unwrap_or(CUP_RECORDS_MAX)
        .min(CUP_RECORDS_MAX);
    let offset = get("offset").unwrap_or(0);
    // This page is PES 2013's; another title's copy of the same cup is not
    // its table.
    let records: Vec<_> = storage
        .all_competitions()
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.title() == Some(pes_proto::Title::Pes2013))
        .collect();
    let me = pid.map(pes_world::ids::ProfileId);
    let record = records
        .iter()
        .find(|r| evid.is_some_and(|e| e > 0 && r.compe == e as u32))
        .or_else(|| {
            records
                .iter()
                .find(|r| me.is_some_and(|p| r.entrant(p).is_some()))
        });
    let Some(record) = record else {
        return lines(["0/0".to_string(), stamp(now), "0/0".to_string()]);
    };
    let table = record.qualifying_table();
    let mine = me
        .and_then(|p| table.iter().find(|r| r.profile == p))
        .map_or(0, |r| r.rank);
    let shown: Vec<_> = table.iter().skip(offset).take(limit).collect();
    let mut out = vec![
        format!("{}/{}", shown.len(), table.len()),
        stamp(now),
        format!("{mine}/{}", table.len()),
    ];
    for r in shown {
        out.push(format!(
            "{},{},{},0,0,0,{},{},{},{},{},0,0",
            r.rank,
            r.profile.get(),
            name_field(&r.name),
            r.won.min(99),
            r.lost.min(99),
            r.drawn.min(99),
            r.goals_for.min(999),
            r.goals_against.min(999),
        ));
    }
    lines(out)
}

// PES5's other four pages, READ from `pes5.exe` (2026-10-06): the request
// table at `0xb18104` names `ranking/we9RankingCup.html`,
// `ranking/we9RankingGoal.html`, `ranking/we9RankingAss.html` and
// `pinfo/send_player_info.html` beside `we9getrank.html`, with the bodies
// `evid=%d&limit=%d&offset=%d&pid=%d`, `evid=%d&offset=0&limit=%d` (twice)
// and `player_id=%d` (`0x840430`), parsed by `0x83fc10`, `0x83ff90` (twice)
// and `0x840110`. Nothing in the client asks for them: its one ranking
// request object (`0x4c4300`, kept at `0xfb93b8`) is made with kind 5 and
// set to kind 0, `we9getrank.html`, by its only request builder (`0x4c4b80`,
// `0x4c4c2e`); the two other slots for one (`0xfb93bc`) are only ever
// cleared (`0x48bae6`). So no screen draws these pages and what their
// fields mean is not read. They are served in the parsers' shape so a
// client that does ask gets a page it takes.

/// Bytes the parsers copy a page's title line into: 32 zeroed bytes
/// (`0x83f960`, `0x83fd90`), so at most 31.
const PES5_PAGE_TITLE_MAX: usize = 31;

/// `we9RankingCup.html` (`0x83fc10`): a first line read by nothing, `a/b`
/// (`0x83f960`: `a` above 100 fails the page), a title of at most 31 bytes,
/// then records to the end of the body, ten comma-separated fields each
/// (`0x83fa30`: two i32, a name, four u16, three i32). Empty (CHOSEN): this
/// server runs no PES5 events.
fn pes5_cup() -> String {
    pes5_lines([
        "0".to_string(),
        "0/0".to_string(),
        text("Cup", PES5_PAGE_TITLE_MAX),
    ])
}

/// `we9RankingGoal.html` and `we9RankingAss.html` (`0x83ff90`): three
/// header lines (`0x83fd90`: the first read by nothing, the second a number,
/// the third a title of at most 31 bytes), then up to 100 records of six
/// fields (`0x83fe10`: two i32, a name, a u16, two i32). Empty (CHOSEN), as
/// [`pes5_cup`].
fn pes5_scorers(heading: &str) -> String {
    pes5_lines([
        "0".to_string(),
        "0".to_string(),
        text(heading, PES5_PAGE_TITLE_MAX),
    ])
}

/// Lines ended with the `\n` PES5 splits on.
fn pes5_lines(parts: impl IntoIterator<Item = String>) -> String {
    let mut out = String::new();
    for p in parts {
        out.push_str(&p);
        out.push('\n');
    }
    out
}

/// Fields of a `send_player_info.html` reply (`0x840110`: the whole body is
/// one comma-separated record and fails unless it has exactly this many).
const PES5_PLAYER_INFO_FIELDS: usize = 27;

/// PES5's `pinfo/send_player_info.html` for the `player_id` in the request:
/// the profile id (field 0, an i32, READ as the record's first word), the
/// name (field 1, copied into 17 bytes at `+0x4`, so at most 16), and the
/// other 25 fields (i32 and u16 numbers, and a final byte) as zero, because
/// nothing in the client reads them (see above; CHOSEN). An unknown id gets
/// id 0 and the name `-`.
pub fn pes5_player_info(storage: &SqliteStorage, query: &HashMap<String, String>) -> String {
    let id = query
        .get("player_id")
        .and_then(|v| v.trim().parse::<i32>().ok())
        .unwrap_or(0);
    let names = names_of(storage, &PES5_TITLES);
    let (id, name) = match names.get(&ProfileId(id)) {
        Some(n) => (id, name_field(&text(n, PES5_NAME_MAX))),
        None => (0, "-".to_string()),
    };
    let mut fields = vec![id.to_string(), name];
    fields.resize(PES5_PLAYER_INFO_FIELDS, "0".to_string());
    fields.join(",")
}

/// The group board, `we10getgrpboard.html` (`0xace440`): the count on a line
/// of its own, then records of thirteen fields (`0xace290`). Eight numbers, a
/// name and a second name (1 to 48 bytes each), two time fields (1 to 32
/// bytes, read as `YYYY/MM/DD HH:MM`), and a comment of up to 256 bytes.
///
/// One record per group. What the board is for on screen is not established;
/// the fields are filled as the group's listing (chosen): group id and
/// member count in the first two numbers, the group's name, its leader's
/// profile name, the time of this request twice (storage keeps no time for a
/// group) and the group's own comment.
fn board(storage: &SqliteStorage, now: i64, page: &Page) -> String {
    let leaders = leader_names(storage);
    let rows = group_rows(storage, None);
    let when = stamp(now);
    let kept = fit(
        page.slice(&rows)
            .iter()
            .map(|g| {
                let leader = leaders.get(&g.owner).map(String::as_str).unwrap_or("?");
                format!(
                    "{},{},0,0,0,0,0,0,{},{},{when},{when},{}",
                    g.id,
                    g.members,
                    name_field(&g.name),
                    name_field(leader),
                    text(&g.comment, COMMENT_MAX)
                )
            })
            .collect(),
        64,
    );
    lines(std::iter::once(kept.len().to_string()).chain(kept))
}

/// The first profile's name of each account, for a group's leader.
fn leader_names(storage: &SqliteStorage) -> HashMap<u32, String> {
    let mut out: HashMap<u32, String> = HashMap::new();
    let scoped = scope(storage);
    for p in storage
        .all_profile_owners()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| scoped.contains(&ProfileId(p.profile)))
    {
        out.entry(p.user).or_insert(p.name);
    }
    out
}

/// The groups that are recruiting, `we10getgrpinvitelist.html` (`0xace570`):
/// `count/total` on one line, then records of six fields (`0xace4a0`): group
/// id, name (1 to 48 bytes), three numbers and the recruiting message (up to
/// 256 bytes). The numbers are chosen: members, then two zeros.
fn invites(storage: &SqliteStorage, page: &Page) -> String {
    let rows: Vec<GroupRow> = group_rows(storage, None)
        .into_iter()
        .filter(|g| g.recruiting)
        .collect();
    let total = rows.len();
    let kept = fit(
        page.slice(&rows)
            .iter()
            .map(|g| {
                format!(
                    "{},{},{},0,0,{}",
                    g.id,
                    name_field(&g.name),
                    g.members,
                    text(&g.recruit_comment, COMMENT_MAX)
                )
            })
            .collect(),
        64,
    );
    lines(std::iter::once(format!("{}/{total}", kept.len())).chain(kept))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_storage::Storage as _;
    use pes_world::command::{Event, MatchEndReason};
    use pes_world::ids::{GroupId, MatchId, UserId};
    use pes_world::model::division_of;
    use pes_world::model::{Period, Side};
    use pes_world::records::{MatchRecord, MatchSide};

    fn side(profile: i32, goals: u8) -> MatchSide {
        MatchSide {
            profile: ProfileId(profile),
            name: format!("p{profile}"),
            team: None,
            goals: [goals, 0, 0, 0, 0],
            progress: None,
        }
    }

    fn played(id: u64, date: i64, home: i32, away: i32, goals: u8) -> Event {
        let record = MatchRecord {
            match_id: MatchId(id),
            date,
            home: side(home, goals),
            away: side(away, 0),
            winner: Some(Side::Home),
            reason: MatchEndReason::Normal,
            abandoned_by: None,
            last_period: Period::SecondHalf,
            duration: 600,
            started_at: 0,
            extras: Vec::new(),
            ranked: true,
            coop: None,
            season: 0,
            extra: None,
        };
        Event::MatchCompleted {
            match_id: MatchId(id),
            home: ProfileId(home),
            away: ProfileId(away),
            score: (goals, 0),
            record: Some(Box::new(record)),
        }
    }

    fn profile(id: i32, user: u32, name: &str) -> Event {
        Event::ProfileCreated {
            profile: ProfileId(id),
            user: UserId(user),
            name: name.into(),
            slot: 0,
        }
    }

    fn titled(id: i32, title: &str) -> Event {
        Event::ProfileTitled {
            profile: ProfileId(id),
            title: title.into(),
        }
    }

    /// Three players, two matches, and one recruiting group led by the first.
    fn populated() -> SqliteStorage {
        let mut db = SqliteStorage::in_memory().unwrap();
        db.apply(
            1,
            &[
                profile(1, 1, "winner"),
                profile(2, 2, "middle"),
                profile(3, 3, "loser, with a comma"),
                played(1, 1_000, 1, 2, 3),
                played(2, 1_000, 2, 3, 1),
                titled(1, "pes6"),
                titled(2, "pes6"),
                titled(3, "pes6"),
                Event::GroupCreated {
                    group: GroupId(7),
                    by: UserId(1),
                    name: "The Group".into(),
                },
                Event::GroupJoined {
                    group: GroupId(7),
                    user: UserId(2),
                },
                Event::GroupDetailsChanged {
                    group: GroupId(7),
                    name: None,
                    comment: "hello, world".into(),
                    recruiting: 1,
                    recruit_comment: "join, please".into(),
                },
                Event::CompetitionSaved {
                    title: pes_proto::Title::Pes2013.as_str().to_string(),
                    compe: 601,
                    record: Some({
                        let entrant = |id: i32, name: &str| pes_world::competition::Entrant {
                            profile: pes_world::ids::ProfileId(id),
                            name: name.into(),
                            team: Some(pes_world::competition::CompetitionTeam {
                                id: 52,
                                name: String::new(),
                                members: Vec::new(),
                            }),
                            out: false,
                            withdrawn: false,
                        };
                        let mut r = pes_world::competition::CompetitionRecord::new(601, 2)
                            .for_title(pes_proto::Title::Pes2013);
                        r.entrants = vec![entrant(1, "winner"), entrant(3, "loser, with a comma")];
                        r.qualifying.push(pes_world::competition::QualifyingMatch {
                            home: pes_world::ids::ProfileId(1),
                            away: pes_world::ids::ProfileId(3),
                            home_goals: 2,
                            away_goals: 1,
                            winner: Some(pes_world::ids::ProfileId(1)),
                        });
                        r
                    }),
                },
            ],
        )
        .unwrap();
        db
    }

    // What follows re-implements, from the client's parsers, what a reply
    // must satisfy to be accepted. It is the client's checks and not this
    // module's, so a reply that passes has passed them independently.

    fn client_lines(body: &str) -> Vec<&str> {
        body.split('\n')
            .map(|l| l.trim_end_matches('\r'))
            .filter(|l| !l.is_empty())
            .collect()
    }

    /// `FUN_00accff0`: cut at commas, at most `n` fields, and the client needs
    /// all `n`.
    fn fields(line: &str, n: usize, delim: char) -> Vec<&str> {
        let f: Vec<&str> = line.splitn(n + 1, delim).take(n).collect();
        assert!(f.len() >= n, "{n} fields wanted in {line:?}");
        f
    }

    fn num(s: &str) -> i64 {
        s.trim()
            .parse()
            .unwrap_or_else(|_| panic!("{s:?} is not a number"))
    }

    fn len_in(s: &str, lo: usize, hi: usize) {
        assert!(
            (lo..=hi).contains(&s.len()),
            "{s:?} is not {lo} to {hi} bytes"
        );
    }

    /// The client's date reader (`0xa92a40`): fixed positions, and the
    /// separators must sit where it looks.
    fn check_date(s: &str) {
        let b = s.as_bytes();
        assert!(
            b.len() == 19
                && b[4] == b'/'
                && b[7] == b'/'
                && b[10] == b' '
                && b[13] == b':'
                && b[16] == b':',
            "{s:?}"
        );
        for i in [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18] {
            assert!(b[i].is_ascii_digit(), "{s:?}");
        }
    }

    /// `0xacd3f0`: `count/total`, the count clamped to 100.
    fn count_over_total(line: &str) -> usize {
        let f = fields(line, 2, '/');
        num(f[0]).clamp(0, 100) as usize
    }

    /// The three results and total shared by the four ranking records.
    fn check_results(f: &[&str], played: usize, first: usize) {
        let (w, d, l) = (num(f[first]), num(f[first + 1]), num(f[first + 2]));
        assert_eq!(
            num(f[played]),
            w + d + l,
            "played is the sum of the results: {f:?}"
        );
    }

    /// Returns the number of records the client would read.
    fn accept(page_name: &str, body: &str) -> usize {
        let l = client_lines(body);
        let (count, mut at) = match page_name {
            "we10getrank.html" => {
                assert!(l.len() >= 10, "ten header lines: {body:?}");
                let c = count_over_total(l[1]);
                check_date(l[2]);
                for s in fields(l[3], 4, ',') {
                    num(s);
                }
                for line in &l[4..9] {
                    for s in fields(line, 3, ',') {
                        num(s);
                    }
                }
                let me = fields(l[9], 5, ',');
                len_in(me[0], 1, 48);
                assert!((0..=1000).contains(&num(me[1])));
                assert!(num(me[2]) < 5 && num(me[3]) < 5);
                (c, 10)
            }
            "we10RankingWeek.html" => {
                check_date(l[0]);
                check_date(l[1]);
                (num(l[2]).clamp(0, 100) as usize, 3)
            }
            "we10getgrprank.html" => {
                let c = count_over_total(l[1]);
                check_date(l[2]);
                let own = fields(l[3], 2, ',');
                len_in(own[0], 1, 48);
                num(own[1]);
                (c, 4)
            }
            "we10GrpRankingWeek.html" => {
                check_date(l[0]);
                check_date(l[1]);
                (num(l[2]).clamp(0, 100) as usize, 3)
            }
            "we10RankingCup.html" => {
                let c = count_over_total(l[0]);
                check_date(l[1]);
                fields(l[2], 2, '/');
                (c, 3)
            }
            "we10getgrpboard.html" => (num(l[0]).clamp(0, 100) as usize, 1),
            "we10getgrpinvitelist.html" => (count_over_total(l[0]), 1),
            other => panic!("{other}"),
        };
        for _ in 0..count {
            let line = *l
                .get(at)
                .expect("as many record lines as the header counts");
            at += 1;
            match page_name {
                "we10getrank.html" | "we10RankingWeek.html" => {
                    let f = fields(line, 12, ',');
                    len_in(f[2], 1, 48);
                    check_results(&f, 4, 5);
                    assert!(num(f[8]) <= num(f[5]), "streak within wins: {line}");
                    let (div, a, b) = if page_name == "we10getrank.html" {
                        (f[11], f[9], f[10])
                    } else {
                        (f[9], f[10], f[11])
                    };
                    assert!(num(div) < 5);
                    assert!((0..=1000).contains(&num(a)) && (0..=1000).contains(&num(b)));
                }
                "we10getgrprank.html" | "we10GrpRankingWeek.html" => {
                    let n = if page_name == "we10getgrprank.html" {
                        11
                    } else {
                        10
                    };
                    let f = fields(line, n, ',');
                    len_in(f[2], 1, 48);
                    check_results(&f, 4, 5);
                    assert!((0..=1000).contains(&num(f[9])));
                    if n == 11 {
                        len_in(f[10], 0, 256);
                    }
                }
                "we10RankingCup.html" => {
                    let f = fields(line, 13, ',');
                    len_in(f[2], 1, 48);
                    for i in [6, 7, 8] {
                        assert!(num(f[i]) < 100, "results under 100: {line}");
                    }
                    assert!(num(f[6]) + num(f[7]) + num(f[8]) < 100);
                    assert!(num(f[9]) < 1000 && num(f[10]) < 1000);
                }
                "we10getgrpboard.html" => {
                    let f = fields(line, 13, ',');
                    for s in &f[..8] {
                        num(s);
                    }
                    len_in(f[8], 1, 48);
                    len_in(f[9], 1, 48);
                    len_in(f[10], 1, 32);
                    len_in(f[11], 1, 32);
                    len_in(f[12], 0, 256);
                }
                "we10getgrpinvitelist.html" => {
                    let f = fields(line, 6, ',');
                    num(f[0]);
                    len_in(f[1], 1, 48);
                    for s in &f[2..5] {
                        num(s);
                    }
                    len_in(f[5], 0, 256);
                }
                _ => unreachable!(),
            }
        }
        count
    }

    const PAGES: [&str; 7] = [
        "we10getrank.html",
        "we10RankingWeek.html",
        "we10getgrprank.html",
        "we10GrpRankingWeek.html",
        "we10RankingCup.html",
        "we10getgrpboard.html",
        "we10getgrpinvitelist.html",
    ];

    #[test]
    fn equal_points_share_a_rank_under_the_points_rule_whatever_the_play_time() {
        use pes_world::records::RankTies;
        let won = |secs| PlayerStats {
            played: 1,
            won: 1,
            play_seconds: secs,
            ..Default::default()
        };
        let rows = vec![
            (ProfileId(1), won(600)),
            (ProfileId(2), won(300)),
            (
                ProfileId(3),
                PlayerStats {
                    played: 1,
                    lost: 1,
                    ..Default::default()
                },
            ),
        ];
        assert_eq!(rank_all(&rows, RankTies::PointsAndPlayTime), vec![1, 2, 3]);
        assert_eq!(rank_all(&rows, RankTies::Points), vec![1, 1, 3]);
    }

    #[test]
    fn every_page_is_accepted_by_the_clients_parser_with_no_data() {
        let db = SqliteStorage::in_memory().unwrap();
        for name in PAGES {
            let body = page(&db, name, &HashMap::new(), 2_000).expect("a page");
            assert!(!body.contains('<'), "no markup: {body}");
            assert_eq!(accept(name, &body), 0, "{name}: {body}");
        }
    }

    #[test]
    fn every_page_is_accepted_by_the_clients_parser_with_data() {
        let db = populated();
        let want = [
            ("we10getrank.html", 3),
            ("we10RankingWeek.html", 3),
            ("we10getgrprank.html", 1),
            ("we10GrpRankingWeek.html", 1),
            ("we10RankingCup.html", 2),
            ("we10getgrpboard.html", 1),
            ("we10getgrpinvitelist.html", 1),
        ];
        let mut query = HashMap::new();
        query.insert("pid".to_string(), "1".to_string());
        query.insert("gid".to_string(), "7".to_string());
        for (name, rows) in want {
            let body = page(&db, name, &query, 1_500).expect("a page");
            assert_eq!(accept(name, &body), rows, "{name}: {body}");
        }
    }

    #[test]
    fn a_player_with_no_matches_is_not_in_the_ranking() {
        let mut db = populated();
        db.apply(2, &[profile(9, 9, "idle"), titled(9, "pes6")])
            .unwrap();
        let body = page(&db, "we10getrank.html", &HashMap::new(), 2_000).expect("a page");
        assert!(!body.contains("idle"), "{body}");
        assert_eq!(client_lines(&body)[10..].len(), 3, "{body}");
    }

    #[test]
    fn the_ranking_orders_players_by_their_points() {
        let db = populated();
        let body = page(&db, "we10getrank.html", &HashMap::new(), 2_000).expect("a page");
        let rec: Vec<&str> = client_lines(&body)[10..].to_vec();
        let names: Vec<&str> = rec.iter().map(|r| r.split(',').nth(2).unwrap()).collect();
        assert_eq!(names, ["winner", "middle", "loser  with a comma"], "{body}");
        // Field 3 is the points, field 9 the rating (500 before any rated
        // match), field 10 the points again and field 11 the division.
        assert!(rec[0].starts_with("1,1,winner,467,1,1,0,0,"), "{}", rec[0]);
        assert!(rec[0].ends_with(",500,467,2"), "{}", rec[0]);
        // The player's own row carries the name and rank.
        let mut q = HashMap::new();
        q.insert("pid".to_string(), "2".to_string());
        let mine = page(&db, "we10getrank.html", &q, 2_000).unwrap();
        assert!(client_lines(&mine)[9].starts_with("middle,"), "{mine}");
        // A week later the match no longer counts for the weekly ranking.
        let weekly = page(
            &db,
            "we10RankingWeek.html",
            &HashMap::new(),
            1_000 + WEEK + 1,
        )
        .expect("a page");
        assert_eq!(accept("we10RankingWeek.html", &weekly), 0, "{weekly}");
        assert!(page(&db, "nothing.html", &HashMap::new(), 0).is_none());
    }

    /// PES5's parsers (READ, `pes5.exe`; see [`PES5_BODY_BUDGET`]): lines
    /// split at `\n` with empty ones skipped, `strtok` fields that may not be
    /// empty, ten header lines and then exactly `count` ten-field records.
    fn pes5_accept(body: &str) -> Vec<Vec<String>> {
        assert!(
            body.len() < PES5_BODY_BUDGET + 512,
            "fits 0x2800 with the headers"
        );
        let l: Vec<&str> = body.split('\n').filter(|l| !l.is_empty()).collect();
        let tok = |line: &str, d: char, n: usize| -> Vec<String> {
            let f: Vec<String> = line
                .split(d)
                .filter(|f| !f.is_empty())
                .map(str::to_string)
                .collect();
            assert!(f.len() >= n, "{n} fields wanted in {line:?}");
            f
        };
        assert!(l.len() >= 10, "ten header lines: {body:?}");
        let count = num(&tok(l[1], '/', 2)[0]) as usize;
        let date = l[2];
        assert!(date.len() <= 31);
        check_date(date);
        assert_eq!(tok(l[3], ',', 4).len(), 4);
        for line in &l[4..9] {
            for f in tok(line, ',', 3) {
                num(&f);
            }
        }
        let me = tok(l[9], ',', 4);
        len_in(&me[0], 1, 16);
        assert!(count <= 100);
        assert_eq!(l.len(), 10 + count, "exactly count records: {body:?}");
        l[10..]
            .iter()
            .map(|line| {
                let f = tok(line, ',', 10);
                assert_eq!(f.len(), 10, "{line}");
                len_in(&f[2], 1, 16);
                check_results(&f.iter().map(String::as_str).collect::<Vec<_>>(), 4, 5);
                f
            })
            .collect()
    }

    #[test]
    fn pes5_gets_its_own_ranking_of_its_own_players() {
        let mut db = populated();
        db.apply(
            2,
            &[
                profile(10, 10, "fivea"),
                profile(11, 11, "a sixteen byte name and more"),
                titled(10, "pes5"),
                titled(11, "we9"),
                played(3, 1_000, 10, 11, 2),
            ],
        )
        .unwrap();
        assert!(page(&db, "we9getrank.html", &HashMap::new(), 2_000).is_some());
        let mut q = HashMap::new();
        q.insert("pid".to_string(), "11".to_string());
        q.insert("division".to_string(), "5".to_string());
        let body = page(&db, "we9getrank.html", &q, 2_000).unwrap();
        let rows = pes5_accept(&body);
        let names: Vec<&str> = rows.iter().map(|r| r[2].as_str()).collect();
        assert_eq!(
            names,
            ["fivea", "a sixteen byte n"],
            "PES6 players left out: {body}"
        );
        assert_eq!(&rows[0][..2], ["1", "10"]);
        assert!(
            body.split('\n')
                .nth(9)
                .unwrap()
                .starts_with("a sixteen byte n,"),
            "{body}"
        );
        assert!(!body.contains('\r'));
        // No players at all is still a page the client takes.
        let empty = page(
            &SqliteStorage::in_memory().unwrap(),
            "we9getrank.html",
            &HashMap::new(),
            2_000,
        )
        .unwrap();
        assert!(pes5_accept(&empty).is_empty());
    }

    /// PES5's cup, goal and assist pages and its player page, each in the
    /// shape its parser takes (READ, see `pes5_cup`).
    #[test]
    fn pes5_other_pages_parse_as_the_client_reads_them() {
        let db = populated();
        for name in [
            "we9RankingCup.html",
            "we9RankingGoal.html",
            "we9RankingAss.html",
        ] {
            let body = page(&db, name, &HashMap::new(), 2_000).unwrap();
            let l: Vec<&str> = body.split('\n').filter(|l| !l.is_empty()).collect();
            assert_eq!(l.len(), 3, "three header lines and no records: {body:?}");
            assert!(l[2].len() <= 31);
            if name == "we9RankingCup.html" {
                let (a, b) = l[1].split_once('/').expect("a/b");
                assert!(a.parse::<u32>().unwrap() <= 100 && b.parse::<u32>().is_ok());
            } else {
                assert!(l[1].parse::<i32>().is_ok());
            }
        }
        let mut db = populated();
        db.apply(
            2,
            &[
                profile(10, 10, "a sixteen byte name and more"),
                titled(10, "pes5"),
            ],
        )
        .unwrap();
        let mut q = HashMap::new();
        q.insert("player_id".to_string(), "10".to_string());
        let info = pes5_player_info(&db, &q);
        let f: Vec<&str> = info.split(',').collect();
        assert_eq!(f.len(), 27, "{info}");
        assert_eq!((f[0], f[1]), ("10", "a sixteen byte n"));
        assert!(f[2..].iter().all(|v| v.parse::<i64>().is_ok()));
        q.insert("player_id".to_string(), "999".to_string());
        assert!(pes5_player_info(&db, &q).starts_with("0,-,"));
    }

    /// The forecast as PES5 computes it (`0x4d1ff0`, `0x4d23b0`, READ) from
    /// the page's header lines agrees with this server's divisions.
    #[test]
    fn pes5_forecast_boundaries_agree_with_the_divisions() {
        let body = page(
            &SqliteStorage::in_memory().unwrap(),
            "we9getrank.html",
            &HashMap::new(),
            2_000,
        )
        .unwrap();
        let l: Vec<&str> = body.split('\n').filter(|l| !l.is_empty()).collect();
        let third = |i: usize| -> u32 { l[i].split(',').nth(2).unwrap().parse().unwrap() };
        // T[0..4]: lines 5, 4, 3 and 2, then the client's own zero.
        let t = [third(8), third(7), third(6), third(5), 0];
        let predicted = |points: u32| -> usize {
            let mut i = 3;
            while i > 0 && points > t[i] {
                i -= 1;
            }
            i
        };
        for points in 250..=1000 {
            assert_eq!(
                predicted(points),
                4 - usize::from(division_of(points)),
                "{points} points"
            );
        }
        for points in 0..250 {
            assert_eq!(predicted(points), 3, "the client has no Amateur edge");
        }
        // A division-2 player (slot 2) at the boundary stays, one above it is
        // promoted, and at the lower edge is relegated.
        let status = |slot: usize, points: u32| {
            if slot == 4 || points > t[slot] {
                0
            } else if points <= t[slot + 1] {
                1
            } else {
                2
            }
        };
        assert_eq!(
            (
                status(2, 599),
                status(2, 600),
                status(2, 449),
                status(2, 450)
            ),
            (2, 0, 1, 2)
        );
        assert!(t.windows(2).all(|w| w[0] >= w[1]), "descending: {t:?}");
    }

    #[test]
    fn other_titles_players_are_not_listed() {
        let mut db = populated();
        db.apply(
            2,
            &[
                profile(8, 8, "kv eight"),
                profile(9, 9, "kv nine"),
                titled(8, "pes2013"),
                titled(9, "pes2021"),
                played(3, 2_000, 8, 9, 2),
                profile(10, 10, "untagged"),
                played(4, 2_000, 10, 8, 1),
            ],
        )
        .unwrap();
        let mut q = HashMap::new();
        q.insert("pid".to_string(), "8".to_string());
        for name in PAGES {
            let body = page(&db, name, &q, 2_500).expect("a page");
            assert!(
                !body.contains("kv ") && !body.contains("untagged"),
                "{name}: {body}"
            );
            accept(name, &body);
        }
        let ranking = page(&db, "we10getrank.html", &HashMap::new(), 2_500).unwrap();
        assert_eq!(accept("we10getrank.html", &ranking), 3, "{ranking}");
    }

    #[test]
    fn from_and_records_page_the_ranking() {
        let db = populated();
        let all = page(&db, "we10getrank.html", &HashMap::new(), 2_000).expect("a page");
        let mut query = HashMap::new();
        query.insert("from".into(), "1".into());
        query.insert("records".into(), "1".into());
        let one = page(&db, "we10getrank.html", &query, 2_000).expect("a page");
        assert_eq!(accept("we10getrank.html", &one), 1);
        assert!(
            one.contains("middle") && !one.contains("winner") && !one.contains("loser"),
            "{one}"
        );
        // The count over the total says how many of how many.
        assert_eq!(client_lines(&one)[1], "1/3");
        assert_eq!(client_lines(&all)[1], "3/3");
    }

    #[test]
    fn division_five_is_every_division_and_an_empty_division_is_an_empty_page() {
        // READ (0xe85810): the screen's division index 0 is sent as 5, and 1
        // to 5 as 4 to 0.
        let db = populated();
        let mut q = HashMap::new();
        q.insert("division".into(), "5".into());
        let body = page(&db, "we10getrank.html", &q, 2_000).expect("a page");
        assert_eq!(accept("we10getrank.html", &body), 3, "{body}");
        assert_eq!(client_lines(&body)[1], "3/3");
        q.insert("division".into(), "4".into());
        let body = page(&db, "we10getrank.html", &q, 2_000).expect("a page");
        assert_eq!(accept("we10getrank.html", &body), 0, "{body}");
        assert_eq!(client_lines(&body)[1], "0/0");
        // Division 0 is the bottom one, not "every division".
        q.insert("division".into(), "0".into());
        let body = page(&db, "we10getrank.html", &q, 2_000).expect("a page");
        assert_eq!(accept("we10getrank.html", &body), 2, "{body}");
        assert!(!body.contains("winner"), "{body}");
    }

    #[test]
    fn a_division_filter_selects_on_the_clients_numbering() {
        let db = populated();
        // 467 points is the third division in the client's 0 to 4 numbering
        // (thresholds 250, 450, 600, 750); the other two are below 250.
        let mut q = HashMap::new();
        q.insert("division".into(), "2".into());
        let body = page(&db, "we10getrank.html", &q, 2_000).expect("a page");
        assert_eq!(accept("we10getrank.html", &body), 1, "{body}");
        assert!(
            body.contains("winner") && !body.contains("middle"),
            "{body}"
        );
    }

    #[test]
    fn a_page_starting_past_the_end_starts_at_the_first_row() {
        let db = populated();
        let mut q = HashMap::new();
        q.insert("from".into(), "50".into());
        let body = page(&db, "we10getrank.html", &q, 2_000).expect("a page");
        assert_eq!(accept("we10getrank.html", &body), 3, "{body}");
        assert!(client_lines(&body)[10].starts_with("1,1,winner,"), "{body}");
    }

    #[test]
    fn a_page_stays_inside_the_clients_buffer() {
        let mut db = SqliteStorage::in_memory().unwrap();
        let mut events = vec![profile(1, 1, "leader"), titled(1, "pes6")];
        let long = "x".repeat(300);
        for g in 1..=150 {
            events.push(Event::GroupCreated {
                group: GroupId(g),
                by: UserId(1),
                name: format!("group {g}"),
            });
            events.push(Event::GroupDetailsChanged {
                group: GroupId(g),
                name: None,
                comment: long.clone(),
                recruiting: 1,
                recruit_comment: long.clone(),
            });
        }
        db.apply(1, &events).unwrap();
        for name in [
            "we10getgrpboard.html",
            "we10getgrprank.html",
            "we10getgrpinvitelist.html",
        ] {
            let body = page(&db, name, &HashMap::new(), 0).expect("a page");
            assert!(body.len() < 45_000, "{name} is {} bytes", body.len());
            let n = accept(name, &body);
            assert!(n > 0 && n <= 100, "{name}: {n} records");
        }
    }

    #[test]
    fn text_is_made_safe_for_the_clients_field_splitter() {
        assert_eq!(text("a,b\r\nc", 48), "a b  c");
        assert_eq!(text("héllo", 2), "h");
        assert_eq!(name_field(""), "-");
        assert_eq!(name_field(" , "), "-");
    }

    #[test]
    fn times_are_year_slash_month_slash_day_hour_minute() {
        assert_eq!(stamp(0), "1970/01/01 00:00:00");
        assert_eq!(stamp(1_000_000_000), "2001/09/09 01:46:40");
        assert_eq!(stamp(951_782_400), "2000/02/29 00:00:00");
    }

    /// A rated match played through the real World, stored as the server
    /// stores it, then read as the Overall (`type=6`) and Weekly (`type=8`)
    /// Rankings screens ask for it.
    #[test]
    fn the_rating_and_points_land_where_the_client_draws_them() {
        use pes_world::command::{Command, Effect};
        use pes_world::model::{Account, Name, Profile, QuickMatchCriteria, RelayPolicy};
        use pes_world::{LobbyConfig, World};

        let mut w = World::new([LobbyConfig {
            id: pes_world::ids::LobbyId(1),
            name: "Open".into(),
            capacity: 100,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: pes_proto::Title::Pes6,
        }]);
        let start = 1_000_000;
        w.set_now(start);
        let mut events = vec![profile(3, 3, "home"), profile(4, 4, "away")];
        fn seat(w: &mut World, n: u32, events: &mut Vec<Event>) -> pes_world::ids::ConnId {
            let conn = pes_world::ids::ConnId(u64::from(n));
            w.apply(Command::Connected {
                conn,
                title: pes_proto::Title::Pes6,
            });
            w.apply(Command::Authenticated {
                conn,
                account: Account {
                    id: UserId(n),
                    display_name: Name::new(format!("user{n}")),
                    external_id: None,
                    relay: RelayPolicy::Direct,
                },
                profiles: vec![Profile::new(
                    ProfileId(n as i32),
                    UserId(n),
                    Name::new(format!("p{n}")),
                )],
            });
            events.extend(
                w.apply(Command::SelectProfile {
                    conn,
                    profile: ProfileId(n as i32),
                })
                .events,
            );
            w.apply(Command::JoinLobby {
                conn,
                lobby: pes_world::ids::LobbyId(1),
            });
            conn
        }
        let (home, away) = (seat(&mut w, 3, &mut events), seat(&mut w, 4, &mut events));
        let criteria = QuickMatchCriteria {
            minutes: 10,
            similar_rating: false,
            chat: true,
            mode: 0,
            unranked: false,
        };
        use pes_world::command::QuickMatchReport as R;
        for c in [
            Command::QuickMatch {
                conn: home,
                criteria,
            },
            Command::QuickMatch {
                conn: away,
                criteria,
            },
            Command::ReportQuickMatch {
                conn: home,
                report: R::TeamSelected { team: 0 },
            },
            Command::ReportQuickMatch {
                conn: away,
                report: R::TeamSelected { team: 1 },
            },
            Command::ReportQuickMatch {
                conn: home,
                report: R::Ready { state: 1 },
            },
            Command::ReportQuickMatch {
                conn: away,
                report: R::Ready { state: 1 },
            },
            Command::ReportQuickMatch {
                conn: home,
                report: R::Goal { side: Side::Home },
            },
            Command::EndQuickMatch { conn: home },
            Command::EndQuickMatch { conn: away },
        ] {
            let o = w.apply(c);
            assert!(o
                .effects
                .iter()
                .all(|e| !matches!(e, Effect::Disconnect { .. })));
            events.extend(o.events);
        }
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::MatchCompleted { .. })),
            "{events:?}"
        );

        let mut db = SqliteStorage::in_memory().unwrap();
        db.apply(1, &events).unwrap();
        let stats = |p: i32| {
            db.all_profile_stats()
                .unwrap()
                .into_iter()
                .find(|(q, _)| *q == p)
                .unwrap()
                .1
        };
        let (winner, loser) = (stats(3), stats(4));
        assert_ne!(
            winner.current_rating(),
            winner.fixed_points(),
            "the two must differ for the test to mean anything"
        );

        let ask = |kind: &str, now: i64| {
            let mut q = HashMap::new();
            q.insert("type".to_string(), kind.to_string());
            q.insert("division".to_string(), "5".to_string());
            let body = page(&db, "we10getrank.html", &q, now).expect("a page");
            accept("we10getrank.html", &body);
            body
        };
        let row = |body: &str, name: &str| -> Vec<String> {
            let line = client_lines(body)[10..]
                .iter()
                .find(|l| l.split(',').nth(2) == Some(name))
                .copied();
            line.unwrap_or_else(|| panic!("{name} in {body}"))
                .split(',')
                .map(String::from)
                .collect()
        };
        for kind in ["6", "8"] {
            let body = ask(kind, start + 60);
            for (name, s) in [("home", &winner), ("away", &loser)] {
                let f = row(&body, name);
                // Field 3 is drawn by 0xad7900, under the column headed
                // Points; field 9 by 0xad77d0, under the one headed Rating.
                assert_eq!(
                    f[3],
                    s.fixed_points().min(1000).to_string(),
                    "points, type {kind}: {f:?}"
                );
                assert_eq!(
                    f[9],
                    s.current_rating().min(1000).to_string(),
                    "rating, type {kind}: {f:?}"
                );
                assert_eq!(
                    f[11],
                    division_of(s.fixed_points().min(1000)).to_string(),
                    "division: {f:?}"
                );
            }
        }
        // A fortnight on, the weekly screen is empty and the overall one is not.
        assert_eq!(client_lines(&ask("8", start + 2 * WEEK))[1], "0/0");
        assert_eq!(client_lines(&ask("6", start + 2 * WEEK))[1], "2/2");
    }
}
