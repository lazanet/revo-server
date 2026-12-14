//! PES 2010's own spellings, where they differ from PES 2013's.
//!
//! PES 2010 is this era's frame and keys with a vocabulary of its own. Every
//! name here is READ from `pes2010.exe` (not packed; addresses
//! are virtual, image base 0x400000), the function given beside each.
//! `corpus/pes2010/reference/message-table.txt` holds what the client sends and
//! `corpus/pes2010/reference/enums.txt` the text values its readers accept.

use pes_proto::KvMessage;
use pes_world::ids::wire_pid;
use pes_world::ids::{ProfileId, RoomId};
use pes_world::model::{PeerRecord, Profile};

use crate::envelope::{self, ResultCode};
use crate::lists::ListFrames;

/// The block player list, `MSG_REQBLOCKPLAYERLIST`'s four frames.
///
/// The network layer's handler (0x106bcc0) compares each frame's `msg` with
/// these four names. The data frame needs `result="NOERR"`, then
/// `block_player_num` (at most 100) and `block_player_list[i]` for each entry,
/// a record whose `pid` must be present and non-zero (0x106b2b0); a missing
/// count fails the list, which the client shows as "An error has occurred."
/// (OBSERVED with PES 2013's `blockplayer_list_num`). Its republisher
/// (0x106b6a0) writes the same two names back, nested: `block_player_list=[{..}]`.
pub const BLOCK_PLAYER_LIST: ListFrames = ListFrames {
    request: "MSG_REQBLOCKPLAYERLIST",
    start: "MSG_BLOCKPLAYERLISTSTART",
    data: "MSG_BLOCKPLAYERLISTDATA",
    end: "MSG_BLOCKPLAYERLISTEND",
    count: "block_player_num",
    entries: "block_player_list",
};

/// The room list. The handler (0xbb9200) reads `count` and `roomList[i]`,
/// which are [`crate::lists::ROOM_LIST`]'s names; the lobby screen then reads
/// each room's `match_type`, `room_id`, `status`, `game_phase`, `name`,
/// `gameenv`, the teams, scores, flags and `gamer[i]` (0x733eb0), the fields
/// [`crate::roomlist::RoomRecord`] writes.
pub const ROOM_LIST: ListFrames = crate::lists::ROOM_LIST;

/// A lobby player's `kind`: enum 0x29 is `AMA`, `PRO`, `LEG` (READ, the
/// reader at 0x72cf3a passes it through 0xbb0110 with 0x29). PES 2013's
/// `NORMAL` is in another of this client's enums and not this one. Which a
/// player is, nothing here establishes: `AMA` is CHOSEN.
pub const KIND: &str = "AMA";

/// A lobby player's `division`: enum 0x16, `D3C` to `D1` and `NONE` (READ).
/// The lowest, which a player with no rating history is in.
pub const DIVISION: &str = "D3C";

/// Enum 0x16's five divisions, lowest first (READ). The Division Rankings
/// screens index the same five, 0 for the lowest and 4 for Division 1
/// (0x5f0ad0, 0x73bb60), so a rating's index is the one the rankings board
/// narrows by.
pub const DIVISIONS: [&str; 5] = ["D3C", "D3B", "D3A", "D2", "D1"];

/// The `division` text for a rating: the rating's band
/// ([`crate::pes2013_division::division_index`]) as a position in
/// [`DIVISIONS`]. CHOSEN: nothing establishes Konami's rule, and the bands are
/// the ones the rankings board already uses, so a lobby row and the board
/// agree on a player's division.
pub fn division_for_rating(rating: u32) -> &'static str {
    let index = usize::from(crate::pes2013_division::division_index(rating));
    DIVISIONS[index.min(DIVISIONS.len() - 1)]
}

/// One `block_player_list` entry.
///
/// The fields the lobby screen reads (0x72cf3a, READ): `pid`, `name`,
/// `division`, `room_id`, `point`, `rating`, `mcount`, `win`, `lose`, `draw`,
/// `kind`, `lang` and `manner`, among others it defaults. The values are the
/// World's: the profile's points and rating, its counted matches, and the
/// room it sits in, zero for none.
pub fn block_player(profile: &Profile, room: Option<RoomId>) -> KvMessage {
    let stats = &profile.stats;
    let mut r = KvMessage::new();
    r.set_num("pid", wire_pid(profile.id.0));
    r.set_text("name", profile.name.as_str());
    r.set_text("division", division_for_rating(stats.current_rating()));
    r.set_num("room_id", room.map_or(0, |r| i64::from(r.0)));
    r.set_num("point", i64::from(profile.points));
    r.set_num("rating", i64::from(stats.current_rating()));
    r.set_num("mcount", i64::from(stats.played));
    r.set_num("win", i64::from(stats.won));
    r.set_num("lose", i64::from(stats.lost));
    r.set_num("draw", i64::from(stats.drawn));
    r.set_text("kind", KIND);
    r.set_text("lang", crate::playerinfo::DEFAULT_LANG);
    r.set_num("manner", 0);
    r
}

/// The whole `MSG_REQBLOCKPLAYERLIST` run: the acknowledgement and the three
/// frames, without `rqid`, which the service stamps on each.
pub fn block_player_list(users: &[Profile], seated: &[(ProfileId, RoomId)]) -> Vec<KvMessage> {
    let entries = users
        .iter()
        .take(100)
        .map(|u| block_player(u, seated.iter().find(|(p, _)| *p == u.id).map(|(_, r)| *r)))
        .collect();
    let mut ack = KvMessage::new();
    ack.set_text(envelope::MSG, BLOCK_PLAYER_LIST.request);
    ack.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    let mut frames = vec![ack];
    frames.extend(BLOCK_PLAYER_LIST.frames(&KvMessage::new(), entries));
    frames
}

/// The room member list, `MSG_REQRMEMBERLIST`'s four frames. The handler
/// (0xbb51d8 to 0xbb59b2) wants `result="NOERR"` on each, `count`, and
/// `list[i]` records of `ex_ip`, `ex_port`, `in_ip`, `in_port`, `pid`,
/// `room_pid`, `room_entry_no`, `game_entry_no` and `desiredPosition`: the
/// names and the record [`crate::lists::RoomMember`] writes, which PES 2013
/// does not use.
pub const ROOM_MEMBER_LIST: ListFrames = ListFrames {
    request: "MSG_REQRMEMBERLIST",
    start: "MSG_RMEMBERLISTSTART",
    data: "MSG_RMEMBERLIST",
    end: "MSG_RMEMBEREND",
    count: "count",
    entries: "list",
};

/// Pushed to a room's members when somebody enters (READ: the handler at
/// 0xbb4dcc reads the entrant's `ex_ip`, `ex_port`, `in_ip`, `in_port`,
/// `pid`, `room_pid`, `room_entry_no` and `game_entry_no`, flat).
pub const ROOM_IN_NOTICE: &str = "MSG_ROOMINNOTICE";

/// Pushed to a room's members when somebody leaves; it carries `pid` (READ,
/// 0xbb5068).
pub const ROOM_OUT_NOTICE: &str = "MSG_PxROOMOUTNOTICE";

/// One room member as PES 2010 reads it. The addresses are the ones the
/// member reported in `CMD_JOIN_BLOCK`, external first; `room_entry_no` is
/// the member's place in join order and `game_entry_no` its place among the
/// players, -1 for none.
pub fn room_member(peer: &PeerRecord, entry: usize) -> crate::lists::RoomMember {
    let pid = wire_pid(peer.profile.0);
    crate::lists::RoomMember {
        external_ip: peer.addresses.primary.addr.clone(),
        external_port: i64::from(peer.addresses.primary.port),
        internal_ip: peer.addresses.secondary.addr.clone(),
        internal_port: i64::from(peer.addresses.secondary.port),
        pid,
        room_pid: pid,
        room_entry_no: entry as i64,
        game_entry_no: peer
            .participant_slot
            .map_or(crate::lists::NOT_ENTERED, i64::from),
        ..Default::default()
    }
}

/// The whole `MSG_REQRMEMBERLIST` run, the acknowledgement first.
pub fn room_member_list(peers: &[PeerRecord]) -> Vec<KvMessage> {
    let entries = peers
        .iter()
        .enumerate()
        .map(|(i, p)| room_member(p, i).record())
        .collect();
    let mut ack = KvMessage::new();
    ack.set_text(envelope::MSG, ROOM_MEMBER_LIST.request);
    ack.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    let mut frames = vec![ack];
    frames.extend(ROOM_MEMBER_LIST.frames(&KvMessage::new(), entries));
    frames
}

/// `MSG_ROOMINNOTICE` for the member who just entered.
pub fn room_in_notice(peers: &[PeerRecord], entrant: ProfileId) -> Option<KvMessage> {
    let (entry, peer) = peers
        .iter()
        .enumerate()
        .find(|(_, p)| p.profile == entrant)?;
    let m = room_member(peer, entry);
    let mut notice = KvMessage::new();
    notice.set_text("ex_ip", &m.external_ip);
    notice.set_num("ex_port", m.external_port);
    notice.set_text("in_ip", &m.internal_ip);
    notice.set_num("in_port", m.internal_port);
    notice.set_num("pid", m.pid);
    notice.set_num("room_pid", m.room_pid);
    notice.set_num("room_entry_no", m.room_entry_no);
    notice.set_num("game_entry_no", m.game_entry_no);
    notice.set_text(envelope::MSG, ROOM_IN_NOTICE);
    notice.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    Some(notice)
}

/// What a removal looks like to each end of it.
///
/// To the owner it is the answer to `CMD_KICK_ROOMMEMBER` (READ: the sender
/// at 0x7b6172 sets only `target_pid`, and its wait state at 0x7b6190 asks
/// the handle whether any reply has arrived, reading no field from it, so
/// `NOERR` is enough). To the player removed it is the standing
/// `CMD_WATCH_ROOMSTATE` with `event="Kicked"`, one of the four names in the
/// client's enum 0x2e (READ); that the removed client acts on it as its own
/// removal is INFERRED, the consumer of the stored event was not read.
pub fn kick_reply_or_push(is_owner: bool, by: ProfileId) -> KvMessage {
    if is_owner {
        let mut reply = KvMessage::new();
        reply.set_text(envelope::MSG, "CMD_KICK_ROOMMEMBER");
        reply.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
        return reply;
    }
    let mut push = crate::watches::push("CMD_WATCH_ROOMSTATE");
    push.set_text("event", "Kicked");
    push.set_num("owner_pid", wire_pid(by.0));
    push.set_text("state", "WAITING");
    push
}

/// `MSG_PxROOMOUTNOTICE` for a member who left.
pub fn room_out_notice(profile: ProfileId) -> KvMessage {
    let mut notice = KvMessage::new();
    notice.set_text(envelope::MSG, ROOM_OUT_NOTICE);
    notice.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    notice.set_num("pid", wire_pid(profile.0));
    notice
}

/// The reply to `CMD_JOIN_ROOM`: `room_id`, and `room_owner`, a record of
/// the owner's `name`, `pid` and addresses (READ: 0x730ed0 reads
/// `room_owner.name`, `.pid`, `.xuid`, `.ex_ip`, `.ex_port`, `.in_ip`,
/// `.in_port` and the `x36_*` console fields from the reply, and the joiner
/// then asks `CMD_GET_IPANDPORT` for that `pid`; with no owner it asked for
/// pid 0 and waited, OBSERVED). The owner is the first member in join order
/// (CHOSEN: the World seats its owner first). `rqid` is the request's, kept
/// because this reply is sent later than its request's own answer would be.
pub fn join_room_reply(
    room: RoomId,
    owner: Option<(&PeerRecord, String)>,
    rqid: Option<i64>,
) -> KvMessage {
    let mut reply = KvMessage::new();
    reply.set_text(envelope::MSG, "CMD_JOIN_ROOM");
    reply.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    reply.set_num(crate::room::ROOM_ID, i64::from(room.0));
    if let Some((peer, name)) = owner {
        let mut r = KvMessage::new();
        r.set_text("name", &name);
        r.set_num("pid", wire_pid(peer.profile.0));
        r.set_text("ex_ip", &peer.addresses.primary.addr);
        r.set_num("ex_port", i64::from(peer.addresses.primary.port));
        r.set_text("in_ip", &peer.addresses.secondary.addr);
        r.set_num("in_port", i64::from(peer.addresses.secondary.port));
        reply.set_record("room_owner", r);
    }
    if let Some(rqid) = rqid {
        reply.set_num(crate::service::ANSWERS, rqid);
    }
    reply
}

/// What a room's owner chose for it, by owner: `CMD_CREATEJOIN_ROOM`'s
/// `match_type`, `max_players`, `team_category`, `is_invite_limit` and
/// `enable_guest` (READ, its builder at 0x7b9c7c; OBSERVED `OC_RANKING`, 2),
/// and `CMD_SET_GAMEENV`'s `game_env` record, which the room list reads back
/// as `gameenv` (0x733eb0). The World keeps none of these, so they are kept
/// here, in memory, for as long as the process runs (CHOSEN: a room does not
/// outlive its owner's session).
fn room_options() -> std::sync::MutexGuard<'static, std::collections::HashMap<ProfileId, KvMessage>>
{
    static OPTIONS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<ProfileId, KvMessage>>,
    > = std::sync::OnceLock::new();
    OPTIONS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// The fields `CMD_CREATEJOIN_ROOM` sets, kept for the room `owner` creates.
pub fn remember_room_options(owner: ProfileId, request: &KvMessage) {
    let mut kept = KvMessage::new();
    for key in [
        "match_type",
        "team_category",
        "is_invite_limit",
        "enable_guest",
    ] {
        if let Some(v) = request.text(key) {
            kept.set_text(key, v);
        }
    }
    if let Some(n) = request.num("max_players") {
        kept.set_num("max_players", n);
    }
    room_options().insert(owner, kept);
}

/// `CMD_SET_GAMEENV`'s `game_env`, for the room `owner` holds.
pub fn remember_game_env(owner: ProfileId, request: &KvMessage) {
    if let Some(env) = request.record("game_env") {
        room_options()
            .entry(owner)
            .or_default()
            .set_record("gameenv", env.clone());
    }
}

/// One `roomList` record: [`crate::roomlist::RoomRecord`]'s, with what the
/// owner chose laid over its defaults.
pub fn room_record(detail: &pes_world::model::RoomDetail) -> KvMessage {
    let mut record = crate::roomlist::RoomRecord::from_room_detail(detail).record();
    let owner = detail
        .occupants
        .iter()
        .find(|o| o.is_owner)
        .map(|o| o.profile);
    if let Some(kept) = owner.and_then(|o| room_options().get(&o).cloned()) {
        for (key, value) in kept.iter() {
            match value {
                pes_proto::kv::KvValue::Text(v) => record.set_text(key, v),
                pes_proto::kv::KvValue::Number(n) => record.set_num(key, *n),
                pes_proto::kv::KvValue::Record(r) => record.set_record(key, r.clone()),
                _ => &mut record,
            };
        }
    }
    record
}

/// The whole `MSG_REQROOMLIST` run.
pub fn room_list(rooms: &[pes_world::model::RoomDetail]) -> Vec<KvMessage> {
    let mut ack = KvMessage::new();
    ack.set_text(envelope::MSG, ROOM_LIST.request);
    ack.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    let mut frames = vec![ack];
    frames.extend(ROOM_LIST.frames(&KvMessage::new(), rooms.iter().map(room_record).collect()));
    frames
}

/// A room changed: `MSG_ROOMLISTUPDATE` with it, read as `MSG_ROOMLIST`'s
/// body is (READ: 0xbb9b10 calls the same reader, 0xbb9200), or
/// `MSG_ROOMLISTDEL` with its `rid` once nobody is in it (READ, 0xbb9c70).
pub fn room_changed(detail: &pes_world::model::RoomDetail) -> KvMessage {
    if detail.occupants.is_empty() {
        return room_closed(detail.id);
    }
    let mut frame = KvMessage::new();
    frame.set_text(envelope::MSG, "MSG_ROOMLISTUPDATE");
    frame.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    frame.set_num(ROOM_LIST.count, 1);
    frame.set_list(ROOM_LIST.entries, vec![room_record(detail)]);
    frame
}

/// `MSG_ROOMLISTDEL`.
pub fn room_closed(room: RoomId) -> KvMessage {
    let mut frame = KvMessage::new();
    frame.set_text(envelope::MSG, "MSG_ROOMLISTDEL");
    frame.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    frame.set_num("rid", i64::from(room.0));
    frame
}

/// Somebody entered the block: `MSG_BLOCKPLAYERLISTADD` with their
/// `block_player` record, the list entry's shape (READ, 0x106b920).
pub fn block_player_added(profile: &Profile) -> KvMessage {
    let mut frame = KvMessage::new();
    frame.set_text(envelope::MSG, "MSG_BLOCKPLAYERLISTADD");
    frame.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    frame.set_record("block_player", block_player(profile, None));
    frame
}

/// Somebody left the block: `MSG_BLOCKPLAYERLISTDEL` with their `pid`
/// (READ, 0x106b920).
pub fn block_player_left(profile: ProfileId) -> KvMessage {
    let mut frame = KvMessage::new();
    frame.set_text(envelope::MSG, "MSG_BLOCKPLAYERLISTDEL");
    frame.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    frame.set_num("pid", wire_pid(profile.0));
    frame
}

/// Who has entered the match, `CMD_WATCH_ENTRY_GAME`, pushed to the room.
///
/// READ (0x72aeb0, the watch's reader): `entry_count`, then for each entry
/// `entrygame[i].pid`, `entryNum` and `gameNum`; the client sets its
/// all-entered flag only when no `gameNum` is -1 and more than one player
/// entered. So the list carries the entered players only, as for PES 2013
/// (`crate::pes2013_lists::entry_game`); `entryNum` is the player's place
/// in the match, CHOSEN equal to `gameNum` for want of a second reading.
pub fn entry_game(peers: &[PeerRecord]) -> KvMessage {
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
            e.set_num("entryNum", *slot);
            e.set_num("gameNum", *slot);
            e
        })
        .collect();
    let mut m = crate::watches::push(crate::watches::WATCH_ENTRY_GAME);
    m.set_num("entry_count", entered.len() as i64);
    m.set_list("entrygame", entries);
    m
}

/// The owner's `CMD_SET_GAMEMEMBERENV` `envlist`, kept until its
/// `CMD_SET_GAMEMEMBER` (CHOSEN: in memory, by owner).
fn member_envs(
) -> std::sync::MutexGuard<'static, std::collections::HashMap<ProfileId, Vec<KvMessage>>> {
    static ENVS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<ProfileId, Vec<KvMessage>>>,
    > = std::sync::OnceLock::new();
    ENVS.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// The match's sides as `CMD_WATCH_DECIDE_GAMEPLAYERENV` (READ, its reader
/// 0x72f020: `count`, then `sideinfo[i].pid`, `side`, `sideLeader`), from
/// the owner's `CMD_SET_GAMEMEMBERENV` `envlist`, which carries the same three
/// fields (OBSERVED: `envlist=[{pid=11,side="HOME",sideLeader="YES"},..]`).
/// Returns the push and the members it is for.
pub fn decide_player_env(
    owner: ProfileId,
    request: &KvMessage,
) -> Option<(KvMessage, Vec<ProfileId>)> {
    let envlist = request.list("envlist")?.to_vec();
    let mut m = crate::watches::push(crate::watches::WATCH_DECIDE_GAMEPLAYERENV);
    m.set_num("count", envlist.len() as i64);
    m.set_list("sideinfo", envlist.clone());
    let to = members_of(&envlist);
    member_envs().insert(owner, envlist);
    Some((m, to))
}

fn members_of(envlist: &[KvMessage]) -> Vec<ProfileId> {
    envlist
        .iter()
        .filter_map(|e| e.num("pid"))
        .map(|p| ProfileId(p as i32))
        .collect()
}

/// What `CMD_SET_GAMEMEMBER` decides, pushed to the players: the match's
/// settings as `CMD_WATCH_DECIDE_GAMEENV` (READ, 0x72e630: a `game_env`
/// record of the nine settings `CMD_SET_GAMEENV` sent) and its players as
/// `CMD_WATCH_DECIDE_GAMEPLAYER` (READ, 0x72ed20: `status`, enum 0x2d,
/// `player_count`, and `pid` and `video` as arrays of eight, read
/// positionally). The players are the `envlist` order, HOME first; `status`
/// `WAITING` and `video` `FRAME_60` are CHOSEN (the recorded session's
/// defaults for the same push, `crate::watches`).
pub fn decide_game(owner: ProfileId) -> Option<(Vec<KvMessage>, Vec<ProfileId>)> {
    let envlist = member_envs().get(&owner).cloned()?;
    let mut ordered = envlist.clone();
    ordered.sort_by_key(|e| if e.text("side") == Some("HOME") { 0 } else { 1 });
    let mut pids: Vec<i64> = ordered.iter().filter_map(|e| e.num("pid")).collect();
    pids.resize(8, crate::watches::EMPTY);
    let players = crate::watches::GamePlayers {
        pids,
        video: vec![crate::room::Video::Frame60; 8],
        ..Default::default()
    };
    let mut decided = crate::watches::push(crate::watches::WATCH_DECIDE_GAMEPLAYER);
    players.write_into(&mut decided);
    let mut out = Vec::new();
    if let Some(env) = room_options()
        .get(&owner)
        .and_then(|o| o.record("gameenv").cloned())
    {
        let mut m = crate::watches::push("CMD_WATCH_DECIDE_GAMEENV");
        m.set_record("game_env", env);
        out.push(m);
    }
    out.push(decided);
    Some((out, members_of(&envlist)))
}

/// `CMD_WATCH_ROOMSTATE` with `state="RESULT"`, pushed to the room when its
/// match is over.
///
/// READ: the watch's reader (0x72f770, registered at 0x7548a0) takes `event`
/// (enum 0x2e: `OwnerChanged`, `AppointOwner`, `Kicked`, `StateChanged`),
/// `owner_pid` and `state` (enum 0x2d: `WAITING`, `SETENV`, `GAME`,
/// `RESULT`, ...) into the online match object (+0x3e94) and records the
/// message (+0x3e88). The result step (0x7c1e00) sends
/// `CMD_GET_GAMEADDPOINT` once a new message has come in with the state
/// `RESULT` (3). Without it both clients sat at the stadium after the final
/// whistle with a countdown and nothing on the wire (OBSERVED, 2026-10-08).
/// `owner_pid` is the home player, CHOSEN: the room's owner plays home in the
/// matches seen, and `StateChanged` does not change the owner.
pub fn room_state_result(owner: Option<ProfileId>) -> KvMessage {
    let mut m = crate::watches::push("CMD_WATCH_ROOMSTATE");
    m.set_text("event", "StateChanged");
    m.set_num("owner_pid", owner.map_or(0, |p| wire_pid(p.0)));
    m.set_text("state", "RESULT");
    m
}

/// The report a client sends when its peer link broke mid-match.
pub const FORFEIT_REPORT: &str = "CMD_SET_FORFEITEDGAMEEND";

/// `CMD_WATCH_ROOMSTATE` with `state="WAITING"`, pushed to the survivor of a
/// match its opponent dropped out of, after its forfeit report is answered.
///
/// OBSERVED 2026-10-13, two clients, one killed mid-match: the survivor showed
/// "Connection to player lost. Cancelling match.", asked
/// `CMD_GET_GAMEADDPOINT` and sent `CMD_SET_FORFEITEDGAMEEND`, both answered
/// `NOERR`, and after Close sat on a black screen with a spinner, sending
/// only heartbeats. After a played match the room goes back to `WAITING`
/// through the owner's own `CMD_UPDATE_ROOMSTATE`; on this path no client
/// sends it. READ: the scene at 0x7a00c0 goes on (its state 3) only once the
/// room state the watch stored at +0x3e94 is `WAITING` or `SETENV`
/// (0x74db90). The push goes after the forfeit report, the survivor's last
/// request on this path, because the reader keeps only the latest state and
/// the result step (0x7c1e00) must first see `RESULT`. `owner_pid` is the
/// owner the client was last told.
pub fn room_state_waiting(owner_pid: i64) -> KvMessage {
    let mut m = crate::watches::push("CMD_WATCH_ROOMSTATE");
    m.set_text("event", "StateChanged");
    m.set_num("owner_pid", owner_pid);
    m.set_text("state", "WAITING");
    m
}

/// The answer to `CMD_GET_GAMEADDPOINT`, the match's result.
///
/// READ (the reply parser around 0x767f5a): `player_count`, then
/// `player_list[i]` records of `pid`, `addpoint`, `point`, `rating`,
/// `oldrating`, `vs_count` and the trophy flags. These are PES 2013's
/// `CMD_WATCH_GAMEADDPOINT` record names, so that builder is reused
/// ([`crate::pes2013_match::game_add_point_with_sides`]), under this
/// command's name and the request's `rqid`.
pub fn game_add_point(
    winner: Option<pes_world::model::Side>,
    reason: pes_world::command::MatchEndReason,
    lines: &[pes_world::standings::ResultLine],
    home: Option<ProfileId>,
    away: Option<ProfileId>,
    rqid: i64,
) -> KvMessage {
    let mut m = crate::pes2013_match::game_add_point_with_sides(winner, reason, lines, home, away);
    m.set_text(envelope::MSG, "CMD_GET_GAMEADDPOINT");
    m.set_num(crate::service::ANSWERS, rqid);
    m
}

/// The addresses a `CMD_JOIN_BLOCK` reports (READ, its builder at 0x7bcfe4:
/// `ex_ip`, `ex_port`, `in_ip`, `in_port`, `nat`), kept for the room member
/// list, external first.
pub fn join_block_addresses(request: &KvMessage) -> Option<pes_world::model::PeerAddresses> {
    let pair = |ip: &str, port: &str| pes_world::model::SocketAddrPair {
        addr: request.text(ip).unwrap_or_default().to_string(),
        port: request
            .num(port)
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(0),
    };
    let primary = pair("ex_ip", "ex_port");
    if primary.addr.is_empty() {
        return None;
    }
    Some(pes_world::model::PeerAddresses {
        primary,
        secondary: pair("in_ip", "in_port"),
        ntl: None,
    })
}

/// PES 2010's quick match: the job at 0xbbd7a0..0xbc0e67 speaks PES 2013's
/// sequence (`crate::pes2013_quickmatch`) under names without the `_NTL`
/// suffix, and the addresses travel as the flat `ex_ip`, `ex_port`, `in_ip`,
/// `in_port` of `CMD_JOIN_BLOCK` instead of NTL records. All READ from the
/// router `FUN_00bbed30`, which compares the incoming `msg` against these.
pub mod quick {
    use pes_proto::KvMessage;
    use pes_world::command::QuickMatchMember;
    use pes_world::ids::wire_pid;
    use pes_world::model::QuickMatchCriteria;

    use crate::envelope;

    fn message(name: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, name);
        m.set_text(envelope::RESULT, "NOERR");
        m
    }

    /// The request's `type` (enum 0x2b: `OC_Rank`, `OC_Free`, `FD_Free`,
    /// `COMPE`), `game_time` (`GT10`), `oc_is_rating` and `has_guestplayer`.
    /// An `OC_Free` search is CHOSEN to be an unranked pairing.
    pub fn criteria(request: &KvMessage) -> QuickMatchCriteria {
        let mut c = crate::pes2013_quickmatch::criteria(request);
        c.similar_rating = request.text("oc_is_rating") == Some("YES");
        c.unranked = matches!(request.text("type"), Some("OC_Free" | "FD_Free"));
        c
    }

    /// `MSG_QUICK_MATCHING_START_RES`: the parser (0xbbed30) fails the reply
    /// with `ERR_CLIENT_SVRFORMAT` unless `tryCount`, `ping`, `pingAdd`,
    /// `bandTryCount`, `band` and `bandAdd` are all there. Zero is CHOSEN.
    pub fn start_res() -> KvMessage {
        let mut m = message("MSG_QUICK_MATCHING_START_RES");
        for key in [
            "tryCount",
            "ping",
            "pingAdd",
            "bandTryCount",
            "band",
            "bandAdd",
        ] {
            m.set_num(key, 0);
        }
        m
    }

    /// `MSG_QUICK_MATCH_MEMBER_NOTICE`: `member_num` (at most four) and per
    /// member `is_owner`, `pid`, `pname`, `has_guestplayer`, the four address
    /// fields, `manner`, `from_country`, `from_area` and `player_name`, all
    /// required; the `fd_*` fields are read only for a search type of 2
    /// (`FD_Free`), where they are optional too. Guest records follow
    /// [`crate::pes2013_quickmatch`]'s arrangement, which this reader shares:
    /// a `YES` record takes one off the count of players to reach.
    pub fn member_notice(members: &[QuickMatchMember]) -> KvMessage {
        let records = crate::pes2013_quickmatch::records(members);
        let mut m = message("MSG_QUICK_MATCH_MEMBER_NOTICE");
        m.set_num("member_num", records.len() as i64);
        m.set_text("is_old_member", "NO");
        let entries = records
            .iter()
            .enumerate()
            .map(|(order, (member, guest_record))| {
                let mut e = KvMessage::new();
                e.set_text("is_owner", if order == 0 { "YES" } else { "NO" });
                e.set_num("pid", wire_pid(member.profile.id.0));
                e.set_text("pname", member.profile.name.as_str());
                e.set_text("player_name", member.profile.name.as_str());
                e.set_text(
                    "has_guestplayer",
                    if member.guests && !guest_record {
                        "YES"
                    } else {
                        "NO"
                    },
                );
                e.set_text("ex_ip", &member.addresses.primary.addr);
                e.set_num("ex_port", i64::from(member.addresses.primary.port));
                e.set_text("in_ip", &member.addresses.secondary.addr);
                e.set_num("in_port", i64::from(member.addresses.secondary.port));
                e.set_num("manner", 3);
                e.set_num("from_country", 0);
                e.set_num("from_area", 0);
                e
            })
            .collect();
        m.set_list("member", entries);
        m
    }

    /// `MSG_QUICK_MATCHING_RES`: `result` only (0xbbed30 reads nothing else).
    pub fn matching_res() -> KvMessage {
        message("MSG_QUICK_MATCHING_RES")
    }

    /// `MSG_QUICK_ACCEPT_MATCH_OFFER_RES`: `result`, then per noticed member
    /// `frrate`, `division` and `rating`, each defaulted by the client when
    /// absent (`FRAME_60`, a division, 500). The World holds none of the
    /// three for a quick match, so `rating` is left to its default.
    pub fn accept_res(count: usize) -> KvMessage {
        let mut m = message("MSG_QUICK_ACCEPT_MATCH_OFFER_RES");
        let entries = (0..count)
            .map(|_| {
                let mut e = KvMessage::new();
                e.set_text("frrate", "FRAME_60");
                e.set_text("division", super::DIVISION);
                e
            })
            .collect();
        m.set_list("member", entries);
        m
    }
}

/// PES 2010's friend list and black list.
///
/// READ: the list reader (0x735de0) takes `friend_num` and `flist[i]`, whose
/// `state` (enum 0x18: `Friend`, `SentReq`, `RecievedReq`) the screen filters
/// on, with `pid`, `name`, `is_login` and `is_ingame` (enum 0x36), `server`
/// (enum 0x31), the lobby, block and room the friend is in, `division` and
/// `rating`; every field but the count is optional. The black list reader
/// (0x72d8b0) takes `list_num` and `blist[i]` with `pid`, `name`, `division`,
/// `rating` and `manner`.
pub mod social {
    use pes_proto::KvMessage;
    use pes_world::ids::wire_pid;
    use pes_world::model::SocialEntry;

    use crate::bridge::named;
    use crate::envelope::ResultCode;

    fn entry(e: &SocialEntry, state: &str) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text("name", &e.name.as_str().replace('"', "'"));
        r.set_num("pid", wire_pid(e.profile.get()));
        r.set_text("state", state);
        r.set_text("is_login", if e.online { "YES" } else { "NO" });
        r.set_text("is_ingame", "NO");
        if let (true, Some(at)) = (e.online, &e.location) {
            r.set_text("server", "LOBBY");
            r.set_text("block_name", &at.lobby);
            r.set_num("block_id", i64::from(at.lobby_index) + 1);
            if let Some(room) = &at.room {
                r.set_text("room_name", room);
                r.set_num("room_id", i64::from(at.room_id));
            }
        }
        r
    }

    /// `CMD_GET_FRIENDLIST`: friends and both directions of request, each
    /// with its state.
    pub fn friend_list<'a>(
        entries: impl IntoIterator<Item = (&'a SocialEntry, &'static str)>,
    ) -> KvMessage {
        let list: Vec<KvMessage> = entries
            .into_iter()
            .map(|(e, state)| entry(e, state))
            .collect();
        let mut reply = named("CMD_GET_FRIENDLIST", ResultCode::NoErr);
        reply.set_num("friend_num", list.len() as i64);
        reply.set_list("flist", list);
        reply
    }

    /// `CMD_SEARCH_PLAYER`: `count` and `list[i]` (READ, 0x72dc10), each with
    /// `pid`, `name`, `division`, `rating`, `manner`, and where the player is:
    /// `block` and `block_name` for the lobby, `room_id` and `room_name`, and
    /// `inmatch` (enum 0x36). Every field but the count is optional. The
    /// World holds no rating per search hit beyond the profile's own.
    pub fn search_results(found: &[pes_world::model::SearchHit]) -> KvMessage {
        let list: Vec<KvMessage> = found
            .iter()
            .map(|hit| {
                let p = &hit.profile;
                let mut r = KvMessage::new();
                r.set_num("pid", wire_pid(p.id.get()));
                r.set_text("name", &p.name.as_str().replace('"', "'"));
                r.set_text(
                    "division",
                    super::division_for_rating(p.stats.current_rating()),
                );
                r.set_num("rating", i64::from(p.stats.current_rating()));
                r.set_num("manner", 0);
                r.set_text("inmatch", "NO");
                if let Some(at) = &hit.location {
                    r.set_text("block_name", &at.lobby);
                    r.set_num("block", i64::from(at.lobby_index) + 1);
                    if let Some(room) = &at.room {
                        r.set_text("room_name", room);
                        r.set_num("room_id", i64::from(at.room_id));
                    }
                }
                r
            })
            .collect();
        let mut reply = named("CMD_SEARCH_PLAYER", ResultCode::NoErr);
        reply.set_num("count", list.len() as i64);
        reply.set_list("list", list);
        reply
    }

    /// `CMD_GET_BLACKLIST`.
    pub fn black_list<'a>(entries: impl IntoIterator<Item = &'a SocialEntry>) -> KvMessage {
        let list: Vec<KvMessage> = entries
            .into_iter()
            .map(|e| {
                let mut r = KvMessage::new();
                r.set_num("pid", wire_pid(e.profile.get()));
                r.set_text("name", &e.name.as_str().replace('"', "'"));
                r.set_text("division", super::DIVISION);
                r.set_num("manner", 0);
                r
            })
            .collect();
        let mut reply = named("CMD_GET_BLACKLIST", ResultCode::NoErr);
        reply.set_num("list_num", list.len() as i64);
        reply.set_list("blist", list);
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: i32, name: &str) -> Profile {
        let mut p = Profile::new(
            ProfileId(id),
            pes_world::ids::UserId(id as u32),
            pes_world::model::Name::new(name),
        );
        p.points = 7;
        p
    }

    #[test]
    fn a_lobby_row_carries_the_division_of_the_rating() {
        let mut high = profile(12, "Top");
        high.stats.rating = 850;
        let mut mid = profile(13, "Mid");
        mid.stats.rating = 650;
        let low = profile(14, "New");
        let division = |p: &Profile| block_player(p, None).text("division").map(str::to_string);
        assert_eq!(division(&high).as_deref(), Some("D1"));
        assert_eq!(division(&mid).as_deref(), Some("D3A"));
        assert_eq!(division(&low).as_deref(), Some(DIVISION));
        for rating in [0, 500, 539, 540, 620, 720, 840, 5000] {
            assert!(DIVISIONS.contains(&division_for_rating(rating)));
        }
    }

    #[test]
    fn the_block_player_list_uses_pes2010s_names_and_never_a_zero_pid() {
        let frames = block_player_list(&[profile(11, "Zoki")], &[(ProfileId(11), RoomId(4))]);
        let names: Vec<_> = frames.iter().map(|f| f.command().unwrap_or("")).collect();
        assert_eq!(
            names,
            [
                "MSG_REQBLOCKPLAYERLIST",
                "MSG_BLOCKPLAYERLISTSTART",
                "MSG_BLOCKPLAYERLISTDATA",
                "MSG_BLOCKPLAYERLISTEND"
            ]
        );
        let data = frames[2].to_payload();
        assert!(data.contains("block_player_num=1"), "{data}");
        assert!(
            data.contains("block_player_list=[{") && data.contains("pid=11"),
            "{data}"
        );
        assert!(data.contains("room_id=4"), "{data}");
        assert!(data.contains("kind=\"AMA\""), "{data}");
        assert!(!data.contains("blockplayer_list"), "{data}");
    }

    #[test]
    fn quick_match_replies_carry_every_field_the_client_requires() {
        let start = quick::start_res();
        for key in [
            "tryCount",
            "ping",
            "pingAdd",
            "bandTryCount",
            "band",
            "bandAdd",
        ] {
            assert!(start.num(key).is_some(), "{key}");
        }
        assert_eq!(
            quick::matching_res().command(),
            Some("MSG_QUICK_MATCHING_RES")
        );
        let accept = quick::accept_res(2);
        assert_eq!(accept.command(), Some("MSG_QUICK_ACCEPT_MATCH_OFFER_RES"));
        assert_eq!(accept.list("member").map(|l| l.len()), Some(2));
    }

    #[test]
    fn the_friend_list_has_a_count_and_flist_entries_with_a_state() {
        let entry = pes_world::model::SocialEntry {
            profile: ProfileId(12),
            name: pes_world::model::Name::new("Milo10"),
            blocked: false,
            online: true,
            location: None,
        };
        let reply = social::friend_list([(&entry, "RecievedReq")]);
        assert_eq!(reply.num("friend_num"), Some(1));
        let flist = reply.list("flist").expect("flist");
        assert_eq!(flist[0].text("state"), Some("RecievedReq"));
        assert_eq!(flist[0].num("pid"), Some(12));
        let black = social::black_list([&entry]);
        assert_eq!(black.num("list_num"), Some(1));
        assert_eq!(black.list("blist").map(|l| l.len()), Some(1));
    }

    #[test]
    fn a_search_reply_names_its_list_and_count() {
        let hit = pes_world::model::SearchHit {
            profile: profile(11, "Zoki"),
            location: None,
        };
        let reply = social::search_results(&[hit]);
        assert_eq!(reply.num("count"), Some(1));
        assert_eq!(
            reply
                .list("list")
                .and_then(|l| l[0].text("name").map(str::to_string)),
            Some("Zoki".into())
        );
    }
}

/// The weekly ranking's tallying periods.
///
/// READ (2026-10-16): `CMD_GET_WEEKLYRANKINGDATELIST` is sent with no fields
/// (0x7b83d6) and its reply is read by 0x72a640: `date_list_num`, then
/// `date_list[i]` with `id`, `start_date` and `end_date`, the dates unsigned
/// (INFERRED unix seconds: the client adds a "current week" row of its own,
/// from the first entry's `end_date` to its clock). Without the count the
/// list is empty (OBSERVED). Picking a period asks for the ranking with
/// `weekid=<id>` (0x73bb60), served by
/// [`crate::match_records::ranking_document_2010`].
pub mod weekly {
    use pes_proto::KvMessage;

    use crate::context::Context;
    use crate::envelope::{self, ResultCode};
    use crate::service::{ContextHandler, Fidelity};

    pub const DATE_LIST: &str = "CMD_GET_WEEKLYRANKINGDATELIST";
    /// Past weeks listed. CHOSEN.
    pub const WEEKS: i64 = 4;
    const WEEK: i64 = 7 * 86_400;

    /// Monday 00:00 UTC of the week holding `now` (CHOSEN, as the other
    /// titles' weekly boards).
    pub fn week_start(now: i64) -> i64 {
        let day = now.div_euclid(86_400);
        (day - (day + 3).rem_euclid(7)) * 86_400
    }

    /// The `[start, end)` of the period with id `id` at `now`. READ (0x729e00):
    /// the client keeps the list in a table whose slot 0 is its own current
    /// week and slot `id + 1` the server's entry, indexed by the id with no
    /// check, so an id must be the entry's position (an id of 20731 made it
    /// read address 0 and exit, OBSERVED). Position 0 is the week before this
    /// one.
    pub fn period(id: i64, now: i64) -> (i64, i64) {
        let start = week_start(now) - (id + 1) * WEEK;
        (start, start + WEEK)
    }

    /// The last [`WEEKS`] complete weeks, newest first: the client's own
    /// "current week" row starts where the first one ends.
    pub fn date_list(now: i64) -> KvMessage {
        let mut reply = KvMessage::new();
        let list = (0..WEEKS)
            .map(|id| {
                let (start, end) = period(id, now);
                let mut e = KvMessage::new();
                e.set_num("id", id);
                e.set_num("start_date", start);
                e.set_num("end_date", end);
                e
            })
            .collect();
        reply.set_num("date_list_num", WEEKS);
        reply.set_list("date_list", list);
        reply
    }

    #[derive(Debug, Clone, Default)]
    pub struct WeeklyDates {
        enabled: bool,
    }

    impl WeeklyDates {
        pub fn enabled() -> Self {
            Self { enabled: true }
        }
    }

    impl ContextHandler for WeeklyDates {
        fn context(&self) -> Context {
            Context::Lobby
        }

        fn commands(&self) -> &'static [&'static str] {
            if self.enabled {
                &[DATE_LIST]
            } else {
                &[]
            }
        }

        fn fidelity(&self, command: &str) -> Option<Fidelity> {
            (self.enabled && command == DATE_LIST).then_some(Fidelity::Full)
        }

        fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
            if !self.enabled || request.command()? != DATE_LIST {
                return None;
            }
            let now = crate::pes2013_match::now();
            let mut reply = envelope::reply_to(request, ResultCode::NoErr);
            let list = date_list(now);
            reply.set_num("date_list_num", WEEKS);
            reply.set_list(
                "date_list",
                list.list("date_list").unwrap_or_default().to_vec(),
            );
            Some(reply)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_newest_period_ends_where_this_week_starts() {
            // 2026-10-16 is a Friday; its week began Monday 2026-10-12.
            let now = 1_792_108_800;
            let monday = week_start(now);
            assert_eq!((now - monday) / 86_400, 4);
            let list = date_list(now);
            assert_eq!(list.num("date_list_num"), Some(WEEKS));
            let rows = list.list("date_list").unwrap();
            assert_eq!(rows[0].num("end_date"), Some(monday));
            for (i, row) in rows.iter().enumerate() {
                assert_eq!(row.num("id"), Some(i as i64));
            }
            assert_eq!(period(0, now), (monday - WEEK, monday));
        }
    }
}
