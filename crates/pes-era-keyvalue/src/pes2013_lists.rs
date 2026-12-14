//! PES 2013's lobby player list and room list, as its own parsers read them.
//!
//! Both arrive on list watches (`CMD_REQWATCHL_BLOCKPLAYERLIST`,
//! `CMD_REQWATCHL_ROOMLIST`) and both feed stores the room screen reads later,
//! so a wrong shape does not show where it is sent. It shows in a room, as
//! "You cannot play a Match as there are no other users." (message (512, 92),
//! raised by `FUN_006c81b0` when the room's member count is at most one).
//!
//! Evidence, all OBSERVED (static) from a dump of the running client:
//!
//! - The member count is the number of occupied player slots in the client's
//!   room store (`0x16e99e0`, 100 rooms of 0x3b8 bytes, 8 slots of 0x58 at
//!   +200; `FUN_00581150`), for the room whose id it holds at store+0x173f4.
//! - Only the room-list parser writes those slots: `FUN_00551f80` clears the
//!   store and adds every `room_list` entry through `FUN_00551660`, which runs
//!   the room fields, `gameenv`, the `gamer` list, `team`, `team_flag` and
//!   `score` in turn and drops the entry if any required one fails.
//! - The read codec (`FUN_00ce5bc0`) fails a whole descriptor table on one
//!   missing field, so every field below is sent.
//! - In the mode the room-list watch uses, a `gamer` entry is only accepted if
//!   its pid is already in the lobby player store (`0x16e9f6c`, filled by the
//!   block player list parser `FUN_00555720`; checked in `FUN_0054d230`). A
//!   room whose members the lobby list never named is dropped.
//!
//! Types, as the descriptors give them (4 int32, 5 uint32, 6 int64, 9 text):
//!
//! ```text
//! blockplayer_list[i]  pid:5 name:9 skill_level:9 nickname_id:4 room_id:4
//!                      rating:4 kind:9 lang:9 npid:9 xuid:6 is_restricted:9
//! room_list[i]         room_id:4 status:9 game_phase:9 name:9 gameenv:9
//!                      gamer_num:4 is_nogame:9 is_passwd:9 max_players:4
//!                      match_type:9 is_invite_limit:9 dlcontent:9 enable_guest:9
//!                      team[0]:4 team[1]:4, team_flag[i] while present,
//!                      score[0] and score[1] (score_1st score_2nd score_ex1st
//!                      score_ex2nd score_pk, all 4), both required
//! gamer[i]             pid:5 is_room_owner:9 side:9 enter_no:4 game_no:4
//!                      mpid:5 guest_mpid:5 name:9 xuid:6 is_restricted:9
//!                      lang:9 rating:4
//! ```
//!
//! `gameenv` is read as text and parsed again as a record (`FUN_0054df80`), as
//! is each `gamer` entry, so both go out as nested values. `team[0]` is a
//! getter path into a list `team=[...]`, never a key.
//!
//! Enumerations, read from the client's tables (`FUN_010f97b0`): `side` is
//! `HOME`/`AWAY`; `status` is one of `NA WAITING SETENV GAME RESULT DISCONWAIT
//! RESULTWAIT FORFEITEDGAME RESULTRETURNWAIT`; `game_phase` one of `ENTRY 1ST
//! BREAK1 2ND BREAK2 EX1ST BREAK3 EX2ND BREAK4 PK END`; `match_type` one of
//! `OC_RANKING OC_FREE COMMU COMMU_LEAGUE COMMU_VERSUS COMMU_1VS1_RANK`.

use pes_proto::KvMessage;
use pes_world::ids::wire_pid;
use pes_world::model::{Profile, RoomDetail, RoomOccupant};

use crate::bridge::Phantom;
use crate::playerinfo::{DEFAULT_KIND, DEFAULT_LANG};

pub const BLOCK_PLAYER_LIST: &str = "CMD_REQWATCHL_BLOCKPLAYERLIST";
pub const ROOM_LIST: &str = "CMD_REQWATCHL_ROOMLIST";
/// PES 2012's Community Match room list (OBSERVED, sent from "Play within the
/// Community", with the same list-watch fields as [`ROOM_LIST`]). The rooms
/// are those of the lobby the current community is (see
/// `world::group_lobby`); the replies carry this name. INFERRED that its
/// records are [`ROOM_LIST`]'s: the client's reader is not read.
pub const COMMU_ROOM_LIST: &str = "CMD_REQWATCHL_COMMU_ROOMLIST";

/// One lobby member.
///
/// `skill_level`, `kind` and `lang` are the values `CMD_GET_PLAYERINFO` already
/// reports for a player, so the two lists agree; `skill_level` follows the
/// rating ([`crate::pes2013_division::skill_level`]). `nickname_id`, `npid` and
/// `xuid` are CHOSEN empty: nothing this server holds maps to them.
pub fn block_player(pid: i64, name: &str, rating: i64, room_id: i64) -> KvMessage {
    let mut e = KvMessage::new();
    e.set_num("pid", pid);
    e.set_text("name", name);
    e.set_text(
        "skill_level",
        crate::pes2013_division::skill_level(u32::try_from(rating).unwrap_or(0)),
    );
    e.set_num("nickname_id", 0);
    e.set_num("room_id", room_id);
    e.set_num("rating", rating);
    e.set_text("kind", DEFAULT_KIND);
    e.set_text("lang", DEFAULT_LANG);
    e.set_text("npid", "");
    e.set_num("xuid", 0);
    e.set_text("is_restricted", "NO");
    e
}

/// The whole lobby, for `CMD_REQWATCHL_BLOCKPLAYERLIST`.
pub fn block_player_list(profiles: &[Profile], phantom: Option<&Phantom>) -> KvMessage {
    let mut entries: Vec<KvMessage> = profiles
        .iter()
        .map(|p| {
            block_player(
                i64::from(p.id.0),
                p.name.as_str(),
                i64::from(p.stats.current_rating()),
                0,
            )
        })
        .collect();
    if let Some(ph) = phantom {
        entries.push(block_player(
            i64::from(ph.pid),
            PHANTOM_NAME,
            DEFAULT_RATING,
            0,
        ));
    }
    list_message(BLOCK_PLAYER_LIST, "blockplayer_list", entries)
}

/// Every room in the lobby, for `CMD_REQWATCHL_ROOMLIST`.
///
/// The client replaces its whole store with each message (`FUN_00551f80`), so
/// a push has to carry every room, not the one that changed.
///
/// The client keeps at most [`ROOM_LIST_MAX`] rooms (READ: the list's `list_max`
/// in its command-kind table). Past that, INFERRED, the extras are dropped
/// from the end of the message, so the rooms a player can actually enter are
/// put first and the full ones fill what is left.
/// PES 2012's room record, PES 2011's with six more keys its slot table
/// requires (READ from a dump, element parser `0x540400`): `short_teamname`
/// and `team_name` (text), `total_combination`, `max_combination` and
/// `FD_rank` (numbers), `is_legends_vs_player` (text). Without them the client
/// listed none of the rooms it was sent (OBSERVED, "Room Numbers 0" with one
/// room in the reply). Each `gamer` entry also needs `is_watcher`,
/// `division`, `selfreport_level` and `position_want` (READ, `0x53d650`): one
/// entry that does not parse drops the room. CHOSEN: empty names, zero
/// counts, not a Legends room; nobody watching, no division, `PRO`, `CF`.
pub fn pes2012_rooms(list: &mut KvMessage, users: &[Profile]) {
    let Some(rooms) = list.list("room_list").map(<[KvMessage]>::to_vec) else {
        return;
    };
    let rooms = rooms
        .into_iter()
        .map(|mut r| {
            r.set_text("short_teamname", "");
            r.set_text("team_name", "");
            r.set_num("total_combination", 0);
            r.set_num("max_combination", 0);
            r.set_num("FD_rank", 0);
            r.set_text("is_legends_vs_player", "NO");
            if let Some(gamers) = r.list("gamer").map(<[KvMessage]>::to_vec) {
                let gamers = gamers
                    .into_iter()
                    .map(|mut g| {
                        let name = g
                            .num("pid")
                            .and_then(|pid| users.iter().find(|u| wire_pid(u.id.0) == pid))
                            .map(|u| u.name.as_str().to_string());
                        if let Some(name) = name {
                            g.set_text("name", &name);
                        }
                        g.set_text("is_watcher", "NO");
                        g.set_text("division", "NONE");
                        g.set_text("selfreport_level", "PRO");
                        g.set_text("position_want", "CF");
                        g
                    })
                    .collect();
                r.set_list("gamer", gamers);
            }
            r
        })
        .collect();
    list.set_list("room_list", rooms);
}

/// PES 2012's lobby member, `CMD_REQWATCHL_BLOCKPLAYERLIST`. Its reader
/// (`0x544b40`, READ) requires `pid` (number), `name`, `division`, `room_id`,
/// `rating`, `kind`, `lang`, `npid`, `xuid`, `is_restricted`, `position_want`,
/// `player_name`, `selfreport_level` and `gameplayer_id`. PES 2013's entry
/// lacks the last five, and the reader drops an entry missing any key
/// (INFERRED from the slot reader; OBSERVED effect: no room of the plain room
/// list ever listed, because the room reader, for that command, takes each
/// gamer's name and level from this store and drops a room whose gamer is not
/// in it, `0x53bbf0`). `selfreport_level` is in the client's table `0x48`
/// (`BEGINNER AMA PRO LEG STAR`), which PES 2013's six levels map onto
/// (CHOSEN); `division` is the player's own, `position_want` is `CF` and
/// `gameplayer_id` is 0 (CHOSEN).
pub fn pes2012_block_players(list: &mut KvMessage) {
    let Some(entries) = list.list("blockplayer_list").map(<[KvMessage]>::to_vec) else {
        return;
    };
    let entries = entries
        .into_iter()
        .map(|mut e| {
            let name = e.text("name").unwrap_or_default().to_string();
            let rating = e.num("rating").unwrap_or(0);
            let level = match e.text("skill_level").unwrap_or_default() {
                "AMATEUR" => "AMA",
                "STANDARD" | "PROFESSIONAL" => "PRO",
                "TOPPLAYER" => "LEG",
                "SUPERSTAR" => "STAR",
                _ => "BEGINNER",
            };
            e.set_text("player_name", &name);
            e.set_text("selfreport_level", level);
            e.set_text("division", crate::pes2013_division::division_of(rating));
            e.set_text("position_want", "CF");
            e.set_num("gameplayer_id", 0);
            e
        })
        .collect();
    list.set_list("blockplayer_list", entries);
}

pub fn room_list(rooms: &[RoomDetail], phantom: Option<&Phantom>) -> KvMessage {
    let entries = fit_to_screen(rooms)
        .into_iter()
        .map(|r| room(r, phantom))
        .collect();
    list_message(ROOM_LIST, "room_list", entries)
}

/// Rooms the client keeps in its room list (READ: `list_max=100` for
/// `CMD_REQWATCHL_ROOMLIST` in the command-kind table).
pub const ROOM_LIST_MAX: usize = 100;

/// A room a player can join: waiting, and with a seat free. A room's
/// `max_players` is 2 in [`room`].
fn joinable(room: &RoomDetail) -> bool {
    room.match_state.phase == pes_world::model::MatchPhase::Idle && room.occupants.len() < 2
}

/// At most [`ROOM_LIST_MAX`] rooms, every joinable one before any that is not,
/// each group in the order the World lists them.
fn fit_to_screen(rooms: &[RoomDetail]) -> Vec<&RoomDetail> {
    let (open, closed): (Vec<&RoomDetail>, Vec<&RoomDetail>) =
        rooms.iter().partition(|r| joinable(r));
    open.into_iter().chain(closed).take(ROOM_LIST_MAX).collect()
}

/// The most matches the lobby match list holds (READ: `list_max=50` for
/// `CMD_REQWATCHL_LOBBY_MATCH_LIST` in the command-kind table).
pub const LOBBY_MATCH_MAX: usize = 50;

/// `game_phase` for a match state the client last reported, in the client's
/// enum table `0x23` (READ): `ENTRY`, `1ST`, `BREAK1`, `2ND`, `BREAK2`,
/// `EX1ST`, `BREAK3`, `EX2ND`, `BREAK4`, `PK`, `END`. The reported state runs
/// 0 and 1 for the first half and its break, 2 and 3, 4 and 5, 6 and 7, then
/// the shoot-out (the pairs [`pes_world::model::Period::from_match_state`]
/// uses). CHOSEN: a match whose clock and state are both still zero has not
/// kicked off and reads `ENTRY`.
pub fn game_phase(state: u8, clock: u8) -> &'static str {
    match state {
        0 if clock == 0 => "ENTRY",
        0 => "1ST",
        1 => "BREAK1",
        2 => "2ND",
        3 => "BREAK2",
        4 => "EX1ST",
        5 => "BREAK3",
        6 => "EX2ND",
        7 => "BREAK4",
        _ => "PK",
    }
}

/// The lobby's matches under way, for `CMD_REQWATCHL_LOBBY_MATCH_LIST`.
///
/// READ (`0x625cb0`, `0x6258f0`, `0x6256c0`): `match_num`, then per match
/// `room_name`, `home` and `away` (each a nested record of `name`, `pid`,
/// `xuid` int64, `team_id` and `score`, a nested record of the five periods),
/// `game_phase`, `match_id` and `room_id`, every field required. A room is
/// listed while its match is playing and both captains are known. `name` is
/// the name the captain selected, empty if this process never saw it. CHOSEN:
/// `xuid` 0, `team_id` 0 for a team the World was not told, and the match id
/// `<room>-<results so far + 1>`, the id the result will carry.
///
/// INFERRED: the scene shows what the last message held, so a push after the
/// answer is not needed to list matches already under way; a match that
/// starts while the scene is open appears at its next open. SEAM: a push of
/// `list_type` `ADD` or `DEL` per room change.
pub fn lobby_match_list(rooms: &[RoomDetail]) -> KvMessage {
    let entries = rooms
        .iter()
        .filter(|r| r.match_state.phase == pes_world::model::MatchPhase::Playing)
        .filter_map(lobby_match)
        .take(LOBBY_MATCH_MAX)
        .collect::<Vec<_>>();
    let mut m = KvMessage::new();
    m.set_text(crate::envelope::MSG, "CMD_REQWATCHL_LOBBY_MATCH_LIST");
    m.set_text(crate::envelope::RESULT, "NOERR");
    m.set_num("match_num", entries.len() as i64);
    m.set_list("match_list", entries);
    m.set_text("list_type", "ADD");
    m
}

fn lobby_match(room: &RoomDetail) -> Option<KvMessage> {
    let m = &room.match_state;
    let (home, away) = (m.home?, m.away?);
    let mut e = KvMessage::new();
    e.set_text("room_name", &room.name);
    e.set_record("home", match_side(home, m.home_team, &m.home_goals.0));
    e.set_record("away", match_side(away, m.away_team, &m.away_goals.0));
    e.set_text("game_phase", game_phase(m.state, m.clock));
    e.set_text("match_id", &crate::pes2013_match::live_match_id(room.id));
    e.set_num("room_id", i64::from(room.id.0));
    Some(e)
}

fn match_side(
    profile: pes_world::ids::ProfileId,
    team: Option<u16>,
    goals: &[u8; pes_world::model::PERIODS],
) -> KvMessage {
    let mut s = KvMessage::new();
    s.set_text(
        "name",
        &crate::bridge::selected_name(wire_pid(profile.0)).unwrap_or_default(),
    );
    s.set_num("pid", wire_pid(profile.0));
    s.set_num("xuid", 0);
    s.set_num("team_id", team.map_or(0, i64::from));
    let mut score = KvMessage::new();
    for (key, n) in [
        "score_1st",
        "score_2nd",
        "score_ex1st",
        "score_ex2nd",
        "score_pk",
    ]
    .iter()
    .zip(goals)
    {
        score.set_num(key, i64::from(*n));
    }
    s.set_record("score", score);
    s
}

/// One room.
///
/// `status` follows the room's phase ([`crate::room::RoomState::of_phase`]).
/// `game_phase`, `match_type`, `is_invite_limit`, `dlcontent` and
/// `enable_guest` are CHOSEN: a waiting free-match room open to guests, which
/// is what the client asks for when it creates one (`match_type="OC_FREE"`,
/// `is_invite_limit="NO"`, `enable_guest="YES"`, observed in its
/// `CMD_CREATEJOIN_ROOM`). `max_players=2` is also what it asks for.
/// `gameenv` is the default settings with what the owner last sent in
/// `CMD_SET_GAMEENV` laid over them ([`crate::pes2011::game_env_of`], PES 2011
/// and 2012); the World keeps no room settings.
pub fn room(detail: &RoomDetail, phantom: Option<&Phantom>) -> KvMessage {
    let mut gamers: Vec<KvMessage> = detail.occupants.iter().map(gamer).collect();
    if let Some(ph) = phantom {
        let enter_no = detail.occupants.len() as i64;
        gamers.push(gamer_entry(
            i64::from(ph.pid),
            false,
            enter_no,
            PHANTOM_NAME,
        ));
    }
    let mut r = KvMessage::new();
    r.set_num("room_id", i64::from(detail.id.0));
    r.set_text(
        "status",
        crate::room::RoomState::of_phase(detail.match_state.phase).as_str(),
    );
    r.set_text("game_phase", "ENTRY");
    r.set_text("name", &detail.name);
    // Each field the owner set over the defaults, so a field the owner's
    // record leaves out is still listed.
    let mut env = crate::room::GameEnv::default().record();
    if let Some(set) = crate::pes2011::game_env_of(detail) {
        for (key, value) in set.iter() {
            match value {
                pes_proto::kv::KvValue::Text(v) => env.set_text(key, v),
                pes_proto::kv::KvValue::Number(n) => env.set_num(key, *n),
                _ => &mut env,
            };
        }
    }
    r.set_record("gameenv", env);
    r.set_num("gamer_num", gamers.len() as i64);
    r.set_list("gamer", gamers);
    r.set_text("is_nogame", "NO");
    r.set_text("is_passwd", if detail.locked { "YES" } else { "NO" });
    r.set_num("max_players", 2);
    r.set_text(
        "match_type",
        &crate::pes2011::match_type_of(detail).unwrap_or_else(|| "OC_FREE".to_string()),
    );
    r.set_text("is_invite_limit", "NO");
    r.set_text("dlcontent", "");
    r.set_text("enable_guest", "YES");
    r.set_num_array("team", &[0, 0]);
    match crate::pes2011::team_flag_of(detail) {
        Some(flags) => {
            let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
            r.set_text_array("team_flag", &flags)
        }
        None => r.set_text_array("team_flag", &["YES", "YES", "YES"]),
    };
    r.set_list("score", vec![score(), score()]);
    r
}

/// One side's score. The parser (`FUN_0054f460`) reads exactly two, one per
/// side, and drops the room if either is missing: OBSERVED live, a room sent
/// without `score` passed every other sub-parser and was dropped there.
fn score() -> KvMessage {
    let mut s = KvMessage::new();
    for field in [
        "score_1st",
        "score_2nd",
        "score_ex1st",
        "score_ex2nd",
        "score_pk",
    ] {
        s.set_num(field, 0);
    }
    s
}

fn gamer(occupant: &RoomOccupant) -> KvMessage {
    // The World keeps a profile id per occupant and no name; the name the
    // client shows for a member comes from here. SEAM: carry the occupant's
    // display name in `RoomOccupant` and send it instead of the empty string.
    gamer_entry(
        wire_pid(occupant.profile.0),
        occupant.is_owner,
        i64::from(occupant.position),
        "",
    )
}

/// `side` is CHOSEN by order of entry, HOME first: the client's table has only
/// the two values and no "not yet chosen". `mpid` is the pid, which is what the
/// client itself reports as its `mpid` in `CMD_SEND_P2PSTATUS` (observed:
/// `pid=1,mpid=1,guest_mpid=0`).
fn gamer_entry(pid: i64, owner: bool, enter_no: i64, name: &str) -> KvMessage {
    let mut g = KvMessage::new();
    g.set_num("pid", pid);
    g.set_text("is_room_owner", if owner { "YES" } else { "NO" });
    g.set_text("side", if enter_no == 0 { "HOME" } else { "AWAY" });
    g.set_num("enter_no", enter_no);
    g.set_num("game_no", enter_no);
    g.set_num("mpid", pid);
    g.set_num("guest_mpid", 0);
    g.set_text("name", name);
    g.set_num("xuid", 0);
    g.set_text("is_restricted", "NO");
    g.set_text("lang", DEFAULT_LANG);
    g.set_num("rating", DEFAULT_RATING);
    g
}

/// What the phantom is called wherever a name is required.
const PHANTOM_NAME: &str = "Phantom";

const DEFAULT_RATING: i64 = crate::playerinfo::DEFAULT_RATING;

/// A list watch's message: the count under `<list>_num`, the entries, and the
/// `list_type` the list handler requires (see
/// [`crate::catalog::write_empty_watched_list`]).
fn list_message(command: &str, list: &str, entries: Vec<KvMessage>) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(crate::envelope::MSG, command);
    m.set_text(crate::envelope::RESULT, "NOERR");
    m.set_num(&format!("{list}_num"), entries.len() as i64);
    m.set_list(list, entries);
    m.set_text("list_type", "ADD");
    m
}

/// Who has entered the match, as `CMD_WATCH_ENTRY_GAME`.
///
/// OBSERVED (static, the handler `FUN_006228d0`): the client requires
/// `result="NOERR"`, reads `entry_count`, and counts `entrygame[i].gameNum`
/// for i below it, stopping at the first -1. It sets its all-entered flag only
/// when that count equals `entry_count` and is at least two, and leaves "Establishing
/// communications" only once that flag is set. `pid` is not read. So the list
/// carries the entered players only and `entry_count` is their number, not the
/// room's capacity; a roster padded with -1 slots, as a recorded session carries,
/// never passes.
pub fn entry_game(peers: &[pes_world::model::PeerRecord]) -> KvMessage {
    let mut entered: Vec<(i64, i64)> = peers
        .iter()
        .filter_map(|p| {
            p.participant_slot
                .map(|slot| (i64::from(slot), wire_pid(p.profile.0)))
        })
        .collect();
    entered.sort();
    let entries = entered
        .iter()
        .map(|(slot, pid)| {
            let mut e = KvMessage::new();
            e.set_num("pid", *pid);
            e.set_num("gameNum", *slot);
            e
        })
        .collect();
    let mut m = crate::watches::push(crate::watches::WATCH_ENTRY_GAME);
    m.set_num("entry_count", entered.len() as i64);
    m.set_list("entrygame", entries);
    m
}

/// `CMD_WATCH_NOTICE`, one peer telling another it is there.
///
/// OBSERVED (static, the watcher at `0x6a6560`): the client requires
/// `result="NOERR"` and reads `data` as text, collecting distinct values until
/// it has one per peer in its room; after 60 s it marks the missing peers
/// failed. What a client sends as `data` in `CMD_SEND_NOTICE` is its own pid
/// as decimal text (`0x591080`), so a peer's notice carries that peer's pid.
pub fn notice(data: &str) -> KvMessage {
    let mut m = crate::watches::push("CMD_WATCH_NOTICE");
    m.set_text("data", data);
    m
}

/// Remove entries from a list the client holds.
///
/// OBSERVED (static, the list handler `0x12fd870`): the client keeps a list
/// watch's entries by their id field and merges each message into them.
/// `list_type="ADD"` adds or replaces the entries it carries and removes
/// nothing, so an empty list leaves the old entries in place (observed: a
/// closed room still listed). Only `list_type="DEL"` removes, by id.
pub fn delete(command: &str, list: &str, id_key: &str, ids: &[i64]) -> KvMessage {
    let entries = ids
        .iter()
        .map(|id| {
            let mut e = KvMessage::new();
            e.set_num(id_key, *id);
            e
        })
        .collect::<Vec<_>>();
    let mut m = list_message(command, list, entries);
    m.set_text("list_type", "DEL");
    m
}
