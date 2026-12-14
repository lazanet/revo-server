//! PES 2013's two player bands, its division and its skill level, and the
//! spellings the client accepts for each.
//!
//! # What the client reads (READ, from the dump `pes13-online.bin`)
//!
//! Every band arrives as text and is turned into an index by the enum lookup
//! `0x10f96e0`/`0x10f97b0(table, text)`, which strcmps the text against a
//! static table (pointers at `0x16908f8[table]`, counts at `0x1501a58[table]`)
//! and returns -1 on a miss. Four tables are bands:
//!
//! | table | entries, index 0 first | read for |
//! |---|---|---|
//! | `0x61` | `BEGINNER` `AMATEUR` `STANDARD` `PROFESSIONAL` `TOPPLAYER` `SUPERSTAR` | `skill_level`, `ml_skill_level` |
//! | `0x1d` | `D5` `D4` `D3` `D2` `D1` `NONE` | `division`, `div_result.newdiv`/`olddiv` |
//! | `0x36` | `ML_DIVISION_5` .. `ML_DIVISION_1` `ML_DIVISION_NONE` | nothing: no lookup of it in the image |
//! | `0x07` | `DIVISION_5` .. `DIVISION_1` `DIVISION_NO` | a community's league division |
//!
//! `skill_level` through `0x61`: `CMD_GET_PLAYERINFO`'s parser `0x5a8970`
//! (`skill_level` at `0x5a9114`, `ml_skill_level` at `0x5a9451`), the block
//! player list (`0x555c3a`, `0x555d42`), the competition player lists
//! (`0x5bb5e8`, `0x5bba8a`) and `CMD_WATCH_GAMEADDPOINT`'s `player_list`
//! (`0x5c4728`, `0x5c475b`, `0x5c478e`, the three copies of the player the
//! result screen keeps). The profile page labels it through `0x6be3d0`, which
//! compares the same six literals and picks message `0x2040056` + index, and
//! anything else gets an empty label; `0x6bda40` gives the index, with
//! anything unknown read as 0. `"D3C"`, the one spelling a captured
//! recorded session ever carried, is in no table: it is why the profile page's
//! skill level was observed blank (2026-09-30).
//!
//! `division` through `0x1d`: `CMD_GET_PLAYERLIST`'s `player_data` parser
//! `0x553790` (`0x553cb4`, stored at `+0x50` of the entry), and the top menu's
//! division rankings (`0x63e2c0`, six lookups from `0x63e617`).
//!
//! # Division changes: `CMD_GET_DIVISIONUPDATE` (READ, and not reachable)
//!
//! Its reply parser is `0x554320`, writing the singleton at `[0x16e9f40]`:
//! `updated` (text, table `0x64` `NO`/`YES`), `div_result.newdiv` and
//! `div_result.olddiv` (text, table `0x1d`), `div_result.newrank` and
//! `div_result.oldrank` (int32), `div_result.date` (uint32),
//! `div_result.rating` (stored as uint16), `div_result.div01`, `div02`,
//! `div3A`, `div3B` (int32, four slots of a five-slot uint16 array),
//! `div_result.divcount[0..5]` (int32, with running sums kept beside them) and
//! `div_result.rankflag[0..1]` (int32). The login notice that reads it is the
//! vtable at `0x1424c28`: shown when `updated` was `YES` and both divisions
//! looked up (`0x5e8b50`), built by `0x5e8ad0(newdiv, olddiv, 0)`. A sibling
//! (`0x5e8bd0`, flag 1) reads Master League fields whose setters nothing
//! calls.
//!
//! **Nothing calls `0x554320`**, no code references the command's name (only
//! the command table at `0x15e08a0` does), and a retail client logging in
//! sends `CMD_GET_PRIVATEINFO` and never this (observed in this server's own
//! log). So the notice cannot be raised on PES 2013 for PC, and the account
//! context's `updated="NO"`, which the notice reads as "nothing to show", is
//! the complete answer. Building the full reply wants a client that sends it.
//!
//! `CMD_GET_ML_DIVISION`, `CMD_GET_ML_DIVISIONUPDATE`,
//! `CMD_GET_ML_DIVISIONRANKING` and `_BYID` are in the same position: their
//! names appear in the command table and nowhere in code
//! (`docs/pes2013-live-commands.md`, Master League section 0).
//!
//! # The top menu's division rankings (READ, and what is inferred)
//!
//! `CMD_GET_TOPMENU_INFO` (HTTP, kind `TOPMENU`) is read by `0x63e2c0`:
//! `rank_list_num` and `rank_list[i]`, then `error_div1_rank` (table `0x64`,
//! `NO`/`YES`), `div3_rank_list_num`/`div3_rank_list`, `error_div4_rank`,
//! `div4_rank_list..`, `error_div5_rank`, `div5_rank_list..`. Each element
//! is read for `name`, `rank`, `pid`, `division` (table `0x1d`) and
//! `is_restricted` (table `0x64`). The widget that shows them (`0x6da480`)
//! draws ranks 1 to 5 only (`0x6da570`), titles itself "Division N Rankings"
//! by the client's division index (0 is `D5`, 4 is `D1`), and shows "Unable
//! to obtain Ranking Data." (`0x1fa0074`) for a list with no rows.
//!
//! INFERRED from the flag's name: `rank_list` is division 1's. No list is
//! named for division 2. [`top_menu_document`] fills each list with the five
//! best-rated players of that division; CHOSEN: rated by the World's rating,
//! highest first, and `is_restricted` `NO`.
//!
//! # What is chosen
//!
//! What Konami's server computed these from is not established. This server
//! derives both bands from the World's rating (`pes_world::standings`, Elo
//! from 500): a new player is the bottom of each, and one win against an
//! equal opponent (+16) is enough to leave `BEGINNER`, so the change shows
//! after a single match. A Master League club's skill level comes from its
//! league points instead (three a win, one a draw), because the club's record
//! is what that mode keeps. Every threshold below is CHOSEN.

/// Table `0x61`, index order. READ.
pub const SKILL_LEVELS: [&str; 6] = [
    "BEGINNER",
    "AMATEUR",
    "STANDARD",
    "PROFESSIONAL",
    "TOPPLAYER",
    "SUPERSTAR",
];
/// Table `0x1d`, index order: the bottom division first. READ.
pub const DIVISIONS: [&str; 6] = ["D5", "D4", "D3", "D2", "D1", "NONE"];
/// Table `0x2f`, the `manner` grade inside `CMD_GET_PLAYERINFO`'s `manner`
/// record. READ.
pub const MANNERS: [&str; 5] = ["C", "B", "A", "AA", "AAA"];
/// Table `0x1c`, the same record's `disconnect_rate`. READ.
pub const DISCONNECT_RATES: [&str; 4] = ["LOW_RATE", "MID_RATE", "SEMI_HIGH_RATE", "HIGH_RATE"];

/// The skill level of a player nothing has been recorded for.
pub const DEFAULT_SKILL_LEVEL: &str = SKILL_LEVELS[0];
/// The division of a player nothing has been recorded for.
pub const DEFAULT_DIVISION: &str = DIVISIONS[0];

/// The lowest rating of each skill level above `BEGINNER`. CHOSEN.
pub const SKILL_LEVEL_FLOORS: [u32; 5] = [510, 570, 650, 750, 870];
/// The lowest rating of `D4`, `D3`, `D2` and `D1`. CHOSEN.
pub const DIVISION_FLOORS: [u32; 4] = [540, 620, 720, 840];
/// The lowest league points of each Master League skill level above
/// `BEGINNER`. CHOSEN.
pub const ML_SKILL_LEVEL_FLOORS: [i64; 5] = [15, 45, 90, 150, 240];
/// The lowest league points of Master League divisions 4 to 1. CHOSEN, and
/// read by nothing in the client (table `0x36` is never looked up); it orders
/// the division rankings in `crate::pes2013_ml`.
pub const ML_DIVISION_FLOORS: [i64; 4] = [15, 45, 90, 150];

fn band<T: PartialOrd + Copy>(value: T, floors: &[T]) -> usize {
    floors.iter().take_while(|f| value >= **f).count()
}

/// `skill_level` for a rating.
pub fn skill_level(rating: u32) -> &'static str {
    SKILL_LEVELS[band(rating, &SKILL_LEVEL_FLOORS)]
}

/// `division` for a rating.
pub fn division(rating: u32) -> &'static str {
    DIVISIONS[band(rating, &DIVISION_FLOORS)]
}

/// A rating's division as the client's own index into table `0x1d`: 0 for
/// `D5` up to 4 for `D1`, the order the top menu's division widget switches
/// its title on (`0x6db5a4`) and the division notice indexes its texts by
/// (`0x6d185c`).
pub fn division_index(rating: u32) -> u8 {
    band(rating, &DIVISION_FLOORS) as u8
}

/// `division` for a rating the wire carries as a signed number; anything
/// below zero is the bottom.
pub fn division_of(rating: i64) -> &'static str {
    division(u32::try_from(rating).unwrap_or(0))
}

/// Where `TOPMENU` is served (`crate::gateinfo::PES2013_URL_KINDS`).
pub const TOP_MENU_PATH: &str = "/pes2013/topmenu";

/// The most players a top-menu division list carries: the widget draws
/// ranks 1 to 5 (`0x6da570`).
pub const TOP_MENU_ROWS: usize = 5;

/// The lists of the top-menu document and the division each holds, by the
/// client's index (0 is `D5`). INFERRED; see the module note.
pub const TOP_MENU_LISTS: [(&str, Option<&str>, u8); 4] = [
    ("rank_list", Some("error_div1_rank"), 4),
    ("div3_rank_list", Some("error_div4_rank"), 2),
    ("div4_rank_list", Some("error_div5_rank"), 1),
    ("div5_rank_list", None, 0),
];

/// `CMD_GET_TOPMENU_INFO`'s reply, from every ranked player of the title as
/// (pid, name, rating). The competition records it can also carry are left
/// out, as the static document always did: the reader keeps its defaults for
/// them.
pub fn top_menu_document(players: &[(i64, String, u32)]) -> String {
    use pes_proto::KvMessage;
    let mut reply = KvMessage::new();
    reply.set_text("result", "NOERR");
    for (list, error, index) in TOP_MENU_LISTS {
        let mut rows: Vec<&(i64, String, u32)> = players
            .iter()
            .filter(|p| division_index(p.2) == index)
            .collect();
        rows.sort_by_key(|a| (std::cmp::Reverse(a.2), a.0));
        let rows: Vec<KvMessage> = rows
            .into_iter()
            .take(TOP_MENU_ROWS)
            .enumerate()
            .map(|(i, (pid, name, rating))| {
                let mut m = KvMessage::new();
                m.set_text("name", name);
                m.set_num("rank", i as i64 + 1);
                m.set_num("pid", *pid);
                m.set_text("division", division(*rating));
                m.set_text("is_restricted", "NO");
                m
            })
            .collect();
        reply.set_num(&format!("{list}_num"), rows.len() as i64);
        reply.set_list(list, rows);
        if let Some(error) = error {
            reply.set_text(error, "NO");
        }
    }
    for (count, list) in [
        ("ml_popular_rank_num", "ml_popular_rank_list"),
        ("commu_versus_rank_list_num", "commu_versus_rank_list"),
    ] {
        reply.set_num(count, 0);
        reply.set_list(list, Vec::new());
    }
    reply.to_payload()
}

/// Where PES 2012's `TOPMENU` is served.
pub const TOP_MENU_PATH_2012: &str = "/pes2012/topmenu";

/// PES 2012's top-menu lists: five divisions, each with its own `error_divN_rank`
/// flag, `divN_rank_list_num` and `divN_rank_list[i]` of `name`, `rank`, `pid`,
/// `division`, `is_restricted` (READ, the reader at 0x624700 in a PES 2012 dump).
/// Which list the Overall Rankings panel shows is not read: each list holds the
/// players of division `N` by the client's index (D1 is 4), INFERRED from the
/// names.
pub const TOP_MENU_LISTS_2012: [(&str, &str, u8); 5] = [
    ("div1_rank_list", "error_div1_rank", 4),
    ("div2_rank_list", "error_div2_rank", 3),
    ("div3_rank_list", "error_div3_rank", 2),
    ("div4_rank_list", "error_div4_rank", 1),
    ("div5_rank_list", "error_div5_rank", 0),
];

/// `CMD_GET_TOPMENU_INFO`'s reply for PES 2012, from every ranked player of the
/// title as (pid, name, rating). Fields this server has nothing for (the
/// competition records, `ml_popular_*`, `legends_*`, `new_video_*`) are left out;
/// the reader keeps its defaults for a field that is not there.
pub fn top_menu_document_2012(players: &[(i64, String, u32)]) -> String {
    top_menu_document_2012_with(players, &CompetitionPanels::default())
}

/// What PES 2012's top menu says about competitions, which the World keeps
/// and the HTTP side cannot reach: the latest finished competition with a
/// winner, and the next one open for entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompetitionPanels {
    pub last: Option<LastCompetition>,
    pub notice: Option<CompetitionNotice>,
}

/// The "Latest Competition Results" panel's competition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastCompetition {
    pub compe: u32,
    pub name: String,
    pub ended_at: i64,
    pub winner: PanelWinner,
}

/// Who won it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelWinner {
    pub pid: i64,
    pub name: String,
    pub team_id: i64,
    pub team_name: String,
}

/// The notice panel's competition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompetitionNotice {
    pub compe: u32,
    pub name: String,
    pub entry_start: i64,
    pub entry_end: i64,
}

impl CompetitionPanels {
    /// From the World's competitions: the last of `finished` that `counts`
    /// (a title's own, judged by its champion) and has a champion, and the
    /// first offer in `running` or not yet entered that still takes entries.
    /// `at` is the clock reading, for the entry window and for a finish this
    /// has not seen before and whose record carries no activity time;
    /// `previous` supplies the finish time it did. A cup restored after a
    /// restart is unseen, and its last activity time (`active_at`) stands in
    /// for the finish (OBSERVED 2026-10-31: the panel showed the restart's
    /// date, not the cup's).
    pub fn from_world(
        finished: &[pes_world::competition::CompetitionRecord],
        running: &[pes_world::competition::CompetitionRecord],
        counts: impl Fn(pes_world::ProfileId) -> bool,
        previous: &CompetitionPanels,
        at: i64,
    ) -> Self {
        let last = finished.iter().rev().find_map(|r| {
            let champion = r.champion().filter(|p| counts(*p))?;
            let entrant = r.entrant(champion)?;
            let winner = PanelWinner {
                pid: i64::from(champion.0 as u32),
                name: entrant.name.clone(),
                team_id: entrant.team.as_ref().map_or(0, |t| i64::from(t.id)),
                team_name: entrant
                    .team
                    .as_ref()
                    .map(|t| t.name.clone())
                    .unwrap_or_default(),
            };
            let ended_at = previous
                .last
                .as_ref()
                .filter(|l| l.compe == r.compe && l.winner.pid == winner.pid)
                .map_or(if r.active_at > 0 { r.active_at } else { at }, |l| {
                    l.ended_at
                });
            Some(LastCompetition {
                compe: r.compe,
                name: crate::pes2013_compe::offer(r.compe)
                    .map_or("Online Cup", |o| o.name)
                    .to_string(),
                ended_at,
                winner,
            })
        });
        let (entry_start, entry_end) = crate::pes2013_compe::entry_window(at);
        let notice = crate::pes2013_compe::OFFERS
            .iter()
            .find(|o| {
                running.iter().find(|r| r.compe == o.compe).is_none_or(|r| {
                    r.round() == 0
                        && r.qualifying_open()
                        && r.entrants.len() < usize::from(r.capacity)
                })
            })
            .map(|o| CompetitionNotice {
                compe: o.compe,
                name: o.name.to_string(),
                entry_start,
                entry_end,
            });
        Self { last, notice }
    }
}

/// The panels, shared between the task that sees the World and the HTTP side.
#[derive(Debug, Clone, Default)]
pub struct SharedPanels(std::sync::Arc<std::sync::Mutex<CompetitionPanels>>);

impl SharedPanels {
    pub fn get(&self) -> CompetitionPanels {
        self.0.lock().map(|p| p.clone()).unwrap_or_default()
    }

    pub fn set(&self, panels: CompetitionPanels) {
        if let Ok(mut p) = self.0.lock() {
            *p = panels;
        }
    }
}

/// [`top_menu_document_2012`] with the competition panels filled.
///
/// READ (the reader at `0x624700` in a PES 2012 dump): the panel is fed by
/// flat dotted keys. `error_last_compe` (`NO`/`YES`) and, under `last_compe.`,
/// `compe_id`, `compe_name`, `compe_kind` (the competition-kind enumeration),
/// `banner_file_name`, `cup_file_name`, `ad_filename`, `match_start_time` and
/// under `last_compe.winner.` `name`, `pid`, `division` (enumeration `D5 D4 D3
/// D2 D1 NONE`), `rating`, `team_id`, `team_name` and `last_result`. The panel
/// shows the result only when the flag is not `YES` and `compe_id` is not 0.
/// The notice panel is `error_compe_notice` and, under `compe_notice.`,
/// `compe_id`, `compe_name`, `compe_kind`, `banner_file_name`, `cup_file_name`,
/// `entry_start_time` and `entry_end_time`.
///
/// CHOSEN: `compe_kind` is the kind this server offers, the banner, cup and ad
/// files are empty (the client downloads none), `match_start_time` is when the
/// final ended, and the winner's rating and division come from the ranking
/// the reply is built from (0 and `NONE` for a winner not in it).
pub fn top_menu_document_2012_with(
    players: &[(i64, String, u32)],
    panels: &CompetitionPanels,
) -> String {
    let mut reply = top_menu_base_2012(players);
    // A panel's flag absent reads as "no error", and the reader then shows a
    // zeroed record (READ, 0x624170: the block is cleared at 0x623700 and only
    // `YES` in table 0x5a sets a flag): the Master League Online tile showed a
    // 01/01/1970 result with no winner (OBSERVED). So every panel this server
    // has no data for says so; the two filled below overwrite their own.
    // `docs/pes2012-top-menu.md` has every panel's keys.
    for flag in [
        "error_last_compe",
        "error_compe_notice",
        "error_mlo_last_compe",
        "error_mlo_compe_notice",
        "error_ml_popumar_rank",
        "error_new_video",
        "error_legends_rank",
        "error_commu_versus_rank",
        "error_digest",
    ] {
        reply.set_text(flag, "YES");
    }
    // A dotted name is a path to the client, not a key: its lookup (0xd39600)
    // finds `last_compe` at the top level and then `compe_id` inside it, so
    // each record goes out as a nested object. Sent flat, `compe_id` was never
    // found and the panel said "Unable to obtain Competition Data." though
    // `error_last_compe` was NO (OBSERVED 2026-10-20; READ in
    // `docs/pes2012-top-menu.md`).
    if let Some(last) = &panels.last {
        let rating = players.iter().find(|p| p.0 == last.winner.pid).map(|p| p.2);
        let mut winner = pes_proto::KvMessage::new();
        winner.set_text("name", &last.winner.name);
        winner.set_num("pid", last.winner.pid);
        winner.set_text("division", rating.map_or("NONE", division));
        winner.set_num("rating", i64::from(rating.unwrap_or(0)));
        winner.set_num("team_id", last.winner.team_id);
        winner.set_text("team_name", &last.winner.team_name);
        winner.set_num("last_result", 0);
        let mut record = pes_proto::KvMessage::new();
        record.set_num("compe_id", i64::from(last.compe));
        record.set_text("compe_name", &last.name);
        record.set_text("compe_kind", crate::pes2013_compe::KIND);
        record.set_text("banner_file_name", "");
        record.set_text("cup_file_name", "");
        record.set_text("ad_filename", "");
        record.set_num("match_start_time", last.ended_at);
        record.set_record("winner", winner);
        reply.set_text("error_last_compe", "NO");
        reply.set_record("last_compe", record);
    }
    if let Some(n) = &panels.notice {
        let mut record = pes_proto::KvMessage::new();
        record.set_num("compe_id", i64::from(n.compe));
        record.set_text("compe_name", &n.name);
        record.set_text("compe_kind", crate::pes2013_compe::KIND);
        record.set_text("banner_file_name", "");
        record.set_text("cup_file_name", "");
        record.set_num("entry_start_time", n.entry_start);
        record.set_num("entry_end_time", n.entry_end);
        reply.set_text("error_compe_notice", "NO");
        reply.set_record("compe_notice", record);
    }
    reply.to_payload()
}

fn top_menu_base_2012(players: &[(i64, String, u32)]) -> pes_proto::KvMessage {
    use pes_proto::KvMessage;
    let mut reply = KvMessage::new();
    reply.set_text("result", "NOERR");
    // The reader's first list is the overall `rank_list` (READ, 0x624700: it
    // reads `error_rank`, `rank_list_num` and `rank_list[i]` with the same row
    // fields as the division lists, before `div1_rank_list`). The Overall
    // Rankings panel said "Unable to obtain Ranking Data" while only the
    // division lists were sent.
    let mut all: Vec<&(i64, String, u32)> = players.iter().collect();
    all.sort_by_key(|a| (std::cmp::Reverse(a.2), a.0));
    let rows: Vec<KvMessage> = all
        .into_iter()
        .take(TOP_MENU_ROWS)
        .enumerate()
        .map(|(i, (pid, name, rating))| {
            let mut m = KvMessage::new();
            m.set_text("name", name);
            m.set_num("rank", i as i64 + 1);
            m.set_num("pid", *pid);
            m.set_text("division", division(*rating));
            m.set_text("is_restricted", "NO");
            m
        })
        .collect();
    reply.set_num("rank_list_num", rows.len() as i64);
    reply.set_list("rank_list", rows);
    reply.set_text("error_rank", "NO");
    for (list, error, index) in TOP_MENU_LISTS_2012 {
        let mut rows: Vec<&(i64, String, u32)> = players
            .iter()
            .filter(|p| division_index(p.2) == index)
            .collect();
        rows.sort_by_key(|a| (std::cmp::Reverse(a.2), a.0));
        let rows: Vec<KvMessage> = rows
            .into_iter()
            .take(TOP_MENU_ROWS)
            .enumerate()
            .map(|(i, (pid, name, rating))| {
                let mut m = KvMessage::new();
                m.set_text("name", name);
                m.set_num("rank", i as i64 + 1);
                m.set_num("pid", *pid);
                m.set_text("division", division(*rating));
                m.set_text("is_restricted", "NO");
                m
            })
            .collect();
        reply.set_num(&format!("{list}_num"), rows.len() as i64);
        reply.set_list(list, rows);
        reply.set_text(error, "NO");
    }
    reply
}

/// `ml_skill_level` for a club's league points.
pub fn ml_skill_level(points: i64) -> &'static str {
    SKILL_LEVELS[band(points, &ML_SKILL_LEVEL_FLOORS)]
}

/// A club's Master League division, 1 the top and 5 the bottom.
pub fn ml_division(points: i64) -> u8 {
    5 - band(points, &ML_DIVISION_FLOORS) as u8
}

/// The `manner` grade for this server's 0-to-4 number, the table's own index
/// (CHOSEN: the number a recorded session sent, 3, is taken as an index). Out
/// of range is the nearest end.
pub fn manner(index: i64) -> &'static str {
    MANNERS[index.clamp(0, MANNERS.len() as i64 - 1) as usize]
}

/// `disconnect_rate` for a share of finished matches, in percent. CHOSEN:
/// 95 and over is low, 90 mid, 80 semi-high, anything less high.
pub fn disconnect_rate(finish_rate: u32) -> &'static str {
    match finish_rate {
        95.. => DISCONNECT_RATES[0],
        90..=94 => DISCONNECT_RATES[1],
        80..=89 => DISCONNECT_RATES[2],
        _ => DISCONNECT_RATES[3],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_world::standings::{elo, Finish, START_RATING};

    fn finished_cup() -> pes_world::competition::CompetitionRecord {
        use pes_world::competition::{CompetitionRecord, CompetitionTeam, Entrant, Tie};
        use pes_world::ProfileId;
        let mut r = CompetitionRecord::new(2, 2);
        r.entrants = (1..=2)
            .map(|p| Entrant {
                profile: ProfileId(p),
                name: format!("p{p}"),
                team: Some(CompetitionTeam {
                    id: 10 + p as u16,
                    name: format!("Team {p}"),
                    members: Vec::new(),
                }),
                out: p == 1,
                withdrawn: false,
            })
            .collect();
        r.playoff = vec![ProfileId(1), ProfileId(2)];
        let mut tie = Tie::new(ProfileId(1), ProfileId(2));
        tie.winner = Some(ProfileId(2));
        r.rounds = vec![vec![tie]];
        r
    }

    #[test]
    fn the_pes2012_top_menu_without_a_finished_cup_keeps_its_reply() {
        let plain = top_menu_document_2012(&[]);
        assert_eq!(
            top_menu_document_2012_with(&[], &CompetitionPanels::default()),
            plain
        );
        let doc = pes_proto::KvMessage::parse_payload(&plain);
        // A panel with nothing to show says so; absent, the client renders a
        // zeroed record.
        assert_eq!(doc.text("error_last_compe"), Some("YES"));
        assert_eq!(doc.text("error_mlo_last_compe"), Some("YES"));
        assert_eq!(doc.text("error_digest"), Some("YES"));
        assert!(doc.get("last_compe").is_none());
    }

    #[test]
    fn the_pes2012_top_menu_names_the_latest_winner_and_the_next_open_cup() {
        let finished = [finished_cup()];
        let panels = CompetitionPanels::from_world(
            &finished,
            &[],
            |_| true,
            &CompetitionPanels::default(),
            1_790_000_000,
        );
        let doc = pes_proto::KvMessage::parse_payload(&top_menu_document_2012_with(
            &[(2, "p2".into(), START_RATING)],
            &panels,
        ));
        assert_eq!(doc.text("error_last_compe"), Some("NO"));
        assert_eq!(doc.record("last_compe").unwrap().num("compe_id"), Some(2));
        assert_eq!(
            doc.record("last_compe").unwrap().text("compe_name"),
            Some("Four-Player Cup")
        );
        assert_eq!(
            doc.record("last_compe").unwrap().text("compe_kind"),
            Some("KONAMI_CHAMPIONSHIP")
        );
        assert_eq!(
            doc.record("last_compe").unwrap().num("match_start_time"),
            Some(1_790_000_000)
        );
        assert_eq!(
            doc.record("last_compe")
                .unwrap()
                .record("winner")
                .unwrap()
                .text("name"),
            Some("p2")
        );
        assert_eq!(
            doc.record("last_compe")
                .unwrap()
                .record("winner")
                .unwrap()
                .num("pid"),
            Some(2)
        );
        assert_eq!(
            doc.record("last_compe")
                .unwrap()
                .record("winner")
                .unwrap()
                .num("team_id"),
            Some(12)
        );
        assert_eq!(
            doc.record("last_compe")
                .unwrap()
                .record("winner")
                .unwrap()
                .text("team_name"),
            Some("Team 2")
        );
        assert_eq!(
            doc.record("last_compe")
                .unwrap()
                .record("winner")
                .unwrap()
                .text("division"),
            Some("D5")
        );
        assert_eq!(
            doc.record("last_compe")
                .unwrap()
                .record("winner")
                .unwrap()
                .num("rating"),
            Some(i64::from(START_RATING))
        );
        // The notice is the first cup with room: the Two-Player Cup.
        assert_eq!(doc.text("error_compe_notice"), Some("NO"));
        // The client walks dotted names as paths, so none may be sent flat.
        let payload = top_menu_document_2012_with(&[(2, "p2".into(), START_RATING)], &panels);
        assert!(!payload.contains("last_compe."), "{payload}");
        assert!(!payload.contains("compe_notice."), "{payload}");
        assert_eq!(doc.record("compe_notice").unwrap().num("compe_id"), Some(1));
        assert_eq!(
            doc.record("compe_notice").unwrap().text("compe_name"),
            Some("Two-Player Cup")
        );
        assert!(
            doc.record("compe_notice").unwrap().num("entry_end_time")
                > doc.record("compe_notice").unwrap().num("entry_start_time")
        );
        // A later look at the same finish keeps the time it was first seen.
        let later = CompetitionPanels::from_world(&finished, &[], |_| true, &panels, 1_790_099_999);
        assert_eq!(later.last, panels.last);
        // A cup restored after a restart is unseen: the panel dates it by the
        // record's last activity, not by the clock reading of the restart.
        let mut restored = finished_cup();
        restored.active_at = 1_789_000_000;
        let after_restart = CompetitionPanels::from_world(
            &[restored],
            &[],
            |_| true,
            &CompetitionPanels::default(),
            1_790_099_999,
        );
        assert_eq!(after_restart.last.unwrap().ended_at, 1_789_000_000);
        // A title that does not own the champion shows none.
        let other = CompetitionPanels::from_world(
            &finished,
            &[],
            |_| false,
            &CompetitionPanels::default(),
            1,
        );
        assert!(other.last.is_none());
    }

    #[test]
    fn the_pes2012_top_menu_lists_a_new_player_in_division_five() {
        let doc = pes_proto::KvMessage::parse_payload(&top_menu_document_2012(&[(
            7,
            "Ana".into(),
            START_RATING,
        )]));
        assert_eq!(doc.text("error_div5_rank"), Some("NO"));
        let rows = doc.list("div5_rank_list").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text("name"), Some("Ana"));
        assert_eq!(doc.list("div1_rank_list").unwrap().len(), 0);
        assert_eq!(doc.text("error_rank"), Some("NO"));
        assert_eq!(
            doc.list("rank_list").unwrap().len(),
            1,
            "the overall list the panel reads first"
        );
        let urls = crate::gateinfo::pes2012_urls("http://h:1");
        assert_eq!(urls[0].kind, "RANK");
        assert!(urls
            .iter()
            .any(|u| u.kind == "TOPMENU" && u.url.ends_with("/pes2012/topmenu")));
        assert!(urls.iter().all(|u| u.kind != "NICKNAME"));
    }

    #[test]
    fn a_new_player_is_the_bottom_of_both_bands() {
        assert_eq!(skill_level(START_RATING), "BEGINNER");
        assert_eq!(division(START_RATING), "D5");
        assert_eq!(ml_skill_level(0), "BEGINNER");
        assert_eq!(ml_division(0), 5);
    }

    #[test]
    fn one_win_between_new_players_moves_the_winner_and_only_the_winner() {
        let won = elo(START_RATING, START_RATING, Finish::Win);
        let lost = elo(START_RATING, START_RATING, Finish::Loss);
        assert_eq!(skill_level(won), "AMATEUR");
        assert_eq!(skill_level(lost), "BEGINNER");
        assert_eq!(division(won), "D5");
    }

    #[test]
    fn every_band_is_reachable_and_in_order() {
        let levels: Vec<_> = [0, 510, 570, 650, 750, 870, 5000]
            .iter()
            .map(|r| skill_level(*r))
            .collect();
        assert_eq!(
            levels,
            [
                "BEGINNER",
                "AMATEUR",
                "STANDARD",
                "PROFESSIONAL",
                "TOPPLAYER",
                "SUPERSTAR",
                "SUPERSTAR"
            ]
        );
        let divisions: Vec<_> = [0, 540, 620, 720, 840]
            .iter()
            .map(|r| division(*r))
            .collect();
        assert_eq!(divisions, ["D5", "D4", "D3", "D2", "D1"]);
        assert_eq!(division_of(-3), "D5");
        let ml: Vec<_> = [0, 15, 45, 90, 150]
            .iter()
            .map(|p| ml_division(*p))
            .collect();
        assert_eq!(ml, [5, 4, 3, 2, 1]);
        assert_eq!(ml_skill_level(240), "SUPERSTAR");
    }

    #[test]
    fn the_top_menu_lists_the_five_best_of_each_division() {
        let mut players: Vec<(i64, String, u32)> = (0..7)
            .map(|i| (100 + i, format!("d1-{i}"), 900 + i as u32))
            .collect();
        players.push((7, "d3".into(), 650));
        players.push((8, "d2".into(), 750));
        players.push((9, "new".into(), 500));
        let doc = pes_proto::KvMessage::parse_payload(&top_menu_document(&players));
        assert_eq!(doc.text("result"), Some("NOERR"));
        let d1 = doc.list("rank_list").unwrap();
        assert_eq!(doc.num("rank_list_num"), Some(5));
        assert_eq!(d1[0].num("pid"), Some(106));
        assert_eq!(d1[0].num("rank"), Some(1));
        assert_eq!(d1[0].text("division"), Some("D1"));
        assert_eq!(d1[4].num("rank"), Some(5));
        assert_eq!(
            doc.list("div3_rank_list").unwrap()[0].text("name"),
            Some("d3")
        );
        assert_eq!(doc.num("div4_rank_list_num"), Some(0));
        assert_eq!(
            doc.list("div5_rank_list").unwrap()[0].text("division"),
            Some("D5")
        );
        assert_eq!(doc.text("error_div1_rank"), Some("NO"));
        assert_eq!(division_index(500), 0);
        assert_eq!(division_index(840), 4);
    }

    #[test]
    fn manner_and_disconnect_rate_name_table_entries() {
        assert_eq!(manner(3), "AA");
        assert_eq!(manner(-1), "C");
        assert_eq!(manner(9), "AAA");
        assert_eq!(disconnect_rate(100), "LOW_RATE");
        assert_eq!(disconnect_rate(92), "MID_RATE");
        assert_eq!(disconnect_rate(85), "SEMI_HIGH_RATE");
        assert_eq!(disconnect_rate(10), "HIGH_RATE");
    }
}
