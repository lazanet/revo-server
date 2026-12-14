//! A session room: a community's (or a circle of friends') waiting room for a
//! match, as the World keeps it and the views of it the World answers with.
//! How one is run is in `crate::world::session_rooms`.
//!
//! PES 2013 calls this a session. What its client sends and reads is in
//! `docs/pes2013-live-commands.md` ("Sessions", and "Session rooms, read
//! 2026-10-02"). In short, OBSERVED from the client: a player opens or joins
//! one for a community and a kind of match and is told the room's id and its
//! owner; every member keeps a watch on the member list; the owner starts it
//! once two or more are in; every member is then told it started, says it is
//! ready, and is told when everyone is.
//!
//! What follows is read from the client and partly OBSERVED live (two retail
//! clients, 2026-10-02; `docs/pes2013-match-entry.md`, section 5). Once
//! everyone is ready each client shows the session's own match screen (the
//! session scene, "Community Match" with the two members' record against each
//! other), not a lobby room: it sends no `CMD_JOIN_ROOM` and no lobby request.
//! Start Match there sends `CMD_ENTRY_GAME entry=TRUE` from the session's
//! game object, and the screen leaves for the match only when the session's
//! state, pushed as `CMD_WATCH_ROOMSTATE_SESSION` `StateChanged`, is `SETENV`.
//! The lobby room path's entry gate and its `CMD_WATCH_ENTRY_GAME` are not on
//! this path at all.
//!
//! A session room is a room of a lobby, held for its members while they wait,
//! the way a quick match pairing holds a room for the two it paired. Once
//! everyone is ready its members are seated in the room as well, so that the
//! match after `SETENV` is kept and recorded through the ordinary room path,
//! while the session goes on answering its members in its own terms. That the
//! server keeps it so is CHOSEN: the client names the room by the session's
//! id and never asks for a lobby.

use crate::ids::{MatchId, ProfileId, RoomId};
use crate::model::{PeerAddresses, Profile, Side};

/// The kind of match a session room is for. OBSERVED: PES 2013's
/// `session_kind` table (`FREE_MATCH_1VS1`, `TEAM_FREE_MATCH`,
/// `TEAM_RANK_MATCH`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionKind {
    /// "1 VS 1 Session": a community match, or a friendly match between
    /// friends.
    FreeMatch1v1,
    /// "Multi-player Free Match": members on both sides, each choosing its
    /// side, each controlling one player (the client's help text).
    TeamFreeMatch,
    /// "Inter Community Match": the members form one team, all at home, and
    /// are matched against another community's (`CMD_START_WIDGET_MATCHING`).
    TeamRankMatch,
}

impl SessionKind {
    /// The most members a room of this kind holds. OBSERVED: the client
    /// refuses a member list longer than this (`0x55b630`: two, eight for a
    /// team free match, four for a team-rank match).
    pub const fn capacity(self) -> u8 {
        match self {
            SessionKind::FreeMatch1v1 => 2,
            SessionKind::TeamFreeMatch => 8,
            SessionKind::TeamRankMatch => 4,
        }
    }
}

/// What a session room is opened for: who may meet in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SessionKey {
    pub kind: SessionKind,
    /// A circle of friends (`FRIEND_SESSION`) rather than a community
    /// (`COMMU_SESSION`).
    pub friends: bool,
    /// The community, as the client numbers it: a World group, or a home
    /// city's Open Community. Zero for friends.
    pub community: i64,
}

/// What a match played in a started session room was, carried on its result
/// ([`crate::command::Message::MatchResult`]) for a title that keeps
/// per-community counts of each kind of match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionMatch {
    pub key: SessionKey,
    /// The stored match; `None` when nothing was recorded (a match never
    /// played, or a side nobody named).
    pub recorded: Option<MatchId>,
    /// Every member, with the side the member list shows it on, side leaders
    /// included. For an Inter Community Match, the paired team's members too,
    /// on the away side.
    pub sides: Vec<(ProfileId, Side)>,
    /// The other team's session, for an Inter Community Match: two
    /// `TEAM_RANK_MATCH` sessions paired by the team-rank matching, this one
    /// at home and that one away (`crate::world::session_rooms`). `None` for
    /// any other match.
    pub opponent: Option<SessionKey>,
}

/// The least members a session room starts with. OBSERVED: the owner's start
/// is refused by its own client below two (`0x535a00`, `0xb50bb0`), and so is
/// the match below two (`0x539650`).
pub const MIN_MEMBERS: usize = 2;

/// Where a session room stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionPhase {
    /// Members come and go; the owner may start it.
    #[default]
    Waiting,
    /// Started: members are saying they are ready.
    Starting,
    /// Everyone was ready: the members are seated in the room, and each
    /// member's Start Match enters it. Once every member has entered, the
    /// match is set up ([`SessionRoomUpdate::MatchSetup`]).
    Started,
}

/// One member as every member is shown it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionMember {
    pub profile: Profile,
    pub addresses: PeerAddresses,
    pub side: Side,
    pub owner: bool,
}

/// The request a refusal answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionRequest {
    Join,
    Members,
    Start,
    Ready,
}

/// Why a session request was refused. Its own type rather than
/// [`crate::command::Reject`], because only the key-value era has session
/// rooms and every dialect's refusal table would otherwise have to name these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionRefusal {
    /// The player is already in a room or a session room.
    AlreadyInRoom,
    /// The player is in no session room.
    NotInSession,
    /// Only the owner may start it.
    NotOwner,
    /// Fewer than [`MIN_MEMBERS`].
    TooFewMembers,
    /// Started already, or not started when it has to be.
    WrongPhase,
    /// No player chosen, or no lobby of the player's title to hold the room.
    Unavailable,
}

/// How a session room stands, told to whoever it concerns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionRoomUpdate {
    /// The sender is in `room`, which `owner` owns. Answers
    /// [`crate::command::Command::JoinSessionRoom`].
    Joined { room: RoomId, owner: ProfileId },
    /// The members, sent to the one who asked and again to every member
    /// whenever they change. `left` names who is no longer among them, for
    /// a client that keeps the list and removes only what it is told to.
    Members {
        room: RoomId,
        members: Vec<SessionMember>,
        left: Vec<ProfileId>,
    },
    /// The owner left and `owner` owns the room now. Sent to every member
    /// left.
    OwnerChanged { owner: ProfileId },
    /// The owner's start was taken. Answers
    /// [`crate::command::Command::StartSessionRoom`].
    StartAccepted,
    /// The room started: sent to every member.
    Started,
    /// The sender's ready was taken. Answers
    /// [`crate::command::Command::ReadySessionRoom`].
    ReadyAccepted,
    /// Everyone is ready: sent to every member.
    AllReady,
    /// Every member entered the match (Start Match, `CMD_ENTRY_GAME
    /// entry=TRUE`): sent to every member, whose session screen leaves for
    /// the match on it. PES 2013 renders it as the session state `SETENV`.
    MatchSetup,
    /// The member's match is over and it is going back to the session's
    /// screen (it sent `CMD_LEAVE_GAME`): sent to that member, so the screen
    /// waits for the next Start Match instead of setting the match up again.
    /// PES 2013 renders it as the session state `ROOM_MENU_WAITING`.
    MatchOver,
    /// The sender left its session room (it sent the leave a room is left
    /// with).
    Left,
    Refused {
        request: SessionRequest,
        reason: SessionRefusal,
    },
}
