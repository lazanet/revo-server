//! PES 2013's community versus results: how a player has done against each
//! member of a community, served over HTTP under the client's `COMMU_STATS`
//! url kind.
//!
//! # What the client sends and reads
//!
//! OBSERVED (static, `pes13-online.bin`, read 2026-10-02):
//!
//! - `CMD_GET_COMMU_MEMBERSRESULTSLIST_VS`, built at `0x565590` on the
//!   community service's request object `+0x1d528`, sends `commu_id` (the
//!   current community, `svc+0x20494`), `pid` (the player's own, from the
//!   global read by `0x54cff0`) and `stats_pid` (its argument), all numbers.
//!   It is sent by the community ranking scene (request `0x577b50` mode 1,
//!   `stats_pid` from the scene's `+0x3a74`; poll `0x577c00`). The reply goes
//!   through `0x59a770` (`result`, error slot `0x1d`) and then `0x565640`,
//!   which reads `stats_num` (u32, refused above 100) and `stats_list`
//!   through the element reader `0x5a70a0`.
//! - `CMD_GET_COMMU_MEMBERSRESULTS_VS`, built at `0x61be90` (called from the
//!   session scene at `0x5d5e40` and `0x5d79d2`, on the object `0x5d7db0`
//!   returns), sends `oppo_pid` (the scene's `+0x20c`) and `pid` (the
//!   player's own), both numbers. Its reply `0x61bf00` needs `result` to be
//!   `NOERR` and reads `stats` through the same `0x5a70a0`, count 1.
//!   A second builder, `0x563280` (`commu_id`, `oppo_pid`, `uri`), and its
//!   reader `0x563330` (the long record of `0x59deb0`: counts, averages,
//!   score, shots) have no caller and no reference anywhere in the image, so
//!   that shape is never asked for.
//! - `0x5a70a0` reads each element `<name>[i]` (one element, `[0]`, when the
//!   count is 1) as `pid` (uint32) and `name` (text, at most 96 bytes kept),
//!   then `stats` through `0x5a33c0` with count 1: `stats[0]` holding
//!   `win_count`, `draw_count` and `lose_count` (uint32). Codec descriptors at
//!   `0x5a7440` and `0x5a33c0` (`corpus/pes2013/reference/codec-tables.txt`).
//!
//! INFERRED from the names and from which pid each builder fills: an element
//! is one member and the record is `stats_pid`'s (or the asker's) results
//! against that member.
//!
//! # What this server answers
//!
//! CHOSEN, since nothing establishes Konami's rules:
//! - Every finished match between two players counts, whatever the mode. The
//!   community match itself is arranged by the session service
//!   (`CMD_JOIN_SESSION`) and played in a room, so it reaches [`book`] as any
//!   room's result does; restricting the record to its matches would be a
//!   filter there. A match played in a session of another kind than 1 VS 1
//!   is not a head-to-head and is not booked (see "Multi-player free
//!   matches" below). A match that ended abnormally counts for nobody, as in
//!   `crate::pes2013_ml`.
//! - Each player's record is booked from the result their own connection
//!   receives, so a player who had left before the result has no entry for
//!   that match while their opponent does.
//! - The list holds every other member of the community the request names,
//!   in pid order, at most [`LIST_MAX`], including members never played
//!   (all counts 0). A community this process has not seen described since
//!   it started lists nobody; the World describes a player's own community
//!   at every login (the joined list), so a member's community is known as
//!   soon as one of its members has logged in.
//!
//! # The played-user list
//!
//! OBSERVED (static, read 2026-10-02): `CMD_GET_WIDGET_PLAYEDUSERLIST` is an
//! HTTP command of kind `WIDGET` (the command table), built by the session
//! module's slot 1 (`0x557b40`, sending the player's own `pid`). It is the
//! first thing the session overlay's opening job (`0xb519e0`, state 2,
//! `0xb50d20`) fetches while the network state's `+0x198` is set, which a
//! reset sets (`0x55b670`). Its reply (`0x559640`) needs `result` `NOERR`,
//! then reads `play_num` (u32) and `play_list[i]` (u32) for each. With no URL
//! of the kind the command fails inside the client and the overlay shows its
//! communication error (`0x1fb00d2`, through `0x556ba0` and `0xb50a80`) before
//! anything else is sent. INFERRED from the name and the set it fills
//! (`0x535f80` looks a pid up in it): the players this one has played.
//! CHOSEN: those with a booked result in [`VERSUS_KEY`], in pid order, at
//! most [`PLAYED_MAX`].
//!
//! # Multi-player free matches
//!
//! READ (static, `pes13-online.bin`, 2026-10-04). The community record's
//! reader (`0x59e910`) keeps `member_num`, `login_member_num`,
//! `commu_total_rank`, `one_free_match_num`, `team_free_match_num`,
//! `team_rank_match_num` and `win_average` in that order, and `0x575f40`
//! copies them into a community list row (`+0x148`, `+0x14c`, `+0x150`,
//! `+0x154`, `+0x158`, `+0x15c`, `+0x160`). The list's value column
//! (`0x6b0cd0`, switch on `+0x180` at `0x6b101d`) shows one of them under a
//! label: 0 `+0x148` "Membership size" (`0x2bc02d7`), 1 `+0x154` "Community
//! Match" (`0x2bc0283`), 2 `+0x15c` "Inter Community Match" (`0x2bc0290`), 3
//! `+0x158` "Multi-player Free Match" (`0x3c8000b`), 4 `+0x160` "Inter
//! Community Match Win Rate" (`0x2bc02d4`, the value divided by 100.0 and
//! printed `%3.1f`, `0x2bc02f8`). Messages are `dt05_e.img` section << 16 |
//! record. So `team_free_match_num` is the community's count of multi-player
//! free matches; nothing in the image puts it anywhere else.
//!
//! INFERRED from the client's help text (`dt05_e.img`): "In a Community
//! Match, you can play a 1 vs 1 online match against another member of your
//! Community ... you will be able to check the match records between
//! individual members" (`0x790086`), and the offline community's "Individual
//! Match Records only keep records of 1 VS 1 Matches between Users"
//! (`0x79006b`). So the versus results this module serves are 1 VS 1 records,
//! and a multi-player free match books nobody's head-to-head, side leaders
//! included.
//!
//! CHOSEN: a multi-player free match counts for the community whose session
//! it was played in (not a friends' session) once it is stored, whatever its
//! end but an abnormal one. Every member who receives the result keeps the
//! match id in their own record ([`TEAM_FREE_PREFIX`]), and a community's
//! count is the distinct ids kept for it ([`team_free_matches`]).
//!
//! # Inter Community Matches
//!
//! A pairing of two `TEAM_RANK_MATCH` sessions (`pes_world::world::teamrank`)
//! is played in the home team's room, and its result carries both sessions:
//! the home one and, as `opponent`, the away one, so each side's community is
//! known. CHOSEN: each member who receives the result keeps the match id
//! with its own side's community and result ([`TEAM_RANK_PREFIX`]); a
//! community's tally is its distinct ids ([`inter_community_tally`]), which
//! is what its record's `team_rank_match_num` and `win_average` and the
//! top-100 board read (`crate::pes2013_commu_standings`). A match that ended
//! abnormally counts for nobody, and nobody's head-to-head books it.
//!
//! Records are kept per player under [`VERSUS_KEY`], one field per opponent
//! (`"<win>,<draw>,<lose>"`), and stored through the World when the player
//! next sends one of `crate::pes2013_commu`'s commands; the in-memory copy,
//! which is what the HTTP side reads, is current at once.

use pes_world::ids::wire_pid;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, OnceLock};

use pes_proto::KvMessage;
use pes_world::command::{MatchEndReason, Message};
use pes_world::model::{GroupRecord, Side};
use pes_world::session_room::{SessionKind, SessionMatch};

use crate::envelope::{self, ResultCode};
use crate::player_settings::PlayerSettings;

/// The `SaveProfileData` key a player's versus record is kept under. CHOSEN.
pub const VERSUS_KEY: &str = "pes2013.commuversus";

/// The prefix of a versus record's field that keeps one multi-player free
/// match the player played: `"<prefix><match id>"`, its value the community
/// whose session it was. CHOSEN.
pub const TEAM_FREE_PREFIX: &str = "teamfree:";

/// The prefix of a versus record's field that keeps one Inter Community
/// Match the player played: `"<prefix><match id>"`, its value
/// `"<community>,<W|D|L>"`, the player's own side's community and result.
/// CHOSEN.
pub const TEAM_RANK_PREFIX: &str = "teamrank:";

/// The most multi-player free matches (and, apart, Inter Community Matches)
/// one player's record keeps, the oldest dropped first. CHOSEN, to bound the
/// record.
pub const TEAM_FREE_KEPT: usize = 500;

/// Where `COMMU_STATS` is served; the path is this project's.
pub const HTTP_PATH: &str = "/pes2013/commu/stats";

/// Where `WIDGET` is served; the path is this project's.
pub const WIDGET_PATH: &str = "/pes2013/widget";

/// The most players the played-user list carries. CHOSEN: the reader
/// (`0x559640`) takes any `play_num`; this bounds the reply.
pub const PLAYED_MAX: usize = 100;

const PLAYED: &str = "CMD_GET_WIDGET_PLAYEDUSERLIST";

/// The most members a list carries. OBSERVED: `0x565640` refuses a
/// `stats_num` above 100.
pub const LIST_MAX: usize = 100;

const LIST: &str = "CMD_GET_COMMU_MEMBERSRESULTSLIST_VS";
const ONE: &str = "CMD_GET_COMMU_MEMBERSRESULTS_VS";

/// One player's results against one opponent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub win: i64,
    pub draw: i64,
    pub lose: i64,
}

impl Tally {
    fn parse(text: &str) -> Self {
        let mut n = text
            .split(',')
            .map(|v| v.trim().parse::<i64>().unwrap_or(0));
        Tally {
            win: n.next().unwrap_or(0),
            draw: n.next().unwrap_or(0),
            lose: n.next().unwrap_or(0),
        }
    }

    fn text(&self) -> String {
        format!("{},{},{}", self.win, self.draw, self.lose)
    }
}

#[derive(Default)]
struct Known {
    /// Each World group's members, by pid, with the name it was described
    /// with, as last described to any connection.
    members: HashMap<i64, BTreeMap<i64, String>>,
    /// Each World group's name, as last described.
    names: HashMap<i64, String>,
    /// Players whose record changed since it was last stored.
    unsaved: HashSet<i64>,
}

fn known() -> MutexGuard<'static, Known> {
    static KNOWN: OnceLock<Mutex<Known>> = OnceLock::new();
    KNOWN
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Remember who is in each community the World just described. Every view
/// the World sends carries the whole member list.
pub fn observe(message: &Message) {
    let Message::GroupRecords { groups, .. } = message else {
        return;
    };
    observe_groups(groups);
}

/// The same, for the groups storage held at start-up
/// (`pes_world::World::group_records_of_title`), so a community whose members
/// have not logged in since the process started is still ranked.
pub fn observe_groups(groups: &[GroupRecord]) {
    let mut known = known();
    for g in groups {
        let members = g
            .members
            .iter()
            .map(|m| (wire_pid(m.profile.0), m.name.as_str().to_string()))
            .collect();
        known.members.insert(i64::from(g.group.id.0), members);
        known
            .names
            .insert(i64::from(g.group.id.0), g.group.name.clone());
    }
}

/// `pid`'s record against `oppo`.
pub fn tally(store: &PlayerSettings, pid: i64, oppo: i64) -> Tally {
    store
        .field(pid, VERSUS_KEY, &oppo.to_string())
        .map(|t| Tally::parse(&t))
        .unwrap_or_default()
}

/// Book a result for `pid`, the player whose connection received it.
pub fn book(store: &PlayerSettings, pid: i64, message: &Message) {
    let Message::MatchResult {
        winner,
        reason,
        home,
        away,
        session,
        ..
    } = message
    else {
        return;
    };
    if matches!(reason, MatchEndReason::Abnormal) {
        return;
    }
    if let Some(session) = session {
        note_team_free_match(store, pid, session);
        note_team_rank_match(store, pid, *winner, session);
        // Only a 1 VS 1 session's match is a head-to-head; see the module
        // doc, "Multi-player free matches".
        if session.key.kind != SessionKind::FreeMatch1v1 {
            return;
        }
    }
    let (home, away) = match (home, away) {
        (Some(h), Some(a)) => (wire_pid(h.0), wire_pid(a.0)),
        _ => return,
    };
    let (side, oppo) = if home == pid {
        (Side::Home, away)
    } else if away == pid {
        (Side::Away, home)
    } else {
        return;
    };
    if oppo == pid {
        return;
    }
    let mut t = tally(store, pid, oppo);
    match winner {
        None => t.draw += 1,
        Some(w) if *w == side => t.win += 1,
        Some(_) => t.lose += 1,
    }
    let mut fields = store.get(pid, VERSUS_KEY).unwrap_or_default();
    let key = oppo.to_string();
    match fields.iter_mut().find(|(k, _)| *k == key) {
        Some((_, v)) => *v = t.text(),
        None => fields.push((key, t.text())),
    }
    if store.save(pid, VERSUS_KEY, fields) {
        known().unsaved.insert(pid);
    }
}

/// Keep, in `pid`'s record, that `pid` played the multi-player free match a
/// community session recorded. Each player keeps the matches they played, so
/// a community's count survives any one member leaving before the result.
fn note_team_free_match(store: &PlayerSettings, pid: i64, session: &SessionMatch) {
    let SessionMatch {
        key,
        recorded,
        sides,
        ..
    } = session;
    let Some(id) = recorded else { return };
    if key.kind != SessionKind::TeamFreeMatch || key.friends || key.community == 0 {
        return;
    }
    if !sides.iter().any(|(p, _)| wire_pid(p.0) == pid) {
        return;
    }
    let field = format!("{TEAM_FREE_PREFIX}{}", id.0);
    let mut fields = store.get(pid, VERSUS_KEY).unwrap_or_default();
    if fields.iter().any(|(k, _)| *k == field) {
        return;
    }
    fields.push((field, key.community.to_string()));
    let mut kept: Vec<u64> = fields
        .iter()
        .filter_map(|(k, _)| k.strip_prefix(TEAM_FREE_PREFIX)?.parse().ok())
        .collect();
    if kept.len() > TEAM_FREE_KEPT {
        kept.sort_unstable();
        let oldest: HashSet<String> = kept[..kept.len() - TEAM_FREE_KEPT]
            .iter()
            .map(|id| format!("{TEAM_FREE_PREFIX}{id}"))
            .collect();
        fields.retain(|(k, _)| !oldest.contains(k));
    }
    if store.save(pid, VERSUS_KEY, fields) {
        known().unsaved.insert(pid);
    }
}

/// Keep, in `pid`'s record, how `pid`'s community did in the Inter Community
/// Match a pairing of two sessions recorded: `"<prefix><match id>"`, its
/// value `"<community>,<W|D|L>"`. Each member keeps its own side's, so both
/// communities' counts are kept by their own members.
fn note_team_rank_match(
    store: &PlayerSettings,
    pid: i64,
    winner: Option<Side>,
    session: &SessionMatch,
) {
    let SessionMatch {
        key,
        recorded,
        sides,
        opponent,
    } = session;
    let (Some(id), Some(opponent)) = (recorded, opponent) else {
        return;
    };
    if key.kind != SessionKind::TeamRankMatch {
        return;
    }
    let Some(side) = sides
        .iter()
        .find(|(p, _)| wire_pid(p.0) == pid)
        .map(|(_, side)| *side)
    else {
        return;
    };
    let community = match side {
        Side::Home => key.community,
        Side::Away => opponent.community,
    };
    if community == 0 {
        return;
    }
    let verdict = match winner {
        None => "D",
        Some(w) if w == side => "W",
        Some(_) => "L",
    };
    let field = format!("{TEAM_RANK_PREFIX}{}", id.0);
    let mut fields = store.get(pid, VERSUS_KEY).unwrap_or_default();
    if fields.iter().any(|(k, _)| *k == field) {
        return;
    }
    fields.push((field, format!("{community},{verdict}")));
    let mut kept: Vec<u64> = fields
        .iter()
        .filter_map(|(k, _)| k.strip_prefix(TEAM_RANK_PREFIX)?.parse().ok())
        .collect();
    if kept.len() > TEAM_FREE_KEPT {
        kept.sort_unstable();
        let oldest: HashSet<String> = kept[..kept.len() - TEAM_FREE_KEPT]
            .iter()
            .map(|id| format!("{TEAM_RANK_PREFIX}{id}"))
            .collect();
        fields.retain(|(k, _)| !oldest.contains(k));
    }
    if store.save(pid, VERSUS_KEY, fields) {
        known().unsaved.insert(pid);
    }
}

/// `commu_id`'s Inter Community Matches, won, drawn and lost, as any member
/// who played one keeps it.
pub fn inter_community_tally(store: &PlayerSettings, commu_id: i64) -> Tally {
    let mut seen: HashMap<String, char> = HashMap::new();
    for (_, fields) in store.records(VERSUS_KEY) {
        for (k, v) in fields {
            let Some(id) = k.strip_prefix(TEAM_RANK_PREFIX) else {
                continue;
            };
            let Some((community, verdict)) = v.split_once(',') else {
                continue;
            };
            if community.trim().parse::<i64>() == Ok(commu_id) {
                if let Some(c) = verdict.trim().chars().next() {
                    seen.insert(id.to_string(), c);
                }
            }
        }
    }
    seen.values().fold(Tally::default(), |t, c| match c {
        'W' => Tally {
            win: t.win + 1,
            ..t
        },
        'D' => Tally {
            draw: t.draw + 1,
            ..t
        },
        _ => Tally {
            lose: t.lose + 1,
            ..t
        },
    })
}

/// `pid`'s own Inter Community Matches for `commu_id`, won, drawn and lost,
/// from `pid`'s own record.
pub fn member_inter_community_tally(store: &PlayerSettings, pid: i64, commu_id: i64) -> Tally {
    let mut t = Tally::default();
    for (k, v) in store.get(pid, VERSUS_KEY).unwrap_or_default() {
        if k.strip_prefix(TEAM_RANK_PREFIX).is_none() {
            continue;
        }
        let Some((community, verdict)) = v.split_once(',') else {
            continue;
        };
        if community.trim().parse::<i64>() != Ok(commu_id) {
            continue;
        }
        match verdict.trim().chars().next() {
            Some('W') => t.win += 1,
            Some('D') => t.draw += 1,
            Some(_) => t.lose += 1,
            None => {}
        }
    }
    t
}

/// How many multi-player free matches `commu_id`'s sessions recorded, as any
/// player who played one keeps it.
pub fn team_free_matches(store: &PlayerSettings, commu_id: i64) -> i64 {
    let community = commu_id.to_string();
    let mut ids = HashSet::new();
    for (_, fields) in store.records(VERSUS_KEY) {
        for (k, v) in fields {
            if let Some(id) = k.strip_prefix(TEAM_FREE_PREFIX) {
                if v == community {
                    ids.insert(id.to_string());
                }
            }
        }
    }
    ids.len() as i64
}

/// The opponents' fields of a versus record: those named by a pid.
fn opponent(key: &str) -> Option<i64> {
    key.parse().ok()
}

/// Mark `pid`'s record as changed since it was last stored, for a booking
/// kept in the same record elsewhere (`crate::pes2013_commu_completion`).
pub(crate) fn mark_unsaved(pid: i64) {
    known().unsaved.insert(pid);
}

/// Whether `pid`'s record changed since it was last stored, clearing the mark.
pub fn take_unsaved(pid: i64) -> bool {
    known().unsaved.remove(&pid)
}

/// The players `pid` has a finished match against, by pid, at most
/// [`PLAYED_MAX`].
pub fn played(store: &PlayerSettings, pid: i64) -> Vec<i64> {
    let mut out: Vec<i64> = store
        .get(pid, VERSUS_KEY)
        .unwrap_or_default()
        .iter()
        .filter_map(|(k, _)| opponent(k))
        .filter(|p| *p != pid)
        .collect();
    out.sort_unstable();
    out.dedup();
    out.truncate(PLAYED_MAX);
    out
}

/// Every World group described since this process started, by id, with its
/// name: the communities `crate::pes2013_commu_standings` ranks besides the
/// home cities.
pub fn known_groups() -> Vec<(i64, String)> {
    let known = known();
    let mut out: Vec<(i64, String)> = known
        .members
        .keys()
        .map(|id| (*id, known.names.get(id).cloned().unwrap_or_default()))
        .collect();
    out.sort_unstable();
    out
}

/// `pid`'s record against every opponent, summed.
pub fn total_tally(store: &PlayerSettings, pid: i64) -> Tally {
    store
        .get(pid, VERSUS_KEY)
        .unwrap_or_default()
        .iter()
        .filter(|(k, _)| opponent(k).is_some_and(|o| o != pid))
        .fold(Tally::default(), |sum, (_, v)| {
            let t = Tally::parse(v);
            Tally {
                win: sum.win + t.win,
                draw: sum.draw + t.draw,
                lose: sum.lose + t.lose,
            }
        })
}

/// `pid`'s record against every other member of `commu_id`, summed.
pub fn community_tally(store: &PlayerSettings, pid: i64, commu_id: i64) -> Tally {
    members(store, commu_id)
        .keys()
        .filter(|m| **m != pid)
        .fold(Tally::default(), |sum, oppo| {
            let t = tally(store, pid, *oppo);
            Tally {
                win: sum.win + t.win,
                draw: sum.draw + t.draw,
                lose: sum.lose + t.lose,
            }
        })
}

/// The members of `commu_id`: a home city's from the store, a World group's
/// as last described.
pub fn members(store: &PlayerSettings, commu_id: i64) -> BTreeMap<i64, String> {
    if let Some(city) = crate::pes2013_commu::default_commu_city(commu_id) {
        return store
            .records(crate::pes2013_commu::DEFAULT_COMMU_KEY)
            .into_iter()
            .filter(|(_, f)| {
                f.iter()
                    .any(|(k, v)| k == "city_id" && v.parse() == Ok(city))
            })
            .map(|(pid, f)| {
                let kept = f
                    .iter()
                    .find(|(k, _)| k == "name")
                    .map(|(_, v)| v.as_str())
                    .unwrap_or_default();
                (pid, crate::pes2013_commu::city_member_name(pid, kept))
            })
            .collect();
    }
    known().members.get(&commu_id).cloned().unwrap_or_default()
}

/// A player's name from any community they were described in.
pub fn known_name(pid: i64) -> String {
    known()
        .members
        .values()
        .find_map(|m| m.get(&pid).cloned())
        .unwrap_or_default()
}

/// One element as `0x5a70a0` reads it.
fn element(pid: i64, name: &str, t: Tally) -> KvMessage {
    let mut stats = KvMessage::new();
    stats.set_num("win_count", t.win);
    stats.set_num("draw_count", t.draw);
    stats.set_num("lose_count", t.lose);
    let mut e = KvMessage::new();
    e.set_num("pid", pid);
    e.set_text("name", name);
    e.set_list("stats", vec![stats]);
    e
}

/// The body for a `COMMU_STATS` request, or `None` for any other path or
/// command.
pub fn http_document(
    store: &PlayerSettings,
    path: &str,
    form: &[(String, String)],
) -> Option<String> {
    if path != HTTP_PATH && path != WIDGET_PATH {
        return None;
    }
    let field = |k: &str| form.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let num = |k: &str| field(k).and_then(|v| v.trim().parse::<i64>().ok());
    let mut reply = KvMessage::new();
    reply.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    match field("msg")? {
        PLAYED if path == WIDGET_PATH => {
            let played = played(store, num("pid").unwrap_or(0));
            reply.set_num("play_num", played.len() as i64);
            reply.set_num_array("play_list", &played);
        }
        _ if path == WIDGET_PATH => return None,
        LIST => {
            let commu = num("commu_id").unwrap_or(0);
            let of = num("stats_pid").or_else(|| num("pid")).unwrap_or(0);
            let list: Vec<KvMessage> = members(store, commu)
                .into_iter()
                .filter(|(pid, _)| *pid != of)
                .take(LIST_MAX)
                .map(|(pid, name)| element(pid, &name, tally(store, of, pid)))
                .collect();
            reply.set_num("stats_num", list.len() as i64);
            reply.set_list("stats_list", list);
        }
        ONE => {
            let me = num("pid").unwrap_or(0);
            let oppo = num("oppo_pid").unwrap_or(0);
            reply.set_list(
                "stats",
                vec![element(oppo, &known_name(oppo), tally(store, me, oppo))],
            );
        }
        _ => return None,
    }
    Some(reply.to_payload())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tally_survives_its_text() {
        let t = Tally {
            win: 3,
            draw: 1,
            lose: 2,
        };
        assert_eq!(Tally::parse(&t.text()), t);
        assert_eq!(Tally::parse(""), Tally::default());
    }

    use pes_world::ids::{MatchId, ProfileId};
    use pes_world::session_room::SessionKey;

    fn key(kind: SessionKind, community: i64) -> SessionKey {
        SessionKey {
            kind,
            friends: false,
            community,
        }
    }

    /// A result of a match in a community session, from `pid`'s side.
    fn result(
        reason: MatchEndReason,
        winner: Option<Side>,
        kind: SessionKind,
        opponent: Option<SessionKey>,
    ) -> Message {
        Message::MatchResult {
            room: pes_world::ids::RoomId(1),
            winner,
            reason,
            score: pes_world::model::Score::default(),
            home: Some(ProfileId(1)),
            away: Some(ProfileId(2)),
            lines: Vec::new(),
            session: Some(SessionMatch {
                key: key(kind, 7),
                recorded: Some(MatchId(5)),
                sides: vec![(ProfileId(1), Side::Home), (ProfileId(2), Side::Away)],
                opponent,
            }),
        }
    }

    /// A 1 VS 1 played in a community is a head-to-head and nothing else: it
    /// is neither an Inter Community Match nor a multi-player free match.
    #[test]
    fn a_one_against_one_is_not_a_team_match() {
        let store = PlayerSettings::default();
        let m = result(
            MatchEndReason::Normal,
            Some(Side::Home),
            SessionKind::FreeMatch1v1,
            None,
        );
        book(&store, 1, &m);
        assert_eq!(tally(&store, 1, 2).win, 1);
        assert_eq!(inter_community_tally(&store, 7), Tally::default());
        assert_eq!(team_free_matches(&store, 7), 0);
    }

    /// A forfeit or a give-up has a winner and counts like a result; only a
    /// match abandoned with nobody winning counts for nobody.
    #[test]
    fn a_forfeited_community_match_is_booked_and_an_abandoned_one_is_not() {
        let store = PlayerSettings::default();
        for reason in [MatchEndReason::Forfeited, MatchEndReason::GaveUp] {
            book(
                &store,
                1,
                &result(reason, Some(Side::Away), SessionKind::FreeMatch1v1, None),
            );
        }
        assert_eq!(tally(&store, 1, 2).lose, 2);
        book(
            &store,
            1,
            &result(
                MatchEndReason::Abnormal,
                None,
                SessionKind::FreeMatch1v1,
                None,
            ),
        );
        assert_eq!(tally(&store, 1, 2).draw, 0);

        // The same for the Inter Community tally.
        let rank = result(
            MatchEndReason::Forfeited,
            Some(Side::Away),
            SessionKind::TeamRankMatch,
            Some(key(SessionKind::TeamRankMatch, 8)),
        );
        book(&store, 1, &rank);
        book(&store, 2, &rank);
        assert_eq!(
            inter_community_tally(&store, 8),
            Tally {
                win: 1,
                draw: 0,
                lose: 0
            }
        );
        assert_eq!(
            inter_community_tally(&store, 7),
            Tally {
                win: 0,
                draw: 0,
                lose: 1
            }
        );
    }
}
