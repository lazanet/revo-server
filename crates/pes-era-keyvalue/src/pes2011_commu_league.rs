//! Community leagues for PES 2011 and PES 2012.
//!
//! READ from `pes2011.exe` and from a dump of `pes2012.exe` (2026-10-19): the
//! request builders (`0x526890`..`0x528f50`, `0x54f0e0`..`0x551830`) and each
//! reply parser, whose keys sit in 16-byte slot tables where every key is
//! required (`0xc7ae50` / `0xd3a680`).
//!
//! # What the client asks and reads
//!
//! A league belongs to a community. The chairman (the community's owner)
//! creates it with `CMD_CREATE_COMMU_LEAGUE` and its settings: the match
//! length (`TIME_5`, `TIME_10`, `TIME_15`), injuries, ball, home and away
//! and a comment (PES 2012 adds tiredness and `new_entry`, nested in an
//! `env_setting` record). A league has 20 cells, each a team (`cell_id`,
//! `team_id`); a member joins the league (`CMD_JOIN_COMMU_LEAGUE`, reply
//! `is_registered`) and then takes a cell (`CMD_ENTRY_COMMU_LEAGUECELL`).
//! The requests without a `compe_id` (`CMD_GET_COMMU_LEAGUEENTRYCELLINFO`,
//! `CMD_LEAVE_COMMU_LEAGUE`, the standings, the results) name no league, so
//! they act on the league the asker has joined. INFERRED from that.
//!
//! The cell screen lists only the cells that have an entrant: its widget
//! (`0x936ac0`, `0x9366c0`) draws one slot per `clist` record, then a "Join"
//! slot at index `cell_info_num` while that is under 20, then "Unregistered"
//! slots. READ. A reply with all 20 cells drew only flags, with no Join slot,
//! and Confirm on a cell sent `CMD_GET_COMMU_TEAM` (opening the owner's
//! profile). The Join slot sends `CMD_ENTRY_COMMU_LEAGUECELL` with `cell_id`
//! 0 (`0x54f520`), which this server reads as the lowest free cell. READ.
//!
//! Replies (counts are the most the parser accepts, `n < K`):
//!
//! | command | keys | most |
//! |---|---|---|
//! | `CMD_GET_COMMU_LEAGUELIST` | `compe_num`, `compe_list` | 3 (2011), 5 (2012) |
//! | `CMD_GET_COMMU_PASTLEAGUELIST` | `list_num`, `rlist` | 20 |
//! | `CMD_GET_COMMU_PASTLEAGUERESULT`, `CMD_GET_COMMU_COMPERANKING` | `info_num`, `ilist` / (`date`, `i_list`) | 20 |
//! | `CMD_GET_COMMU_LEAGUEENTRYCELLINFO` | `cell_info_num`, `clist` | 20 |
//! | `CMD_GET_COMMU_COMPERESULT` | `info_num`, `mlist` | 380 |
//! | `CMD_GET_COMMU_GOALRANKING`, `..ASSISTRANKING` | `data_num`, `date`, `goal_ranking` / `assist_ranking` | 20 |
//! | `CMD_JOIN_COMMU_LEAGUE` | `is_registered` | |
//! | `CMD_GET_COMMU_LEAGUE_MEMBER_COUNT` (2012) | `entry_member_count`, `login_member_count` | |
//! | `CMD_REQWATCH_COMMU_LEAGUE_REMOVAL` (2012) | `is_removed` | |
//!
//! Create replies `compe_id` and cell entry replies `joined_cell_id`, both
//! numbers the parser requires: PES 2012's create parser (`0x54b780`) and PES
//! 2011's (`0x523c90`) fail the task when `compe_id` is missing, and the cell
//! entry parser (`0x54b930`) does the same without `joined_cell_id`. READ.
//! A reply with only `result` left the client on its loading spinner with no
//! further request (OBSERVED, PES 2012). Leave, end and
//! `CMD_DEL_COMMU_LEAGUEMEMBER` carry no reply key beyond `result`.
//!
//! The elements are: a league (`compe_id`, `opening_date`,
//! `entered_cell_count`, `finished_match_count`, `total_match_count`,
//! `compe_chairman_info`, `entry_info` with one record per entered cell,
//! `env_setting`); a cell (`cell_id`, `team_id`, `entry_user_count`,
//! `entry_user_info`, player records); a standing (`team_rank_disp`,
//! `team_rank_point`, `team_rank_win`, `_draw`, `_lose`, `_score`, `_lost`,
//! `_scorediff`, `entry_info` one cell); a fixture result (`played` NO/YES,
//! `home_id`, `home_pts`, `away_id`, `away_pts`). PES 2011 reads
//! `env_setting` `match_time`, `injury`, `home_and_away` as numbers (the
//! index in the enum the request used); PES 2012 reads them as the enum text.
//!
//! # What this server keeps
//!
//! CHOSEN, since nothing establishes Konami's rules. A league is stored with
//! the chairman, a join and a cell with the member who made them, and a result
//! with each player who received it, all under one player record
//! ([`KEY`]) so storage needs nothing new; every read merges the records of
//! all players. A league has 20 cells whose teams are the first 20 of the
//! title's usable team ids. A cell holds one member. A league id is its
//! community's id times 1000 plus a sequence number. The chairman may run
//! three leagues at once (PES 2012: five). Two points for a win are not
//! used: a win is 3, a draw 1. A result is booked when two members of one
//! league, both in a cell, finish a match in the community's room; it counts
//! for the fixture they make (home player's cell against away player's cell),
//! once. Assists are not reported to the server, so the assist ranking is
//! empty.

use std::collections::BTreeMap;

use pes_proto::{KvMessage, Title};

use crate::envelope::{self, ResultCode};
use crate::player_settings::{Fields, PlayerSettings};

/// Where the league records of one player are kept. CHOSEN.
pub const KEY: &str = "pes2013.cleague";

/// Cells in a league (the parsers accept 20 cell records and 380 fixtures,
/// 20 teams against each other 19). READ.
pub const CELLS: i64 = 20;

/// The most entrants the competition member watch lists (`list_max=32` in
/// its request). READ.
pub const COMPE_MEMBERS_MAX: usize = 32;

pub const CREATE: &str = "CMD_CREATE_COMMU_LEAGUE";
pub const OPTION: &str = "CMD_SET_COMMU_LEAGUE_OPTION";
pub const LIST: &str = "CMD_GET_COMMU_LEAGUELIST";
pub const PAST_LIST: &str = "CMD_GET_COMMU_PASTLEAGUELIST";
pub const PAST_RESULT: &str = "CMD_GET_COMMU_PASTLEAGUERESULT";
pub const CELL_INFO: &str = "CMD_GET_COMMU_LEAGUEENTRYCELLINFO";
pub const JOIN: &str = "CMD_JOIN_COMMU_LEAGUE";
pub const LEAVE: &str = "CMD_LEAVE_COMMU_LEAGUE";
pub const KICK: &str = "CMD_DEL_COMMU_LEAGUEMEMBER";
pub const END: &str = "CMD_END_COMMU_LEAGUE";
pub const ENTRY_CELL: &str = "CMD_ENTRY_COMMU_LEAGUECELL";
pub const RANKING: &str = "CMD_GET_COMMU_COMPERANKING";
pub const RESULT: &str = "CMD_GET_COMMU_COMPERESULT";
pub const GOALS: &str = "CMD_GET_COMMU_GOALRANKING";
pub const ASSISTS: &str = "CMD_GET_COMMU_ASSISTRANKING";
pub const MEMBER_COUNT: &str = "CMD_GET_COMMU_LEAGUE_MEMBER_COUNT";
pub const LEAGUE_REMOVAL: &str = "CMD_REQWATCH_COMMU_LEAGUE_REMOVAL";
pub const COMPE_MEMBERS: &str = "CMD_REQWATCHL_COMMU_COMPEMEMBERLIST";
pub const MODE_COUNT: &str = crate::pes2013_commu_reads::MODE_COUNT;

const COMMANDS_2011: &[&str] = &[
    CREATE,
    LIST,
    PAST_LIST,
    PAST_RESULT,
    CELL_INFO,
    JOIN,
    LEAVE,
    KICK,
    END,
    ENTRY_CELL,
    RANKING,
    RESULT,
    GOALS,
    ASSISTS,
    COMPE_MEMBERS,
];

const COMMANDS_2012: &[&str] = &[
    CREATE,
    OPTION,
    LIST,
    PAST_LIST,
    PAST_RESULT,
    CELL_INFO,
    JOIN,
    LEAVE,
    KICK,
    END,
    ENTRY_CELL,
    RANKING,
    RESULT,
    GOALS,
    ASSISTS,
    MEMBER_COUNT,
    LEAGUE_REMOVAL,
    COMPE_MEMBERS,
    MODE_COUNT,
];

/// The league commands `title` is served, if it is one of the two.
pub fn commands(title: Title) -> &'static [&'static str] {
    match title {
        Title::Pes2011 => COMMANDS_2011,
        Title::Pes2012 => COMMANDS_2012,
        _ => &[],
    }
}

/// The most leagues of one community open at once: the list parser accepts
/// 3 in PES 2011 and 5 in PES 2012. READ.
pub fn open_max(title: Title) -> usize {
    if title == Title::Pes2012 {
        5
    } else {
        3
    }
}

/// The most past leagues one list carries. READ.
pub const PAST_MAX: usize = 20;

/// A league's settings, as the chairman sent them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct League {
    pub id: i64,
    pub commu: i64,
    pub chairman: i64,
    pub name: String,
    pub comment: String,
    /// `TIME_5`, `TIME_10` or `TIME_15`.
    pub match_time: String,
    pub injury: String,
    pub tiredness: String,
    pub new_entry: String,
    pub ball_type: i64,
    pub home_and_away: String,
    pub opened: i64,
    /// 0 while the league runs.
    pub closed: i64,
}

impl League {
    fn encode(&self) -> String {
        [
            self.commu.to_string(),
            self.name.clone(),
            self.comment.clone(),
            self.match_time.clone(),
            self.injury.clone(),
            self.tiredness.clone(),
            self.new_entry.clone(),
            self.ball_type.to_string(),
            self.home_and_away.clone(),
            self.opened.to_string(),
            self.closed.to_string(),
        ]
        .join("\u{1f}")
    }

    fn decode(id: i64, chairman: i64, text: &str) -> Option<Self> {
        let mut p = text.split('\u{1f}');
        let mut next = || p.next();
        Some(Self {
            id,
            chairman,
            commu: next()?.parse().ok()?,
            name: next()?.to_string(),
            comment: next()?.to_string(),
            match_time: next()?.to_string(),
            injury: next()?.to_string(),
            tiredness: next()?.to_string(),
            new_entry: next()?.to_string(),
            ball_type: next()?.parse().ok()?,
            home_and_away: next()?.to_string(),
            opened: next()?.parse().ok()?,
            closed: next()?.parse().ok()?,
        })
    }

    pub fn home_and_away(&self) -> bool {
        self.home_and_away == "YES"
    }
}

/// One member's place in a league.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub pid: i64,
    /// 0 until a cell is taken.
    pub cell: i64,
    pub joined: i64,
}

/// A finished fixture: scores of the home cell and the away cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Played {
    pub home: i64,
    pub away: i64,
    pub home_pts: i64,
    pub away_pts: i64,
    pub at: i64,
}

/// What the asker is and where, for a read or a change.
#[derive(Debug, Clone, Copy)]
pub struct Who {
    pub title: Title,
    pub player: i64,
    /// The community the connection made current, if any.
    pub commu: Option<i64>,
    /// The owner of that community when its record is known.
    pub owner: Option<i64>,
    pub now: i64,
}

fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

/// Every league in the store, oldest first.
pub fn leagues(store: &PlayerSettings) -> Vec<League> {
    let mut out: Vec<League> = store
        .records(KEY)
        .into_iter()
        .flat_map(|(pid, fields)| {
            fields.into_iter().filter_map(move |(k, v)| {
                let id = k.strip_prefix('L')?.parse().ok()?;
                League::decode(id, pid, &v)
            })
        })
        .collect();
    out.sort_by_key(|l| l.id);
    out
}

pub fn league(store: &PlayerSettings, id: i64) -> Option<League> {
    leagues(store).into_iter().find(|l| l.id == id)
}

fn kicked(store: &PlayerSettings, league: &League) -> Vec<i64> {
    store
        .field(league.chairman, KEY, &format!("K{}", league.id))
        .map(|v| crate::player_settings::split_numbers(&v))
        .unwrap_or_default()
}

/// The members who joined `league` and were not removed, by player.
pub fn entries(store: &PlayerSettings, league: &League) -> Vec<Entry> {
    let removed = kicked(store, league);
    let field = format!("E{}", league.id);
    store
        .records(KEY)
        .into_iter()
        .filter(|(pid, _)| !removed.contains(pid))
        .filter_map(|(pid, fields)| {
            let (_, v) = fields.into_iter().find(|(k, _)| *k == field)?;
            let mut p = v.split(',');
            Some(Entry {
                pid,
                joined: p.next()?.parse().ok()?,
                cell: p.next()?.parse().ok()?,
            })
        })
        .collect()
}

/// The fixtures played in `league`, as the players who received them
/// booked them.
pub fn results(store: &PlayerSettings, league: &League) -> BTreeMap<(i64, i64), Played> {
    let prefix = format!("R{}.", league.id);
    let mut out: BTreeMap<(i64, i64), Played> = BTreeMap::new();
    for (_, fields) in store.records(KEY) {
        for (k, v) in fields {
            let Some(rest) = k.strip_prefix(&prefix) else {
                continue;
            };
            let mut cells = rest.split('.');
            let (Some(home), Some(away)) = (
                cells.next().and_then(|c| c.parse().ok()),
                cells.next().and_then(|c| c.parse().ok()),
            ) else {
                continue;
            };
            let mut n = v.split(',').map(|x| x.parse::<i64>().unwrap_or(0));
            let played = Played {
                home,
                away,
                home_pts: n.next().unwrap_or(0),
                away_pts: n.next().unwrap_or(0),
                at: n.next().unwrap_or(0),
            };
            out.entry((home, away))
                .and_modify(|old| {
                    if played.at < old.at {
                        *old = played;
                    }
                })
                .or_insert(played);
        }
    }
    out
}

/// The open league `pid` has joined, the latest if several.
pub fn joined_league(store: &PlayerSettings, pid: i64) -> Option<(League, Entry)> {
    leagues(store)
        .into_iter()
        .rev()
        .filter(|l| l.closed == 0)
        .find_map(|l| {
            let e = entries(store, &l).into_iter().find(|e| e.pid == pid)?;
            Some((l, e))
        })
}

/// The team of cell `cell` (1 to [`CELLS`]), from the title's usable teams.
pub fn team_of(title: Title, cell: i64) -> i64 {
    let teams = match title {
        Title::Pes2012 => crate::menu::pes2012_usable_teams(),
        _ => crate::menu::pes2011_usable_teams(),
    };
    teams
        .get((cell - 1).max(0) as usize)
        .map_or(cell, |t| i64::from(*t))
}

/// One row of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub cell: i64,
    pub played: i64,
    pub win: i64,
    pub draw: i64,
    pub lose: i64,
    pub scored: i64,
    pub lost: i64,
}

impl Row {
    pub fn points(&self) -> i64 {
        self.win * 3 + self.draw
    }
    pub fn diff(&self) -> i64 {
        self.scored - self.lost
    }
}

/// The table of the entered cells, best first.
pub fn table(entries: &[Entry], played: &BTreeMap<(i64, i64), Played>) -> Vec<Row> {
    let mut rows: BTreeMap<i64, Row> = entries
        .iter()
        .filter(|e| e.cell > 0)
        .map(|e| {
            (
                e.cell,
                Row {
                    cell: e.cell,
                    played: 0,
                    win: 0,
                    draw: 0,
                    lose: 0,
                    scored: 0,
                    lost: 0,
                },
            )
        })
        .collect();
    for p in played.values() {
        for (cell, own, other) in [
            (p.home, p.home_pts, p.away_pts),
            (p.away, p.away_pts, p.home_pts),
        ] {
            if let Some(r) = rows.get_mut(&cell) {
                r.played += 1;
                r.scored += own;
                r.lost += other;
                match own.cmp(&other) {
                    std::cmp::Ordering::Greater => r.win += 1,
                    std::cmp::Ordering::Equal => r.draw += 1,
                    std::cmp::Ordering::Less => r.lose += 1,
                }
            }
        }
    }
    let mut rows: Vec<Row> = rows.into_values().collect();
    rows.sort_by(|a, b| {
        b.points()
            .cmp(&a.points())
            .then(b.diff().cmp(&a.diff()))
            .then(b.scored.cmp(&a.scored))
            .then(a.cell.cmp(&b.cell))
    });
    rows
}

/// The fixtures two entered cells can play.
fn fixtures_between(league: &League, entered: &[i64]) -> usize {
    let n = entered.len();
    if league.home_and_away() {
        n * n.saturating_sub(1)
    } else {
        n * n.saturating_sub(1) / 2
    }
}

// ---------------------------------------------------------------- records

pub(crate) fn player_record(pid: i64, online: bool) -> KvMessage {
    let name = crate::pes2013_commu::city_member_name(pid, "");
    let mut m = KvMessage::new();
    m.set_num("pid", pid);
    m.set_text("name", &name);
    m.set_num("manner", 0);
    m.set_text("is_restricted", "NO");
    m.set_text("division", "NONE");
    m.set_num("rating", 0);
    m.set_text("status", if online { "LOGIN" } else { "LOGOUT" });
    m.set_text("lang", "ANY");
    m.set_num("index", 0);
    m.set_text("npid", "");
    m
}

fn cell_record(title: Title, cell: i64, users: &[i64]) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("cell_id", cell);
    m.set_num("team_id", team_of(title, cell));
    m.set_num("entry_user_count", users.len() as i64);
    m.set_list(
        "entry_user_info",
        users.iter().map(|p| player_record(*p, false)).collect(),
    );
    m
}

pub(crate) fn cell_of(title: Title, entries: &[Entry], cell: i64) -> KvMessage {
    let users: Vec<i64> = entries
        .iter()
        .filter(|e| e.cell == cell)
        .map(|e| e.pid)
        .collect();
    cell_record(title, cell, &users)
}

/// One element of the competition member list: the community member record
/// (parser `0x5c4f40` in PES 2012, the same element as the community member
/// list) with the player record as `info`, whose `index` is the slot in the
/// client's member table. READ; `commu_name` is empty because the league
/// store does not hold the community's name, CHOSEN.
fn compe_member(pid: i64, commu: i64, compe: i64, slot: usize) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("mode", "NONE");
    m.set_text("lobby_name", "");
    m.set_text("block_name", "");
    m.set_text("commu_name", "");
    m.set_num("commu_id", commu);
    m.set_num("room_id", 0);
    m.set_text("beginnermark", "NO");
    m.set_text("position_want", "CF");
    m.set_text("selfreport_level", "BEGINNER");
    m.set_num("compe_id", compe);
    m.set_text_array("desired_position", &["NO"; 8]);
    let mut info = player_record(pid, true);
    info.set_num("index", slot as i64);
    m.set_list("info", vec![info]);
    m
}

/// A league's settings as `env_setting` carries them.
fn env_setting(title: Title, league: &League) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("compe_name", &league.name);
    m.set_text("comment", &league.comment);
    m.set_num("ball_type", league.ball_type);
    if title == Title::Pes2012 {
        m.set_text("match_time", &league.match_time);
        m.set_text("injury", &league.injury);
        m.set_text("tiredness", &league.tiredness);
        m.set_text("new_entry", &league.new_entry);
        m.set_text("home_and_away", &league.home_and_away);
    } else {
        let time = ["TIME_5", "TIME_10", "TIME_15"]
            .iter()
            .position(|t| *t == league.match_time)
            .unwrap_or(0);
        m.set_num("match_time", time as i64);
        m.set_num("injury", i64::from(league.injury == "YES"));
        m.set_num("home_and_away", i64::from(league.home_and_away()));
    }
    m
}

fn league_record(store: &PlayerSettings, title: Title, league: &League) -> KvMessage {
    let entries = entries(store, league);
    let mut cells: Vec<i64> = entries
        .iter()
        .filter(|e| e.cell > 0)
        .map(|e| e.cell)
        .collect();
    cells.sort_unstable();
    let played = results(store, league);
    let mut m = KvMessage::new();
    m.set_num("compe_id", league.id);
    m.set_num("opening_date", league.opened);
    m.set_num("entered_cell_count", cells.len() as i64);
    m.set_num("finished_match_count", played.len() as i64);
    m.set_num("total_match_count", fixtures_between(league, &cells) as i64);
    m.set_list(
        "compe_chairman_info",
        vec![player_record(league.chairman, false)],
    );
    m.set_list(
        "entry_info",
        cells.iter().map(|c| cell_of(title, &entries, *c)).collect(),
    );
    m.set_list("env_setting", vec![env_setting(title, league)]);
    m
}

fn past_record(store: &PlayerSettings, league: &League) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("compe_id", league.id);
    m.set_text("compe_name", &league.name);
    m.set_num("opening_date", league.opened);
    m.set_num("finish_date", league.closed);
    m.set_num("user_count", entries(store, league).len() as i64);
    m.set_list(
        "compe_chairman_info",
        vec![player_record(league.chairman, false)],
    );
    m
}

fn standing_record(title: Title, entries: &[Entry], rank: usize, row: &Row) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("team_rank_disp", rank as i64);
    m.set_num("team_rank_point", row.points());
    m.set_num("team_rank_win", row.win);
    m.set_num("team_rank_draw", row.draw);
    m.set_num("team_rank_lose", row.lose);
    m.set_num("team_rank_score", row.scored);
    m.set_num("team_rank_lost", row.lost);
    m.set_num("team_rank_scorediff", row.diff());
    m.set_list("entry_info", vec![cell_of(title, entries, row.cell)]);
    m
}

fn list_reply(
    request: &KvMessage,
    count_key: &str,
    list_key: &str,
    records: Vec<KvMessage>,
) -> KvMessage {
    let mut r = envelope::reply_to(request, ResultCode::NoErr);
    r.set_num(count_key, records.len() as i64);
    r.set_list(list_key, records);
    r
}

fn failed(request: &KvMessage, code: &str) -> KvMessage {
    let mut r = envelope::reply_to(request, ResultCode::NoErr);
    r.set_text(envelope::RESULT, code);
    r
}

fn number(request: &KvMessage, key: &str) -> Option<i64> {
    request
        .num(key)
        .or_else(|| request.text(key)?.trim().parse().ok())
}

/// The league a read names or, where it names none, the one the asker
/// joined.
fn league_for(store: &PlayerSettings, who: &Who, request: &KvMessage) -> Option<League> {
    match number(request, "compe_id") {
        Some(id) => league(store, id),
        None => joined_league(store, who.player).map(|(l, _)| l),
    }
}

/// The reply to one league command, or `None` for any other.
pub fn answer(store: &PlayerSettings, who: &Who, request: &KvMessage) -> Option<KvMessage> {
    let command = request.command()?;
    if !commands(who.title).contains(&command) {
        return None;
    }
    let title = who.title;
    let ok = || envelope::reply_to(request, ResultCode::NoErr);
    Some(match command {
        LIST => {
            let open: Vec<League> = leagues(store)
                .into_iter()
                .filter(|l| l.closed == 0 && Some(l.commu) == who.commu)
                .take(open_max(title))
                .collect();
            list_reply(
                request,
                "compe_num",
                "compe_list",
                open.iter()
                    .map(|l| league_record(store, title, l))
                    .collect(),
            )
        }
        PAST_LIST => {
            let mut past: Vec<League> = leagues(store)
                .into_iter()
                .filter(|l| l.closed != 0 && Some(l.commu) == who.commu)
                .collect();
            past.reverse();
            past.truncate(PAST_MAX);
            list_reply(
                request,
                "list_num",
                "rlist",
                past.iter().map(|l| past_record(store, l)).collect(),
            )
        }
        PAST_RESULT | RANKING => {
            let mut r = match league_for(store, who, request) {
                Some(l) => {
                    let e = entries(store, &l);
                    let rows = table(&e, &results(store, &l));
                    list_reply(
                        request,
                        "info_num",
                        if command == RANKING {
                            "i_list"
                        } else {
                            "ilist"
                        },
                        rows.iter()
                            .take(PAST_MAX)
                            .enumerate()
                            .map(|(i, row)| standing_record(title, &e, i + 1, row))
                            .collect(),
                    )
                }
                None => list_reply(
                    request,
                    "info_num",
                    if command == RANKING {
                        "i_list"
                    } else {
                        "ilist"
                    },
                    Vec::new(),
                ),
            };
            if command == RANKING {
                r.set_num("date", who.now);
            }
            r
        }
        COMPE_MEMBERS => match number(request, "compe_id").and_then(|id| league(store, id)) {
            Some(l) => {
                let mut e = entries(store, &l);
                e.sort_by_key(|x| (x.joined, x.pid));
                let members: Vec<KvMessage> = e
                    .iter()
                    .take(COMPE_MEMBERS_MAX)
                    .enumerate()
                    .map(|(i, x)| compe_member(x.pid, l.commu, l.id, i))
                    .collect();
                let mut r = list_reply(request, "member_list_num", "member_list", members);
                // The request names its list for the client's generic list
                // watch, which fails without `list_type`. OBSERVED on the
                // community member list.
                r.set_text("list_type", "ADD");
                r
            }
            None => failed(request, "ERR_COMMUCOMPENOTEXIST"),
        },
        CELL_INFO => match joined_league(store, who.player) {
            Some((l, _)) => {
                let e = entries(store, &l);
                list_reply(
                    request,
                    "cell_info_num",
                    "clist",
                    (1..=CELLS)
                        .filter(|c| e.iter().any(|x| x.cell == *c))
                        .map(|c| cell_of(title, &e, c))
                        .collect(),
                )
            }
            None => list_reply(request, "cell_info_num", "clist", Vec::new()),
        },
        RESULT => {
            let mut fixtures = Vec::new();
            if let Some(l) = league_for(store, who, request) {
                let played = results(store, &l);
                for home in 1..=CELLS {
                    for away in 1..=CELLS {
                        if home == away {
                            continue;
                        }
                        let mut m = KvMessage::new();
                        let p = played.get(&(home, away));
                        m.set_text("played", if p.is_some() { "YES" } else { "NO" });
                        m.set_num("home_id", home);
                        m.set_num("home_pts", p.map_or(0, |p| p.home_pts));
                        m.set_num("away_id", away);
                        m.set_num("away_pts", p.map_or(0, |p| p.away_pts));
                        fixtures.push(m);
                    }
                }
            }
            list_reply(request, "info_num", "mlist", fixtures)
        }
        GOALS | ASSISTS => {
            let key = if command == GOALS {
                "goal_ranking"
            } else {
                "assist_ranking"
            };
            let mut rows = Vec::new();
            if command == GOALS {
                if let Some(l) = league_for(store, who, request) {
                    let e = entries(store, &l);
                    let mut by_goals = table(&e, &results(store, &l));
                    by_goals.sort_by(|a, b| b.scored.cmp(&a.scored).then(a.cell.cmp(&b.cell)));
                    for (i, row) in by_goals.iter().take(PAST_MAX).enumerate() {
                        let mut m = KvMessage::new();
                        m.set_num("disp_rank", (i + 1) as i64);
                        m.set_num("ga_count", row.scored);
                        m.set_list("entry_info", vec![cell_of(title, &e, row.cell)]);
                        rows.push(m);
                    }
                }
            }
            let mut r = list_reply(request, "data_num", key, rows);
            r.set_num("date", who.now);
            r
        }
        JOIN => {
            let mut r = ok();
            let plan = plan(store, who, request);
            r.set_text(envelope::RESULT, plan.result);
            if plan.result == "NOERR" {
                r.set_text("is_registered", "YES");
            }
            r
        }
        MEMBER_COUNT => {
            let mut r = ok();
            let entered =
                league_for(store, who, request).map_or(0, |l| entries(store, &l).len() as i64);
            r.set_num("entry_member_count", entered);
            r.set_num("login_member_count", 0);
            r
        }
        LEAGUE_REMOVAL => {
            let mut r = ok();
            r.set_text("is_removed", "NO");
            r
        }
        // The other counts stay as `crate::pes2013_commu_reads` has them: 0.
        MODE_COUNT => {
            let mut r = ok();
            let open = leagues(store)
                .iter()
                .filter(|l| l.closed == 0 && Some(l.commu) == who.commu)
                .count();
            for (key, value) in [
                ("match_room_count", 0),
                ("legends_room_count", 0),
                ("versus_match_member_count", 0),
                ("league_count", open as i64),
            ] {
                r.set_num(key, value);
            }
            r
        }
        _ => {
            let plan = plan(store, who, request);
            if plan.result == "NOERR" {
                let mut r = ok();
                if let Some((key, value)) = plan.reply_num {
                    r.set_num(key, value);
                }
                r
            } else {
                failed(request, plan.result)
            }
        }
    })
}

/// What a changing command does: the result it ends in and, if it
/// succeeds, the asker's new record.
#[derive(Debug, Clone)]
pub struct Plan {
    pub result: &'static str,
    pub record: Option<Fields>,
    /// A number the success reply must carry: the new league's `compe_id`
    /// for a create, the cell taken as `joined_cell_id` for a cell entry.
    pub reply_num: Option<(&'static str, i64)>,
}

fn refuse(result: &'static str) -> Plan {
    Plan {
        result,
        record: None,
        reply_num: None,
    }
}

fn setting(request: &KvMessage, key: &str) -> Option<String> {
    let env = request
        .record("env_setting")
        .or_else(|| request.list("env_setting").and_then(<[_]>::first));
    env.into_iter()
        .chain(std::iter::once(request))
        .find_map(|m| crate::player_settings::text_of(m, key))
}

fn upsert(fields: &mut Fields, key: String, value: String) {
    match fields.iter_mut().find(|(k, _)| *k == key) {
        Some((_, v)) => *v = value,
        None => fields.push((key, value)),
    }
}

fn dropped(fields: &mut Fields, key: &str) {
    fields.retain(|(k, _)| k != key);
}

/// Decide a changing command.
pub fn plan(store: &PlayerSettings, who: &Who, request: &KvMessage) -> Plan {
    let Some(command) = request.command() else {
        return refuse("ERR_UNKNOWN");
    };
    let mine = store.get(who.player, KEY).unwrap_or_default();
    let mut fields = mine.clone();
    let mut reply_num = None;
    match command {
        CREATE => {
            let Some(commu) = who.commu else {
                return refuse("ERR_NOTJOINEDCOMMU");
            };
            if who.owner.is_some_and(|o| o != who.player) {
                return refuse("ERR_NOTCOMMUOWNER");
            }
            let all = leagues(store);
            let open = all
                .iter()
                .filter(|l| l.commu == commu && l.closed == 0)
                .count();
            if open >= open_max(who.title) {
                return refuse("ERR_COMMUCOMPEISFULL");
            }
            let seq = all
                .iter()
                .filter(|l| l.commu == commu)
                .map(|l| l.id - commu * 1000)
                .max()
                .unwrap_or(0)
                + 1;
            if seq > 999 {
                return refuse("ERR_COMMUCOMPEISFULL");
            }
            let name = setting(request, "compe_name").unwrap_or_default();
            let league = League {
                id: commu * 1000 + seq,
                commu,
                chairman: who.player,
                name: clean(&name),
                comment: clean(&setting(request, "comment").unwrap_or_default()),
                match_time: setting(request, "match_time").unwrap_or_else(|| "TIME_5".into()),
                injury: setting(request, "injury").unwrap_or_else(|| "NO".into()),
                tiredness: setting(request, "tiredness").unwrap_or_else(|| "NO".into()),
                new_entry: setting(request, "new_entry").unwrap_or_else(|| "NO".into()),
                ball_type: setting(request, "ball_type")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
                home_and_away: setting(request, "home_and_away").unwrap_or_else(|| "NO".into()),
                opened: who.now,
                closed: 0,
            };
            reply_num = Some(("compe_id", league.id));
            upsert(&mut fields, format!("L{}", league.id), league.encode());
        }
        OPTION => {
            let id = number(request, "compe_id");
            let own = leagues(store).into_iter().find(|l| {
                l.chairman == who.player && l.closed == 0 && id.is_none_or(|i| i == l.id)
            });
            let Some(mut l) = own else {
                return refuse("ERR_COMMUCOMPENOTEXIST");
            };
            if let Some(v) = setting(request, "compe_name") {
                l.name = clean(&v);
            }
            if let Some(v) = setting(request, "comment") {
                l.comment = clean(&v);
            }
            for (key, slot) in [
                ("match_time", &mut l.match_time),
                ("injury", &mut l.injury),
                ("tiredness", &mut l.tiredness),
                ("new_entry", &mut l.new_entry),
                ("home_and_away", &mut l.home_and_away),
            ] {
                if let Some(v) = setting(request, key) {
                    *slot = v;
                }
            }
            if let Some(v) = setting(request, "ball_type").and_then(|v| v.parse().ok()) {
                l.ball_type = v;
            }
            upsert(&mut fields, format!("L{}", l.id), l.encode());
        }
        JOIN => {
            let Some(l) = number(request, "compe_id").and_then(|i| league(store, i)) else {
                return refuse("ERR_COMMUCOMPENOTEXIST");
            };
            if l.closed != 0 {
                return refuse("ERR_COMMUCOMPENOTEXIST");
            }
            if Some(l.commu) != who.commu {
                return refuse("ERR_NOTJOINEDCOMMU");
            }
            if kicked(store, &l).contains(&who.player) {
                return refuse("ERR_REFUSED");
            }
            let field = format!("E{}", l.id);
            if !fields.iter().any(|(k, _)| *k == field) {
                if joined_league(store, who.player).is_some() {
                    return refuse("ERR_ALREADYJOINED");
                }
                upsert(&mut fields, field, format!("{},0", who.now));
            }
        }
        LEAVE => {
            let Some((l, _)) = joined_league(store, who.player) else {
                return refuse("ERR_NOTREGISTERED");
            };
            dropped(&mut fields, &format!("E{}", l.id));
        }
        ENTRY_CELL => {
            let Some((l, e)) = joined_league(store, who.player) else {
                return refuse("ERR_NOTREGISTERED");
            };
            let taken = entries(store, &l);
            let cell = match number(request, "cell_id") {
                // The client's Join slot sends 0: any free cell. READ
                // (0x54f520 pushes `cell_id` 0); the lowest free one is CHOSEN.
                Some(0) => {
                    if e.cell > 0 {
                        e.cell
                    } else {
                        match (1..=CELLS).find(|c| !taken.iter().any(|o| o.cell == *c)) {
                            Some(c) => c,
                            None => return refuse("ERR_COMMUCOMPEISFULL"),
                        }
                    }
                }
                Some(c) if (1..=CELLS).contains(&c) => c,
                _ => return refuse("ERR_INVALIDARG"),
            };
            if taken.iter().any(|o| o.cell == cell && o.pid != who.player) {
                return refuse("ERR_COMMUCOMPEISFULL");
            }
            upsert(
                &mut fields,
                format!("E{}", l.id),
                format!("{},{cell}", e.joined),
            );
            reply_num = Some(("joined_cell_id", cell));
        }
        KICK => {
            let Some(target) = number(request, "pid") else {
                return refuse("ERR_INVALIDARG");
            };
            let Some(l) = leagues(store)
                .into_iter()
                .rev()
                .find(|l| l.chairman == who.player && l.closed == 0)
            else {
                return refuse("ERR_NOTCOMMUOWNER");
            };
            let mut list = kicked(store, &l);
            if !list.contains(&target) {
                list.push(target);
            }
            upsert(
                &mut fields,
                format!("K{}", l.id),
                crate::player_settings::join_numbers(&list),
            );
        }
        END => {
            let id = number(request, "compe_id");
            let Some(mut l) = leagues(store).into_iter().find(|l| {
                l.chairman == who.player && l.closed == 0 && id.is_none_or(|i| i == l.id)
            }) else {
                return refuse("ERR_NOTCOMMUOWNER");
            };
            l.closed = who.now;
            upsert(&mut fields, format!("L{}", l.id), l.encode());
        }
        _ => return refuse("ERR_UNKNOWN"),
    }
    Plan {
        result: "NOERR",
        record: (fields != mine).then_some(fields),
        reply_num,
    }
}

/// Keep the change a command makes, once it has been answered.
pub fn apply(store: &PlayerSettings, who: &Who, request: &KvMessage) -> Option<Fields> {
    if !commands(who.title).contains(&request.command()?) {
        return None;
    }
    let plan = plan(store, who, request);
    let record = plan.record?;
    store
        .save(who.player, KEY, record.clone())
        .then_some(record)
}

fn unsaved() -> std::sync::MutexGuard<'static, std::collections::HashSet<i64>> {
    static UNSAVED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<i64>>> =
        std::sync::OnceLock::new();
    UNSAVED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Note that `pid`'s league record changed in memory and has not gone to the
/// World. A result is booked while the match result is rendered, which cannot
/// issue a command, so the record is stored with the player's next community
/// command (the same arrangement as `crate::pes2013_commu_stats`).
pub fn mark_unsaved(pid: i64) {
    unsaved().insert(pid);
}

/// The record to store for `pid` if it changed since it was last stored.
pub fn take_unsaved(store: &PlayerSettings, pid: i64) -> Option<Fields> {
    unsaved()
        .remove(&pid)
        .then(|| store.get(pid, KEY))
        .flatten()
}

/// Put each community's league counts into the records of a reply:
/// `total_league_count` and `now_league_count` (PES 2012) and
/// `total_compe_count` (both), which the records carry as 0 otherwise.
pub fn fill_counts(store: &PlayerSettings, reply: &mut KvMessage) {
    let all = leagues(store);
    for key in ["clist", "commu_info", "commu_list", "mlist"] {
        let Some(records) = reply.list(key).map(<[KvMessage]>::to_vec) else {
            continue;
        };
        let records = records
            .into_iter()
            .map(|mut r| {
                if let Some(id) = r.num("commu_id") {
                    let total = all.iter().filter(|l| l.commu == id).count() as i64;
                    let now = all
                        .iter()
                        .filter(|l| l.commu == id && l.closed == 0)
                        .count() as i64;
                    for (field, value) in [
                        ("total_league_count", total),
                        ("now_league_count", now),
                        ("total_compe_count", total),
                    ] {
                        if r.get(field).is_some() {
                            r.set_num(field, value);
                        }
                    }
                }
                r
            })
            .collect();
        reply.set_list(key, records);
    }
}

/// A finished match: the players of each side and their goals.
#[derive(Debug, Clone, Copy)]
pub struct Finished {
    pub home: i64,
    pub away: i64,
    pub home_pts: i64,
    pub away_pts: i64,
}

/// Book a finished match between two members of the league `commu` runs.
/// Returns the asker's new record when something was booked.
pub fn book(
    store: &PlayerSettings,
    commu: i64,
    asker: i64,
    finished: Finished,
    now: i64,
) -> Option<Fields> {
    let Finished {
        home,
        away,
        home_pts,
        away_pts,
    } = finished;
    let (l, h) = joined_league(store, home)?;
    let (_, a) = joined_league(store, away)?;
    if l.commu != commu || h.cell == 0 || a.cell == 0 || h.cell == a.cell {
        return None;
    }
    let (home_cell, away_cell, hp, ap) = (h.cell, a.cell, home_pts, away_pts);
    let played = results(store, &l);
    let key = if l.home_and_away() {
        (home_cell, away_cell)
    } else {
        (home_cell.min(away_cell), home_cell.max(away_cell))
    };
    if played.contains_key(&key) {
        return None;
    }
    let (hp, ap) = if key == (home_cell, away_cell) {
        (hp, ap)
    } else {
        (ap, hp)
    };
    let mut fields = store.get(asker, KEY).unwrap_or_default();
    upsert(
        &mut fields,
        format!("R{}.{}.{}", l.id, key.0, key.1),
        format!("{hp},{ap},{now}"),
    );
    store.save(asker, KEY, fields.clone()).then_some(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fin(home: i64, away: i64, home_pts: i64, away_pts: i64) -> Finished {
        Finished {
            home,
            away,
            home_pts,
            away_pts,
        }
    }

    fn who(player: i64, commu: i64) -> Who {
        Who {
            title: Title::Pes2011,
            player,
            commu: Some(commu),
            owner: Some(1),
            now: 1_000,
        }
    }

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, 1)
            .set_text(envelope::MSG, command);
        m
    }

    fn run(store: &PlayerSettings, who: &Who, request: &KvMessage) -> KvMessage {
        let reply = answer(store, who, request).expect("answered");
        apply(store, who, request);
        reply
    }

    fn create(store: &PlayerSettings, owner: i64, commu: i64, name: &str) -> KvMessage {
        let mut r = request(CREATE);
        r.set_text("compe_name", name)
            .set_text("match_time", "TIME_10")
            .set_text("injury", "YES")
            .set_num("ball_type", 2)
            .set_text("home_and_away", "NO")
            .set_text("comment", "hello");
        run(store, &who(owner, commu), &r)
    }

    #[test]
    fn a_league_is_created_listed_and_joined() {
        let store = PlayerSettings::default();
        assert_eq!(
            create(&store, 1, 7, "Cup").text(envelope::RESULT),
            Some("NOERR")
        );
        let list = run(&store, &who(2, 7), &request(LIST));
        assert_eq!(list.num("compe_num"), Some(1));
        let record = &list.list("compe_list").unwrap()[0];
        assert_eq!(record.num("compe_id"), Some(7001));
        let env = &record.list("env_setting").unwrap()[0];
        assert_eq!(env.num("match_time"), Some(1));
        assert_eq!(env.num("injury"), Some(1));
        assert_eq!(env.num("home_and_away"), Some(0));
        assert_eq!(env.text("compe_name"), Some("Cup"));
        let mut join = request(JOIN);
        join.set_num("compe_id", 7001);
        let reply = run(&store, &who(2, 7), &join);
        assert_eq!(reply.text("is_registered"), Some("YES"));
        let mut entry = request(ENTRY_CELL);
        entry.set_num("cell_id", 3);
        assert_eq!(
            run(&store, &who(2, 7), &entry).text(envelope::RESULT),
            Some("NOERR")
        );
        let cells = run(&store, &who(2, 7), &request(CELL_INFO));
        assert_eq!(cells.num("cell_info_num"), Some(1));
        let third = &cells.list("clist").unwrap()[0];
        assert_eq!(third.num("cell_id"), Some(3));
        assert_eq!(third.num("entry_user_count"), Some(1));
        // another member cannot take the same cell
        run(&store, &who(3, 7), &join);
        assert_eq!(
            run(&store, &who(3, 7), &entry).text(envelope::RESULT),
            Some("ERR_COMMUCOMPEISFULL")
        );
    }

    #[test]
    fn the_cell_screen_lists_only_entered_cells_and_a_zero_entry_takes_the_lowest_free() {
        let store = PlayerSettings::default();
        create(&store, 1, 7, "Cup");
        let mut join = request(JOIN);
        join.set_num("compe_id", 7001);
        run(&store, &who(2, 7), &join);
        run(&store, &who(3, 7), &join);
        let empty = run(&store, &who(2, 7), &request(CELL_INFO));
        assert_eq!(empty.num("cell_info_num"), Some(0));
        let mut any = request(ENTRY_CELL);
        any.set_num("cell_id", 0);
        let first = run(&store, &who(2, 7), &any);
        assert_eq!(first.num("joined_cell_id"), Some(1));
        let again = run(&store, &who(2, 7), &any);
        assert_eq!(again.num("joined_cell_id"), Some(1));
        let second = run(&store, &who(3, 7), &any);
        assert_eq!(second.num("joined_cell_id"), Some(2));
        let cells = run(&store, &who(2, 7), &request(CELL_INFO));
        assert_eq!(cells.num("cell_info_num"), Some(2));
        assert_eq!(cells.list("clist").unwrap().len(), 2);
    }

    #[test]
    fn the_competition_member_list_names_each_entrant_and_agrees_with_the_league_record() {
        for title in [Title::Pes2011, Title::Pes2012] {
            let store = PlayerSettings::default();
            create(&store, 1, 7, "Cup");
            let mut join = request(JOIN);
            join.set_num("compe_id", 7001);
            let mut any = request(ENTRY_CELL);
            any.set_num("cell_id", 0);
            let mut asker = who(2, 7);
            asker.title = title;
            let mut other = who(3, 7);
            other.title = title;
            run(&store, &asker, &join);
            run(&store, &asker, &any);
            run(&store, &other, &join);
            let mut watch = request(COMPE_MEMBERS);
            watch.set_num("commu_id", 7);
            watch.set_num("compe_id", 7001);
            let r = run(&store, &asker, &watch);
            assert_eq!(r.text("list_type"), Some("ADD"));
            assert_eq!(r.num("member_list_num"), Some(2));
            let pids: Vec<i64> = r
                .list("member_list")
                .unwrap()
                .iter()
                .map(|m| m.list("info").unwrap()[0].num("pid").unwrap())
                .collect();
            assert_eq!(pids, vec![2, 3]);
            let slots: Vec<i64> = r
                .list("member_list")
                .unwrap()
                .iter()
                .map(|m| m.list("info").unwrap()[0].num("index").unwrap())
                .collect();
            assert_eq!(slots, vec![0, 1]);
            let listed = run(&store, &asker, &request(LIST));
            let record = &listed.list("compe_list").unwrap()[0];
            assert_eq!(record.num("entered_cell_count"), Some(1));
            let cells = record.list("entry_info").unwrap();
            assert_eq!(cells.len(), 1);
            assert_eq!(cells[0].num("entry_user_count"), Some(1));
        }
    }

    #[test]
    fn only_the_owner_creates_and_at_most_three_run() {
        let store = PlayerSettings::default();
        assert_eq!(
            create(&store, 2, 7, "No").text(envelope::RESULT),
            Some("ERR_NOTCOMMUOWNER")
        );
        for n in 0..3 {
            assert_eq!(
                create(&store, 1, 7, &format!("L{n}")).text(envelope::RESULT),
                Some("NOERR")
            );
        }
        assert_eq!(
            create(&store, 1, 7, "Four").text(envelope::RESULT),
            Some("ERR_COMMUCOMPEISFULL")
        );
    }

    #[test]
    fn a_booked_result_makes_the_table_and_ending_moves_it_to_the_past() {
        let store = PlayerSettings::default();
        create(&store, 1, 7, "Cup");
        let mut join = request(JOIN);
        join.set_num("compe_id", 7001);
        for (p, c) in [(2, 1), (3, 2)] {
            run(&store, &who(p, 7), &join);
            let mut e = request(ENTRY_CELL);
            e.set_num("cell_id", c);
            run(&store, &who(p, 7), &e);
        }
        assert!(book(&store, 7, 2, fin(2, 3, 2, 1), 5).is_some());
        // the same fixture is not booked again, from the other side either
        assert!(book(&store, 7, 3, fin(2, 3, 2, 1), 6).is_none());
        let rank = run(&store, &who(2, 7), &request(RANKING));
        let rows = rank.list("i_list").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].num("team_rank_point"), Some(3));
        assert_eq!(rows[0].num("team_rank_scorediff"), Some(1));
        assert_eq!(rows[1].num("team_rank_lose"), Some(1));
        let goals = run(&store, &who(2, 7), &request(GOALS));
        assert_eq!(goals.list("goal_ranking").unwrap().len(), 2);
        let results = run(&store, &who(2, 7), &request(RESULT));
        assert_eq!(results.num("info_num"), Some(380));
        let played: Vec<_> = results
            .list("mlist")
            .unwrap()
            .iter()
            .filter(|m| m.text("played") == Some("YES"))
            .collect();
        assert_eq!(played.len(), 1);
        let mut end = request(END);
        end.set_num("compe_id", 7001);
        assert_eq!(
            run(&store, &who(1, 7), &end).text(envelope::RESULT),
            Some("NOERR")
        );
        assert_eq!(
            run(&store, &who(2, 7), &request(LIST)).num("compe_num"),
            Some(0)
        );
        let past = run(&store, &who(2, 7), &request(PAST_LIST));
        assert_eq!(past.num("list_num"), Some(1));
    }

    #[test]
    fn a_removed_member_no_longer_counts() {
        let store = PlayerSettings::default();
        create(&store, 1, 7, "Cup");
        let mut join = request(JOIN);
        join.set_num("compe_id", 7001);
        run(&store, &who(2, 7), &join);
        let mut kick = request(KICK);
        kick.set_num("pid", 2);
        run(&store, &who(1, 7), &kick);
        assert!(joined_league(&store, 2).is_none());
        assert_eq!(
            run(&store, &who(2, 7), &join).text(envelope::RESULT),
            Some("ERR_REFUSED")
        );
    }

    #[test]
    fn a_pes2012_league_carries_its_settings_as_text() {
        let store = PlayerSettings::default();
        let mut w = who(1, 7);
        w.title = Title::Pes2012;
        let mut r = request(CREATE);
        let mut env = KvMessage::new();
        env.set_text("compe_name", "Twelve")
            .set_text("match_time", "TIME_15")
            .set_text("injury", "NO")
            .set_text("tiredness", "YES")
            .set_num("ball_type", 1)
            .set_text("home_and_away", "YES")
            .set_text("new_entry", "YES")
            .set_text("comment", "");
        r.set_record("env_setting", env);
        run(&store, &w, &r);
        let list = run(&store, &w, &request(LIST));
        let env = &list.list("compe_list").unwrap()[0]
            .list("env_setting")
            .unwrap()[0];
        assert_eq!(env.text("match_time"), Some("TIME_15"));
        assert_eq!(env.text("tiredness"), Some("YES"));
        assert_eq!(env.text("home_and_away"), Some("YES"));
    }

    #[test]
    fn create_replies_the_league_id_and_cell_entry_the_cell_for_both_titles() {
        for title in [Title::Pes2011, Title::Pes2012] {
            let store = PlayerSettings::default();
            let mut w = who(1, 7);
            w.title = title;
            let mut r = request(CREATE);
            let mut env = KvMessage::new();
            env.set_text("compe_name", "Community League")
                .set_text("match_time", "TIME_10")
                .set_text("injury", "YES")
                .set_text("tiredness", "YES")
                .set_num("ball_type", 9)
                .set_text("home_and_away", "YES")
                .set_text("new_entry", "YES")
                .set_text("comment", "");
            r.set_record("env_setting", env);
            let created = run(&store, &w, &r);
            assert_eq!(created.text(envelope::RESULT), Some("NOERR"));
            let id = created.num("compe_id").expect("compe_id in create reply");
            assert_eq!(id, 7001);
            let list = run(&store, &w, &request(LIST));
            assert_eq!(
                list.list("compe_list").unwrap()[0].num("compe_id"),
                Some(id)
            );
            let mut join = request(JOIN);
            join.set_num("compe_id", id);
            let joined = run(&store, &w, &join);
            assert_eq!(joined.text("is_registered"), Some("YES"));
            let mut entry = request(ENTRY_CELL);
            entry.set_num("cell_id", 1);
            let entered = run(&store, &w, &entry);
            assert_eq!(entered.text(envelope::RESULT), Some("NOERR"));
            assert_eq!(entered.num("joined_cell_id"), Some(1));
            // a refused create names no league
            let again = run(&store, &who(2, 7), &r);
            assert_eq!(again.num("compe_id"), None);
        }
    }
}
