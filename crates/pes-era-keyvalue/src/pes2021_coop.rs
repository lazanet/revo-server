//! PES 2021's co-op, two or three players a side, through the World.
//!
//! Every shape and rule here is read from `PES2021.exe` and written up in
//! `docs/pes2021-coop.md`; the reply decoders are listed key by key in
//! `coop-decoders.txt`. OBSERVED there
//! means read from the client's code. Nothing here has been seen on a wire:
//! no capture of co-op exists. PES 2017 has no co-op (its own command
//! schema), so this answers nothing for it.
//!
//! # Searching
//!
//! A player alone searches through group matching first
//! (`CMD_START_COOP_GROUP_MATCHING`), and is told its group by
//! `CMD_WATCH_COOP_GROUP_MATCHING`. A player with a guest on a second pad
//! skips that step. Either way the group's players then run a notice barrier
//! (`CMD_SEND_NOTICE`, answered by `CMD_WATCH_NOTICE`), and its leader alone
//! sends `CMD_START_COOP_MATCHING`, listing every entry of the group, guests
//! included. The pairing is `CMD_WATCH_COOP_MATCHING` with `matching_state`
//! `FINISH`, pushed to every player of both groups. What follows is the quick
//! match's session, answered by [`crate::pes2021_world`]: the World seats the
//! players of a pairing the way it seats a quick match's two.
//!
//! Every request of a search is acknowledged by the catalog or the schema
//! behind this handler; what this adds is the World's side effect and the
//! pushes that follow from it.
//!
//! # Co-op rooms
//!
//! A room is created or joined, and its client then asks for the member list
//! (`CMD_REQWATCHL_COOP_ROOM_MEMBER`), the options, and the owner's clan
//! (answered by [`crate::pes2021_clan`]). The requests whose reply carries
//! something go to the World and are answered from it; the rest are
//! acknowledged here, and their side effect goes to the World. The member
//! list is always sent whole: the client clears its list and rebuilds it from
//! every message, reading neither `list_type` nor `list_key_name` (OBSERVED,
//! `0x141144130`). When every member is ready, the owner sends the chosen
//! players to matching (`CMD_SET_COOP_ROOM_TO_MATCHING`), each member is told
//! the places that went (`CMD_WATCH_COOP_ROOM_TO_MATCHING_MEMBER`), and those
//! players search as one group, led by the owner.

use pes_proto::kv::KvValue;
use pes_proto::{KvMessage, Title};
use pes_runtime::parked::{Correlation, Parked, UNCORRELATED};
use pes_world::command::{Message, Reject};
use pes_world::coop::{
    ComOpponent, CoopCommand, CoopEntry, CoopGroupView, CoopLevelLine, CoopLevelStatus, CoopMember,
    CoopMessage, CoopRequest, CoopRoomEntry, CoopRoomId, CoopRoomView, GuestKind, RoomSettings,
    SettingValue, COM_LEVEL_MAX,
};
use pes_world::ids::wire_pid;
use pes_world::ids::{ProfileId, RoomId};
use pes_world::model::{Name, Side};
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::pairing::{player_name, MatchMember};
use crate::service::{ContextHandler, Fidelity};

pub const GET_COOP_MAINMENU_INFO: &str = "CMD_GET_COOP_MAINMENU_INFO";
pub const SEND_NOTICE: &str = "CMD_SEND_NOTICE";
pub const WATCH_NOTICE: &str = "CMD_WATCH_NOTICE";
pub const START_COOP_GROUP_MATCHING: &str = "CMD_START_COOP_GROUP_MATCHING";
pub const CANCEL_COOP_GROUP_MATCHING: &str = "CMD_CANCEL_COOP_GROUP_MATCHING";
pub const WATCH_COOP_GROUP_MATCHING: &str = "CMD_WATCH_COOP_GROUP_MATCHING";
pub const START_COOP_MATCHING: &str = "CMD_START_COOP_MATCHING";
pub const CANCEL_COOP_MATCHING: &str = "CMD_CANCEL_COOP_MATCHING";
pub const WATCH_COOP_MATCHING: &str = "CMD_WATCH_COOP_MATCHING";
pub const START_COOP_VSCOM_OPPONENT: &str = "CMD_START_COOP_VSCOM_OPPONENT";
pub const WATCH_COOP_VSCOM_OPPONENT: &str = "CMD_WATCH_COOP_VSCOM_OPPONENT";

pub const CREATEJOIN_COOP_ROOM: &str = "CMD_CREATEJOIN_COOP_ROOM";
pub const JOIN_COOP_ROOM: &str = "CMD_JOIN_COOP_ROOM";
pub const LEAVE_COOP_ROOM: &str = "CMD_LEAVE_COOP_ROOM";
pub const RETURN_COOP_ROOM: &str = "CMD_RETURN_COOP_ROOM";
pub const REQWATCHL_COOP_ROOM_MEMBER: &str = "CMD_REQWATCHL_COOP_ROOM_MEMBER";
pub const GET_COOP_ROOM_MEMBER: &str = "CMD_GET_COOP_ROOM_MEMBER";
pub const GET_COOP_ROOM_OPTION: &str = "CMD_GET_COOP_ROOM_OPTION";
pub const WATCH_COOP_ROOM_OPTION: &str = "CMD_WATCH_COOP_ROOM_OPTION";
pub const GET_COOP_ROOMLIST: &str = "CMD_GET_COOP_ROOMLIST";
pub const SET_COOP_ROOM_OPTION: &str = "CMD_SET_COOP_ROOM_OPTION";
pub const SET_COOP_MATCH_READY: &str = "CMD_SET_COOP_MATCH_READY";
pub const SET_COOP_ROOM_GUEST: &str = "CMD_SET_COOP_ROOM_GUEST";
pub const SET_COOP_ROOM_TO_MATCHING: &str = "CMD_SET_COOP_ROOM_TO_MATCHING";
pub const WATCH_COOP_ROOM_TO_MATCHING_MEMBER: &str = "CMD_WATCH_COOP_ROOM_TO_MATCHING_MEMBER";
pub const WATCH_BREAKUP_COOP_ROOM: &str = "CMD_WATCH_BREAKUP_COOP_ROOM";
pub const GET_COOP_LEVEL_RESULT: &str = "CMD_GET_COOP_LEVEL_RESULT";

/// Room commands whose reply reads `result` alone (their decoders,
/// `coop-decoders.txt`): acknowledged here, and their side effect sent to the
/// World. A refusal the World makes of one is therefore never seen; the pushes
/// that follow are what show the change.
const ACKNOWLEDGED: &[&str] = &[
    LEAVE_COOP_ROOM,
    RETURN_COOP_ROOM,
    SET_COOP_ROOM_OPTION,
    SET_COOP_MATCH_READY,
    SET_COOP_ROOM_GUEST,
    SET_COOP_ROOM_TO_MATCHING,
];

/// Every command this handler claims: the main menu, answered here; the
/// acknowledged room commands above; and the room commands answered from the
/// World (the last six). The search commands are not claimed, since their
/// acknowledgement comes from behind.
const CLAIMED: &[&str] = &[
    GET_COOP_MAINMENU_INFO,
    LEAVE_COOP_ROOM,
    RETURN_COOP_ROOM,
    SET_COOP_ROOM_OPTION,
    SET_COOP_MATCH_READY,
    SET_COOP_ROOM_GUEST,
    SET_COOP_ROOM_TO_MATCHING,
    CREATEJOIN_COOP_ROOM,
    JOIN_COOP_ROOM,
    REQWATCHL_COOP_ROOM_MEMBER,
    GET_COOP_ROOM_MEMBER,
    GET_COOP_ROOM_OPTION,
    GET_COOP_ROOMLIST,
    GET_COOP_LEVEL_RESULT,
];

/// The client's yes/no values, tested `== "YES"` (getter `0x141b9fbd0`).
const YES: &str = "YES";
const NO: &str = "NO";

fn yes_no(b: bool) -> &'static str {
    if b {
        YES
    } else {
        NO
    }
}

/// `use_team_id` for no team chosen (OBSERVED: the request builder
/// `0x1411139c0` writes it, and the pairing's handler `0x141114960` sets a
/// side's team only for any other value).
const NO_TEAM: i64 = 0x3ffff;

/// Teams the server deals when a side names none (CHOSEN): Manchester United,
/// Arsenal, FC Barcelona, PSG, Juventus and FC Bayern München, by their ids in
/// the game's own `Team.bin` (READ from a retail install, live-update pack
/// `dt80_700E_x64.cpk`). In Casual Match both sides arrive with `0x3ffff`
/// (OBSERVED: `my_team_id` and `vs_team_id` of `CMD_START_COOP_VSCOM_OPPONENT`,
/// `use_team_id` of `CMD_START_COOP_MATCHING`), and no team-select step
/// follows: the clients go straight to `CMD_SET_GAMETEAM`, sending back
/// whatever the push named (OBSERVED, `home_team_id`/`away_team_id` both
/// 262143 when the push named none). The client never fills a side in itself:
/// team setup (`0x14107e240`) skips the COM side while its id equals the empty
/// sentinel, and the pre-match screen then shows no crest and placeholder
/// players. That `base_team_id` is the `Team.bin` id is INFERRED from the
/// loaders shifting it straight into the team word's upper 18 bits
/// (`0x1410e4af0`, `0x1410e4150`). Which teams Konami's server dealt is not
/// known; these are clubs every PES 2021 install carries.
const DEALT_TEAMS: [u32; 6] = [100, 101, 108, 114, 120, 127];

/// Both sides' teams for one match: a side keeps the team it named, and a side
/// that named none is dealt one from [`DEALT_TEAMS`], picked by the room so
/// that every recipient of the match's pushes is told the same pair, and never
/// the other side's team.
fn deal_teams(room: RoomId, named: [Option<u32>; 2]) -> [u32; 2] {
    let start = room.0.unsigned_abs() as usize;
    let mut dealt = [0u32; 2];
    let mut next = start;
    for side in 0..2 {
        dealt[side] = match named[side] {
            Some(team) => team,
            None => loop {
                let team = DEALT_TEAMS[next % DEALT_TEAMS.len()];
                next += 1;
                if named.iter().flatten().all(|t| *t != team) && (side == 0 || dealt[0] != team) {
                    break team;
                }
            },
        };
    }
    dealt
}

fn coop_players() -> &'static std::sync::Mutex<std::collections::HashSet<i64>> {
    static SET: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<i64>>> =
        std::sync::OnceLock::new();
    SET.get_or_init(Default::default)
}

pub(crate) fn enter_coop(pid: i64) {
    if let Ok(mut set) = coop_players().lock() {
        set.insert(pid);
    }
}

/// The player is no longer in a co-op group or room.
pub fn leave_coop(pid: i64) {
    if let Ok(mut set) = coop_players().lock() {
        set.remove(&pid);
    }
}

/// Whether the player is in a co-op group or room, as far as the messages
/// rendered for it say: set when a group forms, a pairing arrives or a room
/// is entered, cleared when the search ends, the room breaks up, a quick match
/// pairs the player or the connection goes. For the diagnostic relay answer in
/// the asset service, which has no view of the World.
pub fn in_coop(pid: i64) -> bool {
    coop_players().lock().is_ok_and(|set| set.contains(&pid))
}

#[derive(Debug, Clone)]
pub struct Pes2021Coop {
    title: Title,
}

impl Pes2021Coop {
    pub fn for_title(title: Title) -> Self {
        Self { title }
    }

    fn serves_title(&self) -> bool {
        matches!(
            self.title,
            Title::Pes2021 | Title::Pes2020 | Title::Pes2018 | Title::Pes2019
        )
    }
}

/// `CMD_GET_COOP_MAINMENU_INFO`'s answer, from the World. The co-op menu
/// opens on `NOERR` and is left on anything else; `is_coop_banned:"YES"`
/// would only add a call before it opens, and `is_season_end:"YES"` loads the
/// division fields (OBSERVED, reply handler `0x141132c10`, process
/// `0x141387f10`). No season is kept, so it has not ended.
///
/// `is_exist_owner_clan`: READ, the reply handler keeps it as a flag beside
/// the other yes/no fields (the decoder's `+0x258`, the handler's `+0x10`).
/// OBSERVED 2026-10-07: sent without it, a player who leads a clan was told
/// "You can't create a match room until you create a Clan" on Clan Match >
/// Set up Match Room, and creating one was refused (`ERR_SELF_JOIN_CLAN_FULL`)
/// because he already led one. That the room screen reads this flag is
/// INFERRED from the name and that observation. `is_exist_new_request` and
/// `is_exist_new_pending` are left out (their meaning is not read).
fn main_menu_info(owns_clan: bool) -> KvMessage {
    let mut reply = KvMessage::new();
    reply.set_text(envelope::MSG, GET_COOP_MAINMENU_INFO);
    reply.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    reply.set_text("is_coop_banned", NO);
    reply.set_text("is_season_end", NO);
    reply.set_text("is_exist_owner_clan", if owns_clan { YES } else { NO });
    reply
}

impl ContextHandler for Pes2021Coop {
    fn context(&self) -> Context {
        Context::Menu
    }

    /// Serves nothing on its own; the handlers behind it name the contexts.
    fn serves(&self, _context: Context) -> bool {
        false
    }

    fn commands(&self) -> &'static [&'static str] {
        if self.serves_title() {
            CLAIMED
        } else {
            &[]
        }
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        (self.serves_title() && CLAIMED.contains(&command)).then_some(Fidelity::Partial)
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        if !self.serves_title() {
            return None;
        }
        match request.command()? {
            command if ACKNOWLEDGED.contains(&command) => {
                Some(envelope::reply_to(request, ResultCode::NoErr))
            }
            _ => None,
        }
    }

    fn routes_to_world(&self) -> bool {
        self.serves_title()
    }

    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.serves_title() {
            return None;
        }
        let command = match request.command()? {
            CREATEJOIN_COOP_ROOM => {
                let (basic, matching) = settings(request);
                CoopCommand::CreateRoom {
                    conn,
                    name: room_name(request),
                    password: password(request),
                    basic,
                    matching,
                }
            }
            JOIN_COOP_ROOM => CoopCommand::JoinRoom {
                conn,
                room: CoopRoomId(request.num("room_id").unwrap_or(0) as i32),
                password: request
                    .text("password")
                    .filter(|p| !p.is_empty())
                    .map(str::to_string),
            },
            REQWATCHL_COOP_ROOM_MEMBER => CoopCommand::ListRoomMembers { conn, watch: true },
            GET_COOP_ROOM_MEMBER => CoopCommand::ListRoomMembers { conn, watch: false },
            // OBSERVED 2026-10-07: entering a room from the Co-op Room List
            // asks for its options, by `room_id`, before `CMD_JOIN_COOP_ROOM`;
            // answered `ERR_ROOMNOTFOUND` (the asker was in no room), the
            // client said "This match room no longer exists."
            GET_COOP_ROOM_OPTION => CoopCommand::GetRoomOptions {
                conn,
                room: request.num("room_id").map(|r| CoopRoomId(r as i32)),
            },
            GET_COOP_ROOMLIST => CoopCommand::ListRooms { conn },
            GET_COOP_LEVEL_RESULT => CoopCommand::LevelResult { conn },
            GET_COOP_MAINMENU_INFO => CoopCommand::MainMenu { conn },
            _ => return None,
        };
        Some(Command::Coop(command))
    }

    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.serves_title() {
            return None;
        }
        let command = match request.command()? {
            LEAVE_COOP_ROOM => CoopCommand::LeaveRoom { conn },
            RETURN_COOP_ROOM => CoopCommand::ReturnToRoom { conn },
            SET_COOP_ROOM_OPTION => {
                let (basic, matching) = settings(request);
                CoopCommand::SetRoomOptions {
                    conn,
                    name: room_name(request),
                    password: password(request),
                    basic,
                    matching,
                }
            }
            SET_COOP_MATCH_READY => CoopCommand::SetReady {
                conn,
                ready: request.text("is_ready") == Some(YES),
            },
            SET_COOP_ROOM_GUEST => CoopCommand::SetRoomGuests {
                conn,
                guests: room_guests(request),
            },
            SET_COOP_ROOM_TO_MATCHING => CoopCommand::RoomToMatching {
                conn,
                players: pids(request, "to_match_pid_list"),
            },
            SEND_NOTICE => CoopCommand::Notice {
                conn,
                to: pids(request, "pid_list"),
                data: request.text("data").unwrap_or("").to_string(),
            },
            START_COOP_GROUP_MATCHING => CoopCommand::GroupSearch { conn },
            START_COOP_MATCHING => CoopCommand::Search {
                conn,
                entries: entries(request),
                team: request
                    .num("use_team_id")
                    .filter(|t| *t != NO_TEAM && *t >= 0)
                    .map(|t| t as u32),
            },
            START_COOP_VSCOM_OPPONENT => {
                let level =
                    |key: &str, default: u8| com_level(request.text(key)).unwrap_or(default);
                CoopCommand::VsCom {
                    conn,
                    entries: vscom_entries(request),
                    level_min: level("com_level_min", 0),
                    level_max: level("com_level_max", COM_LEVEL_MAX),
                    my_team: team_of(request, "my_team_id"),
                    vs_team: team_of(request, "vs_team_id"),
                }
            }
            CANCEL_COOP_MATCHING | CANCEL_COOP_GROUP_MATCHING => CoopCommand::CancelSearch { conn },
            _ => return None,
        };
        Some(Command::Coop(command))
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        let mut out = match message {
            Message::Coop(m) if self.serves_title() => render(m),
            _ => Vec::new(),
        };
        if self.title == Title::Pes2018 {
            out.iter_mut().for_each(crate::pairing::plain_names);
        }
        out
    }

    /// The pairing, and for it, the match id `CMD_GET_MATCHID` answers next:
    /// the room's, the same for every player, uploaded by the host alone, as
    /// in a quick match (`docs/pes2021-matching-sequence.md`).
    fn render_world_for(&self, conn: ConnId, message: &Message) -> Vec<KvMessage> {
        if let Message::Coop(m) = message {
            let enters = matches!(
                m,
                CoopMessage::GroupFormed(_)
                    | CoopMessage::Matched { .. }
                    | CoopMessage::VsComMatched { .. }
                    | CoopMessage::RoomEntered { .. }
            );
            let leaves = matches!(
                m,
                CoopMessage::SearchEnded | CoopMessage::SearchCancelled | CoopMessage::RoomBrokenUp
            );
            if let Some(pid) = crate::pes2021_world::player_of(conn).filter(|_| enters || leaves) {
                if enters {
                    enter_coop(pid)
                } else {
                    leave_coop(pid)
                }
            }
        }
        if let Message::Coop(
            CoopMessage::Matched { room, host, .. } | CoopMessage::VsComMatched { room, host, .. },
        ) = message
        {
            let me = crate::pes2021_world::player_of(conn);
            crate::pes2021_world::note_match(conn, i64::from(room.0), me == Some(wire_pid(host.0)));
        }
        self.render_world(message)
    }

    fn renders_per_connection(&self) -> bool {
        self.serves_title()
    }

    /// The recipient's own outstanding request, for a message that answers
    /// one. See `pes_runtime::parked`.
    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        let Message::Coop(m) = message else {
            return UNCORRELATED;
        };
        answers(m)
            .and_then(|c| parked.get(c))
            .unwrap_or(UNCORRELATED)
    }
}

/// The request a co-op message answers, if it answers one.
fn answers(message: &CoopMessage) -> Option<&'static str> {
    Some(match message {
        CoopMessage::RoomEntered { created: true, .. } => CREATEJOIN_COOP_ROOM,
        CoopMessage::RoomEntered { created: false, .. } => JOIN_COOP_ROOM,
        CoopMessage::RoomMembers { watch: true, .. } => REQWATCHL_COOP_ROOM_MEMBER,
        CoopMessage::RoomMembers { watch: false, .. } => GET_COOP_ROOM_MEMBER,
        CoopMessage::RoomOptions { reply: true, .. } => GET_COOP_ROOM_OPTION,
        CoopMessage::RoomList(_) => GET_COOP_ROOMLIST,
        CoopMessage::LevelResult(_) => GET_COOP_LEVEL_RESULT,
        CoopMessage::MainMenu { .. } => GET_COOP_MAINMENU_INFO,
        CoopMessage::Refused { request, .. } => refused_command(*request)?,
        _ => return None,
    })
}

fn refused_command(request: CoopRequest) -> Option<&'static str> {
    Some(match request {
        CoopRequest::CreateRoom => CREATEJOIN_COOP_ROOM,
        CoopRequest::JoinRoom => JOIN_COOP_ROOM,
        CoopRequest::ListRoomMembers { watch: true } => REQWATCHL_COOP_ROOM_MEMBER,
        CoopRequest::ListRoomMembers { watch: false } => GET_COOP_ROOM_MEMBER,
        CoopRequest::GetRoomOptions => GET_COOP_ROOM_OPTION,
        CoopRequest::ListRooms => GET_COOP_ROOMLIST,
        CoopRequest::Other => return None,
    })
}

/// The `result` a refusal carries: the names the client's room entry tells
/// apart or lists among its errors (OBSERVED, the create and join processes;
/// see `docs/pes2021-coop.md`), and the general refusal otherwise.
fn refusal(request: CoopRequest, reason: Reject) -> &'static str {
    match (request, reason) {
        (_, Reject::AlreadyInRoom) => "ERR_ALREADYINROOM",
        (CoopRequest::CreateRoom, Reject::TooManyRooms) => "ERR_ROOMCREATELIMIT",
        (CoopRequest::JoinRoom, Reject::NoSuchRoom) => "ERR_ROOMNOTFOUND",
        (CoopRequest::JoinRoom, Reject::WrongPassword) => "ERR_PASSWDINCORRECT",
        (CoopRequest::JoinRoom, Reject::RoomFull) => "ERR_TOOMANYMEMBERS",
        // The client's own result codes (READ, table `0x1438027f8`).
        (CoopRequest::JoinRoom, Reject::CoopLevelNotMet) => "ERR_COOPLEVEL_NOTMET",
        (CoopRequest::JoinRoom, Reject::CoopMannerNotMet) => "ERR_COOPMANNER_NOTMET",
        (CoopRequest::GetRoomOptions, Reject::NotInRoom) => "ERR_ROOMNOTFOUND",
        (CoopRequest::ListRoomMembers { .. }, Reject::NotInRoom) => "ERR_NOTINROOM",
        _ => ResultCode::Refused.as_str(),
    }
}

/// A room's `basic_settings` and `match_settings`, each field as sent. The
/// request nests them the way the replies do (INFERRED from the encoder's key
/// order, which matches the reply decoders); a field sent beside them instead
/// is read too. `room_id` is the server's and `clan_owner_info` is always the
/// owner's, so neither is kept; `kind` sits beside the records and is kept
/// with the basic settings, for the room list.
fn settings(request: &KvMessage) -> (RoomSettings, RoomSettings) {
    const BASIC: &[&str] = &[
        "room_name",
        "clan_name",
        "is_follow",
        "is_com_match",
        "is_use_chat",
        "is_same_level",
        "team_level",
        "coop_level",
        "is_same_manner",
        "coop_manner",
        "room_entry_restriction",
        "password",
        "lang",
        "kind",
    ];
    const MATCH: &[&str] = &["user_team_id", "enemy_team_id", "cpu_level"];
    let pick = |record: Option<&KvMessage>, names: &[&str]| -> RoomSettings {
        names
            .iter()
            .filter_map(|name| {
                let value = record
                    .and_then(|r| r.get(name))
                    .or_else(|| request.get(name))?;
                let value = match value {
                    KvValue::Text(t) => SettingValue::Text(t.clone()),
                    KvValue::Number(n) => SettingValue::Number(*n),
                    _ => return None,
                };
                Some((name.to_string(), value))
            })
            .collect()
    };
    (
        pick(request.record("basic_settings"), BASIC),
        pick(request.record("match_settings"), MATCH),
    )
}

fn setting<'a>(settings: &'a RoomSettings, name: &str) -> Option<&'a str> {
    settings
        .iter()
        .find(|(k, _)| k == name)
        .and_then(|(_, v)| match v {
            SettingValue::Text(t) => Some(t.as_str()),
            SettingValue::Number(_) => None,
        })
}

fn room_name(request: &KvMessage) -> String {
    setting(&settings(request).0, "room_name")
        .unwrap_or("")
        .to_string()
}

fn password(request: &KvMessage) -> Option<String> {
    setting(&settings(request).0, "password")
        .filter(|p| !p.is_empty())
        .map(str::to_string)
}

/// `CMD_SET_COOP_ROOM_GUEST`'s `guest_info_list`: `{pname{name, ...},
/// is_platform_guest}` per guest (OBSERVED, its encoder).
fn room_guests(request: &KvMessage) -> Vec<(Name, GuestKind)> {
    request
        .list("guest_info_list")
        .unwrap_or_default()
        .iter()
        .map(|g| {
            // PES 2021 nests the name in `pname`; PES 2018's guest carries
            // `name` itself (INFERRED, its encoder's field order).
            let name = g
                .record("pname")
                .and_then(|p| p.text("name"))
                .or_else(|| g.text("name"))
                .unwrap_or("");
            let kind = if g.text("is_platform_guest") == Some(YES) {
                GuestKind::PlatformGuest
            } else {
                GuestKind::Guest
            };
            (Name::new(name), kind)
        })
        .collect()
}

fn write_settings(record: &mut KvMessage, settings: &RoomSettings, skip: &[&str]) {
    for (name, value) in settings {
        if skip.contains(&name.as_str()) {
            continue;
        }
        match value {
            SettingValue::Text(t) => record.set_text(name, t),
            SettingValue::Number(n) => record.set_num(name, *n),
        };
    }
}

/// `basic_settings`, as the decoders read it. `clan_owner_info` is the room's
/// owner whatever was sent: the client takes the room's owner from its `pid`
/// (OBSERVED, `R+0x70`, the start logic and the clan fetch on entry), not from
/// any member's `is_owner`. The password goes to the room's members and is
/// left empty in the room list.
fn basic_settings(room: &CoopRoomView, with_password: bool) -> KvMessage {
    let mut owner = KvMessage::new();
    owner.set_num("pid", wire_pid(room.owner.0));
    owner.set_record("pname", player_name(room.owner_name.as_str()));
    let mut b = KvMessage::new();
    b.set_num("room_id", i64::from(room.id.0));
    b.set_text("clan_name", "");
    write_settings(&mut b, &room.basic, &["kind", "password"]);
    b.set_text("room_name", &room.name);
    b.set_record("clan_owner_info", owner);
    // The owner's clan as the World knows it, over whatever name the request
    // carried (which the client takes from the same clan).
    if !room.clan_name.is_empty() {
        b.set_text("clan_name", &room.clan_name);
    }
    let password = if with_password {
        room.password.as_deref().unwrap_or("")
    } else {
        ""
    };
    b.set_text("password", password);
    b
}

fn match_settings(room: &CoopRoomView) -> KvMessage {
    let mut m = KvMessage::new();
    write_settings(&mut m, &room.matching, &[]);
    m
}

/// One `list_data` element (converter `0x14107baf0`). A guest's `user_info`
/// names its host, and the guest itself is named in `guest_info` (INFERRED:
/// `is_guest` and `guest_info` sit beside `user_info` in the record).
fn room_member(room: &CoopRoomView, e: &CoopRoomEntry) -> KvMessage {
    let host_name = room
        .entries
        .iter()
        .find(|h| h.profile == e.profile && !h.guest.is_guest())
        .map(|h| h.name.as_str())
        .unwrap_or("");
    let mut user = KvMessage::new();
    user.set_num("pid", wire_pid(e.profile.0));
    user.set_record(
        "pname",
        player_name(if e.guest.is_guest() {
            host_name
        } else {
            e.name.as_str()
        }),
    );
    let mut guest = KvMessage::new();
    guest.set_record(
        "pname",
        player_name(if e.guest.is_guest() {
            e.name.as_str()
        } else {
            ""
        }),
    );
    guest.set_text(
        "is_platform_guest",
        yes_no(e.guest == GuestKind::PlatformGuest),
    );
    let mut m = KvMessage::new();
    m.set_num("player_index", i64::from(e.index));
    m.set_record("user_info", user);
    m.set_text("is_owner", yes_no(e.owner));
    m.set_num("coop_level", i64::from(e.coop_level));
    m.set_text("is_clan_member", yes_no(e.clan_member));
    m.set_text("is_follow", NO);
    m.set_text("is_guest", yes_no(e.guest.is_guest()));
    m.set_record("guest_info", guest);
    m.set_text("is_ready", yes_no(e.ready));
    m
}

/// The option fields both the reply and the push read, beside the two
/// records. No countdown is run, so none is started or stopped; no match is
/// played from the room itself, so `is_game` is `NO`. `room_phase` is left
/// out: no match phase applies, and an absent key keeps the client's default.
fn room_options(mut m: KvMessage, room: &CoopRoomView) -> KvMessage {
    m.set_record("basic_settings", basic_settings(room, true));
    m.set_record("match_settings", match_settings(room));
    m.set_text("is_game", NO);
    m.set_text("is_start_count_down", NO);
    m.set_num("countdown_end_time", 0);
    m.set_text("is_stop_countdown", NO);
    m.set_text("is_start_matching", NO);
    m
}

fn named(command: &str, result: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, result);
    m
}

fn ok(command: &str) -> KvMessage {
    named(command, ResultCode::NoErr.as_str())
}

fn render_room(message: &CoopMessage) -> Option<KvMessage> {
    Some(match message {
        CoopMessage::RoomEntered {
            room,
            created: true,
        } => {
            let mut m = ok(CREATEJOIN_COOP_ROOM);
            m.set_num("room_id", i64::from(room.id.0));
            m
        }
        CoopMessage::RoomEntered { created: false, .. } => ok(JOIN_COOP_ROOM),
        // Always the whole list (see the module doc). `list_type` and
        // `list_key_name` are not read; they are sent as a full reload keyed
        // by place, which is what the list is.
        CoopMessage::RoomMembers { room, watch } => {
            let list: Vec<KvMessage> = room.entries.iter().map(|e| room_member(room, e)).collect();
            let mut m = ok(if *watch {
                REQWATCHL_COOP_ROOM_MEMBER
            } else {
                GET_COOP_ROOM_MEMBER
            });
            if *watch {
                m.set_text("list_type", "RELOAD");
                m.set_text("list_key_name", "player_index");
            }
            m.set_num("list_num", list.len() as i64);
            m.set_list("list_data", list);
            m
        }
        CoopMessage::RoomOptions { room, reply: true } => {
            room_options(ok(GET_COOP_ROOM_OPTION), room)
        }
        CoopMessage::RoomOptions { room, reply: false } => {
            room_options(crate::watches::push(WATCH_COOP_ROOM_OPTION), room)
        }
        CoopMessage::RoomList(rooms) => {
            let list: Vec<KvMessage> = rooms
                .iter()
                .map(|room| {
                    let mut r = KvMessage::new();
                    r.set_record("basic_settings", basic_settings(room, false));
                    r.set_record("match_settings", match_settings(room));
                    r.set_num("user_num", room.entries.len() as i64);
                    r.set_text("kind", setting(&room.basic, "kind").unwrap_or("COOP"));
                    r.set_num("compe_id", 0);
                    r.set_text("is_game", NO);
                    r
                })
                .collect();
            let mut m = ok(GET_COOP_ROOMLIST);
            m.set_num("room_list_num", list.len() as i64);
            m.set_num("all_room_num", list.len() as i64);
            m.set_list("room_list", list);
            m
        }
        CoopMessage::RoomBrokenUp => crate::watches::push(WATCH_BREAKUP_COOP_ROOM),
        CoopMessage::MainMenu { owns_clan } => main_menu_info(*owns_clan),
        CoopMessage::LevelResult(lines) => {
            let mut m = ok(GET_COOP_LEVEL_RESULT);
            m.set_list(
                "coop_level_user_list",
                lines.iter().map(level_line).collect(),
            );
            m
        }
        // A plain array of integers, not records (OBSERVED, decoder
        // `0x141e308e0`).
        CoopMessage::RoomToMatching { indices } => {
            let mut m = crate::watches::push(WATCH_COOP_ROOM_TO_MATCHING_MEMBER);
            let indices: Vec<i64> = indices.iter().map(|i| i64::from(*i)).collect();
            m.set_num_array("player_index_list", &indices);
            m
        }
        CoopMessage::Refused { request, reason } => {
            named(refused_command(*request)?, refusal(*request, *reason))
        }
        _ => return None,
    })
}

/// Player ids given as a plain array, or as records with a `pid`.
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

fn guest_kind(text: Option<&str>) -> GuestKind {
    match text {
        Some("GUEST") => GuestKind::Guest,
        Some("PLATFORM_GUEST") => GuestKind::PlatformGuest,
        _ => GuestKind::None,
    }
}

fn guest_kind_text(kind: GuestKind) -> &'static str {
    match kind {
        GuestKind::None => "GUEST_NONE",
        GuestKind::Guest => "GUEST",
        GuestKind::PlatformGuest => "PLATFORM_GUEST",
    }
}

/// `CMD_START_COOP_MATCHING`'s `coop_player_info_list`: one element per entry
/// of the leader's group, `{pid, is_good_reputation, guest_kind, user_id{pid,
/// pname{name, ...}}, owner_pid}`, a guest carrying its host's `pid`
/// (OBSERVED, builder `0x1411139c0`). The guest's own name is read from
/// `user_id.pname.name` (INFERRED: the builder fills `user_id` per entry from
/// the local player list).
fn entries(request: &KvMessage) -> Vec<CoopEntry> {
    request
        .list("coop_player_info_list")
        .unwrap_or_default()
        .iter()
        .filter_map(|e| {
            let user = e.record("user_id");
            let pid = e.num("pid").or_else(|| user.and_then(|u| u.num("pid")))?;
            let guest = guest_kind(e.text("guest_kind"));
            let name = if guest.is_guest() {
                user.and_then(|u| u.record("pname"))
                    .and_then(|p| p.text("name"))
                    .or_else(|| user.and_then(|u| u.text("pname").or_else(|| u.text("name"))))
                    .unwrap_or("")
            } else {
                ""
            };
            Some(CoopEntry {
                profile: ProfileId(pid as i32),
                guest,
                name: Name::new(name),
            })
        })
        .collect()
}

/// The client's COM levels in order (OBSERVED, getter `0x141b9f6b0`).
const COM_LEVELS: [&str; 7] = [
    "VERYEASY", "EASY", "NORMAL", "HARD", "VERYHARD", "HARDEST", "LEGEND",
];

fn com_level(text: Option<&str>) -> Option<u8> {
    COM_LEVELS
        .iter()
        .position(|l| Some(*l) == text)
        .map(|i| i as u8)
}

/// A team id the request names, or none for the client's own `0x3ffff`.
fn team_of(request: &KvMessage, key: &str) -> Option<u32> {
    request
        .num(key)
        .filter(|t| *t != NO_TEAM && *t >= 0)
        .map(|t| t as u32)
}

/// `CMD_START_COOP_VSCOM_OPPONENT`'s `user_data`: `{guest_kind, owner_pid,
/// pid}` per entry of the group (OBSERVED on the wire, two clients). A guest's
/// own name is not in it.
fn vscom_entries(request: &KvMessage) -> Vec<CoopEntry> {
    request
        .list("user_data")
        .unwrap_or_default()
        .iter()
        .filter_map(|e| {
            let pid = e.num("pid")?;
            Some(CoopEntry {
                profile: ProfileId(pid as i32),
                guest: guest_kind(e.text("guest_kind")),
                name: Name::new(""),
            })
        })
        .collect()
}

/// The vs-COM opponent push (decoder `0x141d078f0`, OnReceive `0x1410e4150`,
/// read from the code). The handler sets the player's side to the opposite of
/// `com_team.side`, takes the host from the top-level `owner_pid`, takes the
/// COM's team from `com_team.base_team_id` and its level from
/// `com_team.com_level`, and sets the co-op matching status to `FINISH`, which
/// is what the client's wait for the opponent (`0x14113ef60`) is on.
///
/// Values: `side` is `AWAY`, so the group plays `HOME` (CHOSEN). `pid` is -1 on
/// the COM: the loader `0x1410e42e0` reads it as "no user behind this team"
/// and skips the squad, while any other value makes it read `team_data` and
/// dereference the first `coach_id_list` entry, which an empty one would fault
/// on (INFERRED). `my_team` and `com_team` carry no squad: `team_data` is
/// MyClub's, and of `my_team` only `base_team_id` is read (`0x1410e4af0`).
/// Both `base_team_id`s name a team: a side the request left at `0x3ffff` is
/// dealt one ([`deal_teams`]), since the client loads the team from its own
/// database by this id and has no fallback of its own.
fn vscom_opponent(
    room: RoomId,
    host: ProfileId,
    my_team: Option<u32>,
    com: &ComOpponent,
) -> KvMessage {
    let [home, away] = deal_teams(room, [my_team, com.team]);
    let mut mine = KvMessage::new();
    mine.set_text("team_name", "");
    mine.set_text("team_name_short", "");
    mine.set_num("base_team_id", i64::from(home));
    mine.set_num("team_name_commentary_id", 0);
    let mut opponent = KvMessage::new();
    opponent.set_text("side", side_text(Side::Away));
    opponent.set_text(
        "com_level",
        COM_LEVELS[usize::from(com.level.min(COM_LEVEL_MAX))],
    );
    opponent.set_text("team_name", "");
    opponent.set_text("team_name_short", "");
    opponent.set_num("base_team_id", i64::from(away));
    opponent.set_record("pes_pname", player_name(""));
    opponent.set_num("pid", -1);
    opponent.set_num("team_name_commentary_id", 0);
    let mut m = crate::watches::push(WATCH_COOP_VSCOM_OPPONENT);
    m.set_record("my_team", mine);
    m.set_record("com_team", opponent);
    m.set_num("owner_pid", wire_pid(host.0));
    m
}

fn side_text(side: Side) -> &'static str {
    match side {
        Side::Home => "HOME",
        Side::Away => "AWAY",
    }
}

/// One element of a `member_list`: the quick match's `member` record, nested,
/// beside the co-op fields (OBSERVED nesting, `coop-decoders.txt`). A guest's
/// record carries its host's `pid` and addresses and its own name, and is
/// never the owner. `coop_level` and `coop_manner` are the player's own
/// (`pes_world::records::PlayerStats::coop_level`, `coop_manner`).
fn member_element(m: &CoopMember, order: i64, owner: bool, side: Side) -> KvMessage {
    let player = MatchMember {
        pid: wire_pid(m.entry.profile.0),
        name: m.name.as_str().to_string(),
        nat_type: m.addresses.ntl.as_ref().map_or(0, |n| n.nat_type),
        addresses: m.addresses.ntl.clone(),
    };
    let mut element = KvMessage::new();
    element.set_record(
        "member",
        crate::pairing::member(&player, order, owner, side_text(side)),
    );
    element.set_text("guest_kind", guest_kind_text(m.entry.guest));
    element.set_text("is_follow", NO);
    element.set_num("coop_level", i64::from(m.coop_level));
    element.set_text(
        "coop_manner",
        COOP_MANNERS[usize::from(m.coop_manner).min(4)],
    );
    element
}

/// `coop_manner`, the client's order (READ, `0x141b9f800`).
const COOP_MANNERS: [&str; 5] = ["C", "B", "A", "AA", "AAA"];

/// `status` on the level screen (READ, table `0x143802990`, filled by
/// `0x140221690`, read through `0x141bae090` by `0x14107fb10`; an unknown
/// spelling reads as the first, `FINISHED`): `FINISHED COM NO_USER GUEST
/// GIVUP_OTHER GIVUP_MYSELF DISCONNECTION_OTHER DISCONNECTION_MYSELF
/// ABNORMALEND_OTHER ABNORMALEND_MYSELF FORFEITEDGAME_OTHER
/// FORFEITEDGAME_MYSELF NO_OPERATION_OTHER NO_OPERATION_MYSELF NOMATCH`.
/// Which one this server's kinds of ending map to is CHOSEN.
fn level_status(status: CoopLevelStatus) -> &'static str {
    match status {
        CoopLevelStatus::Finished => "FINISHED",
        CoopLevelStatus::Com => "COM",
        CoopLevelStatus::Guest => "GUEST",
        CoopLevelStatus::LeftMyself => "DISCONNECTION_MYSELF",
        CoopLevelStatus::AbnormalEnd => "ABNORMALEND_OTHER",
    }
}

/// One `coop_level_user_list` element (READ, decoder `0x141bae7f0`). The
/// screen matches a COM line by `pid` -1 and status `COM` (READ,
/// `0x140d84c60`). `evalution` is the points earned and `reference` a
/// match's base points (CHOSEN: no performance rating is kept).
fn level_line(line: &CoopLevelLine) -> KvMessage {
    let com = line.profile == pes_world::records::COM;
    let mut user = KvMessage::new();
    user.set_num("pid", if com { -1 } else { wire_pid(line.profile.0) });
    user.set_record("pname", player_name(line.name.as_str()));
    let mut m = KvMessage::new();
    m.set_text("status", level_status(line.status))
        .set_record("user_id", user)
        .set_text("is_clan_owner", NO)
        .set_text("is_follow", NO)
        .set_num("evalution", i64::from(line.points))
        .set_num(
            "reference",
            i64::from(pes_world::records::COOP_MATCH_POINTS),
        )
        .set_num("point", i64::from(line.points))
        .set_num("before_point", i64::from(line.before_points))
        .set_num("after_point", i64::from(line.after_points))
        .set_num("before_level", i64::from(line.before_level))
        .set_num("after_level", i64::from(line.after_level));
    m
}

/// A group's `member_list`, with the player `owner` names marked owner.
fn member_list(group: &CoopGroupView, first_order: i64, owner: ProfileId) -> Vec<KvMessage> {
    group
        .members
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let is_owner = !m.entry.guest.is_guest() && m.entry.profile == owner;
            member_element(m, first_order + i as i64, is_owner, group.side)
        })
        .collect()
}

fn render(message: &CoopMessage) -> Vec<KvMessage> {
    match message {
        // Group matching's end: `FINISH` loads `member_list` up to
        // `member_list_num`, the loop's bound, and the member marked owner
        // leads (OBSERVED, `0x141114150`).
        CoopMessage::GroupFormed(group) => {
            let mut m = crate::watches::push(WATCH_COOP_GROUP_MATCHING);
            let list = member_list(group, 0, group.leader);
            m.set_num("member_list_num", list.len() as i64);
            m.set_list("member_list", list);
            m.set_text("matching_state", "FINISH");
            vec![m]
        }
        // The pairing (OBSERVED, `0x141114960`): the recipient's group is the
        // one holding its pid, and its side is its own member's `side`, so a
        // group's members share one; every other group is the opponent, so
        // there are exactly two; and any member marked owner becomes the
        // match's host, so exactly one is, across both groups.
        // Each group's `use_team_id` names a team, dealt where the group named
        // none (see [`DEALT_TEAMS`]; the handler leaves a side at `0x3ffff`
        // without a team, INFERRED to end as it does against the COM).
        CoopMessage::Matched { room, host, groups } => {
            let mut m = crate::watches::push(WATCH_COOP_MATCHING);
            let mut order = 0;
            let named = [
                groups.first().and_then(|g| g.team),
                groups.get(1).and_then(|g| g.team),
            ];
            let dealt = deal_teams(*room, named);
            let records: Vec<KvMessage> = groups
                .iter()
                .enumerate()
                .map(|(i, g)| {
                    let list = member_list(g, order, *host);
                    order += list.len() as i64;
                    let mut r = KvMessage::new();
                    r.set_num("member_list_num", list.len() as i64);
                    r.set_list("member_list", list);
                    r.set_num(
                        "use_team_id",
                        dealt.get(i).map_or(NO_TEAM, |t| i64::from(*t)),
                    );
                    r.set_num("owner_pid", wire_pid(g.leader.0));
                    r.set_num("group_id", i64::from(g.id));
                    r
                })
                .collect();
            m.set_num("group_list_num", records.len() as i64);
            m.set_list("group_list", records);
            m.set_text("matching_state", "FINISH");
            vec![m]
        }
        CoopMessage::VsComMatched {
            room,
            host,
            group,
            com,
        } => vec![vscom_opponent(*room, *host, group.team, com)],
        // `FAILED` ends the client's wait for a pairing with its own error, and
        // its matching manager searches again (OBSERVED, `0x141114960` status
        // 6). With no groups: the handler loads none for this value.
        CoopMessage::SearchEnded => {
            let mut m = crate::watches::push(WATCH_COOP_MATCHING);
            m.set_num("group_list_num", 0);
            m.set_text("matching_state", "FAILED");
            vec![m]
        }
        // The cancel's own end: the group search and the pairing each watch
        // for `CANCEL` (status 4 in `0x141114150` and `0x141114960`, READ).
        // Whichever task is not running ignores its push.
        CoopMessage::SearchCancelled => [WATCH_COOP_GROUP_MATCHING, WATCH_COOP_MATCHING]
            .into_iter()
            .map(|watch| {
                let mut m = crate::watches::push(watch);
                m.set_text("matching_state", "CANCEL");
                if watch == WATCH_COOP_MATCHING {
                    m.set_num("group_list_num", 0);
                } else {
                    m.set_num("member_list_num", 0);
                }
                m
            })
            .collect(),
        // The barrier reads `data` alone (`CMD_WATCH_NOTICE` in
        // `command-schema.txt`; OBSERVED).
        CoopMessage::Notice { data, .. } => {
            let mut m = crate::watches::push(WATCH_NOTICE);
            m.set_text("data", data);
            vec![m]
        }
        room => render_room(room).into_iter().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, 4);
        m
    }

    #[test]
    fn a_clan_room_carries_the_clan_name_and_marks_its_members() {
        use pes_world::ids::ProfileId;
        use pes_world::model::Name;
        let entry = |p: i32, owner: bool, clan_member: bool| CoopRoomEntry {
            profile: ProfileId(p),
            name: Name::new(format!("p{p}")),
            index: p as u8,
            owner,
            ready: false,
            guest: GuestKind::None,
            coop_level: 1,
            clan_member,
        };
        let room = CoopRoomView {
            id: pes_world::coop::CoopRoomId(1),
            name: "r".into(),
            password: None,
            owner: ProfileId(1),
            owner_name: Name::new("p1"),
            clan_name: "Tigers".into(),
            basic: Default::default(),
            matching: Default::default(),
            entries: vec![entry(1, true, true), entry(2, false, false)],
        };
        let b = basic_settings(&room, false);
        assert_eq!(b.text("clan_name"), Some("Tigers"));
        assert_eq!(
            b.record("clan_owner_info").and_then(|o| o.num("pid")),
            Some(1)
        );
        let flags: Vec<_> = room
            .entries
            .iter()
            .map(|e| {
                room_member(&room, e)
                    .text("is_clan_member")
                    .map(str::to_owned)
            })
            .collect();
        assert_eq!(flags, [Some("YES".into()), Some("NO".into())]);
    }

    #[test]
    fn a_side_that_names_no_team_is_dealt_one_the_other_side_does_not_have() {
        for room in [0, 1, 5, 6, 41, -3] {
            let [home, away] = deal_teams(RoomId(room), [None, None]);
            assert_ne!(home, away, "room {room}");
            assert!(DEALT_TEAMS.contains(&home) && DEALT_TEAMS.contains(&away));
            assert_eq!(
                deal_teams(RoomId(room), [None, None]),
                [home, away],
                "the same room deals the same pair"
            );
        }
        assert_eq!(
            deal_teams(RoomId(0), [Some(4211), None]),
            [4211, DEALT_TEAMS[0]]
        );
        assert_eq!(
            deal_teams(RoomId(0), [None, Some(DEALT_TEAMS[0])]),
            [DEALT_TEAMS[1], DEALT_TEAMS[0]]
        );
        assert_eq!(
            deal_teams(RoomId(0), [Some(7), Some(7)]),
            [7, 7],
            "a named team is never replaced"
        );
    }

    #[test]
    fn the_main_menu_opens() {
        let h = Pes2021Coop::for_title(Title::Pes2021);
        assert!(
            h.answer(&request(GET_COOP_MAINMENU_INFO)).is_none(),
            "answered from the World"
        );
        assert_eq!(
            h.world_command(ConnId(1), &request(GET_COOP_MAINMENU_INFO)),
            Some(Command::Coop(CoopCommand::MainMenu { conn: ConnId(1) }))
        );
        for (owns, flag) in [(true, "YES"), (false, "NO")] {
            let reply =
                &h.render_world(&Message::Coop(CoopMessage::MainMenu { owns_clan: owns }))[0];
            assert_eq!(reply.command(), Some(GET_COOP_MAINMENU_INFO));
            assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
            assert_eq!(reply.text("is_coop_banned"), Some("NO"));
            assert_eq!(reply.text("is_season_end"), Some("NO"));
            assert_eq!(reply.text("is_exist_owner_clan"), Some(flag));
        }
    }

    #[test]
    fn pes2017_has_no_coop() {
        let h = Pes2021Coop::for_title(Title::Pes2017);
        assert!(h.answer(&request(GET_COOP_MAINMENU_INFO)).is_none());
        assert!(h
            .world_side_effect(ConnId(1), &request(START_COOP_MATCHING))
            .is_none());
    }

    #[test]
    fn a_refused_join_names_the_error_the_client_tells_apart() {
        let h = Pes2021Coop::for_title(Title::Pes2021);
        let out = h.render_world(&Message::Coop(CoopMessage::Refused {
            request: CoopRequest::JoinRoom,
            reason: Reject::WrongPassword,
        }));
        assert_eq!(out[0].command(), Some(JOIN_COOP_ROOM));
        assert_eq!(out[0].text(envelope::RESULT), Some("ERR_PASSWDINCORRECT"));
        let silent = h.render_world(&Message::Coop(CoopMessage::Refused {
            request: CoopRequest::Other,
            reason: Reject::NotRoomOwner,
        }));
        assert!(
            silent.is_empty(),
            "an acknowledged request has had its answer"
        );
    }

    #[test]
    fn a_guest_entry_is_read_with_its_hosts_pid_and_its_own_name() {
        let mut pname = KvMessage::new();
        pname.set_text("name", "sofa");
        let mut user = KvMessage::new();
        user.set_num("pid", 5).set_record("pname", pname);
        let mut guest = KvMessage::new();
        guest
            .set_num("pid", 5)
            .set_text("guest_kind", "GUEST")
            .set_record("user_id", user);
        let mut host = KvMessage::new();
        host.set_num("pid", 5).set_text("guest_kind", "GUEST_NONE");
        let mut req = request(START_COOP_MATCHING);
        req.set_list("coop_player_info_list", vec![host, guest])
            .set_num("use_team_id", NO_TEAM);
        let Some(Command::Coop(CoopCommand::Search { entries, team, .. })) =
            Pes2021Coop::for_title(Title::Pes2021).world_side_effect(ConnId(1), &req)
        else {
            panic!("not a search")
        };
        assert_eq!(team, None, "0x3ffff is no team");
        assert_eq!(entries[0], CoopEntry::player(ProfileId(5)));
        assert_eq!(
            entries[1],
            CoopEntry {
                profile: ProfileId(5),
                guest: GuestKind::Guest,
                name: Name::new("sofa")
            }
        );
    }

    #[test]
    fn the_level_result_and_the_level_and_manner_refusals_are_rendered() {
        let h = Pes2021Coop::for_title(Title::Pes2021);
        assert_eq!(
            h.world_command(ConnId(1), &request(GET_COOP_LEVEL_RESULT)),
            Some(Command::Coop(CoopCommand::LevelResult { conn: ConnId(1) }))
        );
        let line = |profile: i32, status| CoopLevelLine {
            profile: ProfileId(profile),
            name: Name::new("p"),
            status,
            points: 15,
            before_points: 90,
            after_points: 105,
            before_level: 1,
            after_level: 2,
        };
        let out = h.render_world(&Message::Coop(CoopMessage::LevelResult(vec![
            line(7, CoopLevelStatus::Finished),
            line(0, CoopLevelStatus::Com),
            line(8, CoopLevelStatus::LeftMyself),
        ])));
        assert_eq!(out[0].command(), Some(GET_COOP_LEVEL_RESULT));
        let list = out[0].list("coop_level_user_list").unwrap();
        let seen: Vec<_> = list
            .iter()
            .map(|l| {
                (
                    l.record("user_id").and_then(|u| u.num("pid")),
                    l.text("status"),
                    l.num("after_level"),
                )
            })
            .collect();
        assert_eq!(
            seen,
            vec![
                (Some(7), Some("FINISHED"), Some(2)),
                (Some(-1), Some("COM"), Some(2)),
                (Some(8), Some("DISCONNECTION_MYSELF"), Some(2)),
            ]
        );
        for (reason, code) in [
            (Reject::CoopLevelNotMet, "ERR_COOPLEVEL_NOTMET"),
            (Reject::CoopMannerNotMet, "ERR_COOPMANNER_NOTMET"),
        ] {
            let out = h.render_world(&Message::Coop(CoopMessage::Refused {
                request: CoopRequest::JoinRoom,
                reason,
            }));
            assert_eq!(out[0].text(envelope::RESULT), Some(code));
        }
    }

    #[test]
    fn a_paired_member_carries_its_level_and_courtesy_rating() {
        let member = CoopMember {
            entry: CoopEntry::player(ProfileId(3)),
            name: Name::new("p3"),
            addresses: Default::default(),
            coop_level: 12,
            coop_manner: 3,
        };
        let element = member_element(&member, 0, true, Side::Home);
        assert_eq!(
            (element.num("coop_level"), element.text("coop_manner")),
            (Some(12), Some("AA"))
        );
    }
}
