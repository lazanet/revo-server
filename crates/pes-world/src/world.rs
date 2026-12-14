//! The authoritative state machine.
//!
//! Synchronous, owns all live state, performs no I/O and never awaits. Commands go
//! in, effects and events come out. That shape is what makes it testable at memory
//! speed and deterministically replayable against a recorded session.
//!
//! It is also deliberately shard-scoped: a `World` owns the set of lobbies it was
//! constructed with, not "all lobbies". Running several is then a configuration
//! change rather than a rewrite. See `docs/pes-identity-pes5-and-scaling.md`.

use std::collections::HashMap;

use crate::command::{
    Command, Event, FriendFailure, GroupInviteOutcome, Message, NoticeChannel, Operation, Outcome,
    PlayerQuery, ReadyState, Reject, SideAssignment,
};
use crate::groups::{GroupError, GroupRole, Groups};
use crate::ids::{ConnId, GroupId, LobbyId, MatchId, ProfileId, RoomId, UserId};
use crate::model::RejectList;
use crate::model::{
    Account, ChatMessage, GroupMember, GroupSummary, LobbySummary, MatchPhase, MatchState,
    Matchmaker, Name, Participation, PeerAddresses, PeerRecord, Profile, QuickMatchCriteria,
    RelayPolicy, RoomDetail, RoomOccupant, SameLengthMatchmaker, Side, SocialEntry, PROFILE_SLOTS,
};
use crate::social::{SocialError, SocialGraph};
use pes_proto::Title;

mod cups;
mod group_lobby;
mod group_panel;
mod lag_pin;
mod lobby_admin;
mod match_admin;
pub use group_panel::{GroupBoard, GroupBoardMember, GroupBoardRow, PanelGroupAction};
pub use lag_pin::{LagPolicy, PIN_WINDOW_SECS};
pub use lobby_admin::{LobbyEdit, LobbyRow};
pub use match_admin::{rescored, rescored_with_regular, MatchEdit};
mod public_board;
pub use public_board::{PublicLobby, PublicMatch, PublicRoom, PUBLIC_CHAT_LINES};
pub use session_rooms::{is_phantom, PHANTOM_NAME, PHANTOM_PID_BASE};
mod quickmatch_ops;
mod records_ops;
mod room_invites;
mod room_relay;
mod social_ops;

/// Scrollback retained per lobby, matching the recorded session.
pub const CHAT_SCROLLBACK: usize = 50;

/// Seconds after a fixed-binary player enters a lobby (or comes back to it
/// from a room or a challenge) before its chat history is replayed
/// (inferred).
pub const HISTORY_REPLAY_DELAY_SECS: i64 = 3;

/// How long a lobby chat line is kept for replay (inferred: five days).
pub const HISTORY_MAX_AGE_SECS: i64 = 5 * 86_400;
/// Longest chat message accepted. Longer messages are refused, not truncated.
pub const MAX_CHAT_LEN: usize = 128;
/// Longest room name accepted.
pub const MAX_ROOM_NAME_LEN: usize = 32;
/// Longest room name accepted in a fixed-binary lobby, whose room record
/// carries a 64-byte name (observed, a captured PES6 room record).
pub const MAX_FIXED_ROOM_NAME_LEN: usize = 64;

// Free text a client sends and every other client is then shown or sent. The
// World keeps each in memory and storage keeps it for good, so each is capped,
// by truncation at a character boundary because every one of these requests
// is answered with success on the wire and a refusal would be a new failure
// for a client that sent something merely long. **Chosen**, all of them: none
// of these limits has been read out of a client. Each is well above anything a
// client's own entry screen lets a player type.

/// A room's password.
pub const MAX_ROOM_PASSWORD_LEN: usize = 32;
/// A profile's comment.
pub const MAX_COMMENT_LEN: usize = 256;

/// The most of a PES 2009 profile card the World keeps. The client's card is
/// 28 bytes (READ, `pes2009.exe` 0xd09330); the limit leaves room for a
/// longer one without letting a client store an unbounded blob (chosen).
pub const MAX_PROFILE_CARD_LEN: usize = 64;
/// A group's comment or recruiting note.
pub const MAX_GROUP_COMMENT_LEN: usize = 512;
/// Each of a public profile's texts.
pub const MAX_PUBLIC_PROFILE_TEXT_LEN: usize = 512;
/// A mail's subject.
pub const MAX_MAIL_SUBJECT_LEN: usize = 128;
/// A mail's body.
pub const MAX_MAIL_BODY_LEN: usize = 2048;
/// A notice's payload. The observed ones are a pid list and a
/// `START:pid=...;time=...;` line.
pub const MAX_NOTICE_DATA_LEN: usize = 1024;

/// Announcements of one room the lobby hears per [`ANNOUNCE_WINDOW_MS`].
pub const ANNOUNCE_BURST: u32 = 5;
/// See [`ANNOUNCE_BURST`].
pub const ANNOUNCE_WINDOW_MS: u64 = 5_000;

/// Most entries one ranking page carries.
pub const MAX_RANKING_PAGE: u32 = 100;

/// `text` cut to at most `max` bytes, at a character boundary.
pub fn capped(mut text: String, max: usize) -> String {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

fn capped_password(password: Option<String>) -> Option<String> {
    password.map(|p| capped(p, MAX_ROOM_PASSWORD_LEN))
}
mod clans;
mod competition_reports;
mod competitions;
mod coop_ops;
mod member_challenge_ops;
mod session_rooms;
mod teamrank;

/// Translate a group error into the refusal the client is told about.
fn group_reject(e: GroupError) -> Reject {
    match e {
        GroupError::NoSuchGroup => Reject::NoSuchGroup,
        GroupError::AlreadyInGroup => Reject::AlreadyInGroup,
        GroupError::NotInGroup => Reject::NotInGroup,
        GroupError::NotLeader => Reject::NotLeader,
        GroupError::NotPermitted => Reject::NotPermitted,
        GroupError::GroupFull => Reject::GroupFull,
        GroupError::NameTaken => Reject::GroupNameTaken,
        GroupError::NameTooLong => Reject::NameTooLong,
        GroupError::NoSuchRequest => Reject::NoSuchRequest,
        GroupError::RequestPending => Reject::RequestPending,
        GroupError::Banned => Reject::BannedFromGroup,
        GroupError::LeaderMustHandOver => Reject::LeaderMustHandOver,
        GroupError::Self_ => Reject::CannotTargetSelf,
    }
}

/// Translate a graph error into the refusal the client is told about.
fn social_reject(e: SocialError) -> Reject {
    match e {
        SocialError::OwnListFull | SocialError::TheirListFull => Reject::FriendListFull,
        SocialError::AlreadyFriends => Reject::AlreadyFriends,
        SocialError::NotFriends => Reject::NotFriends,
        SocialError::AlreadyBlocked => Reject::AlreadyBlocked,
        SocialError::NotBlocked => Reject::NotBlocked,
        SocialError::Self_ => Reject::CannotTargetSelf,
        SocialError::NoSuchRequest => Reject::NoSuchRequest,
        SocialError::RequestPending => Reject::RequestPending,
        SocialError::NotFollowing => Reject::NotFollowing,
    }
}

/// Name given to a room quick match opens.
///
/// No known server names one. The searcher's own
/// name is used, truncated to the same limit a typed name gets, so the room is
/// recognisable in the list and indistinguishable from one somebody made by hand.
pub fn quick_match_room_name(player: &str) -> String {
    let mut name = player.to_string();
    if name.len() > MAX_ROOM_NAME_LEN {
        let mut end = MAX_ROOM_NAME_LEN;
        while end > 0 && !name.is_char_boundary(end) {
            end -= 1;
        }
        name.truncate(end);
    }
    name
}

/// Players a quick match room is held for, unless its search says otherwise
/// ([`QuickMatchCriteria::seats`]).
///
/// Two, because quick match is one against one. A room reserved by a search is
/// an ordinary room in every other way, so anyone browsing the list can still
/// join it and fill the other two slots as a spectator.
pub const QUICK_MATCH_SEATS: usize = 2;

fn quick_match_seats(room: &Room) -> usize {
    room.quick_match.map_or(QUICK_MATCH_SEATS, |c| c.seats())
}
/// Results a player search returns at most.
///
/// Fifty: the PES6 client keeps fifty hits (READ, `0xb6bde0`, `cmp $0x32`;
/// PES5 keeps a hundred, `0x83b8c0`). An unbounded list on a common substring
/// would be a large broadcast triggered by one packet.
pub const MAX_SEARCH_RESULTS: usize = 50;

/// Seconds after the owner cancels a player's participation (`0x4380`) in
/// which the player may not take part again (inferred).
pub const PARTICIPATION_LOCKOUT_SECS: i64 = 10;

/// Room rules a deployment chooses (`[rooms]`). Every default is the
/// behaviour this server had before the rule existed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RoomRules {
    /// A PES5-family match time (`0x4364`) from any occupant is applied, not
    /// only the owner's.
    pub match_time_from_anyone: bool,
    /// Refuse a room whose name another room in the lobby already has (`true`)
    /// or allow it (`false`); unset keeps each title's own rule
    /// (`pes_proto::TitleSpec::unique_room_names`).
    pub unique_names: Option<bool>,
    /// What a lag-out during a match does. See [`LagPolicy`].
    pub lag_policy: LagPolicy,
    /// Real seconds per game minute of the room's match length, counted from
    /// kickoff, that a PES5-family match must have run before the clock alone
    /// may call a `0x432a` exit one from a finished match (the fallback when
    /// the other player's behaviour does not settle it, see
    /// [`RoomRules::exit_grace_secs`]). Zero turns the clock fallback off.
    /// OBSERVED: a 10-minute quick match played to full time took 1125 real
    /// seconds under load (half time, intro and a clock slower than real
    /// time all count); a full match at normal speed is at least about 12
    /// real minutes. 90 (900 s for 10 minutes) is CHOSEN to sit between the
    /// two, so a player quitting at half the real match is never credited.
    pub full_time_secs_per_minute: u32,
    /// Seconds the World waits, after the first player of a running
    /// PES5-family match leaves through `0x432a`, for the other player to
    /// settle how the match ended: leaving too ends it as played, a `0x4370`
    /// abnormal report or a dropped connection makes the first leaver a
    /// walkout. When neither comes, the clock fallback decides. Zero turns the
    /// wait off and decides at once by the clock. CHOSEN: 60.
    pub exit_grace_secs: u32,
    /// The match length, in minutes, a new lobby room starts with until its
    /// owner sets one. 10 in the recorded session.
    pub default_match_minutes: u8,
    /// Drop a goal reported while no period is being played (match states 0,
    /// 2, 4, 6, 8 and 10 and above: before kickoff, half time, the breaks
    /// before and inside extra time, before penalties, after the end). Off counts it in the period the state
    /// names.
    pub ignore_goals_between_periods: bool,
    /// Answer every PES5-family match time (`0x4364`) with success, a
    /// refused one too (nothing changes), and send the room's update to the
    /// sender as well. Off answers a refusal with its error code and leaves the sender
    /// out of the update.
    pub match_time_always_ok: bool,
}

impl Default for RoomRules {
    fn default() -> Self {
        Self {
            match_time_from_anyone: false,
            unique_names: None,
            lag_policy: LagPolicy::default(),
            full_time_secs_per_minute: DEFAULT_FULL_TIME_SECS_PER_MINUTE,
            exit_grace_secs: DEFAULT_EXIT_GRACE_SECS,
            default_match_minutes: crate::model::DEFAULT_MATCH_MINUTES,
            ignore_goals_between_periods: false,
            match_time_always_ok: false,
        }
    }
}

/// Default for [`RoomRules::full_time_secs_per_minute`] (chosen).
pub const DEFAULT_FULL_TIME_SECS_PER_MINUTE: u32 = 90;

/// How long a key-value client's forfeit report waits for the server to see
/// the other side's connection drop before the match is called a no contest
/// (CHOSEN; the TCP close of a crashed client arrives within a second or two).
const FORFEIT_GRACE_SECS: i64 = 10;

/// Default for [`RoomRules::exit_grace_secs`] (chosen).
pub const DEFAULT_EXIT_GRACE_SECS: u32 = 60;

/// Per-lobby switches a deployment sets beside its lobby list.
///
/// Kept apart from [`LobbyConfig`] so a lobby with nothing to say takes the
/// defaults. See [`World::set_lobby_flags`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LobbyFlags {
    /// Whether two players' roster hashes are compared before they play in
    /// this lobby's rooms, where the deployment compares them at all.
    pub check_roster_hash: bool,
    /// Whether this lobby's matches are shown on the public stats pages.
    pub show_matches: bool,
    /// Whether lobby chat and other rooms' records skip players in a match
    /// being played (`true`), or reach everyone in the lobby (`false`, the
    /// default).
    pub quiet_in_match: bool,
    /// The continents whose players may enter, one bit each
    /// ([`continent_bit`]); zero admits everyone. A player whose continent
    /// is not known is admitted (chosen).
    pub continents: u8,
    /// Whether this lobby's matches are ranked. `false` is a training lobby:
    /// its matches are recorded and shown, and count toward no record,
    /// rating or ladder, as a PES 2009 friendly room's do.
    pub ranked: bool,
}

/// The bit a continent code (`AF`, `AN`, `AS`, `EU`, `NA`, `OC`, `SA`) has in
/// [`LobbyFlags::continents`].
pub fn continent_bit(code: &str) -> Option<u8> {
    let i = ["AF", "AN", "AS", "EU", "NA", "OC", "SA"]
        .iter()
        .position(|c| c.eq_ignore_ascii_case(code))?;
    Some(1 << i)
}

impl Default for LobbyFlags {
    fn default() -> Self {
        Self {
            check_roster_hash: true,
            show_matches: true,
            quiet_in_match: false,
            continents: 0,
            ranked: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LobbyConfig {
    pub id: LobbyId,
    pub name: String,
    pub capacity: u16,
    pub max_rooms: usize,
    /// Which title this lobby serves.
    ///
    /// Players of different titles cannot play each other: different binaries,
    /// different netcode, no interoperability. A lobby therefore belongs to one
    /// title, and a player never sees another title's lobbies, because joining
    /// one could only fail.
    pub title: Title,
    /// Type code sent to clients in the lobby list.
    ///
    /// Observed values from the recorded session: `0x5f` for an ordinary lobby,
    /// `0x01` for one restricted by game type, `0x20` for one that records no
    /// statistics. The full encoding is not mapped, so this is carried through
    /// rather than modelled.
    pub type_code: u8,
}

/// Type code of an ordinary lobby.
pub const LOBBY_TYPE_DEFAULT: u8 = 0x5f;

/// Per-connection session state.
#[derive(Debug)]
struct Session {
    /// Which title this connection speaks, fixed by the port it arrived on.
    title: Title,
    /// When the room's owner last cancelled this player's participation
    /// (`0x4380`), as [`World::now`] read then; cleared on entering a room.
    participation_cancelled_at: Option<i64>,
    /// The address the connection came from, as the listener saw it.
    peer: Option<std::net::IpAddr>,
    /// The continent the connection's address is on, as a
    /// [`continent_bit`], where the server has a table for it.
    continent: Option<u8>,
    /// The game language a PES5-family client reported with its lobby list
    /// request ([`Command::ListLobbiesAs`]).
    language: Option<u8>,
    account: Option<Account>,
    profiles: Vec<Profile>,
    active: Option<ProfileId>,
    lobby: Option<LobbyId>,
    room: Option<RoomId>,
    addresses: PeerAddresses,
    participation: Participation,
    /// A fixed-binary lobby whose chat history this connection is owed, and
    /// when ([`World::now`] seconds): [`HISTORY_REPLAY_DELAY_SECS`] after it
    /// enters the lobby, leaves a room others stay in, has a challenge
    /// accepted or starts a match, or at its next player list in the lobby,
    /// whichever comes first (inferred).
    history_due: Option<(LobbyId, i64)>,
    /// The roster hash this connection's login carried, when it had one.
    roster: Option<[u8; 16]>,
    /// The `(entry_check_sum, param_check_sum)` a key-value era client last
    /// reported on `CMD_CHECK_CHEAT`; its `dlc_version` goes to `build`.
    checksums: Option<(String, String)>,
    /// The `(patch_version, dlc_version)` the client's `CMD_LOGIN` carried, or
    /// the `dlc_version` of its `CMD_CHECK_CHEAT` when that is all it sent
    /// (the patch part is then empty and not compared). Compared only under
    /// `set_version_comparison`.
    build: Option<(String, String)>,
    /// Barred from ranked quick match by the reference-digest check
    /// (`Command::ReportChecksums::ranked_barred`).
    ranked_barred: bool,
    /// The connection's latest quick match search came by
    /// [`Command::LegacyQuickMatch`], so its quick match messages are wrapped
    /// in [`Message::LegacyQuickMatch`]. Set by each search, kept through its
    /// cancel and result requests.
    legacy_quick_match: bool,
    /// Whether the player asked to watch the room's match (`Command::Spectate`).
    /// Cleared on leaving the room.
    watching: bool,
    /// The room a quick match search is holding for this connection.
    ///
    /// A reservation, not a membership: the client is told the id and joins
    /// through the ordinary path. Keeping the two separate is what stops quick
    /// match from needing any join rules of its own.
    quick_match: Option<RoomId>,
    /// A room the World moved this connection out of without telling it,
    /// into a competition tie's room. The client still leaves the old room
    /// itself afterwards, with a request that names no room, and that leave
    /// is the old room's, not the tie's (OBSERVED 2026-10-06, PES 2013: a
    /// qualifier's `CMD_LEAVE_ROOM` after its last qualifying match took it
    /// out of the final's room, and the final never started).
    moved_from: Option<RoomId>,
}

impl Default for Participation {
    /// Nobody participates until they say so.
    ///
    /// The recorded session keeps a separate participant list that a room
    /// occupant joins by toggling, and a match observed running with that list
    /// empty. Participation is therefore independent of playing: sides come from
    /// the player-settings command instead.
    fn default() -> Self {
        Participation::Spectating
    }
}

impl Default for Session {
    fn default() -> Self {
        Self {
            title: Title::Pes6,
            account: None,
            profiles: Vec::new(),
            active: None,
            lobby: None,
            room: None,
            addresses: PeerAddresses::default(),
            participation: Participation::default(),
            history_due: None,
            roster: None,
            checksums: None,
            build: None,
            ranked_barred: false,
            legacy_quick_match: false,
            watching: false,
            quick_match: None,
            moved_from: None,
            participation_cancelled_at: None,
            peer: None,
            language: None,
            continent: None,
        }
    }
}

impl Session {
    fn active_profile(&self) -> Option<&Profile> {
        let id = self.active?;
        self.profiles.iter().find(|p| p.id == id)
    }
}

/// One player online, as [`World::online_players`] lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlinePlayer {
    pub profile: ProfileId,
    /// For an admin panel to target with `Command::AdminKickConn`: this one
    /// row, not the whole account.
    pub conn: ConnId,
    /// For `Command::AdminDisconnectAccount`. `None` on a fixed-binary
    /// connection that has not authenticated an account yet (a `Session`
    /// with a profile but no `account` should not occur in practice, since
    /// a profile comes from an authenticated one, but this stays optional
    /// rather than asserting it).
    pub account: Option<UserId>,
    pub title: pes_proto::Title,
    pub name: String,
    pub lobby: Option<String>,
    pub room: Option<String>,
    /// In a match being played.
    pub playing: bool,
    /// The address the connection came from, where the listener said.
    pub address: Option<std::net::IpAddr>,
}

/// One room, as [`World::room_board`] lists them for an operator's view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomSummary {
    pub title: pes_proto::Title,
    pub lobby: LobbyId,
    pub lobby_name: String,
    pub room: RoomId,
    pub name: String,
    pub occupants: Vec<String>,
    pub phase: MatchPhase,
    pub score: crate::model::Score,
    /// The first byte of the room's last game settings (`0x436c`); `None`
    /// before any have been reported.
    pub match_time: Option<u8>,
    /// The match clock and state as last reported.
    pub clock: u8,
    pub state: u8,
}

/// Profile-data key prefix a fixed-binary settings blob is saved under,
/// followed by its slot.
pub const SETTINGS_DATA_KEY: &str = "fixed_settings_";

/// Profile-data key a fixed-binary profile's comment and favourites are saved
/// under.
pub const PROFILE_EXTRAS_KEY: &str = "fixed_profile";

/// Who a room announcement reaches inside the lobby. See
/// [`World::on_announce_room`].
#[derive(Clone, Copy)]
enum Reach {
    /// The lobby except the room's occupants.
    OutsideRoom,
    /// The lobby except the requester.
    ExceptRequester,
    /// The whole lobby, the room's occupants included.
    Everyone,
}

/// A `0x432a` exit from a running match that is not yet known to be a
/// walkout or a finished match's departure.
#[derive(Debug, Clone, Copy)]
struct PendingExit {
    conn: ConnId,
    profile: ProfileId,
    at: i64,
}

#[derive(Debug)]
struct Room {
    /// A quick match room that has made its pairing. It is never offered to
    /// another searcher: its holders were already told who they play.
    paired: bool,
    id: RoomId,
    name: String,
    password: Option<String>,
    /// Admits only the players in `invited` (and the owner). Off for every
    /// room a client creates today.
    invite_only: bool,
    /// Players the room's members invited by name (`Command::InviteToRoom`).
    /// An invited player enters an invite-only room without its password.
    invited: Vec<ProfileId>,
    capacity: u8,
    occupants: Vec<ConnId>,
    /// Who the room was handed to, when that is not its first occupant.
    /// Ignored once they leave, which hands the room to the first occupant
    /// again. Kept apart from `occupants` because an occupant's position in
    /// the room is its index there, and handing a room over does not move
    /// anybody (inferred: an owner is kept apart from the player list).
    owner: Option<ConnId>,
    /// Who started the match in progress, for the room record's
    /// match-starter flag.
    match_starter: Option<ConnId>,
    /// When the match in progress kicked off, as [`World::now`] read then;
    /// zero before kickoff.
    kicked_off_at: i64,
    /// The first byte of the last game settings (`0x436c`), the match time,
    /// which a joiner is told on `0x4321`.
    match_time: Option<u8>,
    /// The last settings body a player set (`0x436c`), whole, for a player
    /// who asks for the room again mid-match (`0x4345`).
    settings: Option<Vec<u8>>,
    /// A lagged match waiting for its codes, under [`LagPolicy::Pin`].
    lag_check: Option<lag_pin::LagCheck>,
    /// How each player left the match in progress (PES5's `0x4370`): `true`
    /// for an abnormal exit.
    exits: Vec<(ConnId, bool)>,
    /// The first player of a PES5-family match to leave through `0x432a`,
    /// while the match stays open for the other player to settle it.
    pending_exit: Option<PendingExit>,
    /// Connections that have marked themselves ready.
    ready: Vec<ConnId>,
    /// A challenge waiting on this room's owner.
    ///
    /// The PES5 flow only. At most one: the recorded session keeps it on the owner's
    /// connection, so a second challenger would overwrite the first and the
    /// owner would answer a request that was no longer the one on screen.
    challenger: Option<ConnId>,
    /// Match length in minutes, set by the room's owner.
    match_minutes: u8,
    /// See [`Command::SetRoomOptions`].
    client_options: Vec<u8>,
    /// A Friendly Match room: its matches are recorded unranked. See
    /// [`Command::SetRoomOptions`].
    friendly: bool,
    match_state: MatchState,
    /// Identifier of the match in progress, if any.
    match_id: Option<MatchId>,
    /// The search criteria this room was opened for, if quick match opened it.
    ///
    /// Present means later searchers may be steered here. A room created by hand
    /// is never a quick match target, because its owner did not ask for one.
    quick_match: Option<QuickMatchCriteria>,
    /// Connections a search is holding a seat for.
    ///
    /// At most the search's seat count ([`QuickMatchCriteria::seats`]). Held separately from `occupants` because a
    /// reservation exists before the client joins, and the room must not be
    /// swept away as empty in between.
    reserved: Vec<ConnId>,
    /// Members' reports of whether they reached the others, until all are in.
    /// See [`Command::ReportMatchCheck`].
    checks: Vec<(ConnId, bool)>,
    /// The key-value match this room last recorded, until the next reports
    /// its sides. A report that arrives after the result, such as the teams
    /// PES 2021 repeats in `CMD_SEND_GAME_RESULT`, is applied to it.
    recorded: Option<MatchId>,
    /// Who has entered a key-value-era match in this room (`CMD_ENTRY_GAME`),
    /// and whether they have entered again since the last result. A player who
    /// has played here must enter again before a new match can name them; see
    /// [`World::apply_match_report`].
    entries: Vec<(ConnId, bool)>,
    /// Whether the current key-value match has started: a period or a goal
    /// was reported. Its sides are fixed from then until its result.
    kicked_off: bool,
    /// The goals of the current key-value match already counted from a
    /// [`MatchReport::GoalAt`], so a second report of one is not.
    goals_counted: Vec<(Side, u32)>,
    /// What the lobby was last told about this room, and when the current
    /// window of announcements opened and how many it has had. See
    /// [`World::on_announce_room`].
    announced: Option<RoomDetail>,
    announce_window: (u64, u32),
    /// What the last fixed-binary match here did to each of its players, for
    /// every occupant who returns to the match menu after it
    /// (`Message::MatchExited`). Cleared when the next match starts.
    last_result: Vec<crate::standings::ResultLine>,
    /// The key-value result this room's last match was given, for a client
    /// that asks for it again.
    result_sent: Option<Message>,
    /// The match in progress was started by the room's owner from the room
    /// (`Command::BeginRoomMatch`), so its players come back to the room after
    /// it. See [`MatchState::returning`].
    room_match: bool,
    /// When a room match's last player was back, the time from which the
    /// room waits again. See [`World::returned_to_room`].
    waits_at: Option<i64>,
}

#[derive(Debug)]
struct Lobby {
    config: LobbyConfig,
    occupants: Vec<ConnId>,
    rooms: Vec<Room>,
    next_room_id: i32,
    /// The lobby's chat history, oldest first, at most [`CHAT_SCROLLBACK`]
    /// lines: lobby lines, private lines and the server's own lines.
    history: Vec<HistoryLine>,
    /// Rooms searching for a team-rank match, first searcher first. See
    /// `crate::world::teamrank`.
    team_searches: Vec<RoomId>,
    /// The session rooms held in this lobby. See
    /// `crate::world::session_rooms`.
    session_rooms: Vec<session_rooms::SessionRoom>,
    /// The group this lobby belongs to, for the lobby a community keeps for
    /// its members' rooms. See `crate::world::group_lobby`.
    group: Option<GroupId>,
}

/// One line of a lobby's chat history.
#[derive(Debug, Clone)]
struct HistoryLine {
    line: ChatMessage,
    /// When it was posted, as [`World::now`] read then.
    at: i64,
    /// A private line's sender and target, the only two it is replayed to.
    between: Option<(ProfileId, ProfileId)>,
    /// Accounts the sender had on its block list when it spoke: a replay does
    /// not show the line to them, as the live line did not reach them.
    hidden_from: Vec<UserId>,
}

impl Lobby {
    /// The lines anyone in the lobby may be shown again.
    fn scrollback(&self) -> Vec<ChatMessage> {
        self.history
            .iter()
            .filter(|h| h.between.is_none())
            .map(|h| h.line.clone())
            .collect()
    }

    fn remember(&mut self, line: HistoryLine) {
        self.history.push(line);
        // Bounded: a lobby that has been up for weeks must not accumulate
        // lines without limit.
        let excess = self.history.len().saturating_sub(CHAT_SCROLLBACK);
        if excess > 0 {
            self.history.drain(..excess);
        }
    }

    fn summary(&self) -> LobbySummary {
        LobbySummary {
            id: self.config.id,
            name: self.config.name.clone(),
            occupants: self.occupants.len() as u16,
            capacity: self.config.capacity,
            type_code: self.config.type_code,
        }
    }

    fn room(&self, id: RoomId) -> Option<&Room> {
        self.rooms.iter().find(|r| r.id == id)
    }

    fn room_mut(&mut self, id: RoomId) -> Option<&mut Room> {
        self.rooms.iter_mut().find(|r| r.id == id)
    }
}

/// How long two accounts whose pairing failed its connection check are kept
/// apart. Chosen: without it the pair that cannot connect is paired again at
/// once, round after round (observed, 132 rounds in one PES 2017 session),
/// and long enough that either can meet somebody else first.
const REPAIR_AFTER_SECS: i64 = 120;

/// The most players a room holds: two a side (chosen, the most any title
/// in this family seats).
const ROOM_CAPACITY: u8 = 4;

/// One shard of authoritative state.
#[derive(Debug)]
pub struct World {
    /// Every profile name in use, upper-cased.
    ///
    /// Names are unique across the deployment, so creating one has to check
    /// against every name ever used rather than against online players. Held in
    /// memory so the check stays synchronous: the World does no I/O, and a
    /// round trip to storage on the profile-creation path would be the first
    /// exception to that.
    ///
    /// At a hundred thousand accounts this is a few megabytes, which is
    /// affordable against the budget in `docs/architecture-review.md`.
    /// Case-insensitive, as a unique index under MySQL's default collation is
    /// (inferred).
    taken_names: std::collections::HashSet<String>,
    /// Next profile id to hand out.
    ///
    /// Allocated here rather than by the database, because the World is
    /// synchronous and storage is write-behind: it cannot wait for an
    /// autoincrement. A deployment resuming from storage seeds this past the
    /// highest id it holds.
    next_profile_id: i32,
    lobbies: Vec<Lobby>,
    /// The connection whose leave-room command is being applied, so the
    /// walkout rule can tell a player leaving from one whose connection
    /// dropped.
    leaving: Option<ConnId>,
    /// Per-lobby switches; see [`LobbyFlags`].
    lobby_flags: HashMap<LobbyId, LobbyFlags>,
    /// Every cup an operator opened. See [`crate::cup`].
    cups: Vec<crate::cup::Cup>,
    sessions: HashMap<ConnId, Session>,
    /// The time, as Unix seconds, given by whoever drives the World before
    /// each turn ([`World::set_now`]); zero when nobody does. The World reads
    /// no clock of its own.
    /// What a match becomes when a player disconnects in the middle of it.
    disconnect_policy: crate::model::DisconnectPolicy,
    /// Whether two players must have the same roster hash to play each other
    /// (inferred).
    compare_roster: bool,
    /// Whether two players must have agreeing `CMD_CHECK_CHEAT` checksums to
    /// play each other. Off by default, mirroring `compare_roster`.
    compare_checksums: bool,
    /// Whether two players must have reported the same game version and Data
    /// Pack to play each other. Off by default.
    compare_versions: bool,
    /// Whether a match is relayed automatically when a participant's reported
    /// NAT type says it cannot hole-punch, on top of the account's own
    /// [`RelayPolicy`]. See [`World::room_is_relayed`].
    relay_auto_by_nat_type: bool,
    /// Pairs of accounts whose last pairing failed its connection check,
    /// with when, in seconds. Not paired again for `repair_after_secs`.
    failed_pairs: Vec<(UserId, UserId, i64)>,
    /// How long a failed pair is kept apart, in seconds. See
    /// [`World::set_repair_after_secs`].
    repair_after_secs: i64,
    /// Profiles are sent without their record: no points, rating or
    /// counts (inferred).
    /// Whether uploaded settings are kept and handed back (inferred).
    store_settings: bool,
    hide_stats: bool,
    /// Relay chat lines that are empty or all spaces (`[chat] relay_empty_lines`).
    relay_empty_chat: bool,
    /// Drop lobby and room lines starting `!` or `#` that no command took
    /// (`[chat] swallow_commands`).
    swallow_commands: bool,
    /// The fewest characters a partial group search may have (`[limits]
    /// group_search_min_chars`); shorter finds nothing.
    group_search_min_chars: usize,
    /// See [`World::set_replace_duplicate_login`].
    replace_duplicate_login: bool,
    /// See [`World::set_competition_entrant_expiry`].
    competition_entrant_expiry: Option<i64>,
    /// Chat lines containing one of these words are replaced with the
    /// warning, in brackets (inferred).
    banned_words: Vec<String>,
    chat_warning: String,
    now: i64,
    next_match_id: u64,
    /// The day ([`World::now`] / 86400) the daily jobs last ran for; `None`
    /// before the first [`Command::Tick`].
    last_daily: Option<i64>,
    /// A key-value client's forfeit report waiting to be judged, per room: the
    /// reporter and when it arrived. See [`World::judge_forfeit_report`].
    pending_forfeits: HashMap<(LobbyId, RoomId), (ConnId, i64)>,
    /// The lines the server writes into chat (`[messages]`).
    texts: crate::texts::ServerTexts,
    /// Each title's first lobby id at start, less one: what a fixed-binary
    /// profile adds to a place in the list. See `world::lobby_admin`.
    title_base: HashMap<pes_proto::Title, u16>,
    /// Accounts whose chat hit a banned word this turn, reported by
    /// [`Self::apply`].
    word_hits: Vec<(UserId, String)>,
    /// See [`RoomRules`].
    room_rules: RoomRules,
    /// Refuse a challenge between two players whose clients report a
    /// different game language (`[access] compare_game_language`).
    compare_language: bool,
    /// Test only: every community Inter Community Match session lists one
    /// phantom member. See `world::session_rooms`.
    phantom_session_members: bool,
    /// Test only: seats counted toward a room match's two-player minimum that
    /// no client holds (`set_phantom_room_seats`).
    phantom_room_seats: usize,
    /// How fixed-binary players are ranked and scored (`[ranking]`).
    ranking_rules: crate::records::RankingRules,
    /// Accounts holding the admin panel, for the in-game `#` commands. Kept
    /// up to date by the server ([`Command::SetAdmins`]).
    admins: std::collections::HashSet<UserId>,
    /// Maintenance mode: no room is opened or entered, and a player whose
    /// match is recorded is disconnected on the next tick.
    maintenance: bool,
    /// Profiles to disconnect on the next tick, their match recorded while in
    /// maintenance mode.
    maintenance_kick: Vec<ProfileId>,
    /// Who gets paired with whom. See [`Matchmaker`].
    matchmaker: Box<dyn Matchmaker>,
    /// Friend and block edges, between accounts. See [`crate::social`].
    social: SocialGraph,
    /// The profile each account was last seen playing as.
    ///
    /// Needed because the graph is account-scoped and the wire is
    /// profile-scoped, and a friends list has to render friends who are offline.
    /// Held in memory for the same reason `taken_names` is: the World does no
    /// I/O, so it cannot look one up when a list is asked for.
    ///
    /// An account with no entry has never selected a profile on this shard and
    /// renders as its stored one, which is what `restore_directory` seeds.
    directory: HashMap<UserId, (ProfileId, Name)>,
    /// Every account's profiles, by slot. A title whose login names no
    /// profiles (the fixed-binary era's) starts each new connection's session
    /// from here: the lobby service is a second connection, and without this
    /// it sees none of the profiles the login service just created.
    account_profiles: HashMap<UserId, Vec<Profile>>,
    /// Whether external systems own any of this. See `Reject::ManagedExternally`.
    social_authority: SocialAuthority,
    /// Groups, called clubs in game. See [`crate::groups`].
    groups: Groups,
    /// What each profile shows others. See [`crate::model::PublicProfile`].
    public_profiles: HashMap<ProfileId, crate::model::PublicProfile>,
    /// Short mail. See [`crate::mail`].
    mailbox: crate::mail::Mailbox,
    /// Room invitations waiting for each invitee. See `room_invites`.
    room_invitations: HashMap<ProfileId, Vec<crate::command::RoomInvitation>>,
    /// Every player's statistics and recent matches. See [`crate::records`].
    records: crate::records::Records,
    /// Co-op groups, their searches and co-op rooms. See [`crate::coop`].
    coop: coop_ops::CoopState,
    /// Challenges between members of a group. See [`crate::member_challenge`].
    member_challenges: crate::member_challenge::Book,
    /// Competitions being entered or played, by id. See
    /// `crate::world::competitions`.
    competitions: HashMap<competitions::CompeKey, competitions::Running>,
    /// Competition match reports being collected. See
    /// `crate::world::competition_reports`.
    reports: competition_reports::Reports,
    /// Competitions that have a champion, oldest first, at most
    /// `competitions::FINISHED_KEPT`. In memory only. See
    /// `crate::world::competitions`.
    finished_competitions: Vec<crate::competition::CompetitionRecord>,
    /// Accounts an admin muted, and until when (Unix seconds). Durable: see
    /// `Command::AdminMuteAccount`, `Event::AccountMuted` and
    /// [`World::restore_mutes`]. Expiry is still read live off `self.now`
    /// (`is_muted`) rather than swept from this map, so a mute past its own
    /// `until` costs one stale entry, not a bug.
    muted: HashMap<UserId, i64>,
    /// The title each account was last seen playing, as `Title::as_str`.
    /// Groups are one store for every title, so this is what keeps a PES
    /// 2021 clan out of a PES 2013 community list (observed) and the reverse.
    account_titles: HashMap<UserId, String>,
}

/// The form a profile name is indexed under in `taken_names`: as a profile
/// holds it (truncated to [`Name::MAX_LEN`]), upper-cased. One function for
/// adding, checking and removing, so a name freed is the name that was taken.
/// Whether an effect tells a room somebody left it.
fn is_occupant_left(effect: &crate::command::Effect) -> bool {
    matches!(
        effect,
        crate::command::Effect::Broadcast {
            message: Message::RoomOccupantLeft { .. },
            ..
        } | crate::command::Effect::Send {
            message: Message::RoomOccupantLeft { .. },
            ..
        }
    )
}

fn name_key(name: &str) -> String {
    Name::new(name).as_str().to_uppercase()
}

/// Who may change the social graph.
///
/// The seam for a deployment whose friends come from a forum. `Local` is the
/// default and the only value the World itself ever sets; a deployment bridging
/// to SMF sets `ReadOnly` and lets the refresh path write instead.
///
/// It is a refusal rather than a silent drop because every operation here has
/// its own reply packet: a request that is quietly ignored leaves the client
/// waiting, which is the failure the whole seam discipline exists to prevent.
/// See `docs/community-services.md` section 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SocialAuthority {
    /// This server owns friends and blocks. In-game changes apply.
    #[default]
    Local,
    /// Something else owns them. In-game changes are refused; reads still work.
    ReadOnly,
}

/// Which side `profile` plays on in the match a room is playing: a side's
/// leader, one of a session's other members, or a co-op player the reports
/// never name.
fn team_side(
    m: &MatchState,
    coop: Option<&coop_ops::CoopMatchRoom>,
    profile: ProfileId,
) -> Option<Side> {
    m.side_of(profile).or_else(|| {
        coop?
            .sides
            .iter()
            .find(|(p, _)| *p == profile)
            .map(|(_, side)| *side)
    })
}

/// Whether two groups' leaders share a name space: the same title, or either
/// one's title not known (a group whose leader's title is unknown is shown
/// everywhere, so its name stays taken everywhere).
pub(crate) fn name_scope_shared(a: Option<&String>, b: Option<&String>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    }
}

impl World {
    pub fn new(lobbies: impl IntoIterator<Item = LobbyConfig>) -> Self {
        let mut world = Self {
            leaving: None,
            lobbies: lobbies
                .into_iter()
                .map(|config| Lobby {
                    config,
                    occupants: Vec::new(),
                    rooms: Vec::new(),
                    next_room_id: 1,
                    history: Vec::new(),
                    team_searches: Vec::new(),
                    session_rooms: Vec::new(),
                    group: None,
                })
                .collect(),
            sessions: HashMap::new(),
            next_match_id: 1,
            last_daily: None,
            pending_forfeits: HashMap::new(),
            texts: crate::texts::ServerTexts::default(),
            title_base: HashMap::new(),
            word_hits: Vec::new(),
            room_rules: RoomRules::default(),
            compare_language: false,
            phantom_session_members: false,
            phantom_room_seats: 0,
            ranking_rules: crate::records::RankingRules::default(),
            admins: std::collections::HashSet::new(),
            maintenance: false,
            maintenance_kick: Vec::new(),
            disconnect_policy: crate::model::DisconnectPolicy::Score,
            compare_roster: false,
            compare_checksums: false,
            compare_versions: false,
            relay_auto_by_nat_type: false,
            failed_pairs: Vec::new(),
            store_settings: true,
            hide_stats: false,
            relay_empty_chat: false,
            swallow_commands: false,
            group_search_min_chars: 1,
            replace_duplicate_login: false,
            competition_entrant_expiry: None,
            repair_after_secs: REPAIR_AFTER_SECS,
            banned_words: Vec::new(),
            chat_warning: String::new(),
            now: 0,
            taken_names: std::collections::HashSet::new(),
            next_profile_id: 1,
            matchmaker: Box::new(SameLengthMatchmaker::default()),
            social: SocialGraph::new(),
            directory: HashMap::new(),
            account_profiles: HashMap::new(),
            lobby_flags: HashMap::new(),
            cups: Vec::new(),
            social_authority: SocialAuthority::default(),
            groups: Groups::new(),
            public_profiles: HashMap::new(),
            mailbox: crate::mail::Mailbox::new(),
            room_invitations: HashMap::new(),
            records: crate::records::Records::default(),
            coop: Default::default(),
            member_challenges: Default::default(),
            competitions: HashMap::new(),
            reports: Default::default(),
            finished_competitions: Vec::new(),
            muted: HashMap::new(),
            account_titles: HashMap::new(),
        };
        for l in &world.lobbies {
            let base = world.title_base.entry(l.config.title).or_insert(u16::MAX);
            *base = (*base).min(l.config.id.0.saturating_sub(1));
        }
        world
    }

    /// Replace the matchmaking policy.
    ///
    /// The default is [`SameLengthMatchmaker`], which is a starting value rather
    /// than a finding: no captured implementation matches on anything, so there
    /// was nothing to copy. See [`Matchmaker`].
    pub fn with_matchmaker(mut self, matchmaker: impl Matchmaker + 'static) -> Self {
        self.matchmaker = Box::new(matchmaker);
        self
    }

    /// Hand the social graph to an external owner.
    ///
    /// Reads keep working; every mutation is refused with
    /// [`Reject::ManagedExternally`]. See [`SocialAuthority`].
    pub fn with_social_authority(mut self, authority: SocialAuthority) -> Self {
        self.social_authority = authority;
        self
    }

    /// The friend and block graph, for seeding at start-up.
    pub fn social_mut(&mut self) -> &mut SocialGraph {
        &mut self.social
    }

    /// The group registry, for seeding at start-up.
    pub fn groups_mut(&mut self) -> &mut Groups {
        &mut self.groups
    }

    /// Seed the account-to-profile directory from stored state.
    ///
    /// Without it a friends list shows nothing for a friend who has not been
    /// seen since this process started, because the graph knows accounts and the
    /// wire needs a profile id and a name.
    pub fn restore_directory(
        &mut self,
        entries: impl IntoIterator<Item = (UserId, ProfileId, String)>,
    ) {
        for (user, profile, name) in entries {
            self.directory.insert(user, (profile, Name::new(name)));
        }
    }

    /// The profile an account's friends see it as, if this shard knows one.
    pub fn listed_as(&self, user: UserId) -> Option<ProfileId> {
        self.directory.get(&user).map(|(p, _)| *p)
    }

    /// Keep uploaded settings and hand them back, or neither.
    pub fn set_store_settings(&mut self, store: bool) {
        self.store_settings = store;
    }

    /// Send profiles without their record.
    /// The server's chat lines from now on. See [`crate::texts`].
    pub fn set_texts(&mut self, texts: crate::texts::ServerTexts) {
        self.texts = texts;
    }

    /// The room rules from now on. See [`RoomRules`].
    pub fn set_room_rules(&mut self, rules: RoomRules) {
        self.room_rules = rules;
    }

    /// Refuse a challenge between two clients of different game languages.
    pub fn set_language_comparison(&mut self, compare: bool) {
        self.compare_language = compare;
    }

    /// Test only: give every community `TEAM_RANK_MATCH` session opened from
    /// now on one phantom member, a seat that is always ready and always
    /// entered, so one console per community can start one. See
    /// `world::session_rooms`.
    pub fn set_phantom_session_members(&mut self, on: bool) {
        self.phantom_session_members = on;
    }

    /// Test only: count `seats` members that exist only in the lists a
    /// protocol layer sends, so an owner alone in a room can still start a
    /// room match (PES 2021's Team Play lobby with `PES21_PHANTOMS`).
    pub fn set_phantom_room_seats(&mut self, seats: usize) {
        self.phantom_room_seats = seats;
    }

    /// How fixed-binary players are ranked and scored from now on.
    pub fn set_ranking_rules(&mut self, rules: crate::records::RankingRules) {
        self.ranking_rules = rules;
        crate::records::set_scoring(rules);
    }

    /// Maintenance mode, as the panel sets it. See [`Command::AdminSetMaintenance`].
    pub fn set_maintenance(&mut self, on: bool) {
        self.maintenance = on;
        if !on {
            self.maintenance_kick.clear();
        }
    }

    pub fn in_maintenance(&self) -> bool {
        self.maintenance
    }

    pub fn set_hide_stats(&mut self, hide: bool) {
        self.hide_stats = hide;
    }

    /// Close the older connections of an account (same title, profile
    /// already chosen) when it logs in again, so a half-dead connection a
    /// reconnect outlives cannot hold the account. Chosen: off by default,
    /// because titles that open one connection per service would otherwise
    /// close their own sibling connections.
    pub fn set_replace_duplicate_login(&mut self, on: bool) {
        self.replace_duplicate_login = on;
    }

    /// Free the place of a competition entrant who has played no qualifying
    /// match `secs` seconds after entering, so a full cup of entrants who
    /// never play stops turning everyone else away. `None` (the default)
    /// keeps places until the player leaves, the cup is reset, or the idle
    /// rule of [`crate::competition::QUALIFYING_IDLE_SECS`] closes the cup.
    /// The policy is the operator's; nothing in any client says one.
    pub fn set_competition_entrant_expiry(&mut self, secs: Option<i64>) {
        self.competition_entrant_expiry = secs;
    }

    /// How long, in seconds, two accounts whose pairing failed are kept
    /// apart. Chosen: [`REPAIR_AFTER_SECS`] unless a deployment sets it.
    pub fn set_repair_after_secs(&mut self, secs: i64) {
        self.repair_after_secs = secs;
    }

    /// Drop lobby and room lines starting `!` or `#` that no command
    /// handled, instead of relaying them.
    pub fn set_swallow_commands(&mut self, on: bool) {
        self.swallow_commands = on;
    }

    fn swallowed(&self, text: &str) -> bool {
        self.swallow_commands && matches!(text.trim_start().chars().next(), Some('!' | '#'))
    }

    /// The fewest characters a partial group search may have; another
    /// server wanted 4.
    pub fn set_group_search_min_chars(&mut self, chars: usize) {
        self.group_search_min_chars = chars.max(1);
    }

    /// Relay empty and all-space chat lines instead of dropping them.
    pub fn set_relay_empty_chat(&mut self, on: bool) {
        self.relay_empty_chat = on;
    }

    /// Replace chat lines containing any of `words` with `[warning]`.
    pub fn set_chat_filter(&mut self, words: Vec<String>, warning: String) {
        self.banned_words = words.into_iter().filter(|w| !w.is_empty()).collect();
        self.chat_warning = warning;
    }

    /// `text`, or the bracketed warning when it contains a banned word.
    /// [`Self::filtered`], noting the sender's account when a banned word was
    /// hit so [`Self::apply`] can report it ([`Event::BannedWordUsed`]).
    fn filter_line(&mut self, conn: ConnId, text: String) -> String {
        let out = self.filtered(text.clone());
        if out != text {
            if let Some(account) = self.account_of(conn) {
                self.word_hits.push((account, text));
            }
        }
        out
    }

    fn filtered(&self, text: String) -> String {
        if self.banned_words.iter().any(|w| text.contains(w.as_str())) {
            format!("[{}]", self.chat_warning)
        } else {
            text
        }
    }

    /// A profile's record laid over it, or taken off it when stats are hidden.
    pub(super) fn with_record(records: &crate::records::Records, hide: bool, p: &mut Profile) {
        records.overlay(p);
        if hide {
            p.stats = crate::records::PlayerStats::default();
            p.points = 0;
            p.rating = 0;
            p.games = 0;
            p.disconnects = 0;
            p.play_seconds = 0;
            p.rank = 0;
            p.recent_teams.clear();
        }
    }

    /// Require players to have the same roster hash to play each other.
    pub fn set_roster_comparison(&mut self, compare: bool) {
        self.compare_roster = compare;
    }

    /// Require two players to have reported the same `CMD_CHECK_CHEAT`
    /// checksums to play each other. See `Command::ReportChecksums`.
    pub fn set_checksum_comparison(&mut self, compare: bool) {
        self.compare_checksums = compare;
    }

    /// Require two players to have reported the same game version and Data
    /// Pack to play each other, in a room and in quick match. A player whose
    /// build is unknown is let through, as with the checksums. Off by default.
    pub fn set_version_comparison(&mut self, compare: bool) {
        self.compare_versions = compare;
    }

    /// Relay a match automatically when a participant's own NAT-type report
    /// says its client would not accept the other side as a peer, on top of
    /// the per-account [`RelayPolicy`]. Off by default: see
    /// [`World::room_is_relayed`].
    pub fn set_relay_auto_by_nat_type(&mut self, auto: bool) {
        self.relay_auto_by_nat_type = auto;
    }

    /// Whether `a` and `b` may play each other under the roster comparison:
    /// always when it is off or either sent no hash.
    /// Set one lobby's switches. A lobby never set has the defaults.
    pub fn set_lobby_flags(&mut self, lobby: LobbyId, flags: LobbyFlags) {
        self.lobby_flags.insert(lobby, flags);
    }

    /// A lobby's switches.
    pub fn lobby_flags(&self, lobby: LobbyId) -> LobbyFlags {
        self.lobby_flags.get(&lobby).copied().unwrap_or_default()
    }

    fn rosters_agree(&self, a: ConnId, b: ConnId) -> bool {
        if !self.compare_roster {
            return true;
        }
        match (
            self.sessions.get(&a).and_then(|s| s.roster),
            self.sessions.get(&b).and_then(|s| s.roster),
        ) {
            (Some(x), Some(y)) => x == y,
            _ => true,
        }
    }

    /// Whether `a` and `b` may play each other under the checksum comparison:
    /// always when it is off or either has not reported a `CMD_CHECK_CHEAT`
    /// yet. The two checksums are what the client's own error table names a
    /// mismatch refusal for on this exact command
    /// (`corpus/pes2013/reference/command-errors.txt`'s `ERR_PARAMCHECK_FAILED`).
    /// The game version and Data Pack are compared only under
    /// `set_version_comparison`, a separate switch: nothing establishes that
    /// two legitimate players always report the same ones.
    fn checksums_agree(&self, a: ConnId, b: ConnId) -> bool {
        if self.builds_differ(a, b) && self.compare_versions {
            return false;
        }
        if !self.compare_checksums {
            return true;
        }
        match (
            self.sessions.get(&a).and_then(|s| s.checksums.clone()),
            self.sessions.get(&b).and_then(|s| s.checksums.clone()),
        ) {
            (Some(x), Some(y)) => x == y,
            _ => true,
        }
    }

    /// Whether both have reported a build and its game version or Data Pack
    /// differ. A part either side did not report is not compared.
    fn builds_differ(&self, a: ConnId, b: ConnId) -> bool {
        match (
            self.sessions.get(&a).and_then(|s| s.build.as_ref()),
            self.sessions.get(&b).and_then(|s| s.build.as_ref()),
        ) {
            (Some(x), Some(y)) => {
                let differs = |p: &String, q: &String| !p.is_empty() && !q.is_empty() && p != q;
                differs(&x.0, &y.0) || differs(&x.1, &y.1)
            }
            _ => false,
        }
    }

    /// Whether both have reported checksums and they differ, whether or not
    /// the comparison is switched on. Used to rank candidates, not to refuse.
    fn checksums_differ(&self, a: ConnId, b: ConnId) -> bool {
        self.builds_differ(a, b) || self.checksums_differ_only(a, b)
    }

    fn checksums_differ_only(&self, a: ConnId, b: ConnId) -> bool {
        match (
            self.sessions.get(&a).and_then(|s| s.checksums.as_ref()),
            self.sessions.get(&b).and_then(|s| s.checksums.as_ref()),
        ) {
            (Some(x), Some(y)) => x != y,
            _ => false,
        }
    }

    /// Choose what a match becomes when a player disconnects in it.
    pub fn set_disconnect_policy(&mut self, policy: crate::model::DisconnectPolicy) {
        self.disconnect_policy = policy;
    }

    /// Tell the World the time, as Unix seconds. Called by the runtime before
    /// each turn; dates fixed-binary matches and times them from kickoff.
    pub fn set_now(&mut self, now: i64) {
        self.now = now;
    }

    /// How many accounts are online on `title` with a profile chosen, for the
    /// server list's player count (inferred: logged-in users are counted).
    pub fn online(&self, title: pes_proto::Title) -> u32 {
        self.online_by_title().get(&title).copied().unwrap_or(0)
    }

    /// Which title `profile` belongs to, from whichever open session is
    /// currently playing as it.
    ///
    /// A scan of every session rather than a stored index: a durable
    /// [`Event`] carries a bare [`ProfileId`] (see `Event::MatchCompleted`)
    /// with no title of its own, and this is only called from
    /// `pes_server::metrics` counting a rare event (a match completing), not
    /// from anything that runs per message.
    pub fn title_of_profile(&self, profile: ProfileId) -> Option<pes_proto::Title> {
        self.sessions
            .values()
            .find(|s| s.active == Some(profile))
            .map(|s| s.title)
    }

    /// Everyone online with a profile chosen, where they are, for an
    /// operator's view of the server.
    pub fn online_players(&self) -> Vec<OnlinePlayer> {
        let mut out: Vec<OnlinePlayer> = self
            .sessions
            .iter()
            .filter_map(|(conn, s)| {
                let profile = s.active_profile()?;
                let lobby = s.lobby.and_then(|l| self.lobby(l));
                let room = s
                    .lobby
                    .zip(s.room)
                    .and_then(|(l, r)| self.lobby(l)?.room(r));
                Some(OnlinePlayer {
                    profile: profile.id,
                    conn: *conn,
                    account: s.account.as_ref().map(|a| a.id),
                    title: s.title,
                    name: profile.name.as_str().to_owned(),
                    lobby: lobby.map(|l| l.config.name.clone()),
                    room: room.map(|r| r.name.clone()),
                    playing: room.is_some_and(|r| r.match_state.phase == MatchPhase::Playing),
                    address: s.peer,
                })
            })
            .collect();
        out.sort_by(|a, b| (a.title.as_str(), &a.name).cmp(&(b.title.as_str(), &b.name)));
        out
    }

    /// Every room in every lobby, for an operator's view of the server: an
    /// admin closing one or ending its match names it by `lobby`/`room` from
    /// this, the same identifiers [`Command::AdminCloseRoom`] and
    /// [`Command::AdminEndMatch`] take.
    pub fn room_board(&self) -> Vec<RoomSummary> {
        let mut out = Vec::new();
        for l in &self.lobbies {
            for r in &l.rooms {
                let occupants: Vec<String> = r
                    .occupants
                    .iter()
                    .filter_map(|c| self.profile_of(*c))
                    .map(|p| p.name.as_str().to_owned())
                    .collect();
                out.push(RoomSummary {
                    title: l.config.title,
                    lobby: l.config.id,
                    lobby_name: l.config.name.clone(),
                    room: r.id,
                    name: r.name.clone(),
                    occupants,
                    phase: r.match_state.phase,
                    score: r.match_state.score(),
                    match_time: r.match_time,
                    clock: r.match_state.clock,
                    state: r.match_state.state,
                });
            }
        }
        out
    }

    /// Every account online with a profile chosen, on any title.
    pub fn online_accounts(&self) -> std::collections::HashSet<UserId> {
        self.sessions
            .values()
            .filter(|s| s.active.is_some())
            .filter_map(|s| s.account.as_ref().map(|a| a.id))
            .collect()
    }

    /// A line from the server itself, delivered as ordinary chat to every
    /// connection with a profile selected.
    ///
    /// There is no dedicated wire message for an operator announcement in
    /// either era - nothing observed or decompiled names one - so this reuses
    /// `Message::ChatPosted`, which every title profile already renders (see
    /// `pes-era-fixedbinary/tests/silence.rs`). `ProfileId(0)` and the name
    /// `SERVER` are chosen, not read off a client: `ChatMessage`'s fields are
    /// carried through to the wire as given and never looked up against a
    /// real profile, so an id nothing else uses is safe here. A connection
    /// with no profile selected yet (still at a menu) cannot be reached this
    /// way, because chat has nowhere on its screen to put a line.
    pub fn broadcast_notice(&self, text: &str) -> Outcome {
        let conns: Vec<ConnId> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.active.is_some())
            .map(|(&conn, _)| conn)
            .collect();
        let msg = ChatMessage {
            from: ProfileId(0),
            from_name: Name::new("SERVER"),
            text: text.to_string(),
            echo: None,
        };
        Outcome::default().with_broadcast(conns, Message::ChatPosted(msg))
    }

    /// [`Self::online`] for every title at once, in one pass.
    pub fn online_by_title(&self) -> HashMap<pes_proto::Title, u32> {
        let accounts: std::collections::HashSet<(pes_proto::Title, UserId)> = self
            .sessions
            .values()
            .filter(|s| s.active.is_some())
            .filter_map(|s| Some((s.title, s.account.as_ref()?.id)))
            .collect();
        let mut counts = HashMap::new();
        for (title, _) in accounts {
            *counts.entry(title).or_insert(0) += 1;
        }
        counts
    }

    /// Seed every account's profiles from stored state, as `(account, profile,
    /// name, slot)`. See [`World::account_profiles`](Self).
    pub fn restore_account_profiles(
        &mut self,
        rows: impl IntoIterator<Item = (UserId, ProfileId, String, u8)>,
    ) {
        for (user, id, name, slot) in rows {
            let list = self.account_profiles.entry(user).or_default();
            if list.iter().any(|p| p.id == id) {
                continue;
            }
            let mut profile = Profile::new(id, user, Name::new(name));
            profile.slot = slot;
            list.push(profile);
            list.sort_by_key(|p| p.slot);
        }
    }

    /// Seed the name index and the id allocator from stored state.
    ///
    /// Called once at start-up, before any connection is accepted. Without it a
    /// fresh process would hand out ids that collide with stored ones and would
    /// let a player take a name somebody already owns.
    pub fn restore_profiles(&mut self, names: impl IntoIterator<Item = (ProfileId, String)>) {
        for (id, name) in names {
            self.taken_names.insert(name_key(&name));
            self.next_profile_id = self.next_profile_id.max(id.get().saturating_add(1));
            self.records.note_name(id, &name);
        }
    }

    /// Players' statistics and recent matches, for seeding at start-up.
    pub fn records_mut(&mut self) -> &mut crate::records::Records {
        &mut self.records
    }

    /// Seed the match id allocator past the highest id storage holds.
    ///
    /// Called once at start-up, like [`Self::restore_profiles`]. Without it a
    /// fresh process numbers matches from 1 again, and a stored result keyed by
    /// an id already in use is a result storage has to either drop or
    /// overwrite.
    pub fn restore_match_ids(&mut self, highest: u64) {
        self.next_match_id = self.next_match_id.max(highest.saturating_add(1));
    }

    /// Put back mutes still on record at start-up, dropping any whose
    /// `until` is at or before `now` (Unix seconds): an expired mute is not
    /// worth carrying forward, and this is the one place `now` is known
    /// before the World's own clock (`set_now`) has been told anything.
    pub fn restore_mutes(&mut self, now: i64, rows: impl IntoIterator<Item = (UserId, i64)>) {
        self.muted
            .extend(rows.into_iter().filter(|&(_, until)| until > now));
    }

    /// Put back the title each account plays, from the stored profile tags.
    pub fn restore_account_titles(&mut self, rows: impl IntoIterator<Item = (UserId, String)>) {
        self.account_titles.extend(rows);
    }

    /// Whether `group` belongs to another title than `title`. A group whose
    /// leader's title is unknown is shown everywhere, as before titles were kept.
    pub(crate) fn group_of_other_title(&self, group: GroupId, title: &str) -> bool {
        self.groups
            .get(group)
            .and_then(|g| self.account_titles.get(&g.leader))
            .is_some_and(|t| t != title)
    }

    /// Whether a profile name is already in use, case-insensitively.
    pub fn name_taken(&self, name: &str) -> bool {
        self.taken_names.contains(&name_key(name))
    }

    /// Profile names in use. Exposed for tests and for operational reporting.
    pub fn taken_name_count(&self) -> usize {
        self.taken_names.len()
    }

    pub fn connection_count(&self) -> usize {
        self.sessions.len()
    }

    fn lobby(&self, id: LobbyId) -> Option<&Lobby> {
        self.lobbies.iter().find(|l| l.config.id == id)
    }

    fn lobby_mut(&mut self, id: LobbyId) -> Option<&mut Lobby> {
        self.lobbies.iter_mut().find(|l| l.config.id == id)
    }

    /// Everyone in `lobby` except `except`.
    fn others_in_lobby(&self, lobby: LobbyId, except: ConnId) -> Vec<ConnId> {
        self.lobby(lobby)
            .map(|l| {
                l.occupants
                    .iter()
                    .copied()
                    .filter(|c| *c != except)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn profile_of(&self, conn: ConnId) -> Option<&Profile> {
        self.sessions.get(&conn)?.active_profile()
    }

    /// Which profile a connection is playing as, if it has selected one.
    ///
    /// Exposed for the runtime, which receives effects addressed to connections
    /// and messages whose contents are keyed by profile, and has to join the two
    /// to substitute relay endpoints. See `Message::PeerAddresses`.
    pub fn active_profile(&self, conn: ConnId) -> Option<ProfileId> {
        self.profile_of(conn).map(|p| p.id)
    }

    /// Apply one command.
    pub fn apply(&mut self, cmd: Command) -> Outcome {
        let regroups = cmd.changes_groups();
        let mut outcome = self.dispatch(cmd);
        self.quiet_matches(&mut outcome);
        self.unlist_closed_rooms(&mut outcome);
        for (account, line) in std::mem::take(&mut self.word_hits) {
            outcome.events.push(Event::BannedWordUsed { account, line });
        }
        // Every tag storage keeps is also a ranking pool here, so the
        // running World and a restart scope the rankings the same way.
        for e in &outcome.events {
            if let Event::ProfileTitled { profile, title } = e {
                self.records.note_title(*profile, title);
            }
        }
        if regroups {
            outcome.merged(self.sync_groups())
        } else {
            outcome
        }
    }

    fn dispatch(&mut self, cmd: Command) -> Outcome {
        match cmd {
            Command::Connected { conn, title } => {
                self.sessions.insert(
                    conn,
                    Session {
                        title,
                        ..Session::default()
                    },
                );
                Outcome::default()
            }
            Command::AuthenticatedWithRoster {
                conn,
                account,
                roster,
            } => {
                let id = account.id;
                let outcome = self.apply(Command::Authenticated {
                    conn,
                    account,
                    profiles: Vec::new(),
                });
                if let Some(s) = self.sessions.get_mut(&conn) {
                    s.roster = Some(roster);
                }
                let roster = roster.iter().map(|b| format!("{b:02x}")).collect();
                outcome.with_event(Event::RosterHashSeen {
                    account: id,
                    roster,
                })
            }
            Command::Authenticated {
                conn,
                account,
                profiles,
            } => self.on_authenticated(conn, account, profiles),
            Command::ReportChecksums {
                conn,
                entry_check_sum,
                param_check_sum,
                dlc_version,
                ranked_barred,
            } => {
                if let Some(s) = self.sessions.get_mut(&conn) {
                    s.checksums = Some((entry_check_sum, param_check_sum));
                    s.ranked_barred = ranked_barred;
                    if !dlc_version.is_empty() {
                        let patch = s.build.take().map(|b| b.0).unwrap_or_default();
                        s.build = Some((patch, dlc_version));
                    }
                }
                Outcome::default()
            }
            Command::ReportClientBuild {
                conn,
                patch_version,
                dlc_version,
            } => {
                if let Some(s) = self.sessions.get_mut(&conn) {
                    s.build = Some((patch_version, dlc_version));
                }
                Outcome::default()
            }
            Command::RefuseLogin { conn } => {
                Outcome::reject(conn, Operation::Authenticate, Reject::NotAuthenticated)
            }
            Command::SelectProfile { conn, profile } => self.on_select_profile(conn, profile),
            Command::ReportAddresses { conn, addresses } => {
                match self.sessions.get_mut(&conn) {
                    Some(s) => s.addresses = addresses,
                    None => {
                        return Outcome::reject(
                            conn,
                            Operation::RequestPeerAddresses,
                            Reject::NotAuthenticated,
                        )
                    }
                }
                Outcome::default()
            }
            Command::ListProfiles { conn } => self.on_list_profiles(conn),
            Command::CreateProfile { conn, slot, name } => self.on_create_profile(conn, slot, name),
            Command::DeleteProfile { conn, slot } => self.on_delete_profile(conn, slot),
            Command::ListLobbies { conn } => self.on_list_lobbies(conn),
            Command::ListLobbiesAs { conn, language } => {
                if let Some(s) = self.sessions.get_mut(&conn) {
                    s.language = Some(language);
                }
                self.on_list_lobbies(conn)
            }
            Command::JoinLobby { conn, lobby } => self.on_join_lobby(conn, lobby),
            Command::JoinLobbyReportingAddresses {
                conn,
                lobby,
                addresses,
            } => {
                if let Some(s) = self.sessions.get_mut(&conn) {
                    s.addresses = addresses;
                }
                let lobby = self.listed_lobby(conn, lobby);
                // A second choice of lobby on the same connection moves the
                // player (inferred), rather than being refused.
                self.on_enter_lobby(conn, lobby)
            }
            Command::LeaveLobby { conn } => self.on_leave_lobby(conn),
            Command::EnterGroupLobby { conn, group } => self.on_enter_group_lobby(conn, group),
            Command::LeaveGroupLobby { conn } => self.on_leave_group_lobby(conn),
            Command::ListRooms { conn } => self.on_list_rooms(conn),
            Command::ListMatches { conn } => self.on_list_matches(conn),
            Command::ListLobbyUsers { conn } => self.on_list_lobby_users(conn),
            Command::GetProfileDetail { conn, profile } => {
                self.on_get_profile_detail(conn, profile)
            }
            Command::LookupPeer { conn, profile } => self.on_lookup_peer(conn, profile),
            Command::SetRoomOwner { conn, profile } => self.on_set_room_owner(conn, profile),
            Command::RefreshRoomRecord { conn } => self.on_refresh_room_record(conn),
            Command::SetRoomName {
                conn,
                name,
                password,
            } => self.on_set_room_name(conn, name, capped_password(password)),
            Command::RelayRoomSettings { conn, settings } => self.relay_to_room(
                conn,
                Operation::RelayRoomSettings,
                Message::RoomSettings(settings),
                false,
            ),
            Command::RelaySpectatorInfo { conn, info } => self
                .relay_to_room(
                    conn,
                    Operation::RelaySpectatorInfo,
                    Message::SpectatorInfo(info),
                    true,
                )
                .with_send(
                    conn,
                    Message::Accepted {
                        operation: Operation::RelaySpectatorInfo,
                    },
                ),
            Command::SetComment { conn, comment } => {
                self.on_set_comment(conn, capped(comment, MAX_COMMENT_LEN))
            }
            Command::CreateRoom {
                conn,
                name,
                password,
                capacity,
            } => self.on_create_room(conn, name, capped_password(password), capacity),
            Command::JoinRoom {
                conn,
                room,
                password,
            } => self.on_join_room(conn, room, capped_password(password)),
            Command::LeaveRoom { conn } => self.on_leave_room(conn),
            Command::SetParticipation {
                conn,
                participation,
            } => self.on_set_participation(conn, participation),
            Command::Spectate { conn, watch } => self.on_spectate(conn, watch),
            Command::PreviewRoomMembers { conn, room } => {
                if self.room_of(conn).is_some_and(|(_, r)| r == room) {
                    return self.apply(Command::RequestPeerAddresses { conn });
                }
                let Some(lobby) = self.sessions.get(&conn).and_then(|s| s.lobby) else {
                    return Outcome::reject(
                        conn,
                        Operation::RequestPeerAddresses,
                        Reject::NotInRoom,
                    );
                };
                if self.room_detail(lobby, room).is_none() {
                    return Outcome::reject(
                        conn,
                        Operation::RequestPeerAddresses,
                        Reject::NotInRoom,
                    );
                }
                let peers = self.peer_records(lobby, room);
                Outcome::send(
                    conn,
                    Message::PeerAddresses {
                        room,
                        peers,
                        relay: None,
                        arrived: None,
                    },
                )
            }
            Command::RequestPeerAddresses { conn } => {
                let mut outcome = self.on_request_peer_addresses(conn);
                // In the fixed-binary era the rest of the room is told about
                // the asker again, with its `0x4330`, on every `0x4345`
                // (inferred).
                if self.keeps_player_records(conn) {
                    if let (Some((lobby, room)), Some(me)) =
                        (self.room_of(conn), self.profile_of(conn).map(|p| p.id))
                    {
                        let others: Vec<ConnId> = self
                            .room_occupants(lobby, room)
                            .into_iter()
                            .filter(|c| *c != conn)
                            .collect();
                        if !others.is_empty() {
                            let peers = self.peer_records(lobby, room);
                            let relay = self.relay_host(lobby, room);
                            outcome = outcome.with_broadcast(
                                others,
                                Message::PeerAddresses {
                                    room,
                                    peers,
                                    relay,
                                    arrived: Some(me),
                                },
                            );
                        }
                    }
                }
                outcome
            }
            Command::Chat { conn, text } => self.on_chat(conn, text, None),
            Command::PrivateChat { conn, to, text } => self.on_private_chat(conn, to, text, None),
            Command::ScopedChat {
                conn,
                route,
                echo,
                text,
            } if text.trim().is_empty() && !self.relay_empty_chat => {
                // An empty line, or one of spaces, is dropped (inferred).
                let _ = (conn, route, echo);
                Outcome::default()
            }
            Command::ScopedChat {
                conn,
                route,
                echo,
                text,
            } if matches!(
                route,
                crate::command::ChatRoute::Lobby | crate::command::ChatRoute::Room
            ) && text.trim_start().starts_with('#')
                && self.is_admin_conn(conn) =>
            {
                let _ = echo;
                self.admin_chat_command(conn, text.trim())
            }
            Command::ScopedChat {
                conn,
                route,
                echo,
                text,
            } => match route {
                crate::command::ChatRoute::Lobby => self.on_chat(conn, text, Some(echo)),
                crate::command::ChatRoute::Room => self.on_room_chat(
                    conn,
                    text,
                    crate::command::ChatAudience::Everyone,
                    Some(echo),
                ),
                crate::command::ChatRoute::Private(to) => {
                    self.on_private_chat(conn, to, text, Some(echo))
                }
                crate::command::ChatRoute::Team => {
                    let team = self.teammates(conn);
                    self.on_room_chat(
                        conn,
                        text,
                        crate::command::ChatAudience::Only(team),
                        Some(echo),
                    )
                }
                crate::command::ChatRoute::Group => self.on_group_chat(conn, text, echo),
            },
            Command::SendNotice {
                conn,
                to,
                data,
                channel,
            } => self.on_send_notice(conn, to, capped(data, MAX_NOTICE_DATA_LEN), channel),
            Command::ReportMatch { conn, report, at } => {
                if let crate::command::MatchReport::Ended {
                    reason: crate::command::MatchEndReason::Forfeited,
                } = report
                {
                    if let Some(judged) = self.judge_forfeit_report(conn) {
                        return judged;
                    }
                }
                self.apply_match_report(conn, report, at)
            }
            Command::BeginRoomMatch { conn } => self.on_begin_room_match(conn),
            Command::ResendMatchResult { conn } => self.on_resend_match_result(conn),
            Command::Disconnected { conn } => self.on_disconnected(conn),

            Command::AdminDisconnectAccount { account } => {
                let mut outcome = Outcome::default();
                for conn in self.conns_for_account(account) {
                    outcome = outcome.with_disconnect(conn);
                }
                outcome
            }
            Command::AdminKickConn { conn } => Outcome::default().with_disconnect(conn),
            Command::Hangup { conn } => Outcome::default().with_disconnect(conn),
            Command::SetRoomOptions {
                conn,
                options,
                friendly,
            } => {
                if let Some((lobby, room)) = self.room_of(conn) {
                    if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                        r.client_options = options;
                        r.friendly = friendly;
                    }
                    return self.match_update(lobby, room);
                }
                Outcome::default()
            }
            Command::Batch(commands) => commands
                .into_iter()
                .fold(Outcome::default(), |out, cmd| out.merged(self.apply(cmd))),
            Command::AdminMuteAccount { account, until } => {
                self.muted.insert(account, until);
                Outcome::default().with_event(Event::AccountMuted { account, until })
            }
            Command::AdminUnmuteAccount { account } => {
                self.muted.remove(&account);
                Outcome::default().with_event(Event::AccountUnmuted { account })
            }
            Command::AdminNotifyAccount { account, text } => {
                let conns = self.conns_for_account(account);
                if conns.is_empty() {
                    // The caller (`pes_server::notify`'s in-game channel)
                    // already checked the cached online board before sending
                    // this; a race where the player left in between is not
                    // an error, just nothing left to tell.
                    return Outcome::default();
                }
                let msg = ChatMessage {
                    from: ProfileId(0),
                    from_name: Name::new("SERVER"),
                    text,
                    echo: None,
                };
                Outcome::default().with_broadcast(conns, Message::ChatPosted(msg))
            }
            Command::AdminCloseRoom { lobby, room } => self.on_admin_close_room(lobby, room),
            Command::PanelGroup { by, group, action } => self.on_panel_group(by, group, action),
            Command::AdminCompetition {
                title,
                compe,
                action,
            } => self.on_admin_competition(title, compe, action),
            Command::AdminCup { action } => self.on_admin_cup(action),
            Command::AdminSetSwitches {
                store_settings,
                compare_roster,
            } => {
                if let Some(on) = store_settings {
                    self.store_settings = on;
                }
                if let Some(on) = compare_roster {
                    self.compare_roster = on;
                }
                Outcome::default()
            }
            Command::AdminEditLobbies { title, lobbies } => self.on_edit_lobbies(title, lobbies),
            Command::AdminEditMatch { edit, history } => self.on_admin_edit_match(edit, history),
            Command::AdminSetStanding {
                profile,
                division,
                season_points,
                ladder,
            } => self.on_admin_set_standing(profile, division, season_points, ladder),
            Command::AdminRenameProfile { profile, name } => {
                self.on_admin_rename_profile(profile, name)
            }
            Command::AdminSendMail {
                to,
                subject,
                body,
                sent_at,
            } => self.on_admin_send_mail(&to, subject, body, sent_at),
            Command::AdminSaveServerName { name } => {
                Outcome::default().with_event(Event::SettingSaved {
                    key: "server_name".into(),
                    value: name,
                })
            }
            Command::SaveSetting { key, value } => {
                Outcome::default().with_event(Event::SettingSaved { key, value })
            }
            Command::SetAdmins { accounts } => {
                self.admins = accounts.into_iter().collect();
                Outcome::default()
            }
            Command::PeerAddress {
                conn,
                address,
                continent,
            } => {
                if let Some(s) = self.sessions.get_mut(&conn) {
                    s.peer = Some(address);
                    s.continent = continent.as_deref().and_then(continent_bit);
                }
                Outcome::default()
            }
            Command::AdminSetMaintenance { on } => {
                self.set_maintenance(on);
                Outcome::default()
            }
            Command::CloseSeason => self.on_close_season(),
            Command::Tick => self.on_tick(),
            Command::MemberChallenge { conn, request } => self.on_member_challenge(conn, request),
            Command::AdminEndMatch { lobby, room } => self.on_admin_end_match(lobby, room),

            Command::SetReady { conn, state } => self.on_set_ready(conn, state),
            Command::CancelParticipationFor { conn, profile } => {
                self.on_cancel_participation_for(conn, profile)
            }
            Command::AssignSides {
                conn,
                slots,
                request,
            } => self.on_assign_sides(conn, slots, request),
            Command::SetGameSettings { conn, settings } => {
                self.on_set_game_settings(conn, settings)
            }
            Command::StartMatch { conn } => self.on_start_match(conn),
            Command::ReportMatchExit { conn, abnormal } => {
                self.on_report_match_exit(conn, abnormal)
            }
            Command::ConcludeMatch { conn } => self.on_conclude_match(conn),
            Command::LagOut { conn } => self.on_lag_out(conn),
            Command::SelectTeam { conn, team } => self.on_select_team(conn, team),
            Command::ReportMatchState {
                conn,
                playing,
                state,
            } => self.on_report_match_state(conn, playing, state),
            Command::SelectProfileSlot { conn, slot } => self.on_select_profile_slot(conn, slot),
            Command::SelectProfileNamed { conn, name } => self.on_select_profile_named(conn, &name),
            Command::SetFavouritePlayer { conn, player } => {
                self.on_set_favourite_player(conn, player)
            }
            Command::SetFavouriteTeam { conn, team } => {
                let Some(profile) = self.sessions.get(&conn).and_then(|s| s.active) else {
                    return Outcome::reject(
                        conn,
                        Operation::SetFavouriteTeam,
                        Reject::NoProfileSelected,
                    );
                };
                if let Some(s) = self.sessions.get_mut(&conn) {
                    if let Some(p) = s.profiles.iter_mut().find(|p| p.id == profile) {
                        p.favourite_team = team;
                    }
                }
                Outcome::send(
                    conn,
                    Message::Accepted {
                        operation: Operation::SetFavouriteTeam,
                    },
                )
                .merged(self.profile_extras_saved(conn, profile))
            }
            Command::InviteToRoom { conn, name } => self.on_invite_to_room(conn, name),
            Command::SetRoomInviteOnly { conn, invite_only } => {
                self.on_set_room_invite_only(conn, invite_only)
            }
            Command::ListRoomInvitations { conn } => self.on_list_room_invitations(conn),
            Command::SetProfileCard {
                conn,
                card,
                comment,
            } => self.on_set_profile_card(conn, card, capped(comment, MAX_COMMENT_LEN)),
            Command::UploadSettings { conn, slot, blob } => {
                self.on_upload_settings(conn, slot, blob)
            }
            Command::RequestSettings { conn } => self.on_request_settings(conn),
            Command::SaveProfileData { conn, key, fields } => {
                self.on_save_profile_data(conn, key, fields)
            }
            Command::Both(first, second) => {
                let mut outcome = self.apply(*first);
                let then = self.apply(*second);
                outcome.effects.extend(then.effects);
                outcome.events.extend(then.events);
                outcome
            }
            Command::SetMatchTime { conn, minutes } => self.on_set_match_time(conn, minutes),
            Command::ReportGoal { conn, side } => self.on_report_goal(conn, side),
            Command::ReportGoalBy {
                conn,
                side,
                player,
                own_goal,
            } => self.on_report_goal_by(conn, side, player, own_goal),
            Command::SelectTeams { conn, home, away } => self.on_select_teams(conn, home, away),
            Command::ReportClock { conn, clock } => self.on_report_clock(conn, clock),
            Command::EndMatch { conn } => self.on_end_match(conn),
            Command::ReportQuickMatch { conn, report } => self.on_report_quick_match(conn, report),
            Command::EndQuickMatch { conn } => self.on_end_quick_match(conn),
            Command::RelayQuickMatchSettings { conn, settings } => {
                self.on_relay_quick_match_settings(conn, settings)
            }
            Command::RelayQuickMatch { conn, kind, body } => {
                self.on_relay_quick_match(conn, kind, body)
            }

            Command::QuickMatch { conn, criteria } => {
                self.set_legacy_quick_match(conn, false);
                let outcome = self.on_quick_match(conn, criteria);
                self.mark_legacy_quick_match(outcome)
            }
            Command::LegacyQuickMatch { conn, criteria } => {
                self.set_legacy_quick_match(conn, true);
                let outcome = self.on_quick_match(conn, criteria);
                self.mark_legacy_quick_match(outcome)
            }
            Command::CancelQuickMatch { conn } => {
                let outcome = self.on_cancel_quick_match(conn);
                self.mark_legacy_quick_match(outcome)
            }
            Command::StartTeamMatch { conn } => self.on_start_team_match(conn),
            Command::CancelTeamMatch { conn } => self.on_cancel_team_match(conn),
            Command::JoinSessionRoom { conn, key } => self.on_join_session_room(conn, key),
            Command::ListSessionMembers { conn } => self.on_list_session_members(conn),
            Command::StartSessionRoom { conn } => self.on_start_session_room(conn),
            Command::ReadySessionRoom { conn } => self.on_ready_session_room(conn),
            Command::ChooseSessionSide { conn, side } => self.on_choose_session_side(conn, side),
            Command::EnterCompetition {
                conn,
                compe,
                capacity,
                keep_places,
                ends_at,
            } => self.on_enter_competition(conn, compe, capacity, keep_places, ends_at),
            Command::LeaveCompetition { conn } => self.on_leave_competition(conn),
            Command::CompetitionReport { conn, report } => self.on_competition_report(conn, report),
            Command::SetCompetitionTeam { conn, team } => self.on_set_competition_team(conn, team),
            Command::WatchCompetition { conn } => self.on_watch_competition(conn),
            Command::ResumeCompetition { conn } => self.on_resume_competition(conn),
            Command::DescribeCompetition { conn, query } => {
                self.on_describe_competition(conn, query)
            }
            Command::AcceptQuickMatch { conn } => self.on_accept_quick_match(conn),
            Command::ReportMatchCheck { conn, ok } => self.on_report_match_check(conn, ok),
            Command::SendTurnAddress {
                conn,
                address,
                size,
            } => self.on_send_turn_address(conn, address, size),
            Command::GetQuickMatch { conn } => {
                let outcome = self.on_get_quick_match(conn);
                self.mark_legacy_quick_match(outcome)
            }
            Command::QuickMatchLegacy { conn } => self.on_quick_match_legacy(conn),
            Command::SearchPlayers { conn, query } => self.on_search_players(conn, query),

            Command::AddFriend { conn, profile } => self.on_add_friend(conn, profile),
            Command::AddRoomOpponentAsFriend { conn } => self.on_add_room_opponent_as_friend(conn),
            Command::RespondToFriendRequest { conn, accept } => {
                self.on_respond_to_friend_request(conn, accept, None)
            }
            Command::RespondToFriendRequestFrom { conn, from, accept } => {
                self.on_respond_to_friend_request(conn, accept, Some(from))
            }
            Command::CancelFriendRequest { conn } => self.on_cancel_friend_request(conn),
            Command::RemoveFriend { conn, profile } => self.on_remove_friend(conn, profile),
            Command::BlockPlayer { conn, profile } => self.on_block(conn, profile),
            Command::UnblockPlayer { conn, profile } => self.on_unblock(conn, profile),
            Command::ListFriends { conn } => self.on_list_friends(conn),
            Command::ListMenuFriends { conn } => {
                // Answered for anyone: the menu asks before a profile is in a
                // lobby, and somebody not signed in simply has no friends.
                let entries = self
                    .account_of(conn)
                    .map(|me| self.friend_entries(me))
                    .unwrap_or_default();
                Outcome::send(conn, Message::MenuFriendList(entries))
            }
            Command::ListInbox { conn } => self.on_list_inbox(conn),
            Command::ListSocial { conn } => self.on_list_social(conn),
            Command::UpdateFollows {
                conn,
                follow,
                unfollow,
            } => self.on_update_follows(conn, follow, unfollow),
            Command::LockFollow {
                conn,
                profile,
                locked,
            } => self.on_lock_follow(conn, profile, locked),
            Command::ListFollows { conn } => self.on_list_follows(conn),
            Command::UpdateMatchRejects {
                conn,
                list,
                reject,
                accept,
            } => self.on_update_match_rejects(conn, list, reject, accept),
            Command::ListMatchRejects { conn, list } => self.on_list_match_rejects(conn, list),
            Command::SetPublicProfile { conn, profile } => {
                let profile = crate::model::PublicProfile {
                    favourite_team: capped(profile.favourite_team, MAX_PUBLIC_PROFILE_TEXT_LEN),
                    favourite_player: capped(profile.favourite_player, MAX_PUBLIC_PROFILE_TEXT_LEN),
                    intro: capped(profile.intro, MAX_PUBLIC_PROFILE_TEXT_LEN),
                };
                self.on_set_public_profile(conn, profile)
            }
            Command::GetPlayerCard { conn, profile } => self.on_get_player_card(conn, profile),
            Command::GetCoopProfile { conn, profile } => self.on_get_coop_profile(conn, profile),
            Command::GetPlayerRecord {
                conn,
                profile,
                view,
            } => self.on_get_player_record(conn, profile, view),
            Command::GetRoomScore { conn } => self.on_get_room_score(conn),
            Command::GetRanking {
                conn,
                from,
                count,
                around,
                order,
            } => self.on_get_ranking(conn, from, count, around, order),
            Command::GetDivision {
                conn,
                profile,
                view,
            } => self.on_get_division(conn, profile, view),
            Command::GetQuickMatchNumbers { conn } => self.on_get_quick_match_numbers(conn),
            Command::SendMail {
                conn,
                to,
                subject,
                body,
                sent_at,
            } => self.on_send_mail(
                conn,
                to,
                capped(subject, MAX_MAIL_SUBJECT_LEN),
                capped(body, MAX_MAIL_BODY_LEN),
                sent_at,
            ),
            Command::ListMail { conn, folder } => self.on_list_mail(conn, folder),
            Command::ReadMail { conn, folder, mail } => self.on_read_mail(conn, folder, mail),
            Command::DeleteMail { conn, folder, mail } => self.on_delete_mail(conn, folder, mail),

            Command::SearchGroups { conn, query } => self.on_search_groups(conn, query),
            Command::GetGroupInfo { conn, group } => self.on_group_info(conn, group),
            Command::CreateGroup { conn, name } => self.on_create_group(conn, name),
            Command::ApplyToGroup { conn, group } => self.on_apply_to_group(conn, group),
            Command::CancelGroupApplication { conn } => self.on_cancel_application(conn),
            Command::DecideOnApplicant {
                conn,
                profile,
                accept,
            } => self.on_decide_applicant(conn, profile, accept),
            Command::ListApplicants { conn } => self.on_list_applicants(conn),
            Command::InviteToGroup { conn, profile } => self.on_invite_to_group(conn, profile),
            Command::RespondToGroupInvite { conn, accept } => {
                self.on_respond_to_group_invite(conn, accept)
            }
            Command::CancelGroupInvite { conn } => self.on_cancel_group_invite(conn),
            Command::KickFromGroup { conn, profile, .. } => self.on_kick(conn, profile),
            Command::ListGroupMembers { conn } => self.on_list_group_members(conn),
            Command::ListGroupMatches { conn, .. } => {
                Outcome::send(conn, Message::GroupMatchList(Vec::new()))
            }
            Command::MessageGroup { conn, .. } => self.on_message_group(conn),
            Command::ListGroupBans { conn } => self.on_list_group_bans(conn),
            Command::UnbanFromGroup { conn, profile } => self.on_unban_from_group(conn, profile),
            Command::BanFromGroup { conn, profile } => self.on_ban_from_group(conn, profile),
            Command::CancelLeadershipOffer { conn } => self.on_cancel_leadership_offer(conn),
            Command::ActOnGroupPostByKey { conn, .. } => {
                self.on_group_post_request(conn, Operation::ActOnGroupPostByKey)
            }
            Command::ActOnGroupPostById { conn, .. } => {
                self.on_group_post_request(conn, Operation::ActOnGroupPostById)
            }
            Command::OfferLeadership { conn, profile } => self.on_offer_leadership(conn, profile),
            Command::RespondToLeadership { conn, accept } => {
                self.on_respond_to_leadership(conn, accept)
            }
            Command::LeaveGroup { conn, .. } => self.on_leave_group(conn),
            Command::DisbandGroup { conn } => self.on_disband_group(conn),
            Command::ToggleInvitePermission { conn, profile } => {
                self.on_toggle_invite_permission(conn, profile)
            }
            Command::SetRecruiting {
                conn,
                recruiting,
                comment,
            } => self.on_set_recruiting(conn, recruiting, capped(comment, MAX_GROUP_COMMENT_LEN)),
            Command::SetGroupComment { conn, comment } => {
                self.on_set_group_comment(conn, capped(comment, MAX_GROUP_COMMENT_LEN))
            }
            Command::DescribeGroups { conn, select, view } => {
                self.on_describe_groups(conn, select, view)
            }
            Command::DescribeGroupOf { conn, profiles } => {
                self.on_describe_group_of(conn, profiles)
            }
            Command::ApplyToGroupLedBy { conn, leader, at } => {
                self.on_apply_to_group_led_by(conn, leader, at)
            }
            Command::OfferGroupPlace { conn, profile, at } => {
                self.on_offer_group_place(conn, profile, at)
            }
            Command::WithdrawGroupOffer { conn, profile } => {
                self.on_withdraw_group_offer(conn, profile)
            }
            Command::AnswerGroupOffer {
                conn,
                leader,
                accept,
            } => self.on_answer_group_offer(conn, leader, accept),
            Command::AnswerGroupRequests {
                conn,
                requests,
                accept,
            } => self.on_answer_group_requests(conn, requests, accept),
            Command::ListGroupRequests { conn, direction } => {
                self.on_list_group_requests(conn, direction)
            }
            Command::LeaveGroupLedBy { conn, leader } => self.on_leave_group_led_by(conn, leader),
            Command::SetGroupSettings {
                conn,
                name,
                recruiting,
                comment,
            } => self.on_set_group_settings(conn, name, recruiting, comment),
            Command::JoinGroup { conn, group } => self.on_join_group(conn, group),
            Command::FoundGroup {
                conn,
                name,
                comment,
            } => self.on_found_group(conn, name, comment),
            Command::Coop(command) => self.on_coop(command),

            Command::Challenge {
                conn,
                room,
                ping,
                password,
            } => self.on_challenge(conn, room, ping, capped_password(password)),
            Command::RespondToChallenge { conn, accept } => {
                self.on_respond_to_challenge(conn, accept)
            }
            Command::CancelChallenge { conn } => self.on_cancel_challenge(conn),

            Command::EnterLobby { conn, lobby } => self.on_enter_lobby(conn, lobby),
            Command::RoomChat {
                conn,
                text,
                audience,
            } => self.on_room_chat(conn, text, audience, None),
            Command::RelayToRoom {
                conn,
                channel,
                body,
            } => self.on_relay_to_room(conn, channel, body),
            Command::AnnounceRoom { conn, at_ms } => {
                self.on_announce_room(conn, at_ms, Reach::OutsideRoom)
            }
            Command::AnnounceRoomToAll { conn, at_ms } => {
                self.on_announce_room(conn, at_ms, Reach::Everyone)
            }
            Command::RelistRoom { conn, at_ms } => self
                .on_list_rooms(conn)
                .merged(self.on_announce_room(conn, at_ms, Reach::ExceptRequester)),
            Command::SetGuest { conn, guest } => self.on_set_guest(conn, guest),
            Command::KickFromRoom { conn, profile } => self.on_kick_from_room(conn, profile),
        }
    }

    // --- Lobbies and rooms, as the later key-value titles use them ----------

    fn on_enter_lobby(&mut self, conn: ConnId, lobby: LobbyId) -> Outcome {
        let current = self.sessions.get(&conn).and_then(|s| s.lobby);
        if current == Some(lobby) {
            let scrollback = self.lobby(lobby).map(Lobby::scrollback).unwrap_or_default();
            return Outcome::send(conn, Message::LobbyJoined { lobby, scrollback });
        }
        if current.is_none() {
            return self.on_join_lobby(conn, lobby);
        }
        // Checked before the old lobby is left, so a move that cannot finish
        // leaves the player where it was.
        let title = self.sessions.get(&conn).map(|s| s.title);
        match self.lobby(lobby) {
            Some(l) if Some(l.config.title) != title => {
                return Outcome::reject(conn, Operation::JoinLobby, Reject::NoSuchLobby)
            }
            Some(l) if l.occupants.len() >= l.config.capacity as usize => {
                return Outcome::reject(conn, Operation::JoinLobby, Reject::LobbyFull)
            }
            Some(_) => {}
            None => return Outcome::reject(conn, Operation::JoinLobby, Reject::NoSuchLobby),
        }
        let mut outcome = self.on_leave_lobby(conn);
        // The mover asked to enter a lobby, and the join below is its answer;
        // a departure notice addressed to it would answer nothing it sent.
        outcome.effects.retain(|e| {
            !matches!(e, crate::command::Effect::Send { conn: c, message: Message::LobbyLeft { .. } } if *c == conn)
        });
        let joined = self.on_join_lobby(conn, lobby);
        outcome.effects.extend(joined.effects);
        outcome.events.extend(joined.events);
        outcome
    }

    fn on_room_chat(
        &mut self,
        conn: ConnId,
        text: String,
        audience: crate::command::ChatAudience,
        echo: Option<[u8; 6]>,
    ) -> Outcome {
        if let Some(outcome) = self.verify_pin(conn, &text) {
            return outcome;
        }
        if self.swallowed(&text) {
            return Outcome::default();
        }
        let text = self.filter_line(conn, text);
        use crate::command::ChatAudience;
        // A paired quick match player holds a reservation before it takes its
        // seat, as for notices; the reservation's room is the one it chats in.
        let quick_match = self
            .sessions
            .get(&conn)
            .and_then(|s| Some((s.lobby?, s.quick_match?)));
        let Some((lobby, room)) = self.room_of(conn).or(quick_match) else {
            return Outcome::reject(conn, Operation::Chat, Reject::NotInRoom);
        };
        // A line empty after trimming is dropped (inferred).
        if text.trim().is_empty() {
            return Outcome::default();
        }
        if self.is_muted(conn) {
            return Outcome::reject(conn, Operation::Chat, Reject::Muted);
        }
        if text.len() > MAX_CHAT_LEN {
            return Outcome::reject(conn, Operation::Chat, Reject::NameTooLong);
        }
        let Some(profile) = self.profile_of(conn).cloned() else {
            return Outcome::reject(conn, Operation::Chat, Reject::NoProfileSelected);
        };
        let reserved = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| r.reserved.clone())
            .unwrap_or_default();
        let mut present = self.room_occupants(lobby, room);
        for c in reserved {
            if !present.contains(&c) {
                present.push(c);
            }
        }
        // The sender always hears its own line, as lobby chat does: its view is
        // the server's rather than a local echo.
        let recipients: Vec<ConnId> = present
            .into_iter()
            .filter(|c| {
                let id = self.profile_of(*c).map(|p| p.id);
                *c == conn
                    || match &audience {
                        ChatAudience::Everyone => true,
                        ChatAudience::Only(to) => id.is_some_and(|id| to.contains(&id)),
                        ChatAudience::Except(not) => !id.is_some_and(|id| not.contains(&id)),
                    }
            })
            .collect();
        let msg = ChatMessage {
            from: profile.id,
            from_name: profile.name.clone(),
            text: text.clone(),
            echo,
        };
        let mut outcome = Outcome::default()
            .with_broadcast(recipients, Message::ChatPosted(msg))
            .with_event(Event::ChatPosted {
                lobby,
                from: profile.id,
                text: text.clone(),
            });
        if let Some(log) = self.log_chat(conn, crate::command::ChatScope::Room, lobby, &text) {
            outcome = outcome.with_event(log);
        }
        outcome
    }

    /// Tell the lobby a room changed, at most [`ANNOUNCE_BURST`] times per
    /// [`ANNOUNCE_WINDOW_MS`] per room, and never twice with nothing changed.
    ///
    /// Each announcement reaches everyone in the lobby, and a room's owner can
    /// rename it as often as it likes. **Chosen**: a create, a join and a
    /// rename in quick succession, the most a legitimate room does at once,
    /// fit inside one window; a lobby that misses an announcement past that
    /// still reads the room right from its next room list.
    fn on_announce_room(&mut self, conn: ConnId, at_ms: u64, reach: Reach) -> Outcome {
        // Nothing to refuse: this follows a create or a join, and when that
        // was refused there is no room to announce and nobody waiting to hear.
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::default();
        };
        let Some(detail) = self.room_detail(lobby, room) else {
            return Outcome::default();
        };
        // A lobby that keeps player records is shown the room whole, its
        // occupants included: the captured PES6 session sends the creator and
        // the joiner the room record, and the host again when somebody joins
        // (inferred, docs/pes5-pes6-reference-facts.md, sections 5.6 and 7).
        let inside = if self.keeps_player_records(conn) {
            Vec::new()
        } else {
            match reach {
                Reach::Everyone => Vec::new(),
                Reach::ExceptRequester => vec![conn],
                Reach::OutsideRoom => self.room_occupants(lobby, room),
            }
        };
        let watchers: Vec<ConnId> = self
            .lobby(lobby)
            .map(|l| {
                l.occupants
                    .iter()
                    .copied()
                    .filter(|c| !inside.contains(c))
                    .collect()
            })
            .unwrap_or_default();
        let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) else {
            return Outcome::default();
        };
        if r.announced.as_ref() == Some(&detail) {
            return Outcome::default();
        }
        let (opened, count) = r.announce_window;
        if at_ms.saturating_sub(opened) >= ANNOUNCE_WINDOW_MS || at_ms < opened {
            r.announce_window = (at_ms, 1);
        } else if count >= ANNOUNCE_BURST {
            return Outcome::default();
        } else {
            r.announce_window.1 += 1;
        }
        r.announced = Some(detail.clone());
        Outcome::default().with_broadcast(watchers, Message::RoomUpdated(detail))
    }

    fn on_set_guest(&mut self, conn: ConnId, guest: Option<String>) -> Outcome {
        let Some(profile) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::SetGuest, Reject::NoProfileSelected);
        };
        // A guest with no name is still a guest: a second pad signed in as
        // nobody. `None` is what clears it.
        let guest = guest.map(Name::new);
        let mut outcome = Outcome::send(conn, Message::GuestSet { profile, guest });
        // The room's member list is where a guest is shown, so the room is
        // sent it again.
        if let Some((lobby, room)) = self.room_of(conn) {
            let peers = self.peer_records(lobby, room);
            let relay = self.relay_host(lobby, room);
            let occupants = self.room_occupants(lobby, room);
            outcome = outcome.with_broadcast(
                occupants,
                Message::PeerAddresses {
                    room,
                    peers,
                    relay,
                    arrived: None,
                },
            );
        }
        outcome
    }

    fn on_kick_from_room(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::KickFromRoom, Reject::NotInRoom);
        };
        if self.room_owner(lobby, room) != Some(conn) {
            return Outcome::reject(conn, Operation::KickFromRoom, Reject::NotRoomOwner);
        }
        let Some(by) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::KickFromRoom, Reject::NoProfileSelected);
        };
        if by == profile {
            return Outcome::reject(conn, Operation::KickFromRoom, Reject::CannotTargetSelf);
        }
        let target = self
            .room_occupants(lobby, room)
            .into_iter()
            .find(|c| self.profile_of(*c).is_some_and(|p| p.id == profile));
        let Some(target) = target else {
            return Outcome::reject(conn, Operation::KickFromRoom, Reject::NotInRoom);
        };
        let mut outcome = Outcome::default().with_broadcast(
            vec![target, conn],
            Message::KickedFromRoom { room, profile, by },
        );
        let removed = self.remove_from_room(target);
        outcome.effects.extend(removed.effects);
        outcome.events.extend(removed.events);
        outcome
    }

    /// Locate the room a connection is in, if any.
    fn room_of(&self, conn: ConnId) -> Option<(LobbyId, RoomId)> {
        let s = self.sessions.get(&conn)?;
        Some((s.lobby?, s.room?))
    }

    /// In a lobby that keeps player records, the room record to the whole
    /// lobby, ahead of the answer to a create or join, as the captured PES6
    /// session orders them. Marked as announced, so the announcement that
    /// follows the request does not send it again. Empty elsewhere.
    fn room_record_first(&mut self, conn: ConnId, lobby: LobbyId, room: RoomId) -> Outcome {
        if !self.keeps_player_records(conn) {
            return Outcome::default();
        }
        let Some(detail) = self.room_detail(lobby, room) else {
            return Outcome::default();
        };
        let everyone = self
            .lobby(lobby)
            .map(|l| l.occupants.clone())
            .unwrap_or_default();
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.announced = Some(detail.clone());
        }
        Outcome::default().with_broadcast(everyone, Message::RoomUpdated(detail))
    }

    fn room_name_limit(&self, conn: ConnId) -> usize {
        if self.keeps_player_records(conn) {
            MAX_FIXED_ROOM_NAME_LEN
        } else {
            MAX_ROOM_NAME_LEN
        }
    }

    fn room_match_time(&self, lobby: LobbyId, room: RoomId) -> Option<u8> {
        self.lobby(lobby)?.room(room)?.match_time
    }

    fn room_occupants(&self, lobby: LobbyId, room: RoomId) -> Vec<ConnId> {
        self.lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| r.occupants.clone())
            .unwrap_or_default()
    }

    /// Project a room into the detail clients are sent.
    fn room_detail(&self, lobby: LobbyId, room: RoomId) -> Option<RoomDetail> {
        let r = self.lobby(lobby)?.room(room)?;
        // Participants are numbered in the order they said they would play,
        // and that number is what the protocol carries (inferred). `entries` holds that order;
        // a participant it does not name (set by a path that records no entry)
        // follows, in join order.
        let mut participants: Vec<ConnId> = r
            .occupants
            .iter()
            .copied()
            .filter(|c| {
                self.sessions
                    .get(c)
                    .is_some_and(|s| s.participation == Participation::Playing)
            })
            .collect();
        participants.sort_by_key(|c| {
            r.entries
                .iter()
                .position(|(e, _)| e == c)
                .unwrap_or(usize::MAX)
        });
        let occupants = r
            .occupants
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let s = self.sessions.get(c)?;
                let profile = s.active_profile()?.id;
                Some(RoomOccupant {
                    profile,
                    is_owner: r
                        .owner
                        .filter(|o| r.occupants.contains(o))
                        .or(r.occupants.first().copied())
                        == Some(*c),
                    is_match_starter: r.match_state.phase != MatchPhase::Idle
                        && r.match_starter
                            .unwrap_or_else(|| r.occupants.first().copied().unwrap_or(*c))
                            == *c,
                    side: r.match_state.side_of(profile),
                    // The fixed-binary era's flag is the one `0x4366` sets: the
                    // captured PES6 room record shows 0 there for players who
                    // never asked to watch (observed,
                    // `corpus/captured-fb-match.jsonl`).
                    spectator: if s.title.era() == pes_proto::Era::FixedBinary {
                        s.watching
                    } else {
                        s.participation == Participation::Spectating
                    },
                    position: i as u8,
                    participant_slot: participants
                        .iter()
                        .position(|p| p == c)
                        .map(|slot| slot as u8),
                })
            })
            .collect();
        Some(RoomDetail {
            id: r.id,
            name: r.name.clone(),
            locked: r.password.is_some(),
            occupants,
            match_state: r.match_state.clone(),
            match_minutes: r.match_minutes,
            client_options: r.client_options.clone(),
        })
    }

    /// Publish a room's current state to everyone who is shown it.
    fn match_update(&self, lobby: LobbyId, room: RoomId) -> Outcome {
        let Some(detail) = self.room_detail(lobby, room) else {
            return Outcome::default();
        };
        Outcome::default().with_broadcast(
            self.room_audience(lobby, room),
            Message::RoomUpdated(detail),
        )
    }

    /// Who is shown a room's record when it changes. A lobby that keeps
    /// player records (the fixed-binary era) lists every room with its state,
    /// and every room record goes to the whole lobby (inferred);
    /// elsewhere the room itself, since the key-value titles announce rooms to
    /// their lobby on a path of their own.
    fn room_audience(&self, lobby: LobbyId, room: RoomId) -> Vec<ConnId> {
        let whole = self
            .lobby(lobby)
            .is_some_and(|l| l.config.title.spec().lobby_player_records);
        if whole {
            self.lobby(lobby)
                .map(|l| l.occupants.clone())
                .unwrap_or_default()
        } else {
            self.room_occupants(lobby, room)
        }
    }

    fn on_set_ready(&mut self, conn: ConnId, state: ReadyState) -> Outcome {
        let now = self.now;
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::SetReady, Reject::NotInRoom);
        };
        let Some(profile) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::SetReady, Reject::NoProfileSelected);
        };
        let steps = self
            .sessions
            .get(&conn)
            .is_some_and(|s| s.title.spec().steps_match_setup);
        let occupants = self.room_occupants(lobby, room);
        let participants: Vec<ConnId> = occupants
            .iter()
            .copied()
            .filter(|c| {
                self.sessions
                    .get(c)
                    .is_some_and(|s| s.participation == Participation::Playing)
            })
            .collect();

        // The connections playing as each side's captain, for the setup
        // screens only they complete.
        let captains: Vec<ConnId> = {
            let state = self
                .lobby(lobby)
                .and_then(|l| l.room(room))
                .map(|r| (r.match_state.home, r.match_state.away));
            participants
                .iter()
                .copied()
                .filter(|c| {
                    let me = self.sessions.get(c).and_then(|s| s.active);
                    state.is_some_and(|(h, a)| me.is_some() && (me == h || me == a))
                })
                .collect()
        };
        // A quick-match pairing's sides, should its readies start it: the
        // room's owner, the first searcher, at home.
        let pairing_sides = {
            let owner = self.room_owner(lobby, room);
            let profile_of = |c: ConnId| self.profile_of(c).map(|p| p.id);
            let home = owner.and_then(profile_of);
            let away = occupants
                .iter()
                .copied()
                .filter(|c| Some(*c) != owner)
                .find_map(profile_of);
            home.zip(away)
        };
        let next_match_id = self.next_match_id;
        let mut pairing_started = None;
        let mut advanced = None;
        let mut leaving_results = false;
        let mut again = false;
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            let finished = matches!(
                r.match_state.phase,
                MatchPhase::Finished | MatchPhase::SeriesEnding
            );
            let setting_up = steps
                && r.match_state.phase == MatchPhase::TeamSelect
                && r.match_state.setup_step < crate::model::SETUP_STEPS;
            match (finished, state) {
                // After a match the same control means "play again", with the
                // team selection either kept or thrown away. Treating these as
                // "not ready" would leave the room stuck on the results screen.
                //
                // Where the title steps through the pre-match screens, a new
                // choice of teams goes back to team selection and the same
                // teams to formation (inferred,
                // docs/pes5-pes6-reference-facts.md, section 7).
                (true, ReadyState::PlayAgainNewTeams) => {
                    again = true;
                    // The sides stay; only the teams are chosen again.
                    r.match_state = MatchState {
                        home: r.match_state.home,
                        away: r.match_state.away,
                        extras: r.match_state.extras.clone(),
                        ..MatchState::default()
                    };
                    r.match_state.phase = MatchPhase::TeamSelect;
                    if steps {
                        r.match_state.setup_step = 2;
                    }
                    r.ready.clear();
                }
                (true, ReadyState::PlayAgainSameTeams) => {
                    again = true;
                    // Sides and chosen teams survive; the score, clock and
                    // reported state do not.
                    r.match_state = MatchState {
                        phase: if steps {
                            MatchPhase::TeamSelect
                        } else {
                            MatchPhase::Ready
                        },
                        home: r.match_state.home,
                        away: r.match_state.away,
                        extras: r.match_state.extras.clone(),
                        home_team: r.match_state.home_team,
                        away_team: r.match_state.away_team,
                        setup_step: if steps { 4 } else { 0 },
                        ..MatchState::default()
                    };
                    r.ready.clear();
                }
                (true, ReadyState::NotReady) => {
                    // Leaving the results screen: the player stops taking part,
                    // and the room is idle again once nobody is left on it, or
                    // ending its series while somebody is (inferred).
                    r.ready.retain(|c| *c != conn);
                    leaving_results = true;
                }
                // A pre-match screen: when every participant has said ready
                // the room moves to the next one and the room is told the new
                // phase (inferred, docs/pes5-pes6-reference-facts.md, section
                // 7). A room with no participants never moves, since no ready
                // is awaited from anyone.
                _ if setting_up => {
                    r.ready.retain(|c| *c != conn);
                    if state.is_ready() {
                        r.ready.push(conn);
                    }
                    // Kit and formation (steps 3 and 4) are the team leaders'
                    // screens: only the captains' readies are awaited there,
                    // and team selection (step 2) ends only once both teams
                    // are chosen (inferred).
                    let step = r.match_state.setup_step;
                    let awaited: Vec<ConnId> = if matches!(step, 3 | 4) {
                        participants
                            .iter()
                            .copied()
                            .filter(|c| captains.contains(c))
                            .collect()
                    } else {
                        participants.clone()
                    };
                    let teams_chosen = step != 2
                        || (r.match_state.home_team.is_some() && r.match_state.away_team.is_some());
                    let all = !awaited.is_empty()
                        && awaited.iter().all(|c| r.ready.contains(c))
                        && teams_chosen;
                    if all {
                        r.match_state.setup_step += 1;
                        r.ready.clear();
                        advanced = Some(r.match_state.setup_step);
                    }
                }
                _ => {
                    r.ready.retain(|c| *c != conn);
                    if state.is_ready() {
                        r.ready.push(conn);
                    }
                    if r.match_state.phase == MatchPhase::Idle {
                        r.match_state.phase = MatchPhase::Ready;
                    }
                }
            }
            // A quick-match pairing readied with the room's own request
            // (PES6's Competition, OBSERVED: a ready from each after team
            // selection and no state report) kicks off as its quick-match
            // report would.
            if r.quick_match.is_some()
                && matches!(
                    r.match_state.phase,
                    MatchPhase::Idle | MatchPhase::Ready | MatchPhase::TeamSelect
                )
                && occupants.len() >= 2
                && occupants.iter().all(|c| r.ready.contains(c))
            {
                if let Some((home, away)) = pairing_sides {
                    let match_id = MatchId(next_match_id);
                    r.match_id = Some(match_id);
                    r.match_state.home = Some(home);
                    r.match_state.away = Some(away);
                    r.match_state.phase = MatchPhase::Playing;
                    r.kicked_off_at = now;
                    r.ready.clear();
                    r.last_result.clear();
                    pairing_started = Some((match_id, home, away));
                }
            }
        }
        if pairing_started.is_some() {
            self.next_match_id += 1;
        }
        if leaving_results {
            if let Some(s) = self.sessions.get_mut(&conn) {
                s.participation = Participation::default();
            }
            let anyone = self.room_occupants(lobby, room).iter().any(|c| {
                self.sessions
                    .get(c)
                    .is_some_and(|s| s.participation == Participation::Playing)
            });
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                if anyone {
                    r.match_state.phase = MatchPhase::SeriesEnding;
                } else {
                    r.match_state = MatchState::default();
                    r.match_id = None;
                }
            }
        }
        // A new match of the series gets its own id, so it is recorded like the
        // first; without one the second match of a series left no result.
        let mut rematch = None;
        if again {
            let match_id = MatchId(self.next_match_id);
            self.next_match_id += 1;
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                r.match_id = Some(match_id);
                r.last_result.clear();
                if let (Some(home), Some(away)) = (r.match_state.home, r.match_state.away) {
                    rematch = Some((match_id, home, away));
                }
            }
        }
        // PES5 starts its match when both players in the room are ready: the
        // room hears `0x4344` and play begins, the owner at home (inferred:
        // readies are counted to two and the start sent then).
        let mut started = None;
        if !steps && self.keeps_player_records(conn) {
            let owner = self.room_owner(lobby, room);
            let ready_all = self
                .lobby(lobby)
                .and_then(|l| l.room(room))
                .is_some_and(|r| {
                    r.occupants.len() >= 2
                        && r.occupants.iter().all(|c| r.ready.contains(c))
                        && r.match_state.phase != MatchPhase::Playing
                });
            if ready_all {
                let occupants = self.room_occupants(lobby, room);
                let profile_of = |c: ConnId| self.profile_of(c).map(|p| p.id);
                let home = owner.and_then(profile_of);
                let away = occupants
                    .iter()
                    .copied()
                    .filter(|c| Some(*c) != owner)
                    .find_map(profile_of);
                if let (Some(home), Some(away)) = (home, away) {
                    let now = self.now;
                    let match_id = MatchId(self.next_match_id);
                    self.next_match_id += 1;
                    if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                        let teams = (r.match_state.home_team, r.match_state.away_team);
                        r.match_id = Some(match_id);
                        r.match_state = MatchState {
                            phase: MatchPhase::Playing,
                            home: Some(home),
                            away: Some(away),
                            home_team: teams.0,
                            away_team: teams.1,
                            ..MatchState::default()
                        };
                        r.ready.clear();
                        r.exits.clear();
                        r.last_result.clear();
                        r.kicked_off_at = now;
                    }
                    started = Some((match_id, home, away));
                }
            }
        }

        let occupants = self.room_occupants(lobby, room);
        // On a stepping title the notice goes to the other occupants only, as
        // the captured PES6 session shows (`0x4371` never reaches the player
        // who sent the ready), and first. PES5 tells the whole room on its own
        // id.
        // PES5's ready goes to the other occupants only too (inferred).
        let hear: Vec<ConnId> = if steps || self.keeps_player_records(conn) {
            occupants.iter().copied().filter(|c| *c != conn).collect()
        } else {
            occupants.clone()
        };
        let changed = Message::ReadyChanged {
            profile,
            ready: state.is_ready(),
            code: state.code(),
        };
        let mut outcome = if steps {
            Outcome::default()
                .with_broadcast(hear, changed)
                .with_send(conn, Message::ReadyAcknowledged)
        } else {
            Outcome::send(conn, Message::ReadyAcknowledged).with_broadcast(hear, changed)
        };
        if let Some(step) = advanced {
            outcome =
                outcome.with_broadcast(occupants.clone(), Message::MatchSetupAdvanced { step });
        }
        if let Some((match_id, home, away)) = rematch {
            outcome = outcome.with_event(Event::MatchStarted {
                match_id,
                room,
                home,
                away,
            });
        }
        // A client that entered through PES6's Competition runs its own match
        // state machine off the room phase byte it is sent on `0x4344` (READ:
        // `0xa59e30` states 5, 7 and 9 wait for the byte to reach 5, 6 and 7
        // before it advances to the result step that sends `0x8140`). A
        // quick-match pairing otherwise never sends one, so the machine sat in
        // state 5 and the result report was never sent (OBSERVED 2026-10-22).
        if pairing_started.is_some()
            && self
                .sessions
                .get(&conn)
                .is_some_and(|s| s.legacy_quick_match)
        {
            outcome = outcome.with_broadcast(
                occupants.clone(),
                Message::MatchSetupAdvanced {
                    step: crate::model::SETUP_STEPS,
                },
            );
        }
        if let Some((match_id, home, away)) = pairing_started {
            outcome = outcome.with_event(Event::MatchStarted {
                match_id,
                room,
                home,
                away,
            });
        }
        if let Some((match_id, home, away)) = started {
            for c in &occupants {
                self.schedule_history(*c);
            }
            outcome = outcome
                .with_broadcast(
                    occupants.clone(),
                    Message::MatchStarting {
                        participants: vec![home, away],
                    },
                )
                .with_event(Event::MatchStarted {
                    match_id,
                    room,
                    home,
                    away,
                });
        }
        if let Some(detail) = self.room_detail(lobby, room) {
            outcome = outcome.with_broadcast(
                self.room_audience(lobby, room),
                Message::RoomUpdated(detail),
            );
        }
        outcome
    }

    /// Take a player out of the match.
    ///
    /// Only the room's owner may do this to somebody else, a player may do it
    /// to themselves, and the target must be in the same room. None of that is
    /// checked by the recorded session, which happily accepts a profile id from
    /// anywhere; checking here costs nothing and closes the obvious abuse.
    fn on_cancel_participation_for(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::CancelParticipationFor, Reject::NotInRoom);
        };
        let target = self
            .sessions
            .iter()
            .find(|(_, s)| s.active == Some(profile) && s.room == Some(room))
            .map(|(c, _)| *c);
        let Some(target) = target else {
            return Outcome::reject(conn, Operation::CancelParticipationFor, Reject::NotInRoom);
        };
        if target != conn && self.room_owner(lobby, room) != Some(conn) {
            return Outcome::reject(
                conn,
                Operation::CancelParticipationFor,
                Reject::NotRoomOwner,
            );
        }

        let now = self.now;
        if let Some(s) = self.sessions.get_mut(&target) {
            s.participation = Participation::Spectating;
            if target != conn {
                s.participation_cancelled_at = Some(now);
            }
        }
        self.participation_update(lobby, room).with_send(
            conn,
            Message::Accepted {
                operation: Operation::CancelParticipationFor,
            },
        )
    }

    /// Tell a room who of its occupants is taking part: every occupant, with
    /// its position and its participant slot.
    fn participation_update(&self, lobby: LobbyId, room: RoomId) -> Outcome {
        let Some(detail) = self.room_detail(lobby, room) else {
            return Outcome::default();
        };
        let conns = self.room_occupants(lobby, room);
        Outcome::default().with_broadcast(
            conns,
            Message::ParticipationChanged {
                occupants: detail.occupants,
            },
        )
    }

    /// Assign players to sides. This is what creates a match.
    fn on_assign_sides(
        &mut self,
        conn: ConnId,
        slots: Vec<SideAssignment>,
        request: Vec<u8>,
    ) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::AssignSides, Reject::NotInRoom);
        };
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.match_state.phase = MatchPhase::TeamSelect;
            // A slot flagged as its side's leader is that side's captain (READ:
            // a client's team-selection step runs only on the leaders it
            // computed, so captains taken from slot position leave a leader's
            // pick refused and the room waiting for a pick nobody sends). A
            // request that flags nobody has slots 0 and 1 as the captains,
            // each on the side its slot names, and two captains naming one
            // side put the second on the other (inferred). An empty slot
            // (profile 0) is nobody: an empty slot 0 does not promote slot 2.
            // Captains picked at the start by join order stand only until a
            // client says otherwise.
            let (home, away, extras) = side_captains(&slots);
            if home.is_some() || away.is_some() {
                r.match_state.home = home;
                r.match_state.away = away;
            }
            r.match_state.extras = extras;
        }
        let occupants = self.room_occupants(lobby, room);
        // The sender is answered before the room hears the sides, as the
        // captured PES6 session shows (`0x436a`, then `0x436b`).
        let mut outcome = Outcome::send(conn, Message::SidesAcknowledged)
            .with_broadcast(occupants, Message::SidesAssigned { slots, request });
        if let Some(detail) = self.room_detail(lobby, room) {
            outcome = outcome.with_broadcast(
                self.room_audience(lobby, room),
                Message::RoomUpdated(detail),
            );
        }
        outcome
    }

    /// Relay game settings unchanged.
    fn on_set_game_settings(&mut self, conn: ConnId, settings: Vec<u8>) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::SetGameSettings, Reject::NotInRoom);
        };
        let occupants = self.room_occupants(lobby, room);
        // Answered before the room hears them (inferred,
        // docs/pes5-pes6-reference-facts.md, section 7).
        if let (Some(r), Some(first)) = (
            self.lobby_mut(lobby).and_then(|l| l.room_mut(room)),
            settings.first(),
        ) {
            r.match_time = Some(*first);
            r.settings = Some(settings.clone());
        }
        // Then the room record, after every settings change (inferred), to
        // whoever is shown the room.
        Outcome::send(conn, Message::GameSettingsAcknowledged)
            .with_broadcast(occupants, Message::GameSettings(settings))
            .merged(self.match_update(lobby, room))
    }

    fn on_start_match(&mut self, conn: ConnId) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::StartMatch, Reject::NotInRoom);
        };
        // Chosen: the owner, whom the captured match shows starting it, or a
        // player who has said they are playing. A spectator starting a match
        // would pick its captains for them.
        let playing = self
            .sessions
            .get(&conn)
            .is_some_and(|s| s.participation == Participation::Playing);
        if self.room_owner(lobby, room) != Some(conn) && !playing {
            return Outcome::reject(conn, Operation::StartMatch, Reject::NotACaptain);
        }

        // Captains are the first two occupants in join order. Deliberately not
        // filtered by participation: that is a separate toggle, and a match was
        // observed running with the participant list empty.
        let participants: Vec<(ConnId, ProfileId)> = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| {
                r.occupants
                    .iter()
                    .filter_map(|c| Some((*c, self.sessions.get(c)?.active_profile()?.id)))
                    .collect()
            })
            .unwrap_or_default();

        if participants.len() < 2 {
            return Outcome::reject(conn, Operation::StartMatch, Reject::WrongPhase);
        }

        let home = participants[0].1;
        let away = participants[1].1;
        let match_id = MatchId(self.next_match_id);
        self.next_match_id += 1;

        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.match_id = Some(match_id);
            r.match_starter = Some(conn);
            r.match_state = MatchState {
                phase: MatchPhase::TeamSelect,
                home: Some(home),
                away: Some(away),
                ..MatchState::default()
            };
            // A ready said before the start counts for nothing on side
            // selection, the first screen the start opens.
            r.ready.clear();
            r.last_result.clear();
        }

        let occupants = self.room_occupants(lobby, room);
        // The notice names the players taking part, in slot order, and only
        // them (inferred: the participant list, zero-padded). Captains stay the first two occupants above until a
        // side assignment says otherwise.
        let mut playing: Vec<(u8, ProfileId)> = self
            .room_detail(lobby, room)
            .map(|d| {
                d.occupants
                    .iter()
                    .filter_map(|o| Some((o.participant_slot?, o.profile)))
                    .collect()
            })
            .unwrap_or_default();
        playing.sort();
        let ids: Vec<ProfileId> = playing.into_iter().map(|(_, p)| p).collect();
        for c in &occupants {
            self.schedule_history(*c);
        }
        self.match_update(lobby, room)
            .with_broadcast(occupants, Message::MatchStarting { participants: ids })
            .with_send(conn, Message::MatchStartAcknowledged)
            .with_event(Event::MatchStarted {
                match_id,
                room,
                home,
                away,
            })
    }

    fn on_select_team(&mut self, conn: ConnId, team: u16) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::SelectTeam, Reject::NotInRoom);
        };
        let Some(profile) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::SelectTeam, Reject::NoProfileSelected);
        };

        // Only the two captains choose teams: a spectator or a second player on
        // a side must not overwrite its captain's choice. In the fixed-binary
        // era anyone else is still answered as though it were taken: every
        // `0x4373` is answered with success (inferred), and a refusal is a reply
        // that client may never get.
        // PES5 has no side assignment: the owner plays at home and the other
        // player away, fixed by the first team pick (inferred: the match is
        // created on `0x4366`).
        let steps = self
            .sessions
            .get(&conn)
            .is_some_and(|s| s.title.spec().steps_match_setup);
        if !steps && self.keeps_player_records(conn) {
            let owner = self.room_owner(lobby, room);
            let occupants = self.room_occupants(lobby, room);
            let home = owner.and_then(|c| self.profile_of(c).map(|p| p.id));
            let away = occupants
                .iter()
                .copied()
                .filter(|c| Some(*c) != owner)
                .find_map(|c| self.profile_of(c).map(|p| p.id));
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                // A team pick opens a fresh match: whatever the last one left
                // (a match nobody concluded, a result screen) is replaced, with
                // the sides and teams kept and the score, kickoff time and exits
                // reset (inferred). Without this a room whose match was never
                // concluded stays Playing, and its readies never start another.
                if matches!(
                    r.match_state.phase,
                    MatchPhase::Playing | MatchPhase::Finished | MatchPhase::SeriesEnding
                ) {
                    r.match_state = MatchState {
                        home: r.match_state.home,
                        away: r.match_state.away,
                        home_team: r.match_state.home_team,
                        away_team: r.match_state.away_team,
                        ..MatchState::default()
                    };
                    r.exits.clear();
                    r.pending_exit = None;
                    r.kicked_off_at = 0;
                    r.match_id = None;
                }
                if r.match_state.home.is_none() {
                    r.match_state.home = home;
                }
                if r.match_state.away.is_none() {
                    r.match_state.away = away;
                }
            }
        }
        let captain = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .is_some_and(|r| {
                r.match_state.home == Some(profile) || r.match_state.away == Some(profile)
            });
        if !captain && !self.keeps_player_records(conn) {
            return Outcome::reject(conn, Operation::SelectTeam, Reject::NotACaptain);
        }
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            if r.match_state.home == Some(profile) {
                r.match_state.home_team = Some(team);
            } else if r.match_state.away == Some(profile) {
                r.match_state.away_team = Some(team);
            }
        }

        // The picker is answered, and only the picker (inferred); broadcasting the acknowledgement would send a reply packet to players
        // who sent no request, and a reply id is exactly what a client matches
        // against something it is still waiting on.
        let outcome = Outcome::send(conn, Message::TeamSelected { profile, team });

        // Whether the rest of the room hears about it is a difference between
        // the generations, not between their spellings. See
        // `TitleSpec::publishes_team_selection`.
        let publishes = self
            .sessions
            .get(&conn)
            .is_none_or(|s| s.title.spec().publishes_team_selection);
        if !publishes {
            return outcome;
        }
        let Some(detail) = self.room_detail(lobby, room) else {
            return outcome;
        };
        outcome.with_broadcast(
            self.room_audience(lobby, room),
            Message::RoomUpdated(detail),
        )
    }

    /// A key-value client's `CMD_SET_FORFEITEDGAMEEND`: its peer link broke.
    /// The report says its sender lost the peer, not which machine failed, so
    /// it is not believed on its own (CHOSEN; the client carries no evidence
    /// of the cause). The server's own view decides:
    ///
    /// - the other side's connection drops within [`FORFEIT_GRACE_SECS`]: the
    ///   walkout path concludes the match against the player who dropped, so
    ///   the forfeit goes to the one still connected, whoever reported first;
    /// - the other side reports a forfeit too: each lost the other and both
    ///   are still connected, a no contest;
    /// - nothing else happens within the grace: both are connected and the
    ///   match ended badly, a no contest ([`World::settle_forfeit_reports`]).
    ///
    /// `None` when the report is not one to defer (not a kicked-off key-value
    /// match the sender is on a side of), which the ordinary path handles.
    fn judge_forfeit_report(&mut self, conn: ConnId) -> Option<Outcome> {
        let session = self.sessions.get(&conn)?;
        if session.title.era() != pes_proto::Era::KeyValue {
            return None;
        }
        let reporter = self.profile_of(conn)?.id;
        let (lobby, room) = self.room_of(conn)?;
        let coop = self.coop_match(lobby, room).cloned();
        let r = self.lobby(lobby)?.room(room)?;
        if !r.kicked_off || r.match_state.state == RESULT_SENT {
            return None;
        }
        let side = team_side(&r.match_state, coop.as_ref(), reporter)?;
        let Some((first, _)) = self.pending_forfeits.get(&(lobby, room)).copied() else {
            self.pending_forfeits
                .insert((lobby, room), (conn, self.now));
            return Some(Outcome::default());
        };
        let first_side = self
            .profile_of(first)
            .and_then(|p| team_side(&r.match_state, coop.as_ref(), p.id));
        if first_side == Some(side) {
            return Some(Outcome::default());
        }
        self.pending_forfeits.remove(&(lobby, room));
        let at = self.now;
        Some(self.apply_match_report(
            conn,
            crate::command::MatchReport::Ended {
                reason: crate::command::MatchEndReason::Abnormal,
            },
            at,
        ))
    }

    /// Forfeit reports whose grace ran out with both sides still connected:
    /// a no contest. Reports whose match has ended some other way are
    /// dropped.
    fn settle_forfeit_reports(&mut self) -> Outcome {
        let now = self.now;
        let due: Vec<((LobbyId, RoomId), ConnId)> = self
            .pending_forfeits
            .iter()
            .filter(|(_, (_, at))| now - *at >= FORFEIT_GRACE_SECS)
            .map(|(k, (c, _))| (*k, *c))
            .collect();
        let mut outcome = Outcome::default();
        for (key, conn) in due {
            self.pending_forfeits.remove(&key);
            let live = self.room_of(conn) == Some(key)
                && self
                    .lobby(key.0)
                    .and_then(|l| l.room(key.1))
                    .is_some_and(|r| r.kicked_off && r.match_state.state != RESULT_SENT);
            if live {
                outcome = outcome.merged(self.apply_match_report(
                    conn,
                    crate::command::MatchReport::Ended {
                        reason: crate::command::MatchEndReason::Abnormal,
                    },
                    now,
                ));
            }
        }
        outcome
    }

    fn on_report_match_state(&mut self, conn: ConnId, playing: bool, state: u8) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::ReportMatchState, Reject::NotInRoom);
        };
        let mut ended = false;
        let now = self.now;
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            // Only a room that got as far as team selection can start playing.
            if playing && r.match_state.phase == MatchPhase::TeamSelect {
                r.match_state.phase = MatchPhase::Playing;
                r.kicked_off_at = now;
            }
            ended = !playing && r.match_state.phase == MatchPhase::Playing;
            r.match_state.state = state;
        }
        // The result is recorded when the client says the match is over
        // (inferred). Setting the phase here without recording
        // left nothing for the return to the menu to record, since
        // `finish_match` only closes a match still in progress.
        // A competition's qualifying match ends on this report as well as on
        // the return to the menu (`on_end_match`); the sides are taken before
        // closing the match clears them. OBSERVED 2026-10-22: both PES6
        // clients send their state-10 report first, so without this the
        // match never reached the qualifying table or the report judgement.
        let qualifying = ended
            .then(|| {
                self.lobby(lobby).and_then(|l| l.room(room)).map(|r| {
                    (
                        r.quick_match.map(|c| c.mode),
                        (r.match_state.home, r.match_state.away),
                    )
                })
            })
            .flatten();
        let finished = if ended {
            self.finish_match(lobby, room, None)
        } else {
            None
        };
        // The room record, then the answer, as the captured session orders them.
        let mut outcome = self
            .match_update(lobby, room)
            .with_send(conn, Message::MatchStateAcknowledged);
        if let Some((events, score)) = finished {
            let occupants = self.room_occupants(lobby, room);
            outcome = outcome.with_broadcast(occupants, Message::MatchFinished { room, score });
            outcome.events.extend(events);
            if let Some((mode, (Some(home), Some(away)))) = qualifying {
                let winner = match score.home.cmp(&score.away) {
                    std::cmp::Ordering::Greater => Some(Side::Home),
                    std::cmp::Ordering::Less => Some(Side::Away),
                    std::cmp::Ordering::Equal => None,
                };
                outcome = outcome.merged(self.qualifying_result(
                    mode,
                    (Some(home), Some(away)),
                    winner,
                    score,
                ));
            }
        }
        outcome
    }

    /// Make `profile` the connection's active one and record it in
    /// [`World::directory`], as the login service's selection does. Without the
    /// directory entry a player first seen since start-up is dropped from every
    /// member and friends list built from it (OBSERVED on PES 2012: a member
    /// who had just joined a community was missing from its member list, and
    /// the client paged `CMD_GET_COMMU_MEMBERLIST` without end looking for
    /// itself).
    fn activate_lobby_profile(&mut self, conn: ConnId, profile: &Profile) {
        let Some(s) = self.sessions.get_mut(&conn) else {
            return;
        };
        s.active = Some(profile.id);
        if let Some(account) = s.account.as_ref().map(|a| a.id) {
            self.directory
                .insert(account, (profile.id, profile.name.clone()));
        }
    }

    /// Select a profile by the slot it occupies.
    ///
    /// The lobby service names a profile by position; the login service names it
    /// by id. Only the World knows what is in each slot, so the resolution
    /// happens here rather than in a title profile that would have to keep a
    /// copy of the list to do it.
    fn on_select_profile_slot(&mut self, conn: ConnId, slot: u8) -> Outcome {
        let Some(profile) = self
            .sessions
            .get(&conn)
            .and_then(|s| s.profiles.iter().find(|p| p.slot == slot).cloned())
        else {
            return Outcome::reject(conn, Operation::SelectProfileSlot, Reject::NoSuchSlot);
        };
        self.activate_lobby_profile(conn, &profile);
        // The same record `0x4102` answers with, rank and recent teams
        // included (inferred: `0x4100`'s `0x4103` is that record).
        let profile = self.profile_as_shown(conn, profile);
        Outcome::send(conn, Message::LobbyProfileSelected(Box::new(profile)))
    }

    /// Select a profile by name.
    ///
    /// Matched case-insensitively, because the client does not guarantee the
    /// case it sends back matches the case it registered.
    fn on_select_profile_named(&mut self, conn: ConnId, name: &str) -> Outcome {
        let wanted = name.trim().to_uppercase();
        let found = self
            .sessions
            .get(&conn)
            .and_then(|s| {
                s.profiles
                    .iter()
                    .find(|p| p.name.as_str().to_uppercase() == wanted)
            })
            .cloned();
        let Some(profile) = found else {
            return Outcome::reject(conn, Operation::SelectProfileNamed, Reject::NoSuchSlot);
        };
        self.activate_lobby_profile(conn, &profile);
        let profile = self.profile_as_shown(conn, profile);
        Outcome::send(conn, Message::LobbyProfileSelected(Box::new(profile)))
    }

    /// Store a favourite player on the active profile.
    fn on_set_favourite_player(&mut self, conn: ConnId, player: i32) -> Outcome {
        let Some(profile) = self.sessions.get(&conn).and_then(|s| s.active) else {
            return Outcome::reject(
                conn,
                Operation::SetFavouritePlayer,
                Reject::NoProfileSelected,
            );
        };
        if let Some(s) = self.sessions.get_mut(&conn) {
            if let Some(p) = s.profiles.iter_mut().find(|p| p.id == profile) {
                p.favourite_player = player;
            }
        }
        Outcome::send(conn, Message::FavouritePlayerSet)
            .merged(self.profile_extras_saved(conn, profile))
    }

    /// Attribute a client's own record to the profile it is playing as.
    ///
    /// Nothing is sent: see [`Command::SaveProfileData`]. A connection with no
    /// profile selected is refused, because a record with nobody to belong to
    /// could only be stored against a guess.
    fn on_save_profile_data(
        &mut self,
        conn: ConnId,
        key: String,
        fields: Vec<(String, String)>,
    ) -> Outcome {
        let Some(profile) = self.sessions.get(&conn).and_then(|s| s.active) else {
            return Outcome::reject(conn, Operation::SaveProfileData, Reject::NoProfileSelected);
        };
        Outcome::default().with_event(Event::ProfileDataSaved {
            profile,
            key,
            fields,
        })
    }

    /// Take one of the client's two settings blobs.
    ///
    /// Stored and not read. A slot outside the two the client has is ignored
    /// rather than growing the array, because the client only ever sends two and
    /// anything else is a frame this server has misread.
    ///
    /// Kept on the account's profiles as well as the session's, so the next
    /// connection has them, and saved under [`SETTINGS_DATA_KEY`] so a restart
    /// does too; settings are per profile (inferred).
    fn on_upload_settings(&mut self, conn: ConnId, slot: u8, blob: Vec<u8>) -> Outcome {
        let Some(profile) = self.sessions.get(&conn).and_then(|s| s.active) else {
            return Outcome::reject(conn, Operation::UploadSettings, Reject::NoProfileSelected);
        };
        if !self.store_settings {
            return Outcome::default();
        }
        if slot as usize >= crate::model::SETTINGS_SLOTS {
            return Outcome::default();
        }
        let account = self
            .sessions
            .get(&conn)
            .and_then(|s| s.account.as_ref().map(|a| a.id));
        if let Some(s) = self.sessions.get_mut(&conn) {
            if let Some(p) = s.profiles.iter_mut().find(|p| p.id == profile) {
                p.settings[slot as usize] = Some(blob.clone());
            }
        }
        self.restore_settings(account, profile, slot, blob.clone());
        // No reply. The client uploads both blobs and then asks for the store to
        // be committed on its own packet, which is where the acknowledgement is.
        let hex: String = blob.iter().map(|b| format!("{b:02x}")).collect();
        Outcome::default().with_event(Event::ProfileDataSaved {
            profile,
            key: format!("{SETTINGS_DATA_KEY}{slot}"),
            fields: vec![("blob".into(), hex)],
        })
    }

    /// A profile's comment and favourites changed on `conn`'s copy: carry them
    /// to the account's copy, so the next connection has them, and save them
    /// under [`PROFILE_EXTRAS_KEY`] so a restart does too.
    fn profile_extras_saved(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let account = self
            .sessions
            .get(&conn)
            .and_then(|s| s.account.as_ref().map(|a| a.id));
        let Some(current) = self
            .sessions
            .get(&conn)
            .and_then(|s| s.profiles.iter().find(|p| p.id == profile).cloned())
        else {
            return Outcome::default();
        };
        self.restore_profile_extras(
            account,
            profile,
            current.comment.clone(),
            current.favourite_player,
            current.favourite_team,
        );
        self.restore_profile_card(account, profile, current.card.clone());
        let mut fields = vec![
            ("comment".into(), current.comment),
            (
                "favourite_player".into(),
                current.favourite_player.to_string(),
            ),
            ("favourite_team".into(), current.favourite_team.to_string()),
        ];
        if !current.card.is_empty() {
            fields.push((
                "card".into(),
                current.card.iter().map(|b| format!("{b:02x}")).collect(),
            ));
        }
        Outcome::default().with_event(Event::ProfileDataSaved {
            profile,
            key: PROFILE_EXTRAS_KEY.into(),
            fields,
        })
    }

    /// Put a profile's comment and favourites back on the account's copy.
    /// `account` may be `None` at startup, when the profile is found by id.
    pub fn restore_profile_extras(
        &mut self,
        account: Option<UserId>,
        profile: ProfileId,
        comment: String,
        favourite_player: i32,
        favourite_team: u16,
    ) {
        for (user, list) in self.account_profiles.iter_mut() {
            if account.is_some_and(|a| a != *user) {
                continue;
            }
            if let Some(p) = list.iter_mut().find(|p| p.id == profile) {
                p.comment = comment;
                p.favourite_player = favourite_player;
                p.favourite_team = favourite_team;
                return;
            }
        }
    }

    /// Put a profile's PES 2009 card back on the account's copy. `account`
    /// may be `None` at startup, when the profile is found by id.
    pub fn restore_profile_card(
        &mut self,
        account: Option<UserId>,
        profile: ProfileId,
        card: Vec<u8>,
    ) {
        for (user, list) in self.account_profiles.iter_mut() {
            if account.is_some_and(|a| a != *user) {
                continue;
            }
            if let Some(p) = list.iter_mut().find(|p| p.id == profile) {
                p.card = card;
                return;
            }
        }
    }

    /// Put a stored settings blob back on the account's copy of a profile.
    /// `account` may be `None` at startup, when the profile is found by id.
    pub fn restore_settings(
        &mut self,
        account: Option<UserId>,
        profile: ProfileId,
        slot: u8,
        blob: Vec<u8>,
    ) {
        if slot as usize >= crate::model::SETTINGS_SLOTS {
            return;
        }
        for (user, list) in self.account_profiles.iter_mut() {
            if account.is_some_and(|a| a != *user) {
                continue;
            }
            if let Some(p) = list.iter_mut().find(|p| p.id == profile) {
                p.settings[slot as usize] = Some(blob);
                return;
            }
        }
    }

    /// Hand back the settings this profile uploaded.
    ///
    /// **Both or neither.** Half a settings set would be applied over the other
    /// half of whatever the player currently has, so a profile missing either
    /// blob is reported as having none. The recorded session checks for exactly this.
    fn on_request_settings(&mut self, conn: ConnId) -> Outcome {
        let Some(profile) = self.sessions.get(&conn).and_then(|s| s.active) else {
            return Outcome::reject(conn, Operation::RequestSettings, Reject::NoProfileSelected);
        };
        let stored = self
            .sessions
            .get(&conn)
            .and_then(|s| s.profiles.iter().find(|p| p.id == profile))
            .map(|p| &p.settings);
        let blobs = match stored {
            Some([Some(a), Some(b)]) if self.store_settings => vec![a.clone(), b.clone()],
            _ => Vec::new(),
        };
        Outcome::send(conn, Message::Settings { profile, blobs })
    }

    /// Set the room's match length.
    ///
    /// The owner's to set. Anyone else asking is refused rather than ignored,
    /// because a client that changed a setting and saw nothing happen has no way
    /// to tell that from a lost packet.
    ///
    /// The change goes to the whole lobby, not just the room: match length is
    /// part of the room record in the list players choose from, so a watcher
    /// deciding which room to join needs it.
    fn on_set_match_time(&mut self, conn: ConnId, minutes: u8) -> Outcome {
        let outcome = self.set_match_time(conn, minutes);
        if !self.room_rules.match_time_always_ok {
            return outcome;
        }
        // Every refusal becomes the success answer, with nothing changed.
        let refused = outcome.effects.iter().any(|e| {
            matches!(
                e,
                crate::Effect::Send {
                    message: Message::Rejected {
                        operation: Operation::SetMatchTime,
                        ..
                    },
                    ..
                }
            )
        });
        if refused {
            Outcome::send(conn, Message::MatchTimeSet { minutes })
        } else {
            outcome
        }
    }

    fn set_match_time(&mut self, conn: ConnId, minutes: u8) -> Outcome {
        let session = self.sessions.get(&conn);
        let (Some(lobby), Some(room)) =
            (session.and_then(|s| s.lobby), session.and_then(|s| s.room))
        else {
            return Outcome::reject(conn, Operation::SetMatchTime, Reject::NotInRoom);
        };
        if self.room_owner(lobby, room) != Some(conn) && !self.room_rules.match_time_from_anyone {
            return Outcome::reject(conn, Operation::SetMatchTime, Reject::NotACaptain);
        }
        match self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            Some(r) => r.match_minutes = minutes,
            None => return Outcome::reject(conn, Operation::SetMatchTime, Reject::NoSuchRoom),
        }
        let mut outcome = Outcome::send(conn, Message::MatchTimeSet { minutes });
        if let Some(detail) = self.room_detail(lobby, room) {
            let mut watchers = self.others_in_lobby(lobby, conn);
            if self.room_rules.match_time_always_ok {
                watchers.push(conn);
            }
            outcome = outcome.with_broadcast(watchers, Message::RoomUpdated(detail));
        }
        outcome
    }

    /// A goal report that names a profile: counted as [`Self::on_report_goal`]
    /// counts it, and kept as reported for the match record.
    fn on_report_goal_by(
        &mut self,
        conn: ConnId,
        side: Side,
        player: ProfileId,
        own_goal: bool,
    ) -> Outcome {
        let counted = self
            .room_of(conn)
            .and_then(|(lobby, room)| self.lobby(lobby).and_then(|l| l.room(room)))
            .is_some_and(|r| r.match_state.is_playing());
        let outcome = self.on_report_goal(conn, side);
        if counted {
            if let Some((lobby, room)) = self.room_of(conn) {
                if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                    let m = &mut r.match_state;
                    let goal = crate::model::GoalScored {
                        side,
                        period: m.current_period(),
                        clock: m.clock,
                        player,
                        own_goal,
                    };
                    m.goals_scored.push(goal);
                }
            }
        }
        outcome
    }

    /// Both teams from one report, the home team first: set on whichever
    /// captain's side each belongs to, as [`Self::on_select_team`] sets one.
    fn on_select_teams(&mut self, conn: ConnId, home: u16, away: u16) -> Outcome {
        let outcome = self.on_select_team(conn, home);
        let me = self.profile_of(conn).map(|p| p.id);
        if let Some((lobby, room)) = self.room_of(conn) {
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                let m = &mut r.match_state;
                if me.is_some() && (m.home == me || m.away == me) {
                    m.home_team = Some(home);
                    m.away_team = Some(away);
                }
            }
        }
        outcome
    }

    fn on_report_goal(&mut self, conn: ConnId, side: Side) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::ReportGoal, Reject::NotInRoom);
        };
        if !self.in_fixed_match(conn, lobby, room) {
            return Outcome::reject(conn, Operation::ReportGoal, Reject::NotACaptain);
        }
        let playing = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .is_some_and(|r| r.match_state.is_playing());
        if !playing {
            // Answered, with nothing counted, in the fixed-binary era
            // (inferred: every goal report is answered).
            if self.keeps_player_records(conn) {
                return Outcome::send(conn, Message::GoalRecorded);
            }
            return Outcome::reject(conn, Operation::ReportGoal, Reject::NotPlaying);
        }
        let ignore_between = self.room_rules.ignore_goals_between_periods;
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            let state = r.match_state.state;
            if ignore_between && (state % 2 == 0 || state >= 10) {
                return Outcome::send(conn, Message::GoalRecorded);
            }
            let period = r.match_state.current_period();
            match side {
                Side::Home => r.match_state.home_goals.add(period),
                Side::Away => r.match_state.away_goals.add(period),
            }
        }
        // The scorer is answered on its own packet as well as being included in
        // the room's update. See `Message::GoalRecorded`.
        // The answer, then the room record, as the captured session orders them.
        Outcome::send(conn, Message::GoalRecorded).merged(self.match_update(lobby, room))
    }

    fn on_report_clock(&mut self, conn: ConnId, clock: u8) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::ReportClock, Reject::NotInRoom);
        };
        let playing = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .is_some_and(|r| r.match_state.is_playing());
        if !playing {
            // Answered, with nothing kept, in the fixed-binary era (inferred:
            // every clock report is answered).
            if self.keeps_player_records(conn) {
                return Outcome::send(
                    conn,
                    Message::Accepted {
                        operation: Operation::ReportClock,
                    },
                );
            }
            return Outcome::reject(conn, Operation::ReportClock, Reject::NotPlaying);
        }
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.match_state.clock = clock;
        }
        Outcome::send(
            conn,
            Message::Accepted {
                operation: Operation::ReportClock,
            },
        )
        .merged(self.match_update(lobby, room))
    }

    fn on_report_match_exit(&mut self, conn: ConnId, abnormal: bool) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::EndMatch, Reject::NotInRoom);
        };
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.exits.retain(|(c, _)| *c != conn);
            r.exits.push((conn, abnormal));
        }
        // The other player says the match did not end normally, after this
        // one left it: that one walked out.
        let mut walked = Vec::new();
        if abnormal {
            let pending_other = self
                .lobby(lobby)
                .and_then(|l| l.room(room))
                .and_then(|r| r.pending_exit)
                .is_some_and(|p| p.conn != conn);
            if pending_other {
                walked = self
                    .settle_pending_exit(lobby, room, false)
                    .unwrap_or_default();
            }
        }
        let participants: Vec<ProfileId> = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| {
                r.match_state
                    .home
                    .into_iter()
                    .chain(r.match_state.away)
                    .collect()
            })
            .unwrap_or_default();
        let outcome = Outcome::send(
            conn,
            Message::MatchExited {
                participants,
                lines: Vec::new(),
            },
        );
        // The match ends on its own reports: once every player in it has said
        // how it left, the result is what its goal reports added up to. READ
        // from pes5.exe: no packet the client sends carries a final score, and
        // `0x3087`, which was taken as the match record, opens the client's
        // settings-blob upload (`0x83e330`), so nothing here waits for it. A
        // player who disconnects instead of reporting ends the match through
        // the disconnect path.
        let players: Vec<ConnId> = self
            .room_occupants(lobby, room)
            .into_iter()
            .filter(|c| self.in_fixed_match(*c, lobby, room))
            .collect();
        let all_out = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .is_some_and(|r| {
                !players.is_empty() && players.iter().all(|p| r.exits.iter().any(|(c, _)| c == p))
            });
        let mut outcome = outcome;
        outcome.events.extend(walked);
        if all_out {
            return outcome.merged(self.conclude_match(lobby, room));
        }
        outcome
    }

    /// A player's connection to the match lagged out (inferred handling):
    /// during a match the player stops taking part; before one,
    /// the room goes back to idle, since the setup cannot finish without
    /// it. Either way the room hears who is taking part.
    fn on_lag_out(&mut self, conn: ConnId) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::send(conn, Message::LagOutAcknowledged);
        };
        if let Some(outcome) = self.lag_out_pin(conn, lobby, room) {
            return outcome;
        }
        let playing = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .is_some_and(|r| r.match_state.phase == MatchPhase::Playing);
        if playing {
            if let Some(s) = self.sessions.get_mut(&conn) {
                s.participation = Participation::Spectating;
            }
        } else if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.match_state = MatchState::default();
            r.match_id = None;
            r.ready.clear();
        }
        Outcome::send(conn, Message::LagOutAcknowledged)
            .merged(self.participation_update(lobby, room))
            .merged(self.match_update(lobby, room))
    }

    /// Record the match being played in `conn`'s room. With no match running
    /// it does nothing.
    fn on_conclude_match(&mut self, conn: ConnId) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::default();
        };
        self.conclude_match(lobby, room)
    }

    /// Record the room's match, unless both players left it abnormally, which
    /// is a mutual disconnect and disregarded (inferred). Under
    /// [`crate::model::DisconnectPolicy::Discard`] a match only one side left
    /// abnormally is not recorded either: one side reporting a broken match
    /// is the disconnect that policy discards (chosen). Nothing happens
    /// unless a match is being played.
    fn conclude_match(&mut self, lobby: LobbyId, room: RoomId) -> Outcome {
        let discard_one = self.disconnect_policy == crate::model::DisconnectPolicy::Discard;
        let (playing, mutual) =
            self.lobby(lobby)
                .and_then(|l| l.room(room))
                .map_or((false, false), |r| {
                    let abnormal = r.exits.iter().filter(|(_, a)| *a).count();
                    (
                        r.match_state.phase == MatchPhase::Playing && r.match_id.is_some(),
                        abnormal >= 2 || (discard_one && abnormal == 1),
                    )
                });
        if !playing {
            return Outcome::default();
        }
        if mutual {
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                r.match_state.phase = MatchPhase::Finished;
                r.match_id = None;
            }
            return self.match_update(lobby, room);
        }
        let mut outcome = self.match_update(lobby, room);
        if let Some((events, score)) = self.finish_match(lobby, room, None) {
            let occupants = self.room_occupants(lobby, room);
            outcome = outcome.with_broadcast(occupants, Message::MatchFinished { room, score });
            outcome.events.extend(events);
        }
        outcome
    }

    fn on_end_match(&mut self, conn: ConnId) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::EndMatch, Reject::NotInRoom);
        };
        // Only a player in the match ends it, and the first to come back
        // does. Every occupant who comes back is answered with what the match
        // did to its players, the second one and a spectator included: each
        // request is answered (inferred,
        // docs/pes5-pes6-reference-facts.md, section 4).
        // Only a match that kicked off is recorded here. Coming back to the
        // menu from a pre-match screen abandons the setup; recording it would
        // store a 0-0 nobody played.
        let kicked_off = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .is_some_and(|r| r.match_state.phase == MatchPhase::Playing);
        // What a competition's qualifying table needs of the match, taken
        // before closing it clears the sides.
        let qualifying = self.lobby(lobby).and_then(|l| l.room(room)).map(|r| {
            (
                r.quick_match.map(|c| c.mode),
                (r.match_state.home, r.match_state.away),
            )
        });
        let finished = if kicked_off && self.in_fixed_match(conn, lobby, room) {
            self.finish_match(lobby, room, None)
        } else {
            None
        };
        let lines = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| r.last_result.clone())
            .unwrap_or_default();
        let mut participants: Vec<(u8, ProfileId)> = self
            .room_detail(lobby, room)
            .map(|d| {
                d.occupants
                    .iter()
                    .filter_map(|o| Some((o.participant_slot?, o.profile)))
                    .collect()
            })
            .unwrap_or_default();
        participants.sort();
        let mut participants: Vec<ProfileId> = participants.into_iter().map(|(_, p)| p).collect();
        // A match can run with nobody marked as taking part (observed); its
        // players are then the ones it recorded.
        if participants.is_empty() {
            participants = lines.iter().map(|l| l.profile).collect();
        }
        // The leaver is acknowledged on its own packet as well as being included
        // in the room's notification. See `Message::MatchExited`.
        let mut outcome = Outcome::send(
            conn,
            Message::MatchExited {
                participants,
                lines,
            },
        );
        if let Some((events, score)) = finished {
            let occupants = self.room_occupants(lobby, room);
            outcome = outcome.with_broadcast(occupants, Message::MatchFinished { room, score });
            outcome.events.extend(events);
            // A competition's qualifying match, as a key-value title's report
            // records it in `apply_match_report`.
            if let Some((mode, sides)) = qualifying {
                let winner = match score.home.cmp(&score.away) {
                    std::cmp::Ordering::Greater => Some(Side::Home),
                    std::cmp::Ordering::Less => Some(Side::Away),
                    std::cmp::Ordering::Equal => None,
                };
                outcome = outcome.merged(self.qualifying_result(mode, sides, winner, score));
            }
        }
        outcome
    }

    /// Close out a match in progress, returning the events that record it and
    /// the score.
    ///
    /// Shared by an explicit end and by a mid-match disconnect, so a result is
    /// recorded exactly once either way. `left` is the player whose leaving
    /// ended it. The score decides the winner either way, as it always has in
    /// this era; the leaver's disconnection is counted separately.
    fn finish_match(
        &mut self,
        lobby: LobbyId,
        room: RoomId,
        left: Option<ProfileId>,
    ) -> Option<(Vec<Event>, crate::model::Score)> {
        let no_stats = self
            .lobby(lobby)
            .is_some_and(|l| l.config.type_code == crate::model::LOBBY_TYPE_NO_STATS);
        let r = self.lobby_mut(lobby)?.room_mut(room)?;
        if r.match_state.phase != MatchPhase::Playing
            && r.match_state.phase != MatchPhase::TeamSelect
        {
            return None;
        }
        r.pending_exit = None;
        // A lobby whose matches are not recorded: the match ends and nobody's
        // record changes.
        if no_stats {
            r.match_state.phase = MatchPhase::Finished;
            r.match_id = None;
            r.ready.clear();
            return None;
        }
        let match_id = r.match_id?;
        let m = r.match_state.clone();
        let kicked_off_at = std::mem::take(&mut r.kicked_off_at);
        let (home, away) = (m.home?, m.away?);
        let score = m.score();

        r.match_state.phase = MatchPhase::Finished;
        r.match_id = None;
        r.ready.clear();

        let reason = if left.is_some() {
            crate::command::MatchEndReason::Forfeited
        } else {
            crate::command::MatchEndReason::Normal
        };
        // Dated with the World's clock, which the runtime sets each turn.
        let winner = match score.home.cmp(&score.away) {
            std::cmp::Ordering::Greater => Some(Side::Home),
            std::cmp::Ordering::Less => Some(Side::Away),
            std::cmp::Ordering::Equal => None,
        };
        let now = self.now;
        // Every fixed-binary lobby's room matches are ranked (observed, PES5
        // and PES6): the `LOBBY_TYPE_NO_STATS` lobby above already opts a
        // whole lobby out by recording nothing at all. The exception is a
        // room its title's client marks as Friendly Match (PES 2009), which
        // is recorded and counts toward no rating.
        let friendly = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .is_some_and(|r| r.friendly)
            || !self.lobby_flags(lobby).ranked;
        let mut record = self.match_record(
            match_id,
            now,
            &m,
            (home, away),
            winner,
            reason,
            left,
            !friendly,
        );
        if kicked_off_at > 0 && now > kicked_off_at {
            record.duration = (now - kicked_off_at).min(i64::from(u32::MAX)) as u32;
        }
        record.started_at = kicked_off_at;
        record.extra = Some(Box::new(self.match_extra(lobby, room, &m, (home, away))));
        let (mut events, lines) = self.conclude(room, record);
        events.extend(self.count_group_match(lobby));
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.last_result = lines;
        }
        Some((events, score))
    }

    /// Count a concluded match for the group whose lobby it was played in.
    /// Called only where `conclude` recorded a result, so a match the records
    /// do not count (a mutual disconnect, a lobby that keeps no stats, one
    /// never played) is not counted here either. CHOSEN: a forfeited or
    /// abandoned match that is recorded counts like any other.
    fn count_group_match(&mut self, lobby: LobbyId) -> Option<Event> {
        let group = self.lobby(lobby)?.group?;
        let matches = self.groups.count_match(group)?;
        Some(Event::GroupMatchCounted { group, matches })
    }

    /// Where and how a fixed-binary room's match was played, for its record.
    fn match_extra(
        &self,
        lobby: LobbyId,
        room: RoomId,
        m: &MatchState,
        (home, away): (ProfileId, ProfileId),
    ) -> crate::records::MatchExtra {
        let roster_of = |p: ProfileId| {
            self.sessions
                .values()
                .find(|s| s.active == Some(p))
                .and_then(|s| s.roster)
                .map(|r| r.iter().map(|b| format!("{b:02x}")).collect::<String>())
        };
        let r = self.lobby(lobby).and_then(|l| l.room(room));
        crate::records::MatchExtra {
            regular_time: (
                u32::from(m.home_goals.0[0]) + u32::from(m.home_goals.0[1]),
                u32::from(m.away_goals.0[0]) + u32::from(m.away_goals.0[1]),
            ),
            home_roster: roster_of(home),
            away_roster: roster_of(away),
            lobby: self
                .lobby(lobby)
                .map(|l| l.config.name.clone())
                .unwrap_or_default(),
            room: r.map(|r| r.name.clone()).unwrap_or_default(),
            clock: m.clock,
            participants: (2 + m.extras.len()).min(255) as u8,
            settings: r.and_then(|r| r.settings.clone()).unwrap_or_default(),
            after: Vec::new(),
            scorers: m.goals_scored.clone(),
        }
    }

    fn on_authenticated(
        &mut self,
        conn: ConnId,
        account: Account,
        profiles: Vec<Profile>,
    ) -> Outcome {
        let badge = self.group_badge(account.id);
        let Some(title) = self.sessions.get(&conn).map(|s| s.title) else {
            return Outcome::default();
        };
        // PES 2017 and PES 2021 name an account by its Steam id, and some
        // installs share one default id, so two players on it would be merged
        // into one session. The same account arriving from a second address
        // while the first is online is refused; a second connection from the
        // same address is the title's own multi-connection login and passes.
        // Chosen: the replace option turns the refusal off, because it asks
        // for the newer login to win.
        if !self.replace_duplicate_login
            && matches!(
                title,
                pes_proto::Title::Pes2017
                    | pes_proto::Title::Pes2018
                    | pes_proto::Title::Pes2019
                    | pes_proto::Title::Pes2020
                    | pes_proto::Title::Pes2021
            )
        {
            let peer = self.sessions.get(&conn).and_then(|s| s.peer);
            let held_elsewhere = self.sessions.iter().any(|(c, s)| {
                *c != conn
                    && s.title == title
                    && s.account.as_ref().is_some_and(|a| a.id == account.id)
                    && matches!((s.peer, peer), (Some(a), Some(b)) if a != b)
            });
            if held_elsewhere {
                // The wire reply to the login itself is the handler's, not the
                // World's. A key-value title answers `CMD_LOGIN` with
                // `ERR_ALREADYLOGGEDIN` (see `pes_era_keyvalue::bridge`); the
                // connection is closed after the reply.
                return Outcome::reject(conn, Operation::Authenticate, Reject::AlreadyLoggedIn)
                    .with_disconnect(conn);
            }
        }
        let mut stale = Vec::new();
        if self.replace_duplicate_login {
            stale = self
                .sessions
                .iter()
                .filter(|(c, s)| {
                    **c != conn
                        && s.title == title
                        && s.active.is_some()
                        && s.account.as_ref().is_some_and(|a| a.id == account.id)
                })
                .map(|(c, _)| *c)
                .collect();
            stale.sort();
        }
        let Some(session) = self.sessions.get_mut(&conn) else {
            return Outcome::default();
        };
        let name = account.display_name.clone();
        let mut profiles = if profiles.is_empty() {
            self.account_profiles
                .get(&account.id)
                .cloned()
                .unwrap_or_default()
        } else {
            profiles
        };
        let hide = self.hide_stats && session.title.spec().lobby_player_records;
        for p in &mut profiles {
            self.records.note_name(p.id, p.name.as_str());
            Self::with_record(&self.records, hide, p);
            p.group = badge.clone();
        }
        self.account_titles
            .insert(account.id, session.title.as_str().to_string());
        let login = session.peer.map(|ip| Event::LoginRecorded {
            account: account.id,
            address: ip.to_string(),
            title: session.title.as_str().to_string(),
            at: self.now,
        });
        session.account = Some(account);
        session.profiles = profiles.clone();
        // Titles that bring their one profile with each login never select
        // one, so they are tagged here; the fixed-binary titles are tagged
        // when a profile is selected.
        let titled: Vec<Event> = if session.title.spec().lobby_player_records {
            Vec::new()
        } else {
            let title = session.title.as_str().to_string();
            profiles
                .iter()
                .map(|p| Event::ProfileTitled {
                    profile: p.id,
                    title: title.clone(),
                })
                .collect()
        };
        let mut outcome = Outcome::send(
            conn,
            Message::LoggedIn {
                display_name: name,
                profiles,
            },
        );
        outcome.events.extend(titled);
        outcome.events.extend(login);
        // The closes come back as `Disconnected`, which cleans each stale
        // session up by its own connection.
        for old in stale {
            outcome = outcome.with_disconnect(old);
        }
        outcome
    }

    fn on_select_profile(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let Some(session) = self.sessions.get_mut(&conn) else {
            return Outcome::reject(conn, Operation::SelectProfile, Reject::NotAuthenticated);
        };
        if session.account.is_none() {
            return Outcome::reject(conn, Operation::SelectProfile, Reject::NotAuthenticated);
        }
        if !session.profiles.iter().any(|p| p.id == profile) {
            return Outcome::reject(conn, Operation::SelectProfile, Reject::NotAuthenticated);
        }
        session.active = Some(profile);
        let title = session.title.as_str().to_string();
        let name = session
            .profiles
            .iter()
            .find(|p| p.id == profile)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        // Remember which profile this account plays as, so a friends list can
        // render them after they go offline. See `World::directory`.
        let account = session.account.as_ref().map(|a| a.id);
        if let Some(account) = account {
            self.directory.insert(account, (profile, name.clone()));
        }
        let detail = self
            .sessions
            .get(&conn)
            .and_then(|s| s.profiles.iter().find(|p| p.id == profile).cloned())
            .map(|p| Box::new(self.profile_as_shown(conn, p)));
        let mut outcome = Outcome::send(
            conn,
            Message::ProfileSelected {
                profile,
                name,
                detail,
            },
        )
        .with_event(Event::PlayerOnline { profile })
        .with_event(Event::ProfileTitled { profile, title });
        outcome
            .events
            .extend(account.map(|user| Event::ProfileChosen { user, profile }));
        outcome
    }

    fn on_list_profiles(&mut self, conn: ConnId) -> Outcome {
        let Some(session) = self.sessions.get(&conn) else {
            return Outcome::reject(conn, Operation::ListProfiles, Reject::NotAuthenticated);
        };
        if session.account.is_none() {
            return Outcome::reject(conn, Operation::ListProfiles, Reject::NotAuthenticated);
        }
        Outcome::send(conn, Message::ProfileList(session.profiles.clone()))
    }

    /// Name an empty profile slot.
    ///
    /// Slots are fixed rather than appended: an account always has
    /// [`PROFILE_SLOTS`] of them and creation names one. That is why the request
    /// carries an index and the reply is a status rather than an id.
    fn on_create_profile(&mut self, conn: ConnId, slot: u8, name: String) -> Outcome {
        let Some(session) = self.sessions.get(&conn) else {
            return Outcome::reject(conn, Operation::CreateProfile, Reject::NotAuthenticated);
        };
        let Some(account) = session.account.as_ref().map(|a| a.id) else {
            return Outcome::reject(conn, Operation::CreateProfile, Reject::NotAuthenticated);
        };
        if slot as usize >= PROFILE_SLOTS {
            return Outcome::reject(conn, Operation::CreateProfile, Reject::NoSuchSlot);
        }
        if name.trim().is_empty() {
            return Outcome::reject(conn, Operation::CreateProfile, Reject::NameTooLong);
        }
        // The name as the profile will hold it, so the index, the profile and
        // what storage is told all agree on one spelling.
        let name = Name::new(name).as_str().to_string();
        // Checked before anything is mutated, so a refused creation leaves the
        // account exactly as it was.
        if self.name_taken(&name) {
            return Outcome::reject(conn, Operation::CreateProfile, Reject::ProfileNameTaken);
        }
        if session.profiles.iter().any(|p| p.slot == slot) {
            return Outcome::reject(conn, Operation::CreateProfile, Reject::SlotOccupied);
        }

        let id = ProfileId(self.next_profile_id);
        self.next_profile_id += 1;
        self.taken_names.insert(name_key(&name));
        self.records.note_name(id, &name);

        let mut profile = Profile::new(id, account, Name::new(&name));
        profile.slot = slot;
        let session = self.sessions.get_mut(&conn).expect("checked above");
        session.profiles.push(profile.clone());
        session.profiles.sort_by_key(|p| p.slot);
        let stored = self.account_profiles.entry(account).or_default();
        stored.push(profile.clone());
        stored.sort_by_key(|p| p.slot);

        let title = self
            .sessions
            .get(&conn)
            .map(|s| s.title.as_str().to_string())
            .unwrap_or_default();
        Outcome::send(conn, Message::ProfileCreated { profile, slot })
            .with_event(Event::ProfileCreated {
                profile: id,
                user: account,
                name,
                slot,
            })
            .with_event(Event::ProfileTitled { profile: id, title })
    }

    /// Clear a profile slot.
    ///
    /// The name becomes available again. That is the recorded session's
    /// behaviour, and it is the one part of this that a deployment might want to
    /// change: a name freed immediately can be taken by someone else before the
    /// original owner notices.
    fn on_delete_profile(&mut self, conn: ConnId, slot: u8) -> Outcome {
        let Some(session) = self.sessions.get(&conn) else {
            return Outcome::reject(conn, Operation::DeleteProfile, Reject::NotAuthenticated);
        };
        let Some(account) = session.account.as_ref().map(|a| a.id) else {
            return Outcome::reject(conn, Operation::DeleteProfile, Reject::NotAuthenticated);
        };
        if slot as usize >= PROFILE_SLOTS {
            return Outcome::reject(conn, Operation::DeleteProfile, Reject::NoSuchSlot);
        }
        let Some(index) = session.profiles.iter().position(|p| p.slot == slot) else {
            // Deleting an empty slot is not an error in the recorded session; it
            // answers with the same success status. Nothing to do, and nothing to
            // record.
            return Outcome::send(
                conn,
                Message::ProfileDeleted {
                    profile: ProfileId(0),
                    slot,
                },
            );
        };

        let session = self.sessions.get_mut(&conn).expect("checked above");
        let removed = session.profiles.remove(index);
        self.taken_names.remove(&name_key(removed.name.as_str()));
        if session.active == Some(removed.id) {
            session.active = None;
        }

        if let Some(stored) = self.account_profiles.get_mut(&account) {
            stored.retain(|p| p.id != removed.id);
        }
        Outcome::send(
            conn,
            Message::ProfileDeleted {
                profile: removed.id,
                slot,
            },
        )
        .with_event(Event::ProfileDeleted {
            profile: removed.id,
            user: account,
        })
    }

    /// Everyone in this connection's lobby.
    ///
    /// The largest response this server produces in a busy lobby, so it is the
    /// one most worth rendering once and sharing. The dispatcher does that
    /// already for any broadcast; here the run goes to a single connection, so
    /// what matters is that it is one message rather than one per occupant.
    fn on_list_lobby_users(&mut self, conn: ConnId) -> Outcome {
        let Some(lobby) = self.sessions.get(&conn).and_then(|s| s.lobby) else {
            return Outcome::reject(conn, Operation::ListLobbyUsers, Reject::NotInLobby);
        };
        let occupants = self
            .lobby(lobby)
            .map(|l| l.occupants.clone())
            .unwrap_or_default();
        let users: Vec<Profile> = occupants
            .iter()
            .filter_map(|c| self.profile_of(*c).cloned())
            .collect();
        let seated = occupants
            .iter()
            .filter_map(|c| {
                let s = self.sessions.get(c)?;
                Some((s.active?, s.room?))
            })
            .collect();
        let mut outcome = Outcome::send(conn, Message::LobbyUserList { users, seated });
        let due = self
            .sessions
            .get_mut(&conn)
            .and_then(|s| s.history_due.take());
        if due.is_some_and(|(l, _)| l == lobby) {
            outcome = outcome.merged(self.replay_history(conn, lobby));
        }
        outcome
    }

    /// `conn`'s lobby chat history: lobby and server lines on the lobby
    /// scope with zeros (inferred), and the private lines it sent or was
    /// sent, with the bytes their request carried.
    fn replay_history(&self, conn: ConnId, lobby: LobbyId) -> Outcome {
        let me = self.profile_of(conn).map(|p| p.id);
        let viewer = self.account_of(conn);
        let mut outcome = Outcome::default();
        for h in self
            .lobby(lobby)
            .map(|l| l.history.clone())
            .unwrap_or_default()
        {
            let mut line = h.line;
            if viewer.is_some_and(|v| h.hidden_from.contains(&v)) {
                continue;
            }
            match h.between {
                Some((from, to)) if me == Some(from) || me == Some(to) => {}
                Some(_) => continue,
                None => line.echo = Some([0, 1, 0, 0, 0, 0]),
            }
            outcome = outcome.with_send(conn, Message::ChatPosted(line));
        }
        outcome
    }

    /// Owe `conn` its lobby's chat history in [`HISTORY_REPLAY_DELAY_SECS`],
    /// where its title keeps lobby records (the fixed-binary era).
    fn schedule_history(&mut self, conn: ConnId) {
        if !self.keeps_player_records(conn) {
            return;
        }
        let due = self.now + HISTORY_REPLAY_DELAY_SECS;
        if let Some(s) = self.sessions.get_mut(&conn) {
            if let Some(lobby) = s.lobby {
                s.history_due = Some((lobby, due));
            }
        }
    }

    /// Store a line in a lobby's history.
    fn remember_line(
        &mut self,
        lobby: LobbyId,
        line: ChatMessage,
        between: Option<(ProfileId, ProfileId)>,
    ) {
        let at = self.now;
        let hidden_from = if between.is_none() {
            self.account_of_profile(line.from)
                .map(|a| self.social.blocked_by(a).collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        if let Some(l) = self.lobby_mut(lobby) {
            l.remember(HistoryLine {
                line,
                at,
                between,
                hidden_from,
            });
        }
    }

    /// One second of the World's own time: chat history owed, and once a
    /// day the old history dropped. The runtime sends [`Command::Tick`] about
    /// once a second; nothing here depends on its exact rate.
    fn on_tick(&mut self) -> Outcome {
        let now = self.now;
        let due: Vec<(ConnId, LobbyId)> = self
            .sessions
            .iter()
            .filter_map(|(c, s)| match s.history_due {
                Some((l, at)) if at <= now && s.lobby == Some(l) => Some((*c, l)),
                _ => None,
            })
            .collect();
        let mut outcome = Outcome::default();
        for (conn, lobby) in due {
            if let Some(s) = self.sessions.get_mut(&conn) {
                s.history_due = None;
            }
            outcome = outcome.merged(self.replay_history(conn, lobby));
        }
        outcome = outcome.merged(self.end_scheduled_competitions());
        outcome = outcome.merged(self.expire_idle_entrants());
        outcome = outcome.merged(self.settle_idle_competitions());
        outcome = outcome.merged(self.settle_reports());
        outcome = outcome.merged(self.settle_lag_checks());
        outcome = outcome.merged(self.settle_returns());
        outcome = outcome.merged(self.settle_forfeit_reports());
        outcome = outcome.merged(self.settle_member_challenges());
        let grace = i64::from(self.room_rules.exit_grace_secs);
        let expired: Vec<(LobbyId, RoomId)> = self
            .lobbies
            .iter()
            .flat_map(|l| l.rooms.iter().map(move |r| (l.config.id, r)))
            .filter(|(_, r)| r.pending_exit.is_some_and(|p| now - p.at >= grace))
            .map(|(l, r)| (l, r.id))
            .collect();
        for (lobby, room) in expired {
            if let Some(events) = self.settle_pending_exit(lobby, room, true) {
                outcome.events.extend(events);
            }
        }
        // Players whose match was recorded in maintenance mode, a tick after
        // their result went out.
        let kick = std::mem::take(&mut self.maintenance_kick);
        if !kick.is_empty() {
            let mut conns: Vec<ConnId> = self
                .sessions
                .iter()
                .filter(|(_, s)| s.active.is_some_and(|p| kick.contains(&p)))
                .map(|(c, _)| *c)
                .collect();
            conns.sort();
            for c in conns {
                outcome = outcome.with_disconnect(c);
            }
        }
        // The day turns at one second past midnight UTC.
        let day = (now - 1).div_euclid(86_400);
        if self.last_daily != Some(day) {
            let first = self.last_daily.is_none();
            self.last_daily = Some(day);
            outcome = outcome.merged(self.on_daily(first));
        }
        outcome
    }

    /// Once a day at one second past midnight UTC, and once when the World
    /// first ticks: chat history older than [`HISTORY_MAX_AGE_SECS`] goes,
    /// and every fixed-binary lobby is told the date from SYSTEM on the lobby
    /// scope, kept in its history even when nobody is there to read it
    /// (inferred; UTC is chosen, the server keeps no other zone).
    fn on_daily(&mut self, _first: bool) -> Outcome {
        let oldest = self.now - HISTORY_MAX_AGE_SECS;
        for l in &mut self.lobbies {
            l.history.retain(|h| h.at >= oldest);
        }
        let line = ChatMessage {
            from: ProfileId(0),
            from_name: Name::new("SYSTEM"),
            text: format!("{} {} UTC", self.texts.date, crate::clock::ctime(self.now)),
            echo: Some([0, 1, 0, 0, 0, 0]),
        };
        let mut outcome = Outcome::default();
        let lobbies: Vec<LobbyId> = self
            .lobbies
            .iter()
            .filter(|l| l.config.title.spec().lobby_player_records)
            .map(|l| l.config.id)
            .collect();
        for lobby in lobbies {
            self.remember_line(lobby, line.clone(), None);
            let occupants = self
                .lobby(lobby)
                .map(|l| l.occupants.clone())
                .unwrap_or_default();
            outcome = outcome.with_broadcast(occupants, Message::ChatPosted(line.clone()));
        }
        outcome
    }

    /// Keeps room pushes in step with `ListRooms`, which hides a room a key-value
    /// client must not be offered (a search room, or a match under way). A
    /// push of such a room to a key-value player outside it becomes the
    /// room announced closed, which every key-value list drops; the push
    /// that follows once the room waits again adds it back. Without this a
    /// client that listed the room while it waited kept offering it, with its
    /// old status, for the length of the match.
    fn unlist_closed_rooms(&self, outcome: &mut Outcome) {
        let outside = |c: ConnId, lobby: LobbyId, room: RoomId| -> bool {
            self.sessions.get(&c).is_some_and(|s| {
                s.title.era() == pes_proto::Era::KeyValue
                    && s.lobby == Some(lobby)
                    && s.room != Some(room)
                    && s.quick_match != Some(room)
            })
        };
        let mut extra = Vec::new();
        for effect in &mut outcome.effects {
            let (conns, detail) = match effect {
                crate::command::Effect::Broadcast {
                    conns,
                    message: Message::RoomUpdated(d),
                } if !d.occupants.is_empty() => (conns, d),
                _ => continue,
            };
            let hidden: Vec<ConnId> = conns
                .iter()
                .copied()
                .filter(|c| {
                    let Some(lobby) = self.sessions.get(c).and_then(|s| s.lobby) else {
                        return false;
                    };
                    outside(*c, lobby, detail.id) && self.closed_to_joiners(lobby, detail.id)
                })
                .collect();
            if hidden.is_empty() {
                continue;
            }
            conns.retain(|c| !hidden.contains(c));
            let mut gone = detail.clone();
            gone.occupants.clear();
            extra.push(crate::command::Effect::Broadcast {
                conns: hidden,
                message: Message::RoomUpdated(gone),
            });
        }
        outcome.effects.extend(extra);
    }

    /// Where a lobby asks for it ([`LobbyFlags::quiet_in_match`]), lobby chat
    /// and the records of rooms other than their own are not sent to players
    /// in a match being played.
    fn quiet_matches(&self, outcome: &mut Outcome) {
        if !self.lobby_flags.values().any(|f| f.quiet_in_match) {
            return;
        }
        let playing = |c: ConnId| -> Option<RoomId> {
            let s = self.sessions.get(&c)?;
            let (lobby, room) = (s.lobby?, s.room?);
            if !self.lobby_flags(lobby).quiet_in_match {
                return None;
            }
            let r = self.lobby(lobby)?.room(room)?;
            (r.match_state.phase == MatchPhase::Playing && self.in_fixed_match(c, lobby, room))
                .then_some(room)
        };
        for effect in &mut outcome.effects {
            if let crate::command::Effect::Broadcast { conns, message } = effect {
                match message {
                    Message::RoomUpdated(detail) => {
                        conns.retain(|c| playing(*c).is_none_or(|r| r == detail.id))
                    }
                    Message::ChatPosted(line) if line.echo.is_none_or(|e| e[..2] == [0, 1]) => {
                        conns.retain(|c| playing(*c).is_none())
                    }
                    _ => {}
                }
            }
        }
    }

    /// Whether `conn`'s title keeps its lobby told where every player is. See
    /// `pes_proto::TitleSpec::lobby_player_records`.
    fn keeps_player_records(&self, conn: ConnId) -> bool {
        self.sessions
            .get(&conn)
            .is_some_and(|s| s.title.spec().lobby_player_records)
    }

    /// Who is shown a room's record when its owner changes it. A lobby that
    /// keeps player records (the fixed-binary era) shows every room to
    /// everyone in it, so the whole lobby (inferred);
    /// elsewhere the room itself, since the key-value titles announce rooms to
    /// their lobby on a path of their own.
    fn room_record_audience(&self, conn: ConnId, lobby: LobbyId, room: RoomId) -> Vec<ConnId> {
        if self.keeps_player_records(conn) {
            self.lobby(lobby)
                .map(|l| l.occupants.clone())
                .unwrap_or_default()
        } else {
            self.room_occupants(lobby, room)
        }
    }

    /// The group `user` is in or has applied to, as a record shows it.
    fn group_badge(&self, user: UserId) -> Option<crate::model::ProfileGroup> {
        let (id, role) = self.groups.role_of(user)?;
        let name = self.groups.get(id)?.name.clone();
        Some(crate::model::ProfileGroup { id, name, role })
    }

    /// Bring every connected profile's group up to date, and show the lobby
    /// the new record of each active profile whose group changed, on a title
    /// whose lobby keeps player records. The record goes out on the same
    /// message as a room move, with the room the player is in now: the
    /// lobby's records are resent after a group change, and this is the one
    /// record that changed (inferred).
    fn sync_groups(&mut self) -> Outcome {
        let mut changed = Vec::new();
        let conns: Vec<ConnId> = self.sessions.keys().copied().collect();
        for conn in conns {
            let Some(user) = self.sessions[&conn].account.as_ref().map(|a| a.id) else {
                continue;
            };
            let badge = self.group_badge(user);
            let session = self.sessions.get_mut(&conn).expect("listed above");
            let active = session.active;
            for p in session.profiles.iter_mut().filter(|p| p.group != badge) {
                p.group = badge.clone();
                if Some(p.id) == active {
                    changed.push(conn);
                }
            }
        }
        let mut outcome = Outcome::default();
        for conn in changed {
            let room = self.sessions[&conn].room;
            outcome =
                outcome.merged(self.seating_update(conn, room.unwrap_or_default(), room.is_some()));
        }
        outcome
    }

    /// Tell `conn`'s whole lobby, `conn` included, that it entered `room`
    /// (`seated`) or left it, when its title keeps player records. Empty
    /// otherwise.
    fn seating_update(&self, conn: ConnId, room: RoomId, seated: bool) -> Outcome {
        if !self.keeps_player_records(conn) {
            return Outcome::default();
        }
        let Some(session) = self.sessions.get(&conn) else {
            return Outcome::default();
        };
        let (Some(lobby), Some(profile)) = (session.lobby, session.active_profile().cloned())
        else {
            return Outcome::default();
        };
        let everyone = self
            .lobby(lobby)
            .map(|l| l.occupants.clone())
            .unwrap_or_default();
        Outcome::default().with_broadcast(
            everyone,
            Message::LobbyOccupantMoved {
                profile,
                room,
                seated,
            },
        )
    }

    /// One profile's detail.
    ///
    /// Looked up among connected players only. The recorded session reads it from
    /// storage, so an offline profile resolves there and not here; that is a
    /// real difference and it belongs to the storage read path rather than to
    /// the World, which does no I/O.
    fn on_get_profile_detail(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        // No profile has id 0. A request naming 0 names nobody, and is taken
        // as the asker's own selected profile (CHOSEN). PES 2013 asks with
        // `pid=0` on the way out of a cup qualifying match (OBSERVED
        // 2026-10-06, both clients).
        let profile = match profile {
            ProfileId(0) => self.active_profile(conn).unwrap_or(profile),
            p => p,
        };
        // A player online, or one who is not: any stored profile is answered
        // (inferred).
        let found = self
            .sessions
            .values()
            .flat_map(|s| s.profiles.iter())
            .chain(self.account_profiles.values().flatten())
            .find(|p| p.id == profile)
            .cloned();
        match found {
            Some(p) => Outcome::send(conn, Message::ProfileDetail(self.profile_as_shown(conn, p))),
            None => Outcome::reject(conn, Operation::GetProfileDetail, Reject::NoSuchRoom),
        }
    }

    /// A profile as a record shows it to `conn`: its stats laid over it (or
    /// hidden), its group, its rank and its five most recent teams, newest
    /// first. One function for every record that carries them (`0x4103`,
    /// PES6's `0x3042`), so they cannot disagree.
    fn profile_as_shown(&self, conn: ConnId, mut p: Profile) -> Profile {
        let profile = p.id;
        let hide = self.hide_stats && self.keeps_player_records(conn);
        Self::with_record(&self.records, hide, &mut p);
        p.group = self.group_badge(p.user);
        p.medals = if hide {
            Default::default()
        } else {
            crate::cup::medals_of(&self.cups, p.id)
        };
        p.competitions = match (hide, self.sessions.get(&conn)) {
            (false, Some(s)) => self.competition_counts(s.title, p.id),
            _ => Default::default(),
        };
        let ties = self.ranking_rules.ties;
        if p.stats.played > 0 || (ties.ranks_everyone() && !hide && self.keeps_player_records(conn))
        {
            // Key-value titles show this rank beside their own league
            // table (win/draw/loss, points) on the same profile page,
            // so it is placed by the title's own ranking order
            // (`World::rank_order`) rather than the fixed-binary points
            // formula below, which is PES5/PES6's own scale and would
            // disagree with the counters shown next to it.
            let key_value = self
                .sessions
                .get(&conn)
                .is_some_and(|s| s.title.era() == pes_proto::Era::KeyValue);
            p.rank = if key_value {
                self.records
                    .rank_of_in(profile, self.rank_order(conn), self.rank_pool(conn))
            } else {
                let key = |s: &crate::records::PlayerStats| ties.key(s);
                let mine = key(&p.stats);
                let ranked = self
                    .records
                    .ranking_in(crate::records::RankOrder::Points, self.rank_pool(conn));
                let ahead = ranked.iter().filter(|(_, s)| key(s) > mine).count();
                ahead as u32 + 1
            };
        }
        let mut history = self.records.history(profile);
        history.sort_by_key(|r| std::cmp::Reverse(r.match_id));
        p.recent_teams = history
            .iter()
            .filter_map(|r| {
                let side = r.side_of(profile)?;
                r.side(side).team
            })
            .take(5)
            .collect();
        p
    }

    /// Where to reach a peer.
    ///
    /// A peer in the asker's room, including a seat a pairing reserved for
    /// either of them, or anywhere in the asker's lobby (inferred). Anyone
    /// else is answered as if offline, so the lookup neither
    /// hands out an address outside the lobby nor says whether that player is
    /// online.
    fn on_lookup_peer(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let Some(session) = self.sessions.get(&conn).filter(|s| s.account.is_some()) else {
            return Outcome::reject(conn, Operation::LookupPeer, Reject::NotAuthenticated);
        };
        let own_room = session.lobby.zip(session.room.or(session.quick_match));
        let own_lobby = session.lobby;
        let target = self
            .sessions
            .iter()
            .find(|(_, s)| s.active == Some(profile));
        // Anyone in the asker's lobby (inferred): PES5 pings
        // a room's owner from the lobby before challenging it, and the lobby's
        // player list shows each player's connection. Nobody outside the lobby,
        // since the answer is where that player can be reached.
        let shared = match (own_room, target) {
            (Some((lobby, room)), Some((target, _))) => self
                .lobby(lobby)
                .and_then(|l| l.room(room))
                .is_some_and(|r| r.occupants.contains(target) || r.reserved.contains(target)),
            _ => false,
        } || target.is_some_and(|(_, s)| own_lobby.is_some() && s.lobby == own_lobby);
        let peer = target.filter(|_| shared).map(|(_, s)| PeerRecord {
            profile,
            addresses: s.addresses.clone(),
            participant_slot: None,
        });
        let mut outcome = Outcome::send(conn, Message::PeerLocation { peer: peer.clone() });
        // The player pinged is sent the asker's address too, so each can
        // measure the other (inferred), in the fixed-binary era.
        if let (Some(_), Some((target_conn, _)), true) =
            (&peer, target, self.keeps_player_records(conn))
        {
            let target_conn = *target_conn;
            if let Some((asker, addresses)) = self
                .sessions
                .get(&conn)
                .and_then(|s| Some((s.active?, s.addresses.clone())))
            {
                if target_conn != conn {
                    outcome = outcome.with_send(
                        target_conn,
                        Message::PeerLocation {
                            peer: Some(PeerRecord {
                                profile: asker,
                                addresses,
                                participant_slot: None,
                            }),
                        },
                    );
                }
            }
        }
        outcome
    }

    /// Hand a room to another occupant. Only its owner may.
    fn on_set_room_owner(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::SetRoomOwner, Reject::NotInRoom);
        };
        if self.room_owner(lobby, room) != Some(conn) {
            return Outcome::reject(conn, Operation::SetRoomOwner, Reject::NotRoomOwner);
        }
        // The recorded session does not check that the new owner is in the room; it
        // logs a warning and carries on. Refusing costs nothing and stops a room
        // being handed to somebody who cannot act on it.
        let in_room = self
            .sessions
            .values()
            .any(|s| s.active == Some(profile) && s.room == Some(room));
        if !in_room {
            return Outcome::reject(conn, Operation::SetRoomOwner, Reject::NotInRoom);
        }
        let new_owner = self
            .sessions
            .iter()
            .find(|(_, s)| s.active == Some(profile) && s.room == Some(room))
            .map(|(c, _)| *c);
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.owner = new_owner;
        }
        // The requester is answered, and the whole lobby sees the room record
        // with the new owner (inferred).
        let lobby_conns = self.room_record_audience(conn, lobby, room);
        let mut outcome = Outcome::send(
            conn,
            Message::Accepted {
                operation: Operation::SetRoomOwner,
            },
        )
        .with_broadcast(
            self.room_occupants(lobby, room),
            Message::RoomOwnerChanged {
                room,
                owner: profile,
                password: self.room_password(lobby, room),
            },
        );
        if let Some(detail) = self.room_detail(lobby, room) {
            outcome = outcome.with_broadcast(lobby_conns, Message::RoomUpdated(detail));
        }
        outcome
    }

    /// Rename a room and set or clear its password. Only its owner may, since
    /// the password decides who else gets in.
    fn on_set_room_name(
        &mut self,
        conn: ConnId,
        name: String,
        password: Option<String>,
    ) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::SetRoomName, Reject::NotInRoom);
        };
        if self.room_owner(lobby, room) != Some(conn) {
            return Outcome::reject(conn, Operation::SetRoomName, Reject::NotRoomOwner);
        }
        if name.len() > self.room_name_limit(conn) {
            return Outcome::reject(conn, Operation::SetRoomName, Reject::NameTooLong);
        }
        let taken = self
            .lobby(lobby)
            .map(|l| l.rooms.iter().any(|r| r.id != room && r.name == name))
            .unwrap_or(false);
        if taken {
            return Outcome::reject(conn, Operation::SetRoomName, Reject::RoomNameTaken);
        }
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.name = name;
            r.password = password;
        }
        let lobby_conns = self.room_record_audience(conn, lobby, room);
        let mut outcome = Outcome::send(
            conn,
            Message::Accepted {
                operation: Operation::SetRoomName,
            },
        );
        if let Some(detail) = self.room_detail(lobby, room) {
            outcome = outcome.with_broadcast(lobby_conns, Message::RoomUpdated(detail));
        }
        outcome
    }

    fn on_refresh_room_record(&mut self, conn: ConnId) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::default();
        };
        if self.room_owner(lobby, room) != Some(conn) {
            return Outcome::default();
        }
        // The whole lobby, bypassing the announce de-duplication: the setting
        // that changed is held outside the room detail, so the detail compares
        // equal to the one already announced.
        let audience = self
            .lobby(lobby)
            .map(|l| l.occupants.clone())
            .unwrap_or_default();
        match self.room_detail(lobby, room) {
            Some(detail) => {
                Outcome::default().with_broadcast(audience, Message::RoomUpdated(detail))
            }
            None => Outcome::default(),
        }
    }

    /// Forward a message to the rest of the room.
    ///
    /// `spectators_only` picks between the two relays: room settings go to every
    /// other occupant, while the connection details of the players in a match go
    /// only to those watching, who are the ones that need them.
    fn relay_to_room(
        &mut self,
        conn: ConnId,
        operation: Operation,
        message: Message,
        spectators_only: bool,
    ) -> Outcome {
        // A PES5 quick match has no join step: the host's settings arrive on
        // the room's own `0x4350` while both players still only hold the
        // reservation (READ, docs/pes5-pes6-parity.md), so the reservation's
        // holders are the room's members for that relay.
        let reserved = self
            .sessions
            .get(&conn)
            .filter(|s| !spectators_only && s.title.era() == pes_proto::Era::FixedBinary)
            .and_then(|s| Some((s.lobby?, s.quick_match?)));
        let Some((lobby, room)) = self.room_of(conn).or(reserved) else {
            return Outcome::reject(conn, operation, Reject::NotInRoom);
        };
        let holders: Vec<ConnId> = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| r.reserved.clone())
            .unwrap_or_default();
        let mut members = self.room_occupants(lobby, room);
        for c in holders {
            if !members.contains(&c) {
                members.push(c);
            }
        }
        // The settings are the last step of the pairing, and everything the
        // clients send after them (team, ready, goals, exit) is a room
        // command, so the holders become the room's occupants here, the
        // first searcher as its owner (CHOSEN; the client has no join step
        // to seat them with). Without it the match is played but no result
        // ever reaches a room to be recorded.
        if reserved.is_some()
            && operation == Operation::RelayRoomSettings
            && self.room_of(conn).is_none()
        {
            self.seat_quick_match_holders(lobby, room);
        }
        let targets: Vec<ConnId> = members
            .into_iter()
            .filter(|c| *c != conn)
            .filter(|c| {
                !spectators_only
                    || self
                        .sessions
                        .get(c)
                        .map(|s| s.participation == Participation::Spectating)
                        .unwrap_or(false)
            })
            .collect();
        Outcome::default().with_broadcast(targets, message)
    }

    /// Move a paired quick match room's reservation holders into the room.
    fn seat_quick_match_holders(&mut self, lobby: LobbyId, room: RoomId) {
        let holders: Vec<ConnId> = match self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            Some(r) if r.paired => {
                let holders = std::mem::take(&mut r.reserved);
                for c in &holders {
                    if !r.occupants.contains(c) {
                        r.occupants.push(*c);
                    }
                }
                r.owner = holders.first().copied();
                holders
            }
            _ => return,
        };
        for c in holders {
            if let Some(s) = self.sessions.get_mut(&c) {
                s.room = Some(room);
                s.quick_match = None;
                s.participation_cancelled_at = None;
            }
        }
    }

    /// Store PES 2009's profile card and comment on the active profile.
    ///
    /// The card is kept as sent, cut to [`MAX_PROFILE_CARD_LEN`] bytes.
    fn on_set_profile_card(&mut self, conn: ConnId, mut card: Vec<u8>, comment: String) -> Outcome {
        let Some(profile) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::SetProfileCard, Reject::NoProfileSelected);
        };
        card.truncate(MAX_PROFILE_CARD_LEN);
        if let Some(s) = self.sessions.get_mut(&conn) {
            if let Some(p) = s.profiles.iter_mut().find(|p| p.id == profile) {
                p.card = card;
                p.comment = comment;
            }
        }
        Outcome::send(
            conn,
            Message::Accepted {
                operation: Operation::SetProfileCard,
            },
        )
        .merged(self.profile_extras_saved(conn, profile))
    }

    /// Set the free text on the active profile.
    fn on_set_comment(&mut self, conn: ConnId, comment: String) -> Outcome {
        let Some(profile) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::SetComment, Reject::NoProfileSelected);
        };
        let comment = if comment.trim().is_empty() && !self.texts.default_comment.is_empty() {
            self.texts.default_comment.clone()
        } else {
            comment
        };
        if let Some(s) = self.sessions.get_mut(&conn) {
            if let Some(p) = s.profiles.iter_mut().find(|p| p.id == profile) {
                p.comment = comment;
            }
        }
        Outcome::send(
            conn,
            Message::Accepted {
                operation: Operation::SetComment,
            },
        )
        .merged(self.profile_extras_saved(conn, profile))
    }

    fn on_list_lobbies(&mut self, conn: ConnId) -> Outcome {
        if self.sessions.get(&conn).is_none_or(|s| s.account.is_none()) {
            return Outcome::reject(conn, Operation::ListLobbies, Reject::NotAuthenticated);
        }
        // Only this connection's title. A lobby from another game is not merely
        // uninteresting, it is unjoinable.
        let title = self.sessions.get(&conn).map(|s| s.title);
        let list = self
            .lobbies
            .iter()
            .filter(|l| Some(l.config.title) == title && l.group.is_none())
            .map(Lobby::summary)
            .collect();
        Outcome::send(conn, Message::LobbyList(list))
    }

    fn on_join_lobby(&mut self, conn: ConnId, lobby: LobbyId) -> Outcome {
        let Some(session) = self.sessions.get(&conn) else {
            return Outcome::reject(conn, Operation::JoinLobby, Reject::NotAuthenticated);
        };
        if session.account.is_none() {
            return Outcome::reject(conn, Operation::JoinLobby, Reject::NotAuthenticated);
        }
        // A profile must be chosen first: everyone else in the lobby is about to be
        // told who arrived, and that answer has to exist.
        let Some(profile) = session.active_profile().cloned() else {
            return Outcome::reject(conn, Operation::JoinLobby, Reject::NoProfileSelected);
        };
        if session.lobby.is_some() {
            return Outcome::reject(conn, Operation::JoinLobby, Reject::AlreadyInLobby);
        }

        let Some(target) = self.lobby(lobby) else {
            return Outcome::reject(conn, Operation::JoinLobby, Reject::NoSuchLobby);
        };
        // Reported as absent rather than refused: from the client's side a lobby
        // belonging to another title does not exist.
        if target.config.title != session.title {
            return Outcome::reject(conn, Operation::JoinLobby, Reject::NoSuchLobby);
        }
        if target.occupants.len() >= target.config.capacity as usize {
            return Outcome::reject(conn, Operation::JoinLobby, Reject::LobbyFull);
        }
        // A group's lobby is for its members alone.
        if let Some(group) = target.group {
            let member = session
                .account
                .as_ref()
                .is_some_and(|a| self.groups.group_of(a.id) == Some(group));
            if !member {
                return Outcome::reject(conn, Operation::JoinLobby, Reject::NotInGroup);
            }
        }
        // A lobby kept to some continents refuses a player from another one,
        // as though it were full (inferred: the client has no other answer).
        // An admin is let in anywhere.
        let allowed = self.lobby_flags(lobby).continents;
        if allowed != 0
            && session.continent.is_some_and(|c| allowed & c == 0)
            && !self.is_admin_conn(conn)
        {
            return Outcome::reject(conn, Operation::JoinLobby, Reject::LobbyFull);
        }
        // A fixed-binary type code below 0x20 names the divisions a lobby
        // admits, one bit each from the lowest (inferred; the client greys out
        // a lobby it may not enter).
        let code = target.config.type_code;
        if session.title.spec().lobby_player_records
            && code < crate::model::LOBBY_TYPE_NO_STATS
            && code & (1 << profile.fixed_division()) == 0
        {
            return Outcome::reject(conn, Operation::JoinLobby, Reject::LobbyFull);
        }

        let others = target.occupants.clone();
        let scrollback = target.scrollback();

        self.lobby_mut(lobby)
            .expect("checked above")
            .occupants
            .push(conn);
        self.sessions.get_mut(&conn).expect("checked above").lobby = Some(lobby);

        if self.keeps_player_records(conn) {
            if let Some(s) = self.sessions.get_mut(&conn) {
                s.history_due = Some((lobby, self.now + HISTORY_REPLAY_DELAY_SECS));
            }
        }
        let mut outcome = Outcome::send(conn, Message::LobbyJoined { lobby, scrollback });
        // Answered first, then the arriving player's own record, as both
        // captured fixed-binary sessions show it (`0x4203`, then `0x4220`).
        if self.keeps_player_records(conn) {
            outcome = outcome.with_send(
                conn,
                Message::LobbyOccupantArrived {
                    profile: profile.clone(),
                },
            );
        }
        outcome.with_broadcast(others, Message::LobbyOccupantArrived { profile })
    }

    fn on_leave_lobby(&mut self, conn: ConnId) -> Outcome {
        let Some(lobby) = self.sessions.get(&conn).and_then(|s| s.lobby) else {
            return Outcome::reject(conn, Operation::LeaveLobby, Reject::NotInLobby);
        };
        // Leaving a lobby implies leaving its room, so that path runs first and its
        // effects are kept. A quick match reservation goes with it: the room it
        // holds is in the lobby being left.
        let mut outcome = self.remove_from_room(conn);
        let released = self.release_quick_match(conn);
        outcome.effects.extend(released.effects);
        outcome.events.extend(released.events);

        let profile = self.profile_of(conn).map(|p| p.id);
        if let Some(l) = self.lobby_mut(lobby) {
            l.occupants.retain(|c| *c != conn);
        }
        if let Some(s) = self.sessions.get_mut(&conn) {
            s.lobby = None;
        }

        self.drop_group_lobby_if_unused(lobby);
        outcome = outcome.with_send(conn, Message::LobbyLeft { lobby });
        if let Some(profile) = profile {
            let others = self.others_in_lobby(lobby, conn);
            outcome = outcome.with_broadcast(others, Message::LobbyOccupantLeft { profile });
        }
        outcome
    }

    fn on_list_rooms(&mut self, conn: ConnId) -> Outcome {
        let Some(lobby) = self.sessions.get(&conn).and_then(|s| s.lobby) else {
            return Outcome::reject(conn, Operation::ListRooms, Reject::NotInLobby);
        };
        let ids: Vec<RoomId> = self
            .lobby(lobby)
            .map(|l| l.rooms.iter().map(|r| r.id).collect())
            .unwrap_or_default();
        let rooms = ids
            .into_iter()
            .filter(|id| !self.session_room_hidden(lobby, *id, conn))
            // PES 2017 and PES 2021 read their own room from the list, so it
            // is never hidden from its occupants there: a list without it
            // during a match's return left both players on an empty room
            // screen titled "[%d]%s" (OBSERVED, PES 2021 and PES 2016; PES
            // 2015 shares PES 2016's handlers and is INFERRED to do the same).
            .filter(|id| {
                (self.reads_own_room_from_list(conn)
                    && self.room_of(conn).map(|(_, r)| r) == Some(*id))
                    || !self.search_room_hidden(lobby, *id, conn)
            })
            .filter_map(|id| self.room_detail(lobby, id))
            .collect();
        Outcome::send(conn, Message::RoomList(rooms))
    }

    fn on_list_matches(&mut self, conn: ConnId) -> Outcome {
        let Some(lobby) = self.sessions.get(&conn).and_then(|s| s.lobby) else {
            return Outcome::reject(conn, Operation::ListRooms, Reject::NotInLobby);
        };
        let ids: Vec<RoomId> = self
            .lobby(lobby)
            .map(|l| {
                l.rooms
                    .iter()
                    .filter(|r| r.quick_match.is_none())
                    .map(|r| r.id)
                    .collect()
            })
            .unwrap_or_default();
        let rooms = ids
            .into_iter()
            .filter(|id| self.closed_to_joiners(lobby, *id))
            .filter_map(|id| self.room_detail(lobby, id))
            .collect();
        Outcome::send(conn, Message::RoomList(rooms))
    }

    /// Whether a room is hidden from `conn`'s list because it is a search
    /// room or has a match under way, which a key-value client must not be
    /// offered to join. The fixed-binary era is unchanged: its search room
    /// is listed and enterable like any other (inferred, see
    /// `the_room_a_search_opens_is_visible_and_joinable`).
    fn search_room_hidden(&self, lobby: LobbyId, room: RoomId, conn: ConnId) -> bool {
        self.in_key_value_era(conn) && self.closed_to_joiners(lobby, room)
    }

    fn reads_own_room_from_list(&self, conn: ConnId) -> bool {
        self.sessions.get(&conn).is_some_and(|s| {
            matches!(
                s.title,
                pes_proto::Title::Pes2015
                    | pes_proto::Title::Pes2016
                    | pes_proto::Title::Pes2017
                    | pes_proto::Title::Pes2018
                    | pes_proto::Title::Pes2019
                    | pes_proto::Title::Pes2020
                    | pes_proto::Title::Pes2021
            )
        })
    }

    fn in_key_value_era(&self, conn: ConnId) -> bool {
        self.sessions
            .get(&conn)
            .is_some_and(|s| s.title.era() == pes_proto::Era::KeyValue)
    }

    /// A room a quick match search holds, or whose match has started.
    fn closed_to_joiners(&self, lobby: LobbyId, room: RoomId) -> bool {
        self.lobby(lobby)
            .and_then(|l| l.room(room))
            .is_some_and(|r| {
                r.quick_match.is_some()
                    || (r.kicked_off && r.result_sent.is_none())
                    || matches!(
                        r.match_state.phase,
                        MatchPhase::TeamSelect | MatchPhase::Playing
                    )
            })
    }

    fn on_create_room(
        &mut self,
        conn: ConnId,
        name: String,
        password: Option<String>,
        capacity: Option<u8>,
    ) -> Outcome {
        let Some(lobby) = self.sessions.get(&conn).and_then(|s| s.lobby) else {
            return Outcome::reject(conn, Operation::CreateRoom, Reject::NotInLobby);
        };
        if self.maintenance {
            return Outcome::reject(conn, Operation::CreateRoom, Reject::Maintenance);
        }
        if name.len() > self.room_name_limit(conn) {
            return Outcome::reject(conn, Operation::CreateRoom, Reject::NameTooLong);
        }
        if self.sessions.get(&conn).and_then(|s| s.room).is_some() {
            return Outcome::reject(conn, Operation::CreateRoom, Reject::AlreadyInRoom);
        }
        let Some(profile) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::CreateRoom, Reject::NoProfileSelected);
        };

        let unique_names = self.room_rules.unique_names.unwrap_or_else(|| {
            self.sessions
                .get(&conn)
                .is_some_and(|s| s.title.spec().unique_room_names)
        });
        let default_minutes = self.room_rules.default_match_minutes;
        let Some(l) = self.lobby_mut(lobby) else {
            return Outcome::reject(conn, Operation::CreateRoom, Reject::NoSuchLobby);
        };
        // See `pes_proto::TitleSpec::unique_room_names`: the same exact-name
        // comparison a rename makes.
        if unique_names && l.rooms.iter().any(|r| r.name == name) {
            return Outcome::reject(conn, Operation::CreateRoom, Reject::RoomNameTaken);
        }
        if l.rooms.len() >= l.config.max_rooms {
            return Outcome::reject(conn, Operation::CreateRoom, Reject::TooManyRooms);
        }

        let id = RoomId(l.next_room_id);
        l.next_room_id += 1;
        l.rooms.push(Room {
            owner: None,
            match_starter: None,
            match_time: None,
            settings: None,
            lag_check: None,
            kicked_off_at: 0,
            exits: Vec::new(),
            pending_exit: None,
            id,
            name,
            password,
            invite_only: false,
            invited: Vec::new(),
            capacity: capacity.map_or(ROOM_CAPACITY, |c| c.clamp(1, ROOM_CAPACITY)),
            occupants: vec![conn],
            ready: Vec::new(),
            match_state: MatchState::default(),
            match_id: None,
            quick_match: None,
            reserved: Vec::new(),
            checks: Vec::new(),
            paired: false,
            recorded: None,
            entries: Vec::new(),
            kicked_off: false,
            announced: None,
            announce_window: (0, 0),
            last_result: Vec::new(),
            result_sent: None,
            room_match: false,
            waits_at: None,
            goals_counted: Vec::new(),
            challenger: None,
            match_minutes: default_minutes,
            client_options: Vec::new(),
            friendly: false,
        });
        {
            let s = self.sessions.get_mut(&conn).expect("session exists");
            s.room = Some(id);
            // Entering a room ends a participation lockout.
            s.participation_cancelled_at = None;
        }

        // The captured PES6 session: the room record to the lobby, then the
        // creator's answer, then the lobby hears the creator is seated
        // (`0x4306`, `0x4311`, `0x4222`).
        self.room_record_first(conn, lobby, id)
            .with_send(
                conn,
                Message::RoomJoined {
                    room: id,
                    match_time: None,
                },
            )
            .merged(self.seating_update(conn, id, true))
            .with_event(Event::RoomCreated {
                room: id,
                lobby,
                by: profile,
            })
    }

    // --- The PES5 challenge flow -----------------------------------------------
    //
    // PES6 lets a player walk into a room. PES5 makes them ask its owner, and the
    // order is easy to get wrong: the challenger is put in the
    // room **before** the owner has agreed, and a refusal takes them back out. So
    // an unanswered challenge is visible to the whole lobby, and every occupant
    // sees the room's occupancy change twice if it is refused.
    //
    // Keeping the join and the challenge as one path was tempting and would have
    // been wrong. A join succeeds or is refused on the spot; a challenge is
    // provisional, and the room has to remember whose it is so the owner's
    // one-byte answer can be attributed.

    /// The owner of a room, which is its first occupant.
    fn room_owner(&self, lobby: LobbyId, room: RoomId) -> Option<ConnId> {
        let r = self.lobby(lobby)?.room(room)?;
        r.owner
            .filter(|o| r.occupants.contains(o))
            .or_else(|| r.occupants.first().copied())
    }

    /// Whether a fixed-binary player may report on the room's match: its
    /// owner, a captain of one of its sides, or a player who said they are
    /// playing. The captured match has the owner report every goal, and the
    /// away captain leaving it; a spectator does neither.
    fn in_fixed_match(&self, conn: ConnId, lobby: LobbyId, room: RoomId) -> bool {
        if self.room_owner(lobby, room) == Some(conn) {
            return true;
        }
        let Some(session) = self.sessions.get(&conn) else {
            return false;
        };
        let side = session
            .active
            .and_then(|p| self.lobby(lobby)?.room(room)?.match_state.side_of(p));
        side.is_some() || session.participation == Participation::Playing
    }

    /// Every connection that is a player in a room whose match is being played.
    /// For the transport's idle limit: such a connection has nothing to say
    /// on the lobby socket while the match runs.
    pub fn conns_in_running_match(&self) -> Vec<ConnId> {
        let mut out = Vec::new();
        for lobby in &self.lobbies {
            for room in lobby
                .rooms
                .iter()
                .filter(|r| r.match_state.phase == MatchPhase::Playing)
            {
                for conn in self.room_occupants(lobby.config.id, room.id) {
                    if self.in_fixed_match(conn, lobby.config.id, room.id) {
                        out.push(conn);
                    }
                }
            }
        }
        out
    }

    fn on_challenge(
        &mut self,
        conn: ConnId,
        room: RoomId,
        ping: u8,
        password: Option<String>,
    ) -> Outcome {
        let Some(lobby) = self.sessions.get(&conn).and_then(|s| s.lobby) else {
            return Outcome::reject(conn, Operation::Challenge, Reject::NotInLobby);
        };
        if self.maintenance {
            return Outcome::reject(conn, Operation::Challenge, Reject::Maintenance);
        }
        if self.sessions.get(&conn).and_then(|s| s.room).is_some() {
            return Outcome::reject(conn, Operation::Challenge, Reject::AlreadyInRoom);
        }
        let Some(profile) = self.profile_of(conn).cloned() else {
            return Outcome::reject(conn, Operation::Challenge, Reject::NoProfileSelected);
        };
        let Some(target) = self.lobby(lobby).and_then(|l| l.room(room)) else {
            return Outcome::reject(conn, Operation::Challenge, Reject::NoSuchRoom);
        };
        if target.challenger.is_some() {
            return Outcome::reject(conn, Operation::Challenge, Reject::ChallengePending);
        }
        // A challenge is how PES5 joins a room, so the room's password is
        // checked here as `JoinRoom` checks it.
        if let Some(expected) = &target.password {
            if password.as_deref() != Some(expected.as_str()) {
                return Outcome::reject(conn, Operation::Challenge, Reject::WrongPassword);
            }
        }
        if target.occupants.len() >= target.capacity as usize {
            return Outcome::reject(conn, Operation::Challenge, Reject::RoomFull);
        }
        let Some(owner) = self.room_owner(lobby, room) else {
            return Outcome::reject(conn, Operation::Challenge, Reject::NoRoomOwner);
        };
        // The recorded session refuses a challenge between two builds before anything
        // else happens, because a match between them desynchronises. Ours is the
        // same check one level up: a lobby belongs to one title, so two players
        // in one lobby already agree. Kept anyway, because it is cheap and
        // because a future shard that relaxed lobby scoping would need it.
        let same_title = self
            .sessions
            .get(&conn)
            .zip(self.sessions.get(&owner))
            .is_some_and(|(a, b)| a.title.can_share_lobby_with(b.title));
        if !same_title {
            return Outcome::reject(conn, Operation::Challenge, Reject::TitleMismatch);
        }
        // Two language builds of one game, where the deployment keeps them
        // apart: PES5, WE9 and WE9 LE served on one port set share lobbies
        // and differ in this byte (inferred).
        let languages = (
            self.sessions.get(&conn).and_then(|s| s.language),
            self.sessions.get(&owner).and_then(|s| s.language),
        );
        if self.compare_language && languages.0 != languages.1 {
            return Outcome::reject(conn, Operation::Challenge, Reject::TitleMismatch);
        }
        // Different game data, where the deployment compares it: a challenge
        // between two roster hashes is refused (inferred).
        if !self.rosters_agree(conn, owner) {
            return Outcome::reject(conn, Operation::Challenge, Reject::RosterMismatch);
        }

        // In first, answered second.
        let existing = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| r.occupants.clone());
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.occupants.push(conn);
            r.challenger = Some(conn);
        }
        {
            let s = self.sessions.get_mut(&conn).expect("session exists");
            s.room = Some(room);
            // Entering a room ends a participation lockout.
            s.participation_cancelled_at = None;
        }

        // The captured PES5 session tells the lobby the room changed and the
        // challenger is seated before the owner hears of the challenge.
        // The challenger included, as captured.
        let mut outcome = Outcome::default();
        if let Some(detail) = self.room_detail(lobby, room) {
            let watchers = if self.keeps_player_records(conn) {
                self.lobby(lobby)
                    .map(|l| l.occupants.clone())
                    .unwrap_or_default()
            } else {
                self.others_in_lobby(lobby, conn)
            };
            outcome = outcome.with_broadcast(watchers, Message::RoomUpdated(detail));
        }
        let _ = existing;
        // As the owner would see the profile on its own page: PES5 draws the
        // challenge dialog from this record, and a rank left at 0 shows as
        // "-" (seen on a retail client, 2026-10-06).
        let challenger = Box::new(self.profile_as_shown(owner, profile));
        outcome
            .merged(self.seating_update(conn, room, true))
            .with_send(owner, Message::ChallengeReceived { challenger, ping })
    }

    fn on_respond_to_challenge(&mut self, conn: ConnId, accept: bool) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::RespondToChallenge, Reject::NotInRoom);
        };
        // Only the owner answers. Anybody else in the room saying yes would let
        // a spectator admit a challenger the owner had not agreed to.
        if self.room_owner(lobby, room) != Some(conn) {
            return Outcome::reject(conn, Operation::RespondToChallenge, Reject::NotACaptain);
        }
        let Some(challenger) = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .and_then(|r| r.challenger)
        else {
            return Outcome::reject(conn, Operation::RespondToChallenge, Reject::NoSuchChallenge);
        };
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.challenger = None;
        }

        if accept {
            self.schedule_history(conn);
            self.schedule_history(challenger);
            let name = self
                .profile_of(challenger)
                .map(|p| p.name.clone())
                .unwrap_or_default();
            let room_name = self
                .lobby(lobby)
                .and_then(|l| l.room(room))
                .map(|r| r.name.clone())
                .unwrap_or_default();
            let mut outcome = Outcome::send(
                conn,
                Message::ChallengeSettled {
                    challenger: name,
                    room,
                    room_name,
                },
            )
            .with_send(challenger, Message::ChallengeAccepted { room });
            // The address exchange the join path does, because the two players
            // are about to connect to each other and nothing else will hand them
            // the addresses.
            let peers = self.peer_records(lobby, room);
            let relay = self.relay_host(lobby, room);
            outcome = outcome
                .with_send(
                    challenger,
                    Message::PeerAddresses {
                        room,
                        peers: peers.clone(),
                        relay,
                        arrived: None,
                    },
                )
                .with_send(
                    conn,
                    Message::PeerAddresses {
                        room,
                        peers,
                        relay,
                        arrived: None,
                    },
                );
            if let Some(detail) = self.room_detail(lobby, room) {
                let watchers = self.others_in_lobby(lobby, conn);
                outcome = outcome.with_broadcast(watchers, Message::RoomUpdated(detail));
            }
            // The lobby sees both players seated in the room, a player record
            // for each (inferred).
            return outcome
                .merged(self.seating_update(conn, room, true))
                .merged(self.seating_update(challenger, room, true));
        }

        // Refused: the challenger comes back out, and the lobby sees the room
        // change a second time.
        let mut outcome = self.remove_from_room(challenger);
        // `remove_from_room` tells the leaver they left a room. A refused
        // challenger was never really in one as far as their client is
        // concerned, so that notice is dropped and replaced with the refusal.
        outcome.effects.retain(
            |e| !matches!(e, crate::command::Effect::Send { conn: c, .. } if *c == challenger),
        );
        outcome.effects.retain(|e| !is_occupant_left(e));
        // Nothing goes to the owner (inferred): its settled packet (`0x4330`)
        // means a challenger is coming in.
        outcome.with_send(challenger, Message::ChallengeRefused)
    }

    fn on_cancel_challenge(&mut self, conn: ConnId) -> Outcome {
        // Somebody in no room is answered as though it had withdrawn
        // (inferred).
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::send(conn, Message::ChallengeCancelled);
        };
        let is_challenger = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .and_then(|r| r.challenger)
            == Some(conn);
        if !is_challenger {
            return self.leave_room_by_cancel(conn, lobby, room);
        }
        let owner = self.room_owner(lobby, room);
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.challenger = None;
        }
        let mut outcome = self.remove_from_room(conn);
        // The owner is told of the withdrawal on its own packet; a challenger
        // was never an occupant to its client, so neither side hears it left a
        // room (inferred: the canceller gets only `0x4326`).
        outcome.effects.retain(|e| !is_occupant_left(e));
        outcome.effects.retain(|e| {
            !matches!(e, crate::command::Effect::Send { conn: c, message: Message::RoomLeft { .. } } if *c == conn)
        });
        outcome = outcome.with_send(conn, Message::ChallengeCancelled);
        if let Some(owner) = owner {
            outcome = outcome.with_send(owner, Message::ChallengeWithdrawn);
        }
        outcome
    }

    /// `0x4325` from a seated occupant: it leaves the room (inferred). The
    /// client's only sender of `0x4325` (`0x83c090`, a u32 body) is called from
    /// the challenge-wait handler, on its cancel button (`0x48a1b9`) and on a
    /// timer (`0x48a30d`) (READ), so a seated player sends it when its cancel
    /// crosses the owner's accept. The lobby hears the room change as for any
    /// exit; whoever owns the room afterwards gets `0x4324` and the sender
    /// `0x4326`, in place of the room-exit packets, since the sender's client
    /// is still on the challenge screen.
    fn leave_room_by_cancel(&mut self, conn: ConnId, lobby: LobbyId, room: RoomId) -> Outcome {
        // An owner leaving with a challenge still waiting refuses it first, so
        // the challenger is not left holding a room nobody can answer it in
        // (chosen).
        let pending = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .and_then(|r| r.challenger);
        let mut outcome = Outcome::default();
        if pending.is_some() && self.room_owner(lobby, room) == Some(conn) {
            outcome = self.on_respond_to_challenge(conn, false);
        }
        let mut left = self.remove_from_room(conn);
        left.effects.retain(|e| !is_occupant_left(e));
        left.effects.retain(|e| {
            !matches!(e, crate::command::Effect::Send { conn: c, message: Message::RoomLeft { .. } } if *c == conn)
        });
        outcome = outcome
            .merged(left)
            .with_send(conn, Message::ChallengeCancelled);
        if let Some(owner) = self.room_owner(lobby, room) {
            outcome = outcome.with_send(owner, Message::ChallengeWithdrawn);
        }
        outcome
    }

    fn on_join_room(&mut self, conn: ConnId, room: RoomId, password: Option<String>) -> Outcome {
        let Some(lobby) = self.sessions.get(&conn).and_then(|s| s.lobby) else {
            return Outcome::reject(conn, Operation::JoinRoom, Reject::NotInLobby);
        };
        if self.maintenance {
            return Outcome::reject(conn, Operation::JoinRoom, Reject::Maintenance);
        }
        if self.sessions.get(&conn).and_then(|s| s.room).is_some() {
            return Outcome::reject(conn, Operation::JoinRoom, Reject::AlreadyInRoom);
        }
        let Some(profile) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::JoinRoom, Reject::NoProfileSelected);
        };

        let Some(target) = self.lobby(lobby).and_then(|l| l.room(room)) else {
            return Outcome::reject(conn, Operation::JoinRoom, Reject::NoSuchRoom);
        };
        // An invite-only room admits the players it invited and nobody else,
        // and an invitation stands in for the password: the owner who invited
        // someone has already vouched for them. That holds for an open room's
        // password too.
        let invited = target.invited.contains(&profile);
        if target.invite_only && !invited {
            return Outcome::reject(conn, Operation::JoinRoom, Reject::NotInvited);
        }
        if let Some(expected) = &target.password {
            if !invited && password.as_deref() != Some(expected.as_str()) {
                return Outcome::reject(conn, Operation::JoinRoom, Reject::WrongPassword);
            }
        }
        if target.occupants.len() >= target.capacity as usize {
            return Outcome::reject(conn, Operation::JoinRoom, Reject::RoomFull);
        }
        // A key-value client is not let into a search room it holds no
        // reservation in, or into a room whose match has started.
        if self.in_key_value_era(conn)
            && self.closed_to_joiners(lobby, room)
            && !target.reserved.contains(&conn)
        {
            return Outcome::reject(conn, Operation::JoinRoom, Reject::RoomFull);
        }
        // A session room admits nobody while its members wait: they are
        // seated by the session itself.
        if self.session_waiting(lobby, room) {
            return Outcome::reject(conn, Operation::JoinRoom, Reject::RoomFull);
        }

        let existing = target.occupants.clone();
        self.lobby_mut(lobby)
            .and_then(|l| l.room_mut(room))
            .expect("checked above")
            .occupants
            .push(conn);
        {
            let s = self.sessions.get_mut(&conn).expect("session exists");
            s.room = Some(room);
            // Entering a room ends a participation lockout.
            s.participation_cancelled_at = None;
        }

        // Both directions of the address exchange happen here. The joiner needs
        // everyone already present, and everyone present needs the joiner. Omitting
        // either leaves a pair unable to connect to each other.
        let peers = self.peer_records(lobby, room);
        let relay = self.relay_host(lobby, room);
        // The captured PES6 session: the room record to the lobby, the
        // joiner's answer and address run, then the lobby hears the joiner is
        // seated (`0x4306`, `0x4321`, `0x4346`..`0x4348`, `0x4222`).
        // See `TitleSpec::joiner_in_own_run`.
        let own_run: Vec<PeerRecord> = if self
            .sessions
            .get(&conn)
            .is_some_and(|s| !s.title.spec().joiner_in_own_run)
        {
            peers
                .iter()
                .filter(|p| p.profile != profile)
                .cloned()
                .collect()
        } else {
            peers.clone()
        };
        self.room_record_first(conn, lobby, room)
            .with_send(
                conn,
                Message::RoomJoined {
                    room,
                    match_time: self.room_match_time(lobby, room),
                },
            )
            .with_send(
                conn,
                Message::PeerAddresses {
                    room,
                    peers: own_run,
                    relay,
                    arrived: None,
                },
            )
            .with_broadcast(existing.clone(), Message::RoomOccupantArrived { profile })
            .with_broadcast(
                existing,
                Message::PeerAddresses {
                    room,
                    peers,
                    relay,
                    arrived: Some(profile),
                },
            )
            .merged(self.seating_update(conn, room, true))
    }

    fn on_leave_room(&mut self, conn: ConnId) -> Outcome {
        if let Some(old) = self
            .sessions
            .get_mut(&conn)
            .and_then(|s| s.moved_from.take())
        {
            return Outcome::send(conn, Message::RoomLeft { room: old });
        }
        if self.sessions.get(&conn).and_then(|s| s.room).is_none() {
            // A paired quick-match player holds a reservation in the room
            // rather than a seat until it accepts, and PES 2021 leaves a pairing
            // that failed with the same command it leaves a room with
            // (observed). Leaving then means giving the reservation up.
            if self
                .sessions
                .get(&conn)
                .is_some_and(|s| s.quick_match.is_some())
            {
                return self.release_quick_match(conn);
            }
            // PES 2013's session module leaves its session room with the same
            // command (slot 7 of its table, `0x5580f0`).
            if let Some(left) = self.leave_session_room_on_request(conn) {
                return left;
            }
            return Outcome::reject(conn, Operation::LeaveRoom, Reject::NotInRoom);
        }
        // A member seated by its session gives its seat in the session up
        // too, so whoever is left is told as the session tells it.
        self.leaving = Some(conn);
        let left = self.remove_from_room(conn);
        self.leaving = None;
        left.merged(self.leave_session_room(conn))
            .merged(self.drop_made_matches(conn))
    }

    /// Taking part refused for a roster mismatch: the player is refused, and
    /// the room is told why on its chat from "SYSTEM" (inferred), naming the
    /// first participant whose roster differs as the `{host}`.
    fn roster_refusal(&self, conn: ConnId, lobby: LobbyId, room: RoomId) -> Outcome {
        let refused = Outcome::reject(conn, Operation::SetParticipation, Reject::RosterMismatch);
        // The player named against the refused one is a participant whose
        // roster it actually differs from, the first by seat. Naming simply
        // the first participant blamed a host that agreed with it whenever
        // the clash was with someone seated later.
        let clashing: Vec<ProfileId> = self
            .room_occupants(lobby, room)
            .into_iter()
            .filter(|c| {
                *c != conn
                    && self
                        .sessions
                        .get(c)
                        .is_some_and(|s| s.participation == Participation::Playing)
                    && !self.rosters_agree(conn, *c)
            })
            .filter_map(|c| self.profile_of(c).map(|p| p.id))
            .collect();
        let host = self
            .room_detail(lobby, room)
            .and_then(|d| {
                d.occupants
                    .iter()
                    .filter(|o| clashing.contains(&o.profile))
                    .min_by_key(|o| o.participant_slot)
                    .map(|o| o.profile)
            })
            .and_then(|p| {
                self.sessions.values().find_map(|s| {
                    s.active_profile()
                        .filter(|q| q.id == p)
                        .map(|q| q.name.as_str().to_string())
                })
            });
        let player = self
            .profile_of(conn)
            .map(|p| p.name.as_str().to_string())
            .unwrap_or_default();
        let text = crate::texts::fill(
            &self.texts.roster_mismatch,
            &[("host", &host.unwrap_or_default()), ("player", &player)],
        );
        let line = ChatMessage {
            from: ProfileId(0),
            from_name: Name::new("SYSTEM"),
            text,
            echo: Some([0x01, 0x08, 0, 0, 0, 0]),
        };
        refused.with_broadcast(self.room_occupants(lobby, room), Message::ChatPosted(line))
    }

    fn on_set_participation(&mut self, conn: ConnId, participation: Participation) -> Outcome {
        let Some(session) = self.sessions.get_mut(&conn) else {
            return Outcome::reject(conn, Operation::SetParticipation, Reject::NotAuthenticated);
        };
        if session.room.is_none() {
            return self
                .session_participation(conn, participation)
                .unwrap_or_else(|| {
                    Outcome::reject(conn, Operation::SetParticipation, Reject::NotInRoom)
                });
        }
        // Cancelled by the owner a moment ago: refused for a while, and the
        // room is still told who takes part (inferred).
        let locked = self
            .sessions
            .get(&conn)
            .and_then(|s| s.participation_cancelled_at)
            .is_some_and(|at| self.now - at < PARTICIPATION_LOCKOUT_SECS);
        if participation == Participation::Playing && locked {
            if let Some((lobby, room)) = self.room_of(conn) {
                return Outcome::reject(
                    conn,
                    Operation::SetParticipation,
                    Reject::RecentlyCancelled,
                )
                .merged(self.participation_update(lobby, room));
            }
        }
        if participation == Participation::Playing && self.compare_roster {
            if let Some((lobby, room)) = self
                .room_of(conn)
                .filter(|(l, _)| self.lobby_flags(*l).check_roster_hash)
            {
                let clash = self.room_occupants(lobby, room).into_iter().any(|c| {
                    c != conn
                        && self
                            .sessions
                            .get(&c)
                            .is_some_and(|s| s.participation == Participation::Playing)
                        && !self.rosters_agree(conn, c)
                });
                if clash {
                    return self.roster_refusal(conn, lobby, room);
                }
            }
        }
        if participation == Participation::Playing
            && (self.compare_checksums || self.compare_versions)
        {
            if let Some((lobby, room)) = self.room_of(conn) {
                let clash = self.room_occupants(lobby, room).into_iter().any(|c| {
                    c != conn
                        && self
                            .sessions
                            .get(&c)
                            .is_some_and(|s| s.participation == Participation::Playing)
                        && !self.checksums_agree(conn, c)
                });
                if clash {
                    return Outcome::reject(
                        conn,
                        Operation::SetParticipation,
                        Reject::ChecksumMismatch,
                    );
                }
            }
        }
        if let Some(entry) = self.started_session_entry(conn, participation) {
            return entry;
        }
        let Some(session) = self.sessions.get_mut(&conn) else {
            return Outcome::reject(conn, Operation::SetParticipation, Reject::NotAuthenticated);
        };
        session.participation = participation;
        let playing = participation == Participation::Playing;
        if playing {
            if let Some(r) = self
                .room_of(conn)
                .and_then(|(l, r)| self.lobby_mut(l)?.room_mut(r))
            {
                r.entries.retain(|(c, _)| *c != conn);
                r.entries.push((conn, true));
            }
        }
        // Peers need to know who is playing rather than watching, so the change is
        // published as a fresh address set rather than a bespoke message. The
        // player who asked is answered on its own packet as well; see
        // `Message::ParticipationAcknowledged`.
        // See `TitleSpec::peer_records_on_participation`.
        let resend = self
            .sessions
            .get(&conn)
            .is_none_or(|s| s.title.spec().peer_records_on_participation);
        let mut outcome = if resend {
            self.on_request_peer_addresses(conn)
        } else {
            Outcome::default()
        };
        // The rest of the room gets the same address set: whether a peer is
        // playing is what the change is about, and a client that learns it
        // only when it next asks starts a match with a stale roster.
        if let Some((lobby, room)) = self.room_of(conn).filter(|_| resend) {
            let others: Vec<ConnId> = self
                .room_occupants(lobby, room)
                .into_iter()
                .filter(|c| *c != conn)
                .collect();
            let peers = self.peer_records(lobby, room);
            let relay = self.relay_host(lobby, room);
            outcome = outcome.with_broadcast(
                others,
                Message::PeerAddresses {
                    room,
                    peers,
                    relay,
                    arrived: None,
                },
            );
        }
        // The room hears who is taking part, then the requester is answered
        // with its own slot (inferred,
        // docs/pes5-pes6-reference-facts.md, section 7).
        let mut slot = None;
        if let Some((lobby, room)) = self.room_of(conn) {
            outcome = outcome.merged(self.participation_update(lobby, room));
            let me = self.profile_of(conn).map(|p| p.id);
            slot = self
                .room_detail(lobby, room)
                .and_then(|d| d.occupants.into_iter().find(|o| Some(o.profile) == me))
                .and_then(|o| o.participant_slot);
        }
        outcome.with_send(
            conn,
            // Nothing here refuses a toggle, so what was asked for is what took
            // effect. The two fields stay separate because the recorded session has a
            // roster check that can make them differ, and collapsing them now
            // would mean re-deriving the distinction when that is implemented.
            Message::ParticipationAcknowledged {
                requested: playing,
                effective: playing,
                slot,
            },
        )
    }

    fn on_spectate(&mut self, conn: ConnId, watch: bool) -> Outcome {
        let Some(session) = self.sessions.get_mut(&conn) else {
            return Outcome::reject(conn, Operation::Spectate, Reject::NotAuthenticated);
        };
        if session.room.is_none() {
            return Outcome::reject(conn, Operation::Spectate, Reject::NotInRoom);
        }
        session.watching = watch;
        Outcome::send(conn, Message::SpectatingAcknowledged)
    }

    fn on_request_peer_addresses(&mut self, conn: ConnId) -> Outcome {
        let session = self.sessions.get(&conn);
        let (Some(lobby), Some(room)) =
            (session.and_then(|s| s.lobby), session.and_then(|s| s.room))
        else {
            return Outcome::reject(conn, Operation::RequestPeerAddresses, Reject::NotInRoom);
        };
        let peers = self.peer_records(lobby, room);
        let relay = self.relay_host(lobby, room);
        let outcome = Outcome::send(
            conn,
            Message::PeerAddresses {
                room,
                peers,
                relay,
                arrived: None,
            },
        );
        // After its own answer, so that the entry list it carries reaches the
        // client before the room is shown waiting again.
        let outcome = outcome.merged(self.returned_to_room(conn, lobby, room));
        // Past the room's idle phase, the settings already set go to the
        // asker again after the address run (inferred).
        let stored = self.lobby(lobby).and_then(|l| l.room(room)).and_then(|r| {
            let past_idle = !matches!(r.match_state.phase, MatchPhase::Idle | MatchPhase::Ready);
            past_idle.then(|| r.settings.clone()).flatten()
        });
        match stored {
            Some(settings) => outcome.with_send(conn, Message::GameSettings(settings)),
            None => outcome,
        }
    }

    /// Keep a key-value-era room's match: its sides and score, and on its end
    /// the result both players are sent.
    ///
    /// Nothing here refuses a report on the grounds of match phase: the
    /// clients run the match and the server cannot see it, so a report is
    /// taken as fact. A result is sent once; `match_state.state` holds
    /// [`RESULT_SENT`] after it, until the next match reports its sides.
    ///
    /// What is refused is a report nobody in the match could have made, since
    /// each one ends up in two players' records:
    ///
    /// - A report from anyone but a participant: a side the current match
    ///   names, a player who entered it (`CMD_ENTRY_GAME`), or any member of a
    ///   room a pairing made, where every member is one of the pair.
    /// - Sides naming anyone who is not a member of the room, or one player
    ///   on both sides.
    /// - Sides once the match has kicked off, which would wipe its score.
    /// - Sides after a result that name a player who played here and has not
    ///   entered again since. Every observed PES 2013 attempt starts with each
    ///   player's `CMD_ENTRY_GAME entry=TRUE` before the host's sides (the
    ///   two-client capture of 2026-09-26), so a rematch passes; a second
    ///   result forged against the same opponent does not. **Chosen**: a
    ///   player who never entered is not protected by this, because the
    ///   quick-match flows of both generations never enter at all.
    ///
    /// A refusal is silent on the wire: the catalog acknowledged the report
    /// already, and any other answer makes the client abandon the match.
    fn apply_match_report(
        &mut self,
        conn: ConnId,
        report: crate::command::MatchReport,
        at: i64,
    ) -> Outcome {
        use crate::command::{MatchEndReason, MatchReport};
        use crate::model::{Period, Side};
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::ReportMatch, Reject::NotInRoom);
        };
        let reporter = self.profile_of(conn).map(|p| p.id);
        let entered = self
            .sessions
            .get(&conn)
            .is_some_and(|s| s.participation == Participation::Playing);
        let occupants = self.room_occupants(lobby, room);
        let members: Vec<(ConnId, ProfileId)> = {
            let reserved = self
                .lobby(lobby)
                .and_then(|l| l.room(room))
                .map(|r| r.reserved.clone())
                .unwrap_or_default();
            occupants
                .iter()
                .chain(reserved.iter())
                .filter_map(|c| Some((*c, self.profile_of(*c)?.id)))
                .collect()
        };
        if let MatchReport::LeftGame = report {
            // Taking part belongs to one match. Carried over, the first
            // player to press Start on a rematch counted the other as entered
            // and passed the entry gate alone, into a peer sync with no timer.
            if let Some(s) = self.sessions.get_mut(&conn) {
                s.participation = Participation::default();
            }
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                r.entries.retain(|(c, _)| *c != conn);
                r.ready.retain(|c| *c != conn);
            }
            let left = self.session_match_left(conn);
            // OBSERVED on PES 2016 (PES 2015 is INFERRED alike): the last request after a room
            // match is `CMD_LEAVE_GAME`; it never sends `CMD_GET_ENTRY_GAME`,
            // so leaving the game is its return to the room. OBSERVED on PES 2014
            // with three clients: its entry list and room list requests come
            // before `CMD_LEAVE_GAME` and nothing is asked after it, so the room
            // stayed `RESULTWAIT` and the next Start Match was refused.
            let sends_no_entry_query = self.sessions.get(&conn).is_some_and(|s| {
                matches!(
                    s.title,
                    pes_proto::Title::Pes2014
                        | pes_proto::Title::Pes2015
                        | pes_proto::Title::Pes2016
                )
            });
            return if sends_no_entry_query {
                left.merged(self.returned_to_room(conn, lobby, room))
            } else {
                left
            };
        }
        if let Some(coop_left) = self.coop_player_left(conn, (lobby, room), &report, &members) {
            return coop_left;
        }
        let coop_match = self.coop_match(lobby, room).cloned();
        let session_sides = self.session_sides(lobby, room);
        let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) else {
            return Outcome::reject(conn, Operation::ReportMatch, Reject::NoSuchRoom);
        };
        let paired = r.quick_match.is_some();
        let named =
            reporter.is_some_and(|p| team_side(&r.match_state, coop_match.as_ref(), p).is_some());
        let refuse = || Outcome::reject(conn, Operation::ReportMatch, Reject::NotPlaying);
        if let MatchReport::Sides { home, away, .. } = report {
            let member = |p: ProfileId| members.iter().find(|(_, m)| *m == p).map(|(c, _)| *c);
            let sides: Vec<ProfileId> = [home, away].into_iter().flatten().collect();
            let Some(conns) = sides
                .iter()
                .map(|p| member(*p))
                .collect::<Option<Vec<ConnId>>>()
            else {
                return refuse();
            };
            let reporter_named = reporter.is_some_and(|p| sides.contains(&p));
            let stale = |c: &ConnId| r.entries.iter().any(|(e, fresh)| e == c && !fresh);
            let after_result = r.match_state.state == RESULT_SENT;
            if (home.is_some() && home == away)
                || !(reporter_named || entered || paired)
                || (r.kicked_off && !after_result)
                || (after_result && conns.iter().any(stale))
            {
                return refuse();
            }
        } else if !(named || entered || paired) {
            return refuse();
        }
        let reporter_side =
            reporter.and_then(|p| team_side(&r.match_state, coop_match.as_ref(), p));
        let m = &mut r.match_state;
        let (winner, reason) = match report {
            MatchReport::Sides { home, away, extras } => {
                m.home = home;
                m.away = away;
                // A session's other members play on with the two leaders the
                // host names; see `world::session_rooms`.
                if let Some(sides) = session_sides {
                    m.extras = sides
                        .into_iter()
                        .filter(|(p, _)| Some(*p) != home && Some(*p) != away)
                        .collect();
                } else {
                    // Only players in the room play; a listed pid with no
                    // seat is left out rather than recorded.
                    m.extras = extras
                        .into_iter()
                        .filter(|(p, _)| members.iter().any(|(_, m)| m == p))
                        .collect();
                }
                m.home_goals = Default::default();
                m.away_goals = Default::default();
                m.home_team = None;
                m.away_team = None;
                m.walked_out.clear();
                m.state = 0;
                r.recorded = None;
                r.result_sent = None;
                r.kicked_off = false;
                r.goals_counted.clear();
                return Outcome::default();
            }
            MatchReport::Period(period) => {
                if m.state == RESULT_SENT {
                    return Outcome::default();
                }
                r.kicked_off = true;
                m.state = match period {
                    Period::FirstHalf => 0,
                    Period::SecondHalf => 2,
                    Period::ExtraFirst => 4,
                    Period::ExtraSecond => 6,
                    Period::Penalties => 8,
                };
                return Outcome::default();
            }
            MatchReport::Goal { side } | MatchReport::GoalAt { side, .. } => {
                if m.state == RESULT_SENT {
                    return Outcome::default();
                }
                if let MatchReport::GoalAt { clock, .. } = report {
                    if r.goals_counted.contains(&(side, clock)) {
                        return Outcome::default();
                    }
                    r.goals_counted.push((side, clock));
                }
                r.kicked_off = true;
                let period = m.current_period();
                match side {
                    Side::Home => m.home_goals.add(period),
                    Side::Away => m.away_goals.add(period),
                }
                return Outcome::default();
            }
            MatchReport::Teams { home, away } => {
                if m.state != RESULT_SENT {
                    m.home_team = home.or(m.home_team);
                    m.away_team = away.or(m.away_team);
                    let sides = [(Side::Home, m.home, home), (Side::Away, m.away, away)];
                    // SEAM: a competition entry is the only place a PES 2013
                    // player names its team to the server before the match
                    // (`CMD_SET_COMPLG_TEAM`); ranked, free and community
                    // matches send no per-player team, only the host's
                    // `CMD_SET_GAMETEAM` (inferred, from the request schema),
                    // so there is nothing to compare there. If a client read
                    // finds a per-player team report in those modes, record it
                    // per session and extend `chosen_team_in` to read it.
                    let mut outcome = Outcome::default();
                    for (side, profile, reported) in sides {
                        let (Some(profile), Some(reported)) = (profile, reported) else {
                            continue;
                        };
                        if let Some(chosen) = self
                            .chosen_team_in(lobby, room, profile)
                            .filter(|c| *c != reported)
                        {
                            outcome.events.push(Event::TeamMismatch {
                                profile,
                                side,
                                chosen,
                                reported,
                            });
                        }
                    }
                    return outcome;
                }
                let Some(match_id) = r.recorded else {
                    return Outcome::default();
                };
                if !self.records.set_teams(match_id, home, away) {
                    return Outcome::default();
                }
                return Outcome::default().with_event(Event::MatchTeamsRecorded {
                    match_id,
                    home,
                    away,
                });
            }
            MatchReport::LeftGame => return Outcome::default(),
            _ if m.state == RESULT_SENT => return Outcome::default(),
            MatchReport::GaveUp => (reporter_side.map(Side::other), MatchEndReason::GaveUp),
            MatchReport::Ended { reason } => {
                let winner = match reason {
                    MatchEndReason::Normal => {
                        let s = m.score();
                        match s.home.cmp(&s.away) {
                            std::cmp::Ordering::Greater => Some(Side::Home),
                            std::cmp::Ordering::Less => Some(Side::Away),
                            std::cmp::Ordering::Equal => None,
                        }
                    }
                    MatchEndReason::Injury { winner } => Some(winner),
                    MatchEndReason::Forfeited | MatchEndReason::GaveUp => reporter_side,
                    MatchEndReason::OwnGoal | MatchEndReason::Abnormal => None,
                };
                (winner, reason)
            }
        };
        let score = m.score();
        let (home, away) = (m.home, m.away);
        // Who walked out, for a result that says somebody did: the player who
        // gave up, or the one a forfeit was reported against.
        let reporting_side = reporter_side;
        let abandoned_by = match reason {
            MatchEndReason::GaveUp if matches!(report, MatchReport::GaveUp) => {
                reporting_side.and(reporter)
            }
            // The player who walked out on the reporter's opponents, when one
            // did; otherwise the opposing side's leader.
            MatchEndReason::Forfeited | MatchEndReason::GaveUp => reporting_side.and_then(|s| {
                m.walked_out
                    .iter()
                    .copied()
                    .find(|p| team_side(m, coop_match.as_ref(), *p) == Some(s.other()))
                    .or(match s {
                        Side::Home => away,
                        Side::Away => home,
                    })
            }),
            _ => None,
        };
        let played = m.clone();
        let kicked_off = r.kicked_off;
        let kicked_off_at = r.kicked_off_at;
        m.state = RESULT_SENT;
        r.kicked_off = false;
        r.goals_counted.clear();
        for (_, fresh) in &mut r.entries {
            *fresh = false;
        }
        let mut outcome = Outcome::default();
        if reason == MatchEndReason::GaveUp {
            let others: Vec<ConnId> = occupants.iter().copied().filter(|c| *c != conn).collect();
            outcome = outcome.with_broadcast(others, Message::OpponentGaveUp);
        }
        // A match whose sides were never reported names nobody to count it
        // for; its result is still sent, and nothing is recorded. Nor is one
        // that ended abnormally before kickoff (a failed load or sync), which
        // was never played.
        let mut lines = Vec::new();
        let never_played = reason == MatchEndReason::Abnormal && !kicked_off;
        if never_played {
            outcome
                .events
                .extend(self.ended_early(room, home, away, false));
        }
        // A co-op match against the COM is recorded with the COM as its away
        // side, which no report names. So is a session's side that no member
        // is on: the host's member env names a leader only for a side with a
        // player on it, and the client fills the other with the COM
        // (OBSERVED live, 2026-10-02: a multi-player free match with both
        // members at home, `envlist` all `HOME`, played against the COM).
        let com_plays = |side: Side| {
            session_sides
                .as_ref()
                .is_some_and(|s| !s.is_empty() && s.iter().all(|(_, on)| *on != side))
        };
        let com = Some(crate::records::COM);
        let recorded_home = if home.is_none() && com_plays(Side::Home) {
            com
        } else {
            home
        };
        let recorded_away = match &coop_match {
            Some(c) if c.vs_com => away.or(com),
            _ if away.is_none() && com_plays(Side::Away) => com,
            _ => away,
        };
        let coop_left = coop_match.as_ref().map(|c| c.left.clone());
        if coop_match.is_some() {
            self.coop_match_recorded(lobby, room);
        }
        let mut recorded = None;
        if let (Some(h), Some(a), false) = (recorded_home, recorded_away, never_played) {
            let match_id = MatchId(self.next_match_id);
            self.next_match_id += 1;
            recorded = Some(match_id);
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                r.recorded = Some(match_id);
            }
            // A room a quick-match pairing seated a player in is Ranking
            // Match; one entered from the Friendly Match lobby is not
            // (observed, the lobby's own in-room help text - see
            // `pes_world::records`'s module doc). `paired` already
            // distinguishes them for the entry checks above.
            //
            // Every key-value title whose client has been read says the same
            // in its own help: "In the Friendly Match Lobby match rooms, you
            // can play Friendly Matches that will have no effect on your
            // overall rankings" (observed: PES 2013's in-room help, PES 2017's
            // and PES 2021's language archives, `dt20_*`).
            let unranked_mode = self
                .lobby(lobby)
                .and_then(|l| l.room(room))
                .and_then(|r| r.quick_match)
                .is_some_and(|c| c.unranked);
            let ranked = paired && !unranked_mode;
            let mut record = self.match_record(
                match_id,
                at,
                &played,
                (h, a),
                winner,
                reason,
                abandoned_by,
                ranked,
            );
            record.started_at = kicked_off_at;
            if let Some(c) = coop_match {
                record.extras = c
                    .sides
                    .iter()
                    .filter(|(p, _)| *p != h && *p != a)
                    .copied()
                    .collect();
                record.coop = Some(crate::records::CoopMatch {
                    vs_com: c.vs_com,
                    left: c.left,
                });
            }
            let (events, concluded) = self.conclude(room, record);
            outcome.events.extend(events);
            outcome.events.extend(self.count_group_match(lobby));
            lines = concluded;
            // Everyone else who left before the end is charged too; the
            // players still in it at the end are not. A co-op match counts
            // its leavers in its own record.
            let others: Vec<ProfileId> = played
                .walked_out
                .iter()
                .copied()
                .filter(|p| Some(*p) != abandoned_by)
                .filter(|p| coop_left.as_ref().is_none_or(|l| !l.contains(p)))
                .collect();
            for by in &others {
                self.records.abandoned(*by);
                outcome.events.push(Event::MatchAbandoned {
                    match_id,
                    room,
                    by: *by,
                });
            }
            self.refresh_stats(&others);
        }
        // A match whose last reported period was the shoot-out was decided
        // on penalties.
        let pk = played.current_period() == Period::Penalties;
        let goals = (played.home_goals.0, played.away_goals.0);
        let mut compe = self.competition_result(lobby, room, winner, pk, goals);
        if !never_played {
            let mode = self
                .lobby(lobby)
                .and_then(|l| l.room(room))
                .and_then(|r| r.quick_match)
                .map(|c| c.mode);
            compe = compe.merged(self.qualifying_result(mode, (home, away), winner, score));
        }
        let session =
            self.started_session_key(lobby, room)
                .map(|key| crate::session_room::SessionMatch {
                    key,
                    recorded,
                    sides: session_sides.clone().unwrap_or_default(),
                    opponent: self.rival_session_key(lobby, room),
                });
        let result = Message::MatchResult {
            room,
            winner,
            reason,
            score,
            home,
            away,
            lines,
            session,
        };
        let still_in_game: Vec<ProfileId> = self
            .room_occupants(lobby, room)
            .into_iter()
            .filter(|c| {
                self.sessions
                    .get(c)
                    .is_some_and(|s| s.participation == Participation::Playing)
            })
            .filter_map(|c| self.profile_of(c).map(|p| p.id))
            .collect();
        let mut phase_changed = false;
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.result_sent = Some(result.clone());
            // A lobby room that went to setting up for this match waits again
            // once it has its result: the room screen works only while its
            // room is waiting (inferred, read from the PES 2017 client at
            // 0x34a5e5f).
            //
            // A match its owner started from the room waits again only once
            // its players are back from their post-match screens (see
            // `returned_to_room`). Told the room waits at the result, PES
            // 2017's owner, still counted as entered, starts the room's next
            // countdown at Time Up (`MOMROOM_START_COUNTDOWN`, READ: the room
            // task 0x34beaad runs while its room is waiting and starts it when
            // the owner's own entry flag is set), and a member still on its
            // post-match screens 30 s after that countdown ends is told "Your
            // connection attempt timed out" (READ: 0x34bebaf, error
            // 0x2c0018). In between it is shown as waiting for results; see
            // `pes_era_keyvalue::pes2021_rooms`.
            if r.match_state.phase == MatchPhase::TeamSelect && r.quick_match.is_none() {
                if r.room_match && !still_in_game.is_empty() {
                    r.match_state.returning = still_in_game;
                } else {
                    r.match_state.phase = MatchPhase::Idle;
                    r.room_match = false;
                }
                phase_changed = true;
            }
        }
        let mut outcome = outcome.with_broadcast(occupants, result).merged(compe);
        if phase_changed {
            outcome = outcome.merged(self.room_phase_shown(lobby, room));
        }
        outcome
    }

    fn room_password(&self, lobby: LobbyId, room: RoomId) -> Option<String> {
        self.lobby(lobby)?.room(room)?.password.clone()
    }

    /// A lobby room going from waiting to setting up. The owner only, with
    /// somebody to play; a paired room has no such step.
    fn on_begin_room_match(&mut self, conn: ConnId) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::StartMatch, Reject::NotInRoom);
        };
        if self.room_owner(lobby, room) != Some(conn) {
            return Outcome::reject(conn, Operation::StartMatch, Reject::NotRoomOwner);
        }
        let phantoms = self.phantom_room_seats;
        let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) else {
            return Outcome::default();
        };
        if r.occupants.len() + phantoms < 2
            || r.quick_match.is_some()
            || r.match_state.phase != MatchPhase::Idle
        {
            return Outcome::reject(conn, Operation::StartMatch, Reject::WrongPhase);
        }
        r.match_state.phase = MatchPhase::TeamSelect;
        r.match_state.returning.clear();
        r.room_match = true;
        r.waits_at = None;
        self.room_phase_shown(lobby, room)
    }

    /// A player of a room match back from its post-match screens: one that
    /// has left the game (`MatchReport::LeftGame`) and then asks who has
    /// entered (`CMD_GET_ENTRY_GAME`, the next step of PES 2017's post-game
    /// flow, READ at 0x3790afb). When the last one is, the room waits again
    /// [`RETURN_SETTLE_SECS`] later, on a tick ([`World::settle_returns`]).
    ///
    /// Not at once, and not on leaving the game: PES 2017's owner starts the
    /// room's next countdown as soon as it handles the room waiting while its
    /// own entry flag is still set, and only the answer to its own
    /// `CMD_GET_ENTRY_GAME` clears that flag (READ, 0x351ecdc). A traced owner
    /// handled `StateChanged` `WAITING` before that answer, and before the
    /// entry lists pushed ahead of it, though the server had sent the answer
    /// first (OBSERVED): the client dispatches pushes and replies on paths of
    /// its own, so the order on the wire does not hold.
    fn returned_to_room(&mut self, conn: ConnId, lobby: LobbyId, room: RoomId) -> Outcome {
        if self
            .sessions
            .get(&conn)
            .is_some_and(|s| s.participation == Participation::Playing)
        {
            return Outcome::default();
        }
        let Some(profile) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::default();
        };
        let now = self.now;
        let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) else {
            return Outcome::default();
        };
        let m = &mut r.match_state;
        if m.phase != MatchPhase::TeamSelect || !m.returning.contains(&profile) {
            return Outcome::default();
        }
        // The last one stays named until the room waits, so that it is shown
        // waiting for results until then.
        if m.returning.len() > 1 {
            m.returning.retain(|p| *p != profile);
        } else {
            r.waits_at.get_or_insert(now + RETURN_SETTLE_SECS);
        }
        Outcome::default()
    }

    /// Room matches whose players are all back and whose wait has passed:
    /// the room waits again, and its members and lobby are told.
    fn settle_returns(&mut self) -> Outcome {
        let now = self.now;
        let due: Vec<(LobbyId, RoomId)> = self
            .lobbies
            .iter()
            .flat_map(|l| {
                let lobby = l.config.id;
                l.rooms
                    .iter()
                    .filter(|r| r.waits_at.is_some_and(|at| at <= now))
                    .map(move |r| (lobby, r.id))
            })
            .collect();
        let mut outcome = Outcome::default();
        for (lobby, room) in due {
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                r.waits_at = None;
                r.room_match = false;
                r.match_state.returning.clear();
                if r.match_state.phase == MatchPhase::TeamSelect {
                    r.match_state.phase = MatchPhase::Idle;
                }
            }
            outcome = outcome.merged(self.room_phase_shown(lobby, room));
        }
        outcome
    }

    /// The room's record, to its lobby and its own members, after its phase
    /// changed.
    fn room_phase_shown(&self, lobby: LobbyId, room: RoomId) -> Outcome {
        let Some(detail) = self.room_detail(lobby, room) else {
            return Outcome::default();
        };
        let mut everyone = self
            .lobby(lobby)
            .map(|l| l.occupants.clone())
            .unwrap_or_default();
        for c in self.room_occupants(lobby, room) {
            if !everyone.contains(&c) {
                everyone.push(c);
            }
        }
        Outcome::default().with_broadcast(everyone, Message::RoomUpdated(detail))
    }

    /// The last result of the room `conn` is in, sent again to it alone. A
    /// PES 2017 or 2021 client that has not had its result 30 s after full
    /// time asks with `CMD_REQ_GAMEADDPOINT`, and waits 50 s in all
    /// (inferred, read from the PES 2017 client at `0x379ebe8`).
    fn on_resend_match_result(&mut self, conn: ConnId) -> Outcome {
        let result = self
            .room_of(conn)
            .and_then(|(l, r)| self.lobby(l)?.room(r)?.result_sent.clone());
        match result {
            Some(result) => Outcome::send(conn, result),
            None => Outcome::default(),
        }
    }

    fn on_send_notice(
        &mut self,
        conn: ConnId,
        to: Vec<ProfileId>,
        data: String,
        channel: NoticeChannel,
    ) -> Outcome {
        // A paired quick match searcher has no room yet: PES 2013 exchanges
        // notices between the member notice and the accept (observed), while
        // both players only hold reservations. The reservation's room counts.
        let quick_match = self
            .sessions
            .get(&conn)
            .and_then(|s| Some((s.lobby?, s.quick_match?)));
        let Some((lobby, room)) = self.room_of(conn).or(quick_match) else {
            return self
                .session_notice(conn, &to, &data, channel)
                .unwrap_or_else(|| {
                    Outcome::reject(conn, Operation::SendNotice, Reject::NotInRoom)
                });
        };
        let Some(from) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::SendNotice, Reject::NoProfileSelected);
        };
        let reserved = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| r.reserved.clone())
            .unwrap_or_default();
        let mut recipients: Vec<ConnId> = Vec::new();
        for c in self.room_occupants(lobby, room).into_iter().chain(reserved) {
            if (c != conn || channel == NoticeChannel::Decided)
                && !recipients.contains(&c)
                && self.profile_of(c).is_some_and(|p| to.contains(&p.id))
            {
                recipients.push(c);
            }
        }
        Outcome::default().with_broadcast(
            recipients,
            Message::NoticeReceived {
                from,
                data,
                channel,
            },
        )
    }

    /// The players on `conn`'s side of its room's match. Empty when it has no
    /// side, so its team line reaches only itself.
    fn teammates(&self, conn: ConnId) -> Vec<ProfileId> {
        let (Some((lobby, room)), Some(me)) =
            (self.room_of(conn), self.profile_of(conn).map(|p| p.id))
        else {
            return Vec::new();
        };
        let Some(state) = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| &r.match_state)
        else {
            return Vec::new();
        };
        let Some(side) = state.side_of(me) else {
            return Vec::new();
        };
        self.room_occupants(lobby, room)
            .into_iter()
            .filter_map(|c| self.profile_of(c).map(|p| p.id))
            .filter(|p| state.side_of(*p) == Some(side))
            .collect()
    }

    /// A line to the online members of the sender's group, wherever they are,
    /// (inferred). Without a group it reaches
    /// only the sender.
    fn on_group_chat(&mut self, conn: ConnId, text: String, echo: [u8; 6]) -> Outcome {
        let text = self.filter_line(conn, text);
        if self.is_muted(conn) {
            return Outcome::reject(conn, Operation::Chat, Reject::Muted);
        }
        if text.len() > MAX_CHAT_LEN {
            return Outcome::reject(conn, Operation::Chat, Reject::NameTooLong);
        }
        let (Some(profile), Some(account)) = (
            self.profile_of(conn).cloned(),
            self.sessions
                .get(&conn)
                .and_then(|s| s.account.as_ref().map(|a| a.id)),
        ) else {
            return Outcome::reject(conn, Operation::Chat, Reject::NoProfileSelected);
        };
        let members: Vec<UserId> = self
            .groups
            .group_of(account)
            .map(|g| self.groups.members(g).into_iter().map(|(u, _)| u).collect())
            .unwrap_or_default();
        let title = self.sessions.get(&conn).map(|s| s.title);
        let mut recipients: Vec<ConnId> = self
            .sessions
            .iter()
            .filter(|(c, s)| {
                **c != conn
                    && s.lobby.is_some()
                    && Some(s.title) == title
                    && s.account.as_ref().is_some_and(|a| members.contains(&a.id))
            })
            .map(|(c, _)| *c)
            .collect();
        recipients.push(conn);
        let msg = ChatMessage {
            from: profile.id,
            from_name: profile.name.clone(),
            text: text.clone(),
            echo: Some(echo),
        };
        let mut outcome = Outcome::default().with_broadcast(recipients, Message::ChatPosted(msg));
        // Logged under the group's own id, not the sender's lobby (there is
        // no lobby-wide audience here to name it by); a sender who belongs to
        // no group is not logged, since there is nothing to scope it to and
        // the line reached nobody but themself.
        let group = self.groups.group_of(account);
        let lobby = self.sessions.get(&conn).and_then(|s| s.lobby);
        if let (Some(group), Some(lobby)) = (group, lobby) {
            if let Some(log) = self.log_chat(
                conn,
                crate::command::ChatScope::Group { group },
                lobby,
                &text,
            ) {
                outcome = outcome.with_event(log);
            }
        }
        outcome
    }

    fn on_private_chat(
        &mut self,
        conn: ConnId,
        to: ProfileId,
        text: String,
        echo: Option<[u8; 6]>,
    ) -> Outcome {
        if text.trim().is_empty()
            && !self.relay_empty_chat
            && self.sessions.get(&conn).is_some_and(|s| s.lobby.is_some())
        {
            return Outcome::default();
        }
        // A private line with no target that starts `/<name> ` goes to the
        // player of that name in the lobby, the rest of the line as its text
        // (inferred).
        if to.get() == 0 {
            if let Some((name, rest)) = text.strip_prefix('/').and_then(|t| t.split_once(' ')) {
                let lobby = self.sessions.get(&conn).and_then(|s| s.lobby);
                let key = name_key(name);
                let found = lobby.and_then(|l| {
                    self.lobby(l)?.occupants.iter().find_map(|c| {
                        self.profile_of(*c)
                            .filter(|p| name_key(p.name.as_str()) == key)
                            .map(|p| p.id)
                    })
                });
                if let (Some(target), false) = (found, rest.trim().is_empty()) {
                    return self.on_private_chat(conn, target, rest.to_string(), echo);
                }
            }
        }
        let text = self.filter_line(conn, text);
        let Some(lobby) = self.sessions.get(&conn).and_then(|s| s.lobby) else {
            return Outcome::reject(conn, Operation::Chat, Reject::NotInLobby);
        };
        if self.is_muted(conn) {
            return Outcome::reject(conn, Operation::Chat, Reject::Muted);
        }
        if text.len() > MAX_CHAT_LEN {
            return Outcome::reject(conn, Operation::Chat, Reject::NameTooLong);
        }
        let Some(profile) = self.profile_of(conn).cloned() else {
            return Outcome::reject(conn, Operation::Chat, Reject::NoProfileSelected);
        };
        // Looked up among the lobby's occupants only: a line addressed to
        // somebody elsewhere is dropped (inferred), rather than
        // following them into another lobby or title.
        let Some(target) = self.lobby(lobby).and_then(|l| {
            l.occupants
                .iter()
                .copied()
                .find(|c| self.profile_of(*c).map(|p| p.id) == Some(to))
        }) else {
            return Outcome::reject(conn, Operation::Chat, Reject::PlayerNotHere);
        };
        let mut recipients = vec![target];
        if target != conn {
            recipients.push(conn);
        }
        let msg = ChatMessage {
            from: profile.id,
            from_name: profile.name.clone(),
            text: text.clone(),
            echo,
        };
        self.remember_line(lobby, msg.clone(), Some((profile.id, to)));
        let mut outcome = Outcome::default().with_broadcast(recipients, Message::ChatPosted(msg));
        if let Some(log) = self.log_chat(
            conn,
            crate::command::ChatScope::Private { to },
            lobby,
            &text,
        ) {
            outcome = outcome.with_event(log);
        }
        outcome
    }

    /// Whether `conn` is logged in to an account holding the admin panel.
    fn is_admin_conn(&self, conn: ConnId) -> bool {
        self.account_of(conn)
            .is_some_and(|a| self.admins.contains(&a))
    }

    /// The online connection playing a profile of this name (case ignored).
    fn conn_named(&self, name: &str) -> Option<ConnId> {
        let key = name_key(name);
        let mut found: Vec<ConnId> = self
            .sessions
            .iter()
            .filter(|(_, s)| {
                s.active_profile()
                    .is_some_and(|p| name_key(p.name.as_str()) == key)
            })
            .map(|(c, _)| *c)
            .collect();
        found.sort();
        found.first().copied()
    }

    /// A line from SYSTEM to one connection on the private scope.
    fn system_line(conn: ConnId, text: String) -> Outcome {
        Outcome::send(
            conn,
            Message::ChatPosted(ChatMessage {
                from: ProfileId(0),
                from_name: Name::new("SYSTEM"),
                text,
                echo: Some([0, 2, 0, 0, 0, 0]),
            }),
        )
    }

    /// An admin's `#` line in lobby or room chat, never relayed (inferred):
    /// `#kick <profile>` (not another admin), `#supersay <text>` to every
    /// connection on the private and the lobby scope, `#getusername
    /// <profile>` and `#getipaddress <profile>` answered to the sender only,
    /// `#shutdown HH:MM`. Anything else starting with `#` is ordinary chat.
    fn admin_chat_command(&mut self, conn: ConnId, line: &str) -> Outcome {
        let (verb, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match verb.to_ascii_lowercase().as_str() {
            "#kick" => {
                let Some(target) = self.conn_named(rest) else {
                    return Self::system_line(conn, format!("{rest} is not online"));
                };
                if self.is_admin_conn(target) {
                    return Self::system_line(conn, format!("{rest} is an admin"));
                }
                let account = self.account_of(target);
                let mut conns: Vec<ConnId> = match account {
                    Some(a) => self.conns_for_account(a),
                    None => vec![target],
                };
                conns.sort();
                let mut outcome = Outcome::default();
                for c in conns {
                    outcome = outcome.with_disconnect(c);
                }
                outcome
            }
            "#supersay" if !rest.is_empty() => {
                let Some(me) = self.profile_of(conn).cloned() else {
                    return Outcome::default();
                };
                let everyone: Vec<ConnId> = self
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.active.is_some())
                    .map(|(c, _)| *c)
                    .collect();
                let mut outcome = Outcome::default();
                for scope in [[0u8, 2], [0, 1]] {
                    let msg = ChatMessage {
                        from: me.id,
                        from_name: me.name.clone(),
                        text: rest.to_string(),
                        echo: Some([scope[0], scope[1], 0, 0, 0, 0]),
                    };
                    outcome = outcome.with_broadcast(everyone.clone(), Message::ChatPosted(msg));
                }
                outcome
            }
            "#getusername" => {
                let text = match self
                    .conn_named(rest)
                    .and_then(|c| self.sessions.get(&c)?.account.clone())
                {
                    Some(a) => format!("{rest} is {}", a.display_name.as_str()),
                    None => format!("{rest} is not online"),
                };
                Self::system_line(conn, text)
            }
            "#getipaddress" => {
                let text = match self
                    .conn_named(rest)
                    .map(|c| self.sessions.get(&c).and_then(|s| s.peer))
                {
                    Some(Some(ip)) => format!("{rest} ip: {ip}"),
                    Some(None) => format!("{rest} ip: unknown"),
                    None => format!("{rest} is not online"),
                };
                Self::system_line(conn, text)
            }
            "#shutdown" => Outcome::default().with_event(Event::ShutdownRequested {
                at: rest.to_string(),
            }),
            _ => {
                // Not a command: ordinary lobby chat.
                self.on_chat(conn, line.to_string(), Some([0, 1, 0, 0, 0, 0]))
            }
        }
    }

    fn on_chat(&mut self, conn: ConnId, text: String, echo: Option<[u8; 6]>) -> Outcome {
        if text.trim().is_empty()
            && !self.relay_empty_chat
            && self.sessions.get(&conn).is_some_and(|s| s.lobby.is_some())
        {
            return Outcome::default();
        }
        if self.swallowed(&text) {
            return Outcome::default();
        }
        let text = self.filter_line(conn, text);
        let Some(lobby) = self.sessions.get(&conn).and_then(|s| s.lobby) else {
            return Outcome::reject(conn, Operation::Chat, Reject::NotInLobby);
        };
        if self.is_muted(conn) {
            return Outcome::reject(conn, Operation::Chat, Reject::Muted);
        }
        if text.len() > MAX_CHAT_LEN {
            return Outcome::reject(conn, Operation::Chat, Reject::NameTooLong);
        }
        let Some(profile) = self.profile_of(conn).cloned() else {
            return Outcome::reject(conn, Operation::Chat, Reject::NoProfileSelected);
        };

        let msg = ChatMessage {
            from: profile.id,
            from_name: profile.name.clone(),
            text: text.clone(),
            echo,
        };

        self.remember_line(lobby, msg.clone(), None);

        // Delivered to everyone including the sender, so the sender's view is the
        // server's view rather than an optimistic local echo.
        // A player the speaker has on its block list does not get the line.
        // The speaker's own copy always goes.
        let speaker = self.account_of(conn);
        let recipients: Vec<ConnId> = self
            .lobby(lobby)
            .map(|l| l.occupants.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|c| {
                *c == conn
                    || !speaker
                        .zip(self.account_of(*c))
                        .is_some_and(|(by, target)| self.social.has_blocked(by, target))
            })
            .collect();
        let mut outcome = Outcome::default()
            .with_broadcast(recipients, Message::ChatPosted(msg))
            .with_event(Event::ChatPosted {
                lobby,
                from: profile.id,
                text: text.clone(),
            });
        if let Some(log) = self.log_chat(conn, crate::command::ChatScope::Lobby, lobby, &text) {
            outcome = outcome.with_event(log);
        }
        outcome
    }

    /// Whether `conn`'s account is muted right now, under [`Command::AdminMuteAccount`].
    fn is_muted(&self, conn: ConnId) -> bool {
        let Some(account) = self.account_of(conn) else {
            return false;
        };
        self.muted
            .get(&account)
            .is_some_and(|until| *until > self.now)
    }

    /// Log one chat line for the moderation view, alongside whatever message
    /// carries it to its recipients. Takes the sender's connection rather than
    /// its resolved profile/title, since every chat path already has one and
    /// a caller with neither has nothing to log.
    fn log_chat(
        &self,
        conn: ConnId,
        scope: crate::command::ChatScope,
        lobby: LobbyId,
        text: &str,
    ) -> Option<Event> {
        let session = self.sessions.get(&conn)?;
        let profile = session.active_profile()?;
        Some(Event::ChatLogged {
            at: self.now,
            title: session.title.as_str().to_string(),
            scope,
            lobby,
            from: profile.id,
            from_name: profile.name.as_str().to_string(),
            text: text.to_string(),
        })
    }

    /// Empty a room the way its owner leaving it would: every occupant is
    /// sent back to the lobby by the same path [`Command::LeaveRoom`] uses,
    /// one at a time so a match in progress is abandoned under the room's own
    /// rule rather than a bespoke one. Used by an admin closing a room.
    fn on_admin_close_room(&mut self, lobby: LobbyId, room: RoomId) -> Outcome {
        let mut outcome = Outcome::default();
        while let Some(&conn) = self.room_occupants(lobby, room).first() {
            // A fixed-binary client has no message that takes it out of a
            // room it did not ask to leave: sent the leave reply it gets for
            // its own leave, a PES6 client stays on the room screen while the
            // server has it back in the lobby (observed, two PES6 clients).
            // So its occupants are disconnected, which the client handles as
            // a lost connection and reconnects from.
            let fixed = self.keeps_player_records(conn);
            let next = self.remove_from_room(conn);
            outcome = outcome.merged(next);
            if fixed {
                outcome
                    .effects
                    .push(crate::command::Effect::Disconnect { conn });
            }
            // `remove_from_room` always takes the connection it is given out
            // of the room; this guards only against a future change to it
            // leaving this loop, rather than an observed failure mode.
            if self.room_occupants(lobby, room).contains(&conn) {
                break;
            }
        }
        outcome
    }

    /// End a match in progress with no result recorded and nobody charged: an
    /// admin's "no contest", distinct from a player leaving mid-match, which
    /// counts against them (see `remove_from_room`). Mirrors the reset
    /// `on_lag_out` applies before a match starts, applied here regardless of
    /// phase.
    fn on_admin_end_match(&mut self, lobby: LobbyId, room: RoomId) -> Outcome {
        let in_progress = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .is_some_and(|r| {
                matches!(
                    r.match_state.phase,
                    MatchPhase::TeamSelect | MatchPhase::Playing
                )
            });
        if !in_progress {
            return Outcome::default();
        }
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.match_state = MatchState::default();
            r.match_id = None;
            r.ready.clear();
        }
        self.match_update(lobby, room)
            .merged(self.participation_update(lobby, room))
    }

    fn on_disconnected(&mut self, conn: ConnId) -> Outcome {
        let Some(session) = self.sessions.get(&conn) else {
            return Outcome::default();
        };
        let lobby = session.lobby;
        let profile = session.active_profile().map(|p| p.id);
        let logout = session
            .account
            .as_ref()
            .zip(session.peer)
            .map(|(account, ip)| Event::LogoutRecorded {
                account: account.id,
                address: ip.to_string(),
                title: session.title.as_str().to_string(),
                at: self.now,
            });

        // A challenger the owner is still answering, or a player in a match
        // under way: the owner, or the players left, are told it dropped.
        let mut told = self.drop_member_challenges(conn);
        if let Some((lobby, room)) = self.room_of(conn) {
            let r = self.lobby(lobby).and_then(|l| l.room(room));
            if r.is_some_and(|r| r.challenger == Some(conn)) {
                if let Some(owner) = self.room_owner(lobby, room).filter(|o| *o != conn) {
                    told = told.with_send(owner, Message::ChallengerDropped);
                }
            } else if r.is_some_and(|r| r.match_state.phase == MatchPhase::Playing)
                && self.in_fixed_match(conn, lobby, room)
            {
                let others: Vec<ConnId> = self
                    .room_occupants(lobby, room)
                    .into_iter()
                    .filter(|c| *c != conn && self.in_fixed_match(*c, lobby, room))
                    .collect();
                told = told.with_broadcast(others, Message::MatchAbandonedByDrop);
            }
        }
        // A player who left a running match and then drops before the other
        // settled it walked out of it.
        let dropped_leaver: Vec<(LobbyId, RoomId)> = self
            .lobbies
            .iter()
            .flat_map(|l| l.rooms.iter().map(move |r| (l.config.id, r)))
            .filter(|(_, r)| r.pending_exit.is_some_and(|p| p.conn == conn))
            .map(|(l, r)| (l, r.id))
            .collect();
        let mut leaver_events = Vec::new();
        for (lobby, room) in dropped_leaver {
            leaver_events.extend(
                self.settle_pending_exit(lobby, room, true)
                    .unwrap_or_default(),
            );
        }
        // A competitor who goes withdraws, losing the tie in hand, before the
        // room it is played in forgets them.
        let setup_drop = self.dropped_after_team_picks(conn);
        let mut outcome = told
            .merged(self.withdraw_from_competition(conn))
            .merged(self.remove_from_room(conn));
        outcome.events.extend(setup_drop);
        outcome.events.extend(leaver_events);
        // Before the session goes: the reservation is keyed on it, and a
        // reservation that outlives its connection holds a seat nobody is in.
        let released = self.release_quick_match(conn);
        outcome.effects.extend(released.effects);
        outcome.events.extend(released.events);
        let coop = self.coop_disconnected(conn);
        outcome.effects.extend(coop.effects);
        outcome.events.extend(coop.events);
        outcome = outcome.merged(self.leave_session_room(conn));

        // A friend request is live interface on both screens. If this was the
        // last connection for the account, drop every request it is either end
        // of and close the other player's invitation window, or they are left
        // looking at an offer that can no longer be accepted.
        let account = self
            .sessions
            .get(&conn)
            .and_then(|s| s.account.as_ref())
            .map(|a| a.id);
        if let Some(account) = account {
            if self.conns_for_account(account).len() == 1 {
                for (from, to) in self.social.forget_requests(account) {
                    // The player the offer was made to sees it withdrawn; the
                    // one who made it sees it fail.
                    let (other, reason) = if from == account {
                        (to, FriendFailure::Withdrawn)
                    } else {
                        (from, FriendFailure::Declined)
                    };
                    for c in self.conns_for_account(other) {
                        outcome = outcome.with_send(c, Message::FriendRequestFailed { reason });
                    }
                }
                // Group invitations and offers of leadership go the same way,
                // and for the same reason. An application does not: it is stored
                // state the leader answers later.
                for other in self.groups.forget_requests(account) {
                    for c in self.conns_for_account(other) {
                        outcome = outcome.with_send(
                            c,
                            Message::GroupInviteResolved {
                                outcome: GroupInviteOutcome::Declined,
                            },
                        );
                    }
                }
            }
        }

        if let Some(lobby) = lobby {
            if let Some(l) = self.lobby_mut(lobby) {
                l.occupants.retain(|c| *c != conn);
            }
            self.drop_group_lobby_if_unused(lobby);
            if let Some(profile) = profile {
                let others = self.others_in_lobby(lobby, conn);
                outcome = outcome.with_broadcast(others, Message::LobbyOccupantLeft { profile });
            }
        }

        self.sessions.remove(&conn);
        // Offline only when no other connection is playing the profile: a
        // player who reconnected before this teardown arrived is online on
        // the newer session.
        if let Some(profile) = profile.filter(|p| {
            !self
                .sessions
                .values()
                .any(|s| s.active_profile().map(|a| a.id) == Some(*p))
        }) {
            outcome = outcome.with_event(Event::PlayerOffline { profile });
        }
        if let Some(logout) = logout {
            outcome = outcome.with_event(logout);
        }
        outcome
    }

    /// A PES5-family player who drops once both teams are picked (`0x4366`)
    /// and before the match starts counts a disconnect: the match is set up
    /// from the team pick on, not from the start (chosen, so a player cannot
    /// leave a pick they dislike for free). The kickoff path charges a drop
    /// after the start.
    fn dropped_after_team_picks(&mut self, conn: ConnId) -> Vec<Event> {
        let Some(by) = self.profile_of(conn).map(|p| p.id) else {
            return Vec::new();
        };
        let steps = self
            .sessions
            .get(&conn)
            .is_none_or(|s| s.title.spec().steps_match_setup);
        if steps || !self.keeps_player_records(conn) {
            return Vec::new();
        }
        let Some((lobby, room)) = self.room_of(conn) else {
            return Vec::new();
        };
        if self
            .lobby(lobby)
            .is_some_and(|l| l.config.type_code == crate::model::LOBBY_TYPE_NO_STATS)
        {
            return Vec::new();
        }
        let picked = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .is_some_and(|r| {
                let m = &r.match_state;
                !matches!(
                    m.phase,
                    MatchPhase::Playing | MatchPhase::Finished | MatchPhase::SeriesEnding
                ) && m.home_team.is_some()
                    && m.away_team.is_some()
                    && (m.home == Some(by) || m.away == Some(by))
            });
        if !picked {
            return Vec::new();
        }
        let match_id = MatchId(self.next_match_id);
        self.next_match_id += 1;
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.match_state = MatchState::default();
            r.ready.clear();
        }
        self.records.abandoned(by);
        self.refresh_stats(&[by]);
        let mut events = vec![Event::MatchAbandoned { match_id, room, by }];
        events.extend(self.ended_early(room, Some(by), None, false));
        events
    }

    fn is_pes5_family(&self, by: ProfileId) -> bool {
        self.sessions.values().any(|s| {
            s.active == Some(by) && matches!(s.title, Title::Pes5 | Title::We9 | Title::We9Le)
        })
    }

    /// Whether `by`, leaving a match in progress, is a PES5-family player
    /// whose room's match has run at least [`RoomRules::full_time_secs_per_minute`]
    /// per game minute since kickoff. Those clients send no exit report at
    /// the result screen, so when the other player's behaviour does not
    /// settle it, a full-time exit and an early one differ only by the time
    /// elapsed (inferred). PES6 reports its end with `0x4370` and is not
    /// affected.
    fn left_after_full_time(&self, lobby: LobbyId, room: RoomId, by: ProfileId) -> bool {
        let per_minute = i64::from(self.room_rules.full_time_secs_per_minute);
        if per_minute == 0 || !self.is_pes5_family(by) {
            return false;
        }
        let Some(r) = self.lobby(lobby).and_then(|l| l.room(room)) else {
            return false;
        };
        if r.kicked_off_at <= 0 {
            return false;
        }
        self.now - r.kicked_off_at >= i64::from(r.match_minutes) * per_minute
    }

    /// A player leaves a match in progress: the match ends under the
    /// disconnect policy and counts against the leaver. `None` when the room
    /// has no match under way, so there is nothing to charge. The events are
    /// what storage is told.
    ///
    /// A PES5-family player leaving through `0x432a` does not end the match
    /// at once (see [`RoomRules::exit_grace_secs`]): the exit is held, and
    /// the other player's own exit, `0x4370` report or dropped connection,
    /// or the grace running out, settles it.
    pub(super) fn walk_out_of_match(
        &mut self,
        lobby: LobbyId,
        room: RoomId,
        by: ProfileId,
    ) -> Option<Vec<Event>> {
        {
            let r = self.lobby(lobby)?.room(room)?;
            if !matches!(
                (r.match_id, r.match_state.phase),
                (Some(_), MatchPhase::Playing)
            ) {
                return None;
            }
        }
        if let Some(conn) = self.leaving {
            let r = self.lobby(lobby)?.room(room)?;
            match r.pending_exit {
                Some(p) if p.profile != by => {
                    // Both players left without a failure report.
                    let finished = self.finish_match(lobby, room, None);
                    return Some(finished.map(|(events, _)| events).unwrap_or_default());
                }
                None => {
                    let m = &r.match_state;
                    let reported_abnormal = r.exits.iter().any(|(c, a)| *a && *c == conn);
                    let is_side = m.home == Some(by) || m.away == Some(by);
                    if self.room_rules.exit_grace_secs > 0
                        && self.is_pes5_family(by)
                        && is_side
                        && !reported_abnormal
                    {
                        let now = self.now;
                        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                            r.pending_exit = Some(PendingExit {
                                conn,
                                profile: by,
                                at: now,
                            });
                        }
                        return Some(Vec::new());
                    }
                }
                Some(_) => {}
            }
        }
        self.end_by_walkout(lobby, room, by, true)
    }

    /// Settle a held `0x432a` exit as the first leaver's walkout, or as played
    /// to full time when `use_clock` and the clock says so.
    fn settle_pending_exit(
        &mut self,
        lobby: LobbyId,
        room: RoomId,
        use_clock: bool,
    ) -> Option<Vec<Event>> {
        let p = self.lobby_mut(lobby)?.room_mut(room)?.pending_exit.take()?;
        self.end_by_walkout(lobby, room, p.profile, use_clock)
    }

    fn end_by_walkout(
        &mut self,
        lobby: LobbyId,
        room: RoomId,
        by: ProfileId,
        use_clock: bool,
    ) -> Option<Vec<Event>> {
        let match_id = {
            let r = self.lobby(lobby)?.room(room)?;
            match (r.match_id, r.match_state.phase) {
                (Some(id), MatchPhase::Playing) => id,
                _ => return None,
            }
        };
        if use_clock && self.left_after_full_time(lobby, room, by) {
            // The match ran its length: record it as played. The other
            // player's exit then finds no match in progress and charges
            // nothing.
            let finished = self.finish_match(lobby, room, None);
            return Some(match finished {
                Some((events, _)) => events,
                None => Vec::new(),
            });
        }
        let finish = match self.disconnect_policy {
            crate::model::DisconnectPolicy::Score => self.finish_match(lobby, room, Some(by)),
            crate::model::DisconnectPolicy::Arbitrated => {
                let m = self.lobby(lobby)?.room(room)?.match_state.clone();
                let charged = match m.side_of(by) {
                    Some(side) if m.extras.is_empty() => {
                        crate::model::walkout_charged(m.score(), m.clock, side)
                    }
                    _ => true,
                };
                if !charged {
                    // Not recorded, and nobody charged.
                    if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                        r.match_state.phase = MatchPhase::Finished;
                        r.match_id = None;
                    }
                    return Some(
                        self.ended_early(room, Some(by), None, true)
                            .into_iter()
                            .collect(),
                    );
                }
                self.finish_match(lobby, room, Some(by))
            }
            crate::model::DisconnectPolicy::Discard => {
                // Not recorded; the leaver's disconnect is still counted below.
                if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                    r.match_state.phase = MatchPhase::Finished;
                    r.match_id = None;
                }
                None
            }
            crate::model::DisconnectPolicy::Loss { player, opponent } => {
                if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                    let leaver_home = r.match_state.home == Some(by);
                    let (home, away) = if leaver_home {
                        (player, opponent)
                    } else {
                        (opponent, player)
                    };
                    r.match_state.home_goals = crate::model::PeriodGoals([home, 0, 0, 0, 0]);
                    r.match_state.away_goals = crate::model::PeriodGoals([away, 0, 0, 0, 0]);
                }
                self.finish_match(lobby, room, Some(by))
            }
        };
        Some(match finish {
            Some((events, _)) => events,
            // A match with no sides to record still counts against the leaver.
            None => {
                self.records.abandoned(by);
                self.refresh_stats(&[by]);
                let mut events = vec![Event::MatchAbandoned { match_id, room, by }];
                events.extend(self.ended_early(room, Some(by), None, true));
                events
            }
        })
    }

    /// Remove a connection from its room, if it is in one, and notify the rest.
    ///
    /// Shared by explicit leave, lobby exit and disconnect, so that a dropped client
    /// cannot leave a stale address record behind for peers to dial.
    fn remove_from_room(&mut self, conn: ConnId) -> Outcome {
        let session = self.sessions.get(&conn);
        let (Some(lobby), Some(room)) =
            (session.and_then(|s| s.lobby), session.and_then(|s| s.room))
        else {
            return Outcome::default();
        };
        let profile = self.profile_of(conn).map(|p| p.id);
        let leaver_name = self
            .profile_of(conn)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        self.stop_team_search(lobby, room);
        let walked_out = if self.keeps_player_records(conn) {
            Outcome::default()
        } else {
            self.key_value_walkout(lobby, room, conn)
                .merged(self.abandon_pending_check(lobby, room, conn))
        };

        // A player leaving mid-match ends it and counts against them. Doing this
        // before removing them keeps the result attributable. A lagged match
        // waiting for its codes is settled by them instead.
        let pin_check = profile.is_some_and(|by| self.lag_check_leave(lobby, room, by));
        let walkout = profile
            .filter(|_| !pin_check)
            .and_then(|by| self.walk_out_of_match(lobby, room, by));

        // Taken before the room can be swept away, so a closed room can still
        // be reported to the lobby, emptied.
        let last_seen = self.room_detail(lobby, room);
        let owner_before = self.room_owner(lobby, room);
        let now_empty = {
            let Some(l) = self.lobby_mut(lobby) else {
                return Outcome::default();
            };
            let Some(r) = l.room_mut(room) else {
                return Outcome::default();
            };
            r.ready.retain(|c| *c != conn);
            r.occupants.retain(|c| *c != conn);
            r.entries.retain(|(c, _)| *c != conn);
            // A challenge cannot outlive the connection that made it. Leaving it
            // here would let the room's owner accept a match against somebody
            // who has gone, and the acceptance would send addresses for a
            // connection that no longer exists.
            if r.challenger == Some(conn) {
                r.challenger = None;
            }
            // A quick match room is empty between being opened and being joined,
            // and sweeping it away then would delete the room the searcher is
            // about to be told to go to. A held seat keeps it alive; releasing the
            // last one closes it, in `release_quick_match`.
            let empty = r.occupants.is_empty() && r.reserved.is_empty();
            if empty {
                l.rooms.retain(|r| r.id != room);
            }
            empty
        };
        let was_playing = self
            .sessions
            .get(&conn)
            .is_some_and(|s| s.participation == Participation::Playing);
        if let Some(s) = self.sessions.get_mut(&conn) {
            s.room = None;
            s.watching = false;
            // Taking part belongs to a room. Carried over, a player who opted
            // in once arrived in the next room already counted as playing.
            s.participation = Participation::default();
        }
        // A setup that lost one of its players cannot finish, and results
        // nobody is left to read are over: the room goes back to idle
        // (inferred).
        let anyone_playing = self.room_occupants(lobby, room).iter().any(|c| {
            self.sessions
                .get(c)
                .is_some_and(|s| s.participation == Participation::Playing)
        });
        let mut setup_dropped = false;
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            let setting_up = r.match_state.phase == MatchPhase::TeamSelect && was_playing;
            setup_dropped = setting_up;
            let results_over = matches!(
                r.match_state.phase,
                MatchPhase::Finished | MatchPhase::SeriesEnding
            ) && !anyone_playing;
            if setting_up || results_over {
                r.match_state = MatchState::default();
                r.match_id = None;
                r.ready.clear();
                r.room_match = false;
            }
            // The last player still on the post-match screens leaving the
            // room ends the wait as their return would; the room's members
            // are shown it with the room's new occupancy below.
            if let Some(p) = profile.as_ref() {
                let m = &mut r.match_state;
                let before = m.returning.len();
                m.returning.retain(|q| q != p);
                if before > 0 && m.returning.is_empty() && m.phase == MatchPhase::TeamSelect {
                    m.phase = MatchPhase::Idle;
                    r.room_match = false;
                    r.waits_at = None;
                }
            }
        }

        // Where the lobby keeps a record per player, it hears the leaver is
        // back in the lobby before the leaver is answered (inferred,
        // docs/pes5-pes6-reference-facts.md, sections 5.9 and 7).
        let mut outcome = walked_out
            .merged(self.seating_update(conn, room, false))
            .with_send(conn, Message::RoomLeft { room });
        if let Some(events) = walkout {
            outcome.events.extend(events);
        }
        if now_empty {
            // The room is gone; the lobby (the leaver included) is told so as
            // an update with nobody in it, which a room list drops.
            if let Some(mut detail) = last_seen {
                detail.occupants.clear();
                let lobby_conns = self
                    .lobby(lobby)
                    .map(|l| l.occupants.clone())
                    .unwrap_or_default();
                outcome = outcome.with_broadcast(lobby_conns, Message::RoomUpdated(detail));
            }
            return outcome.with_event(Event::RoomClosed { room });
        }

        let remaining = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| r.occupants.clone())
            .unwrap_or_default();
        // Back in a lobby whose room others stay in, the leaver is owed the
        // lobby's chat history again (inferred).
        self.schedule_history(conn);
        if let Some(profile) = profile {
            let room_name = last_seen
                .as_ref()
                .map(|d| d.name.clone())
                .unwrap_or_default();
            outcome = outcome.with_broadcast(
                remaining.clone(),
                Message::RoomOccupantLeft {
                    profile,
                    name: leaver_name,
                    room_name,
                },
            );
        }
        // Everyone else in the lobby, the leaver included, sees the room's new
        // occupancy in their room list. Without it a PES 2013 player who left a
        // room was shown that room still full (observed). A fixed-binary lobby
        // shows it to the players still in the room as well: the room record is
        // how they learn who is left and who owns the room now, and it goes to
        // the whole lobby (inferred).
        let fixed = self.keeps_player_records(conn);
        if let Some(detail) = self.room_detail(lobby, room) {
            let watchers: Vec<ConnId> = self
                .lobby(lobby)
                .map(|l| l.occupants.clone())
                .unwrap_or_default()
                .into_iter()
                .filter(|c| fixed || !remaining.contains(c))
                .collect();
            if fixed {
                // Who is still taking part, since the leaver's slot is free.
                outcome = outcome.with_broadcast(
                    remaining.clone(),
                    Message::ParticipationChanged {
                        occupants: detail.occupants.clone(),
                    },
                );
            }
            outcome = outcome.with_broadcast(watchers, Message::RoomUpdated(detail));
        }
        // The players still on the setup screens are told the setup is over,
        // as a quick match's survivor is (READ, PES6 `0xa5883d`). Without it
        // the client waits at its team or kit screen for a player who has
        // gone.
        if fixed && setup_dropped {
            let stayers: Vec<ConnId> = remaining
                .iter()
                .copied()
                .filter(|c| {
                    self.sessions
                        .get(c)
                        .is_some_and(|s| s.participation == Participation::Playing)
                })
                .collect();
            if !stayers.is_empty() {
                outcome = outcome.with_broadcast(stayers, Message::RoomSetupAbandoned);
            }
        }
        // A key-value room whose owner left is told who owns it now: PES
        // 2013's client keeps a `CMD_WATCH_ROOMSTATE` handler for
        // `OwnerChanged` that stores the new owner's pid (inferred, read from
        // the client). Mid-match the same event raises the client's
        // lost-communication dialog, the outcome its peer watchdog reaches
        // anyway, and the match was concluded above. A PES6 room hears it on
        // `0x434c`, as an explicit hand-over does, beside the room record
        // above (inferred).
        let owner_after = self.room_owner(lobby, room);
        if owner_after != owner_before {
            if let Some(owner) = owner_after.and_then(|c| self.profile_of(c)).map(|p| p.id) {
                let password = self.room_password(lobby, room);
                outcome = outcome.with_broadcast(
                    remaining.clone(),
                    Message::RoomOwnerChanged {
                        room,
                        owner,
                        password,
                    },
                );
            }
        }
        // Survivors get a refreshed address set so nobody keeps dialling a peer that
        // has gone.
        let peers = self.peer_records(lobby, room);
        let relay = self.relay_host(lobby, room);
        outcome.with_broadcast(
            remaining,
            Message::PeerAddresses {
                room,
                peers,
                relay,
                arrived: None,
            },
        )
    }

    /// A key-value match its player walked out of, concluded as the client
    /// would have had it concluded.
    ///
    /// A room match is the client's from the moment its sides are reported
    /// (`CMD_SET_GAMEMEMBERENV`): from then on a PES 2013 client reports a
    /// lost opponent with `CMD_SET_FORFEITEDGAMEEND` (inferred, read from the
    /// client). A paired match counts from kickoff. A leaver is concluded here as that report from whoever is
    /// left on the other side, which does not depend on the survivor's client
    /// getting its report out; with nobody left, as the leaver giving up.
    /// Either way the leaver is charged, under the deployment's
    /// [`crate::model::DisconnectPolicy`] (chosen: what Konami's server
    /// charged is not in the client). A report arriving after this is
    /// ignored, as any report after a result is.
    fn key_value_walkout(&mut self, lobby: LobbyId, room: RoomId, conn: ConnId) -> Outcome {
        use crate::command::{MatchEndReason, MatchReport};
        let Some(leaver) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::default();
        };
        let Some(r) = self.lobby(lobby).and_then(|l| l.room(room)) else {
            return Outcome::default();
        };
        let m = &r.match_state;
        // A paired room's sides are set as soon as the pair is made, and a
        // PES 2021 client whose relay setup fails leaves that room and
        // searches again (observed): no match was played, so none is charged
        // before kickoff.
        let started = r.kicked_off || r.quick_match.is_none();
        // A match started by the fixed-binary flow is concluded by that flow's
        // own rule, below in `remove_from_room`.
        let fixed_flow = m.phase == MatchPhase::Playing;
        if fixed_flow || m.state == RESULT_SENT || m.home.is_none() || m.away.is_none() || !started
        {
            return Outcome::default();
        }
        let coop = self.coop_match(lobby, room).cloned();
        let Some(side) = team_side(m, coop.as_ref(), leaver) else {
            return Outcome::default();
        };
        // The members of a side who are still in the match: in the room, and
        // not already gone from it. A side's leader comes first.
        let still_in = |wanted: Side| -> Vec<ConnId> {
            let mut present: Vec<(bool, ConnId)> = r
                .occupants
                .iter()
                .copied()
                .filter(|c| *c != conn)
                .filter_map(|c| Some((c, self.profile_of(c)?.id)))
                .filter(|(_, p)| {
                    team_side(m, coop.as_ref(), *p) == Some(wanted)
                        && !m.walked_out.contains(p)
                        && coop.as_ref().is_none_or(|c| !c.left.contains(p))
                })
                .map(|(c, p)| (m.home != Some(p) && m.away != Some(p), c))
                .collect();
            present.sort();
            present.into_iter().map(|(_, c)| c).collect()
        };
        let teammates = still_in(side);
        let survivor = still_in(side.other()).first().copied();
        // Marked before anything is concluded, so the walkout is charged
        // whichever way the match ends.
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.match_state.walked_out.push(leaver);
        }
        self.coop_player_gone(lobby, room, leaver);
        // A teammate leaving does not end the match: only a whole team
        // leaving does.
        if !teammates.is_empty() {
            return Outcome::default();
        }
        let at = self.now;
        match self.disconnect_policy {
            crate::model::DisconnectPolicy::Discard => {
                // Recorded as a no contest, and every walkout in it is
                // charged when it is.
                return self.apply_match_report(
                    conn,
                    MatchReport::Ended {
                        reason: MatchEndReason::Abnormal,
                    },
                    at,
                );
            }
            crate::model::DisconnectPolicy::Loss {
                player,
                opponent: theirs,
            } => {
                if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                    let (home, away) = if side == crate::model::Side::Home {
                        (player, theirs)
                    } else {
                        (theirs, player)
                    };
                    r.match_state.home_goals = crate::model::PeriodGoals([home, 0, 0, 0, 0]);
                    r.match_state.away_goals = crate::model::PeriodGoals([away, 0, 0, 0, 0]);
                }
            }
            crate::model::DisconnectPolicy::Score | crate::model::DisconnectPolicy::Arbitrated => {}
        }
        match survivor {
            Some(c) => self.apply_match_report(
                c,
                MatchReport::Ended {
                    reason: MatchEndReason::Forfeited,
                },
                at,
            ),
            None => self.apply_match_report(conn, MatchReport::GaveUp, at),
        }
    }

    // --- Quick match ---------------------------------------------------------
    //
    // The flow, inferred:
    //
    //   client 0x6020 (3 criteria bytes)  ->  server 0x6021, search started
    //   ... waiting ...                       server 0x6022, somebody arrived
    //   client 0x6030, who?               ->  server 0x6031, four bytes
    //   client 0x6023, give up            ->  server 0x6024
    //
    // No pairing policy is known, which is why the pairing rule is a seam.
    // What 0x6031 carries has since been read from the client: a result word
    // then an opponent record, no room (see `quickmatch_ops`).

    /// Reserve a room to play in.
    ///
    /// Reserving rather than joining. The client is told the id by
    /// [`Command::GetQuickMatch`] and joins through the ordinary path, so nothing
    /// here duplicates the join rules or the address exchange.
    fn on_quick_match(&mut self, conn: ConnId, criteria: QuickMatchCriteria) -> Outcome {
        let criteria = match self.qualifying_criteria(conn, criteria) {
            Ok(criteria) => criteria,
            Err(refused) => return refused,
        };
        if !criteria.unranked && self.sessions.get(&conn).is_some_and(|s| s.ranked_barred) {
            return Outcome::reject(conn, Operation::QuickMatch, Reject::ChecksumMismatch);
        }
        // A title whose quick match starts from a menu rather than a lobby
        // (PES 2013's Ranking Match sends no lobby or block join first,
        // observed) is placed in the first lobby of its title with space,
        // because rooms, and so quick match rooms, live in lobbies.
        if self
            .sessions
            .get(&conn)
            .is_some_and(|s| s.lobby.is_none() && s.active_profile().is_some())
        {
            let title = self.sessions.get(&conn).map(|s| s.title);
            let free = self.lobbies.iter().find(|l| {
                Some(l.config.title) == title
                    && l.group.is_none()
                    && l.occupants.len() < l.config.capacity as usize
            });
            if let Some(id) = free.map(|l| l.config.id) {
                if let Some(l) = self.lobby_mut(id) {
                    l.occupants.push(conn);
                }
                if let Some(s) = self.sessions.get_mut(&conn) {
                    s.lobby = Some(id);
                }
            }
        }
        let Some(lobby) = self.sessions.get(&conn).and_then(|s| s.lobby) else {
            return Outcome::reject(conn, Operation::QuickMatch, Reject::NotInLobby);
        };
        // A search from a player still holding one means the old one is
        // over: a PES 2013 client ends its own search after 190 s and a PES
        // 2021 one after 300 s without telling the server (inferred, read
        // from both clients), then searches again. Likewise a player still
        // seated in a paired room whose match never happened, whose client
        // has moved on. Either is let go, and the new search proceeds.
        let mut released = self.release_quick_match(conn);
        let paired_seat = self
            .room_of(conn)
            .and_then(|(l, r)| self.lobby(l)?.room(r))
            .is_some_and(|r| r.quick_match.is_some());
        if paired_seat {
            released = released.merged(self.remove_from_room(conn));
            released.effects.retain(|e| !matches!(e, crate::command::Effect::Send { conn: c, message: Message::RoomLeft { .. } } if *c == conn));
        }
        if self.sessions.get(&conn).and_then(|s| s.room).is_some() {
            return released.merged(Outcome::reject(
                conn,
                Operation::QuickMatch,
                Reject::AlreadyInRoom,
            ));
        }
        let Some(profile) = self.profile_of(conn).cloned() else {
            return released.merged(Outcome::reject(
                conn,
                Operation::QuickMatch,
                Reject::NoProfileSelected,
            ));
        };

        if let Some(found) = self.find_quick_match(lobby, conn, &profile, criteria) {
            return released.merged(self.take_quick_match_seat(conn, lobby, found));
        }
        // PES 2010's client picks the least-populated block itself when it
        // logs in (OBSERVED: two clients landed in Lobby 1 and Lobby 2), so a
        // second searcher is in another lobby than the first. PES 2011's
        // client has the same quick match code (READ), and PES 2012's sends
        // the same `MSG_QUICK_*` messages (OBSERVED). Their quick match
        // is not per block, so a waiting room elsewhere in the same title is
        // taken, and the searcher moves to that lobby with it. Other
        // key-value titles keep their per-lobby search (CHOSEN).
        let cross_lobby = self.sessions.get(&conn).map(|s| s.title).filter(|t| {
            matches!(
                t,
                pes_proto::Title::Pes2010 | pes_proto::Title::Pes2011 | pes_proto::Title::Pes2012
            )
        });
        if let Some(title) = cross_lobby {
            let others: Vec<LobbyId> = self
                .lobbies
                .iter()
                .filter(|l| l.config.title == title && l.group.is_none() && l.config.id != lobby)
                .map(|l| l.config.id)
                .collect();
            for other in others {
                let Some(room) = self.find_quick_match(other, conn, &profile, criteria) else {
                    continue;
                };
                let left = self.others_in_lobby(lobby, conn);
                if let Some(l) = self.lobby_mut(lobby) {
                    l.occupants.retain(|c| *c != conn);
                }
                let arrived = self.others_in_lobby(other, conn);
                if let Some(l) = self.lobby_mut(other) {
                    l.occupants.push(conn);
                }
                if let Some(s) = self.sessions.get_mut(&conn) {
                    s.lobby = Some(other);
                }
                let moved = Outcome::default()
                    .with_broadcast(
                        left,
                        Message::LobbyOccupantLeft {
                            profile: profile.id,
                        },
                    )
                    .with_broadcast(
                        arrived,
                        Message::LobbyOccupantArrived {
                            profile: profile.clone(),
                        },
                    );
                return released
                    .merged(moved)
                    .merged(self.take_quick_match_seat(conn, other, room));
            }
        }
        released.merged(self.open_quick_match_room(conn, lobby, &profile, criteria))
    }

    /// The first room in this lobby whose waiting player will accept `candidate`.
    ///
    /// Every reservation holder is asked, not only the first, so one player
    /// waiting on a narrow criterion does not block the queue behind them.
    fn find_quick_match(
        &self,
        lobby: LobbyId,
        conn: ConnId,
        candidate: &Profile,
        criteria: QuickMatchCriteria,
    ) -> Option<RoomId> {
        let l = self.lobby(lobby)?;
        l.rooms
            .iter()
            .filter(|r| {
                let Some(room_criteria) = r.quick_match else {
                    return false;
                };
                if room_criteria.mode != criteria.mode {
                    return false;
                }
                if r.password.is_some() {
                    return false;
                }
                if r.paired || !r.occupants.is_empty() {
                    return false;
                }
                if r.reserved.len() >= room_criteria.seats() || r.reserved.contains(&conn) {
                    return false;
                }
                if r.occupants.len() + r.reserved.len() >= r.capacity as usize {
                    return false;
                }
                // Every holder has to accept. A room whose holder has since
                // disconnected has no holders left, and an unconditional yes there
                // would hand out a seat nobody is waiting in.
                !r.reserved.is_empty()
                    && r.reserved
                        .iter()
                        .all(|holder| match self.profile_of(*holder) {
                            Some(p) => {
                                !self.failed_recently(p.user, candidate.user)
                                    && !self.social.rejects_either(
                                        RejectList::Match,
                                        p.user,
                                        candidate.user,
                                    )
                                    && self.matchmaker.accepts(
                                        p,
                                        room_criteria,
                                        candidate,
                                        criteria,
                                    )
                                    && self.checksums_agree(conn, *holder)
                            }
                            None => false,
                        })
            })
            // Of the rooms that would take the candidate, one whose holders
            // report the same data digests first (clients with different game
            // data disconnect from each other, so this outranks the route),
            // then the best route; equal ones keep the order they searched in.
            // CHOSEN: a preference only, the refusal is `compare_checksums`.
            .min_by_key(|r| {
                let differing = r
                    .reserved
                    .iter()
                    .any(|holder| self.checksums_differ(conn, *holder));
                (differing, self.route_cost(conn, r))
            })
            .map(|r| r.id)
    }

    /// How hard it is for `candidate` to reach the holders of `room`: 0 when
    /// neither side's NAT report says its own client would refuse a peer, one
    /// more for each side that would. A player who has reported nothing
    /// counts as reachable, so a title that never reports addresses ranks
    /// every room equal.
    ///
    /// INFERRED from the one signal the server holds, the NAT type bit the
    /// PES 2013 client's own peer table enforces
    /// ([`crate::model::NtlAddresses::client_would_reject_peer`]). Nothing
    /// here knows regions or measured latency.
    fn route_cost(&self, candidate: ConnId, room: &Room) -> usize {
        let blocked = |c: &ConnId| {
            self.sessions
                .get(c)
                .and_then(|s| s.addresses.ntl.as_ref())
                .is_some_and(crate::model::NtlAddresses::client_would_reject_peer)
        };
        usize::from(blocked(&candidate)) + room.reserved.iter().filter(|c| blocked(c)).count()
    }

    /// Join the reservation list of an existing quick match room.
    fn take_quick_match_seat(&mut self, conn: ConnId, lobby: LobbyId, room: RoomId) -> Outcome {
        let others: Vec<ConnId> = {
            let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) else {
                return Outcome::reject(conn, Operation::QuickMatch, Reject::NoSuchRoom);
            };
            let others = r.reserved.clone();
            r.reserved.push(conn);
            // A search for more than two is paired only once every seat is
            // held; until then each holder is told it is still searching.
            r.paired = r.reserved.len() >= quick_match_seats(r);
            others
        };
        self.sessions
            .get_mut(&conn)
            .expect("session exists")
            .quick_match = Some(room);
        if !self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .is_some_and(|r| r.paired)
        {
            return Outcome::send(conn, Message::QuickMatchSearching);
        }

        let everyone: Vec<ConnId> = others
            .iter()
            .copied()
            .chain(std::iter::once(conn))
            .collect();
        let guests = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .and_then(|r| r.quick_match)
            .is_some_and(|c| c.mode & crate::model::GUEST_SEARCH != 0);
        let members = everyone
            .iter()
            .filter_map(|c| {
                let s = self.sessions.get(c)?;
                Some(crate::command::QuickMatchMember {
                    profile: s.active_profile()?.clone(),
                    addresses: s.addresses.clone(),
                    guests,
                })
            })
            .collect();

        // The acknowledgement still comes first. The client sent a search and is
        // waiting for its reply; a find notice that arrived before it would be
        // answering a question the client does not think it has asked yet.
        let outcome = Outcome::send(conn, Message::QuickMatchSearching)
            .with_send(conn, Message::QuickMatchFound { room })
            .with_broadcast(others, Message::QuickMatchFound { room })
            .with_broadcast(everyone, Message::QuickMatchPaired { room, members });

        // SEAM: what a PES6 client does after `0x6031` names its room is not
        // established. Seating both players here (the server joins them to
        // the room itself) was tried against two real PES6 clients and is
        // wrong: the clients ignore the unsolicited join, return to the
        // Quick Match menu, and the server is left with a player in a room
        // its client never entered (observed, 2026-09-30). The client's code
        // for this step has to be read (its executable is packed; a dump of
        // the running process is the way in).
        // Until then a fixed-binary pairing only reserves, as before.
        outcome
    }

    /// Open a room for a searcher nobody matched, and hold a seat in it.
    fn open_quick_match_room(
        &mut self,
        conn: ConnId,
        lobby: LobbyId,
        profile: &Profile,
        criteria: QuickMatchCriteria,
    ) -> Outcome {
        let Some(l) = self.lobby_mut(lobby) else {
            return Outcome::reject(conn, Operation::QuickMatch, Reject::NoSuchLobby);
        };
        if l.rooms.len() >= l.config.max_rooms {
            return Outcome::reject(conn, Operation::QuickMatch, Reject::TooManyRooms);
        }
        let id = RoomId(l.next_room_id);
        l.next_room_id += 1;
        l.rooms.push(Room {
            owner: None,
            match_starter: None,
            match_time: None,
            settings: None,
            lag_check: None,
            kicked_off_at: 0,
            exits: Vec::new(),
            pending_exit: None,
            id,
            // No recorded session names these, so the searcher's own name is used. It is
            // what a player would have typed, and it makes the room recognisable
            // to anyone browsing the list, which is a room like any other.
            name: quick_match_room_name(profile.name.as_str()),
            password: None,
            invite_only: false,
            invited: Vec::new(),
            capacity: ROOM_CAPACITY,
            occupants: Vec::new(),
            ready: Vec::new(),
            match_state: MatchState::default(),
            match_id: None,
            quick_match: Some(criteria),
            reserved: vec![conn],
            checks: Vec::new(),
            paired: false,
            recorded: None,
            entries: Vec::new(),
            kicked_off: false,
            announced: None,
            announce_window: (0, 0),
            last_result: Vec::new(),
            result_sent: None,
            room_match: false,
            waits_at: None,
            goals_counted: Vec::new(),
            challenger: None,
            match_minutes: crate::model::DEFAULT_MATCH_MINUTES,
            client_options: Vec::new(),
            friendly: false,
        });
        self.sessions
            .get_mut(&conn)
            .expect("session exists")
            .quick_match = Some(id);

        Outcome::send(conn, Message::QuickMatchSearching).with_event(Event::RoomCreated {
            room: id,
            lobby,
            by: profile.id,
        })
    }

    fn on_cancel_quick_match(&mut self, conn: ConnId) -> Outcome {
        if self
            .sessions
            .get(&conn)
            .and_then(|s| s.quick_match)
            .is_none()
        {
            return Outcome::reject(conn, Operation::CancelQuickMatch, Reject::NotSearching);
        }
        // The answer first, then what the lobby is told about the room.
        Outcome::send(conn, Message::QuickMatchCancelled).merged(self.release_quick_match(conn))
    }

    /// Join the room this connection holds a reservation in, giving the
    /// reservation up. A room whose holders have all accepted has no holders
    /// left, so [`Self::find_quick_match`] offers it to nobody else.
    fn on_accept_quick_match(&mut self, conn: ConnId) -> Outcome {
        let reservation = self
            .sessions
            .get(&conn)
            .and_then(|s| Some((s.lobby?, s.quick_match?)));
        let Some((lobby, room)) = reservation else {
            return Outcome::reject(conn, Operation::AcceptQuickMatch, Reject::NotSearching);
        };
        // A pairing whose other member has gone since is cancelled for the
        // one who stays: accepting would seat it in a room with nobody to
        // play. Its reservation is released with the refusal, so the room
        // closes and the client can search again.
        let partner_gone = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .is_some_and(|r| {
                r.paired && r.reserved.len() + r.occupants.len() < quick_match_seats(r)
            });
        if partner_gone {
            return Outcome::reject(conn, Operation::AcceptQuickMatch, Reject::NoSuchRoom)
                .merged(self.release_quick_match(conn));
        }
        let outcome = self.on_join_room(conn, room, None);
        if outcome.effects.iter().any(|e| {
            matches!(
                e,
                crate::command::Effect::Send {
                    message: Message::RoomJoined { .. },
                    ..
                }
            )
        }) {
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                r.reserved.retain(|c| *c != conn);
            }
            if let Some(s) = self.sessions.get_mut(&conn) {
                s.quick_match = None;
            }
        }
        outcome
    }

    /// Record one member's report and, once every member of the room has
    /// reported, tell them all the verdict. The room is the one the player sits
    /// in, or the one a pairing reserved for it.
    fn on_report_match_check(&mut self, conn: ConnId, ok: bool) -> Outcome {
        let reserved = self
            .sessions
            .get(&conn)
            .and_then(|s| Some((s.lobby?, s.quick_match?)));
        let Some((lobby, room)) = self.room_of(conn).or(reserved) else {
            return Outcome::reject(conn, Operation::ReportMatchCheck, Reject::NotInRoom);
        };
        let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) else {
            return Outcome::reject(conn, Operation::ReportMatchCheck, Reject::NoSuchRoom);
        };
        r.checks.retain(|(c, _)| *c != conn);
        r.checks.push((conn, ok));
        let mut members: Vec<ConnId> = r.occupants.clone();
        for c in &r.reserved {
            if !members.contains(c) {
                members.push(*c);
            }
        }
        if !members.iter().all(|m| r.checks.iter().any(|(c, _)| c == m)) {
            return Outcome::default();
        }
        let all_ok = r.checks.iter().all(|(_, ok)| *ok);
        r.checks.clear();
        if !all_ok {
            self.note_failed_pairing(&members);
        }
        Outcome::default().with_broadcast(members, Message::MatchCheckVerdict { ok: all_ok })
    }

    /// Hand a player's relayed address to every other member of its room, or
    /// of the room a pairing reserved for it. Nobody to hand it to is not an
    /// error: the client sends it whenever it has allocated, in any mode.
    fn on_send_turn_address(&mut self, conn: ConnId, address: String, size: i64) -> Outcome {
        let reserved = self
            .sessions
            .get(&conn)
            .and_then(|s| Some((s.lobby?, s.quick_match?)));
        let Some((lobby, room)) = self.room_of(conn).or(reserved) else {
            return Outcome::default();
        };
        let reserved = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| r.reserved.clone())
            .unwrap_or_default();
        let mut others: Vec<ConnId> = Vec::new();
        for c in self.room_occupants(lobby, room).into_iter().chain(reserved) {
            if c != conn && !others.contains(&c) {
                others.push(c);
            }
        }
        Outcome::default().with_broadcast(
            others,
            Message::TurnAddressReceived {
                address: capped(address, MAX_NOTICE_DATA_LEN),
                size,
            },
        )
    }

    fn failed_recently(&self, a: UserId, b: UserId) -> bool {
        self.failed_pairs.iter().any(|(x, y, at)| {
            ((*x, *y) == (a, b) || (*x, *y) == (b, a))
                && self.now.saturating_sub(*at) < self.repair_after_secs
        })
    }

    fn note_failed_pairing(&mut self, members: &[ConnId]) {
        let (now, window) = (self.now, self.repair_after_secs);
        self.failed_pairs
            .retain(|(_, _, at)| now.saturating_sub(*at) < window);
        let users: Vec<UserId> = members
            .iter()
            .filter_map(|c| self.profile_of(*c).map(|p| p.user))
            .collect();
        for (i, a) in users.iter().enumerate() {
            for b in &users[i + 1..] {
                self.failed_pairs.push((*a, *b, now));
            }
        }
    }

    /// A pairing that lost a member while its connection check was under way
    /// cannot pass it: the rest are told to retry now, where they would
    /// otherwise wait out the client's 30 s for a verdict and give up
    /// (inferred, read from the PES 2017 and 2021 clients).
    fn abandon_pending_check(&mut self, lobby: LobbyId, room: RoomId, leaver: ConnId) -> Outcome {
        let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) else {
            return Outcome::default();
        };
        if r.checks.is_empty() {
            return Outcome::default();
        }
        r.checks.clear();
        let mut rest: Vec<ConnId> = r.occupants.clone();
        rest.extend(
            r.reserved
                .iter()
                .copied()
                .filter(|c| !r.occupants.contains(c)),
        );
        rest.retain(|c| *c != leaver);
        let mut everyone = rest.clone();
        everyone.push(leaver);
        self.note_failed_pairing(&everyone);
        Outcome::default().with_broadcast(rest, Message::MatchCheckVerdict { ok: false })
    }

    fn on_get_quick_match(&mut self, conn: ConnId) -> Outcome {
        let reservation = self
            .sessions
            .get(&conn)
            .and_then(|s| Some((s.lobby?, s.quick_match?)));
        // A pairing whose other member has gone has no room to offer: the
        // client is told so, not sent into a match with nobody.
        let room = reservation
            .and_then(|(lobby, room)| {
                let r = self.lobby(lobby)?.room(room)?;
                let partner_gone =
                    r.paired && r.reserved.len() + r.occupants.len() < quick_match_seats(r);
                (!partner_gone).then_some(room)
            })
            .or_else(|| {
                // A fixed-binary client (PES5/PES6) has no reservation to look up
                // by the time it asks: `take_quick_match_seat` seats it in the
                // room immediately, since it has no wire command to accept a
                // pairing, and clears the reservation once seated. `0x6030`
                // still has to answer with that room rather than "none found".
                //
                // Scoped to that era: a key-value client's own accept clears
                // the reservation the same way and keeps playing in the room
                // for the rest of the session, so unconditionally trusting
                // `Room::quick_match` here would keep answering `0x6030` long
                // after a PES 2013 or PES 2021 client has stopped asking it.
                if self.sessions.get(&conn)?.title.era() != pes_proto::Era::FixedBinary {
                    return None;
                }
                let (lobby, room) = self.room_of(conn)?;
                self.lobby(lobby)?
                    .room(room)?
                    .quick_match
                    .is_some()
                    .then_some(room)
            });
        let opponent = room.and_then(|room| self.quick_match_opponent(conn, room));
        Outcome::send(conn, Message::QuickMatchRoom { room, opponent })
    }

    /// The other seat holder of a paired quick match room, with what a
    /// client is told about them. `None` when the room has no other holder
    /// left or the asking connection holds no seat in it.
    fn quick_match_opponent(
        &self,
        conn: ConnId,
        room: RoomId,
    ) -> Option<crate::command::QuickMatchOpponent> {
        let session = self.sessions.get(&conn)?;
        let r = self.lobby(session.lobby?)?.room(room)?;
        if !r.reserved.contains(&conn) {
            return None;
        }
        let other = r.reserved.iter().copied().find(|c| *c != conn)?;
        let theirs = self.sessions.get(&other)?;
        Some(crate::command::QuickMatchOpponent {
            member: crate::command::QuickMatchMember {
                profile: theirs.active_profile()?.clone(),
                addresses: theirs.addresses.clone(),
                guests: r
                    .quick_match
                    .is_some_and(|c| c.mode & crate::model::GUEST_SEARCH != 0),
            },
            own: session.addresses.clone(),
            first: r.reserved.first() == Some(&conn),
        })
    }

    /// Drop this connection's reservation, closing the room if it empties.
    ///
    /// Called from cancel, from leaving a lobby and from disconnect. A
    /// reservation that outlived its connection would pair a live player with a
    /// ghost, and the pairing rule cannot detect that because it asks about
    /// profiles rather than about liveness.
    fn release_quick_match(&mut self, conn: ConnId) -> Outcome {
        // Leaving a pairing still in its pre-match screens is told to the
        // other player, who otherwise waits there for good.
        let abandoned = self.abandon_quick_match_setup(conn);
        // Giving up a seat in a match under way is walking out of it, and is
        // charged to the leaver as a room match's walkout is.
        let walked = self
            .quick_match_room(conn)
            .zip(self.profile_of(conn).map(|p| p.id))
            .and_then(|((lobby, room), by)| self.walk_out_of_match(lobby, room, by));
        let reservation = self
            .sessions
            .get(&conn)
            .and_then(|s| Some((s.lobby?, s.quick_match?)));
        let mut outcome = abandoned.merged(self.release_quick_match_seat(conn));
        if let Some(events) = walked {
            outcome.events.extend(events);
        }
        // A pairing that lost a player before kickoff has no match to carry
        // on with: the setup is dropped, as a room's is.
        if let Some((lobby, room)) = reservation {
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                if r.match_state.phase == MatchPhase::TeamSelect {
                    r.match_state = MatchState::default();
                    r.match_id = None;
                    r.ready.clear();
                }
            }
        }
        outcome
    }

    fn release_quick_match_seat(&mut self, conn: ConnId) -> Outcome {
        let Some(room) = self
            .sessions
            .get_mut(&conn)
            .and_then(|s| s.quick_match.take())
        else {
            return Outcome::default();
        };
        let Some(lobby) = self.sessions.get(&conn).and_then(|s| s.lobby) else {
            return Outcome::default();
        };
        let verdict = self.abandon_pending_check(lobby, room, conn);
        let last_seen = self.room_detail(lobby, room);
        let closed = {
            let Some(l) = self.lobby_mut(lobby) else {
                return Outcome::default();
            };
            let Some(r) = l.room_mut(room) else {
                return Outcome::default();
            };
            r.reserved.retain(|c| *c != conn);
            let empty = r.reserved.is_empty() && r.occupants.is_empty();
            if empty {
                l.rooms.retain(|r| r.id != room);
            }
            empty
        };
        if !closed {
            return verdict;
        }
        // The room a search opened is listed like any other, so the lobby is
        // told it is gone the way a room its last occupant leaves is: as the
        // room with nobody in it. Left out, a PES6 lobby kept a search room
        // nobody could enter after the search was cancelled (observed, two
        // PES6 clients).
        let mut outcome = verdict;
        if let Some(mut detail) = last_seen {
            detail.occupants.clear();
            let everyone = self
                .lobby(lobby)
                .map(|l| l.occupants.clone())
                .unwrap_or_default();
            outcome = outcome.with_broadcast(everyone, Message::RoomUpdated(detail));
        }
        outcome.with_event(Event::RoomClosed { room })
    }

    fn set_legacy_quick_match(&mut self, conn: ConnId, legacy: bool) {
        if let Some(s) = self.sessions.get_mut(&conn) {
            s.legacy_quick_match = legacy;
        }
    }

    /// Wrap the quick match messages bound for connections whose search came
    /// by the legacy request in [`Message::LegacyQuickMatch`]. A pairing sends
    /// to the waiting searcher from the second searcher's command, so every
    /// quick match command's outcome goes through here and each recipient is
    /// judged by its own flag.
    fn mark_legacy_quick_match(&self, mut outcome: Outcome) -> Outcome {
        use crate::command::Effect;
        let legacy = |c: &ConnId| self.sessions.get(c).is_some_and(|s| s.legacy_quick_match);
        let applies = |m: &Message| match m {
            Message::QuickMatchSearching
            | Message::QuickMatchCancelled
            | Message::QuickMatchFound { .. }
            | Message::QuickMatchPaired { .. }
            | Message::QuickMatchRoom { .. } => true,
            Message::Rejected { operation, .. } => matches!(
                operation,
                Operation::QuickMatch | Operation::CancelQuickMatch | Operation::GetQuickMatch
            ),
            _ => false,
        };
        let wrap = |m: Message| Message::LegacyQuickMatch(Box::new(m));
        let mut effects = Vec::with_capacity(outcome.effects.len());
        for effect in std::mem::take(&mut outcome.effects) {
            match effect {
                Effect::Send { conn, message } if applies(&message) && legacy(&conn) => effects
                    .push(Effect::Send {
                        conn,
                        message: wrap(message),
                    }),
                Effect::Broadcast { conns, message } if applies(&message) => {
                    let (marked, plain): (Vec<ConnId>, Vec<ConnId>) =
                        conns.into_iter().partition(|c| legacy(c));
                    if !plain.is_empty() {
                        effects.push(Effect::Broadcast {
                            conns: plain,
                            message: message.clone(),
                        });
                    }
                    if !marked.is_empty() {
                        effects.push(Effect::Broadcast {
                            conns: marked,
                            message: wrap(message),
                        });
                    }
                }
                other => effects.push(other),
            }
        }
        outcome.effects = effects;
        outcome
    }

    /// Quick match as the PES5-era client asks for it.
    ///
    /// Matches the recorded session exactly, including the part that looks like a
    /// mistake: it answers "no results" and then drops the player out of the
    /// lobby, notifying everyone still there. Nothing known searches for
    /// anything on this path.
    ///
    /// The seam is that this is its own command rather than an alias for
    /// [`Command::QuickMatch`]. Pointing it at the real matchmaker is a one-line
    /// change once a PES5 client is available to confirm what it expects; guessing
    /// now would mean diverging from the only behaviour anyone has observed.
    fn on_quick_match_legacy(&mut self, conn: ConnId) -> Outcome {
        let mut outcome = Outcome::send(conn, Message::QuickMatchLegacyEmpty);
        if self.sessions.get(&conn).and_then(|s| s.lobby).is_some() {
            let leave = self.on_leave_lobby(conn);
            outcome.effects.extend(leave.effects);
            outcome.events.extend(leave.events);
        }
        outcome
    }

    /// Find connected players by name.
    ///
    /// Connected players only, matching how [`Command::GetProfileDetail`] resolves.
    /// The recorded session reads from storage, so an offline player is findable there and
    /// not here. That difference belongs to the storage read path rather than to
    /// the World, which does no I/O.
    fn on_search_players(&mut self, conn: ConnId, query: PlayerQuery) -> Outcome {
        if !self.sessions.contains_key(&conn) {
            return Outcome::reject(conn, Operation::SearchPlayers, Reject::NotAuthenticated);
        }
        // A fixed-binary partial search shorter than four characters finds
        // nobody (inferred), so one letter cannot list the whole server.
        if self.keeps_player_records(conn) && !query.exact && query.name.chars().count() < 4 {
            return Outcome::send(conn, Message::PlayerSearchResults(Vec::new()));
        }
        // Players online first, where they are; then stored profiles nobody
        // is playing (offline), each profile once.
        let mut found: Vec<crate::model::SearchHit> = self
            .sessions
            .iter()
            .filter_map(|(c, s)| s.active_profile().map(|p| (c, p)))
            .filter(|(_, p)| query.matches(p.name.as_str()))
            .map(|(c, p)| crate::model::SearchHit {
                profile: p.clone(),
                location: self.location_of(*c),
            })
            .collect();
        let online: std::collections::HashSet<ProfileId> =
            found.iter().map(|h| h.profile.id).collect();
        let mut stored: Vec<&Profile> = self
            .account_profiles
            .values()
            .flatten()
            .filter(|p| !online.contains(&p.id) && query.matches(p.name.as_str()))
            .collect();
        stored.dedup_by_key(|p| p.id);
        found.extend(stored.into_iter().map(|p| crate::model::SearchHit {
            profile: p.clone(),
            location: None,
        }));
        // Players seen this run whose profiles came with their login rather
        // than from creation here.
        found.extend(
            self.directory
                .iter()
                .filter(|(_, (id, name))| !online.contains(id) && query.matches(name.as_str()))
                .map(|(user, (id, name))| crate::model::SearchHit {
                    profile: Profile::new(*id, *user, name.clone()),
                    location: None,
                }),
        );
        // Sessions live in a hash map, so without this the same search returns the
        // same players in a different order on every call.
        found.sort_by(|a, b| {
            a.profile
                .name
                .as_str()
                .cmp(b.profile.name.as_str())
                .then(a.profile.id.cmp(&b.profile.id))
        });
        found.dedup_by_key(|h| h.profile.id);
        found.truncate(MAX_SEARCH_RESULTS);
        Outcome::send(conn, Message::PlayerSearchResults(found))
    }

    // --- Friends and blocking ------------------------------------------------
    //
    // The choreography is inferred. The recorded session answers `0x4580` and
    // `0x4780` with empty runs and everything else with its default answer, so
    // it establishes the reply ids and nothing about the behaviour.
    //
    // What makes this block awkward is that half the packets go to somebody other
    // than the sender. An offer reaches the target's screen, an answer reaches
    // the asker's, and both ends get a refreshed list. So most of these return
    // several effects addressed to two connections, and the tests check both.

    /// The account behind a profile id, if that player is connected.
    ///
    /// Connected players only, like `GetProfileDetail`. Friending needs the
    /// other player present anyway: the offer is delivered to their screen and
    /// answered there.
    fn account_of_profile(&self, profile: ProfileId) -> Option<UserId> {
        self.sessions
            .values()
            .find(|s| s.profiles.iter().any(|p| p.id == profile))
            .and_then(|s| s.account.as_ref())
            .map(|a| a.id)
    }

    /// Every live connection playing on an account.
    ///
    /// A list rather than one connection because nothing stops an account being
    /// connected twice, and a friend notice that reached only one of them would
    /// be delivered or not depending on which arrived first.
    fn conns_for_account(&self, user: UserId) -> Vec<ConnId> {
        self.sessions
            .iter()
            .filter(|(_, s)| s.account.as_ref().is_some_and(|a| a.id == user))
            .map(|(c, _)| *c)
            .collect()
    }

    /// Where an account's player is: the lobby of its first connection in
    /// one, and the room there if seated.
    fn friend_location(&self, user: UserId) -> Option<crate::model::PlayerLocation> {
        self.conns_for_account(user)
            .into_iter()
            .find_map(|c| self.location_of(c))
    }

    /// Where a connection's player is, when it is in a lobby.
    fn location_of(&self, conn: ConnId) -> Option<crate::model::PlayerLocation> {
        let s = self.sessions.get(&conn)?;
        let lobby = self.lobby(s.lobby?)?;
        let lobby_index = self
            .lobbies
            .iter()
            .filter(|l| {
                l.config.title == lobby.config.title && l.config.id.get() < lobby.config.id.get()
            })
            .count()
            .min(usize::from(u8::MAX)) as u8;
        let room = s.room.and_then(|r| lobby.room(r));
        Some(crate::model::PlayerLocation {
            lobby: lobby.config.name.clone(),
            lobby_index,
            room: room.map(|r| r.name.clone()),
            room_id: room.map_or(0, |r| r.id.get()),
            in_match: room.is_some_and(|r| r.match_state.is_playing()),
        })
    }

    fn account_of(&self, conn: ConnId) -> Option<UserId> {
        self.sessions.get(&conn)?.account.as_ref().map(|a| a.id)
    }

    /// Resolve the sender's account and the target's, with the usual refusals.
    fn social_pair(
        &self,
        conn: ConnId,
        operation: Operation,
        profile: ProfileId,
    ) -> Result<(UserId, UserId), Outcome> {
        if self.social_authority == SocialAuthority::ReadOnly {
            return Err(Outcome::reject(conn, operation, Reject::ManagedExternally));
        }
        let Some(me) = self.account_of(conn) else {
            return Err(Outcome::reject(conn, operation, Reject::NotAuthenticated));
        };
        let Some(them) = self.account_of_profile(profile) else {
            return Err(Outcome::reject(conn, operation, Reject::PlayerNotHere));
        };
        Ok((me, them))
    }

    /// Push a fresh list to every connection on an account.
    ///
    /// The recorded session does this after every change rather than letting the client
    /// ask again, and the client relies on it: nothing in the mutation replies
    /// carries the new list.
    fn push_friend_list(&self, user: UserId, outcome: Outcome) -> Outcome {
        let entries = self.friend_entries(user);
        let mut outcome = outcome;
        for conn in self.conns_for_account(user) {
            outcome = outcome.with_send(conn, Message::FriendList(entries.clone()));
        }
        outcome
    }

    /// Expand one account's edges into the profile-scoped rows the wire carries.
    ///
    /// Sorted by name, matching the recorded session's `order by players.name asc`. A
    /// hash-backed graph would otherwise reorder the list on every request.
    fn friend_entries(&self, user: UserId) -> Vec<SocialEntry> {
        let mut entries: Vec<SocialEntry> = self
            .social
            .friends_of(user)
            .map(|u| (u, false))
            .chain(self.social.blocked_by(user).map(|u| (u, true)))
            .filter_map(|(other, blocked)| {
                let (profile, name) = self.directory.get(&other)?;
                Some(SocialEntry {
                    profile: *profile,
                    name: name.clone(),
                    blocked,
                    online: !self.conns_for_account(other).is_empty(),
                    location: self.friend_location(other),
                })
            })
            .collect();
        entries.sort_by(|a, b| {
            a.name
                .as_str()
                .cmp(b.name.as_str())
                .then(a.profile.cmp(&b.profile))
        });
        entries
    }

    fn on_add_friend(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let (me, them) = match self.social_pair(conn, Operation::AddFriend, profile) {
            Ok(pair) => pair,
            Err(refusal) => return refusal,
        };
        if let Err(e) = self.social.request(me, them) {
            // Already mutual friends: a captured PES6 session shows the
            // requester's client stays on "Awaiting opponent's reply" for over
            // a minute, even after the other player leaves the room, when this
            // is answered as a plain refusal (observed,
            // capture/86-pes6.jsonl, t=6441578ms: `0x4504` 00000003 answered
            // `0x4505` ffffffff and nothing else, where the session's earlier,
            // successful add draws `0x4505` 00000000 followed eventually by
            // `0x4506`). There is nothing to wait for when the two are already
            // friends, so the requester is sent the same two packets a
            // request ends on when accepted, rather than left holding a
            // reservation nobody will ever answer.
            if matches!(e, SocialError::AlreadyFriends) {
                return Outcome::send(conn, Message::FriendRequestSent)
                    .with_send(conn, Message::FriendRequestAccepted);
            }
            return Outcome::reject(conn, Operation::AddFriend, social_reject(e));
        }
        let Some(mine) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::AddFriend, Reject::NoProfileSelected);
        };
        // The acknowledgement to the asker says only that the offer went out.
        // Whether it is accepted arrives later, on a different packet.
        let mut outcome = Outcome::send(conn, Message::FriendRequestSent);
        for target in self.conns_for_account(them) {
            outcome = outcome.with_send(target, Message::FriendRequestReceived { from: mine });
        }
        outcome
    }

    fn on_add_room_opponent_as_friend(&mut self, conn: ConnId) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::AddFriend, Reject::NotInRoom);
        };
        let opponent = self
            .room_occupants(lobby, room)
            .into_iter()
            .filter(|c| *c != conn)
            .find_map(|c| self.profile_of(c).map(|p| p.id));
        match opponent {
            Some(profile) => self.on_add_friend(conn, profile),
            None => Outcome::reject(conn, Operation::AddFriend, Reject::PlayerNotHere),
        }
    }

    /// One entry each way for the clients that keep the list themselves.
    fn push_friend_entry(
        &self,
        to: UserId,
        about: UserId,
        blocked: bool,
        outcome: Outcome,
    ) -> Outcome {
        let Some((profile, name)) = self.directory.get(&about) else {
            return outcome;
        };
        let entry = SocialEntry {
            profile: *profile,
            name: name.clone(),
            blocked,
            online: !self.conns_for_account(about).is_empty(),
            location: self.friend_location(about),
        };
        let mut outcome = outcome;
        for conn in self.conns_for_account(to) {
            outcome = outcome.with_send(conn, Message::FriendListEntryAdded(entry.clone()));
        }
        outcome
    }

    fn drop_friend_entry(&self, to: UserId, about: UserId, outcome: Outcome) -> Outcome {
        let Some((profile, _)) = self.directory.get(&about) else {
            return outcome;
        };
        let mut outcome = outcome;
        for conn in self.conns_for_account(to) {
            outcome =
                outcome.with_send(conn, Message::FriendListEntryRemoved { profile: *profile });
        }
        outcome
    }

    fn on_respond_to_friend_request(
        &mut self,
        conn: ConnId,
        accept: bool,
        named: Option<ProfileId>,
    ) -> Outcome {
        if self.social_authority == SocialAuthority::ReadOnly {
            return Outcome::reject(
                conn,
                Operation::RespondToFriendRequest,
                Reject::ManagedExternally,
            );
        }
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(
                conn,
                Operation::RespondToFriendRequest,
                Reject::NotAuthenticated,
            );
        };

        // The asker the client named, when that player has an offer to this
        // account; otherwise the oldest offer, which is all a client that
        // names nobody can mean.
        let named_asker = named
            .and_then(|p| self.account_of_profile(p))
            .filter(|a| self.social.is_pending(*a, me));

        if !accept {
            let declined = match named_asker {
                Some(a) => self.social.decline_from(me, a),
                None => self.social.decline(me),
            };
            let Ok(asker) = declined else {
                return Outcome::reject(
                    conn,
                    Operation::RespondToFriendRequest,
                    Reject::NoSuchRequest,
                );
            };
            // The decliner is told the exchange is over, and the asker is told
            // why. Both are needed: without the second, the asker's invitation
            // window stays open until they close it themselves.
            let mut outcome = Outcome::send(conn, Message::FriendRequestAnswered);
            for c in self.conns_for_account(asker) {
                outcome = outcome.with_send(
                    c,
                    Message::FriendRequestFailed {
                        reason: FriendFailure::Declined,
                    },
                );
            }
            return outcome;
        }

        let asker = match named_asker.or_else(|| self.social.requester_for(me)) {
            Some(a) => a,
            None => {
                return Outcome::reject(
                    conn,
                    Operation::RespondToFriendRequest,
                    Reject::NoSuchRequest,
                )
            }
        };
        match self.social.accept_from(me, asker) {
            Ok(_) => {
                // The entries go first. PES5 rebuilds the list its screens
                // show from the entries it holds when the answer arrives
                // (READ: `0x493590`, called on the `0x4506` and `0x4509`
                // events at `0x49a02c` and `0x49a09d`), so an entry that
                // lands after the answer is not shown until a later rebuild.
                let mut outcome = Outcome::default();
                outcome = self.push_friend_entry(me, asker, false, outcome);
                outcome = self.push_friend_entry(asker, me, false, outcome);
                outcome = outcome
                    .with_send(conn, Message::FriendRequestAnswered)
                    .with_event(Event::FriendAdded { a: me, b: asker });
                for c in self.conns_for_account(asker) {
                    outcome = outcome.with_send(c, Message::FriendRequestAccepted);
                }
                outcome = self.push_friend_list(me, outcome);
                self.push_friend_list(asker, outcome)
            }
            Err(e) => {
                // A full list is answered to both sides, with a code saying
                // whose it was. The recorded session sends the same code to each; which
                // list was full is the asker's business too, since they are the
                // one whose offer is going nowhere.
                let reason = match e {
                    SocialError::OwnListFull => FriendFailure::TheirListFull,
                    SocialError::TheirListFull => FriendFailure::OwnListFull,
                    _ => FriendFailure::Failed,
                };
                let mut outcome =
                    Outcome::reject(conn, Operation::RespondToFriendRequest, social_reject(e));
                for c in self.conns_for_account(asker) {
                    outcome = outcome.with_send(c, Message::FriendRequestFailed { reason });
                }
                outcome
            }
        }
    }

    fn on_cancel_friend_request(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(
                conn,
                Operation::CancelFriendRequest,
                Reject::NotAuthenticated,
            );
        };
        let Ok(target) = self.social.cancel(me) else {
            return Outcome::reject(conn, Operation::CancelFriendRequest, Reject::NoSuchRequest);
        };
        // The second packet's only effect is to close the invitation window on
        // the other player's screen (inferred). Without it
        // they are left looking at an offer nobody can accept.
        let mut outcome = Outcome::send(conn, Message::FriendRequestCancelled);
        for c in self.conns_for_account(target) {
            outcome = outcome.with_send(
                c,
                Message::FriendRequestFailed {
                    reason: FriendFailure::Withdrawn,
                },
            );
        }
        outcome
    }

    fn on_remove_friend(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        // Removing works on somebody who has gone offline, which is the whole
        // point of it, so this resolves through the directory rather than through
        // `social_pair`.
        if self.social_authority == SocialAuthority::ReadOnly {
            return Outcome::reject(conn, Operation::RemoveFriend, Reject::ManagedExternally);
        }
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::RemoveFriend, Reject::NotAuthenticated);
        };
        let Some(them) = self.account_for_listed_profile(me, profile) else {
            return Outcome::reject(conn, Operation::RemoveFriend, Reject::NotFriends);
        };
        if let Err(e) = self.social.unfriend(me, them) {
            return Outcome::reject(conn, Operation::RemoveFriend, social_reject(e));
        }
        let outcome = Outcome::send(conn, Message::FriendRemoved { profile })
            .with_event(Event::FriendRemoved { a: me, b: them });
        let outcome = self.push_friend_list(me, outcome);
        let outcome = self.push_friend_list(them, outcome);
        // Both sides drop the entry: the PES6 client's own list loses a
        // friend only on `0x4525` (READ, `0xb6b560`; its `0x4521` parser
        // `0xb6ba10` reads a status and nothing else), so the remover's list
        // kept the friend until it was told too (OBSERVED, 2026-10-06).
        let outcome = self.drop_friend_entry(me, them, outcome);
        self.drop_friend_entry(them, me, outcome)
    }

    /// Resolve a profile named in a list operation to the account it belongs to.
    ///
    /// Searches this account's own edges rather than the connected sessions, so
    /// removing or unblocking an offline player works. Falls back to the
    /// connected lookup for a profile that is not on the list yet, which is what
    /// blocking somebody you just met needs.
    fn account_for_listed_profile(&self, me: UserId, profile: ProfileId) -> Option<UserId> {
        self.social
            .friends_of(me)
            .chain(self.social.blocked_by(me))
            .find(|u| self.directory.get(u).is_some_and(|(p, _)| *p == profile))
            // Any of a listed account's profiles names it: a list the client
            // drew under one profile is acted on after the account has been
            // listed under another.
            .or_else(|| {
                self.social
                    .friends_of(me)
                    .chain(self.social.blocked_by(me))
                    .find(|u| {
                        self.account_profiles
                            .get(u)
                            .is_some_and(|ps| ps.iter().any(|p| p.id == profile))
                    })
            })
            .or_else(|| self.account_of_profile(profile))
    }

    fn on_block(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        if self.social_authority == SocialAuthority::ReadOnly {
            return Outcome::reject(conn, Operation::BlockPlayer, Reject::ManagedExternally);
        }
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::BlockPlayer, Reject::NotAuthenticated);
        };
        let Some(them) = self.account_for_listed_profile(me, profile) else {
            return Outcome::reject(conn, Operation::BlockPlayer, Reject::PlayerNotHere);
        };
        let unfriended = match self.social.block(me, them) {
            Ok(u) => u,
            // A full block list is not a full friend list, even though the graph
            // reports both as `OwnListFull`. The caps are counted separately and
            // the recorded session sends a different code for each.
            Err(SocialError::OwnListFull) => {
                return Outcome::reject(conn, Operation::BlockPlayer, Reject::BlockListFull)
            }
            Err(e) => return Outcome::reject(conn, Operation::BlockPlayer, social_reject(e)),
        };
        let mut outcome =
            Outcome::send(conn, Message::PlayerBlocked).with_event(Event::PlayerBlocked {
                by: me,
                target: them,
            });
        if unfriended {
            // Blocking a friend ends the friendship, and that is a durable fact
            // in its own right. A projector that saw only the block would leave
            // the friend row behind.
            outcome = outcome.with_event(Event::FriendRemoved { a: me, b: them });
            outcome = self.push_friend_list(them, outcome);
            outcome = self.drop_friend_entry(them, me, outcome);
            // The friend row goes before the blocked one arrives: a client
            // that adds entries one at a time does not replace a row it has.
            outcome = self.drop_friend_entry(me, them, outcome);
        }
        let outcome = self.push_friend_list(me, outcome);
        self.push_friend_entry(me, them, true, outcome)
    }

    fn on_unblock(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        if self.social_authority == SocialAuthority::ReadOnly {
            return Outcome::reject(conn, Operation::UnblockPlayer, Reject::ManagedExternally);
        }
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::UnblockPlayer, Reject::NotAuthenticated);
        };
        let Some(them) = self.account_for_listed_profile(me, profile) else {
            return Outcome::reject(conn, Operation::UnblockPlayer, Reject::NotBlocked);
        };
        if let Err(e) = self.social.unblock(me, them) {
            return Outcome::reject(conn, Operation::UnblockPlayer, social_reject(e));
        }
        let outcome =
            Outcome::send(conn, Message::PlayerUnblocked).with_event(Event::PlayerUnblocked {
                by: me,
                target: them,
            });
        let outcome = self.push_friend_list(me, outcome);
        self.drop_friend_entry(me, them, outcome)
    }

    fn on_list_friends(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::ListFriends, Reject::NotAuthenticated);
        };
        Outcome::send(conn, Message::FriendList(self.friend_entries(me)))
    }

    /// The active profile's received mail.
    ///
    /// A recorded session answers `0x4780` with a begin and an end and nothing
    /// between; here it is empty until a mail is sent. See [`crate::mail`].
    fn on_list_inbox(&mut self, conn: ConnId) -> Outcome {
        if !self.sessions.contains_key(&conn) {
            return Outcome::reject(conn, Operation::ListInbox, Reject::NotAuthenticated);
        }
        Outcome::send(conn, Message::InboxList(self.inbox_messages(conn)))
    }

    // --- Groups ---------------------------------------------------------------
    //
    // All of this is inferred. Most requests name
    // nothing, because the server already knows which group the sender is in and
    // what they are allowed to do in it, which is why so many of these start by
    // resolving the sender's account and asking the registry.
    //
    // Group membership is the third broadcast domain, after lobby and room. It
    // is exercised by the member-list pushes: a change reaches every online
    // member, not only the player who made it, exactly as the recorded session does.

    /// Everyone online in a group.
    fn conns_in_group(&self, group: GroupId) -> Vec<ConnId> {
        self.groups
            .members(group)
            .into_iter()
            .flat_map(|(u, _)| self.conns_for_account(u))
            .collect()
    }

    /// Project one account into the row a member list carries.
    ///
    /// Needs a profile id and a name, so it goes through the same directory the
    /// friends list uses, and picks up live lobby placement when the player is
    /// connected.
    fn group_member_row(&self, user: UserId, role: GroupRole) -> Option<GroupMember> {
        let (profile, name) = self.directory.get(&user)?;
        let session = self
            .sessions
            .values()
            .find(|s| s.account.as_ref().is_some_and(|a| a.id == user));
        let live = session.and_then(|s| s.active_profile());
        let lobby = session.and_then(|s| s.lobby);
        Some(GroupMember {
            profile: *profile,
            name: name.clone(),
            role,
            division: live.map(|p| p.division()).unwrap_or(0),
            rating: live.map(|p| p.rating).unwrap_or(0),
            // The recorded session writes 0xff for a player who is not in a lobby, so
            // this stays an option in the domain and the renderer decides.
            lobby: lobby.map(|l| l.get() as u8),
            lobby_name: lobby
                .and_then(|l| self.lobby(l))
                .map(|l| l.config.name.clone())
                .unwrap_or_default(),
        })
    }

    fn member_rows(&self, group: GroupId) -> Vec<GroupMember> {
        self.groups
            .members(group)
            .into_iter()
            .filter_map(|(u, r)| self.group_member_row(u, r))
            .collect()
    }

    /// Push a fresh member list to every online member.
    ///
    /// The recorded session does this after every change that alters the list, and the
    /// client relies on it: none of the acknowledgements carries one.
    fn push_member_list(&self, group: GroupId, outcome: Outcome) -> Outcome {
        let rows = self.member_rows(group);
        let mut outcome = outcome;
        for conn in self.conns_in_group(group) {
            outcome = outcome.with_send(conn, Message::GroupMemberList(rows.clone()));
        }
        outcome
    }

    fn on_search_groups(&mut self, conn: ConnId, query: PlayerQuery) -> Outcome {
        if !self.sessions.contains_key(&conn) {
            return Outcome::reject(conn, Operation::SearchGroups, Reject::NotAuthenticated);
        }
        let too_short = !query.exact && query.name.chars().count() < self.group_search_min_chars;
        let found = self
            .groups
            .search(if too_short { "" } else { &query.name }, query.exact)
            .into_iter()
            .map(|g| GroupSummary {
                id: g.id,
                name: g.name.clone(),
            })
            .take(MAX_SEARCH_RESULTS)
            .collect();
        Outcome::send(conn, Message::GroupSearchResults(found))
    }

    fn on_group_info(&mut self, conn: ConnId, group: GroupId) -> Outcome {
        let Some(g) = self.groups.get(group).cloned() else {
            return Outcome::reject(conn, Operation::GetGroupInfo, Reject::NoSuchGroup);
        };
        // The leader and the member count are fields of the record and are not
        // on the group itself, so they are resolved here rather than at render
        // time, where there is nothing to resolve them against.
        let leader = self.group_member_row(g.leader, GroupRole::Leader);
        let members = self.groups.member_count(group).min(u8::MAX as usize) as u8;
        Outcome::send(
            conn,
            Message::GroupInfo(Box::new(crate::model::GroupDetail {
                group: g,
                leader,
                members,
            })),
        )
    }

    fn on_create_group(&mut self, conn: ConnId, name: String) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::CreateGroup, Reject::NotAuthenticated);
        };
        let title = self.account_titles.get(&me).cloned();
        let titles = &self.account_titles;
        match self.groups.create_in(me, name.clone(), |g| {
            name_scope_shared(titles.get(&g.leader), title.as_ref())
        }) {
            Ok(group) => Outcome::send(conn, Message::GroupCreated { group }).with_event(
                Event::GroupCreated {
                    group,
                    by: me,
                    name,
                },
            ),
            Err(e) => Outcome::reject(conn, Operation::CreateGroup, group_reject(e)),
        }
    }

    fn on_apply_to_group(&mut self, conn: ConnId, group: GroupId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::ApplyToGroup, Reject::NotAuthenticated);
        };
        match self.groups.apply(me, group) {
            // An application is stored state the leader answers later, so it
            // is evented like a membership. The request carries no time.
            Ok(()) => Outcome::send(conn, Message::GroupApplied).with_event(Event::GroupApplied {
                group,
                user: me,
                at: 0,
            }),
            Err(e) => Outcome::reject(conn, Operation::ApplyToGroup, group_reject(e)),
        }
    }

    fn on_cancel_application(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(
                conn,
                Operation::CancelGroupApplication,
                Reject::NotAuthenticated,
            );
        };
        match self.groups.cancel_application(me) {
            Ok(group) => Outcome::send(conn, Message::GroupApplicationCancelled)
                .with_event(Event::GroupApplicationClosed { group, user: me }),
            Err(e) => Outcome::reject(conn, Operation::CancelGroupApplication, group_reject(e)),
        }
    }

    fn on_decide_applicant(&mut self, conn: ConnId, profile: ProfileId, accept: bool) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::DecideOnApplicant, Reject::NotAuthenticated);
        };
        // An applicant waits on the leader however long it takes, so they are
        // looked up among the group's applicants first and need not be online.
        let Some(target) = self.account_for_group_profile(me, profile) else {
            return Outcome::reject(conn, Operation::DecideOnApplicant, Reject::PlayerNotHere);
        };
        match self.settle_application(me, target, accept) {
            Ok(events) => {
                let joined = events.iter().find_map(|e| match e {
                    Event::GroupJoined { group, .. } => Some(*group),
                    _ => None,
                });
                let mut outcome = events.into_iter().fold(
                    Outcome::send(conn, Message::GroupApplicantDecided),
                    Outcome::with_event,
                );
                if let Some(group) = joined {
                    outcome = self.push_member_list(group, outcome);
                }
                outcome
            }
            Err(e) => Outcome::reject(conn, Operation::DecideOnApplicant, group_reject(e)),
        }
    }

    fn on_list_applicants(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::ListApplicants, Reject::NotAuthenticated);
        };
        let Some(group) = self.groups.group_of(me) else {
            return Outcome::reject(conn, Operation::ListApplicants, Reject::NotInGroup);
        };
        let rows = self
            .groups
            .applicants(group)
            .into_iter()
            .filter_map(|u| self.group_member_row(u, GroupRole::Applicant))
            .collect();
        Outcome::send(conn, Message::ApplicantList(rows))
    }

    fn on_invite_to_group(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::InviteToGroup, Reject::NotAuthenticated);
        };
        let Some(target) = self.account_of_profile(profile) else {
            return Outcome::reject(conn, Operation::InviteToGroup, Reject::PlayerNotHere);
        };
        let Some(mine) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::InviteToGroup, Reject::NoProfileSelected);
        };
        match self.groups.invite(me, target) {
            Ok(_) => {
                let mut outcome = Outcome::send(conn, Message::GroupInviteSent);
                for c in self.conns_for_account(target) {
                    outcome = outcome.with_send(c, Message::GroupInviteReceived { from: mine });
                }
                outcome
            }
            Err(e) => Outcome::reject(conn, Operation::InviteToGroup, group_reject(e)),
        }
    }

    fn on_respond_to_group_invite(&mut self, conn: ConnId, accept: bool) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(
                conn,
                Operation::RespondToGroupInvite,
                Reject::NotAuthenticated,
            );
        };
        // Read who sent it before answering, so a refusal can still reach them.
        let inviter = self.groups.pending_invite_for(me).map(|(_, from)| from);
        match self.groups.respond_to_invite(me, accept) {
            Ok((group, from)) => {
                let outcome = Outcome::send(conn, Message::GroupInviteAnswered);
                let outcome = self.notify_inviter(
                    outcome,
                    from,
                    if accept {
                        GroupInviteOutcome::Accepted
                    } else {
                        GroupInviteOutcome::Declined
                    },
                );
                if accept {
                    let outcome = outcome.with_event(Event::GroupJoined { group, user: me });
                    self.push_member_list(group, outcome)
                } else {
                    outcome
                }
            }
            Err(e) => {
                let outcome =
                    Outcome::reject(conn, Operation::RespondToGroupInvite, group_reject(e));
                // A group that filled up while the offer was open is the
                // inviter's problem too: their offer is going nowhere and their
                // window has to close.
                match (inviter, e) {
                    (Some(from), GroupError::GroupFull) => {
                        self.notify_inviter(outcome, from, GroupInviteOutcome::GroupFull)
                    }
                    _ => outcome,
                }
            }
        }
    }

    fn notify_inviter(
        &self,
        outcome: Outcome,
        inviter: UserId,
        outcome_kind: GroupInviteOutcome,
    ) -> Outcome {
        let mut outcome = outcome;
        for c in self.conns_for_account(inviter) {
            outcome = outcome.with_send(
                c,
                Message::GroupInviteResolved {
                    outcome: outcome_kind,
                },
            );
        }
        outcome
    }

    fn on_cancel_group_invite(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::CancelGroupInvite, Reject::NotAuthenticated);
        };
        match self.groups.cancel_invite(me) {
            Ok(target) => {
                let mut outcome = Outcome::send(conn, Message::GroupInviteCancelled);
                // Closes the invitation window on the other screen, which is the
                // only thing the recorded session says this packet does.
                for c in self.conns_for_account(target) {
                    outcome = outcome.with_send(
                        c,
                        Message::GroupInviteResolved {
                            outcome: GroupInviteOutcome::Declined,
                        },
                    );
                }
                outcome
            }
            Err(e) => Outcome::reject(conn, Operation::CancelGroupInvite, group_reject(e)),
        }
    }

    fn on_kick(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::KickFromGroup, Reject::NotAuthenticated);
        };
        let Some(target) = self.account_for_group_profile(me, profile) else {
            return Outcome::reject(conn, Operation::KickFromGroup, Reject::NotInGroup);
        };
        match self.groups.kick(me, target) {
            Ok(group) => {
                let outcome = Outcome::send(conn, Message::GroupMemberKicked).with_event(
                    Event::GroupKicked {
                        group,
                        user: target,
                        by: me,
                    },
                );
                // The player who was removed gets an empty list, because they no
                // longer have a group to be sent one for.
                let mut outcome = self.push_member_list(group, outcome);
                for c in self.conns_for_account(target) {
                    outcome = outcome.with_send(c, Message::GroupMemberList(Vec::new()));
                }
                outcome
            }
            Err(e) => Outcome::reject(conn, Operation::KickFromGroup, group_reject(e)),
        }
    }

    /// Resolve a profile named in a group operation to its account.
    ///
    /// Prefers the group's own membership so a leader can kick somebody who has
    /// gone offline, and falls back to the connected lookup for a player who is
    /// not in the group yet.
    fn account_for_group_profile(&self, me: UserId, profile: ProfileId) -> Option<UserId> {
        let group = self.groups.group_of(me)?;
        self.groups
            .members(group)
            .into_iter()
            .map(|(u, _)| u)
            .chain(self.groups.applicants(group))
            .find(|u| self.directory.get(u).is_some_and(|(p, _)| *p == profile))
            .or_else(|| self.account_of_profile(profile))
    }

    fn on_list_group_members(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::ListGroupMembers, Reject::NotAuthenticated);
        };
        // A player with no group gets an empty list rather than a refusal: the
        // client asks this on entering the screen, before it knows.
        let rows = self
            .groups
            .group_of(me)
            .map(|g| self.member_rows(g))
            .unwrap_or_default();
        Outcome::send(conn, Message::GroupMemberList(rows))
    }

    fn on_message_group(&mut self, conn: ConnId) -> Outcome {
        if !self.sessions.contains_key(&conn) {
            return Outcome::reject(conn, Operation::MessageGroup, Reject::NotAuthenticated);
        }
        // Acknowledged and dropped, which is all the recorded session does. Where a
        // group message is delivered is not established by anything, and posting
        // it on an invented packet would be a guess the client cannot ignore.
        Outcome::send(conn, Message::GroupMessagePosted)
    }

    fn on_list_group_bans(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::ListGroupBans, Reject::NotAuthenticated);
        };
        // A player with no group gets an empty list, like the member list: the
        // client asks before it knows whether there is one.
        let rows = self
            .groups
            .group_of(me)
            .map(|g| {
                self.groups
                    .banned(g)
                    .into_iter()
                    .filter_map(|u| self.group_member_row(u, GroupRole::Member))
                    .collect()
            })
            .unwrap_or_default();
        Outcome::send(conn, Message::GroupBanList(rows))
    }

    fn on_ban_from_group(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::BanFromGroup, Reject::NotAuthenticated);
        };
        let Some(target) = self.account_for_group_profile(me, profile) else {
            return Outcome::reject(conn, Operation::BanFromGroup, Reject::NotInGroup);
        };
        match self.groups.ban(me, target) {
            Ok(group) => {
                let mut outcome =
                    self.push_member_list(group, Outcome::send(conn, Message::GroupMemberKicked));
                for c in self.conns_for_account(target) {
                    outcome = outcome.with_send(c, Message::GroupMemberList(Vec::new()));
                }
                outcome
            }
            Err(e) => Outcome::reject(conn, Operation::BanFromGroup, group_reject(e)),
        }
    }

    fn on_unban_from_group(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::UnbanFromGroup, Reject::NotAuthenticated);
        };
        // The target is offline or in no group by definition, so the ban list
        // itself is what names them.
        let target = self.groups.group_of(me).and_then(|g| {
            self.groups
                .banned(g)
                .into_iter()
                .find(|u| self.directory.get(u).is_some_and(|(p, _)| *p == profile))
        });
        let Some(target) = target else {
            // Not on the list, or the sender has no group; the leader check
            // inside `unban` still decides which of the two the client hears.
            return match self.groups.group_of(me) {
                Some(_) => Outcome::reject(conn, Operation::UnbanFromGroup, Reject::NoSuchRequest),
                None => Outcome::reject(conn, Operation::UnbanFromGroup, Reject::NotInGroup),
            };
        };
        match self.groups.unban(me, target) {
            Ok(_) => Outcome::send(conn, Message::GroupBanLifted),
            Err(e) => Outcome::reject(conn, Operation::UnbanFromGroup, group_reject(e)),
        }
    }

    fn on_cancel_leadership_offer(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(
                conn,
                Operation::CancelLeadershipOffer,
                Reject::NotAuthenticated,
            );
        };
        match self.groups.cancel_leadership_offer(me) {
            // The candidate's offer window is left to close when they answer, then
            // refused as no longer outstanding: no packet that closes it is known.
            Ok(_) => Outcome::send(conn, Message::LeadershipOfferCancelled),
            Err(e) => Outcome::reject(conn, Operation::CancelLeadershipOffer, group_reject(e)),
        }
    }

    /// Requests on a board post. The board itself is not modelled (a post is
    /// acknowledged and dropped, see `on_message_group`), so all that can be
    /// checked is that the sender belongs to a group.
    fn on_group_post_request(&mut self, conn: ConnId, operation: Operation) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, operation, Reject::NotAuthenticated);
        };
        if self.groups.group_of(me).is_none() {
            return Outcome::reject(conn, operation, Reject::NotInGroup);
        }
        let message = match operation {
            Operation::ActOnGroupPostByKey => Message::GroupPostKeyHandled,
            _ => Message::GroupPostIdHandled,
        };
        Outcome::send(conn, message)
    }

    fn on_offer_leadership(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::OfferLeadership, Reject::NotAuthenticated);
        };
        let Some(target) = self.account_for_group_profile(me, profile) else {
            return Outcome::reject(conn, Operation::OfferLeadership, Reject::NotInGroup);
        };
        let Some(mine) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::OfferLeadership, Reject::NoProfileSelected);
        };
        match self.groups.offer_leadership(me, target) {
            Ok(_) => {
                let mut outcome = Outcome::send(conn, Message::LeadershipOffered);
                for c in self.conns_for_account(target) {
                    outcome = outcome.with_send(c, Message::LeadershipOfferReceived { from: mine });
                }
                outcome
            }
            Err(e) => Outcome::reject(conn, Operation::OfferLeadership, group_reject(e)),
        }
    }

    fn on_respond_to_leadership(&mut self, conn: ConnId, accept: bool) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(
                conn,
                Operation::RespondToLeadership,
                Reject::NotAuthenticated,
            );
        };
        match self.groups.respond_to_leadership(me, accept) {
            Ok((group, from)) => {
                let mut outcome = Outcome::send(conn, Message::LeadershipAnswered);
                for c in self.conns_for_account(from) {
                    outcome =
                        outcome.with_send(c, Message::LeadershipResolved { accepted: accept });
                }
                if accept {
                    outcome = outcome
                        .with_event(Event::GroupRoleChanged {
                            group,
                            user: me,
                            role: GroupRole::Leader.code(),
                        })
                        .with_event(Event::GroupRoleChanged {
                            group,
                            user: from,
                            role: GroupRole::Recruiter.code(),
                        });
                    outcome = self.push_member_list(group, outcome);
                }
                outcome
            }
            Err(e) => Outcome::reject(conn, Operation::RespondToLeadership, group_reject(e)),
        }
    }

    fn on_leave_group(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::LeaveGroup, Reject::NotAuthenticated);
        };
        match self.groups.leave(me) {
            Ok(group) => {
                let mut outcome = Outcome::send(conn, Message::GroupLeft)
                    .with_send(conn, Message::GroupMemberList(Vec::new()))
                    .with_event(Event::GroupLeft { group, user: me });
                // The last member out closes the group, and storage has to
                // hear that as well as the departure.
                if self.groups.get(group).is_none() {
                    outcome = outcome.with_event(Event::GroupDisbanded { group, by: me });
                }
                // The group may have closed behind them, in which case there is
                // nobody left to tell.
                self.push_member_list(group, outcome)
            }
            Err(e) => Outcome::reject(conn, Operation::LeaveGroup, group_reject(e)),
        }
    }

    fn on_disband_group(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::DisbandGroup, Reject::NotAuthenticated);
        };
        // Everyone has to be collected before the group goes, including the
        // applicants: afterwards there is nothing left to ask who was in it.
        match self.groups.disband(me) {
            Ok((group, affected)) => {
                let mut outcome = Outcome::send(conn, Message::GroupDisbanded)
                    .with_event(Event::GroupDisbanded { group, by: me });
                for user in affected {
                    for c in self.conns_for_account(user) {
                        outcome = outcome.with_send(c, Message::GroupMemberList(Vec::new()));
                    }
                }
                outcome
            }
            Err(e) => Outcome::reject(conn, Operation::DisbandGroup, group_reject(e)),
        }
    }

    fn on_toggle_invite_permission(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(
                conn,
                Operation::ToggleInvitePermission,
                Reject::NotAuthenticated,
            );
        };
        let Some(target) = self.account_for_group_profile(me, profile) else {
            return Outcome::reject(conn, Operation::ToggleInvitePermission, Reject::NotInGroup);
        };
        match self.groups.toggle_invite_permission(me, target) {
            Ok((group, role)) => {
                let outcome = Outcome::send(conn, Message::InvitePermissionChanged).with_event(
                    Event::GroupRoleChanged {
                        group,
                        user: target,
                        role: role.code(),
                    },
                );
                self.push_member_list(group, outcome)
            }
            Err(e) => Outcome::reject(conn, Operation::ToggleInvitePermission, group_reject(e)),
        }
    }

    fn on_set_recruiting(&mut self, conn: ConnId, recruiting: u8, comment: String) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::SetRecruiting, Reject::NotAuthenticated);
        };
        match self.groups.set_recruiting(me, recruiting, comment) {
            Ok(group) => Outcome::send(conn, Message::RecruitingChanged)
                .with_event(self.group_details_event(group)),
            Err(e) => Outcome::reject(conn, Operation::SetRecruiting, group_reject(e)),
        }
    }

    /// A group's free text and recruiting state as they now stand.
    fn group_details_event(&self, group: GroupId) -> Event {
        let g = self.groups.get(group);
        Event::GroupDetailsChanged {
            group,
            name: None,
            comment: g.map(|g| g.comment.clone()).unwrap_or_default(),
            recruiting: g.map_or(0, |g| g.recruiting),
            recruit_comment: g.map(|g| g.recruit_comment.clone()).unwrap_or_default(),
        }
    }

    fn on_set_group_comment(&mut self, conn: ConnId, comment: String) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::SetGroupComment, Reject::NotAuthenticated);
        };
        match self.groups.set_comment(me, comment) {
            Ok(group) => Outcome::send(conn, Message::GroupCommentChanged)
                .with_event(self.group_details_event(group)),
            Err(e) => Outcome::reject(conn, Operation::SetGroupComment, group_reject(e)),
        }
    }

    /// Whether this room's match has to go through the server's relay.
    ///
    /// **Any one occupant is enough.** If either end cannot be reached directly
    /// then the pair cannot connect directly, whatever the other end's network
    /// looks like. Getting this backwards would leave exactly the players the
    /// feature exists for still unable to play.
    ///
    /// The World only decides. It cannot allocate a relay endpoint, because
    /// allocating one means binding a socket and the World does no I/O; the
    /// runtime substitutes the addresses on the way out. See
    /// `pes_world::model::PeerAddresses`.
    /// The host to relay through, or `None` when the room plays directly.
    ///
    /// Combines [`Self::room_is_relayed`] with the room's owner, because a relay
    /// leg runs between two named ends and "this room is relayed" on its own is
    /// not enough to build one. A room that has to be relayed but has no owner
    /// cannot be, so this reports `None` and the players are introduced directly,
    /// which is what would have happened without a relay at all.
    pub fn relay_host(&self, lobby: LobbyId, room: RoomId) -> Option<ProfileId> {
        if !self.room_is_relayed(lobby, room) {
            return None;
        }
        let owner = self.room_owner(lobby, room)?;
        self.profile_of(owner).map(|p| p.id)
    }

    pub fn room_is_relayed(&self, lobby: LobbyId, room: RoomId) -> bool {
        let Some(room) = self.lobby(lobby).and_then(|l| l.room(room)) else {
            return false;
        };
        let occupants: Vec<&Session> = room
            .occupants
            .iter()
            .filter_map(|c| self.sessions.get(c))
            .collect();
        if RelayPolicy::match_is_relayed(
            occupants
                .iter()
                .filter_map(|s| s.account.as_ref())
                .map(|a| a.relay),
        ) {
            return true;
        }
        self.relay_auto_by_nat_type
            && occupants
                .iter()
                .filter_map(|s| s.addresses.ntl.as_ref())
                .any(crate::model::NtlAddresses::client_would_reject_peer)
    }

    fn peer_records(&self, lobby: LobbyId, room: RoomId) -> Vec<PeerRecord> {
        let Some(detail) = self.room_detail(lobby, room) else {
            return Vec::new();
        };
        detail
            .occupants
            .iter()
            .filter_map(|o| {
                let conn = self
                    .lobby(lobby)?
                    .room(room)?
                    .occupants
                    .get(o.position as usize)?;
                let s = self.sessions.get(conn)?;
                Some(PeerRecord {
                    profile: o.profile,
                    addresses: s.addresses.clone(),
                    participant_slot: o.participant_slot,
                })
            })
            .collect()
    }
}

/// The captains and the other players a side assignment names.
///
/// With any leader flagged, the home captain is the flagged slot on the home
/// side and the away captain the flagged slot on the away side, wherever the
/// slots sit; every other present slot is an extra on its own side. With none
/// flagged, slots 0 and 1 are the captains, a second captain naming the first
/// one's side moved to the other, and slots 2 and 3 the extras.
fn side_captains(
    slots: &[SideAssignment],
) -> (Option<ProfileId>, Option<ProfileId>, Vec<(ProfileId, Side)>) {
    let present = |s: &&SideAssignment| s.profile.get() != 0;
    if slots.iter().filter(present).any(|s| s.leader) {
        let leader_on = |side| {
            slots
                .iter()
                .filter(present)
                .find(|s| s.leader && s.side == side)
                .map(|s| s.profile)
        };
        let (home, away) = (leader_on(Side::Home), leader_on(Side::Away));
        let extras = slots
            .iter()
            .filter(present)
            .filter(|s| Some(s.profile) != home && Some(s.profile) != away)
            .map(|s| (s.profile, s.side))
            .collect();
        return (home, away, extras);
    }
    let captains: Vec<&SideAssignment> = slots.iter().take(2).filter(present).collect();
    let mut sides: Vec<(ProfileId, Side)> = captains.iter().map(|s| (s.profile, s.side)).collect();
    if sides.len() == 2 && sides[0].1 == sides[1].1 {
        sides[1].1 = sides[0].1.other();
    }
    let pick = |side| sides.iter().find(|(_, s)| *s == side).map(|(p, _)| *p);
    let extras = slots
        .iter()
        .skip(2)
        .filter(present)
        .map(|s| (s.profile, s.side))
        .collect();
    (pick(Side::Home), pick(Side::Away), extras)
}

/// `MatchState::state` once a key-value-era result has been sent, so a second
/// end report (both players may send one) does not send it again.
const RESULT_SENT: u8 = u8::MAX;

/// Seconds between a room match's last player being back and the room
/// waiting again. CHOSEN: long enough for a PES 2017 client to have handled
/// its own `CMD_GET_ENTRY_GAME` answer, which it does within a few frames of
/// returning to the room; see [`World::returned_to_room`].
const RETURN_SETTLE_SECS: i64 = 2;
