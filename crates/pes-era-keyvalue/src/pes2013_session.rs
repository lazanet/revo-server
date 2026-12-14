//! PES 2013's session rooms: a community's waiting room for a match, opened
//! from the network menus, whose match is then kept as a room of the lobby's.
//!
//! The World keeps them (`pes_world::world::session_rooms`, which also says
//! what is chosen there); this module reads the requests and writes the
//! replies and pushes. Every field below is OBSERVED in the client's own
//! builders and readers (`pes13-online.bin`; `docs/pes2013-live-commands.md`,
//! "Session rooms, read 2026-10-02"), none checked against traffic: no server
//! of this generation survives, and no client has been driven through it yet.
//!
//! # Requests
//!
//! - `CMD_JOIN_SESSION` (`0x557e00`, from `0x538e60`): `session_kind`
//!   (`FREE_MATCH_1VS1`, `TEAM_RANK_MATCH`, `TEAM_FREE_MATCH`),
//!   `session_category` (`COMMU_SESSION`, `FRIEND_SESSION`), `commu_id`
//!   (number, 0 for friends). The kind is the network state's `+0x1b4`
//!   (setter `0x534f60`, getter `0x534f40`): 0 or 1 sends `FREE_MATCH_1VS1`,
//!   2 `TEAM_RANK_MATCH`, 3 `TEAM_FREE_MATCH`. The overlay's three entries
//!   set it (`0xb5300f`, from the selection `[0x18c6c6c]`): "Join a 1 VS 1
//!   Session" 0 (1 from a friends' slot), "Join an Inter Community Match
//!   Session" 2, "Join a Multi-player Free Match" 3. The labels' order is
//!   the text table's, INFERRED to be the entries' order; the kind's own
//!   names ("Community Match", "Friendly Match", "Inter Community Match",
//!   "Multi-player Free Match" Session) follow the same 0..3 order there.
//!   A multi-player free match is free two against two, three against three
//!   and so on: up to eight members (`0x55b630`), each choosing a side.
//! - `CMD_REQWATCHL_ROOMPLAYERLIST_SESSION` (`0x558460`): `room_id`. A watch:
//!   every later member list answers it.
//! - `CMD_START_SESSION` (`0x558130`, only the owner's client sends it, and
//!   only with two members or more): no fields.
//! - `CMD_READY_START_SESSION` (`0x5582b0`): the sender's `pid`.
//! - `CMD_ENTRY_GAME` (`0x558170`), when the side the member list gives a
//!   member is not the one its client works out: `entry` (`TRUE`/`FALSE`)
//!   and `side` (`HOME`/`AWAY`). Its reply is `result` alone (`0x5571f0`);
//!   the World answers it as the room path's, and this module keeps the side.
//! - `CMD_ENTRY_GAME` again, from the session scene's Start Match once
//!   everyone was ready (`0x61bc50`, the session's game object): `entry` and
//!   the member's `side`. Its reply is read for `result` alone (`0x61ba60`,
//!   anything but `NOERR` is an error). The World counts it as the match's
//!   entry and, once every member has entered, sets the match up.
//! - `CMD_SET_GAMESIDE` (`0x61bd20`), from the session screen of a
//!   multi-player free match (`TEAM_FREE_MATCH`) when the member moves to
//!   the other side: `room_id` (the session's) and `side`, the side the
//!   member's own record does not show (`0x5d6820`, message `0x5000060`, the
//!   panel only the scene's kind 3 has). Its reply is `result` alone
//!   (`0x61be40` -> `0x61ba60`); the catalog answers it, as for a lobby
//!   room. The screen shows the side it reads back from its own record in
//!   the member list, so the World keeps the side and pushes the list to
//!   every member, as for `CMD_ENTRY_GAME`.
//! - `CMD_LEAVE_ROOM` (`0x5580f0`), no fields, on any failure; the World
//!   leaves the session room on it, and the bridge's reply answers it.
//! - `CMD_SEND_NOTICE` (`0x559d30`, called from `0x538786`, state 7 of
//!   `0x5382f0`), in a 1 VS 1 community session only, to the other member:
//!   `pid_list_num` 1, `pid_list` written raw as `[<pid>]`, and `data`
//!   `YES` or `NO`, whether the community is in the sender's own joined
//!   list. The World relays it to the members it names as
//!   `CMD_WATCH_NOTICE` with the same `data` (`0x557630` needs `result`
//!   `NOERR` and compares `data` with `YES`; a `NO` turns the session's
//!   community match into a friendly one). Its reply (`0x5572b0`) is read
//!   for `result` alone: `NOERR` (`0x589640`), and anything else shows the
//!   session's error (`0x556ba0`) and leaves the session. The catalog's
//!   acknowledgement is that reply.
//!
//! # Replies and pushes
//!
//! - `CMD_JOIN_SESSION` (`0x556a20`): `result`, then `room_id` and
//!   `owner_pid`, both u32 and both required.
//! - `CMD_REQWATCHL_ROOMPLAYERLIST_SESSION` (`0x55a920`): `roomplayer_list_num`
//!   and `roomplayer_list`, each element through a table codec with every
//!   field required: `pid` (u32), `name`, `room_player_id` (u32),
//!   `host_addr`, `reflexive_addr`, `relayed_addr` (each re-read by
//!   `0x54f700` as `{address_family, sa_data}`), `ntl_nat_type` (u32),
//!   `room_player_id` again, `nickname_id` (u32), `contribution_prize`,
//!   `team_match_nice_num` (u32), `evaluation_average` (u32), `stats`,
//!   `game_entry_no` (int32), `is_team_data_load` (compared with `YES`) and
//!   `side` (compared with `HOME`). A list longer than the kind's capacity
//!   fails.
//!   The reply goes through the client's generic list-watch handler first
//!   (`0x12fd870`, the request names `list_name`, `listnum_name`,
//!   `listid_name="pid"` and `list_max=8`): it needs `result` `NOERR` and a
//!   `list_type`, or it posts `ServerResultErr` and the reader never sees the
//!   list (observed live: an empty Participants panel). It keeps the entries
//!   by `pid`, adds or replaces them unless `list_type` is `DEL`, which removes
//!   the ones named, and hands the reader the whole kept list. So every list
//!   is sent `ADD`, and a member who left is first sent `DEL` by pid.
//! - `CMD_WATCH_ROOMSTATE_SESSION` (`0x557390`): `result`, `event`
//!   (`OwnerChanged`, `AppointOwner`, `Kicked`, `StateChanged`), then
//!   `owner_pid` for `OwnerChanged` or `state` for `StateChanged`
//!   (`SESSION_MENU_WAITING`, `ROOM_MENU_WAITING`, `SETENV`, `GAME`, ...).
//!   `StateChanged` `SETENV` is what takes the session scene to the match:
//!   the network state machine stores the state (`0x536940`, `+0x1c8`), the
//!   scene reads it (`0x535000`) and on `SETENV` starts the match
//!   (`0x5d6130`). It is pushed once every member has entered. Nothing in
//!   the client resets the stored state (`0x536a91` is its only writer), so
//!   a member coming back from the match, which sends `CMD_LEAVE_GAME`
//!   (`0x61c340`, from `0x5d6280` when the launcher ends) and returns to the
//!   screen, would find `SETENV` still there and start the match again
//!   alone. Each member is therefore pushed `StateChanged`
//!   `ROOM_MENU_WAITING` on its `CMD_LEAVE_GAME`.
//! - `CMD_START_SESSION`, `CMD_READY_START_SESSION`: `result` alone.
//! - `CMD_WATCH_START_SESSION` (`0x557310`) and
//!   `CMD_WATCH_READY_START_SESSION` (`0x5575b0`): `result` alone, `NOERR`.
//!
//! CHOSEN: `room_player_id` is the player id, as the room path's `room_pid`;
//! `nickname_id` 0, as in the other member lists; `contribution_prize`
//! `NO_LEVEL`, as in the community member list; `stats` one record of zero
//! wins, draws and losses, the shape the community statistics use;
//! `game_entry_no` -1, a member who has not entered a match; and
//! `is_team_data_load` `NO`. INFERRED, the record offset not tied to the
//! field name: a value other than -1 in the member's own record at `+0x78`,
//! where `game_entry_no` would sit, starts a 30 second timer after which the
//! scene enters by itself (`0x61ca30`), so -1 leaves Start Match to the
//! player. `StateChanged` is pushed as `SETENV` and `ROOM_MENU_WAITING` only;
//! whether Konami's server also pushed `ROOM_MENU_WAITING` after everyone was
//! ready or `GAME` once the match began is not known, and the client treats
//! an unset state as `ROOM_MENU_WAITING` (`0x61ca30`). Session chat (`CMD_SEND_TEXTCHAT` with `channel=ROOM`
//! from a member in no room) is a SEAM: the World's room chat needs a room,
//! so it is refused as it was.

use pes_proto::KvMessage;
use pes_runtime::parked::{Correlation, Parked, UNCORRELATED};
use pes_world::command::Message;
use pes_world::model::Side;
use pes_world::session_room::{
    SessionKey, SessionKind, SessionMember, SessionRefusal, SessionRequest, SessionRoomUpdate,
};
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::player_settings::PlayerSettings;
use crate::service::{ContextHandler, Fidelity};

pub const JOIN: &str = "CMD_JOIN_SESSION";
pub const MEMBERS: &str = "CMD_REQWATCHL_ROOMPLAYERLIST_SESSION";
pub const START: &str = "CMD_START_SESSION";
pub const READY: &str = "CMD_READY_START_SESSION";
pub const WATCH_ROOMSTATE: &str = "CMD_WATCH_ROOMSTATE_SESSION";
pub const WATCH_START: &str = "CMD_WATCH_START_SESSION";
pub const WATCH_READY: &str = "CMD_WATCH_READY_START_SESSION";
const ENTRY_GAME: &str = "CMD_ENTRY_GAME";
const SET_GAMESIDE: &str = "CMD_SET_GAMESIDE";
const LEAVE_ROOM: &str = "CMD_LEAVE_ROOM";

/// The requests this module routes. `CMD_ENTRY_GAME` and `CMD_LEAVE_ROOM` are
/// the room path's names and stay the bridge's.
pub const COMMANDS: &[&str] = &[JOIN, MEMBERS, START, READY];

#[derive(Debug, Clone, Default)]
pub struct Pes2013Session {
    enabled: bool,
    store: PlayerSettings,
}

impl Pes2013Session {
    /// For PES 2013 behind a World, reading votes and evaluations from
    /// `store` for the member list.
    pub fn enabled(store: PlayerSettings) -> Self {
        Self {
            enabled: true,
            store,
        }
    }

    pub fn disabled() -> Self {
        Self::default()
    }
}

/// What a `CMD_JOIN_SESSION` asks for. An unknown kind is a one against one
/// match, as the client's own builder falls back to it.
pub fn key(request: &KvMessage) -> SessionKey {
    let kind = match request.text("session_kind") {
        Some("TEAM_RANK_MATCH") => SessionKind::TeamRankMatch,
        Some("TEAM_FREE_MATCH") => SessionKind::TeamFreeMatch,
        _ => SessionKind::FreeMatch1v1,
    };
    let friends = request.text("session_category") == Some("FRIEND_SESSION");
    let community = request
        .num("commu_id")
        .or_else(|| request.text("commu_id")?.trim().parse().ok())
        .unwrap_or(0);
    SessionKey {
        kind,
        friends,
        community: if friends { 0 } else { community },
    }
}

fn named(command: &str, result: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, result);
    m
}

fn pid(p: pes_world::ids::ProfileId) -> i64 {
    i64::from(p.0 as u32)
}

impl Pes2013Session {
    fn member(&self, m: &SessionMember) -> KvMessage {
        let ntl = m.addresses.ntl.clone().unwrap_or_default();
        let me = pid(m.profile.id);
        let mut stats = KvMessage::new();
        stats.set_num("win_count", 0);
        stats.set_num("draw_count", 0);
        stats.set_num("lose_count", 0);
        let mut e = KvMessage::new();
        e.set_num("pid", me);
        e.set_text("name", m.profile.name.as_str());
        e.set_num("room_player_id", me);
        e.set_record("host_addr", crate::pes2013_teamrank::address(&ntl.host));
        e.set_record(
            "reflexive_addr",
            crate::pes2013_teamrank::address(&ntl.reflexive),
        );
        e.set_record(
            "relayed_addr",
            crate::pes2013_teamrank::address(&ntl.relayed),
        );
        e.set_num("ntl_nat_type", ntl.nat_type);
        e.set_num("nickname_id", 0);
        e.set_text("contribution_prize", "NO_LEVEL");
        e.set_num(
            "team_match_nice_num",
            crate::pes2013_teamrank::team_nices(&self.store, me),
        );
        e.set_num(
            "evaluation_average",
            crate::pes2013_teamrank::evaluation_average(&self.store, me).unwrap_or(0),
        );
        e.set_list("stats", vec![stats]);
        e.set_num("game_entry_no", -1);
        e.set_text("is_team_data_load", "NO");
        e.set_text("side", if m.side == Side::Home { "HOME" } else { "AWAY" });
        e
    }

    /// `CMD_REQWATCHL_ROOMPLAYERLIST_SESSION` with the members.
    pub fn members(&self, members: &[SessionMember]) -> KvMessage {
        let mut m = named(MEMBERS, ResultCode::NoErr.as_str());
        m.set_num("roomplayer_list_num", members.len() as i64);
        m.set_list(
            "roomplayer_list",
            members.iter().map(|x| self.member(x)).collect(),
        );
        m.set_text("list_type", "ADD");
        m
    }

    /// The same watch removing members who left, by `pid`, the list's id.
    fn departed(&self, left: &[pes_world::ids::ProfileId]) -> KvMessage {
        let mut m = named(MEMBERS, ResultCode::NoErr.as_str());
        m.set_num("roomplayer_list_num", left.len() as i64);
        m.set_list(
            "roomplayer_list",
            left.iter()
                .map(|p| {
                    let mut e = KvMessage::new();
                    e.set_num("pid", pid(*p));
                    e
                })
                .collect(),
        );
        m.set_text("list_type", "DEL");
        m
    }
}

/// The client's name for a refusal, from its table for the command
/// (`command-errors.txt`). The mapping is CHOSEN.
fn refusal(request: SessionRequest, reason: SessionRefusal) -> KvMessage {
    let (command, code) = match (request, reason) {
        (SessionRequest::Join, SessionRefusal::AlreadyInRoom) => (JOIN, "ERR_ALREADYINROOM"),
        (SessionRequest::Join, SessionRefusal::Unavailable) => (JOIN, "ERR_DATABASE"),
        (SessionRequest::Join, _) => (JOIN, "ERR_ROOMNOTFOUND"),
        (SessionRequest::Start, SessionRefusal::TooFewMembers) => (START, "ERR_PLAYERISNOTENOUGH"),
        (SessionRequest::Start, _) => (START, "ERR_DATABASE"),
        (SessionRequest::Ready, _) => (READY, "ERR_DATABASE"),
        (SessionRequest::Members, _) => (MEMBERS, "ERR_DATABASE"),
    };
    named(command, code)
}

/// Which request a session message answers, if it answers one rather than
/// being a push nobody asked for.
fn answers(update: &SessionRoomUpdate) -> &'static str {
    match update {
        SessionRoomUpdate::Joined { .. } => JOIN,
        SessionRoomUpdate::Members { .. } => MEMBERS,
        SessionRoomUpdate::OwnerChanged { .. } => WATCH_ROOMSTATE,
        SessionRoomUpdate::StartAccepted => START,
        SessionRoomUpdate::Started => WATCH_START,
        SessionRoomUpdate::ReadyAccepted => READY,
        SessionRoomUpdate::AllReady => WATCH_READY,
        SessionRoomUpdate::MatchSetup => WATCH_ROOMSTATE,
        SessionRoomUpdate::MatchOver => WATCH_ROOMSTATE,
        SessionRoomUpdate::Left => LEAVE_ROOM,
        SessionRoomUpdate::Refused { request, .. } => match request {
            SessionRequest::Join => JOIN,
            SessionRequest::Members => MEMBERS,
            SessionRequest::Start => START,
            SessionRequest::Ready => READY,
        },
    }
}

impl ContextHandler for Pes2013Session {
    fn context(&self) -> Context {
        Context::Lobby
    }

    fn commands(&self) -> &'static [&'static str] {
        if self.enabled {
            COMMANDS
        } else {
            &[]
        }
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        self.commands().contains(&command).then_some(Fidelity::Full)
    }

    fn routes_to_world(&self) -> bool {
        self.enabled
    }

    fn answer(&self, _request: &KvMessage) -> Option<KvMessage> {
        None
    }

    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.enabled {
            return None;
        }
        Some(match request.command()? {
            JOIN => Command::JoinSessionRoom {
                conn,
                key: key(request),
            },
            MEMBERS => Command::ListSessionMembers { conn },
            START => Command::StartSessionRoom { conn },
            READY => Command::ReadySessionRoom { conn },
            _ => return None,
        })
    }

    /// The side a member's `CMD_ENTRY_GAME` or `CMD_SET_GAMESIDE` names. The
    /// World ignores it for a player in no session room, so a room's entry
    /// and side are unaffected, and the catalog still answers both.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.enabled || !matches!(request.command()?, ENTRY_GAME | SET_GAMESIDE) {
            return None;
        }
        let side = match request.text("side")? {
            "HOME" => Side::Home,
            "AWAY" => Side::Away,
            _ => return None,
        };
        Some(Command::ChooseSessionSide { conn, side })
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        if !self.enabled {
            return Vec::new();
        }
        let Message::SessionRoom(update) = message else {
            return Vec::new();
        };
        let ok = ResultCode::NoErr.as_str();
        vec![match update {
            SessionRoomUpdate::Joined { room, owner } => {
                let mut m = named(JOIN, ok);
                m.set_num("room_id", i64::from(room.0 as u32));
                m.set_num("owner_pid", pid(*owner));
                m
            }
            SessionRoomUpdate::Members { members, left, .. } if !left.is_empty() => {
                return vec![self.departed(left), self.members(members)];
            }
            SessionRoomUpdate::Members { members, .. } => self.members(members),
            SessionRoomUpdate::OwnerChanged { owner } => {
                let mut m = named(WATCH_ROOMSTATE, ok);
                m.set_text("event", "OwnerChanged");
                m.set_num("owner_pid", pid(*owner));
                m
            }
            SessionRoomUpdate::MatchSetup => {
                let mut m = named(WATCH_ROOMSTATE, ok);
                m.set_text("event", "StateChanged");
                m.set_text("state", "SETENV");
                m
            }
            SessionRoomUpdate::MatchOver => {
                let mut m = named(WATCH_ROOMSTATE, ok);
                m.set_text("event", "StateChanged");
                m.set_text("state", "ROOM_MENU_WAITING");
                m
            }
            SessionRoomUpdate::Refused { request, reason } => refusal(*request, *reason),
            other => named(answers(other), ok),
        }]
    }

    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        if !self.enabled {
            return UNCORRELATED;
        }
        let Message::SessionRoom(update) = message else {
            return UNCORRELATED;
        };
        parked.get(answers(update)).unwrap_or(UNCORRELATED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_one_the_client_has() {
        let kinds = include_str!("../../../corpus/pes2013/reference/command-kinds.txt");
        for command in COMMANDS
            .iter()
            .chain([&WATCH_ROOMSTATE, &WATCH_START, &WATCH_READY])
        {
            assert!(kinds.lines().any(|l| l.trim() == *command), "{command}");
        }
    }

    #[test]
    fn a_join_reads_kind_category_and_community() {
        let mut m = KvMessage::new();
        m.set_text("session_kind", "TEAM_RANK_MATCH")
            .set_text("session_category", "COMMU_SESSION")
            .set_num("commu_id", 7);
        assert_eq!(
            key(&m),
            SessionKey {
                kind: SessionKind::TeamRankMatch,
                friends: false,
                community: 7
            }
        );
        let mut f = KvMessage::new();
        f.set_text("session_kind", "FREE_MATCH_1VS1")
            .set_text("session_category", "FRIEND_SESSION")
            .set_num("commu_id", 0);
        assert_eq!(
            key(&f),
            SessionKey {
                kind: SessionKind::FreeMatch1v1,
                friends: true,
                community: 0
            }
        );
    }
}
