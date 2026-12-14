//! Lobbies, rooms and room chat for PES 2021 and PES 2017, through the World.
//!
//! Every request here becomes a World command and every answer is rendered from
//! what the World sends back, so a room list is the World's rooms and a chat
//! line reaches the players the World says are in the room. Nothing is answered
//! from configuration.
//!
//! # Where the shapes come from
//!
//! **Read from PES 2021's own decoders** (`PES2021.exe`, the generated
//! `Cmd<Name>Result::decode` of each command, nesting read from the loop that
//! encloses each key comparison): which fields are records, which are lists of
//! records, and which are text or numbers. The decoder tables are in
//! `rooms-decoders.txt`, the client code
//! that fills or reads the enumerations in `rooms-onreceive.c`. OBSERVED there:
//!
//! - A list watch (`CMD_REQWATCHL_*`) is merged by one generic handler
//!   (`0x1411c5dd0`): `list_type` is `RELOAD` (clear, then add), `ADD` or
//!   `UPDATE` (replace by key), or `DEL` (remove by key), and each entry of
//!   `list_data` is keyed by the value of the field `list_key_name` names.
//!   PES 2017's merge (`0x35b444f`) is not the same: it has no `RELOAD`, and
//!   the title is sent `ADD` and `DEL` instead (`list_for`).
//! - `CMD_SEND_TEXTCHAT`'s `channel` is `ROOM` outside a co-op room
//!   (`0x1410e84a0`), so chat in this generation is room chat. `list_flg` is
//!   `CHAT_BAN` or `CHAT_SEND` and `list_pid` the players it applies to.
//! - `CMD_WATCH_TEXTCHAT` is read for `from_pid`, `name` and `statement`
//!   (`0x1410b0d80`); `channel` is not read there.
//! - `CMD_WATCH_ROOMSTATE`'s `event` is one of `OwnerChanged`, `AppointOwner`,
//!   `Kicked`, `StateChanged` and `state` a room status (`0x141106e20`); the
//!   first two set the room's owner from `owner_pid`.
//! - `CMD_WATCH_ENTRY_GAME` counts an `entrygame` entry as entered when its
//!   `gameNum` is not negative (`0x141097d50`). A negative MessagePack integer
//!   decodes as zero in these decoders, so a player who has not entered is left
//!   out rather than sent as `-1`.
//! - `CMD_JOIN_ROOM_NTL`'s failure path looks for `ERR_PASSWDINCORRECT` and
//!   `ERR_ROOMNOTFOUND` in `result` (`0x1410f7b30`).
//! - `CMD_ENTRY_GAME` sends `entry` as `TRUE` or `FALSE` (`0x1410eda70`).
//! - `CMD_GET_LOBBYINFO`'s reply (`0x1410f1880`, the reply slot of
//!   `CommandObjectCmdGetLobbyInfo`) shows the lobby's `title`,
//!   `sentence_info` and `sentence_intro` only when `has_info` is `YES`
//!   (compared with the `NO`/`YES` table at `0x143801cb8`); anything else
//!   leaves on the flow's `0_skip_info` exit, as do a title of 101 characters
//!   or more and a sentence of 301 or more.
//! - `CMD_GET_IPANDPORT_NTL`'s reply (`0x1410dfae0`) copies the result's
//!   address into the player object its request named in `pid`
//!   (`0x1410dfa30`). Nothing in PES 2021's code creates the command
//!   (`docs/pes2021-coop-addresses.md`); it is answered from the World as the
//!   room member list is, for a client that sends it anyway.
//!
//! PES 2017's field names for these commands are the same in its own schema
//! (`corpus/pes2017/reference/command-schema.txt`); its decoders were not read,
//! so the nesting it gets is PES 2021's (INFERRED). Where PES 2017 names a field
//! PES 2021 does not, and its type is known, it is sent as well: an unknown key
//! is skipped by these decoders, an absent one keeps its default.
//!
//! What no decoder establishes is CHOSEN and says so where it is set.

use pes_world::ids::wire_pid;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use pes_proto::kv::KvValue;
use pes_proto::{KvMessage, Title};
use pes_runtime::parked::{Correlation, Parked, UNCORRELATED};
use pes_world::command::{ChatAudience, Message, Operation, Reject};
use pes_world::ids::{LobbyId, ProfileId, RoomId};
use pes_world::model::{
    MatchPhase, Participation, PeerAddresses, PeerRecord, RoomDetail, RoomOccupant, Side,
};
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::pairing::{address, player_name};
use crate::service::{ContextHandler, Fidelity, ANSWERS};

pub const GET_LOBBYLIST: &str = "CMD_GET_LOBBYLIST";
pub const JOIN_LOBBY: &str = "CMD_JOIN_LOBBY";
pub const LEAVE_LOBBY: &str = "CMD_LEAVE_LOBBY";
pub const ROOM_LIST: &str = "CMD_REQWATCHL_ROOMLIST";
pub const CREATE_ROOM: &str = "CMD_CREATEJOIN_ROOM";
pub const JOIN_ROOM: &str = "CMD_JOIN_ROOM_NTL";
pub const MEMBER_LIST: &str = "CMD_REQWATCHL_ROOMPLAYERLIST_NTL";
pub const GET_ENTRY_GAME: &str = "CMD_GET_ENTRY_GAME";
pub const WATCH_ENTRY_GAME: &str = "CMD_WATCH_ENTRY_GAME";
pub const ROOM_OPTION: &str = "CMD_SET_ROOM_OPTION";
pub const ENTRY_GAME: &str = "CMD_ENTRY_GAME";
pub const SEND_CHAT: &str = "CMD_SEND_TEXTCHAT";
pub const WATCH_CHAT: &str = "CMD_WATCH_TEXTCHAT";
pub const WATCH_ROOMSTATE: &str = "CMD_WATCH_ROOMSTATE";
pub const SET_GUEST: &str = "CMD_SET_GUEST";
pub const GET_LOBBYINFO: &str = "CMD_GET_LOBBYINFO";
pub const GET_IPANDPORT: &str = "CMD_GET_IPANDPORT_NTL";
pub const WATCH_BLOCK: &str = "CMD_REQWATCH_BLOCK";
pub const BLOCK_MATCH_LIST: &str = "CMD_REQWATCHL_BLOCK_MATCH_LIST";

/// Every command this routes to the World, in the order a client uses them.
///
/// `CMD_LEAVE_ROOM` is not here: [`crate::pes2021_world`] already tells the
/// World, for a room a quick match made and a room from the lobby alike, and
/// the menu answers it with the `result` its decoder reads.
pub const COMMANDS: &[&str] = &[
    GET_LOBBYLIST,
    JOIN_LOBBY,
    ROOM_LIST,
    CREATE_ROOM,
    JOIN_ROOM,
    MEMBER_LIST,
    GET_ENTRY_GAME,
    ROOM_OPTION,
    ENTRY_GAME,
    SEND_CHAT,
    SET_GUEST,
    LEAVE_LOBBY,
    GET_IPANDPORT,
    GET_LOBBYINFO,
];

/// [`COMMANDS`] and the lobby's other-matches list, which PES 2021's room list
/// asks for from "Y Other Scores" (READ: `TaskWatchOtherMatchList`, `0x1413a1eb0`,
/// creates `CmdReqwatchlBlockMatchlist`).
const COMMANDS_2021: &[&str] = &[
    GET_LOBBYLIST,
    JOIN_LOBBY,
    ROOM_LIST,
    CREATE_ROOM,
    JOIN_ROOM,
    MEMBER_LIST,
    GET_ENTRY_GAME,
    ROOM_OPTION,
    ENTRY_GAME,
    SEND_CHAT,
    SET_GUEST,
    LEAVE_LOBBY,
    GET_IPANDPORT,
    GET_LOBBYINFO,
    BLOCK_MATCH_LIST,
];

/// [`COMMANDS`] and the two block watches PES 2014's lobby arms, which the
/// other titles of this chain answer from their own tables.
const COMMANDS_2014: &[&str] = &[
    GET_LOBBYLIST,
    JOIN_LOBBY,
    ROOM_LIST,
    CREATE_ROOM,
    JOIN_ROOM,
    MEMBER_LIST,
    GET_ENTRY_GAME,
    ROOM_OPTION,
    ENTRY_GAME,
    SEND_CHAT,
    SET_GUEST,
    LEAVE_LOBBY,
    GET_IPANDPORT,
    GET_LOBBYINFO,
    WATCH_BLOCK,
    BLOCK_MATCH_LIST,
];

/// Commands every field of whose reply is known and sent.
const FULL: &[&str] = &[GET_LOBBYINFO, GET_IPANDPORT];

/// Commands whose reply the client reads for `result` alone (the decoders).
const RESULT_ONLY: &[&str] = &[LEAVE_LOBBY, ROOM_OPTION, SEND_CHAT, SET_GUEST];

/// The client's yes/no values, a table of `NO`, `YES` (getter `0x141b9fbd0`).
const YES: &str = "YES";
const NO: &str = "NO";

/// Players a World room holds. The World opens every room with four seats
/// (`pes_world::world`), and `RoomDetail` does not carry the number, so it is
/// repeated here; the creator's own `max_players` is not kept by the World.
const ROOM_SEATS: i64 = 4;

/// The chat channel this generation uses outside a co-op room (OBSERVED, the
/// value `0x1410e84a0` writes into `CMD_SEND_TEXTCHAT`).
const ROOM_CHANNEL: &str = "ROOM";

/// Lobbies, rooms and chat for one connection of PES 2021 or PES 2017.
#[derive(Debug, Clone)]
pub struct Pes2021Rooms {
    title: Title,
    /// The title on the wire, when its handlers are another title's
    /// (`Title::chain_title`).
    wire: Title,
}

impl Pes2021Rooms {
    pub fn for_title(title: Title) -> Self {
        Self { title, wire: title }
    }

    /// The title on the wire, for a title served by another's handlers.
    pub fn for_wire(mut self, wire: Title) -> Self {
        self.wire = wire;
        self
    }

    fn command_table(&self) -> &'static [&'static str] {
        if self.title == Title::Pes2014 {
            COMMANDS_2014
        } else if self.title == Title::Pes2021 {
            COMMANDS_2021
        } else {
            COMMANDS
        }
    }

    pub fn title(&self) -> Title {
        self.title
    }

    /// Whether this title's room list carries what the creator asked for and
    /// its lobbies are told apart by `lobby_type` (READ, see [`MULTI`]).
    fn reads_room_options(&self) -> bool {
        matches!(self.wire, Title::Pes2014 | Title::Pes2015 | Title::Pes2016)
    }

    /// Whether `conn`'s room list shows `room`: a client that came from the
    /// Team Play Lobby sees the rooms made as `MULTI` and any other lobby
    /// the rest. A client that has not asked for a lobby list, a room whose
    /// creation this process did not see, and a room the client is in all
    /// show.
    fn shows(&self, s: &mut Shared, conn: Option<ConnId>, detail: &RoomDetail) -> bool {
        let room = detail.id;
        if !self.reads_room_options() {
            return true;
        }
        let Some(c) = conn else {
            return true;
        };
        let view = s.view(c);
        let (kind, inside) = (view.lobby_kind.clone(), view.room == Some(room));
        let (Some(kind), false) = (kind, inside) else {
            return true;
        };
        let Some(options) = s.options_of(detail) else {
            return true;
        };
        (kind == MULTI) == (options.text("match_type") == Some(MULTI))
    }
}

/// What this module remembers about one connection, to render the World's
/// messages as that client expects them.
#[derive(Debug, Default)]
struct View {
    /// The connection's own player, from the World's `ProfileSelected`.
    me: Option<ProfileId>,
    /// Requests routed to the World and not answered yet, with their `rqid`.
    pending: Vec<(&'static str, i64)>,
    /// The room this client entered from the lobby. A room a quick match put
    /// it in is not one: that flow reads none of the pushes below.
    room: Option<RoomId>,
    /// A `CMD_JOIN_ROOM_NTL` waiting for the room's addresses, which the World
    /// sends right after the join.
    joining: Option<RoomId>,
    /// The owner this client was last shown.
    owner: Option<ProfileId>,
    /// This player's slot in the match, from the last member list.
    slot: Option<u8>,
    /// The state this client was last shown for its room.
    state: Option<crate::room::RoomState>,
    /// Rooms this client's room list holds, so a room it has not been shown
    /// is added and a known one is replaced. Kept for PES 2017 only.
    listed: std::collections::HashSet<RoomId>,
    /// Players this client's member list holds, for the same reason. PES 2017
    /// and PES 2021, emptied when the client leaves its room.
    shown_members: std::collections::HashSet<i64>,
    /// The match length this client was last told for its room, by
    /// `CMD_WATCH_DECIDE_GAMEENV`. `None` is the length a room is opened
    /// with, which every client already assumes.
    minutes: Option<u8>,
    /// The block this client watches with `CMD_REQWATCH_BLOCK` and the number
    /// of players it was last told are in it. PES 2014 only.
    block_watch: Option<(i64, i64)>,
    /// The `lobby_type` of this client's last `CMD_GET_LOBBYLIST`: the menu
    /// entry it came from (`FREE`, `MULTI`, ...). PES 2014, 2015 and 2016 only.
    lobby_kind: Option<String>,
    /// What this client asked for in a `CMD_CREATEJOIN_ROOM` still unanswered,
    /// kept for the room once the World opens it.
    create_options: Option<KvMessage>,
    /// Whether the room this client is in was made in the Team Play Lobby:
    /// it made it as `MULTI` or came to it from that lobby's list.
    multi_room: bool,
}

/// Oldest requests are dropped past this many, so a refusal the World never
/// sends for some request cannot grow the list without bound.
const MAX_PENDING: usize = 16;

/// Per-connection views, and what every connection has been told about players.
///
/// Process-wide because the instance that routes a connection's requests and
/// the one that renders the World's messages to it are different objects: the
/// runtime renders through one profile per title for every recipient. `views`
/// is released on disconnect by `ContextHandler::forget` below; `names` and
/// `guests` are kept by player id, not connection, and grow with the distinct
/// players this deployment has ever seen mentioned, the same shape as
/// [`crate::account::AccountStore`] and bounded the same way - by the size of
/// the population, not by a connection that failed to clean up after itself.
#[derive(Debug, Default)]
struct Shared {
    views: HashMap<ConnId, View>,
    /// Display names by player, from every message that carries one. The World
    /// keeps a room's occupants as ids, and the room lists name them.
    names: HashMap<ProfileId, String>,
    /// Guests by player, from the World's `GuestSet`.
    guests: HashMap<ProfileId, Option<String>>,
    /// Each lobby room's current match id, and the connections that have been
    /// given it. See [`room_match_id`].
    room_matches: HashMap<RoomId, (i64, std::collections::HashSet<ConnId>)>,
    /// The `game_env` each lobby room's owner last sent in `CMD_SET_GAMEENV`,
    /// as it sent it. The World keeps only the match length, and the room
    /// list and `CMD_WATCH_DECIDE_GAMEENV` carry the other settings too.
    room_envs: HashMap<RoomId, KvMessage>,
    /// What each room's creator asked for in `CMD_CREATEJOIN_ROOM` (see
    /// [`ROOM_OPTION_FIELDS`]), which the World does not keep. PES 2014, 2015
    /// and 2016 only.
    ///
    /// Process-wide like the rest, and room ids are only unique within one
    /// World, so each entry names its creator and a lookup takes the entry
    /// whose creator is in the room it is asked about.
    room_options: HashMap<RoomId, Vec<RoomOptions>>,
}

/// What one room's creator asked for.
#[derive(Debug)]
struct RoomOptions {
    creator_conn: ConnId,
    creator: ProfileId,
    fields: KvMessage,
}

/// The `CMD_CREATEJOIN_ROOM` request fields kept for a room, and the field of
/// the room list each is sent back as. READ: the three titles' room lists
/// carry the fields that follow (`corpus/pes2014/reference/command-schema.txt`,
/// `corpus/pes2015/reference/command-schema.txt`, `corpus/pes2016/...`), PES
/// 2014's with `match_type` and `team_flag`, which the other two have only in
/// the request.
const ROOM_OPTION_FIELDS: &[(&str, &str)] = &[
    ("match_type", "match_type"),
    ("team_flag", "team_flag"),
    ("max_players", "max_players"),
    ("is_invite_limit", "is_invite_limit"),
    ("enable_guest", "enable_guest"),
    ("vs_com", "vs_com"),
    ("use_original_player", "is_original_player"),
    ("is_anyplayers", "is_anyplayers"),
    ("auto_start_num", "auto_start_num"),
    ("game_rating_limit", "game_rating_limit"),
];

/// The lobby type of the Team Play Lobby, and the room `match_type` of a room
/// made in it. READ: PES 2014 sets the lobby type from the menu scene in the
/// function at `0xa7cb90` (`MENU`, `NETCLIENT`, `QUICK`, `FREE`, `MULTI`,
/// `COMPE`, `MLO`), its room `match_type` enumeration is `OC_RANKING`,
/// `OC_FREE`, `COMMU`, `COMMU_LEAGUE`, `COMMU_VERSUS`, `COMMU_1VS1_RANK`,
/// `MULTI` (`0x19e81c7`), and the Match menu's `multilobby` entry is Team Play
/// Lobby (`docs/pes2014-bringup.md`). PES 2015 and PES 2016 have the same
/// lobby names and `MULTI` among the room types.
pub const MULTI: &str = "MULTI";

/// The lobby room a player entered with `CMD_CREATEJOIN_ROOM` or
/// `CMD_JOIN_ROOM` and has not left, for services outside the World that
/// must group a room's players (the PES 2017 Team Play relay). `None` for a
/// player in no lobby room, which includes a quick match's.
pub fn lobby_room_of_player(pid: i64) -> Option<i64> {
    let s = shared();
    s.views
        .values()
        .filter(|v| v.me.is_some_and(|me| wire_pid(me.0) == pid))
        .find_map(|v| v.room)
        .map(|r| i64::from(r.0))
}

/// Whether player `pid` is in a room of the Team Play Lobby: it made the room
/// as `MULTI` or came to it from that lobby's list (PES 2014, 2015 and 2016
/// only; see [`MULTI`]).
pub fn in_team_play_room(pid: i64) -> bool {
    shared()
        .views
        .values()
        .any(|v| v.room.is_some() && v.multi_room && v.me.is_some_and(|me| wire_pid(me.0) == pid))
}

/// `CMD_GET_MATCHID` for a connection in a lobby room: one id for every
/// member of the room's match. The first member to ask is given a new id from
/// `allocate`, the others the same one; a member asking a second time is
/// starting the room's next match and gets a new one. `None` outside a lobby
/// room, where a quick match's pairing or the menu answers.
///
/// Both players of one room match asked, and each was given its own id from
/// the menu's counter (OBSERVED, PES 2017 Team Play, two clients). That they
/// should share one is INFERRED from quick match, where the id is the match's
/// and the same for both (`crate::pes2021_world`).
pub fn room_match_id(conn: ConnId, allocate: impl FnOnce() -> i64) -> Option<i64> {
    let mut s = shared();
    let room = s.view(conn).room?;
    let entry = s
        .room_matches
        .entry(room)
        .or_insert_with(|| (0, Default::default()));
    if entry.1.is_empty() || entry.1.contains(&conn) {
        entry.0 = allocate();
        entry.1.clear();
    }
    entry.1.insert(conn);
    Some(entry.0)
}

/// The owner starting a room's match ends the previous one's ids: the next
/// member to ask for a match id is the first of the new match. The ask-twice
/// rule of [`room_match_id`] alone gave a guest who took a leaver's seat the
/// previous match's id whenever the host had not yet asked for the new one
/// (INFERRED from the rule; not seen on a client).
fn start_room_match(conn: ConnId) {
    let mut s = shared();
    if let Some(room) = s.view(conn).room {
        s.room_matches.remove(&room);
    }
}

/// The match length a `CMD_SET_GAMEENV` names, in minutes: `game_env`'s
/// `gametime`, as a number or as text that starts with one. PES 2017 sends
/// `game_env` as a record (its schema); the type of `gametime` in it is not
/// read, and the room list sends it back as a number.
fn requested_minutes(request: &KvMessage) -> Option<u8> {
    let env = request.record(crate::room::GameEnv::FIELD);
    let value = env
        .and_then(|e| e.get("gametime"))
        .or_else(|| request.get("gametime"))?;
    let minutes = match value {
        KvValue::Number(n) => *n,
        KvValue::Text(t) => t
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .ok()?,
        _ => return None,
    };
    u8::try_from(minutes).ok().filter(|m| *m > 0)
}

/// `CMD_WATCH_DECIDE_GAMEENV` for a member of a room whose match length is
/// now `minutes`, when it has not been told that length yet.
fn decided_gameenv(
    title: Title,
    s: &mut Shared,
    conn: ConnId,
    room: RoomId,
    minutes: u8,
) -> Option<KvMessage> {
    let shown = s
        .view(conn)
        .minutes
        .replace(minutes)
        .unwrap_or(pes_world::model::DEFAULT_MATCH_MINUTES);
    (shown != minutes).then(|| {
        let mut m = crate::watches::push(crate::room::WATCH_DECIDE_GAMEENV);
        m.set_record(
            crate::room::GameEnv::FIELD,
            room_gameenv(title, s, room, minutes),
        );
        m
    })
}

/// A room's settings: what its owner sent, with the World's match length;
/// [`gameenv`] for a room whose owner sent none. OBSERVED: a pushed
/// `game_env` of the defaults showed the guest Injuries OFF while the host
/// had set them ON.
fn room_gameenv(title: Title, s: &Shared, room: RoomId, minutes: u8) -> KvMessage {
    let mut g = s
        .room_envs
        .get(&room)
        .cloned()
        .unwrap_or_else(|| gameenv(title, minutes));
    set_gametime(title, &mut g, minutes);
    g
}

/// `gametime` as the title's room-list decoder reads it. PES 2014's decoder
/// tests it as text (READ, `isSTR` before the read, 0x1633de0) and the client
/// sends it as text (`"10MINUTES"`, OBSERVED), so a number is not read: with
/// one, the room the client had just seen created did not appear in the other
/// client's Match Room List (OBSERVED 2026-10-23). The other titles keep the
/// number.
fn set_gametime(title: Title, g: &mut KvMessage, minutes: u8) {
    if title == Title::Pes2014 {
        g.set_text("gametime", &format!("{minutes}MINUTES"));
    } else {
        g.set_num("gametime", i64::from(minutes));
    }
}

/// Put `pid`'s connection `conn` in lobby room `room`, as the World's
/// `ProfileSelected` and `RoomJoined` after a `CMD_CREATEJOIN_ROOM` do.
#[cfg(test)]
pub(crate) fn enter_lobby_room(conn: ConnId, pid: i64, room: i64) {
    let mut s = shared();
    let view = s.view(conn);
    view.me = Some(ProfileId(pid as i32));
    view.room = Some(RoomId(room as i32));
}

fn shared() -> std::sync::MutexGuard<'static, Shared> {
    static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();
    SHARED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn view(&mut self, conn: ConnId) -> &mut View {
        self.views.entry(conn).or_default()
    }

    /// The `rqid` of the oldest outstanding `command` on `conn`, taken.
    fn take(&mut self, conn: Option<ConnId>, command: &str) -> Option<i64> {
        let view = self.view(conn?);
        let at = view.pending.iter().position(|(c, _)| *c == command)?;
        Some(view.pending.remove(at).1)
    }

    fn has(&mut self, conn: Option<ConnId>, command: &str) -> bool {
        conn.is_some_and(|c| self.view(c).pending.iter().any(|(p, _)| *p == command))
    }

    /// What the creator of `detail`'s room asked for, if its creator is still
    /// among the occupants or is the only creator this process knows for the
    /// room's id.
    fn options_of(&self, detail: &RoomDetail) -> Option<&KvMessage> {
        let all = self.room_options.get(&detail.id)?;
        all.iter()
            .find(|o| detail.occupants.iter().any(|m| m.profile == o.creator))
            .or_else(|| (all.len() == 1).then(|| &all[0]))
            .map(|o| &o.fields)
    }

    fn name_of(&self, profile: ProfileId) -> String {
        self.names.get(&profile).cloned().unwrap_or_default()
    }
}

/// A reply naming `command`, carrying the number of the request it answers
/// when that request is still outstanding on `conn`.
fn reply(s: &mut Shared, conn: Option<ConnId>, command: &str, result: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, result);
    if let Some(rqid) = s.take(conn, command) {
        m.set_num(ANSWERS, rqid);
    }
    m
}

fn ok(s: &mut Shared, conn: Option<ConnId>, command: &str) -> KvMessage {
    reply(s, conn, command, ResultCode::NoErr.as_str())
}

/// A list watch's message. See the module doc for how the client merges it.
fn list(mut m: KvMessage, list_type: &str, key: &str, entries: Vec<KvMessage>) -> KvMessage {
    m.set_text("list_type", list_type);
    m.set_num("list_num", entries.len() as i64);
    m.set_text("list_key_name", key);
    m.set_list("list_data", entries);
    m
}

/// A list message for `title`'s merge, preceded by the removal of what the
/// client holds and this list no longer has.
///
/// PES 2017's generic list merge (`0x35b444f`, INFERRED from its decompile;
/// OBSERVED in a live trace: a `RELOAD` list with one member reached the typed
/// decoder as `list_data=[]`, `list_num=0`) knows three types. For each element
/// it erases the cache entry with the same key whatever the type, and inserts
/// the element only for `ADD` and `UPDATE`. It has no `RELOAD` string, so a
/// `RELOAD` list erases and inserts nothing and the client sees an empty list.
/// PES 2021's merge does clear and add (`0x1411c5dd0`), which is why the shape
/// was `RELOAD` here. For PES 2017 the full list goes as `ADD` (an element
/// already held is replaced) and the keys to remove go first as `DEL`.
fn list_for(
    title: Title,
    head: KvMessage,
    key: &str,
    entries: Vec<KvMessage>,
    removals: Option<KvMessage>,
) -> Vec<KvMessage> {
    if !title.is_2017_dialect() {
        return vec![list(head, "RELOAD", key, entries)];
    }
    let mut out: Vec<KvMessage> = removals.into_iter().collect();
    out.push(list(head, "ADD", key, entries));
    out
}

/// `DEL` for `keys`: a push carrying only each key, which is all the merge reads
/// of a deleted element (CHOSEN; the merge reads the element's key field and no
/// other for a `DEL`). `None` when there is nothing to remove.
fn removal_list(command: &str, key: &str, keys: &[i64]) -> Option<KvMessage> {
    if keys.is_empty() {
        return None;
    }
    let gone = keys
        .iter()
        .map(|k| {
            let mut e = KvMessage::new();
            e.set_num(key, *k);
            e
        })
        .collect();
    Some(list(crate::watches::push(command), "DEL", key, gone))
}

fn yes_no(b: bool) -> &'static str {
    if b {
        YES
    } else {
        NO
    }
}

/// A room status from the client's table (`NA`, `WAITING`, `SETENV`, `GAME`,
/// `RESULT`, ...; getter `0x141b9fae0`). Which World phase is which status is
/// INFERRED from the names.
fn status(phase: MatchPhase) -> &'static str {
    match phase {
        MatchPhase::Idle => "WAITING",
        MatchPhase::Ready | MatchPhase::TeamSelect => "SETENV",
        MatchPhase::Playing => "GAME",
        MatchPhase::Finished | MatchPhase::SeriesEnding => "RESULT",
    }
}

/// The room state a World phase is shown as, for `CMD_WATCH_ROOMSTATE`.
///
/// A PES 2017 room match between its result and its players' return is
/// `RESULTWAIT`: the client's state table (filled at `0x46bfd63`) numbers it 6, and its
/// Free lobby room task treats `RESULTWAIT` followed by `WAITING` as the
/// return from a match (`0x34a540b`, READ). Any state but `WAITING` stops the
/// Team Play room's countdown logic (`0x34bce5f`, READ). PES 2021's table was
/// not read, so it keeps `SETENV` there.
fn room_state_of(title: Title, m: &pes_world::model::MatchState) -> crate::room::RoomState {
    use crate::room::RoomState;
    if title.is_2017_dialect() && m.phase == MatchPhase::TeamSelect && !m.returning.is_empty() {
        return RoomState::ResultWait;
    }
    match m.phase {
        MatchPhase::Idle => RoomState::Waiting,
        MatchPhase::Ready | MatchPhase::TeamSelect => RoomState::SetEnv,
        MatchPhase::Playing => RoomState::Game,
        MatchPhase::Finished | MatchPhase::SeriesEnding => RoomState::Result,
    }
}

/// `HOME` or `AWAY`, the two sides the client's table starts with. Before
/// sides are assigned, CHOSEN by order of entry.
fn side(occupant: &RoomOccupant) -> &'static str {
    match occupant.side {
        Some(Side::Home) => "HOME",
        Some(Side::Away) => "AWAY",
        None if occupant.position % 2 == 1 => "AWAY",
        None => "HOME",
    }
}

/// The room's match settings. The World keeps the match length and nothing
/// else, so the rest are CHOSEN as the defaults a PES 2013 room reports
/// ([`crate::room::GameEnv`]); `gametime` is a number of minutes here, where
/// PES 2013 names it.
///
/// `limitTime` is `NOSET` for PES 2021 and `MIDDLE` for PES 2017. PES 2017's
/// room list builder (`0x34a3a01`) copies each cached room and leaves it out of
/// the Match Room List when the index of its `limitTime` in the client's table
/// `NOSET, SHORT, MIDDLE, LONG` (`0x26dfaf0`, filled at `0x46c4ca4`) is 0
/// (INFERRED from the disassembly: the handler stores that index at room+0x90,
/// the builder skips the room when it reads 0 there). The creator's own value
/// is not kept by the World, so `MIDDLE` is CHOSEN; it is the value a PES 2013
/// room reported in a captured session.
fn gameenv(title: Title, minutes: u8) -> KvMessage {
    let mut g = KvMessage::new();
    g.set_text("cpuLevel", "NORMAL");
    set_gametime(title, &mut g, minutes);
    g.set_text("injury", NO);
    g.set_num("ball_type", 0);
    g.set_text("exGame", NO);
    g.set_text("pkOnOff", NO);
    g.set_num("substitution", 3);
    g.set_text("exSubstitution", NO);
    g.set_text(
        "limitTime",
        if title.is_2017_dialect() {
            "MIDDLE"
        } else {
            "NOSET"
        },
    );
    g
}

/// `CMD_REQWATCH_BLOCK`'s reply: the block and how many players are in it.
/// READ: the decoder reads one record, `block`, with `block_id` and
/// `block_user_count` (`corpus/pes2014/reference/command-schema.txt`). The
/// block is the World's lobbies together, so the count is the sum of their
/// occupants (INFERRED from the name); `block_id` is the one the client asked
/// for.
fn block_record(block_id: i64, users: i64) -> KvMessage {
    let mut block = KvMessage::new();
    block.set_num("block_id", block_id);
    block.set_num("block_user_count", users);
    block
}

fn block_reply(
    s: &mut Shared,
    conn: Option<ConnId>,
    lobbies: &[pes_world::model::LobbySummary],
) -> Vec<KvMessage> {
    let users: i64 = lobbies.iter().map(|l| i64::from(l.occupants)).sum();
    let block_id = match conn {
        Some(c) => {
            let view = s.view(c);
            let id = view.block_watch.map_or(0, |(id, _)| id);
            view.block_watch = Some((id, users));
            id
        }
        None => 0,
    };
    let mut m = ok(s, conn, WATCH_BLOCK);
    m.set_record("block", block_record(block_id, users));
    vec![m]
}

/// The watch's update when a player arrives in or leaves the lobby `conn` is
/// in, for a client that armed `CMD_REQWATCH_BLOCK`; nothing for any other.
/// Pushed like the room list's updates, with no request number.
fn block_push(s: &mut Shared, conn: Option<ConnId>, delta: i64) -> Vec<KvMessage> {
    let Some(view) = conn.map(|c| s.view(c)) else {
        return Vec::new();
    };
    let Some((block_id, users)) = view.block_watch else {
        return Vec::new();
    };
    let users = (users + delta).max(0);
    view.block_watch = Some((block_id, users));
    let mut m = crate::watches::push(WATCH_BLOCK);
    m.set_record("block", block_record(block_id, users));
    vec![m]
}

/// `CMD_REQWATCHL_BLOCK_MATCH_LIST`: the matches under way in the lobby, keyed
/// by `room_id`. READ: each entry has `room_name`, `room_id`, `match_id`,
/// `game_phase` and `home` and `away` records of `name`, `pid`, `team_id` and
/// `score` (one record of the five period counts). The sides are the room's
/// match state; a room not in a match is not listed. CHOSEN: `match_id` is the
/// room id and `game_phase` is `ENTRY` until the host has reported a period or
/// a goal, then the reported period (the client's table, PES 2013 `0x23`).
///
/// READ (PES 2021, `CmdReqwatchlBlockMatchListResult::decode`, `0x141d62ff0`,
/// `tools/pes2021-decoder-nesting.py`): a side is `pname{name,..}`, `pid`,
/// `team_id` and `score` as one record of the period counts, and `match_id` is
/// text. `nested` selects that shape over PES 2014's.
fn block_match_list(
    s: &mut Shared,
    conn: Option<ConnId>,
    rooms: &[RoomDetail],
    nested: bool,
) -> KvMessage {
    let names = &*s;
    let side = |profile: Option<ProfileId>, team: Option<u16>, goals: [u8; 5]| {
        let mut score = KvMessage::new();
        for (key, g) in [
            "score_1st",
            "score_2nd",
            "score_ex1st",
            "score_ex2nd",
            "score_pk",
        ]
        .iter()
        .zip(goals)
        {
            score.set_num(key, i64::from(g));
        }
        let mut r = KvMessage::new();
        r.set_num("pid", profile.map_or(0, |p| wire_pid(p.0)));
        let name = profile.map(|p| names.name_of(p)).unwrap_or_default();
        if nested {
            r.set_record("pname", player_name(&name));
        } else {
            r.set_text("name", &name);
        }
        r.set_num("team_id", i64::from(team.unwrap_or(0)));
        if nested {
            r.set_record("score", score);
        } else {
            r.set_list("score", vec![score]);
        }
        r
    };
    let entries: Vec<KvMessage> = rooms
        .iter()
        .filter(|d| {
            matches!(
                d.match_state.phase,
                MatchPhase::TeamSelect | MatchPhase::Playing
            )
        })
        .map(|d| {
            let m = &d.match_state;
            let mut e = KvMessage::new();
            e.set_num("room_id", i64::from(d.id.0));
            e.set_text("room_name", &d.name);
            if nested {
                e.set_text("match_id", &d.id.0.to_string());
            } else {
                e.set_num("match_id", i64::from(d.id.0));
            }
            let kicked_off = m.state != 0 || m.home_goals.total() + m.away_goals.total() > 0;
            e.set_text(
                "game_phase",
                if kicked_off {
                    match m.current_period() {
                        pes_world::model::Period::FirstHalf => "1ST",
                        pes_world::model::Period::SecondHalf => "2ND",
                        pes_world::model::Period::ExtraFirst => "EX1ST",
                        pes_world::model::Period::ExtraSecond => "EX2ND",
                        pes_world::model::Period::Penalties => "PK",
                    }
                } else {
                    "ENTRY"
                },
            );
            e.set_record("home", side(m.home, m.home_team, m.home_goals.0));
            e.set_record("away", side(m.away, m.away_team, m.away_goals.0));
            e
        })
        .collect();
    let head = ok(s, conn, BLOCK_MATCH_LIST);
    list(head, "RELOAD", "room_id", entries)
}

/// One room of `CMD_REQWATCHL_ROOMLIST`, keyed by `room_id`.
///
/// `max_players`, `is_invite_limit`, `vs_com`, `is_anyplayers`,
/// `is_select_gk` and `auto_start_num` are what the creator asked for in
/// `CMD_CREATEJOIN_ROOM`, which the World does not keep: they are CHOSEN as an
/// open room of four. `owner_lang`, `game_rating_limit` and `dlcontent` are left
/// out, since nothing establishes their values and an absent key keeps the
/// client's default.
fn room_entry(title: Title, wire: Title, s: &Shared, d: &RoomDetail) -> KvMessage {
    let owner = d
        .occupants
        .iter()
        .find(|o| o.is_owner)
        .or(d.occupants.first());
    let gamers: Vec<KvMessage> = d
        .occupants
        .iter()
        .map(|o| {
            let mut g = KvMessage::new();
            g.set_num("pid", wire_pid(o.profile.0));
            g.set_text("is_room_owner", yes_no(o.is_owner));
            g.set_text("side", side(o));
            g.set_num("enter_no", i64::from(o.position));
            if let Some(slot) = o.participant_slot {
                g.set_num("game_no", i64::from(slot));
            }
            g
        })
        .collect();
    let mut r = KvMessage::new();
    r.set_num("room_id", i64::from(d.id.0));
    r.set_text("status", status(d.match_state.phase));
    r.set_text("game_phase", "ENTRY");
    r.set_text("name", &d.name);
    r.set_record("gameenv", room_gameenv(title, s, d.id, d.match_minutes));
    r.set_num("gamer_num", gamers.len() as i64);
    r.set_list("gamer", gamers);
    r.set_text("is_passwd", yes_no(d.locked));
    r.set_num("max_players", ROOM_SEATS);
    r.set_text("is_invite_limit", NO);
    r.set_text("is_original_player", NO);
    r.set_text("vs_com", NO);
    r.set_record(
        "owner_pname",
        player_name(&owner.map(|o| s.name_of(o.profile)).unwrap_or_default()),
    );
    r.set_num("room_user_count", d.occupants.len() as i64);
    r.set_text("is_anyplayers", NO);
    r.set_text("is_select_gk", NO);
    r.set_num("auto_start_num", 0);
    r.set_num("room_number", i64::from(d.id.0));
    // PES 2014 compares the room's `dlcontent` with its own data pack before it
    // enters (OBSERVED: with the key absent, Enter on a listed room showed
    // "Data Pack Incompatible." and sent nothing). The client's own data pack
    // version is `0.00` (READ, docs/pes2014-bringup.md "Version replies"), and
    // that is also what its login sends as `dlc_version`; a room owned by a
    // client of the same pack carries it (INFERRED).
    //
    // PES 2016 shows the same dialog on Enter in a listed room (OBSERVED
    // 2026-10-24, two clients, no request sent after Enter) and its login and
    // `CMD_CHECK_CHEAT` send `dlc_version` "0.00" (OBSERVED), so its rooms
    // carry "0.00" as PES 2014's do. PES 2015 logs in with "1.00" (OBSERVED),
    // so its rooms carry "1.00"; its room entry was not exercised (INFERRED).
    // That the room's `dlcontent` is what the joiner compares is INFERRED for
    // PES 2016: the key is in its room decoders' vocabulary (READ), the
    // comparison itself was not traced.
    if let Some(version) = room_dlcontent(title, wire) {
        r.set_text("dlcontent", version);
    }
    // What the creator asked for replaces the chosen defaults above for the
    // titles that read it back (`ROOM_OPTION_FIELDS`).
    if matches!(wire, Title::Pes2014 | Title::Pes2015 | Title::Pes2016) {
        if let Some(options) = s.options_of(d) {
            for (asked, listed) in ROOM_OPTION_FIELDS {
                match options.get(asked) {
                    Some(KvValue::Text(t)) => {
                        r.set_text(listed, t);
                    }
                    Some(KvValue::Number(n)) => {
                        r.set_num(listed, *n);
                    }
                    _ => {}
                }
            }
        }
    }
    r
}

/// The data pack version a room carries, for the titles that check it before
/// entering. `None` leaves the key out and the client's default in place.
fn room_dlcontent(title: Title, wire: Title) -> Option<&'static str> {
    match (title, wire) {
        (Title::Pes2014, _) | (_, Title::Pes2016) => Some("0.00"),
        (_, Title::Pes2015) => Some("1.00"),
        _ => None,
    }
}

/// **Debug only, off unless `PES21_PHANTOMS` is set** to a count (at most 21):
/// that many members that exist only in the lists this server sends, so a lone
/// client sees a room with other users in it and the match menus that need
/// them can be reached. They never answer a packet, so no match can actually
/// be played with them (CHOSEN, the way `PES13_PHANTOM` is for PES 2013).
fn with_phantoms(s: &mut Shared, peers: &[PeerRecord]) -> Vec<PeerRecord> {
    let n: usize = std::env::var("PES21_PHANTOMS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
        .min(21);
    let mut all = peers.to_vec();
    if n == 0 || all.is_empty() {
        return all;
    }
    for i in 0..n {
        let profile = ProfileId(900_001 + i as i32);
        s.names.insert(profile, format!("Phantom{}", i + 1));
        all.push(PeerRecord {
            profile,
            addresses: PeerAddresses::default(),
            participant_slot: Some((all.len()) as u8),
        });
    }
    all
}

/// One member of `CMD_REQWATCHL_ROOMPLAYERLIST_NTL`, keyed by `pid`, with the
/// addresses the player reported in `CMD_SEND_IPANDPORT_NTL` handed on as they
/// arrived. `room_player_id` is CHOSEN as the pid, the only identifier this
/// server gives a player; `game_entry_no` is left out for a player who has not
/// entered the match (see the module doc on negative numbers).
fn member_entry(s: &Shared, peer: &PeerRecord, position: usize, owner: bool) -> KvMessage {
    let ntl = peer.addresses.ntl.clone().unwrap_or_default();
    let name = s.name_of(peer.profile);
    let guest = s.guests.get(&peer.profile).cloned().flatten();
    let mut guest_info = KvMessage::new();
    guest_info.set_record("pname", player_name(guest.as_deref().unwrap_or("")));
    guest_info.set_text("is_platform_guest", NO);

    let mut e = KvMessage::new();
    e.set_record("host_addr", address(&ntl.host));
    e.set_record("reflexive_addr", address(&ntl.reflexive));
    e.set_record("relayed_addr", address(&ntl.relayed));
    e.set_num("ntl_nat_type", ntl.nat_type);
    e.set_num("pid", wire_pid(peer.profile.0));
    e.set_num("room_player_id", wire_pid(peer.profile.0));
    e.set_num("room_entry_no", position as i64);
    if let Some(slot) = peer.participant_slot {
        e.set_num("game_entry_no", i64::from(slot));
    }
    e.set_record("pname", player_name(&name));
    // PES 2017 names the member directly as well (its schema).
    e.set_text("name", &name);
    e.set_text("is_owner", yes_no(owner));
    e.set_text("side", if position % 2 == 1 { "AWAY" } else { "HOME" });
    e.set_text("is_quality_bad", NO);
    e.set_text("has_guest", yes_no(guest.is_some()));
    e.set_record("guest_info", guest_info);
    e
}

/// Who has entered the match: `entry_count`, and one `entrygame` entry per
/// entered player with its place in the room and its slot in the match.
fn entry_game(mut m: KvMessage, peers: &[PeerRecord]) -> KvMessage {
    let entered: Vec<KvMessage> = peers
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let slot = p.participant_slot?;
            let mut e = KvMessage::new();
            e.set_num("pid", wire_pid(p.profile.0));
            e.set_num("entryNum", i as i64);
            e.set_num("gameNum", i64::from(slot));
            Some(e)
        })
        .collect();
    m.set_num("entry_count", entered.len() as i64);
    m.set_list("entrygame", entered);
    m
}

/// A new owner, as `conn` is told it: `AppointOwner` with the room's password
/// to the player who is now owner, whose client then takes the room over
/// (`CMD_ENTRY_GAME`, then `CMD_SET_ROOM_OPTION` with its own pid and that
/// password), and `OwnerChanged` to everyone else (inferred, read from the
/// PES 2017 client at 0x3542f4c and 0x34a4ba6). PES 2021's handler sets the
/// owner from either event and was not read further, so it keeps
/// `OwnerChanged` for everyone.
fn owner_push(
    title: Title,
    s: &mut Shared,
    conn: Option<ConnId>,
    owner: ProfileId,
    password: Option<&str>,
) -> KvMessage {
    let me = conn.and_then(|c| s.view(c).me);
    if !title.is_2017_dialect() || me != Some(owner) {
        return room_state("OwnerChanged", owner);
    }
    let mut m = room_state("AppointOwner", owner);
    m.set_text("password", password.unwrap_or(""));
    m
}

/// `CMD_WATCH_ROOMSTATE`. `state` is CHOSEN as `WAITING`: the World's messages
/// that change an owner do not carry the room's phase.
fn room_state(event: &str, owner: ProfileId) -> KvMessage {
    let mut m = crate::watches::push(WATCH_ROOMSTATE);
    crate::watches::RoomStateChange {
        event: event.to_string(),
        owner_pid: wire_pid(owner.0),
        state: crate::room::RoomState::Waiting,
    }
    .write_into(&mut m);
    m
}

/// The commands a refused operation can be answering, in the order they are
/// looked for among the connection's outstanding requests.
fn answered_by(operation: Operation) -> &'static [&'static str] {
    match operation {
        Operation::ListLobbies => &[GET_LOBBYLIST, WATCH_BLOCK],
        Operation::JoinLobby => &[JOIN_LOBBY],
        Operation::LeaveLobby => &[LEAVE_LOBBY],
        Operation::ListRooms => &[ROOM_LIST, BLOCK_MATCH_LIST],
        Operation::CreateRoom => &[CREATE_ROOM],
        Operation::JoinRoom => &[JOIN_ROOM],
        Operation::RequestPeerAddresses => &[MEMBER_LIST, GET_ENTRY_GAME],
        Operation::SetRoomName => &[ROOM_OPTION],
        Operation::SetParticipation => &[ENTRY_GAME],
        Operation::Chat => &[SEND_CHAT],
        Operation::SetGuest => &[SET_GUEST],
        Operation::LookupPeer => &[GET_IPANDPORT],
        _ => &[],
    }
}

/// The `result` a refusal carries. The two join failures are the ones the
/// client's join handler tells apart (OBSERVED, `0x1410f7b30`); everything else
/// is the general refusal.
fn refusal(operation: Operation, reason: Reject) -> &'static str {
    match (operation, reason) {
        (Operation::JoinRoom, Reject::WrongPassword) => "ERR_PASSWDINCORRECT",
        (Operation::JoinRoom, Reject::NoSuchRoom) => "ERR_ROOMNOTFOUND",
        _ => ResultCode::Refused.as_str(),
    }
}

/// A field that is absent or empty, read as "not set".
fn optional(request: &KvMessage, key: &str) -> Option<String> {
    request
        .text(key)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// `list_pid`, whether it arrived as an array of numbers or of records.
fn pids(request: &KvMessage, key: &str) -> Vec<ProfileId> {
    match request.get(key) {
        Some(KvValue::Array(values)) => values
            .iter()
            .filter_map(|v| v.as_i64())
            .map(|p| ProfileId(p as i32))
            .collect(),
        Some(KvValue::List(records)) => records
            .iter()
            .filter_map(|r| r.num("pid"))
            .map(|p| ProfileId(p as i32))
            .collect(),
        _ => Vec::new(),
    }
}

/// Who a chat line is for. INFERRED from the two names in the client's table
/// (`CHAT_BAN`, `CHAT_SEND`) and the list beside them: a ban list keeps the
/// line from the players named, a send list with names reaches only them, and
/// an empty send list is the whole room.
pub(crate) fn audience(request: &KvMessage) -> ChatAudience {
    let listed = pids(request, "list_pid");
    match request.text("list_flg") {
        Some("CHAT_BAN") => ChatAudience::Except(listed),
        _ if listed.is_empty() => ChatAudience::Everyone,
        _ => ChatAudience::Only(listed),
    }
}

/// The guest a `CMD_SET_GUEST` names: `None` unless `has_guestplayer` is
/// `YES` (the client writes it from the yes/no table, `0x1410d0d70`), then the
/// name in `guest_info.pname`, which may be empty.
fn guest(request: &KvMessage) -> Option<String> {
    if request.text("has_guestplayer") != Some(YES) {
        return None;
    }
    let name = request
        .record("guest_info")
        .and_then(|g| g.record("pname"))
        .and_then(|p| p.text("name"))
        .or_else(|| request.record("pname").and_then(|p| p.text("name")))
        .or_else(|| request.text("name"))
        .unwrap_or("");
    Some(name.to_string())
}

impl Pes2021Rooms {
    /// Translate a request, or `None` if it is not one of [`COMMANDS`].
    fn command_for(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        let name = request.command()?;
        let command = *self.command_table().iter().find(|c| **c == name)?;
        let text = |k: &str| request.text(k).unwrap_or("").to_string();
        let mapped = match command {
            GET_LOBBYLIST => {
                if conn != ConnId(0) && self.reads_room_options() {
                    shared().view(conn).lobby_kind = request.text("lobby_type").map(str::to_string);
                }
                Command::ListLobbies { conn }
            }
            JOIN_LOBBY => Command::EnterLobby {
                conn,
                lobby: LobbyId(
                    request
                        .num("lobby_id")
                        .unwrap_or(0)
                        .clamp(0, i64::from(u16::MAX)) as u16,
                ),
            },
            LEAVE_LOBBY => Command::LeaveLobby { conn },
            // The block is the World's lobbies together: asking for them is
            // how the count is learned, and the arrivals and departures that
            // follow keep it (`block_watch`).
            WATCH_BLOCK => {
                if conn != ConnId(0) {
                    let block = request.num("block_id").unwrap_or(0);
                    shared().view(conn).block_watch = Some((block, 0));
                }
                Command::ListLobbies { conn }
            }
            ROOM_LIST => Command::ListRooms { conn },
            BLOCK_MATCH_LIST => Command::ListMatches { conn },
            CREATE_ROOM => {
                let mut capacity = None;
                if self.reads_room_options() {
                    let mut kept = KvMessage::new();
                    for (key, _) in ROOM_OPTION_FIELDS {
                        match request.get(key) {
                            Some(KvValue::Text(t)) => {
                                kept.set_text(key, t);
                            }
                            Some(KvValue::Number(n)) => {
                                kept.set_num(key, *n);
                            }
                            _ => {}
                        }
                    }
                    // The seats the creator asked for, which the World clamps
                    // to its own most (four).
                    capacity = request
                        .num("max_players")
                        .and_then(|n| u8::try_from(n).ok())
                        .filter(|n| *n >= 2);
                    if conn != ConnId(0) {
                        shared().view(conn).create_options = Some(kept);
                    }
                }
                Command::CreateRoom {
                    conn,
                    name: text("name"),
                    password: optional(request, "password"),
                    capacity,
                }
            }
            // A request with no room id is sent to room 0, which no lobby has,
            // so the client is told the room is gone rather than nothing.
            JOIN_ROOM => Command::JoinRoom {
                conn,
                room: RoomId(request.num("room_id").unwrap_or(0) as i32),
                password: optional(request, "password"),
            },
            // PES 2017 asks for a room's members before joining it, naming
            // the room, to fill its preview (observed: a guest's request
            // for room 1 while in the lobby). PES 2021 does the same, and
            // without the room's members shows "Unable to obtain relevant
            // data." (OBSERVED 2026-10-13).
            MEMBER_LIST
                if matches!(
                    self.title,
                    Title::Pes2014
                        | Title::Pes2017
                        | Title::Pes2018
                        | Title::Pes2019
                        | Title::Pes2020
                        | Title::Pes2021
                ) && request.num("room_id").is_some_and(|r| r > 0) =>
            {
                Command::PreviewRoomMembers {
                    conn,
                    room: RoomId(request.num("room_id").unwrap_or(0) as i32),
                }
            }
            MEMBER_LIST | GET_ENTRY_GAME => Command::RequestPeerAddresses { conn },
            ROOM_OPTION => Command::SetRoomName {
                conn,
                name: text("name"),
                password: optional(request, "password"),
            },
            ENTRY_GAME => Command::SetParticipation {
                conn,
                participation: if request.text("entry") == Some("FALSE") {
                    Participation::Spectating
                } else {
                    Participation::Playing
                },
            },
            SEND_CHAT => Command::RoomChat {
                conn,
                text: text("statement"),
                audience: audience(request),
            },
            SET_GUEST => Command::SetGuest {
                conn,
                guest: guest(request),
            },
            GET_IPANDPORT => Command::LookupPeer {
                conn,
                profile: ProfileId(request.num("pid").unwrap_or(0) as i32),
            },
            _ => return None,
        };
        // `handle_directly` asks with a placeholder connection only to learn
        // whether the command is routed; the real one comes through `parse`.
        if conn != ConnId(0) {
            if let Some(rqid) = request.num(envelope::RQID) {
                let mut s = shared();
                let view = s.view(conn);
                if view.pending.len() >= MAX_PENDING {
                    view.pending.remove(0);
                }
                view.pending.push((command, rqid));
            }
        }
        Some(mapped)
    }

    /// Render one World message for `conn`, or for a recipient this module
    /// knows nothing about when `conn` is `None`.
    fn render(&self, conn: Option<ConnId>, message: &Message) -> Vec<KvMessage> {
        let mut s = shared();
        let s = &mut *s;
        match message {
            // Nothing to send; what they carry is remembered.
            Message::ProfileSelected { profile, name, .. } => {
                s.names.insert(*profile, name.as_str().to_string());
                if let Some(c) = conn {
                    s.view(c).me = Some(*profile);
                }
                Vec::new()
            }
            Message::LobbyProfileSelected(p) => {
                s.names.insert(p.id, p.name.as_str().to_string());
                if let Some(c) = conn {
                    s.view(c).me = Some(p.id);
                }
                Vec::new()
            }
            Message::LoggedIn { profiles, .. }
            | Message::LobbyUserList {
                users: profiles, ..
            } => {
                for p in profiles {
                    s.names.insert(p.id, p.name.as_str().to_string());
                }
                Vec::new()
            }
            Message::LobbyOccupantArrived { profile } => {
                s.names
                    .insert(profile.id, profile.name.as_str().to_string());
                block_push(s, conn, 1)
            }
            Message::LobbyOccupantLeft { .. } => block_push(s, conn, -1),

            Message::LobbyList(lobbies) => {
                let asked_block = s.has(conn, WATCH_BLOCK);
                if asked_block && !s.has(conn, GET_LOBBYLIST) {
                    return block_reply(s, conn, lobbies);
                }
                let mut block = if asked_block {
                    block_reply(s, conn, lobbies)
                } else {
                    Vec::new()
                };
                let mut m = ok(s, conn, GET_LOBBYLIST);
                let entries: Vec<KvMessage> = lobbies
                    .iter()
                    .map(|l| {
                        let mut e = KvMessage::new();
                        e.set_num("lobby_id", i64::from(l.id.0));
                        e.set_text("name", &l.name);
                        e.set_num("player_num", i64::from(l.occupants));
                        e.set_num("player_num_max", i64::from(l.capacity));
                        // CHOSEN: the relay the client would use from this
                        // lobby; this server runs none of Konami's.
                        e.set_num("gamerelay_index", 0);
                        e
                    })
                    .collect();
                m.set_num("lobby_list_num", entries.len() as i64);
                m.set_list("lobby_list", entries);
                block.insert(0, m);
                block
            }
            // `gamerelay_web_url` is left out: this server has no relay web
            // service, and the client keeps an empty default for an absent key.
            Message::LobbyJoined { .. } => vec![ok(s, conn, JOIN_LOBBY)],
            Message::LobbyLeft { .. } => vec![ok(s, conn, LEAVE_LOBBY)],

            Message::RoomList(rooms) => {
                let matches = s
                    .has(conn, BLOCK_MATCH_LIST)
                    .then(|| block_match_list(s, conn, rooms, !self.title.is_2017_dialect()));
                if matches.is_some() && !s.has(conn, ROOM_LIST) {
                    return matches.into_iter().collect();
                }
                let shown: Vec<&RoomDetail> =
                    rooms.iter().filter(|r| self.shows(s, conn, r)).collect();
                let entries: Vec<KvMessage> = shown
                    .iter()
                    .map(|r| room_entry(self.title, self.wire, s, r))
                    .collect();
                let Some(c) = conn.filter(|_| self.title.is_2017_dialect()) else {
                    let mut out = vec![list(ok(s, conn, ROOM_LIST), "RELOAD", "room_id", entries)];
                    out.extend(matches);
                    return out;
                };
                // PES 2017's list merge has no `RELOAD` (see `list_for`), so the
                // full list is sent as `ADD`, and what an earlier list held that
                // this one does not is removed.
                let now: std::collections::HashSet<RoomId> = shown.iter().map(|r| r.id).collect();
                let view = s.view(c);
                let mut gone: Vec<i64> = view
                    .listed
                    .difference(&now)
                    .map(|r| i64::from(r.0))
                    .collect();
                gone.sort_unstable();
                view.listed = now;
                let head = ok(s, conn, ROOM_LIST);
                let mut out = list_for(
                    self.title,
                    head,
                    "room_id",
                    entries,
                    removal_list(ROOM_LIST, "room_id", &gone),
                );
                out.extend(matches);
                out
            }
            Message::RoomUpdated(detail) => {
                let mut out = Vec::new();
                if s.has(conn, ROOM_OPTION) {
                    out.push(ok(s, conn, ROOM_OPTION));
                }
                // A member is told its room's new state: nothing but
                // `StateChanged` moves a room on, the owner's included, and a
                // room left waiting holds everyone on the room screen with no
                // timer (inferred, read from the PES 2017 client at 0x34a540b
                // and 0x34a5e5f).
                if let Some(c) = conn.filter(|c| s.view(*c).room == Some(detail.id)) {
                    // The owner's match length, to the room's other members
                    // (the owner is told by `MatchTimeSet`). PES 2013's room
                    // does the same with the host's own settings.
                    out.extend(decided_gameenv(
                        self.title,
                        s,
                        c,
                        detail.id,
                        detail.match_minutes,
                    ));
                    let state = room_state_of(self.title, &detail.match_state);
                    let view = s.view(c);
                    // A room is entered waiting.
                    let was = view
                        .state
                        .replace(state)
                        .unwrap_or(crate::room::RoomState::Waiting);
                    if was != state {
                        let owner = detail
                            .occupants
                            .iter()
                            .find(|o| o.is_owner)
                            .map_or(0, |o| wire_pid(o.profile.0));
                        let mut m = crate::watches::push(WATCH_ROOMSTATE);
                        crate::watches::RoomStateChange {
                            event: crate::watches::STATE_CHANGED.into(),
                            owner_pid: owner,
                            state,
                        }
                        .write_into(&mut m);
                        out.push(m);
                    }
                }
                let push = crate::watches::push(ROOM_LIST);
                // A room this client has not been shown is added; PES 2017's
                // list has no other way to learn of it (INFERRED: its own
                // create flow reads the room back from this list).
                let unseen = match conn.filter(|_| self.title.is_2017_dialect()) {
                    Some(c) => {
                        let view = s.view(c);
                        if detail.occupants.is_empty() {
                            view.listed.remove(&detail.id);
                            false
                        } else {
                            view.listed.insert(detail.id)
                        }
                    }
                    None => false,
                };
                if detail.occupants.is_empty() {
                    s.room_envs.remove(&detail.id);
                    s.room_matches.remove(&detail.id);
                }
                let visible = detail.occupants.is_empty() || self.shows(s, conn, detail);
                if !visible {
                    return out;
                }
                out.push(if detail.occupants.is_empty() {
                    let mut gone = KvMessage::new();
                    gone.set_num("room_id", i64::from(detail.id.0));
                    list(push, "DEL", "room_id", vec![gone])
                } else {
                    list(
                        push,
                        if unseen { "ADD" } else { "UPDATE" },
                        "room_id",
                        vec![room_entry(self.title, self.wire, s, detail)],
                    )
                });
                out
            }

            Message::RoomJoined { room, .. } => {
                let Some(c) = conn else {
                    let mut m = ok(s, None, CREATE_ROOM);
                    m.set_num("room_id", i64::from(room.0));
                    return vec![m];
                };
                if s.has(conn, CREATE_ROOM) {
                    let me = s.view(c).me;
                    let view = s.view(c);
                    view.room = Some(*room);
                    view.owner = me;
                    if let Some(fields) = view.create_options.take() {
                        view.multi_room = fields.text("match_type") == Some(MULTI);
                        if let Some(creator) = me {
                            s.room_options.entry(*room).or_default().push(RoomOptions {
                                creator_conn: c,
                                creator,
                                fields,
                            });
                        }
                    }
                    let mut m = ok(s, conn, CREATE_ROOM);
                    m.set_num("room_id", i64::from(room.0));
                    vec![m]
                } else if s.has(conn, JOIN_ROOM) {
                    // Answered when the room's addresses follow, since the
                    // reply names the owner and how to reach it.
                    let view = s.view(c);
                    view.room = Some(*room);
                    view.joining = Some(*room);
                    view.multi_room = view.lobby_kind.as_deref() == Some(MULTI);
                    Vec::new()
                } else {
                    Vec::new()
                }
            }
            Message::RoomLeft { room } => {
                if let Some(c) = conn {
                    let view = s.view(c);
                    if view.room == Some(*room) {
                        view.room = None;
                        view.owner = None;
                        view.slot = None;
                        view.joining = None;
                        view.state = None;
                        view.minutes = None;
                        // The client empties its member list with the room, so
                        // the next room's list starts afresh: PES 2021 left
                        // a second room it created with VZLN_0002 when it got
                        // a stale DEL and an ADD list instead (OBSERVED).
                        view.shown_members.clear();
                    }
                    if let Some(m) = s.room_matches.get_mut(room) {
                        m.1.remove(&c);
                    }
                }
                Vec::new()
            }
            // The owner's own `CMD_SET_GAMEENV` was acknowledged by the menu;
            // the settings come back as the room's other members get them.
            Message::MatchTimeSet { minutes } => {
                match conn.and_then(|c| s.view(c).room.map(|r| (c, r))) {
                    Some((c, room)) => decided_gameenv(self.title, s, c, room, *minutes)
                        .into_iter()
                        .collect(),
                    None => Vec::new(),
                }
            }
            Message::PeerAddresses { room, peers, .. } => self.members(s, conn, *room, peers),
            Message::ParticipationAcknowledged { effective, .. } => {
                let slot = conn.and_then(|c| s.view(c).slot);
                let mut m = ok(s, conn, ENTRY_GAME);
                m.set_text("entryflag", if *effective { "TRUE" } else { "FALSE" });
                if let Some(slot) = slot.filter(|_| *effective) {
                    m.set_num("gameNum", i64::from(slot));
                }
                vec![m]
            }

            Message::ChatPosted(chat) => {
                s.names
                    .insert(chat.from, chat.from_name.as_str().to_string());
                let mut out = Vec::new();
                let mine = conn.is_some_and(|c| s.view(c).me == Some(chat.from));
                if mine && s.has(conn, SEND_CHAT) {
                    out.push(ok(s, conn, SEND_CHAT));
                }
                let mut push = crate::watches::push(WATCH_CHAT);
                push.set_text("channel", ROOM_CHANNEL);
                push.set_num("from_pid", wire_pid(chat.from.0));
                push.set_text("name", chat.from_name.as_str());
                push.set_text("statement", &chat.text);
                out.push(push);
                out
            }
            Message::GuestSet { profile, guest } => {
                s.guests
                    .insert(*profile, guest.as_ref().map(|g| g.as_str().to_string()));
                vec![ok(s, conn, SET_GUEST)]
            }
            Message::RoomOwnerChanged {
                owner, password, ..
            } => {
                if let Some(c) = conn {
                    s.view(c).owner = Some(*owner);
                }
                vec![owner_push(self.title, s, conn, *owner, password.as_deref())]
            }
            Message::KickedFromRoom { profile, by, .. } => {
                let me = conn.and_then(|c| s.view(c).me);
                if me == Some(*profile) {
                    vec![room_state("Kicked", *by)]
                } else {
                    Vec::new()
                }
            }
            // Only as the answer to this client's own lookup: the World also
            // tells a looked-up player who asked, for a title whose lobbies
            // keep player records, and these clients have no use for that.
            // A player the World will not locate (offline, or outside the
            // asker's lobby) is answered with no addresses, so the client
            // keeps the decoder's zeros (CHOSEN).
            Message::PeerLocation { peer } if s.has(conn, GET_IPANDPORT) => {
                let mut m = ok(s, conn, GET_IPANDPORT);
                if let Some(peer) = peer {
                    let ntl = peer.addresses.ntl.clone().unwrap_or_default();
                    m.set_num("pid", wire_pid(peer.profile.0));
                    m.set_num("ntl_nat_type", ntl.nat_type);
                    m.set_record("host_addr", address(&ntl.host));
                    m.set_record("reflexive_addr", address(&ntl.reflexive));
                    m.set_record("relayed_addr", address(&ntl.relayed));
                }
                vec![m]
            }
            Message::Rejected { operation, reason } => {
                let Some(command) = answered_by(*operation)
                    .iter()
                    .copied()
                    .find(|c| conn.is_none() || s.has(conn, c))
                else {
                    return Vec::new();
                };
                if *operation == Operation::JoinRoom {
                    if let Some(c) = conn {
                        s.view(c).joining = None;
                    }
                }
                // Refusals that describe the state the client asked about:
                // a player in no room is told its room has nobody in it, and
                // one in no lobby that it has left.
                match (command, reason) {
                    (MEMBER_LIST, Reject::NotInRoom) => {
                        return self.member_list(s, conn, Vec::new())
                    }
                    (GET_ENTRY_GAME, Reject::NotInRoom) => {
                        return vec![entry_game(ok(s, conn, GET_ENTRY_GAME), &[])]
                    }
                    (LEAVE_LOBBY, Reject::NotInLobby) => return vec![ok(s, conn, LEAVE_LOBBY)],
                    _ => {}
                }
                vec![reply(s, conn, command, refusal(*operation, *reason))]
            }
            _ => Vec::new(),
        }
    }

    /// A room's members and their addresses: the answer to a join, the member
    /// list, and who has entered the match, for a client in a room it entered
    /// from the lobby.
    fn members(
        &self,
        s: &mut Shared,
        conn: Option<ConnId>,
        room: RoomId,
        peers: &[PeerRecord],
    ) -> Vec<KvMessage> {
        let with_phantoms = with_phantoms(s, peers);
        let peers = &with_phantoms[..];
        let mut out = Vec::new();
        let owner = peers.first().map(|p| p.profile);
        if let Some(c) = conn {
            if s.view(c).room != Some(room) {
                // A room a quick match made: only a request is answered, the
                // pushes stay unsent.
                if s.has(conn, MEMBER_LIST) {
                    let entries = peers
                        .iter()
                        .enumerate()
                        .map(|(i, p)| member_entry(s, p, i, i == 0))
                        .collect();
                    out.extend(self.member_list(s, conn, entries));
                }
                if s.has(conn, GET_ENTRY_GAME) {
                    out.push(entry_game(ok(s, conn, GET_ENTRY_GAME), peers));
                }
                return out;
            }
            let view = s.view(c);
            let me = view.me;
            view.slot = peers
                .iter()
                .find(|p| Some(p.profile) == me)
                .and_then(|p| p.participant_slot);
            if view.joining == Some(room) {
                view.joining = None;
                out.push(self.join_reply(s, conn, peers));
            }
        }

        let entries = peers
            .iter()
            .enumerate()
            .map(|(i, p)| member_entry(s, p, i, i == 0))
            .collect();
        out.extend(self.member_list(s, conn, entries));

        if s.has(conn, GET_ENTRY_GAME) {
            let head = ok(s, conn, GET_ENTRY_GAME);
            out.push(entry_game(head, peers));
        }
        out.push(entry_game(crate::watches::push(WATCH_ENTRY_GAME), peers));

        // The World makes the room's first occupant its owner; when that
        // changes under a client, it is told.
        if let (Some(c), Some(owner)) = (conn, owner) {
            let view = s.view(c);
            let previous = view.owner.replace(owner);
            if previous.is_some_and(|p| p != owner) {
                out.push(owner_push(self.title, s, Some(c), owner, None));
            }
        }
        out
    }

    /// The member list as this title's client merges it: the answer to a
    /// request when one is outstanding, a push otherwise.
    fn member_list(
        &self,
        s: &mut Shared,
        conn: Option<ConnId>,
        entries: Vec<KvMessage>,
    ) -> Vec<KvMessage> {
        let head = if s.has(conn, MEMBER_LIST) {
            ok(s, conn, MEMBER_LIST)
        } else {
            crate::watches::push(MEMBER_LIST)
        };
        let Some(c) = conn.filter(|_| {
            matches!(
                self.title,
                Title::Pes2014
                    | Title::Pes2017
                    | Title::Pes2018
                    | Title::Pes2019
                    | Title::Pes2020
                    | Title::Pes2021
            )
        }) else {
            return vec![list(head, "RELOAD", "pid", entries)];
        };
        let now: std::collections::HashSet<i64> =
            entries.iter().filter_map(|e| e.num("pid")).collect();
        let view = s.view(c);
        let held = !view.shown_members.is_empty();
        let mut gone: Vec<i64> = view.shown_members.difference(&now).copied().collect();
        gone.sort_unstable();
        view.shown_members = now;
        // PES 2021's `RELOAD` clears what the client holds by looking each
        // index 0..count up in a map keyed by `pid`, and throws
        // `invalid map<K, T> key` (an uncaught `std::out_of_range`, the game
        // aborts) when it is not there (READ at 0x1411c6550, OBSERVED as an
        // exit right after room creation). So `RELOAD` goes only to a client
        // holding nothing; after that the list is merged as `ADD` and `DEL`.
        if matches!(self.title, Title::Pes2020 | Title::Pes2021) && !held {
            return vec![list(head, "RELOAD", "pid", entries)];
        }
        list_for(
            Title::Pes2017,
            head,
            "pid",
            entries,
            removal_list(MEMBER_LIST, "pid", &gone),
        )
    }

    /// `CMD_JOIN_ROOM_NTL`'s answer: the room's owner, how to reach it, and the
    /// room's status. `room_stat` is CHOSEN as `WAITING`, the World's address
    /// list does not carry the room's phase.
    fn join_reply(&self, s: &mut Shared, conn: Option<ConnId>, peers: &[PeerRecord]) -> KvMessage {
        let mut m = ok(s, conn, JOIN_ROOM);
        if let Some(owner) = peers.first() {
            let ntl = owner.addresses.ntl.clone().unwrap_or_default();
            let name = s.name_of(owner.profile);
            let mut r = KvMessage::new();
            r.set_num("pid", wire_pid(owner.profile.0));
            r.set_record("pname", player_name(&name));
            // PES 2017 names the owner directly (its schema).
            r.set_text("name", &name);
            r.set_record("host_addr", address(&ntl.host));
            r.set_record("reflexive_addr", address(&ntl.reflexive));
            r.set_record("relayed_addr", address(&ntl.relayed));
            r.set_num("ntl_nat_type", ntl.nat_type);
            m.set_record("room_owner", r);
        }
        m.set_text("room_stat", "WAITING");
        m
    }
}

impl ContextHandler for Pes2021Rooms {
    fn context(&self) -> Context {
        Context::Menu
    }

    /// None of its own: this sits in a chain whose other handlers own the
    /// contexts, as [`crate::pes2021_world::Pes2021World`] does.
    fn serves(&self, _context: Context) -> bool {
        false
    }

    fn commands(&self) -> &'static [&'static str] {
        self.command_table()
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        self.command_table().contains(&command).then(|| {
            if RESULT_ONLY.contains(&command) {
                Fidelity::Complete
            } else if FULL.contains(&command) {
                Fidelity::Full
            } else {
                Fidelity::Partial
            }
        })
    }

    fn routes_to_world(&self) -> bool {
        true
    }

    /// Everything but a lobby's description goes to the World. CHOSEN: a lobby
    /// here has no description, so the client skips the panel; a deployment
    /// that wants one needs a `has_info` of `YES` and the three texts.
    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        if request.command()? != GET_LOBBYINFO {
            return None;
        }
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        reply.set_text("has_info", NO);
        Some(reply)
    }

    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        self.command_for(conn, request)
    }

    /// Creating, joining or renaming a room tells the room and not the lobby
    /// (`pes_world`), and this generation's room list is a watch the server
    /// keeps current, so the lobby is told afterwards.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        match request.command()? {
            // The owner's start, sent once every member has entered (inferred,
            // read from the PES 2017 client at 0x34a43b0 and 0x34a5032). Quick
            // match sends the same command outside a lobby room, where it only
            // needs its acknowledgement.
            "CMD_SET_GAMEMEMBER" if shared().view(conn).room.is_some() => {
                start_room_match(conn);
                Some(Command::BeginRoomMatch { conn })
            }
            // The owner's match settings (OBSERVED: PES 2017's Team Play host
            // sends it after entering its room, with the Match Time it chose).
            // The World keeps the length the room list shows and refuses
            // anyone but the owner; the menu acknowledges the request.
            "CMD_SET_GAMEENV" => {
                let mut s = shared();
                let view = s.view(conn);
                let room = view.room?;
                let owner = view.owner.is_some() && view.owner == view.me;
                if let Some(env) = request
                    .record(crate::room::GameEnv::FIELD)
                    .filter(|_| owner)
                {
                    s.room_envs.insert(room, env.clone());
                }
                requested_minutes(request).map(|minutes| Command::SetMatchTime { conn, minutes })
            }
            CREATE_ROOM | JOIN_ROOM | ROOM_OPTION => {
                let at_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0);
                // PES 2017's client checks its own pid against the room list
                // before it enters the match, so the room's own occupants are
                // told the room too (`docs/pes2017-friendly-room-entry.md`).
                // PES 2021's Friendly Match Lobby makes the same check: its
                // create-join step looks the pid up in a map keyed by room id
                // then pid (READ at 0x1410447c0 and 0x1410507c0) and raises
                // `VZLN_0002` on a miss (OBSERVED 2026-10-13 without this).
                Some(
                    if matches!(
                        self.title,
                        Title::Pes2014
                            | Title::Pes2017
                            | Title::Pes2018
                            | Title::Pes2019
                            | Title::Pes2020
                            | Title::Pes2021
                    ) {
                        Command::AnnounceRoomToAll { conn, at_ms }
                    } else {
                        Command::AnnounceRoom { conn, at_ms }
                    },
                )
            }
            _ => None,
        }
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        self.render(None, message)
    }

    fn render_world_for(&self, conn: ConnId, message: &Message) -> Vec<KvMessage> {
        self.render(Some(conn), message)
    }

    fn renders_per_connection(&self) -> bool {
        true
    }

    /// For a reply whose request this module did not see arrive: the one
    /// command each such message answers, from the recipient's parked requests.
    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        let command = match message {
            Message::LobbyList(_) => GET_LOBBYLIST,
            Message::LobbyJoined { .. } => JOIN_LOBBY,
            Message::LobbyLeft { .. } => LEAVE_LOBBY,
            Message::RoomList(_) => ROOM_LIST,
            Message::ParticipationAcknowledged { .. } => ENTRY_GAME,
            Message::GuestSet { .. } => SET_GUEST,
            Message::PeerLocation { .. } => GET_IPANDPORT,
            _ => return UNCORRELATED,
        };
        parked.get(command).unwrap_or(UNCORRELATED)
    }

    fn forget(&self, conn: ConnId) {
        let mut s = shared();
        s.views.remove(&conn);
        s.room_options.retain(|_, all| {
            all.retain(|o| o.creator_conn != conn);
            !all.is_empty()
        });
        s.room_matches.retain(|_, (_, given)| {
            given.remove(&conn);
            !given.is_empty()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str, rqid: i64) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, rqid);
        m
    }

    /// `shared()` is process-wide (see [`Shared`]'s doc comment), so this
    /// test's connection ids must not collide with the small ones
    /// (`ConnId(0)`, `ConnId(1)`, ...) other tests in this module use
    /// concurrently.
    #[test]
    fn disconnect_releases_the_view() {
        let rooms = Pes2021Rooms::for_title(Title::Pes2021);
        let conns: Vec<ConnId> = (0..5).map(|i| ConnId(92_000_000 + i)).collect();

        for &conn in &conns {
            // A routed request with an `rqid` parks it in `shared().view(conn)`,
            // the same path a real connection's requests take.
            let mut chat = request(SEND_CHAT, 1);
            chat.set_text("channel", "ROOM")
                .set_text("statement", "hi")
                .set_text("list_flg", "CHAT_SEND");
            chat.set_array("list_pid", vec![]);
            rooms.world_command(conn, &chat);
            assert!(
                shared().views.contains_key(&conn),
                "{conn:?} has no view to release"
            );
        }

        for &conn in &conns {
            rooms.forget(conn);
        }

        for &conn in &conns {
            assert!(
                !shared().views.contains_key(&conn),
                "{conn:?}'s view was never released"
            );
        }
    }

    #[test]
    fn every_command_is_routed_and_none_is_answered_directly() {
        let rooms = Pes2021Rooms::for_title(Title::Pes2021);
        for command in COMMANDS.iter().filter(|c| **c != GET_LOBBYINFO) {
            let r = request(command, 1);
            assert!(rooms.world_command(ConnId(0), &r).is_some(), "{command}");
            assert!(rooms.answer(&r).is_none(), "{command}");
        }
        assert!(rooms
            .world_command(ConnId(0), &request("CMD_LEAVE_ROOM", 1))
            .is_none());
    }

    #[test]
    fn chat_reaches_the_room_and_honours_its_lists() {
        let rooms = Pes2021Rooms::for_title(Title::Pes2021);
        let mut chat = request(SEND_CHAT, 1);
        chat.set_text("channel", "ROOM")
            .set_text("statement", "hello")
            .set_text("list_flg", "CHAT_BAN");
        chat.set_array("list_pid", vec![KvValue::Number(7)]);
        match rooms.world_command(ConnId(0), &chat) {
            Some(Command::RoomChat {
                text,
                audience: ChatAudience::Except(not),
                ..
            }) => {
                assert_eq!(text, "hello");
                assert_eq!(not, vec![ProfileId(7)]);
            }
            other => panic!("{other:?}"),
        }
        chat.set_text("list_flg", "CHAT_SEND")
            .set_array("list_pid", vec![]);
        assert!(matches!(
            rooms.world_command(ConnId(0), &chat),
            Some(Command::RoomChat {
                audience: ChatAudience::Everyone,
                ..
            })
        ));
    }

    #[test]
    fn a_guest_is_named_only_when_the_client_says_there_is_one() {
        let mut set = request(SET_GUEST, 1);
        set.set_text("has_guestplayer", "NO");
        assert_eq!(guest(&set), None);
        let mut pname = KvMessage::new();
        pname.set_text("name", "sofa");
        let mut info = KvMessage::new();
        info.set_record("pname", pname)
            .set_text("is_platform_guest", "NO");
        set.set_text("has_guestplayer", "YES")
            .set_record("guest_info", info);
        assert_eq!(guest(&set), Some("sofa".into()));
    }

    #[test]
    fn a_refused_join_carries_the_two_results_the_client_tells_apart() {
        assert_eq!(
            refusal(Operation::JoinRoom, Reject::WrongPassword),
            "ERR_PASSWDINCORRECT"
        );
        assert_eq!(
            refusal(Operation::JoinRoom, Reject::NoSuchRoom),
            "ERR_ROOMNOTFOUND"
        );
        assert_eq!(
            refusal(Operation::JoinRoom, Reject::RoomFull),
            "ERR_REFUSED"
        );
    }

    #[test]
    fn a_room_match_has_one_id_for_its_members() {
        let (a, b, outside) = (ConnId(94_000_001), ConnId(94_000_002), ConnId(94_000_003));
        enter_lobby_room(a, 141_458_799, 77);
        enter_lobby_room(b, 141_458_800, 77);
        let next = std::cell::Cell::new(40);
        let allocate = || {
            next.set(next.get() + 1);
            next.get()
        };
        assert_eq!(room_match_id(a, allocate), Some(41));
        assert_eq!(
            room_match_id(b, allocate),
            Some(41),
            "the guest is given the host's id"
        );
        assert_eq!(
            room_match_id(b, allocate),
            Some(42),
            "asking again is the room's next match"
        );
        assert_eq!(room_match_id(a, allocate), Some(42));
        assert_eq!(
            room_match_id(outside, allocate),
            None,
            "no lobby room, no room match"
        );
        let rooms = Pes2021Rooms::for_title(Title::Pes2017);
        for c in [a, b, outside] {
            rooms.forget(c);
        }
        assert!(!shared().room_matches.contains_key(&RoomId(77)));
    }

    #[test]
    fn a_new_guest_in_the_next_match_does_not_get_the_old_id() {
        let (a, b, c) = (ConnId(94_100_001), ConnId(94_100_002), ConnId(94_100_003));
        enter_lobby_room(a, 141_458_801, 78);
        enter_lobby_room(b, 141_458_802, 78);
        enter_lobby_room(c, 141_458_803, 78);
        let next = std::cell::Cell::new(50);
        let allocate = || {
            next.set(next.get() + 1);
            next.get()
        };
        assert_eq!(room_match_id(a, allocate), Some(51));
        assert_eq!(room_match_id(b, allocate), Some(51));
        // The next match starts; the guest is replaced and asks before the host.
        start_room_match(a);
        assert_eq!(room_match_id(c, allocate), Some(52));
        assert_eq!(room_match_id(a, allocate), Some(52));
        let rooms = Pes2021Rooms::for_title(Title::Pes2021);
        for conn in [a, b, c] {
            rooms.forget(conn);
        }
    }

    #[test]
    fn the_owners_match_time_reaches_the_room() {
        use pes_world::model::RoomOccupant;
        let rooms = Pes2021Rooms::for_title(Title::Pes2017);
        let (owner, guest) = (ConnId(95_000_001), ConnId(95_000_002));
        enter_lobby_room(owner, 141_458_799, 78);
        enter_lobby_room(guest, 141_458_800, 78);
        shared().view(owner).owner = Some(ProfileId(141_458_799));

        let mut set = request("CMD_SET_GAMEENV", 9);
        let mut env = KvMessage::new();
        env.set_num("gametime", 5).set_text("cpuLevel", "NORMAL");
        set.set_record("game_env", env);
        assert!(matches!(
            rooms.world_side_effect(owner, &set),
            Some(Command::SetMatchTime { minutes: 5, .. })
        ));
        let mut text = request("CMD_SET_GAMEENV", 10);
        let mut env = KvMessage::new();
        env.set_text("gametime", "15MINUTES")
            .set_text("injury", "YES");
        text.set_record("game_env", env);
        assert!(matches!(
            rooms.world_side_effect(owner, &text),
            Some(Command::SetMatchTime { minutes: 15, .. })
        ));
        assert!(
            rooms.world_side_effect(ConnId(95_000_003), &set).is_none(),
            "outside a lobby room"
        );

        let to_owner = rooms.render(Some(owner), &Message::MatchTimeSet { minutes: 5 });
        assert_eq!(to_owner.len(), 1);
        assert_eq!(
            to_owner[0]
                .record("game_env")
                .and_then(|e| e.text("injury")),
            Some("YES"),
            "the owner's own settings"
        );
        assert_eq!(to_owner[0].text("msg"), Some("CMD_WATCH_DECIDE_GAMEENV"));
        assert_eq!(
            to_owner[0]
                .record("game_env")
                .and_then(|e| e.num("gametime")),
            Some(5)
        );

        let detail = |minutes| RoomDetail {
            id: RoomId(78),
            name: "r".into(),
            locked: false,
            occupants: (0..2)
                .map(|i| RoomOccupant {
                    profile: ProfileId(141_458_799 + i),
                    is_owner: i == 0,
                    is_match_starter: false,
                    side: None,
                    spectator: false,
                    position: i as u8,
                    participant_slot: None,
                })
                .collect(),
            match_state: Default::default(),
            match_minutes: minutes,
            client_options: Vec::new(),
        };
        let decided = |out: &[KvMessage]| {
            out.iter()
                .filter(|m| m.text("msg") == Some("CMD_WATCH_DECIDE_GAMEENV"))
                .filter_map(|m| m.record("game_env").and_then(|e| e.num("gametime")))
                .collect::<Vec<_>>()
        };
        assert!(
            decided(&rooms.render(Some(guest), &Message::RoomUpdated(detail(10)))).is_empty(),
            "the default is not news"
        );
        assert_eq!(
            decided(&rooms.render(Some(guest), &Message::RoomUpdated(detail(5)))),
            vec![5]
        );
        assert!(
            decided(&rooms.render(Some(guest), &Message::RoomUpdated(detail(5)))).is_empty(),
            "told once"
        );
        assert!(
            decided(&rooms.render(Some(owner), &Message::RoomUpdated(detail(5)))).is_empty(),
            "the owner was told"
        );
        rooms.forget(owner);
        rooms.forget(guest);
    }

    #[test]
    fn pes2017_waits_for_results_until_its_players_are_back() {
        use crate::room::RoomState;
        use pes_world::model::{MatchState, RoomOccupant};
        let rooms = Pes2021Rooms::for_title(Title::Pes2017);
        let (owner, guest) = (ConnId(95_000_011), ConnId(95_000_012));
        enter_lobby_room(owner, 141_458_811, 79);
        enter_lobby_room(guest, 141_458_812, 79);
        let detail = |phase, returning: Vec<i32>, entered: bool| RoomDetail {
            id: RoomId(79),
            name: "r".into(),
            locked: false,
            occupants: (0..2)
                .map(|i| RoomOccupant {
                    profile: ProfileId(141_458_811 + i),
                    is_owner: i == 0,
                    is_match_starter: false,
                    side: None,
                    spectator: false,
                    position: i as u8,
                    participant_slot: entered.then_some(i as u8),
                })
                .collect(),
            match_state: MatchState {
                phase,
                returning: returning.into_iter().map(ProfileId).collect(),
                ..MatchState::default()
            },
            match_minutes: 10,
            client_options: Vec::new(),
        };
        let shown = |out: &[KvMessage]| {
            out.iter()
                .filter(|m| m.text("msg") == Some(WATCH_ROOMSTATE))
                .filter_map(|m| m.text("state").map(str::to_string))
                .collect::<Vec<_>>()
        };
        let setting_up = rooms.render(
            Some(guest),
            &Message::RoomUpdated(detail(MatchPhase::TeamSelect, vec![], true)),
        );
        assert_eq!(shown(&setting_up), vec![RoomState::SetEnv.as_str()]);
        let result = detail(MatchPhase::TeamSelect, vec![141_458_811, 141_458_812], true);
        let out = rooms.render(Some(guest), &Message::RoomUpdated(result));
        assert_eq!(
            shown(&out),
            vec![RoomState::ResultWait.as_str()],
            "between the result and the return"
        );
        let out = rooms.render(
            Some(guest),
            &Message::RoomUpdated(detail(MatchPhase::Idle, vec![], false)),
        );
        assert_eq!(shown(&out), vec![RoomState::Waiting.as_str()]);

        let pes2021 = Pes2021Rooms::for_title(Title::Pes2021);
        let (a, b) = (ConnId(95_000_013), ConnId(95_000_014));
        enter_lobby_room(a, 141_458_813, 80);
        enter_lobby_room(b, 141_458_814, 80);
        let mut d = detail(MatchPhase::TeamSelect, vec![141_458_813], true);
        d.id = RoomId(80);
        assert_eq!(
            shown(&pes2021.render(Some(a), &Message::RoomUpdated(d))),
            vec![RoomState::SetEnv.as_str()],
            "PES 2021 is not read"
        );
        for c in [owner, guest, a, b] {
            rooms.forget(c);
        }
    }

    #[test]
    fn a_closed_room_is_deleted_from_the_list_by_its_key() {
        let rooms = Pes2021Rooms::for_title(Title::Pes2021);
        let closed = RoomDetail {
            id: RoomId(5),
            name: "r".into(),
            locked: false,
            occupants: Vec::new(),
            match_state: Default::default(),
            match_minutes: 10,
            client_options: Vec::new(),
        };
        let out = rooms.render_world(&Message::RoomUpdated(closed));
        let push = out.last().expect("a push");
        assert_eq!(push.text("list_type"), Some("DEL"));
        assert_eq!(push.text("list_key_name"), Some("room_id"));
        assert_eq!(
            push.list("list_data").expect("entries")[0].num("room_id"),
            Some(5)
        );
    }

    #[test]
    fn pes2017_is_shown_a_new_room_as_an_add_then_as_updates() {
        use pes_world::model::RoomOccupant;
        let rooms = Pes2021Rooms::for_title(Title::Pes2017);
        let conn = ConnId(93_000_001);
        let detail = |n: usize| RoomDetail {
            id: RoomId(3),
            name: "r".into(),
            locked: false,
            occupants: (0..n)
                .map(|i| RoomOccupant {
                    profile: ProfileId(141_458_799 + i as i32),
                    is_owner: i == 0,
                    is_match_starter: false,
                    side: None,
                    spectator: false,
                    position: i as u8,
                    participant_slot: None,
                })
                .collect(),
            match_state: Default::default(),
            match_minutes: 10,
            client_options: Vec::new(),
        };
        let first = rooms.render(Some(conn), &Message::RoomUpdated(detail(1)));
        let push = first.last().expect("a push");
        assert_eq!(push.text("list_type"), Some("ADD"));
        let gamers = push.list("list_data").expect("entries")[0]
            .list("gamer")
            .expect("gamer");
        assert_eq!(gamers[0].num("pid"), Some(141_458_799));
        assert_eq!(gamers[0].text("is_room_owner"), Some("YES"));
        let again = rooms.render(Some(conn), &Message::RoomUpdated(detail(2)));
        assert_eq!(
            again.last().expect("a push").text("list_type"),
            Some("UPDATE")
        );
        let gone = rooms.render(Some(conn), &Message::RoomUpdated(detail(0)));
        assert_eq!(gone.last().expect("a push").text("list_type"), Some("DEL"));
        let back = rooms.render(Some(conn), &Message::RoomUpdated(detail(1)));
        assert_eq!(back.last().expect("a push").text("list_type"), Some("ADD"));
        rooms.forget(conn);

        let other = Pes2021Rooms::for_title(Title::Pes2021);
        let out = other.render(Some(ConnId(93_000_002)), &Message::RoomUpdated(detail(1)));
        assert_eq!(
            out.last().expect("a push").text("list_type"),
            Some("UPDATE")
        );
        other.forget(ConnId(93_000_002));
    }

    #[test]
    fn an_account_id_above_two_to_the_31_is_listed_and_looked_up_unsigned() {
        use pes_world::model::RoomOccupant;
        let high = 2_400_500_286u32;
        let rooms = Pes2021Rooms::for_title(Title::Pes2021);
        let conn = ConnId(93_000_020);
        let detail = RoomDetail {
            id: RoomId(3),
            name: "r".into(),
            locked: false,
            occupants: vec![RoomOccupant {
                profile: ProfileId(high as i32),
                is_owner: true,
                is_match_starter: false,
                side: None,
                spectator: false,
                position: 0,
                participant_slot: None,
            }],
            match_state: Default::default(),
            match_minutes: 10,
            client_options: Vec::new(),
        };
        let out = rooms.render(Some(conn), &Message::RoomUpdated(detail));
        let push = out.last().expect("a push");
        let gamers = push.list("list_data").expect("entries")[0]
            .list("gamer")
            .expect("gamer");
        assert_eq!(gamers[0].num("pid"), Some(i64::from(high)));

        let peer = PeerRecord {
            profile: ProfileId(high as i32),
            addresses: Default::default(),
            participant_slot: None,
        };
        let shared = Shared::default();
        let member = member_entry(&shared, &peer, 0, true);
        assert_eq!(member.num("pid"), Some(i64::from(high)));
        assert_eq!(member.num("room_player_id"), Some(i64::from(high)));

        let mut r = request(GET_IPANDPORT, 9);
        r.set_num("pid", i64::from(high));
        assert!(matches!(
            rooms.world_command(conn, &r),
            Some(Command::LookupPeer { profile, .. }) if profile == ProfileId(high as i32)
        ));
        rooms.forget(conn);
    }

    #[test]
    fn a_listed_room_carries_the_data_pack_version_of_its_wire_title() {
        use pes_world::model::RoomOccupant;
        let detail = RoomDetail {
            id: RoomId(1),
            name: "r".into(),
            locked: false,
            occupants: vec![RoomOccupant {
                profile: ProfileId(141_458_799),
                is_owner: true,
                is_match_starter: false,
                side: None,
                spectator: false,
                position: 0,
                participant_slot: None,
            }],
            match_state: Default::default(),
            match_minutes: 10,
            client_options: Vec::new(),
        };
        let dlcontent = |rooms: Pes2021Rooms| {
            let out = rooms.render(
                Some(ConnId(93_000_005)),
                &Message::RoomList(vec![detail.clone()]),
            );
            out.last()
                .expect("a reply")
                .list("list_data")
                .expect("entries")[0]
                .text("dlcontent")
                .map(str::to_string)
        };
        let chain = |wire: Title| Pes2021Rooms::for_title(wire.chain_title()).for_wire(wire);
        assert_eq!(dlcontent(chain(Title::Pes2016)).as_deref(), Some("0.00"));
        assert_eq!(dlcontent(chain(Title::Pes2015)).as_deref(), Some("1.00"));
        assert_eq!(dlcontent(chain(Title::Pes2017)), None);
    }

    #[test]
    fn pes2017_lists_a_room_with_a_time_limit_the_client_does_not_filter_out() {
        use pes_world::model::RoomOccupant;
        let detail = RoomDetail {
            id: RoomId(1),
            name: "r".into(),
            locked: false,
            occupants: vec![RoomOccupant {
                profile: ProfileId(141_458_799),
                is_owner: true,
                is_match_starter: false,
                side: None,
                spectator: false,
                position: 0,
                participant_slot: None,
            }],
            match_state: Default::default(),
            match_minutes: 10,
            client_options: Vec::new(),
        };
        let limit = |title| {
            let rooms = Pes2021Rooms::for_title(title);
            let out = rooms.render(
                Some(ConnId(93_000_004)),
                &Message::RoomList(vec![detail.clone()]),
            );
            let entries = out
                .last()
                .expect("a list")
                .list("list_data")
                .expect("entries");
            let text = entries[0]
                .record("gameenv")
                .and_then(|g| g.text("limitTime"))
                .map(str::to_owned);
            rooms.forget(ConnId(93_000_004));
            text
        };
        // Index 0 of the client's table is NOSET, which its room list skips.
        assert_eq!(limit(Title::Pes2017).as_deref(), Some("MIDDLE"));
        assert_eq!(limit(Title::Pes2021).as_deref(), Some("NOSET"));
    }

    /// No lobby has a description, and `has_info` is what the client checks.
    #[test]
    fn a_lobby_has_no_description() {
        let rooms = Pes2021Rooms::for_title(Title::Pes2021);
        let r = request(GET_LOBBYINFO, 4);
        assert!(rooms.world_command(ConnId(0), &r).is_none());
        let reply = rooms.answer(&r).expect("answered");
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
        assert_eq!(reply.text("has_info"), Some(NO));
    }

    /// The addresses a player reported, to the client that asked for them, and
    /// nothing to anyone who did not ask.
    #[test]
    fn a_peer_lookup_answers_with_its_reported_addresses() {
        let rooms = Pes2021Rooms::for_title(Title::Pes2021);
        let conn = ConnId(93_000_010);
        let mut r = request(GET_IPANDPORT, 9);
        r.set_num("pid", 77);
        assert!(matches!(
            rooms.world_command(conn, &r),
            Some(Command::LookupPeer {
                profile: ProfileId(77),
                ..
            })
        ));
        let ntl = pes_world::model::NtlAddresses {
            nat_type: 2,
            host: "AgAU6sCoAJUAAAAAAAAAAA==".into(),
            reflexive: String::new(),
            relayed: String::new(),
        };
        let peer = PeerRecord {
            profile: ProfileId(77),
            addresses: pes_world::model::PeerAddresses {
                ntl: Some(ntl),
                ..Default::default()
            },
            participant_slot: None,
        };
        let found = Message::PeerLocation { peer: Some(peer) };
        assert!(
            rooms.render(Some(ConnId(93_000_011)), &found).is_empty(),
            "nobody else asked"
        );
        let out = rooms.render(Some(conn), &found);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].num(ANSWERS), Some(9));
        assert_eq!(out[0].num("pid"), Some(77));
        assert_eq!(out[0].num("ntl_nat_type"), Some(2));
        assert_eq!(
            out[0]
                .record("host_addr")
                .and_then(|a| a.num("address_family")),
            Some(1)
        );
        rooms.forget(conn);
        rooms.forget(ConnId(93_000_011));
    }

    #[test]
    fn pes2017_and_pes2021_announce_a_created_room_to_its_own_creator() {
        let request = |command| request(command, 1);
        let world_side = |title| {
            Pes2021Rooms::for_title(title)
                .world_side_effect(ConnId(93_000_003), &request(CREATE_ROOM))
        };
        assert!(matches!(
            world_side(Title::Pes2017),
            Some(Command::AnnounceRoomToAll { .. })
        ));
        assert!(matches!(
            world_side(Title::Pes2021),
            Some(Command::AnnounceRoomToAll { .. })
        ));
    }
}
