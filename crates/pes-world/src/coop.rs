//! Co-op: teams of two or three who search, and are paired, together.
//!
//! PES 2021 is the one title with it. What the client does is read from its
//! binary (`docs/pes2021-coop.md`); nothing here has been seen on a wire. The
//! model is what that reading requires of a server:
//!
//! - **A group** is up to three [`CoopEntry`]s (OBSERVED: the client adds a
//!   member only while its group holds fewer than three). A local guest, a
//!   second pad on one machine, is an entry of its own, and carries its host's
//!   profile. The group's leader is the one player who asks for the search.
//! - **Group matching** gathers players who search alone into a group of
//!   [`GROUP_MATCHING_SIZE`].
//! - **Co-op matching** pairs two groups. One group plays `HOME`, the other
//!   `AWAY`, and one player, the first group's leader, hosts the match.
//! - **A co-op room** is where players gather before sending some of
//!   themselves to co-op matching as one group. It is its own thing, apart
//!   from the lobby rooms of [`crate::world`]: the client never enters a lobby
//!   for it, and its member list and options are its own commands.
//!
//! Once two groups are paired, their players hold reservations in an ordinary
//! room, as a quick match's two players do, so the session that follows (the
//! sync notices, the relay verdict, the match reports and the result) is the
//! quick match's, with more players.

use crate::command::Reject;
use crate::ids::{ConnId, ProfileId, RoomId};
use crate::model::{Name, PeerAddresses, Side};

/// Entries a group holds at most. OBSERVED (`0x141039780`, `0x14111529d`).
pub const MAX_GROUP_ENTRIES: usize = 3;

/// Players group matching gathers into one group. CHOSEN: the smallest group
/// that is a team. Nothing read from the client says how a server sized them.
pub const GROUP_MATCHING_SIZE: usize = 2;

/// Entries a co-op room holds at most, guests included. CHOSEN as
/// [`MAX_GROUP_ENTRIES`]: a room sends its members to matching as one group.
pub const MAX_ROOM_ENTRIES: usize = MAX_GROUP_ENTRIES;

/// Co-op rooms open at once. CHOSEN, like the lobby's room limit: what bounds
/// the list if nothing ever closes one.
pub const MAX_ROOMS: usize = 1_000;

/// The highest COM level the client names: `VERYEASY` is 0 and `LEGEND` 6
/// (OBSERVED, getter `0x141b9f6b0`).
pub const COM_LEVEL_MAX: u8 = 6;

/// Identifies a co-op room. A number space of its own, apart from lobby rooms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CoopRoomId(pub i32);

/// Whether an entry is a player or a guest on a player's machine, and which
/// kind. The client's own three (`GUEST_NONE`, `GUEST`, `PLATFORM_GUEST`,
/// getter `0x141b9f7a0`, OBSERVED).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GuestKind {
    #[default]
    None,
    Guest,
    PlatformGuest,
}

impl GuestKind {
    pub fn is_guest(self) -> bool {
        self != GuestKind::None
    }
}

/// One place in a co-op team.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoopEntry {
    /// The player, or for a guest, the player whose machine it plays on.
    pub profile: ProfileId,
    pub guest: GuestKind,
    /// A guest's own name. Empty for a player, whose name is its profile's.
    pub name: Name,
}

impl CoopEntry {
    pub fn player(profile: ProfileId) -> Self {
        Self {
            profile,
            guest: GuestKind::None,
            name: Name::default(),
        }
    }
}

/// One room setting as the owner sent it: kept verbatim, and handed back
/// unchanged, because the World has no use for what a setting means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingValue {
    Text(String),
    Number(i64),
}

/// A room's settings, name by name, in the order the owner sent them.
pub type RoomSettings = Vec<(String, SettingValue)>;

/// What a player asks of co-op.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoopCommand {
    /// Search alone, to be gathered into a group.
    GroupSearch {
        conn: ConnId,
    },
    /// Give up a search of either kind. The player's group, if it has one,
    /// is broken up and its other members told.
    CancelSearch {
        conn: ConnId,
    },
    /// The group's leader asks for an opponent group. `entries` is the group
    /// as the leader's client sees it, its own guests included; `team` the
    /// team it plays with, if one is chosen.
    Search {
        conn: ConnId,
        entries: Vec<CoopEntry>,
        team: Option<u32>,
    },
    /// The group's leader asks to play the COM instead of a group. `entries`
    /// is the group as its leader's client sees it. The levels are the range
    /// the group asked for ([`COM_LEVEL_MAX`] at most), `my_team` the team the
    /// leader plays with and `vs_team` the COM team it named, if either.
    VsCom {
        conn: ConnId,
        entries: Vec<CoopEntry>,
        level_min: u8,
        level_max: u8,
        my_team: Option<u32>,
        vs_team: Option<u32>,
    },
    /// A notice for the players named, and for the sender itself. Delivered
    /// only to players who share a group, a co-op room or a room with the
    /// sender.
    Notice {
        conn: ConnId,
        to: Vec<ProfileId>,
        data: String,
    },

    CreateRoom {
        conn: ConnId,
        name: String,
        password: Option<String>,
        basic: RoomSettings,
        matching: RoomSettings,
    },
    JoinRoom {
        conn: ConnId,
        room: CoopRoomId,
        password: Option<String>,
    },
    LeaveRoom {
        conn: ConnId,
    },
    /// Back in the room after a match: not ready again.
    ReturnToRoom {
        conn: ConnId,
    },
    /// The member list, answered to the asker. `watch` is whether it is the
    /// list watch or a one-off read.
    ListRoomMembers {
        conn: ConnId,
        watch: bool,
    },
    /// The options of the asker's room, or of `room` for a player not in
    /// one: the client asks for a room's options before it joins it.
    GetRoomOptions {
        conn: ConnId,
        room: Option<CoopRoomId>,
    },
    ListRooms {
        conn: ConnId,
    },
    SetRoomOptions {
        conn: ConnId,
        name: String,
        password: Option<String>,
        basic: RoomSettings,
        matching: RoomSettings,
    },
    SetReady {
        conn: ConnId,
        ready: bool,
    },
    /// The guests on this player's machine, replacing any named before.
    SetRoomGuests {
        conn: ConnId,
        guests: Vec<(Name, GuestKind)>,
    },
    /// The owner sends these players, with their guests, to co-op matching as
    /// one group. The owner goes too, whether named or not.
    RoomToMatching {
        conn: ConnId,
        players: Vec<ProfileId>,
    },
    /// The level screen after a co-op match: what the asker's last co-op
    /// match did to every player's co-op level.
    LevelResult {
        conn: ConnId,
    },
    /// What the co-op main menu needs to know of the asker: whether it leads
    /// a clan.
    MainMenu {
        conn: ConnId,
    },
}

impl CoopCommand {
    pub fn conn(&self) -> ConnId {
        use CoopCommand::*;
        match self {
            GroupSearch { conn }
            | CancelSearch { conn }
            | Search { conn, .. }
            | VsCom { conn, .. }
            | Notice { conn, .. }
            | CreateRoom { conn, .. }
            | JoinRoom { conn, .. }
            | LeaveRoom { conn }
            | ReturnToRoom { conn }
            | ListRoomMembers { conn, .. }
            | GetRoomOptions { conn, .. }
            | ListRooms { conn }
            | SetRoomOptions { conn, .. }
            | SetReady { conn, .. }
            | SetRoomGuests { conn, .. }
            | RoomToMatching { conn, .. }
            | LevelResult { conn }
            | MainMenu { conn } => *conn,
        }
    }
}

/// The request a refusal answers, for the ones a client waits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoopRequest {
    CreateRoom,
    JoinRoom,
    ListRoomMembers {
        watch: bool,
    },
    GetRoomOptions,
    ListRooms,
    /// Anything else. A refusal of one of these is sent nowhere: its
    /// acknowledgement went out before the World saw it.
    Other,
}

/// One entry of a group, as a player it is being introduced to sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoopMember {
    pub entry: CoopEntry,
    /// The player's name, or the guest's own.
    pub name: Name,
    /// Where the entry's machine can be reached, as it reported.
    pub addresses: PeerAddresses,
    /// The player's co-op level and courtesy rating
    /// (`crate::records::PlayerStats::coop_level`, `coop_manner`); a guest's
    /// are a newcomer's.
    pub coop_level: u32,
    pub coop_manner: u8,
}

/// A group, as the players it is being introduced to see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoopGroupView {
    pub id: u32,
    pub leader: ProfileId,
    pub side: Side,
    pub team: Option<u32>,
    pub members: Vec<CoopMember>,
}

/// The COM a group plays against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComOpponent {
    /// 0 (`VERYEASY`) to [`COM_LEVEL_MAX`].
    pub level: u8,
    pub team: Option<u32>,
}

/// One entry of a co-op room's member list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoopRoomEntry {
    /// The player, or the player a guest plays beside.
    pub profile: ProfileId,
    /// The player's name, or the guest's own.
    pub name: Name,
    /// The entry's place in the room, stable while it stays. The client
    /// matches the room-to-matching push against it.
    pub index: u8,
    pub owner: bool,
    pub ready: bool,
    pub guest: GuestKind,
    /// The player's co-op level; a guest's is a newcomer's.
    pub coop_level: u32,
    /// Whether the player is in the room owner's clan (the owner is). A guest
    /// is not.
    pub clan_member: bool,
}

/// A co-op room as its members and the room list see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoopRoomView {
    pub id: CoopRoomId,
    pub name: String,
    pub password: Option<String>,
    pub owner: ProfileId,
    pub owner_name: Name,
    /// The name of the clan the owner leads or belongs to; empty for an owner
    /// with none.
    pub clan_name: String,
    pub basic: RoomSettings,
    pub matching: RoomSettings,
    pub entries: Vec<CoopRoomEntry>,
}

/// How a player's co-op match ended, as the level screen tells them apart
/// (READ, `docs/pes2021-coop.md`, "The level result").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoopLevelStatus {
    Finished,
    Com,
    Guest,
    /// The player left while its side played on.
    LeftMyself,
    /// Nobody was credited: the match ended abnormally for everyone.
    AbnormalEnd,
}

/// One player's line on the level screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoopLevelLine {
    /// [`crate::records::COM`] for the COM.
    pub profile: ProfileId,
    pub name: Name,
    pub status: CoopLevelStatus,
    /// Level points the match earned.
    pub points: u32,
    /// All level points before and after the match.
    pub before_points: u32,
    pub after_points: u32,
    pub before_level: u32,
    pub after_level: u32,
}

/// What co-op tells a player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoopMessage {
    /// Group matching gathered the recipient into this group.
    GroupFormed(CoopGroupView),
    /// The recipient's group was paired. `groups` holds both, the recipient's
    /// among them; `host` hosts the match; `room` is the room whose
    /// reservation the recipient now holds.
    Matched {
        room: RoomId,
        host: ProfileId,
        groups: Vec<CoopGroupView>,
    },
    /// The recipient's group plays the COM. `group` is the recipient's own
    /// group, the only one with players; `host` hosts the match; `room` is the
    /// room whose reservation the recipient now holds.
    VsComMatched {
        room: RoomId,
        host: ProfileId,
        group: CoopGroupView,
        com: ComOpponent,
    },
    /// The recipient's search is over without a pairing: a member of its group
    /// left or gave up.
    SearchEnded,
    /// The recipient cancelled its own search: the client's cancel waits for
    /// the matching state `CANCEL` and does not leave on the reply alone
    /// (OBSERVED: `NOERR` to `CMD_CANCEL_COOP_MATCHING` left the search
    /// screen up).
    SearchCancelled,
    Notice {
        from: ProfileId,
        data: String,
    },

    /// The recipient created or joined this room.
    RoomEntered {
        room: CoopRoomView,
        created: bool,
    },
    /// The whole member list, in answer to a request or pushed on a change.
    RoomMembers {
        room: CoopRoomView,
        watch: bool,
    },
    /// The room's options, in answer to a request or pushed on a change.
    RoomOptions {
        room: CoopRoomView,
        reply: bool,
    },
    RoomList(Vec<CoopRoomView>),
    /// The room's owner left, and with it the room.
    RoomBrokenUp,
    /// The room's owner sent these entries to matching. An entry whose index
    /// is not here stays in the room.
    RoomToMatching {
        indices: Vec<u8>,
    },
    /// The level screen's lines for the asker's last co-op match, empty when
    /// it has played none.
    LevelResult(Vec<CoopLevelLine>),
    /// The co-op main menu's facts about the asker.
    MainMenu {
        owns_clan: bool,
    },
    Refused {
        request: CoopRequest,
        reason: Reject,
    },
}
