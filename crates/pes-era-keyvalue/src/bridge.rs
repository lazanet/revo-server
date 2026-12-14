//! The key-value era on the same `World` the fixed-binary era uses.
//!
//! Everything before this answered from configuration: a command came in, a
//! reply went out, and no two connections knew about each other. That is enough
//! for the gate and gets a client to a lobby screen, and it is not a server.
//! This is where a command starts changing shared state and other players hear
//! about it.
//!
//! **It is the same `World`.** Not a second one shaped like it. A room in this
//! era is a room, a lobby is what this era calls a block, and the rules about who
//! may rename a room or who is in it are the rules the other era already has.
//! What differs is the wire format, which is what a title profile is for.
//!
//! # Watches, and why this needs the parked machinery
//!
//! The fixed-binary era broadcasts on a packet id the client recognises. This one
//! has a single id for everything, so an unsolicited message has to answer a
//! request the client left outstanding: it sends `CMD_WATCH_ROOMLIST` once and
//! the server answers that same request every time the room list changes.
//!
//! So a domain message has to be turned into a reply to whichever watch delivers
//! it, carrying **that connection's** `rqid` for that watch. [`watch_for`] is the
//! mapping, and `pes_runtime::parked` holds the numbers. Getting the number from
//! the wrong connection is the failure recorded in that module.
//!
//! # What is mapped, and what is not
//!
//! The path from a lobby to a room with people in it, plus chat. That is the
//! spine: it is what has to work before anything else is worth mapping, and it
//! exercises every piece of the machinery once.
//!
//! Not mapped: friends, groups, quick match, the match event pump. Each is a
//! table of names away rather than a design problem, now that the shape is here.
//! Commands this does not claim keep falling to the handlers behind it, so
//! nothing regressed by adding this.

use pes_proto::KvMessage;
use pes_runtime::parked::{Correlation, Parked};
use pes_world::command::{Message, Operation};
use pes_world::ids::wire_pid;
use pes_world::ids::{LobbyId, ProfileId, RoomId};
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::service::{ContextHandler, Fidelity, SharedRender};

/// The `rqid` a message carries when its recipient has no watch armed for it.
///
/// Zero, which the client handles without incident, where echoing another
/// connection's number dropped its lobby
/// connection. See `pes_runtime::parked`.
pub const UNSOLICITED: Correlation = 0;

/// Commands this bridge routes to the World.
///
/// Ordered as a client sends them. Everything else falls through to the handlers
/// behind this one.
pub const BRIDGED: &[&str] = &[
    "CMD_LOGIN",
    "CMD_SET_CURRENTPLAYER",
    "CMD_GET_BLOCKLIST",
    "CMD_JOIN_BLOCK",
    "CMD_GET_ROOMLIST",
    // Only with list watches; see `WorldBridge::with_list_watches`.
    "CMD_REQWATCHL_ROOMLIST",
    "CMD_REQWATCHL_COMMU_ROOMLIST",
    "CMD_REQWATCHL_BLOCKPLAYERLIST",
    "CMD_ENTRY_GAME",
    // PES 2013's quick match; see `crate::pes2013_quickmatch`.
    "MSG_QUICK_REQ_MATCHING_START_NTL",
    "MSG_QUICK_MATCH_MEMBER_REPLY_NTL",
    "MSG_QUICK_ACCEPT_MATCH_OFFER_NTL",
    "CMD_CANCEL_STARTQUICKMATCH_NTL",
    // PES 2010 to PES 2012's spelling of the same cancel, accepted on every
    // text key-value profile because a shared port can serve those titles as
    // PES 2013.
    "CMD_CANCEL_STARTQUICKMATCH",
    "CMD_CREATEJOIN_ROOM",
    "CMD_JOIN_ROOM",
    "CMD_LEAVE_ROOM",
    "CMD_CHANGE_ROOMNAME",
    // PES 2013 only; see `WorldBridge::with_list_watches`.
    "CMD_KICK_ROOMMEMBER",
    "CMD_GET_LOBBYLIST",
    "CMD_SEND_TEXTCHAT",
    "CMD_GET_IPANDPORT",
    "CMD_REQWATCHL_ROOMPLAYERLIST_NTL",
    "CMD_CREATE_PLAYER",
    // --- Routed from here on, and the reason the catalog could refuse them ---
    //
    // `crate::catalog` refuses a mutation nobody has mapped, and it is right to:
    // answering `CMD_DEL_FRIEND` with success removes the friend from the
    // client's own list and nowhere else, so they are back at the next login
    // with nothing to explain it. That argument is about a command that reaches
    // no state. Once one reaches the World, success is a report and not a claim,
    // and the World's event reaches a database through `pes_storage`.
    //
    // So the commands below moved from "refused by a rule" to "done", and what
    // qualified each was that the World already models it. Nothing here is a new
    // domain concept.
    "CMD_GET_FRIENDLIST",
    "CMD_GET_BLACKLIST",
    "CMD_SEND_FRIENDREQ",
    "CMD_REPLY_FRIENDREQ",
    "CMD_DEL_FRIENDREQ",
    "CMD_DEL_FRIEND",
    "CMD_ADD_BLACKLIST",
    "CMD_DEL_BLACKLIST",
    "CMD_SEARCH_PLAYER",
    // The player reading back its own record, and the list it picks from. The
    // account context answers the list from its own store and is not in this
    // chain, so routing it here does not disturb that; what it fixes is the
    // menu, where the post-registration screen also owns the command and the
    // catalog would answer it with an empty success carrying no `player_count`.
    "CMD_GET_PLAYERINFO",
    "CMD_GET_PLAYERLIST",
    "CMD_GET_SHORTMAILLIST",
    "CMD_DEL_PLAYER",
    // PES 2013 only; see `crate::pes2013_social`.
    "CMD_SET_MATCHREJECTPID",
    "CMD_GET_MATCHREJECTLIST",
    "CMD_SEND_SHORTMAIL",
    "CMD_GET_SENDSHORTMAILLIST",
    "CMD_GET_SHORTMAIL",
    "CMD_GET_SENDSHORTMAIL",
    "CMD_DEL_SHORTMAIL",
    "CMD_DEL_SENDSHORTMAIL",
    // This era's communities are the World's groups: one model, two names.
    "CMD_CREATE_COMMU",
    "CMD_JOIN_COMMU",
    "CMD_WITHDRAW_COMMU",
    "CMD_DEL_COMMU",
    "CMD_DEL_COMMU_MEMBER",
    "CMD_GET_COMMU_MEMBERLIST",
    "CMD_GET_COMMU_INFO",
    "CMD_GET_JOINEDCOMMULIST",
    // A player's match record and the ranking, answered from what the World
    // counted as matches ended. Routed only for PES 2013, whose replies were
    // read from its client; see `WorldBridge::with_match_records`.
    "CMD_GET_GAMERESULTS",
    "CMD_GET_LASTLOGINMATCHESRESULT",
    "CMD_GET_NORMALEND_RATE",
    "CMD_GET_RANKING",
    // The Quick Match menu's data panel; see `crate::match_records::quick_match_numbers`.
    "CMD_GET_QUICKMATCHNUMBERS",
];

/// Commands this era sends that the World models and this bridge still does not
/// route, with the reason for each.
///
/// Here rather than in a commit message, because "why is this not wired" is the
/// question that gets asked of a list like [`BRIDGED`], and answering it once is
/// cheaper than rediscovering it.
///
/// - `CMD_JOIN_LOBBY` and `CMD_LEAVE_LOBBY`, and `CMD_GET_LOBBYLIST` before
///   PES 2013. This generation has three levels - block, lobby, room - and
///   the World has two. `block` is already mapped onto the World's lobby, so
///   mapping this era's lobby there too would put two different things in one
///   place and send a client into a room it did not ask for. Wiring these wants
///   a third level in the domain. PES 2013's lobby list is answered from the
///   World's blocks, counted as the one lobby that generation offers (see
///   `crate::pes2013_menu::default_lobbies`); its leave is a side effect below.
/// - `CMD_SET_PLAYERPROFILE`. The World's `SetComment` answers with no message,
///   so a routed request would never be replied to. See [`answers_any`]. The
///   menu answers it, and the profile still reaches the World, as a side
///   effect that stores it: see [`WorldBridge::world_side_effect`].
/// - `CMD_GET_FRIENDREQ` and `CMD_GET_FRIEND_PES_INFO`. PES 2013 names neither
///   in any request it builds: the first appears only in its command-kind and
///   error tables, and the second only in the session module's name table,
///   whose slot for it no state reaches (`docs/pes2013-live-commands.md`).
///   There is no reply parser to read a shape from, and PES 2013's friend
///   list already carries outstanding requests as entry states.
/// - `CMD_JOIN_INVITEDSESSION`. Reached only from a console invitation event
///   that nothing on PC raises, and `CMD_WATCH_INVITATION` is never registered
///   (same document). The session rooms it would join are the World's
///   (`crate::pes2013_session`), joined on PC by `CMD_JOIN_SESSION`.
/// - `CMD_START_QUICKMATCH_NTL` and its cancel and poll. The World has a
///   matchmaker and so does `crate::matchmaking`, which `crate::menu` already
///   answers these from. Two queues for one client is worse than either.
/// - The in-match commands (`CMD_ADD_SCORE`, `CMD_SET_GAMESIDE`,
///   `CMD_CHANGE_GAMEPHASE` and the rest). The World models them, but nothing
///   has yet seen this era send one, so the request fields are unread and a
///   mapping would be invented rather than derived.
pub const NOT_BRIDGED_YET: &[&str] = &[
    "CMD_JOIN_LOBBY",
    "CMD_LEAVE_LOBBY",
    "CMD_SET_PLAYERPROFILE",
    "CMD_START_QUICKMATCH_NTL",
    "CMD_GET_FRIENDREQ",
    "CMD_GET_FRIEND_PES_INFO",
    "CMD_JOIN_INVITEDSESSION",
];

/// Watches this bridge can deliver on.
pub const DELIVERABLE: &[&str] = &[
    "CMD_WATCH_ROOMLIST",
    "CMD_WATCH_BLOCK_PLAYERLIST",
    "CMD_WATCH_ROOMPLAYERLIST",
    "CMD_WATCH_TEXTCHAT",
];

/// Which of a connection's outstanding requests a message answers.
///
/// **Every reply in this era answers a request**, which is the thing that took a
/// second attempt to get right. The obvious half is a watch: a client arms
/// `CMD_WATCH_TEXTCHAT` once and every chat message answers that same request.
/// The other half is ordinary: a reply to `CMD_JOIN_BLOCK` answers the
/// `CMD_JOIN_BLOCK` the client just sent, and has to carry that request's number
/// rather than zero.
///
/// So there is one mechanism and not two. Every request a client sends is
/// remembered under its own name, and this says which name a given message is
/// answering. The difference between a watch and an ordinary request is only how
/// long the entry lives.
///
/// A wrong entry here sends an update to a request the client is not waiting on
/// under that number, which is the failure `pes_runtime::parked` documents.
pub fn answers(message: &Message) -> Option<&'static str> {
    answers_any(message).first().copied()
}

/// Every command a message could be answering.
///
/// One message, several possible requests: `Message::FriendList` is the reply to
/// `CMD_GET_FRIENDLIST` and to `CMD_GET_BLACKLIST` alike, because the World
/// keeps one social list with a `blocked` flag on each entry and this era asks
/// for the two halves separately. Which one it is answering is not a property of
/// the message; it is whichever of them this connection has outstanding.
///
/// So the list is ordered by preference and the correlation walks it. A single
/// name could not express this, and mapping `FriendList` to one of the two would
/// have left the other parked forever.
pub fn answers_any(message: &Message) -> &'static [&'static str] {
    match message {
        // Watches: armed once, answered many times.
        Message::ChatPosted(_) => &["CMD_WATCH_TEXTCHAT"],
        Message::RoomUpdated(_) => &["CMD_REQWATCHL_ROOMLIST", "CMD_WATCH_ROOMLIST"],
        Message::LobbyOccupantArrived { .. } | Message::LobbyOccupantLeft { .. } => &[
            "CMD_REQWATCHL_BLOCKPLAYERLIST",
            "CMD_WATCH_BLOCK_PLAYERLIST",
        ],
        Message::RoomOccupantArrived { .. } | Message::RoomOccupantLeft { .. } => {
            &["CMD_REQWATCHL_ROOMLIST", "CMD_WATCH_ROOMPLAYERLIST"]
        }
        Message::NoticeReceived { .. } => &["CMD_WATCH_NOTICE"],
        Message::MatchResult { .. } => &["CMD_WATCH_GAMEADDPOINT", "CMD_GET_GAMEADDPOINT"],
        Message::OpponentGaveUp => &["CMD_WATCH_GIVEUP"],
        // Ordinary replies, each answering the request that caused it.
        Message::LoggedIn { .. } => &["CMD_LOGIN"],
        Message::ProfileSelected { .. } | Message::LobbyProfileSelected(_) => {
            &["CMD_SET_CURRENTPLAYER"]
        }
        Message::LobbyList(_) => &["CMD_GET_BLOCKLIST"],
        Message::LobbyJoined { .. } => &["CMD_JOIN_BLOCK"],
        Message::RoomList(_) => &[
            "CMD_REQWATCHL_ROOMLIST",
            "CMD_REQWATCHL_COMMU_ROOMLIST",
            "CMD_GET_ROOMLIST",
            "MSG_REQROOMLIST",
        ],
        Message::RoomJoined { .. } => &["CMD_CREATEJOIN_ROOM", "CMD_JOIN_ROOM"],
        Message::RoomLeft { .. } => &["CMD_LEAVE_ROOM"],
        Message::PeerLocation { .. } => &["CMD_GET_IPANDPORT"],
        Message::PeerAddresses { .. } => &[
            "CMD_REQWATCHL_ROOMPLAYERLIST_NTL",
            "CMD_REQWATCHL_ROOMPLAYERLIST",
            "MSG_REQRMEMBERLIST",
        ],
        Message::ParticipationAcknowledged { .. } => &["CMD_ENTRY_GAME"],
        Message::KickedFromRoom { .. } => &["CMD_KICK_ROOMMEMBER"],
        // A SENDRECV (READ, the kinds table `0x15e12b8`): the handle takes a
        // reply only under its own `rqid`, and one sent under 0 timed out into
        // "Establishing communications" and then "Unable to connect." with
        // nothing more on the wire (OBSERVED 2026-10-06).
        Message::QuickMatchCancelled => &[
            "CMD_CANCEL_STARTQUICKMATCH_NTL",
            "CMD_CANCEL_STARTQUICKMATCH",
        ],
        Message::LobbyUserList { .. } => &[
            "CMD_REQWATCHL_BLOCKPLAYERLIST",
            "CMD_WATCH_BLOCK_PLAYERLIST",
            "MSG_REQBLOCKPLAYERLIST",
        ],

        // --- Routed to the World rather than answered from configuration ---
        //
        // One social list in the World, asked for in two halves here: an entry
        // carries a `blocked` flag and this era has a command per half. Which
        // one a list is answering is whichever the connection has outstanding,
        // which is why this function returns a set.
        Message::FriendList(_) => &["CMD_GET_FRIENDLIST", "CMD_GET_BLACKLIST"],
        Message::FriendRequestSent | Message::FriendRequestFailed { .. } => &["CMD_SEND_FRIENDREQ"],
        Message::FriendRequestReceived { .. } => &["CMD_WATCH_FRIENDREQ"],
        Message::FriendRequestAnswered | Message::FriendRequestAccepted => &["CMD_REPLY_FRIENDREQ"],
        Message::FriendRequestCancelled => &["CMD_DEL_FRIENDREQ"],
        Message::FriendRemoved { .. } => &["CMD_DEL_FRIEND"],
        Message::PlayerBlocked => &["CMD_ADD_BLACKLIST"],
        Message::PlayerUnblocked => &["CMD_DEL_BLACKLIST"],
        Message::PlayerSearchResults(_) => &["CMD_SEARCH_PLAYER"],
        Message::ProfileDetail(_) => &["CMD_GET_PLAYERINFO"],
        Message::PlayerRecord(record) => match record.view {
            pes_world::records::RecordView::MatchResults => &["CMD_GET_GAMERESULTS"],
            pes_world::records::RecordView::LastLogin => &["CMD_GET_LASTLOGINMATCHESRESULT"],
            pes_world::records::RecordView::FinishRate => &["CMD_GET_NORMALEND_RATE"],
            pes_world::records::RecordView::Profile => &["CMD_GET_PLAYERINFO"],
            pes_world::records::RecordView::BeginnerRating => &["CMD_GET_BEGINNERRATING"],
        },
        Message::Ranking(_) => &["CMD_GET_RANKING"],
        Message::QuickMatchNumbers(_) => &["CMD_GET_QUICKMATCHNUMBERS"],
        Message::ProfileList(_) => &["CMD_GET_PLAYERLIST"],
        Message::InboxList(_) => &["CMD_GET_SHORTMAILLIST"],
        Message::SocialOverview { .. } => &["CMD_GET_FRIENDLIST"],
        Message::MatchRejectsUpdated { .. } => &["CMD_SET_MATCHREJECTPID"],
        Message::MatchRejectList { .. } => &["CMD_GET_MATCHREJECTLIST"],
        Message::MailSent { .. } => &["CMD_SEND_SHORTMAIL"],
        Message::MailReceived(_) => &["CMD_WATCH_SHORTMAIL"],
        Message::MailList {
            folder: pes_world::model::MailFolder::Inbox,
            ..
        } => &["CMD_GET_SHORTMAILLIST"],
        Message::MailList {
            folder: pes_world::model::MailFolder::Sent,
            ..
        } => &["CMD_GET_SENDSHORTMAILLIST"],
        Message::MailDetail {
            folder: pes_world::model::MailFolder::Inbox,
            ..
        } => &["CMD_GET_SHORTMAIL"],
        Message::MailDetail {
            folder: pes_world::model::MailFolder::Sent,
            ..
        } => &["CMD_GET_SENDSHORTMAIL"],
        Message::MailDeleted {
            folder: pes_world::model::MailFolder::Inbox,
        } => &["CMD_DEL_SHORTMAIL"],
        Message::MailDeleted {
            folder: pes_world::model::MailFolder::Sent,
        } => &["CMD_DEL_SENDSHORTMAIL"],
        Message::ProfileCreated { .. } => &["CMD_CREATE_PLAYER"],
        Message::ProfileDeleted { .. } => &["CMD_DEL_PLAYER"],
        // Communities, which is this era's name for the World's groups.
        Message::GroupCreated { .. } => &["CMD_CREATE_COMMU"],
        Message::GroupApplied => &["CMD_JOIN_COMMU"],
        Message::GroupLeft => &["CMD_WITHDRAW_COMMU"],
        Message::GroupDisbanded => &["CMD_DEL_COMMU"],
        Message::GroupMemberList(_) => &["CMD_GET_COMMU_MEMBERLIST"],
        Message::GroupInfo(_) => &["CMD_GET_COMMU_INFO"],
        Message::GroupMemberKicked => &["CMD_DEL_COMMU_MEMBER"],
        Message::GroupSearchResults(_) => &["CMD_GET_JOINEDCOMMULIST"],

        // A refusal answers whatever was refused, and a bare acceptance
        // whatever was accepted.
        Message::Rejected {
            operation: Operation::ListRooms,
            ..
        } => &[
            "CMD_REQWATCHL_ROOMLIST",
            "CMD_REQWATCHL_COMMU_ROOMLIST",
            "CMD_GET_ROOMLIST",
        ],
        Message::Rejected {
            operation: Operation::CancelQuickMatch,
            ..
        } => &[
            "CMD_CANCEL_STARTQUICKMATCH_NTL",
            "CMD_CANCEL_STARTQUICKMATCH",
        ],
        Message::Rejected { operation, .. } | Message::Accepted { operation } => {
            match command_of(*operation) {
                Some(c) => std::slice::from_ref(c),
                None => &[],
            }
        }
        _ => &[],
    }
}

/// Whether a message with several candidate commands answers the newest
/// outstanding one, as opposed to the first in [`answers_any`]'s order.
///
/// CHOSEN. Ordinary requests stay parked after they are answered (the parked
/// map is read-only while a reply is rendered, and one rendered body is shared
/// across recipients), so a connection can hold an old `CMD_GET_FRIENDLIST`
/// from login next to a fresh `CMD_GET_BLACKLIST`. First-wins then stamps the
/// black list reply with the login's `rqid`; no handle waits on it and the
/// client's scene never advances. A client numbers its requests upward, so for
/// a reply the highest parked `rqid` among the candidates is the request just
/// sent. This applies to every title that uses this bridge.
///
/// Only sets of one-shot requests. Where a candidate is a watch
/// (`CMD_WATCH_*`, `CMD_REQWATCHL_*`), a push is answered under the watch's
/// own old `rqid`, which newest-wins would redirect to an unrelated later
/// request, so those sets (room and lobby lists, occupants, results) keep the
/// preference order. A title arms one name of each set, and re-arming replaces
/// the entry, so first-wins is correct there.
fn answered_by_newest(message: &Message) -> bool {
    matches!(
        message,
        Message::FriendList(_)
            | Message::RoomJoined { .. }
            | Message::PeerAddresses { .. }
            | Message::QuickMatchCancelled
    )
}

/// Kept for the room-list case, where one message can be either.
#[deprecated(note = "use `answers`, which covers ordinary replies as well")]
pub fn watch_for(message: &Message) -> Option<&'static str> {
    answers(message).filter(|c| crate::catalog::is_watch(c))
}

/// Maps this era's commands onto the World.
/// Where a login's profile list comes from.
///
/// Without one, a login can only invent a profile from the name the client
/// sent. That is enough until the client creates a player: PES 2013 creates it
/// on the account connection, disconnects, reconnects to the menu, and then
/// asks for that player by the id it was given. An invented list does not
/// contain it, the World cannot resolve it, and the client is refused its own
/// record.
///
/// A trait rather than a storage handle, because neither this bridge nor the
/// catalog should know what a database is. See `pes_server::durability` for
/// what implements it.
pub trait ProfileStore: Send + Sync + std::fmt::Debug {
    /// Every profile the account owns, in slot order. Empty is a real answer:
    /// it means the account has not created a player yet.
    fn profiles_of(&self, user: pes_world::ids::UserId) -> Vec<pes_world::model::Profile>;

    /// Record `name` as the login that owns `user` unless one is recorded
    /// already, and say whether `name` owns it now: `Some(true)` for the
    /// first name or the same one again, `Some(false)` for a different name,
    /// `None` when the store keeps no names.
    ///
    /// The seam that makes [`claim_account`] outlive the process: without it
    /// two names whose [`stable_id`] collides are told apart only while the
    /// server that saw the first one keeps running. It has to be one
    /// insert-if-absent, not a read followed by a write, or two connections
    /// logging in at once under colliding names could both be told yes.
    fn claim_name(&self, _user: pes_world::ids::UserId, _name: &str) -> Option<bool> {
        None
    }
}

/// The profiles a login should report, from the store when there is one.
///
/// Falls back to a single profile derived from the name, which is what this
/// era did everywhere before a store existed and what a deployment with no
/// storage still gets.
pub fn profiles_for_login(
    store: Option<&std::sync::Arc<dyn ProfileStore>>,
    id: u32,
    name: &str,
) -> Vec<pes_world::model::Profile> {
    let user = pes_world::ids::UserId(id);
    match store {
        Some(store) => store.profiles_of(user),
        None => vec![pes_world::model::Profile::new(
            ProfileId(id as i32),
            user,
            pes_world::model::Name::new(name),
        )],
    }
}

#[derive(Clone)]
pub struct WorldBridge {
    enabled: bool,
    /// Whether this title's login is the handshake rather than `CMD_LOGIN`.
    /// See [`WorldBridge::with_handshake_login`].
    handshake_login: bool,
    /// Whether this title's lobby and room lists are list watches. See
    /// [`WorldBridge::with_list_watches`].
    list_watches: bool,
    /// Whether this title reads PES 2010's spellings. See
    /// [`WorldBridge::with_pes2010`].
    pes2010: bool,
    /// The session limits to send instead of the title's default; see
    /// [`WorldBridge::with_session_limits`].
    limits_override: Option<crate::menu::SessionLimits>,
    /// PES 2011's spellings where they differ from PES 2013's; see
    /// [`WorldBridge::with_pes2011`].
    pes2011: bool,
    /// PES 2012: PES 2011's dialect plus the extra member fields its notice
    /// reader takes; see [`WorldBridge::with_pes2012`].
    pes2012: bool,
    profiles: Option<std::sync::Arc<dyn ProfileStore>>,
    /// What this connection's client said it is running, once its handshake
    /// has been seen. See [`crate::handshake::ClientVersions`].
    versions: Option<crate::handshake::SharedVersions>,
    /// The connection this chain serves, for the handlers behind this one.
    /// See [`OwnConnection`].
    own: OwnConnection,
    /// What players saved with `CMD_SET_PLAYERPROFILE`, laid over the
    /// `CMD_GET_PLAYERINFO` this renders. See [`crate::player_profile`].
    player_profiles: crate::player_profile::PlayerProfiles,
    /// Where PES 2013 Master League clubs are kept, for the club fields of
    /// `CMD_GET_PLAYERINFO`. See [`WorldBridge::with_ml_clubs`].
    ml_clubs: Option<crate::player_settings::PlayerSettings>,
    /// Whether the match record reads are routed. See
    /// [`WorldBridge::with_match_records`].
    match_records: bool,
    /// What `CMD_LOGIN`'s `loginid_password` is checked against. See
    /// [`crate::konami_login`].
    konami: Option<crate::konami_login::KonamiLogins>,
}

/// The connection a per-connection chain serves.
///
/// A handler's `answer` is not told which connection asked, and the World's
/// replies are rendered by the dispatcher's copy of the chain, not the
/// connection's own. So a handler that needs to know whose request it is
/// answering shares one of these with the bridge in front of it, which learns
/// the id from the first request it maps, and asks [`selected_profile`] who
/// that connection is playing as.
///
/// Compared as always equal, because it is state, not configuration, the same
/// as `crate::account::ConnectionIdentity`.
#[derive(Debug, Clone, Default)]
pub struct OwnConnection(std::sync::Arc<std::sync::Mutex<Option<ConnId>>>);

impl OwnConnection {
    pub fn set(&self, conn: ConnId) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(conn);
    }

    pub fn get(&self) -> Option<ConnId> {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The profile this connection selected, once the World has said which.
    pub fn player(&self) -> Option<ProfileId> {
        selected_profile(self.get()?)
    }
}

impl PartialEq for OwnConnection {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for OwnConnection {}

/// Where a handler that is not told its connection learns which player the
/// connection is, so a request's own `pid` never decides whose state it
/// touches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnPlayer {
    /// PES 2013: the profile the World says this connection selected.
    Selected(OwnConnection),
    /// PES 2017 and 2021: the player id the connection's login was admitted
    /// under. See [`crate::account::ConnectionIdentity::pid`].
    Admitted(crate::account::ConnectionIdentity),
}

impl OwnPlayer {
    pub fn pid(&self) -> Option<i64> {
        match self {
            OwnPlayer::Selected(own) => own.player().map(|p| wire_pid(p.0)),
            OwnPlayer::Admitted(identity) => identity.pid(),
        }
    }
}

/// The profile a connection selected, as the World's reply to its
/// `CMD_SET_CURRENTPLAYER` said.
///
/// Recorded when that reply is rendered for the connection, so only a title
/// whose replies are rendered per connection records it: PES 2013, the one
/// with list watches. `None` before the selection, and for any other title.
/// Record `profile` as `conn`'s selection, as rendering its selection reply
/// does. For tests of handlers that act for the selected player.
#[cfg(test)]
pub(crate) fn note_selected(conn: ConnId, profile: ProfileId) {
    client_views()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(conn)
        .or_default()
        .selected = Some(profile);
}

pub fn selected_profile(conn: ConnId) -> Option<ProfileId> {
    client_views()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&conn)?
        .selected
}

/// Names of the profiles selected on any connection since the process
/// started, by pid.
///
/// Recorded here because the bridge renders the selection itself, and the
/// chain renders a World message through the first handler that answers it
/// (`crate::service`), so a handler behind the bridge never sees the
/// selection. Same scope as [`selected_profile`]: PES 2013.
fn selected_names() -> std::sync::MutexGuard<'static, std::collections::HashMap<i64, String>> {
    static NAMES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<i64, String>>> =
        std::sync::OnceLock::new();
    NAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn remember_name(profile: ProfileId, name: &str) {
    if !name.is_empty() {
        selected_names().insert(wire_pid(profile.0), name.to_string());
    }
}

/// The name `pid` was selected under on any connection since the process
/// started. See [`selected_names`].
pub fn selected_name(pid: i64) -> Option<String> {
    selected_names().get(&pid).cloned()
}

impl std::fmt::Debug for WorldBridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldBridge")
            .field("enabled", &self.enabled)
            .field("handshake_login", &self.handshake_login)
            .field("list_watches", &self.list_watches)
            .field("match_records", &self.match_records)
            .field("profiles", &self.profiles.is_some())
            .finish()
    }
}

impl Default for WorldBridge {
    fn default() -> Self {
        Self {
            enabled: true,
            handshake_login: false,
            list_watches: false,
            pes2010: false,
            limits_override: None,
            pes2011: false,
            pes2012: false,
            profiles: None,
            versions: None,
            own: OwnConnection::default(),
            player_profiles: Default::default(),
            ml_clubs: None,
            match_records: false,
            konami: None,
        }
    }
}

impl WorldBridge {
    /// A bridge that claims nothing.
    ///
    /// For a deployment with no World behind it, where every command should be
    /// answered from configuration by the handlers behind this one. Keeping it as
    /// a state of the bridge rather than a different chain means the two
    /// deployments differ by one value instead of by a type.
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            handshake_login: false,
            list_watches: false,
            pes2010: false,
            limits_override: None,
            pes2011: false,
            pes2012: false,
            profiles: None,
            versions: None,
            own: OwnConnection::default(),
            player_profiles: Default::default(),
            ml_clubs: None,
            match_records: false,
            konami: None,
        }
    }

    /// Check `CMD_LOGIN` against the Konami ID check before it. See
    /// [`crate::konami_login`].
    pub fn with_konami_logins(mut self, logins: crate::konami_login::KonamiLogins) -> Self {
        self.konami = Some(logins);
        self
    }

    /// Tell the handlers sharing `own` which connection this chain serves.
    pub fn with_connection(mut self, own: OwnConnection) -> Self {
        self.own = own;
        self
    }

    /// Lay what players saved with `CMD_SET_PLAYERPROFILE` over the player
    /// info this renders.
    pub fn with_player_profiles(mut self, store: crate::player_profile::PlayerProfiles) -> Self {
        self.player_profiles = store;
        self
    }

    /// Name each PES 2013 player's Master League club, from the store
    /// `crate::pes2013_ml` keeps it in, in the player info this renders.
    pub fn with_ml_clubs(mut self, store: crate::player_settings::PlayerSettings) -> Self {
        self.ml_clubs = Some(store);
        self
    }

    /// Read the account's profiles from this store rather than inventing one.
    pub fn with_profiles(mut self, store: std::sync::Arc<dyn ProfileStore>) -> Self {
        self.profiles = Some(store);
        self
    }

    /// Echo this connection's reported versions rather than inventing any.
    pub fn with_versions(mut self, versions: crate::handshake::SharedVersions) -> Self {
        self.versions = Some(versions);
        self
    }

    /// This era logs in with the handshake, so nothing here answers the login.
    ///
    /// PES 2010 to PES 2013 authenticate with `MSG_REQAUTH` and never send
    /// `CMD_LOGIN`. The catalog handler routes that request and renders the two
    /// frames it is answered with, and this bridge sits in front of it in the
    /// chain, so it has to decline the message or its own `CMD_LOGIN` reply wins
    /// and the client is told the wrong thing. A retail PES 2013 answered
    /// `msg="CMD_LOGIN"` to `MSG_REQAUTH` with heartbeats it then refused.
    pub const fn with_handshake_login(mut self) -> Self {
        self.handshake_login = true;
        self
    }

    /// This title asks for its lobby and room lists as list watches.
    ///
    /// PES 2013 sends `CMD_REQWATCHL_BLOCKPLAYERLIST` and
    /// `CMD_REQWATCHL_ROOMLIST` (observed) where the older vocabulary this
    /// bridge was written against has `CMD_WATCH_BLOCK_PLAYERLIST` and
    /// `CMD_GET_ROOMLIST`, and its parsers want the shapes in
    /// [`crate::pes2013_lists`]. PES 2010 to 2012 have not been read, so they
    /// keep the older path until one is.
    pub const fn with_list_watches(mut self) -> Self {
        self.list_watches = true;
        self
    }

    /// Send these session limits in place of the title's default, for a title
    /// whose usable teams are not PES 2013's.
    pub fn with_session_limits(mut self, limits: crate::menu::SessionLimits) -> Self {
        self.limits_override = Some(limits);
        self
    }

    /// This title is PES 2010, whose lobby asks for its block player and room
    /// lists with `MSG_REQBLOCKPLAYERLIST` and `MSG_REQROOMLIST` (OBSERVED)
    /// and reads them in its own spelling. See [`crate::pes2010`].
    /// This title is PES 2011: PES 2013's watch lists with its own room member
    /// list (`CMD_REQWATCHL_ROOMPLAYERLIST`, READ at 0x6407b0). See
    /// [`crate::pes2011`].
    pub const fn with_pes2011(mut self) -> Self {
        self.pes2011 = true;
        self
    }

    /// The four `CMD_SET_CURRENTPLAYER` keys only PES 2012's reply table lists
    /// (READ, 0x53ed70). Its table reader (0xd3a680) fails the whole reply when
    /// any entry is absent, and the usable-team list is stored only after it
    /// succeeds. Types are the table's: `first_login` text, the two averages
    /// 32-bit numbers, `mcount10flg` a byte. Values are CHOSEN (zero, `NO`).
    fn add_pes2012_session_keys(&self, reply: &mut KvMessage) {
        if self.pes2012 {
            reply.set_text("first_login", "NO");
            reply.set_num("avg_max_combination", 0);
            reply.set_num("avg_total_combination", 0);
            reply.set_num("mcount10flg", 0);
        }
    }

    /// This title is PES 2012: PES 2011's dialect (`with_pes2011` is implied)
    /// and a quick match member notice with the extra fields its reader
    /// declares (READ, 0x1105b90 in a `dump_image`). See
    /// [`crate::pes2011::quick::member_notice_2012`].
    pub const fn with_pes2012(mut self) -> Self {
        self.pes2011 = true;
        self.pes2012 = true;
        self
    }

    pub const fn with_pes2010(mut self) -> Self {
        self.pes2010 = true;
        self
    }

    /// Answer this title's match record reads from the World:
    /// `CMD_GET_GAMERESULTS`, `CMD_GET_LASTLOGINMATCHESRESULT`,
    /// `CMD_GET_NORMALEND_RATE` and `CMD_GET_RANKING`.
    ///
    /// PES 2013 only, on the menu and the account context alike (it asks for
    /// the last-login numbers on both). The replies were read from its client
    /// (see [`crate::match_records`]); PES 2010 to 2012 have not been read, and
    /// keep the configured answers behind this bridge.
    pub const fn with_match_records(mut self) -> Self {
        self.match_records = true;
        self
    }
}

impl WorldBridge {
    /// PES 2010's renderings, where they differ; `None` falls through to the
    /// shared ones. See [`crate::pes2010`].
    fn render_pes2010(&self, conn: Option<ConnId>, message: &Message) -> Option<Vec<KvMessage>> {
        let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
        let mut scratch = ClientView::default();
        let view = match conn {
            Some(conn) => views.entry(conn).or_default(),
            None => &mut scratch,
        };
        Some(match message {
            Message::ProfileSelected { profile, name, .. } => {
                view.selected = Some(*profile);
                remember_name(*profile, name.as_str());
                return None;
            }
            Message::LobbyProfileSelected(profile) => {
                view.selected = Some(profile.id);
                remember_name(profile.id, profile.name.as_str());
                return None;
            }
            Message::LobbyUserList { users, seated } => {
                crate::pes2010::block_player_list(users, seated)
            }
            Message::QuickMatchSearching => vec![crate::pes2010::quick::start_res()],
            Message::Rejected {
                operation: Operation::QuickMatch,
                ..
            } => {
                let mut reply = crate::pes2010::quick::start_res();
                reply.set_text(envelope::RESULT, ResultCode::Refused.as_str());
                vec![reply]
            }
            Message::Rejected {
                operation: Operation::AcceptQuickMatch,
                ..
            } => {
                let mut reply = crate::pes2010::quick::accept_res(0);
                reply.set_text(envelope::RESULT, ResultCode::Refused.as_str());
                vec![reply]
            }
            Message::QuickMatchFound { .. } => Vec::new(),
            Message::QuickMatchPaired { room, members } => {
                view.quick_match = Some((*room, crate::pes2013_quickmatch::notice_pids(members)));
                vec![crate::pes2010::quick::member_notice(members)]
            }
            Message::QuickMatchRoom { room, .. } => {
                let mut reply = crate::pes2010::quick::matching_res();
                if room.is_none() {
                    reply.set_text(envelope::RESULT, ResultCode::Refused.as_str());
                }
                vec![reply]
            }
            Message::QuickMatchCancelled => {
                view.quick_match = None;
                vec![named("CMD_CANCEL_STARTQUICKMATCH", ResultCode::NoErr)]
            }
            Message::RoomJoined { room, .. }
                if view.quick_match.as_ref().is_some_and(|(r, _)| r == room) =>
            {
                view.room = Some(*room);
                let (_, pids) = view.quick_match.take().unwrap_or_default();
                vec![crate::pes2010::quick::accept_res(pids.len())]
            }
            // The joiner's reply names the room's owner and its addresses,
            // which the room-joined message does not carry: it waits for the
            // member addresses the World sends right after.
            Message::RoomJoined { room, .. } if view.room_request == "CMD_JOIN_ROOM" => {
                view.pending_join = Some(*room);
                Vec::new()
            }
            // The entrant alone to those already in, the whole list to the
            // entrant and to anyone who asked.
            Message::PeerAddresses {
                peers,
                arrived: Some(entrant),
                ..
            } => crate::pes2010::room_in_notice(peers, *entrant)
                .into_iter()
                .collect(),
            Message::PeerAddresses {
                peers,
                arrived: None,
                ..
            } => {
                let mut out = Vec::new();
                if let Some(joined) = view.pending_join.take() {
                    let owner = peers
                        .first()
                        .map(|p| (p, selected_name(wire_pid(p.profile.0)).unwrap_or_default()));
                    out.push(crate::pes2010::join_room_reply(
                        joined,
                        owner,
                        view.join_rqid.take(),
                    ));
                }
                out.extend(crate::pes2010::room_member_list(peers));
                // Who has entered the match travels with every address set,
                // which the World re-sends whenever that changes.
                if peers.iter().any(|p| p.participant_slot.is_some()) {
                    out.push(crate::pes2010::entry_game(peers));
                }
                out
            }
            Message::ParticipationAcknowledged { .. } => {
                vec![named("CMD_ENTRY_GAME", ResultCode::NoErr)]
            }
            Message::NoticeReceived {
                data,
                channel: pes_world::command::NoticeChannel::Decided,
                ..
            } => data.split('\n').map(KvMessage::parse_payload).collect(),
            Message::KickedFromRoom { by, .. } => vec![crate::pes2010::kick_reply_or_push(
                std::mem::take(&mut view.kicking),
                *by,
            )],
            Message::Rejected {
                operation: Operation::KickFromRoom,
                ..
            } => {
                view.kicking = false;
                return None;
            }
            // A player the owner removed may still send its own leave; it is
            // out of the room either way, which is what it asked.
            Message::Rejected {
                operation: Operation::LeaveRoom,
                reason: pes_world::command::Reject::NotInRoom,
            } => vec![named("CMD_LEAVE_ROOM", ResultCode::NoErr)],
            Message::RoomOccupantLeft { profile, .. } => {
                vec![crate::pes2010::room_out_notice(*profile)]
            }
            Message::LobbyOccupantArrived { profile } => {
                vec![crate::pes2010::block_player_added(profile)]
            }
            Message::LobbyOccupantLeft { profile } => {
                vec![crate::pes2010::block_player_left(*profile)]
            }
            Message::RoomList(rooms) => crate::pes2010::room_list(rooms),
            Message::RoomUpdated(detail) => vec![crate::pes2010::room_changed(detail)],
            // The friend list, requests and short mail are read with the
            // spellings PES 2013 uses (READ, 0x735de0 and 0x736d40).
            Message::SocialOverview {
                friends,
                sent,
                received,
            } => vec![crate::pes2010::social::friend_list(
                friends
                    .iter()
                    .map(|e| (e, crate::pes2013_social::FRIEND))
                    .chain(
                        sent.iter()
                            .map(|e| (e, crate::pes2013_social::SENT_REQUEST)),
                    )
                    .chain(
                        received
                            .iter()
                            .map(|e| (e, crate::pes2013_social::RECEIVED_REQUEST)),
                    ),
            )],
            // The black list answers the request that asked for it, by its own
            // number, and a change is announced by the friend list watch,
            // which makes the client ask again. The friend list is not sent
            // here: its reply would be stamped with whichever of the two
            // requests this client has parked.
            Message::FriendList(entries) => {
                let mut black =
                    crate::pes2010::social::black_list(entries.iter().filter(|e| e.blocked));
                black.set_num(
                    crate::service::ANSWERS,
                    view.blacklist_rqid.take().unwrap_or(0),
                );
                vec![black, crate::watches::push("CMD_WATCH_FRIENDLIST")]
            }
            Message::PlayerSearchResults(found) => {
                vec![crate::pes2010::social::search_results(found)]
            }
            Message::PlayerRecord(record)
                if matches!(record.view, pes_world::records::RecordView::MatchResults) =>
            {
                vec![crate::match_records::game_results_2013(record)]
            }
            Message::FriendRequestReceived { .. }
            | Message::FriendRequestFailed { .. }
            | Message::FriendRequestAccepted
            | Message::MailSent { .. }
            | Message::MailReceived(_)
            | Message::MailList { .. }
            | Message::MailDetail { .. }
            | Message::MailDeleted { .. } => return crate::pes2013_social::render(message),
            // The result is told in two steps: the room's state becomes
            // RESULT, which makes the client ask for it, and the answer to
            // that request carries it. See `crate::pes2010::game_add_point`.
            Message::MatchResult {
                winner,
                reason,
                lines,
                home,
                away,
                ..
            } => {
                view.result_owner = Some(home.map_or(0, |p| wire_pid(p.0)));
                match view.addpoint_rqid.take() {
                    Some(rqid) => vec![crate::pes2010::game_add_point(
                        *winner, *reason, lines, *home, *away, rqid,
                    )],
                    None => vec![crate::pes2010::room_state_result(*home)],
                }
            }
            _ => return None,
        })
    }

    /// The session model `CMD_SET_CURRENTPLAYER` carries, per title.
    fn session_limits(&self) -> crate::menu::SessionLimits {
        if let Some(limits) = &self.limits_override {
            limits.clone()
        } else if self.list_watches {
            crate::menu::SessionLimits::pes2013()
        } else if self.pes2010 {
            crate::menu::SessionLimits::pes2010()
        } else {
            crate::menu::SessionLimits::default()
        }
    }

    /// Note which room request the next `RoomJoined` answers: PES 2013 names
    /// the reply after the request, `CMD_CREATEJOIN_ROOM` or `CMD_JOIN_ROOM`.
    fn remember_room_request(&self, conn: ConnId, command: &str) {
        let name = if command == "CMD_JOIN_ROOM" {
            "CMD_JOIN_ROOM"
        } else {
            "CMD_CREATEJOIN_ROOM"
        };
        client_views()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(conn)
            .or_default()
            .room_request = name;
    }

    /// Translate a request, or `None` if this bridge does not claim it.
    pub fn command_for(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.enabled {
            return None;
        }
        // `ConnId(0)` is the placeholder `handle_directly` asks with, never a
        // connection: the listener numbers from the port upwards.
        if conn != ConnId(0) {
            self.own.set(conn);
        }
        let command = request.command()?;
        if matches!(command, "CMD_CREATEJOIN_ROOM" | "CMD_JOIN_ROOM") {
            self.remember_room_request(conn, command);
        }
        if self.list_watches {
            let asked = match command {
                crate::pes2013_lists::ROOM_LIST => Some(crate::pes2013_lists::ROOM_LIST),
                crate::pes2013_lists::COMMU_ROOM_LIST => {
                    Some(crate::pes2013_lists::COMMU_ROOM_LIST)
                }
                _ => None,
            };
            if let Some(asked) = asked {
                let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
                views.entry(conn).or_default().room_list_request = asked;
            }
        }
        if self.pes2010 && command == "CMD_GET_GAMEADDPOINT" {
            let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
            views.entry(conn).or_default().addpoint_rqid = request.num(envelope::RQID);
        }
        if self.pes2010 && command == "CMD_GET_BLACKLIST" {
            let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
            views.entry(conn).or_default().blacklist_rqid = request.num(envelope::RQID);
        }
        if self.pes2010 && command == "CMD_JOIN_ROOM" {
            let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
            views.entry(conn).or_default().join_rqid = request.num(envelope::RQID);
        }
        // Before the World creates the room, so its first listing already
        // carries what the owner chose.
        if self.pes2010 && command == "CMD_CREATEJOIN_ROOM" && conn != ConnId(0) {
            let selected = client_views()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&conn)
                .and_then(|v| v.selected);
            if let Some(owner) = selected {
                crate::pes2010::remember_room_options(owner, request);
            }
        }
        if self.pes2011 && command == "CMD_CREATEJOIN_ROOM" && conn != ConnId(0) {
            let selected = client_views()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&conn)
                .and_then(|v| v.selected);
            if let Some(owner) = selected {
                crate::pes2011::remember_team_flag(owner, request);
                crate::pes2011::remember_match_type(owner, request);
            }
        }
        if command == "CMD_SEND_TEXTCHAT" {
            let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
            let view = views.entry(conn).or_default();
            view.chat = request.num(envelope::RQID);
            if self.pes2010 {
                if let Some(sender) = view.selected {
                    chat_scenes()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(
                            sender,
                            request.text("channel").unwrap_or("BLOCK").to_string(),
                        );
                }
            }
        }
        if self.pes2010 && command == "CMD_KICK_ROOMMEMBER" {
            let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
            views.entry(conn).or_default().kicking = true;
        }
        if self.list_watches && matches!(command, "CMD_KICK_ROOMMEMBER" | "CMD_GET_LOBBYLIST") {
            let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
            let view = views.entry(conn).or_default();
            match command {
                "CMD_KICK_ROOMMEMBER" => view.kicking = true,
                _ => view.lobby_list = Some(request.num(envelope::RQID).unwrap_or(0)),
            }
        }
        let text = |k: &str| request.text(k).unwrap_or("").to_string();
        Some(match command {
            // The account is the name the client sent. With
            // [`WorldBridge::with_konami_logins`] it has to come with the
            // `loginid_password` the Konami ID check handed out under that name;
            // see [`crate::konami_login`].
            "CMD_LOGIN" => {
                let name = request.text("loginid").unwrap_or("player");
                let bound = self.konami.as_ref().is_none_or(|logins| {
                    logins.admits_password(name, request.text("loginid_password"))
                });
                // `ConnId(0)` only asks whether this is routed; see the catalog.
                if !bound || (conn != ConnId(0) && !claim_account(self.profiles.as_ref(), name)) {
                    tracing::warn!(loginid = name, bound, "login refused");
                    return Some(Command::RefuseLogin { conn });
                }
                let id = stable_id(name);
                Command::Authenticated {
                    conn,
                    account: pes_world::model::Account {
                        id: pes_world::ids::UserId(id),
                        display_name: pes_world::model::Name::new(name),
                        external_id: None,
                        relay: pes_world::model::RelayPolicy::Direct,
                    },
                    profiles: profiles_for_login(self.profiles.as_ref(), id, name),
                }
            }
            // This era's "pick your player", sent right after login.
            //
            // By slot when the client names no profile, which is the usual case:
            // this generation has one profile per account, so slot zero is it.
            // Selecting by a guessed id instead was the first attempt and failed,
            // because the guess has to agree with the id login invented and
            // nothing carries that between two stateless requests.
            "CMD_SET_CURRENTPLAYER" => match (pid(request), request.text("name")) {
                (Some(profile), _) => Command::SelectProfile { conn, profile },
                // Observed: after creating a profile the client disconnects,
                // reconnects, and sends this with `name` and no `pid`. Slot zero
                // is whichever profile the account holds first, which after a
                // second registration is the stale one - and the client then
                // asks `CMD_GET_PLAYERINFO` for the id it took from
                // `CMD_GET_PLAYERLIST`, which no longer agrees.
                (None, Some(name)) if !name.trim().is_empty() => Command::SelectProfileNamed {
                    conn,
                    name: name.to_string(),
                },
                (None, _) => Command::SelectProfileSlot { conn, slot: 0 },
            },
            "CMD_GET_BLOCKLIST" => Command::ListLobbies { conn },
            // The client joins by the `block_id` the list gave it (observed on a
            // retail PES 2013: `block_id=0` for an entry listed as 0), and the
            // list gives the World's own lobby id - see `menu::Block::id` - so
            // it maps straight back. `index` is what a decompile's notes and a
            // capture called it, and a retail client does not
            // send it; with that field read, this joined a lobby nobody listed
            // and was refused `NoSuchLobby`.
            //
            // An entry, not a bare join: a Ranking Match search seats the
            // searcher in a block of its own choosing, and leaving the match
            // room does not take the player out of it, so the next pick from
            // the Friendly Match Lobby's block list was refused
            // `AlreadyInLobby` and the client showed "An unexpected problem
            // has occurred while communicating with the PES2013 server."
            // (OBSERVED 2026-10-06, both clients, after a Ranking Match).
            //
            // PES 2010 sends no `block_id`: its list parser reads no id at all
            // (`count`, then `bklist[i].name`, `player_num` and
            // `max_player_num`; READ, `pes2010.exe` 0x72a8c0), picks the
            // least-populated entry itself and sends that entry's position as
            // `index` (READ, the builder at 0x7bcfe4; OBSERVED `index=0`). So
            // a position is looked up in the list this connection was last
            // sent, and taken as an id only when there is none.
            "CMD_JOIN_BLOCK" => Command::EnterLobby {
                conn,
                lobby: match (request.num("block_id"), request.num("index")) {
                    (Some(id), _) => LobbyId(id.max(0) as u16),
                    (None, index) => {
                        let index = index.unwrap_or(0).max(0) as usize;
                        let views = client_views().lock().unwrap_or_else(|e| e.into_inner());
                        views
                            .get(&conn)
                            .and_then(|v| v.blocks.get(index).copied())
                            .unwrap_or(LobbyId(index as u16))
                    }
                },
            },
            "CMD_GET_ROOMLIST" => Command::ListRooms { conn },
            "MSG_REQROOMLIST" if self.pes2010 => Command::ListRooms { conn },
            "MSG_REQBLOCKPLAYERLIST" if self.pes2010 => Command::ListLobbyUsers { conn },
            "MSG_REQRMEMBERLIST" if self.pes2010 => Command::RequestPeerAddresses { conn },
            "CMD_GET_GAMEADDPOINT" if self.pes2010 => Command::ResendMatchResult { conn },
            "MSG_QUICK_REQ_MATCHING_START_NTL" if self.list_watches => Command::QuickMatch {
                conn,
                criteria: crate::pes2013_quickmatch::criteria(request),
            },
            "MSG_QUICK_MATCH_MEMBER_REPLY_NTL" if self.list_watches => {
                Command::GetQuickMatch { conn }
            }
            "MSG_QUICK_REQ_MATCHING_START" if (self.pes2010 || self.pes2011) => {
                Command::QuickMatch {
                    conn,
                    criteria: if self.pes2011 {
                        crate::pes2011::quick::criteria(request)
                    } else {
                        crate::pes2010::quick::criteria(request)
                    },
                }
            }
            "MSG_QUICK_MATCH_MEMBER_REPLY" if (self.pes2010 || self.pes2011) => {
                Command::GetQuickMatch { conn }
            }
            "MSG_QUICK_ACCEPT_MATCH_OFFER" if (self.pes2010 || self.pes2011) => {
                Command::AcceptQuickMatch { conn }
            }
            "CMD_CANCEL_STARTQUICKMATCH" if (self.pes2010 || self.pes2011 || self.list_watches) => {
                if conn != ConnId(0) {
                    client_views()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .entry(conn)
                        .or_default()
                        .plain_cancel = true;
                }
                Command::CancelQuickMatch { conn }
            }
            // Accepting the offer is joining the room the pairing reserved;
            // its reply is rendered from the RoomJoined that follows. The World
            // holds the reservation, so nothing here reads this client's view:
            // `handle_directly` asks this mapping about a placeholder
            // connection, and an answer that depended on the view was None
            // there, which let the catalog refuse the accept.
            "MSG_QUICK_ACCEPT_MATCH_OFFER_NTL" if self.list_watches => {
                Command::AcceptQuickMatch { conn }
            }
            "CMD_CANCEL_STARTQUICKMATCH_NTL" if self.list_watches => {
                Command::CancelQuickMatch { conn }
            }
            crate::pes2013_lists::ROOM_LIST | crate::pes2013_lists::COMMU_ROOM_LIST
                if self.list_watches =>
            {
                Command::ListRooms { conn }
            }
            crate::pes2013_lists::BLOCK_PLAYER_LIST if self.list_watches => {
                Command::ListLobbyUsers { conn }
            }
            // Entering the match from a room (Start Match), or leaving it with
            // `entry="FALSE"`. `side` is not read: the World numbers
            // participants in join order.
            "CMD_ENTRY_GAME" if self.list_watches || self.pes2010 => Command::SetParticipation {
                conn,
                participation: if request.text("entry") == Some("FALSE") {
                    pes_world::model::Participation::Spectating
                } else {
                    pes_world::model::Participation::Playing
                },
            },
            // The room's members and how to reach them, which a PES 2013 client
            // arms as a list watch as soon as it is in a room (observed).
            "CMD_REQWATCHL_ROOMPLAYERLIST_NTL" => Command::RequestPeerAddresses { conn },
            "CMD_REQWATCHL_ROOMPLAYERLIST" if self.pes2011 => {
                Command::RequestPeerAddresses { conn }
            }
            "CMD_CREATEJOIN_ROOM" => Command::CreateRoom {
                conn,
                name: text("name"),
                password: optional(request, "password"),
                // The client asks for two (observed in its request).
                capacity: request
                    .num("max_players")
                    .and_then(|n| u8::try_from(n).ok()),
            },
            "CMD_JOIN_ROOM" => Command::JoinRoom {
                conn,
                room: RoomId(request.num("room_id")? as i32),
                password: optional(request, "password"),
            },
            "CMD_LEAVE_ROOM" => Command::LeaveRoom { conn },
            // The owner removes a member (OBSERVED: the builder at 0x61d910
            // sends `target_pid` and waits for any reply). A request that
            // names nobody names profile 0, whom no room holds, so it is
            // refused rather than dropped.
            "CMD_KICK_ROOMMEMBER" if self.list_watches || self.pes2010 => Command::KickFromRoom {
                conn,
                profile: pid(request).unwrap_or(ProfileId(0)),
            },
            // The "Select server" list, with the World's presence as its
            // player count. See `crate::pes2013_menu::default_lobbies`.
            "CMD_GET_LOBBYLIST" if self.list_watches => Command::ListLobbies { conn },
            "CMD_CHANGE_ROOMNAME" => Command::SetRoomName {
                conn,
                name: text("name"),
                // The client's field is `passwd`, not `password`. Two spellings
                // for one idea in one protocol, both taken from the decompile.
                password: optional(request, "passwd"),
            },
            // The line is `statement`, and `channel=ROOM` keeps it to the
            // room, where `list_flg`/`list_pid` pick who hears it (inferred,
            // the PES 2013 builder `FUN_00559fd0`; see
            // docs/pes2013-live-commands.md). `text` is taken when there is no
            // `statement`, for a client that spells it that way.
            "CMD_SEND_TEXTCHAT" => {
                let line = request
                    .text("statement")
                    .or(request.text("text"))
                    .unwrap_or("")
                    .to_string();
                if request.text("channel") == Some("ROOM") {
                    Command::RoomChat {
                        conn,
                        text: line,
                        audience: crate::pes2021_rooms::audience(request),
                    }
                } else {
                    Command::Chat { conn, text: line }
                }
            }
            "CMD_GET_IPANDPORT" => Command::LookupPeer {
                conn,
                profile: ProfileId(request.num("pid")? as i32),
            },

            // --- The social graph ---
            //
            // One list in the World, two commands here, and the entry's
            // `blocked` flag is what tells the two halves apart. See
            // [`answers_any`].
            // PES 2013's friend list carries friends and both directions of
            // outstanding request in one reply, each entry with its state;
            // see `crate::pes2013_social`.
            "CMD_GET_FRIENDLIST" if self.list_watches || self.pes2010 => {
                Command::ListSocial { conn }
            }
            "CMD_GET_FRIENDLIST" | "CMD_GET_BLACKLIST" => Command::ListFriends { conn },
            // The client's own table spells the target `to_pid` and sends it as
            // text, alongside a `mes_body` the World has nowhere to put: a
            // friend request here carries a note and the domain's does not.
            // Dropping it is a loss, and a smaller one than not wiring the
            // command at all.
            "CMD_SEND_FRIENDREQ" => Command::AddFriend {
                conn,
                profile: pid(request)?,
            },
            // `answer` is text. Anything but a plain refusal is taken as accept,
            // because the two spellings this era uses for yes are `YES` and `1`
            // and guessing between them is avoidable.
            "CMD_REPLY_FRIENDREQ" => {
                let accept = !matches!(
                    request.text("answer").unwrap_or_default(),
                    "NO" | "no" | "0" | ""
                );
                // PES 2013 names the asker in `from_pid` (READ, the builder at
                // `0x63bbc0`), and a player can have several offers waiting.
                let from = request
                    .num("from_pid")
                    .or_else(|| request.text("from_pid").and_then(|t| t.trim().parse().ok()));
                match from.filter(|n| *n != 0) {
                    Some(n) => Command::RespondToFriendRequestFrom {
                        conn,
                        from: ProfileId(n as i32),
                        accept,
                    },
                    None => Command::RespondToFriendRequest { conn, accept },
                }
            }
            "CMD_DEL_FRIENDREQ" => Command::CancelFriendRequest { conn },
            "CMD_DEL_FRIEND" => Command::RemoveFriend {
                conn,
                profile: pid(request)?,
            },
            "CMD_ADD_BLACKLIST" => Command::BlockPlayer {
                conn,
                profile: pid(request)?,
            },
            "CMD_DEL_BLACKLIST" => Command::UnblockPlayer {
                conn,
                profile: pid(request)?,
            },

            // --- Players ---
            // The player reading back its own record. By the pid the client
            // names; `ProfileId(0)` when it names none, which the World treats
            // as the connection's own selected profile.
            "CMD_GET_PLAYERINFO" => Command::GetProfileDetail {
                conn,
                profile: pid(request).unwrap_or(ProfileId(0)),
            },
            // `option` is how the client says which kind of search it wants.
            // **Observed**: a recorded session was sent `option="PART"` with
            // an empty `pname`, so `PART` is the partial match and anything else
            // is taken as exact.
            "CMD_SEARCH_PLAYER" => Command::SearchPlayers {
                conn,
                query: pes_world::command::PlayerQuery {
                    name: request.text("pname").unwrap_or_default().to_string(),
                    exact: request.text("option") != Some("PART"),
                },
            },
            // Creation reaches the World, so it emits `Event::ProfileCreated`
            // and the account's profile survives the reconnect the client makes
            // straight afterwards. Answered locally it did not: the account
            // service derived a pid from the player name, the menu's login
            // derived one from the login name, and the client was refused its
            // own record on the id it had been given.
            //
            // One profile per account in this generation, so the slot is zero.
            "CMD_CREATE_PLAYER" => Command::CreateProfile {
                conn,
                slot: 0,
                name: request.text("name").unwrap_or_default().to_string(),
            },
            // The same assumption `CMD_SET_CURRENTPLAYER` already makes above.
            "CMD_DEL_PLAYER" => Command::DeleteProfile { conn, slot: 0 },
            "CMD_GET_PLAYERLIST" => Command::ListProfiles { conn },
            command
                if (self.list_watches || self.pes2010)
                    && crate::pes2013_social::routes(command) =>
            {
                return crate::pes2013_social::command_for(conn, request);
            }
            "CMD_GET_SHORTMAILLIST" => Command::ListInbox { conn },

            // --- Communities, which are the World's groups ---
            // Except a home city's Open Community, which is no World group and
            // is answered by `crate::pes2013_commu` behind this.
            "CMD_GET_COMMU_MEMBERLIST" | "CMD_GET_COMMU_INFO" | "CMD_WITHDRAW_COMMU"
                if request
                    .num("commu_id")
                    .or_else(|| request.text("commu_id")?.trim().parse().ok())
                    .and_then(crate::pes2013_commu::default_commu_city)
                    .is_some() =>
            {
                return None;
            }
            "CMD_CREATE_COMMU" => Command::CreateGroup {
                conn,
                name: text("commu_name"),
            },
            "CMD_JOIN_COMMU" => Command::ApplyToGroup {
                conn,
                group: group(request)?,
            },
            "CMD_WITHDRAW_COMMU" => Command::LeaveGroup {
                conn,
                reason: String::new(),
            },
            "CMD_DEL_COMMU" => Command::DisbandGroup { conn },
            "CMD_DEL_COMMU_MEMBER" => Command::KickFromGroup {
                conn,
                profile: pid(request)?,
                reason: String::new(),
            },
            "CMD_GET_COMMU_MEMBERLIST" => Command::ListGroupMembers { conn },
            "CMD_GET_COMMU_INFO" => Command::GetGroupInfo {
                conn,
                group: group(request)?,
            },
            // The nearest the World has to "the communities I am in", which is
            // not the same question: it has a group search and no membership
            // query. `PlayerQuery::matches` answers false for an empty name, so
            // this reports none until the domain grows the right question -
            // which is the honest answer for a player who has joined none, and
            // the wrong one for a player who has. Named here rather than left to
            // look like an oversight.
            // --- Match records ---
            "CMD_GET_GAMERESULTS" if self.match_records || self.pes2010 => {
                Command::GetPlayerRecord {
                    conn,
                    profile: pid(request).unwrap_or(ProfileId(0)),
                    view: pes_world::records::RecordView::MatchResults,
                }
            }
            "CMD_GET_LASTLOGINMATCHESRESULT" if self.match_records => Command::GetPlayerRecord {
                conn,
                profile: pid(request).unwrap_or(ProfileId(0)),
                view: pes_world::records::RecordView::LastLogin,
            },
            // No field names a player (the client's table gives the request
            // none), so it is the requester's own.
            "CMD_GET_NORMALEND_RATE" if self.match_records => Command::GetPlayerRecord {
                conn,
                profile: ProfileId(0),
                view: pes_world::records::RecordView::FinishRate,
            },
            "CMD_GET_RANKING" if self.match_records => {
                crate::match_records::ranking_query(conn, request)
            }
            "CMD_GET_QUICKMATCHNUMBERS" => Command::GetQuickMatchNumbers { conn },
            "CMD_GET_JOINEDCOMMULIST" => Command::SearchGroups {
                conn,
                query: pes_world::command::PlayerQuery {
                    name: String::new(),
                    exact: false,
                },
            },
            _ => return None,
        })
    }

    /// Turn a domain message into the replies this era sends for it.
    ///
    /// Returns the payloads without `rqid`; the service stamps that from the
    /// correlation, because only it knows which connection the reply is for.
    pub fn render(&self, message: &Message) -> Vec<KvMessage> {
        self.render_to(None, message)
    }

    /// [`Self::render`] for one recipient, whose lists are its own
    /// [`ClientView`]. Without a recipient a list change is rendered as if the
    /// client held nothing else.
    pub fn render_to(&self, conn: Option<ConnId>, message: &Message) -> Vec<KvMessage> {
        self.render_to_with(conn, message, None)
    }

    /// [`Self::render_to`], optionally handing a lobby player list back as one
    /// message shared by every recipient in the same state. When `shared` is
    /// given and the list is due, it is set and the returned replies are empty.
    fn render_to_with(
        &self,
        conn: Option<ConnId>,
        message: &Message,
        shared: Option<&mut Option<std::sync::Arc<KvMessage>>>,
    ) -> Vec<KvMessage> {
        if !self.enabled {
            return Vec::new();
        }
        if self.pes2010 {
            if let Some(out) = self.render_pes2010(conn, message) {
                return out;
            }
        }
        if self.list_watches {
            let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
            let mut scratch = ClientView::default();
            let view = match conn {
                Some(conn) => views.entry(conn).or_default(),
                None => &mut scratch,
            };
            match message {
                Message::ProfileSelected { profile, name, .. } => {
                    view.selected = Some(*profile);
                    remember_name(*profile, name.as_str());
                }
                Message::LobbyProfileSelected(profile) => {
                    view.selected = Some(profile.id);
                    remember_name(profile.id, profile.name.as_str());
                }
                _ => {}
            }
            // A departure is a removal, which only `list_type="DEL"` does;
            // see `pes2013_lists::delete`.
            let removal = match message {
                Message::LobbyOccupantLeft { profile } => Some(crate::pes2013_lists::delete(
                    crate::pes2013_lists::BLOCK_PLAYER_LIST,
                    "blockplayer_list",
                    "pid",
                    &[wire_pid(profile.0)],
                )),
                Message::RoomUpdated(d) if d.occupants.is_empty() => {
                    Some(crate::pes2013_lists::delete(
                        crate::pes2013_lists::ROOM_LIST,
                        "room_list",
                        "room_id",
                        &[i64::from(d.id.0)],
                    ))
                }
                _ => None,
            };
            if view.apply(message) {
                if let Some(removal) = removal {
                    return vec![removal];
                }
                return vec![match message {
                    Message::LobbyUserList { .. }
                    | Message::LobbyOccupantArrived { .. }
                    | Message::LobbyOccupantLeft { .. } => {
                        let phantom = phantom();
                        if let (Some(slot), None) = (shared, &phantom) {
                            *slot = Some(player_list_for(&view.users, self.pes2012));
                            return Vec::new();
                        }
                        let mut list =
                            crate::pes2013_lists::block_player_list(&view.users, phantom.as_ref());
                        if self.pes2012 {
                            crate::pes2013_lists::pes2012_block_players(&mut list);
                        }
                        list
                    }
                    _ => {
                        let mut list =
                            crate::pes2013_lists::room_list(&view.rooms, phantom().as_ref());
                        if self.pes2012 {
                            crate::pes2013_lists::pes2012_rooms(&mut list, &view.users);
                        }
                        if view.room_list_request == crate::pes2013_lists::COMMU_ROOM_LIST {
                            list.set_text(envelope::MSG, crate::pes2013_lists::COMMU_ROOM_LIST);
                        }
                        list
                    }
                }];
            }
            if self.pes2012 {
                if let Message::FriendList(entries) = message {
                    return crate::pes2013_social::pes2012_black_list_reply(entries);
                }
            }
            if self.pes2011 {
                if let Some(replies) = crate::pes2013_social::pes2011_render(message, self.pes2012)
                {
                    return replies;
                }
            }
            if let Some(replies) = crate::pes2013_social::render(message) {
                return replies;
            }
            match message {
                Message::Rejected {
                    operation: Operation::ListRooms,
                    reason,
                } if matches!(
                    view.room_list_request,
                    crate::pes2013_lists::ROOM_LIST | crate::pes2013_lists::COMMU_ROOM_LIST
                ) =>
                {
                    let mut reply = named(view.room_list_request, ResultCode::Refused);
                    reply.set_text("reason", &format!("{reason:?}"));
                    return vec![reply];
                }
                Message::LobbyList(lobbies) if view.lobby_list.is_some() => {
                    let rqid = view.lobby_list.take().unwrap_or(0);
                    let mut listed = crate::pes2013_menu::default_lobbies();
                    if let [only] = listed.as_mut_slice() {
                        only.players = lobbies.iter().map(|l| i64::from(l.occupants)).sum();
                    }
                    let mut reply = named("CMD_GET_LOBBYLIST", ResultCode::NoErr);
                    reply.set_num(crate::service::ANSWERS, rqid);
                    crate::pes2013_menu::write_lobby_list(&mut reply, &listed);
                    return vec![reply];
                }
                // Refused only when this connection's World session is not
                // signed in yet; the configured list, uncounted, is what the
                // client was answered before the World counted anyone.
                Message::Rejected {
                    operation: Operation::ListLobbies,
                    ..
                } if view.lobby_list.is_some() => {
                    let rqid = view.lobby_list.take().unwrap_or(0);
                    let mut reply = named("CMD_GET_LOBBYLIST", ResultCode::NoErr);
                    reply.set_num(crate::service::ANSWERS, rqid);
                    crate::pes2013_menu::write_lobby_list(
                        &mut reply,
                        &crate::pes2013_menu::default_lobbies(),
                    );
                    return vec![reply];
                }
                // To the owner it answers the kick; to the player removed it is
                // the room state change the client keeps a standing watch for
                // (`CMD_WATCH_ROOMSTATE`, registered before
                // `CMD_SET_CURRENTPLAYER`; see `docs/pes2013-reply-routing.md`).
                // `Kicked` is one of the four event names in the client's table
                // (OBSERVED, beside `OwnerChanged`, `AppointOwner` and
                // `StateChanged`); that the removed player's client reads it as
                // its removal is INFERRED, the consumer of the stored event
                // was not read.
                Message::KickedFromRoom { by, .. } => {
                    if std::mem::take(&mut view.kicking) {
                        return vec![named("CMD_KICK_ROOMMEMBER", ResultCode::NoErr)];
                    }
                    let mut push = crate::watches::push(crate::watches::WATCH_ROOMSTATE);
                    crate::watches::RoomStateChange {
                        event: "Kicked".into(),
                        owner_pid: wire_pid(by.0),
                        state: crate::room::RoomState::Waiting,
                    }
                    .write_into(&mut push);
                    return vec![push];
                }
                // The room's owner left and somebody else owns it now; the
                // same standing watch as a removal, with the new owner's pid.
                Message::RoomOwnerChanged { owner, .. } => {
                    if view.result_owner.is_some() {
                        view.result_owner = Some(wire_pid(owner.0));
                    }
                    let mut push = crate::watches::push(crate::watches::WATCH_ROOMSTATE);
                    crate::watches::RoomStateChange {
                        event: "OwnerChanged".into(),
                        owner_pid: wire_pid(owner.0),
                        state: crate::room::RoomState::Waiting,
                    }
                    .write_into(&mut push);
                    return vec![push];
                }
                Message::Rejected {
                    operation: Operation::KickFromRoom,
                    ..
                } => view.kicking = false,
                // A player the owner removed may still send its own leave;
                // it is out of the room either way, which is what it asked.
                Message::Rejected {
                    operation: Operation::LeaveRoom,
                    reason: pes_world::command::Reject::NotInRoom,
                } => {
                    return vec![named("CMD_LEAVE_ROOM", ResultCode::NoErr)];
                }
                Message::ParticipationAcknowledged { .. } => {
                    return vec![named("CMD_ENTRY_GAME", ResultCode::NoErr)];
                }
                Message::NoticeReceived { data, .. } => {
                    return vec![crate::pes2013_lists::notice(data)];
                }
                Message::MatchResult {
                    winner,
                    reason,
                    lines,
                    home,
                    away,
                    ..
                } => {
                    return vec![crate::pes2013_match::game_add_point_with_sides(
                        *winner, *reason, lines, *home, *away,
                    )];
                }
                Message::OpponentGaveUp => {
                    return vec![crate::watches::push("CMD_WATCH_GIVEUP")];
                }
                // A cancel with nothing to cancel has the outcome the client
                // asked for, and the plain-named cancel has no refusal in
                // the client's table that fits (chosen).
                Message::Rejected {
                    operation: Operation::CancelQuickMatch,
                    reason: pes_world::command::Reject::NotSearching,
                } if view.plain_cancel => {
                    return vec![named("CMD_CANCEL_STARTQUICKMATCH", ResultCode::NoErr)];
                }
                Message::QuickMatchSearching if self.pes2011 => {
                    return vec![crate::pes2010::quick::start_res()];
                }
                Message::QuickMatchSearching => {
                    return vec![crate::pes2013_quickmatch::start_res()];
                }
                // Refused, the search and the accept are answered on the
                // replies they wait for, with a code: silent, each waits 40 s
                // and fails "Unable to connect" (inferred, read from the
                // client). The start job's result router sends
                // CMD_LEAVE_ROOM on ERR_REFUSED, which is what a player still
                // in a room needs.
                Message::Rejected {
                    operation: Operation::QuickMatch,
                    ..
                } if self.pes2011 => {
                    let mut reply = crate::pes2010::quick::start_res();
                    reply.set_text(envelope::RESULT, ResultCode::Refused.as_str());
                    return vec![reply];
                }
                Message::Rejected {
                    operation: Operation::AcceptQuickMatch,
                    ..
                } if self.pes2011 => {
                    let mut reply = crate::pes2011::quick::accept_res(&[]);
                    reply.set_text(envelope::RESULT, ResultCode::Refused.as_str());
                    return vec![reply];
                }
                Message::Rejected {
                    operation: Operation::QuickMatch,
                    ..
                } => {
                    let mut reply = crate::pes2013_quickmatch::start_res();
                    reply.set_text(envelope::RESULT, ResultCode::Refused.as_str());
                    return vec![reply];
                }
                Message::Rejected {
                    operation: Operation::AcceptQuickMatch,
                    ..
                } => {
                    let mut reply = crate::pes2013_quickmatch::accept_res(&[]);
                    reply.set_text(envelope::RESULT, ResultCode::Refused.as_str());
                    return vec![reply];
                }
                Message::QuickMatchFound { .. } => return Vec::new(),
                Message::QuickMatchPaired { room, members } => {
                    view.quick_match =
                        Some((*room, crate::pes2013_quickmatch::notice_pids(members)));
                    if self.pes2012 {
                        return vec![crate::pes2011::quick::member_notice_2012(members)];
                    }
                    if self.pes2011 {
                        return vec![crate::pes2011::quick::member_notice(members)];
                    }
                    return vec![crate::pes2013_quickmatch::member_notice(members)];
                }
                // Asked after the member notice, so no room means the other
                // member has gone. A result other than NOERR ends the client's
                // job with it (inferred, read from the client); NOERR sent it
                // on into a match with nobody.
                Message::QuickMatchRoom { room, .. } => {
                    let mut reply = if self.pes2011 {
                        crate::pes2010::quick::matching_res()
                    } else {
                        crate::pes2013_quickmatch::matching_res()
                    };
                    if room.is_none() {
                        reply.set_text(envelope::RESULT, ResultCode::Refused.as_str());
                    }
                    return vec![reply];
                }
                Message::QuickMatchCancelled => {
                    view.quick_match = None;
                    let name = if self.pes2011 || view.plain_cancel {
                        "CMD_CANCEL_STARTQUICKMATCH"
                    } else {
                        "CMD_CANCEL_STARTQUICKMATCH_NTL"
                    };
                    return vec![named(name, ResultCode::NoErr)];
                }
                Message::RoomJoined { room, .. }
                    if view.quick_match.as_ref().is_some_and(|(r, _)| r == room) =>
                {
                    view.room = Some(*room);
                    let (_, pids) = view.quick_match.take().unwrap_or_default();
                    if self.pes2011 {
                        return vec![crate::pes2011::quick::accept_res(&pids)];
                    }
                    return vec![crate::pes2013_quickmatch::accept_res(&pids)];
                }
                Message::RoomJoined { room, .. } => {
                    view.room = Some(*room);
                    let mut reply = named(view.room_request, ResultCode::NoErr);
                    reply.set_num(crate::room::ROOM_ID, i64::from(room.0));
                    return vec![reply];
                }
                Message::RoomLeft { .. } => view.room = None,
                // PES 2013 asks for its member list through
                // `crate::pes2013_commu`, whose reply is a different message,
                // so this one only ever arrives as the World's push after a
                // membership change, and the client has no watch for it.
                Message::GroupMemberList(_) => return Vec::new(),
                _ => {}
            }
        }
        match message {
            // Written by `menu::write_block_list`, the one builder for this
            // command. This path kept `bklist[i].svrname` for months after that
            // field name was disproven, because the correction was applied in
            // one of the two places that answer this command.
            Message::LobbyList(lobbies) => {
                if let Some(conn) = conn {
                    let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
                    views.entry(conn).or_default().blocks = lobbies.iter().map(|l| l.id).collect();
                }
                let mut reply = named("CMD_GET_BLOCKLIST", ResultCode::NoErr);
                let blocks: Vec<_> = lobbies
                    .iter()
                    .map(|l| crate::menu::Block {
                        name: l.name.clone(),
                        players: l.occupants as u32,
                        max_players: l.capacity as u32,
                        id: Some(i64::from(l.id.0)),
                    })
                    .collect();
                crate::menu::write_block_list(&mut reply, &blocks);
                vec![reply]
            }
            // The room player list, one entry per member with the addresses it
            // reported in CMD_SEND_IPANDPORT_NTL, handed on exactly as they
            // arrived. The field names are the client's own table for this
            // command: pid, ntl_nat_type, and host_addr / reflexive_addr /
            // relayed_addr, each {address_family, sa_data} - the same shape the
            // client sends. A member with no NTL report yet goes out with empty
            // addresses rather than being left out, so the room still shows it.
            Message::PeerAddresses { room, peers, .. } if self.pes2011 => {
                let mut out = Vec::new();
                if let Some(conn) = conn {
                    let now: Vec<i64> = peers.iter().map(|p| wire_pid(p.profile.0)).collect();
                    let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
                    let view = views.entry(conn).or_default();
                    let gone: Vec<i64> = match &view.room_players {
                        Some((r, before)) if r == room => before
                            .iter()
                            .copied()
                            .filter(|p| !now.contains(p))
                            .collect(),
                        _ => Vec::new(),
                    };
                    view.room_players = Some((*room, now));
                    if !gone.is_empty() {
                        out.push(crate::pes2013_lists::delete(
                            "CMD_REQWATCHL_ROOMPLAYERLIST",
                            "roomplayer_list",
                            "pid",
                            &gone,
                        ));
                    }
                }
                out.push(crate::pes2011::room_player_list(*room, peers));
                out.push(crate::pes2013_lists::entry_game(peers));
                // Everybody has entered: the room moves on to setting up the match.
                if peers
                    .iter()
                    .filter(|p| p.participant_slot.is_some())
                    .count()
                    >= 2
                {
                    let owner = peers.first().map_or(0, |p| wire_pid(p.profile.0));
                    out.push(crate::pes2011::room_state(owner, "SETENV"));
                }
                out
            }
            Message::PeerAddresses { room, peers, .. } => {
                let mut reply = named("CMD_REQWATCHL_ROOMPLAYERLIST_NTL", ResultCode::NoErr);
                reply.set_num("room_id", i64::from(room.0));
                let mut peers = peers.clone();
                if let Some(phantom) = phantom() {
                    peers.push(phantom.record(&peers));
                }
                reply.set_num("roomplayer_list_num", peers.len() as i64);
                let entries = peers.iter().map(roomplayer_entry).collect();
                reply.set_list("roomplayer_list", entries);
                // Required by the list handler; see catalog::write_empty_watched_list.
                reply.set_text("list_type", "ADD");
                if self.list_watches {
                    // `ADD` merges by pid and never removes: a member who left
                    // is taken out with `DEL` (inferred, read from the client's
                    // list handler at 0x12fd870), or it stays listed.
                    let mut out = Vec::new();
                    if let Some(conn) = conn {
                        let now: Vec<i64> = peers.iter().map(|p| wire_pid(p.profile.0)).collect();
                        let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
                        let view = views.entry(conn).or_default();
                        let gone: Vec<i64> = match &view.room_players {
                            Some((r, before)) if r == room => before
                                .iter()
                                .copied()
                                .filter(|p| !now.contains(p))
                                .collect(),
                            _ => Vec::new(),
                        };
                        view.room_players = Some((*room, now));
                        if !gone.is_empty() {
                            out.push(crate::pes2013_lists::delete(
                                "CMD_REQWATCHL_ROOMPLAYERLIST_NTL",
                                "roomplayer_list",
                                "pid",
                                &gone,
                            ));
                        }
                    }
                    // Who has entered the match travels with every address set,
                    // which the World re-sends whenever that changes.
                    out.push(reply);
                    out.push(crate::pes2013_lists::entry_game(&peers));
                    out
                } else {
                    vec![reply]
                }
            }
            Message::LoggedIn { .. } if self.handshake_login => Vec::new(),
            // Answered as the handshake by the catalog, for the same reason.
            Message::Rejected {
                operation: Operation::Authenticate,
                ..
            } if self.handshake_login => Vec::new(),
            Message::LoggedIn { .. } => {
                let mut reply = named("CMD_LOGIN", ResultCode::NoErr);
                reply.set_num(crate::account::ACCOUNT_FIRST_LOGIN, 0);
                vec![reply]
            }
            // `pid` **and** the session model. The client reads twenty-six
            // fields from this reply - usable teams, mail counts, the feature
            // permissions and the latency thresholds - and this path used to
            // send one of them.
            //
            // That is the same drift `crate::menu::write_block_list` exists to
            // prevent: two paths answer this command, the stateless handler sent
            // the whole model and the World's path sent `pid` alone, and which a
            // client got depended on whether a World was configured. Both go
            // through `SessionLimits` now.
            Message::ProfileSelected { profile, .. } => {
                let mut reply = named("CMD_SET_CURRENTPLAYER", ResultCode::NoErr);
                reply.set_num("pid", wire_pid(profile.0));
                self.session_limits().write_into(&mut reply);
                self.add_pes2012_session_keys(&mut reply);
                vec![reply]
            }
            Message::LobbyProfileSelected(profile) => {
                let mut reply = named("CMD_SET_CURRENTPLAYER", ResultCode::NoErr);
                reply.set_num("pid", wire_pid(profile.id.0));
                self.session_limits().write_into(&mut reply);
                self.add_pes2012_session_keys(&mut reply);
                vec![reply]
            }
            Message::LobbyJoined { .. } => vec![named("CMD_JOIN_BLOCK", ResultCode::NoErr)],
            // Four frames, not one: an acknowledgement, a start marker, the
            // data and an end marker. A client waiting for the end marker it
            // never receives waits forever. See `crate::lists`.
            //
            // The records go through `RoomRecord`, so this path and the
            // stateless one send the same shape. It used to build
            // `roomlist[i].room_id`, an indexed spelling the capture disproved.
            Message::RoomList(rooms) => {
                let request = crate::lists::ROOM_LIST;
                let mut ack = named(request.request, ResultCode::NoErr);
                ack.set_text(envelope::MSG, request.request);
                let records = rooms
                    .iter()
                    .map(|r| crate::roomlist::RoomRecord::from_room_detail(r).record())
                    .collect();
                let mut frames = vec![ack];
                frames.extend(request.frames(&KvMessage::new(), records));
                frames
            }
            // The field whose presence means success, which is how the client
            // reads this rather than by checking `result`. See `crate::room`.
            // Named for the request it answers, a join or a create: the
            // client matches the reply to its request by that name.
            Message::RoomJoined { room, .. } => {
                let request = match conn {
                    Some(conn) => client_views()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(&conn)
                        .map_or("CMD_CREATEJOIN_ROOM", |v| v.room_request),
                    None => "CMD_CREATEJOIN_ROOM",
                };
                let mut reply = named(request, ResultCode::NoErr);
                reply.set_num(crate::room::ROOM_ID, room.0 as i64);
                vec![reply]
            }
            Message::RoomLeft { .. } => vec![named("CMD_LEAVE_ROOM", ResultCode::NoErr)],
            // The sender's own copy answers its `CMD_SEND_TEXTCHAT` first,
            // which otherwise waits for a reply that never comes. The delivery
            // carries the three fields the client's parser reads, `from_pid`,
            // `name` and `statement` (inferred, `FUN_005587a0`).
            Message::ChatPosted(chat) => {
                let mut out = Vec::new();
                if let Some(conn) = conn {
                    let mut views = client_views().lock().unwrap_or_else(|e| e.into_inner());
                    let view = views.entry(conn).or_default();
                    let mine = view.selected.is_none_or(|p| p == chat.from);
                    if let Some(rqid) = view.chat.take_if(|_| mine) {
                        let mut ack = named("CMD_SEND_TEXTCHAT", ResultCode::NoErr);
                        ack.set_num(crate::service::ANSWERS, rqid);
                        out.push(ack);
                    }
                }
                let mut reply = named("CMD_WATCH_TEXTCHAT", ResultCode::NoErr);
                reply.set_num("from_pid", wire_pid(chat.from.0));
                reply.set_text("name", chat.from_name.as_str());
                reply.set_text("statement", &chat.text);
                if self.pes2010 {
                    // PES 2010's reader takes the sender's `channel` back on
                    // the line (enum 0x02, READ 0x739d10), which decides the
                    // window it is shown in.
                    let scene = chat_scenes()
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(&chat.from)
                        .cloned();
                    reply.set_text("channel", &scene.unwrap_or_else(|| "BLOCK".to_string()));
                }
                out.push(reply);
                out
            }
            Message::PeerLocation { peer } => {
                let mut reply = named("CMD_GET_IPANDPORT", ResultCode::NoErr);
                if let Some(p) = peer {
                    // Only the external pair. The decompile is specific that this
                    // command's response carries those two and no more.
                    reply.set_text("ex_ip", &p.addresses.primary.addr);
                    reply.set_num("ex_port", p.addresses.primary.port as i64);
                }
                if self.pes2010 || self.pes2011 {
                    if let Some(p) = peer {
                        // PES 2010 reads the internal pair and `pid` too
                        // (READ, 0x72b8a0).
                        let (in_ip, in_port) = if self.pes2011 {
                            crate::pes2011::internal_or_external(&p.addresses)
                        } else {
                            (
                                p.addresses.secondary.addr.clone(),
                                p.addresses.secondary.port as i64,
                            )
                        };
                        reply.set_text("in_ip", &in_ip);
                        reply.set_num("in_port", in_port);
                        reply.set_num("pid", wire_pid(p.profile.0));
                    }
                }
                vec![reply]
            }
            // One room, in the same record shape the list uses, under the watch
            // that reports room changes. The indexed spelling this used to build
            // was disproven by the capture.
            Message::RoomUpdated(detail) => {
                let mut reply = named("CMD_WATCH_ROOMLIST", ResultCode::NoErr);
                reply.set_num(crate::lists::ROOM_LIST.count, 1);
                reply.set_list(
                    crate::lists::ROOM_LIST.entries,
                    vec![crate::roomlist::RoomRecord::from_room_detail(detail).record()],
                );
                vec![reply]
            }
            // --- Routed commands ---
            //
            // Where the client's own reply table names a field, it is sent.
            // Where it does not - and for most of these the table is shared
            // between commands and so proves nothing - the answer is the
            // envelope alone. That is not a stub: the command reached the World,
            // the World did the thing, and `result="NOERR"` is a true report of
            // it. What is missing is detail the client has a default for, not
            // the outcome.
            //
            // The counts below are the ones the client's exclusive reply blocks
            // give: `friend_num`, `smail_num`, `commu_num`, and `count` for the
            // search, which a recorded session of this generation was observed
            // sending. Each list's per-entry key is unread, so no entries go
            // out; a client reading a count of zero never asks for them, and a
            // count that matched a list it could not parse would be worse than
            // either.
            Message::FriendList(entries) => {
                // Two commands, one list. The blocked half is what
                // `CMD_GET_BLACKLIST` asked for and the rest is the friends
                // list, so each is counted separately and both names go out -
                // the client reads whichever belongs to the request it made.
                let (blocked, friends): (Vec<_>, Vec<_>) = entries.iter().partition(|e| e.blocked);
                let mut reply = named("CMD_GET_FRIENDLIST", ResultCode::NoErr);
                reply.set_num("friend_num", friends.len() as i64);
                let mut blacklist = named("CMD_GET_BLACKLIST", ResultCode::NoErr);
                blacklist.set_num("count", blocked.len() as i64);
                vec![reply, blacklist]
            }
            // Through the same builder the account context uses, so one player
            // renders identically whichever context is asked.
            Message::ProfileList(profiles) => {
                let mut reply = named("CMD_GET_PLAYERLIST", ResultCode::NoErr);
                let summaries: Vec<_> = profiles
                    .iter()
                    .map(crate::playerinfo::PlayerSummary::from_profile)
                    .map(|s| {
                        if self.list_watches {
                            s.with_pes2013_division()
                        } else {
                            s
                        }
                    })
                    .collect();
                crate::playerinfo::write_player_list(&mut reply, &summaries);
                vec![reply]
            }
            Message::InboxList(messages) => {
                let mut reply = named("CMD_GET_SHORTMAILLIST", ResultCode::NoErr);
                reply.set_num("smail_num", messages.len() as i64);
                vec![reply]
            }
            Message::GroupSearchResults(groups) => {
                let mut reply = named("CMD_GET_JOINEDCOMMULIST", ResultCode::NoErr);
                reply.set_num("commu_num", groups.len() as i64);
                vec![reply]
            }
            Message::PlayerSearchResults(found) => {
                let mut reply = named("CMD_SEARCH_PLAYER", ResultCode::NoErr);
                // Observed from a recorded session of this generation, which answered
                // `count=0,list=[]`. `list` is not sent: it appears nowhere in
                // the client's image, so it cannot read it.
                reply.set_num("count", found.len() as i64);
                vec![reply]
            }
            // The player's own record, rendered by the one builder this era has
            // for it, so the World's path and the configured one send the same
            // shape. See `crate::playerinfo`.
            Message::ProfileDetail(profile) => {
                let mut reply = named("CMD_GET_PLAYERINFO", ResultCode::NoErr);
                let mut info = crate::playerinfo::PlayerInfo::from_profile(profile);
                self.player_profiles
                    .merge_into(wire_pid(profile.id.0), &mut info);
                if let Some(club) = self.ml_clubs.as_ref().and_then(|store| {
                    crate::pes2013_ml::Pes2013MlHandler::enabled(store.clone())
                        .club(wire_pid(profile.id.0))
                }) {
                    info = info.with_ml_club(&club);
                }
                if self.pes2011 {
                    info = info.with_competition_counts(profile.competitions);
                }
                // Send back what the client told us on this same connection,
                // rather than a number of this server's own choosing. A client
                // whose data pack is older than what it is told parks on "There
                // is a new Data Pack available" showing only a spinner, and
                // nothing this server picks can be right for every client.
                if let Some(seen) = self
                    .versions
                    .as_ref()
                    .and_then(|v| v.lock().unwrap_or_else(|e| e.into_inner()).clone())
                {
                    info.dlc_version = seen.dlc;
                    info.patch_version = seen.patch;
                }
                info.write_into(&mut reply);
                vec![reply]
            }
            // The id belongs in the reply. The client reads its own profile
            // back by id afterwards, and a creation that does not say which id
            // it made leaves the client to take one from elsewhere.
            Message::ProfileCreated { profile, .. } => {
                let mut reply = named("CMD_CREATE_PLAYER", ResultCode::NoErr);
                reply.set_num("pid", wire_pid(profile.id.0));
                vec![reply]
            }
            Message::ProfileDeleted { .. } => vec![named("CMD_DEL_PLAYER", ResultCode::NoErr)],

            // A player's match record, in whichever reply asked for it.
            Message::PlayerRecord(record) if self.match_records => vec![match record.view {
                pes_world::records::RecordView::MatchResults => {
                    crate::match_records::game_results_2013(record)
                }
                pes_world::records::RecordView::LastLogin => {
                    crate::match_records::last_login_2013(record)
                }
                pes_world::records::RecordView::FinishRate => {
                    crate::match_records::finish_rate_2013(record)
                }
                pes_world::records::RecordView::Profile
                | pes_world::records::RecordView::BeginnerRating => return Vec::new(),
            }],
            Message::QuickMatchNumbers(numbers) => {
                vec![crate::match_records::quick_match_numbers(numbers)]
            }
            Message::Ranking(ranking) if self.match_records => {
                vec![crate::match_records::ranking_2013(
                    ranking,
                    &crate::match_records::ranking_date(crate::pes2013_match::now()),
                )]
            }

            // The social acknowledgements. Each says only that it happened,
            // which is all the World has to report and, for these, all the
            // client asked.
            Message::FriendRequestSent => {
                vec![named("CMD_SEND_FRIENDREQ", ResultCode::NoErr)]
            }
            Message::FriendRequestFailed { reason } => {
                let mut reply = named("CMD_SEND_FRIENDREQ", ResultCode::Refused);
                // A withdrawn offer is a declined one to this era's clients.
                let reason = match reason {
                    pes_world::command::FriendFailure::Withdrawn => {
                        pes_world::command::FriendFailure::Declined
                    }
                    other => *other,
                };
                reply.set_text("reason", &format!("{reason:?}"));
                vec![reply]
            }
            Message::FriendRequestAnswered | Message::FriendRequestAccepted => {
                vec![named("CMD_REPLY_FRIENDREQ", ResultCode::NoErr)]
            }
            Message::FriendRequestCancelled => {
                vec![named("CMD_DEL_FRIENDREQ", ResultCode::NoErr)]
            }
            Message::FriendRemoved { .. } => vec![named("CMD_DEL_FRIEND", ResultCode::NoErr)],
            Message::PlayerBlocked => vec![named("CMD_ADD_BLACKLIST", ResultCode::NoErr)],
            Message::PlayerUnblocked => vec![named("CMD_DEL_BLACKLIST", ResultCode::NoErr)],

            // Communities.
            // `commu_id` is read by PES 2011's create handler (`0x5238e0`,
            // READ): without it the client shows "An error has occurred."
            // and never selects the community (OBSERVED 2026-10-15).
            Message::GroupCreated { group } => {
                let mut m = named("CMD_CREATE_COMMU", ResultCode::NoErr);
                m.set_num("commu_id", i64::from(group.0));
                vec![m]
            }
            Message::GroupApplied => vec![named("CMD_JOIN_COMMU", ResultCode::NoErr)],
            Message::GroupLeft => vec![named("CMD_WITHDRAW_COMMU", ResultCode::NoErr)],
            Message::GroupDisbanded => vec![named("CMD_DEL_COMMU", ResultCode::NoErr)],
            Message::GroupMemberKicked => {
                vec![named("CMD_DEL_COMMU_MEMBER", ResultCode::NoErr)]
            }
            Message::GroupMemberList(members) => {
                let mut reply = named("CMD_GET_COMMU_MEMBERLIST", ResultCode::NoErr);
                reply.set_num("member_num", members.len() as i64);
                vec![reply]
            }
            Message::GroupInfo(_) => vec![named("CMD_GET_COMMU_INFO", ResultCode::NoErr)],

            // A refusal has to name the command it refuses, because that is what
            // the client matches on. An operation this era does not send is not
            // rendered at all rather than guessed at.
            // A bare acceptance is the command's NOERR reply. Without it the
            // client's request waits for an answer that never comes.
            Message::Accepted { operation } => match command_of(*operation) {
                Some(command) => vec![named(command, ResultCode::NoErr)],
                None => Vec::new(),
            },
            Message::Rejected { operation, reason } => match command_of(*operation) {
                Some(command) => {
                    let mut reply = named(command, ResultCode::Refused);
                    if let Some(code) = room_refusal(command, *reason)
                        .or(login_refusal(command, *reason))
                        .or(friend_refusal(command, *reason))
                    {
                        reply.set_text(envelope::RESULT, code);
                    }
                    reply.set_text("reason", &format!("{reason:?}"));
                    vec![reply]
                }
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }
}

/// [`stable_id`], for a test that has to check two contexts agree on it.
pub fn stable_id_for(name: &str) -> u32 {
    stable_id(name)
}

/// A stable id for a name, so the same player is the same account across
/// connections.
///
/// A hash, because nothing here has a database to look a name up in, and every
/// account and profile already stored is keyed by it, so it cannot change. Two
/// names that collide would share an account; [`claim_account`] is what
/// refuses the second of them.
pub(crate) fn stable_id(name: &str) -> u32 {
    // FNV-1a, chosen for being short and stable rather than for any property of
    // its distribution.
    let mut hash: u32 = 0x811c_9dc5;
    for byte in name.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    // Masked to 31 bits so it stays positive as a profile id, which is signed on
    // the wire. An id that came back negative would be read as a very large
    // number or as an error by anything treating it as unsigned.
    (hash & 0x7fff_ffff).max(1)
}

/// Login names seen per [`stable_id`], for [`claim_account`].
fn account_claims() -> &'static std::sync::Mutex<std::collections::HashMap<u32, String>> {
    static CLAIMS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u32, String>>> =
        std::sync::OnceLock::new();
    CLAIMS.get_or_init(Default::default)
}

/// Names [`claim_account`] remembers at once, when the store keeps none.
/// **Chosen**: some megabytes at most, a bound on what a flood of logins under
/// invented names can cost in `auth.mode = "open"`. Past it, a name nobody has
/// claimed is admitted without being remembered, so the check degrades for new
/// names rather than locking players out.
pub const MAX_ACCOUNT_CLAIMS: usize = 200_000;

/// Whether `name` may log in to the account [`stable_id`] gives it: true
/// unless a different name already holds that id.
///
/// The store's answer wins when it has one, because it outlives the process;
/// otherwise the first name this process saw holds the id.
pub(crate) fn claim_account(store: Option<&std::sync::Arc<dyn ProfileStore>>, name: &str) -> bool {
    let id = stable_id(name);
    if let Some(owned) = store.and_then(|s| s.claim_name(pes_world::ids::UserId(id), name)) {
        return owned;
    }
    let mut claims = account_claims().lock().unwrap_or_else(|e| e.into_inner());
    match claims.get(&id) {
        Some(owner) => owner == name,
        None => {
            if claims.len() < MAX_ACCOUNT_CLAIMS {
                claims.insert(id, name.to_string());
            }
            true
        }
    }
}

/// [`claim_account`], for a test that has to show a collision is refused.
pub fn claim_account_for(name: &str) -> bool {
    claim_account(None, name)
}

/// The client's own error name for a room refusal, where its table for the
/// command lists one that says why.
///
/// The per-command lists are PES 2013's (inferred, read from the client:
/// `corpus/pes2013/reference/command-errors.txt`); a name the command's list
/// does not carry is never sent, and anything unmapped stays `ERR_REFUSED`.
fn room_refusal(command: &str, reason: pes_world::command::Reject) -> Option<&'static str> {
    use pes_world::command::Reject;
    let code = match reason {
        Reject::NoSuchRoom => "ERR_ROOMNOTFOUND",
        Reject::RoomFull => "ERR_ROOMISFULL",
        Reject::WrongPassword => "ERR_PASSWDINCORRECT",
        Reject::AlreadyInRoom => "ERR_ALREADYINROOM",
        Reject::NotInRoom => "ERR_NOTINROOM",
        Reject::NotRoomOwner | Reject::NoRoomOwner => "ERR_NOTROOMOWNER",
        Reject::CannotTargetSelf => "ERR_PLAYERISONESELF",
        Reject::PlayerNotHere => "ERR_TARGETPLAYERNOTEXIST",
        Reject::TooManyRooms => "ERR_ROOMTOOMANY",
        Reject::NameTooLong => "ERR_INVALIDARG",
        Reject::WrongPhase => "ERR_ROOMSTATNOTMATCH",
        Reject::NotSearching => "ERR_MATCHPHASE",
        // CHOSEN: the client lists no invitation refusal for `CMD_JOIN_ROOM`,
        // so a player not invited to an invite-only room is told the room has
        // no seat for them. A client read of its join result handler would
        // show whether it has a better-fitting message.
        Reject::NotInvited => "ERR_ROOMISFULL",
        _ => return None,
    };
    let listed: &[&str] = match command {
        "CMD_CREATEJOIN_ROOM" => &["ERR_ALREADYINROOM", "ERR_INVALIDARG", "ERR_ROOMTOOMANY"],
        "CMD_JOIN_ROOM" => &[
            "ERR_ALREADYINROOM",
            "ERR_INVALIDARG",
            "ERR_PASSWDINCORRECT",
            "ERR_ROOMISFULL",
            "ERR_ROOMNOTFOUND",
            "ERR_ROOMSTATNOTMATCH",
        ],
        "CMD_KICK_ROOMMEMBER" => &[
            "ERR_NOTINROOM",
            "ERR_NOTROOMOWNER",
            "ERR_PLAYERISONESELF",
            "ERR_ROOMSTATNOTMATCH",
            "ERR_TARGETPLAYERNOTEXIST",
        ],
        "CMD_CHANGE_ROOMNAME" => &[
            "ERR_INVALIDARG",
            "ERR_NOTINROOM",
            "ERR_NOTROOMOWNER",
            "ERR_ROOMNOTFOUND",
        ],
        "CMD_LEAVE_ROOM" => &["ERR_ROOMNOTFOUND"],
        "CMD_CANCEL_STARTQUICKMATCH_NTL" | "CMD_CANCEL_STARTQUICKMATCH" => {
            &["ERR_MATCHPHASE", "ERR_NOTFOUNDCLIENT"]
        }
        _ => &[],
    };
    listed.contains(&code).then_some(code)
}

/// The client's own error name for a refused friend request, where its table
/// for `CMD_SEND_FRIENDREQ` lists one that says why
/// (`corpus/pes2013/reference/command-errors.txt`: the list is full, the two
/// are already friends, a request between them is waiting). The mapping is
/// CHOSEN; a name the list does not carry is never sent.
fn friend_refusal(command: &str, reason: pes_world::command::Reject) -> Option<&'static str> {
    use pes_world::command::Reject;
    if command != "CMD_SEND_FRIENDREQ" {
        return None;
    }
    match reason {
        Reject::FriendListFull => Some("ERR_FRIENDCOUNTFULL"),
        Reject::AlreadyFriends => Some("ERR_INFRIENDLIST"),
        Reject::RequestPending => Some("ERR_FRIEND_PERMISSION_WAITING_STATE"),
        _ => None,
    }
}

/// The result a refused `CMD_LOGIN` carries, so the client shows the dialog
/// its own table pairs with it instead of the generic one.
///
/// READ from the PES 2021 client (`corpus/pes2021/reference/error-dialogs.txt`):
/// its login task treats `ERR_LOGIN_FAILED` as a login failure ("Unable to
/// login. Account verification failed.") and any other result as one for the
/// command's own text, which for `ERR_ALREADYLOGGEDIN` is "Account verification
/// failed." with a request to try again later. Both names are also in PES
/// 2013's list for `CMD_LOGIN` (`corpus/pes2013/reference/command-errors.txt`).
fn login_refusal(command: &str, reason: pes_world::command::Reject) -> Option<&'static str> {
    use pes_world::command::Reject;
    if command != "CMD_LOGIN" {
        return None;
    }
    match reason {
        Reject::AlreadyLoggedIn => Some("ERR_ALREADYLOGGEDIN"),
        Reject::NotAuthenticated => Some("ERR_LOGIN_FAILED"),
        _ => None,
    }
}

/// The command a refused or accepted operation is answered on.
fn command_of(operation: Operation) -> Option<&'static &'static str> {
    // `&&str`, because a refusal's name is borrowed as a one-element slice by
    // [`answers_any`] and a temporary cannot be.
    Some(match operation {
        Operation::Authenticate => &"CMD_LOGIN",
        Operation::SelectProfile | Operation::SelectProfileSlot => &"CMD_SET_CURRENTPLAYER",
        Operation::ListLobbies => &"CMD_GET_BLOCKLIST",
        Operation::JoinLobby => &"CMD_JOIN_BLOCK",
        Operation::ListRooms => &"CMD_GET_ROOMLIST",
        Operation::CreateRoom => &"CMD_CREATEJOIN_ROOM",
        Operation::JoinRoom => &"CMD_JOIN_ROOM",
        Operation::LeaveRoom => &"CMD_LEAVE_ROOM",
        Operation::SetRoomName => &"CMD_CHANGE_ROOMNAME",
        Operation::Chat => &"CMD_SEND_TEXTCHAT",
        Operation::LookupPeer => &"CMD_GET_IPANDPORT",
        Operation::RequestPeerAddresses => &"CMD_REQWATCHL_ROOMPLAYERLIST_NTL",
        Operation::KickFromRoom => &"CMD_KICK_ROOMMEMBER",
        Operation::SetParticipation => &"CMD_ENTRY_GAME",
        Operation::CancelQuickMatch => &"CMD_CANCEL_STARTQUICKMATCH_NTL",
        // Routed to the World as of this change, so a refusal from it has a
        // command name to carry back.
        Operation::ListFriends => &"CMD_GET_FRIENDLIST",
        Operation::AddFriend => &"CMD_SEND_FRIENDREQ",
        Operation::RespondToFriendRequest => &"CMD_REPLY_FRIENDREQ",
        Operation::CancelFriendRequest => &"CMD_DEL_FRIENDREQ",
        Operation::RemoveFriend => &"CMD_DEL_FRIEND",
        Operation::BlockPlayer => &"CMD_ADD_BLACKLIST",
        Operation::UnblockPlayer => &"CMD_DEL_BLACKLIST",
        Operation::SearchPlayers => &"CMD_SEARCH_PLAYER",
        Operation::GetProfileDetail => &"CMD_GET_PLAYERINFO",
        Operation::ListProfiles => &"CMD_GET_PLAYERLIST",
        Operation::ListInbox => &"CMD_GET_SHORTMAILLIST",
        Operation::ListSocial => &"CMD_GET_FRIENDLIST",
        Operation::UpdateMatchRejects => &"CMD_SET_MATCHREJECTPID",
        Operation::ListMatchRejects => &"CMD_GET_MATCHREJECTLIST",
        Operation::SendMail => &"CMD_SEND_SHORTMAIL",
        Operation::ListMail => &"CMD_GET_SHORTMAILLIST",
        Operation::ListSentMail => &"CMD_GET_SENDSHORTMAILLIST",
        Operation::ReadMail => &"CMD_GET_SHORTMAIL",
        Operation::ReadSentMail => &"CMD_GET_SENDSHORTMAIL",
        Operation::DeleteMail => &"CMD_DEL_SHORTMAIL",
        Operation::DeleteSentMail => &"CMD_DEL_SENDSHORTMAIL",
        Operation::CreateProfile => &"CMD_CREATE_PLAYER",
        Operation::DeleteProfile => &"CMD_DEL_PLAYER",
        Operation::CreateGroup => &"CMD_CREATE_COMMU",
        Operation::ApplyToGroup => &"CMD_JOIN_COMMU",
        Operation::LeaveGroup => &"CMD_WITHDRAW_COMMU",
        Operation::DisbandGroup => &"CMD_DEL_COMMU",
        Operation::ListGroupMembers => &"CMD_GET_COMMU_MEMBERLIST",
        Operation::GetGroupInfo => &"CMD_GET_COMMU_INFO",
        Operation::KickFromGroup => &"CMD_DEL_COMMU_MEMBER",
        Operation::SearchGroups => &"CMD_GET_JOINEDCOMMULIST",
        _ => return None,
    })
}

/// A reply naming its command and result, with no `rqid` yet.
pub(crate) fn named(command: &str, result: ResultCode) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, result.as_str());
    m
}

/// The player id a command names, under whichever spelling it uses.
///
/// Four names for one idea. The client's own command table has `to_pid` on
/// `CMD_SEND_FRIENDREQ`, `from_pid` on `CMD_DEL_FRIEND` and `CMD_REPLY_FRIENDREQ`
/// and a plain `pid` elsewhere, and the extraction has no entry at all for the
/// blacklist pair. Reading whichever is present is not laxity: the alternative
/// is a mapping per command built on a table that is known to be incomplete, and
/// a command that silently fails to find its target.
///
/// Text as well as number, because `CMD_SEND_FRIENDREQ` sends its `to_pid` as
/// text where everything else sends a number.
pub(crate) fn pid(request: &KvMessage) -> Option<ProfileId> {
    for key in ["to_pid", "from_pid", "pid", "target_pid"] {
        if let Some(n) = request.num(key) {
            return Some(ProfileId(n as i32));
        }
        if let Some(n) = request.text(key).and_then(|t| t.parse::<i32>().ok()) {
            return Some(ProfileId(n));
        }
    }
    None
}

/// The community a command names. Same reasoning as [`pid`].
fn group(request: &KvMessage) -> Option<pes_world::ids::GroupId> {
    for key in ["commu_id", "group_id", "id"] {
        if let Some(n) = request.num(key) {
            return Some(pes_world::ids::GroupId(n as i32));
        }
        if let Some(n) = request.text(key).and_then(|t| t.parse::<i32>().ok()) {
            return Some(pes_world::ids::GroupId(n));
        }
    }
    None
}

/// A field that is absent or empty, read as "not set".
///
/// An empty password is not a password. The client sends the field either way.
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn optional(request: &KvMessage, key: &str) -> Option<String> {
    request
        .text(key)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

impl ContextHandler for WorldBridge {
    fn context(&self) -> Context {
        Context::Lobby
    }

    fn commands(&self) -> &'static [&'static str] {
        BRIDGED
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        // Every one of these reaches real state, and the reply carries fields the
        // decompile did not resolve. Working, and not finished.
        BRIDGED.contains(&command).then_some(Fidelity::Partial)
    }

    /// Nothing here answers from configuration.
    ///
    /// A bridged command produces a `World` command, and the reply comes back
    /// through `render`. Returning `None` is what tells the service to route it
    /// rather than answer it.
    fn answer(&self, _request: &KvMessage) -> Option<KvMessage> {
        None
    }

    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        self.command_for(conn, request)
    }

    /// `CMD_SEND_IPANDPORT_NTL` is answered by the menu handler, which is what
    /// the client needs, and its addresses are kept in the World too, which is
    /// what every other member of a room is later given.
    ///
    /// With list watches, entering a room also re-sends the room list, to the
    /// player who entered and to the rest of the block. The client counts a
    /// room's members from its room store and nothing but the room list writes
    /// that store (see [`crate::pes2013_lists`]); the World tells a room's
    /// creator only that it joined.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.enabled {
            return None;
        }
        self.own.set(conn);
        match request.command()? {
            // Two settings the menu answers and keeps for the player, stored
            // through the World so they outlive the process. See
            // `crate::matchmaking` and `crate::player_profile`.
            "CMD_SET_QUICKMATCHOPTION" if self.list_watches => Some(Command::SaveProfileData {
                conn,
                key: crate::matchmaking::PES2013_QUICKMATCH_KEY.into(),
                fields: crate::matchmaking::QuickMatchOption::from_request(
                    request,
                    &crate::matchmaking::PES2013_QUICKMATCH_FIELDS,
                )
                .to_fields(),
            }),
            "CMD_SET_PLAYERPROFILE" if self.list_watches => {
                let fields = crate::player_profile::fields_of(request);
                (!fields.is_empty()).then(|| Command::SaveProfileData {
                    conn,
                    key: crate::player_profile::PES2013_PLAYER_PROFILE_KEY.into(),
                    fields,
                })
            }
            // PES 2010 asks for the room list once, on entering the block
            // (OBSERVED: going back to the Match Room List sends nothing), so
            // a room's appearance and every change to it reach the block as
            // pushes; see `crate::pes2010::room_changed`. The room's own
            // members included: PES 2013's client counts a room's members
            // from its room store, which only the room list writes (READ, see
            // `with_list_watches`'s relist above), and PES 2010's owner, never
            // sent its own room, kept Start Match disabled with a second
            // player seated (OBSERVED, 2026-10-08). That 2010 reads it the
            // same way is INFERRED from that.
            "CMD_CREATEJOIN_ROOM" | "CMD_JOIN_ROOM" | "CMD_CHANGE_ROOMNAME" if self.pes2010 => {
                Some(Command::AnnounceRoomToAll {
                    conn,
                    at_ms: now_ms(),
                })
            }
            // What the owner decides for the match goes to every player, the
            // owner included, as PES 2010's `CMD_WATCH_DECIDE_*` pushes (see
            // `crate::pes2010::decide_game`). Before them both clients sent
            // `CMD_SEND_ABNORMALEND` half a second after `CMD_SET_GAMEMEMBER`
            // with the peer link up (OBSERVED, 2026-10-08).
            "CMD_SET_GAMEMEMBERENV" | "CMD_SET_GAMEMEMBER" if self.pes2010 => {
                let owner = client_views()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&conn)
                    .and_then(|v| v.selected)?;
                let (pushes, to) = if request.command() == Some("CMD_SET_GAMEMEMBERENV") {
                    let (push, to) = crate::pes2010::decide_player_env(owner, request)?;
                    (vec![push], to)
                } else {
                    crate::pes2010::decide_game(owner)?
                };
                let data = pushes
                    .iter()
                    .map(KvMessage::to_payload)
                    .collect::<Vec<_>>()
                    .join("\n");
                let notice = Command::SendNotice {
                    conn,
                    to,
                    data,
                    channel: pes_world::command::NoticeChannel::Decided,
                };
                // The sides are also the match's report; see `crate::pes2013_match`.
                let report =
                    crate::pes2013_match::report(request).map(|report| Command::ReportMatch {
                        conn,
                        report,
                        at: crate::pes2013_match::now(),
                    });
                Some(match report {
                    Some(report) => Command::Batch(vec![report, notice]),
                    None => notice,
                })
            }
            "CMD_SET_GAMEENV" if self.pes2010 || self.pes2011 => {
                let selected = client_views()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&conn)
                    .and_then(|v| v.selected);
                if let Some(owner) = selected {
                    if self.pes2010 {
                        crate::pes2010::remember_game_env(owner, request);
                    } else {
                        crate::pes2011::remember_game_env(owner, request);
                    }
                }
                Some(Command::RefreshRoomRecord { conn })
            }
            // PES 2010 reports its addresses when it enters a block, and
            // nowhere else; see `crate::pes2010::join_block_addresses`.
            "CMD_JOIN_BLOCK" if self.pes2010 => Some(Command::ReportAddresses {
                conn,
                addresses: crate::pes2010::join_block_addresses(request)?,
            }),
            "CMD_SEND_IPANDPORT" if self.list_watches => Some(Command::ReportAddresses {
                conn,
                addresses: crate::pes2010::join_block_addresses(request)?,
            }),
            "CMD_SEND_IPANDPORT_NTL" => Some(Command::ReportAddresses {
                conn,
                addresses: ntl_report(request)?,
            }),
            // The rest of the block, and whoever is already in the room, are
            // shown the room's new membership or name the same way: nothing
            // else updates their room store either.
            "CMD_CREATEJOIN_ROOM" | "CMD_JOIN_ROOM" | "CMD_CHANGE_ROOMNAME"
                if self.list_watches =>
            {
                Some(Command::RelistRoom {
                    conn,
                    at_ms: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0),
                })
            }
            // PES 2013 has no command for leaving a block: backing out to the
            // lobby list sends CMD_LEAVE_LOBBY, which the menu acknowledges.
            // The World's lobby is the block, and a player it still counted in
            // one was refused the next CMD_JOIN_BLOCK as AlreadyInLobby,
            // "An unexpected problem has occurred" on screen (observed).
            "CMD_LEAVE_LOBBY" if self.list_watches => Some(Command::LeaveLobby { conn }),
            // The community's description is the World's group comment. Its
            // `commu_id` is the community's name as text, not an id, so the
            // group is the one the World has for this player.
            "CMD_SET_COMMU_OPTION" if self.list_watches => Some(Command::SetGroupComment {
                conn,
                comment: request.text("commu_description")?.to_string(),
            }),
            // What the host reports about the match, kept by the World so it
            // can send both players the result. See `crate::pes2013_match`.
            command
                if (self.list_watches || self.pes2010)
                    && crate::pes2013_match::reports(command) =>
            {
                crate::client_error::note_request(conn.0, request);
                Some(Command::ReportMatch {
                    conn,
                    report: crate::pes2013_match::report(request)?,
                    at: crate::pes2013_match::now(),
                })
            }
            // Relayed to the room members it names; the client's own reply is
            // the catalog's acknowledgement.
            "CMD_SEND_NOTICE" if self.list_watches => {
                let to = match request.get("pid_list") {
                    Some(pes_proto::kv::KvValue::Array(pids)) => pids
                        .iter()
                        .filter_map(|p| p.as_i64())
                        .map(|p| ProfileId(p as i32))
                        .collect(),
                    _ => Vec::new(),
                };
                let data = request.text("data").unwrap_or("").to_string();
                Some(Command::SendNotice {
                    conn,
                    to,
                    data,
                    channel: Default::default(),
                })
            }
            _ => None,
        }
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        self.render(message)
    }

    fn render_world_for(&self, conn: ConnId, message: &Message) -> Vec<KvMessage> {
        self.render_to(Some(conn), message)
    }

    fn render_world_shared(&self, conn: ConnId, message: &Message) -> SharedRender {
        if !self.enabled || self.pes2010 || !self.list_watches {
            return SharedRender::Owned(self.render_to(Some(conn), message));
        }
        let mut shared = None;
        let replies = self.render_to_with(Some(conn), message, Some(&mut shared));
        match shared {
            Some(list) => SharedRender::Shared(list),
            None => SharedRender::Owned(replies),
        }
    }

    fn renders_per_connection(&self) -> bool {
        self.enabled && (self.list_watches || self.pes2010)
    }

    /// The phantom's half of the notice exchange: a client that sends
    /// `CMD_SEND_NOTICE` to the phantom is waiting for the phantom's own notice
    /// (see [`crate::pes2013_lists::notice`]).
    ///
    /// Between real players the World relays each notice
    /// ([`Command::SendNotice`]); the phantom is not in the World, so it
    /// answers here.
    fn follow_up(&self, request: &KvMessage, _reply: &KvMessage) -> Vec<KvMessage> {
        if self.pes2010 && request.command() == Some(crate::pes2010::FORFEIT_REPORT) {
            let owner = self.own.get().and_then(|conn| {
                client_views()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_mut(&conn)
                    .and_then(|v| v.result_owner.take())
            });
            return owner
                .map(|o| vec![crate::pes2010::room_state_waiting(o)])
                .unwrap_or_default();
        }
        let Some(ph) = phantom().filter(|_| self.list_watches) else {
            return Vec::new();
        };
        if request.command() != Some("CMD_SEND_NOTICE") {
            return Vec::new();
        }
        let to_phantom = match request.get("pid_list") {
            Some(pes_proto::kv::KvValue::Array(pids)) => {
                pids.iter().any(|p| p.as_i64() == Some(i64::from(ph.pid)))
            }
            _ => false,
        };
        if to_phantom {
            vec![crate::pes2013_lists::notice(&ph.pid.to_string())]
        } else {
            Vec::new()
        }
    }

    fn routes_to_world(&self) -> bool {
        self.enabled
    }

    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        // From this recipient's own outstanding watches, never from the request
        // that caused the event. See `pes_runtime::parked`.
        // Every command this message could be answering, in order, and the
        // first this connection actually has outstanding wins. See
        // [`answers_any`].
        let mut asked = answers_any(message).iter().filter_map(|c| parked.get(c));
        if answered_by_newest(message) {
            return asked.max().unwrap_or(UNSOLICITED);
        }
        asked.next().unwrap_or(UNSOLICITED)
    }

    fn forget(&self, conn: ConnId) {
        client_views()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&conn);
    }
}

/// The `channel` (`BLOCK` in a lobby, `ROOM` in a room; OBSERVED, enum 0x02)
/// each sender's last chat line named, which PES 2010 wants back on the line
/// it is delivered as `channel`.
fn chat_scenes() -> &'static std::sync::Mutex<std::collections::HashMap<ProfileId, String>> {
    static SCENES: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<ProfileId, String>>,
    > = std::sync::OnceLock::new();
    SCENES.get_or_init(Default::default)
}

/// Every connection's [`ClientView`], by connection.
///
/// Process-wide because the instance that parses a connection's requests and
/// the one that renders replies to it are different objects: the runtime renders
/// through one profile per title for every recipient
/// (`pes_runtime::TitleProfile::render_for`). Released on disconnect by
/// [`ContextHandler::forget`] above, reached from
/// `pes_runtime::dispatch::Dispatcher::remove`.
fn client_views() -> &'static std::sync::Mutex<std::collections::HashMap<ConnId, ClientView>> {
    static VIEWS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<ConnId, ClientView>>,
    > = std::sync::OnceLock::new();
    VIEWS.get_or_init(Default::default)
}

/// The lobby player list a connection was last sent.
pub fn users_of(conn: ConnId) -> std::sync::Arc<Vec<pes_world::model::Profile>> {
    client_views()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&conn)
        .map(|v| v.users.clone())
        .unwrap_or_default()
}

/// The rooms of its lobby that a connection was last sent, for an answer that
/// is built from the rooms and is not a World message of its own.
pub(crate) fn rooms_seen_by(conn: ConnId) -> Vec<pes_world::model::RoomDetail> {
    client_views()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&conn)
        .map(|v| v.rooms.clone())
        .unwrap_or_default()
}

/// The lobby player lists the connections hold, shared.
///
/// Every connection in a lobby sees the same sequence of arrivals and
/// departures, so their lists are equal; keeping one `Vec` per connection made
/// memory grow with the square of the lobby (164 MB at 242 players, OBSERVED)
/// and rebuilt the same list for each. A connection's list is an `Arc`, and
/// the result of applying one change to a given list is computed once and
/// handed to every connection that applies it. The `Arc`'s address is also the
/// key the rendered list and its encoded frames are cached under.
#[derive(Debug, Default)]
struct LobbyUsers {
    transitions: Vec<Transition>,
    /// The lists most recently produced, so a list sent whole (a player's
    /// entry) that equals one joins the shared one instead of starting its
    /// own. Several, because lobbies of other titles and blocks interleave.
    recent: Vec<std::sync::Arc<Vec<pes_world::model::Profile>>>,
    /// The rendered player list for one `Arc` of users and PES 2012 or not.
    rendered: Vec<(
        std::sync::Arc<Vec<pes_world::model::Profile>>,
        bool,
        std::sync::Arc<KvMessage>,
    )>,
}

#[derive(Debug)]
struct Transition {
    from: std::sync::Arc<Vec<pes_world::model::Profile>>,
    change: Change,
    to: std::sync::Arc<Vec<pes_world::model::Profile>>,
}

#[derive(Debug, PartialEq)]
enum Change {
    Arrived(Box<pes_world::model::Profile>),
    Left(ProfileId),
}

/// Distinct lists kept while their changes are still being applied. A lobby is
/// at one list at a time; a few more cover a connection that is a step behind
/// (CHOSEN).
const LOBBY_USERS_KEPT: usize = 8;

type UserList = std::sync::Arc<Vec<pes_world::model::Profile>>;

impl LobbyUsers {
    fn remember(&mut self, list: &UserList) {
        if let Some(at) = self
            .recent
            .iter()
            .position(|r| std::sync::Arc::ptr_eq(r, list))
        {
            self.recent.remove(at);
        }
        if self.recent.len() >= LOBBY_USERS_KEPT {
            self.recent.remove(0);
        }
        self.recent.push(list.clone());
    }

    fn find(&self, users: &[pes_world::model::Profile]) -> Option<UserList> {
        self.recent
            .iter()
            .rev()
            .find(|r| r.as_slice() == users)
            .cloned()
    }

    fn step(
        &mut self,
        from: &UserList,
        is: impl Fn(&Change) -> bool,
        change: impl FnOnce() -> Change,
        apply: impl FnOnce(&mut Vec<pes_world::model::Profile>),
    ) -> UserList {
        if let Some(t) = self
            .transitions
            .iter()
            .find(|t| std::sync::Arc::ptr_eq(&t.from, from) && is(&t.change))
        {
            let to = t.to.clone();
            self.remember(&to);
            return to;
        }
        let mut next = (**from).clone();
        apply(&mut next);
        // A change that leaves the list as it was shares the list it was
        // applied to.
        let to = if next == **from {
            from.clone()
        } else {
            match self.find(&next) {
                Some(known) => known,
                None => std::sync::Arc::new(next),
            }
        };
        if self.transitions.len() >= LOBBY_USERS_KEPT {
            self.transitions.remove(0);
        }
        self.transitions.push(Transition {
            from: from.clone(),
            change: change(),
            to: to.clone(),
        });
        self.remember(&to);
        to
    }
}

/// The process-wide [`LobbyUsers`]. A change is applied to a connection's list
/// under this lock, so the work a lobby does per arrival is one comparison of
/// the list's address per connection.
struct SharedLobbyUsers(std::sync::Mutex<LobbyUsers>);

fn lobby_users() -> &'static SharedLobbyUsers {
    static USERS: std::sync::OnceLock<SharedLobbyUsers> = std::sync::OnceLock::new();
    USERS.get_or_init(|| SharedLobbyUsers(Default::default()))
}

impl SharedLobbyUsers {
    fn lock(&self) -> std::sync::MutexGuard<'_, LobbyUsers> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn intern(&self, users: &[pes_world::model::Profile]) -> UserList {
        let mut this = self.lock();
        if let Some(known) = this.find(users) {
            this.remember(&known);
            return known;
        }
        let list = std::sync::Arc::new(users.to_vec());
        this.remember(&list);
        list
    }

    fn arrived(&self, from: &UserList, profile: &pes_world::model::Profile) -> UserList {
        self.lock().step(
            from,
            |c| matches!(c, Change::Arrived(p) if **p == *profile),
            || Change::Arrived(Box::new(profile.clone())),
            |users| {
                users.retain(|u| u.id != profile.id);
                users.push(profile.clone());
            },
        )
    }

    fn left(&self, from: &UserList, id: ProfileId) -> UserList {
        self.lock().step(
            from,
            |c| matches!(c, Change::Left(left) if *left == id),
            || Change::Left(id),
            |users| users.retain(|u| u.id != id),
        )
    }
}

/// The `CMD_REQWATCHL_BLOCKPLAYERLIST` push for a list of users, built once
/// per list and title spelling and shared by every connection holding it.
fn player_list_for(users: &UserList, pes2012: bool) -> std::sync::Arc<KvMessage> {
    let mut this = lobby_users().lock();
    if let Some((_, _, list)) = this
        .rendered
        .iter()
        .find(|(u, p, _)| std::sync::Arc::ptr_eq(u, users) && *p == pes2012)
    {
        return list.clone();
    }
    let mut list = crate::pes2013_lists::block_player_list(users, None);
    if pes2012 {
        crate::pes2013_lists::pes2012_block_players(&mut list);
    }
    let list = std::sync::Arc::new(list);
    if this.rendered.len() >= LOBBY_USERS_KEPT {
        this.rendered.remove(0);
    }
    this.rendered.push((users.clone(), pes2012, list.clone()));
    list
}

/// The lobby and room lists as one PES 2013 client holds them.
///
/// Its list parsers replace their whole store with each message (the lobby
/// player list at `FUN_00555720`, the room list at `FUN_00551f80`), while the
/// World reports changes one at a time. So each connection keeps the lists it
/// was last sent, applies each change, and is sent the whole list again.
#[derive(Debug)]
pub struct ClientView {
    /// Shared between every connection in the same state, see [`LobbyUsers`].
    pub users: std::sync::Arc<Vec<pes_world::model::Profile>>,
    pub rooms: Vec<pes_world::model::RoomDetail>,
    /// The room this client is in, once it has joined one.
    pub room: Option<RoomId>,
    /// Which command the next `RoomJoined` answers.
    pub room_request: &'static str,
    /// Which command this client last asked for its room list with, so a
    /// refusal of the list is named after the request and not after the
    /// older `CMD_GET_ROOMLIST`.
    pub room_list_request: &'static str,
    /// The quick match room this client was paired into, and its members' pids
    /// in matching order (the owner first).
    pub quick_match: Option<(RoomId, Vec<i64>)>,
    /// Whether this client cancels a quick match search as
    /// `CMD_CANCEL_STARTQUICKMATCH` (PES 2010 to PES 2012), not the `_NTL`
    /// name PES 2013 uses. The profile a connection is served as can be the
    /// default of a shared port (PES 2013) and not the title that is playing,
    /// so the reply follows the request's name.
    pub plain_cancel: bool,
    /// The profile the World says this client selected. See
    /// [`selected_profile`].
    pub selected: Option<ProfileId>,
    /// Whether this client's `CMD_KICK_ROOMMEMBER` is waiting on the World.
    pub kicking: bool,
    /// The `rqid` of this client's `CMD_GET_LOBBYLIST`, while it waits. The
    /// World answers it and `CMD_GET_BLOCKLIST` with the same message.
    pub lobby_list: Option<i64>,
    /// The `rqid` of this client's last `CMD_SEND_TEXTCHAT`, until its own
    /// line comes back from the World.
    pub chat: Option<i64>,
    /// The room this client was last sent a room player list for, and the
    /// pids in it, so a member who leaves can be taken out of it.
    pub room_players: Option<(RoomId, Vec<i64>)>,
    /// The lobbies this client was last listed, in list order, for a
    /// `CMD_JOIN_BLOCK` that names its block by position.
    pub blocks: Vec<LobbyId>,
    /// PES 2010: the `rqid` of this client's `CMD_JOIN_ROOM`, and the room it
    /// joined while its reply waits for the member addresses that follow.
    /// See [`crate::pes2010::join_room_reply`].
    pub join_rqid: Option<i64>,
    /// The `rqid` of this client's outstanding `CMD_GET_BLACKLIST`, which
    /// PES 2010 answers from the same World message as its friend list.
    pub blacklist_rqid: Option<i64>,
    pub pending_join: Option<RoomId>,
    /// PES 2010: the `rqid` of this client's `CMD_GET_GAMEADDPOINT`, while
    /// the result it asks for is re-sent. See [`crate::pes2010::game_add_point`].
    pub addpoint_rqid: Option<i64>,
    /// PES 2010: the room owner this client was last told, by the match's
    /// `RESULT` push or an owner change, while its room has a result out.
    /// See [`crate::pes2010::room_state_waiting`].
    pub result_owner: Option<i64>,
}

impl Default for ClientView {
    fn default() -> Self {
        Self {
            users: Default::default(),
            rooms: Vec::new(),
            room: None,
            room_request: "CMD_CREATEJOIN_ROOM",
            room_list_request: "CMD_GET_ROOMLIST",
            quick_match: None,
            plain_cancel: false,
            selected: None,
            kicking: false,
            lobby_list: None,
            chat: None,
            room_players: None,
            blocks: Vec::new(),
            join_rqid: None,
            blacklist_rqid: None,
            pending_join: None,
            addpoint_rqid: None,
            result_owner: None,
        }
    }
}

impl ClientView {
    /// Apply a list change. True when the message changes a list this
    /// client holds, so that list is due again.
    pub fn apply(&mut self, message: &Message) -> bool {
        match message {
            Message::LobbyUserList { users, .. } => {
                self.users = lobby_users().intern(users);
            }
            Message::LobbyOccupantArrived { profile } => {
                self.users = lobby_users().arrived(&self.users, profile);
            }
            Message::LobbyOccupantLeft { profile } => {
                self.users = lobby_users().left(&self.users, *profile);
            }
            Message::RoomList(rooms) => self.rooms = rooms.clone(),
            Message::RoomUpdated(detail) => {
                self.rooms.retain(|r| r.id != detail.id);
                if !detail.occupants.is_empty() {
                    self.rooms.push(detail.clone());
                }
            }
            Message::RoomOccupantArrived { profile } => {
                let Some(room) = self.own_room() else {
                    return false;
                };
                if !room.occupants.iter().any(|o| o.profile == *profile) {
                    let position = room.occupants.len() as u8;
                    room.occupants.push(pes_world::model::RoomOccupant {
                        profile: *profile,
                        is_owner: false,
                        is_match_starter: false,
                        side: None,
                        spectator: true,
                        position,
                        participant_slot: None,
                    });
                }
            }
            Message::RoomOccupantLeft { profile, .. } => {
                let Some(room) = self.own_room() else {
                    return false;
                };
                room.occupants.retain(|o| o.profile != *profile);
                for (i, o) in room.occupants.iter_mut().enumerate() {
                    o.position = i as u8;
                    o.is_owner = i == 0;
                }
            }
            _ => return false,
        }
        true
    }

    fn own_room(&mut self) -> Option<&mut pes_world::model::RoomDetail> {
        let id = self.room?;
        self.rooms.iter_mut().find(|r| r.id == id)
    }
}

/// One member of a PES 2013 room player list. See the `PeerAddresses` arm of
/// `WorldBridge::render`.
fn roomplayer_entry(peer: &pes_world::model::PeerRecord) -> KvMessage {
    let ntl = peer.addresses.ntl.clone().unwrap_or_default();
    let address = |sa_data: &str| {
        let mut a = KvMessage::new();
        a.set_num("address_family", 1);
        a.set_text("sa_data", sa_data);
        a
    };
    let mut entry = KvMessage::new();
    entry.set_num("pid", wire_pid(peer.profile.0));
    entry.set_num("ntl_nat_type", ntl.nat_type);
    entry.set_record("host_addr", address(&ntl.host));
    entry.set_record("reflexive_addr", address(&ntl.reflexive));
    entry.set_record("relayed_addr", address(&ntl.relayed));
    entry
}

/// What a PES 2013 client reports in `CMD_SEND_IPANDPORT_NTL`, as the World
/// keeps it. `None` if the request carries no host address, which is the one
/// part a peer cannot do without.
pub(crate) fn ntl_report(request: &KvMessage) -> Option<pes_world::model::PeerAddresses> {
    let sa_data = |key: &str| {
        request
            .record(key)
            .and_then(|r| r.text("sa_data"))
            .map(str::to_string)
            .unwrap_or_default()
    };
    let host = sa_data("host_addr");
    if host.is_empty() {
        return None;
    }
    let ntl = pes_world::model::NtlAddresses {
        nat_type: request.num("ntl_nat_type").unwrap_or(0),
        host,
        reflexive: sa_data("reflexive_addr"),
        relayed: sa_data("relayed_addr"),
    };
    Some(pes_world::model::PeerAddresses {
        ntl: Some(ntl),
        ..Default::default()
    })
}

/// A player who is not there, for tracing what a client does with a peer.
///
/// **Debug only, off unless `PES13_PHANTOM` is set**, as `<pid>@<ipv4>:<port>`
/// (for example `900@192.168.0.149:5740`). When set, every PES 2013 room
/// player list gains one more member with that pid, whose host, reflexive and
/// relayed addresses all point at that endpoint. Put a UDP listener there and
/// it sees whatever the client sends the other player: NTL, and whatever
/// follows. Nothing else about the phantom exists - no profile, no lobby
/// presence, no match - so a client that asks the server about it gets what
/// the server says about a stranger. It is a probe, not a feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phantom {
    pub pid: i32,
    pub ip: std::net::Ipv4Addr,
    pub port: u16,
}

impl Phantom {
    /// Parse `<pid>@<ipv4>:<port>`.
    pub fn parse(spec: &str) -> Option<Self> {
        let (pid, addr) = spec.split_once('@')?;
        let addr: std::net::SocketAddrV4 = addr.parse().ok()?;
        Some(Self {
            pid: pid.parse().ok()?,
            ip: *addr.ip(),
            port: addr.port(),
        })
    }

    /// The `sa_data` a retail PES 2013 would report for this endpoint: the
    /// port big-endian, two zero bytes, the IPv4 address, then zeros to
    /// fourteen bytes - the layout of the reports observed on the wire
    /// (`16620000C0A80095...` is port 5730 at 192.168.0.149).
    pub fn sa_data(&self) -> String {
        let mut bytes = [0u8; 14];
        bytes[0..2].copy_from_slice(&self.port.to_be_bytes());
        bytes[4..8].copy_from_slice(&self.ip.octets());
        bytes.iter().map(|b| format!("{b:02X}")).collect()
    }

    /// The phantom as a room member. Its NAT type is copied from the first
    /// real member, so the two look compatible to whatever compares them.
    fn record(&self, peers: &[pes_world::model::PeerRecord]) -> pes_world::model::PeerRecord {
        let nat_type = peers
            .iter()
            .find_map(|p| p.addresses.ntl.as_ref().map(|n| n.nat_type))
            .unwrap_or(0);
        let sa = self.sa_data();
        pes_world::model::PeerRecord {
            profile: pes_world::ids::ProfileId(self.pid),
            addresses: pes_world::model::PeerAddresses {
                ntl: Some(pes_world::model::NtlAddresses {
                    nat_type,
                    host: sa.clone(),
                    reflexive: sa.clone(),
                    relayed: "0000000000000000000000000000".into(),
                }),
                ..Default::default()
            },
            participant_slot: Some(1),
        }
    }
}

/// The phantom this process was started with, if any. See [`Phantom`].
fn phantom() -> Option<Phantom> {
    static PHANTOM: std::sync::OnceLock<Option<Phantom>> = std::sync::OnceLock::new();
    PHANTOM
        .get_or_init(|| {
            let spec = std::env::var("PES13_PHANTOM").ok()?;
            let parsed = Phantom::parse(&spec);
            match &parsed {
                Some(p) => tracing::warn!(?p, "a phantom player is planted in every room"),
                None => tracing::warn!(spec, "PES13_PHANTOM does not parse; no phantom"),
            }
            parsed
        })
        .clone()
}

#[cfg(test)]
mod leak_tests {
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, 1);
        m
    }

    /// `client_views()` is process-wide (see its doc comment above), so a
    /// connection id this test uses must not collide with one another test
    /// in this crate uses concurrently. Same reasoning as
    /// `pes2021_world::tests::disconnect_releases_players_matches_and_matchmaking_tickets`.
    #[test]
    fn disconnect_releases_the_client_view() {
        let bridge = WorldBridge::default();
        let conns: Vec<ConnId> = (0..5).map(|i| ConnId(91_000_000 + i)).collect();

        for &conn in &conns {
            // Any request this bridge routes touches `client_views()` before
            // it does anything else: `command_for` remembers which of
            // `CMD_CREATEJOIN_ROOM` or `CMD_JOIN_ROOM` a `RoomJoined` should
            // answer, regardless of what the request goes on to produce.
            bridge.world_command(conn, &request("CMD_CREATEJOIN_ROOM"));
            assert!(
                client_views().lock().unwrap().contains_key(&conn),
                "{conn:?} has no client view to release"
            );
        }

        for &conn in &conns {
            bridge.forget(conn);
        }

        for &conn in &conns {
            assert!(
                !client_views().lock().unwrap().contains_key(&conn),
                "{conn:?}'s client view was never released"
            );
        }
    }
}

#[cfg(test)]
mod correlation_tests {
    use super::*;

    #[test]
    fn a_cancelled_search_answers_the_cancel_under_its_own_rqid() {
        let mut parked = Parked::default();
        parked.park("MSG_QUICK_REQ_MATCHING_START_NTL", 26);
        parked.park("CMD_CANCEL_STARTQUICKMATCH_NTL", 27);
        let bridge = WorldBridge::default();
        assert_eq!(
            bridge.correlation(&parked, &Message::QuickMatchCancelled),
            27
        );
    }
}

#[cfg(test)]
mod login_refusal_tests {
    use super::*;
    use pes_world::command::Reject;

    fn refused(reason: Reject) -> String {
        let out = WorldBridge::default().render(&Message::Rejected {
            operation: Operation::Authenticate,
            reason,
        });
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].command(), Some("CMD_LOGIN"));
        out[0]
            .text(envelope::RESULT)
            .unwrap_or_default()
            .to_string()
    }

    /// Both results are in the client's `CMD_LOGIN` row set, each with its own
    /// dialog; `ERR_REFUSED` has none for this command.
    #[test]
    fn a_refused_login_names_the_result_the_client_pairs_with_it() {
        assert_eq!(refused(Reject::AlreadyLoggedIn), "ERR_ALREADYLOGGEDIN");
        assert_eq!(refused(Reject::NotAuthenticated), "ERR_LOGIN_FAILED");
    }
}
