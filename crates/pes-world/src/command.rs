//! Inputs and outputs of the World.
//!
//! The World is a function from `(state, Command)` to `(effects, events)`. Commands
//! arrive already resolved: anything needing I/O, such as resolving a credential to
//! an account, is awaited in the connection task and submitted as a finished fact.
//! That is what keeps the World synchronous.

use crate::ids::{ConnId, GroupId, LobbyId, MatchId, ProfileId, RoomId, UserId};
use crate::model::{
    Account, ChatMessage, GroupDetail, GroupMember, GroupSummary, InboxMessage, LobbySummary, Name,
    Participation, PeerAddresses, PeerRecord, Profile, QuickMatchCriteria, RoomDetail,
    RoomOccupant, Score, Side, SocialEntry,
};

/// Something that happened, or that a client asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Anything co-op: searching as a group, the notices a group exchanges
    /// before it searches, and co-op rooms. See [`crate::coop`].
    Coop(crate::coop::CoopCommand),
    /// A connection was accepted. No identity yet.
    ///
    /// The title is fixed here rather than discovered later, because every game
    /// hardcodes its own ports: whichever listener accepted the connection knows
    /// which game is speaking.
    Connected {
        conn: ConnId,
        title: pes_proto::Title,
    },

    /// Identity resolved. The connection task did the awaiting.
    /// [`Command::Authenticated`] from a fixed-binary login, with the roster
    /// hash the login carried, which the World compares between players who
    /// are about to play when a deployment asks it to.
    AuthenticatedWithRoster {
        conn: ConnId,
        account: Account,
        roster: [u8; 16],
    },
    Authenticated {
        conn: ConnId,
        account: Account,
        profiles: Vec<Profile>,
    },
    /// The anti-tamper report a key-value era client sends on `CMD_CHECK_CHEAT`
    /// (PES 2013/2017/2021, OBSERVED in `corpus/pes2013/reference/command-schema-from-dump.txt`
    /// and the same four fields in PES 2017/2021's own tables). The allowlist
    /// check against these values happens where the request is answered
    /// (`pes_era_keyvalue::cheat::CheatPolicy`, on the connection alone); this
    /// command only records them on the session so a later pairing or room
    /// match can compare one player's report against their actual opponent's,
    /// which no single key-value handler can do on its own - see
    /// `pes_era_keyvalue::cheat`'s module doc.
    ReportChecksums {
        conn: ConnId,
        entry_check_sum: String,
        param_check_sum: String,
        dlc_version: String,
        /// The deployment's reference digests say this client differs from a
        /// stock install and its action is to bar such a client from ranked
        /// matchmaking. Judged where the request is answered, because the
        /// reference lives in the era handler's policy.
        ranked_barred: bool,
    },
    /// The game version and Data Pack a key-value era client reported at login
    /// (`patch_version` and `dlc_version` on `CMD_LOGIN`, READ
    /// from PES 2017 and PES 2021's command tables). Kept on the session so
    /// `World::set_version_comparison` can pair only identical builds.
    ReportClientBuild {
        conn: ConnId,
        patch_version: String,
        dlc_version: String,
    },
    /// A login the title's own check refused.
    ///
    /// A command rather than silence because the refused request still needs a
    /// reply: a client left waiting on one hangs with nothing in either log.
    /// The World answers it with [`Reject::NotAuthenticated`] and leaves the
    /// session as it was.
    RefuseLogin {
        conn: ConnId,
    },

    /// The player picked which profile to play as.
    SelectProfile {
        conn: ConnId,
        profile: ProfileId,
    },
    /// Select a profile by the slot it occupies rather than by its id.
    ///
    /// What the lobby service's own selection packet sends. The login service
    /// names a profile by id; this one names a position, and the World resolves
    /// it because only the World knows what is in each slot.
    SelectProfileSlot {
        conn: ConnId,
        slot: u8,
    },

    /// Select a profile by the name the client calls it.
    ///
    /// PES 2013 reconnects after creating a profile and then names it by
    /// `name` alone, with no id and no slot. Falling back to slot zero there
    /// selects whichever profile the account happens to hold first, which is
    /// not the one the client went on to use.
    SelectProfileNamed {
        conn: ConnId,
        name: String,
    },

    /// The client reported the addresses its peers should connect to.
    ReportAddresses {
        conn: ConnId,
        addresses: PeerAddresses,
    },

    /// Ask for the profiles on this account.
    ///
    /// Separate from authentication because the recorded session sends the
    /// profile list only in answer to its own request, not bundled into the
    /// login reply.
    ListProfiles {
        conn: ConnId,
    },
    /// Name an empty profile slot.
    ///
    /// Creation is naming one of a fixed set of slots rather than appending, so
    /// the slot index is part of the request and the reply is a status rather
    /// than an id.
    CreateProfile {
        conn: ConnId,
        slot: u8,
        name: String,
    },
    /// Clear a profile slot.
    DeleteProfile {
        conn: ConnId,
        slot: u8,
    },
    ListLobbies {
        conn: ConnId,
    },
    /// [`Command::ListLobbies`] from a PES5-family client, with the language
    /// byte its request carries (READ, `pes5.exe`: the sender `0x839e20`
    /// writes slot 1 of the table at `0xfe6234`, which `0x405a80` fills from
    /// `GetLocaleInfoA` and `0x8df9f0` from the game's language setting).
    ListLobbiesAs {
        conn: ConnId,
        language: u8,
    },
    JoinLobby {
        conn: ConnId,
        lobby: LobbyId,
    },
    /// Report addresses and join a lobby together.
    ///
    /// PES6 sends both in one packet. Keeping them one command means a join can
    /// never be processed before the addresses it depends on.
    JoinLobbyReportingAddresses {
        conn: ConnId,
        lobby: LobbyId,
        addresses: PeerAddresses,
    },
    LeaveLobby {
        conn: ConnId,
    },

    ListRooms {
        conn: ConnId,
    },
    /// The rooms of this connection's lobby with a match under way, which
    /// [`Command::ListRooms`] hides from a key-value client. Answered with
    /// [`Message::RoomList`]; a quick match's room is not a room match.
    ListMatches {
        conn: ConnId,
    },
    /// Everyone in this connection's lobby.
    ListLobbyUsers {
        conn: ConnId,
    },
    /// One profile's full detail.
    GetProfileDetail {
        conn: ConnId,
        profile: ProfileId,
    },
    /// Where to reach a peer, by profile.
    ///
    /// Named a ping by the recorded session, but nothing is measured: it is a
    /// directory lookup that returns the same address pair the peer-address
    /// exchange carries.
    LookupPeer {
        conn: ConnId,
        profile: ProfileId,
    },
    /// Hand a room to another occupant.
    SetRoomOwner {
        conn: ConnId,
        profile: ProfileId,
    },
    /// Send the room's current record to everyone who lists it, unchanged.
    ///
    /// For a title whose room settings live outside the World (the owner's
    /// `CMD_SET_GAMEENV` is kept by the era crate and laid over the listed
    /// record), so a viewer that already holds the record from the room's
    /// creation sees the settings the owner chose afterwards. Answers nothing
    /// to the sender; refused silently when it owns no room.
    RefreshRoomRecord {
        conn: ConnId,
    },
    /// Rename a room and set or clear its password.
    ///
    /// One request does both, so a rename that omits the password flag clears
    /// the password.
    SetRoomName {
        conn: ConnId,
        name: String,
        password: Option<String>,
    },
    /// Room settings, relayed to the other occupants unchanged.
    RelayRoomSettings {
        conn: ConnId,
        settings: Vec<u8>,
    },
    /// Connection details for the players in a match, relayed to spectators.
    RelaySpectatorInfo {
        conn: ConnId,
        info: Vec<u8>,
    },
    /// Set the free text shown on a profile.
    SetComment {
        conn: ConnId,
        comment: String,
    },
    /// Pick a favourite player, stored on the active profile.
    SetFavouritePlayer {
        conn: ConnId,
        player: i32,
    },
    /// Pick a favourite team, stored on the active profile (PES5's `0x4110`).
    SetFavouriteTeam {
        conn: ConnId,
        team: u16,
    },
    /// PES 2009's profile card and comment, from one `0x4120`. The card is
    /// opaque; see `crate::model::Profile::card`.
    SetProfileCard {
        conn: ConnId,
        card: Vec<u8>,
        comment: String,
    },
    /// Invite the online player named `name` to the sender's room, to be read
    /// from their invitation list (PES 2009's `0x4c20`).
    InviteToRoom {
        conn: ConnId,
        name: String,
    },
    /// Make the sender's room admit only players it has invited, or open it
    /// again. The owner's call. SEAM: no client message maps to this yet; see
    /// `World::on_join_room` for what the room then does.
    SetRoomInviteOnly {
        conn: ConnId,
        invite_only: bool,
    },
    /// The invitations waiting for the sender (PES 2009's `0x4c00`).
    ListRoomInvitations {
        conn: ConnId,
    },
    /// Upload one of the client's two settings blobs.
    ///
    /// Opaque. The server hands back exactly what it was given; see
    /// `crate::model::Profile::settings`.
    UploadSettings {
        conn: ConnId,
        slot: u8,
        blob: Vec<u8>,
    },
    /// Ask for the settings blobs this profile uploaded.
    RequestSettings {
        conn: ConnId,
    },
    /// Keep a record a client set about its own player, to be read back later.
    ///
    /// For settings a key-value-era client writes and reads back on a later
    /// connection - quick-match filters, the player profile - that the domain
    /// has no model of its own for. The World does not interpret the fields: it
    /// attributes them to the connection's selected profile and records the
    /// fact, and whatever answers the read keeps its own copy. `key` names the
    /// record, so a later save under the same key replaces the earlier one.
    ///
    /// Answered with nothing. The request it comes from is acknowledged by the
    /// handler that answers it on the wire, so a message from here would be a
    /// second reply.
    SaveProfileData {
        conn: ConnId,
        key: String,
        fields: Vec<(String, String)>,
    },
    /// Two commands one request causes, applied in order as one turn.
    ///
    /// A request carries one side effect, and most need no more. Some reports
    /// feed two independent records: a PES 2021 match result is the World's
    /// match record and also a competition's standing that a different handler
    /// keeps. Composing them here keeps each handler ignorant of the other.
    /// The outcome is both outcomes, effects and events, first then second.
    Both(Box<Command>, Box<Command>),
    /// `capacity` is the most players the creator asked for, where its
    /// request says; the World's own limit caps it, and `None` is that limit.
    CreateRoom {
        conn: ConnId,
        name: String,
        password: Option<String>,
        capacity: Option<u8>,
    },
    JoinRoom {
        conn: ConnId,
        room: RoomId,
        password: Option<String>,
    },
    LeaveRoom {
        conn: ConnId,
    },
    SetParticipation {
        conn: ConnId,
        participation: Participation,
    },
    /// Watch the room's match rather than wait to be asked to play.
    ///
    /// PES6's `0x4366`. It marks the player as a spectator in the room record
    /// and changes nothing else: participation is its own toggle. Inferred
    /// (inferred), docs/pes5-pes6-reference-facts.md,
    /// section 7.
    ///
    /// `watch` is the request byte: 1 starts watching and 0 stops
    /// (inferred).
    Spectate {
        conn: ConnId,
        watch: bool,
    },

    /// A client asked for the current addresses of everyone in its room.
    RequestPeerAddresses {
        conn: ConnId,
    },
    /// A client in a lobby asked who is in a room it has not joined, as a
    /// preview before joining (PES 2017's Match Room List, observed). Answered
    /// with the room's members, the same records [`Message::PeerAddresses`]
    /// carries for a member.
    PreviewRoomMembers {
        conn: ConnId,
        room: RoomId,
    },

    Chat {
        conn: ConnId,
        text: String,
    },

    /// A fixed-binary chat line, which names its audience in its scope bytes
    /// and carries six bytes, the scope and four more, that the line's
    /// delivery echoes back. `route` is what the scope means; `echo` is the
    /// bytes as they arrived. Delivered as [`Command::Chat`],
    /// [`Command::RoomChat`] to everyone in the room, or
    /// [`Command::PrivateChat`] would be, with `echo` on the line.
    ScopedChat {
        conn: ConnId,
        route: ChatRoute,
        echo: [u8; 6],
        text: String,
    },

    /// A line of lobby chat for one player, from the fixed-binary era's private
    /// scope.
    ///
    /// Reaches `to` and the sender, and only when both are in the same lobby.
    /// Not kept in the lobby's scrollback, which every newcomer is sent.
    PrivateChat {
        conn: ConnId,
        to: ProfileId,
        text: String,
    },

    /// A short note from one room member to others, relayed and not kept.
    ///
    /// PES 2013's `CMD_SEND_NOTICE`: before a match each client tells the
    /// others in its room that it is there, and waits until it has heard from
    /// all of them. Delivered only to recipients in the sender's room.
    ///
    /// PES 2021 has two such streams, `CMD_SEND_SYNC_NOTICE` and
    /// `CMD_SEND_SYSTEM_NOTICE`, identical in shape; `channel` keeps them
    /// apart so each is delivered as its own watch.
    SendNotice {
        conn: ConnId,
        to: Vec<ProfileId>,
        data: String,
        channel: NoticeChannel,
    },

    /// What a key-value-era client reports about its room's match as it
    /// happens: who leads each side, the period, goals, and how it ended.
    ///
    /// Separate from the fixed-binary match commands because this era has no
    /// server-side match lifecycle to drive: the clients start and play the
    /// match between themselves and report it afterwards, and the server's one
    /// duty is the result it sends back to both players.
    ///
    /// `at` is when the report was made, in seconds since the Unix epoch,
    /// supplied by the caller because the World has no clock. A report that
    /// ends the match dates the match with it.
    ReportMatch {
        conn: ConnId,
        report: MatchReport,
        at: i64,
    },

    // --- Match lifecycle ---
    /// Mark this player ready, withdraw that, or ask to play again.
    ///
    /// One packet carries all four, which is why this is not a boolean. After a
    /// match the same control means "play again", with the team selection either
    /// kept or discarded.
    SetReady {
        conn: ConnId,
        state: ReadyState,
    },
    /// Move the room from readying into team selection.
    StartMatch {
        conn: ConnId,
    },
    /// A key-value lobby room's owner starting: the room moves to setting up,
    /// and its members and the lobby are shown the room with that state. PES
    /// 2017's owner sends `CMD_SET_GAMEMEMBER` once every member has entered.
    BeginRoomMatch {
        conn: ConnId,
    },
    /// A player left a match's screen, and how: PES5's `0x4370`. `abnormal`
    /// is its exit type byte being 1, a disconnect (inferred); a match both players left that way is not recorded. The
    /// last player of a running match to report its exit records the match.
    ReportMatchExit {
        conn: ConnId,
        abnormal: bool,
    },
    /// The client says its connection to the match lagged out (PES6's
    /// `0x437b`).
    LagOut {
        conn: ConnId,
    },
    /// Record the room's match now, if one is being played; with none it
    /// does nothing. Nothing is sent back. No fixed-binary packet produces
    /// it: PES5's `0x3087`, once taken as the match record, is the
    /// client's settings-blob upload (READ, `0x83e330`), and a PES5 match is
    /// recorded by its last [`Command::ReportMatchExit`].
    ConcludeMatch {
        conn: ConnId,
    },
    /// A captain chose a team.
    SelectTeam {
        conn: ConnId,
        team: u16,
    },
    /// The client reports the match has entered a new state.
    ///
    /// Clients drive the match; the server observes. It cannot verify any of
    /// this, which is inherent to peer-to-peer play.
    ReportMatchState {
        conn: ConnId,
        /// The match is under way, halftime and penalties included. `false`
        /// once the client reports it over, which is when its result is
        /// recorded.
        playing: bool,
        /// Raw state the client reported. Determines which period a goal counts
        /// towards, so it is carried rather than reduced to a boolean.
        state: u8,
    },
    /// Set how long a match in this room runs.
    ///
    /// The room's owner sets it, and every watcher in the lobby sees the change,
    /// because match length appears in the room list a player picks from.
    SetMatchTime {
        conn: ConnId,
        minutes: u8,
    },
    /// A goal was scored.
    ReportGoal {
        conn: ConnId,
        side: Side,
    },
    /// A goal report that also names the player who controlled the scorer
    /// and whether it was an own goal (PES 2009's `0x4375`). Counted as
    /// [`Command::ReportGoal`]; the two are kept with the goal. See
    /// [`crate::model::GoalScored`].
    ReportGoalBy {
        conn: ConnId,
        side: Side,
        player: ProfileId,
        own_goal: bool,
    },
    /// Both teams of the match from one report, home first (PES 2009's
    /// `0x4373`). Answered as [`Command::SelectTeam`].
    SelectTeams {
        conn: ConnId,
        home: u16,
        away: u16,
    },
    /// Take another player out of the match.
    ///
    /// Sent by a captain rather than by the player being removed, so it names
    /// its target. The recorded session also starts a cooldown on the target,
    /// which is why re-participating too soon draws its own refusal.
    CancelParticipationFor {
        conn: ConnId,
        profile: ProfileId,
    },
    /// Assign players to sides, which is what creates a match.
    ///
    /// Four slots. A slot flagged as its side's leader is that side's captain;
    /// a request that flags none has the first two slots as captains, home
    /// then away. The rest are additional players on whichever side each
    /// names. Skipping this is what
    /// made an earlier capture look as though the room carried no match data:
    /// every later command was accepted and discarded.
    ///
    /// `request` is the title's own request body, relayed to the room
    /// unchanged: PES6's slots carry more than a side (a team-leader byte, `ff`
    /// for an empty slot), and the client needs them back as it sent them.
    AssignSides {
        conn: ConnId,
        slots: Vec<SideAssignment>,
        request: Vec<u8>,
    },
    /// Game settings, relayed to the room unchanged.
    ///
    /// Match length, injuries, penalties and so on. The server has no reason to
    /// interpret any of it; it is opaque bytes that every occupant needs.
    SetGameSettings {
        conn: ConnId,
        settings: Vec<u8>,
    },
    /// The match clock advanced.
    ReportClock {
        conn: ConnId,
        clock: u8,
    },
    /// The match ended and its result should be recorded.
    EndMatch {
        conn: ConnId,
    },

    // --- The PES5 challenge flow ---
    //
    // PES6 lets a player walk into a room; PES5 makes them ask its owner. The
    // order is the part worth holding on to: the challenger enters the room
    // straight away and a refusal takes them back out, so a challenge nobody has
    // answered yet is visible to the whole lobby.
    /// Ask a room's owner for a match.
    ///
    /// Carries the ping the client measured, which the owner is shown and
    /// decides on, so it is echoed rather than dropped.
    Challenge {
        conn: ConnId,
        room: RoomId,
        ping: u8,
        /// What the challenger typed for a password-protected room. A room
        /// with a password refuses a challenge that does not carry it.
        password: Option<String>,
    },
    /// A room owner's answer to a challenge.
    RespondToChallenge {
        conn: ConnId,
        accept: bool,
    },
    /// Withdraw a challenge nobody has answered.
    CancelChallenge {
        conn: ConnId,
    },

    // --- Quick match ---
    /// Look for a room to play in without browsing the list.
    ///
    /// Reserves a room rather than joining one. The client is told which room by
    /// [`Command::GetQuickMatch`] and joins it through the ordinary join path,
    /// which is why this adds no membership rules of its own.
    QuickMatch {
        conn: ConnId,
        criteria: QuickMatchCriteria,
    },
    /// Give up on a quick match search.
    CancelQuickMatch {
        conn: ConnId,
    },
    /// Whether this player reached the others in its room, as it judged for
    /// itself. Once every member has reported, all are told the verdict,
    /// [`Message::MatchCheckVerdict`]. Each client knows only its own result,
    /// so combining them is the server's (PES 2021's relay check, read from
    /// the client; see `docs/pes2021-matching-sequence.md`).
    ReportMatchCheck {
        conn: ConnId,
        ok: bool,
    },
    /// The address a player's TURN allocation gave it, as an opaque blob, for
    /// the others in its match room: [`Message::TurnAddressReceived`] to each.
    /// The push the client reads carries no sender, so the room is the scope
    /// (PES 2021's `CMD_SEND_TURN_ADDRESS_DATA`, read from the client; see
    /// `docs/konami-turn.md`).
    SendTurnAddress {
        conn: ConnId,
        address: String,
        size: i64,
    },
    /// Send the room's last key-value match result to `conn` again.
    ResendMatchResult {
        conn: ConnId,
    },
    /// Take up the seat a pairing reserved, joining that room.
    ///
    /// For a title that accepts an offer by name rather than by joining a room
    /// id (PES 2013's `MSG_QUICK_ACCEPT_MATCH_OFFER_NTL`, observed): the room is
    /// the World's record of the reservation, not anything the client sends.
    AcceptQuickMatch {
        conn: ConnId,
    },
    /// Ask which room the search found.
    GetQuickMatch {
        conn: ConnId,
    },
    /// A paired fixed-binary quick match client reports its match. The match
    /// has no room the players sit in, so the World attaches the report to the
    /// room that holds their reservations. See [`QuickMatchReport`].
    ReportQuickMatch {
        conn: ConnId,
        report: QuickMatchReport,
    },
    /// A quick match client leaves the match for the menu and asks what it did
    /// to its player (PES6 `0x60d0`). The first to ask closes the match out.
    EndQuickMatch {
        conn: ConnId,
    },
    /// A paired fixed-binary quick match client sends the match settings
    /// (PES6 `0x6040`: u32, u32 and a 64-byte record). READ: the client's one
    /// sender (`0xa55a00`) sends this or the room's `0x4350` by mode, and a
    /// received `0x6040` takes the same handler as a received `0x4350`
    /// (`0xa58504`, `0xa55f50`), so it is relayed to the other player as a
    /// room's settings are relayed to the room.
    RelayQuickMatchSettings {
        conn: ConnId,
        settings: Vec<u8>,
    },
    /// A paired fixed-binary quick match client sends one of its two set-up
    /// records the client also takes back from the server (PES6 `0x60a0`, the
    /// sides, and `0x60b0`, sixteen option bytes). Relayed to the other
    /// player; see [`QuickMatchRelay`].
    RelayQuickMatch {
        conn: ConnId,
        kind: QuickMatchRelay,
        body: Vec<u8>,
    },
    /// Quick match, the PES5-era request.
    ///
    /// A separate command rather than a flag on [`Command::QuickMatch`] because
    /// the recorded session does something different with it: it answers "no
    /// results" and drops the player out of the lobby. See
    /// `docs/coverage.md` phase E.
    QuickMatchLegacy {
        conn: ConnId,
    },
    /// A quick match search that came by a title's PES5-era request rather
    /// than its own quick match menu (PES6's `0x4a00`, sent from a
    /// Competition). It searches like [`Command::QuickMatch`]; the difference
    /// is that its answers, and the notices that follow it, are
    /// [`Message::LegacyQuickMatch`] so the title can send them on the ids that
    /// request's client code reads.
    LegacyQuickMatch {
        conn: ConnId,
        criteria: QuickMatchCriteria,
    },

    /// Find players by name.
    SearchPlayers {
        conn: ConnId,
        query: PlayerQuery,
    },

    // --- Friends and blocking ---
    //
    // Every one of these names a profile, because that is what the wire carries.
    // The World resolves it to an account before touching the graph: edges are
    // between people, not save slots. See `crate::social`.
    /// Offer friendship to another player.
    AddFriend {
        conn: ConnId,
        profile: ProfileId,
    },
    /// Offer friendship to the other player in this connection's room.
    ///
    /// PES5's `0x4504` names nobody: READ, its sender (`0x83b130`) writes no
    /// body, and it is called from beside the in-room and in-match senders.
    /// That the target is the room's other occupant is INFERRED (a PES5 room
    /// holds two, and nothing else can name one).
    AddRoomOpponentAsFriend {
        conn: ConnId,
    },
    /// Answer the offer outstanding to this connection.
    RespondToFriendRequest {
        conn: ConnId,
        accept: bool,
    },
    /// Answer the offer one named player made to this connection, for clients
    /// that name the asker (PES 2013's `CMD_REPLY_FRIENDREQ` carries
    /// `from_pid`). Several offers can be outstanding at once. When the named
    /// player has no offer outstanding, the oldest offer is answered, as
    /// [`Command::RespondToFriendRequest`] does.
    RespondToFriendRequestFrom {
        conn: ConnId,
        from: ProfileId,
        accept: bool,
    },
    /// Withdraw the offer this connection made.
    CancelFriendRequest {
        conn: ConnId,
    },
    RemoveFriend {
        conn: ConnId,
        profile: ProfileId,
    },
    BlockPlayer {
        conn: ConnId,
        profile: ProfileId,
    },
    UnblockPlayer {
        conn: ConnId,
        profile: ProfileId,
    },
    /// Ask for the friends and blocked list.
    ListFriends {
        conn: ConnId,
    },
    /// The friends list PES6's network menu shows (`0x3080`).
    ListMenuFriends {
        conn: ConnId,
    },
    /// Ask for stored messages.
    ListInbox {
        conn: ConnId,
    },

    // --- Friends and requests together, follows, match rejects, profiles, mail ---
    //
    // Account-scoped like the rest of the graph; each names profiles because
    // that is what the wire carries.
    /// Friends, and the friend requests this account sent and received, in one
    /// answer: PES 2013's friend list carries all three with a state on each
    /// entry.
    ListSocial {
        conn: ConnId,
    },
    /// Follow some players and stop following others, in one request, as PES
    /// 2021's `CMD_FOLLOW_USER` does.
    UpdateFollows {
        conn: ConnId,
        follow: Vec<ProfileId>,
        unfollow: Vec<ProfileId>,
    },
    /// Set or clear a follow's lock flag.
    LockFollow {
        conn: ConnId,
        profile: ProfileId,
        locked: bool,
    },
    ListFollows {
        conn: ConnId,
    },
    /// Refuse some players on one list and withdraw earlier refusals.
    UpdateMatchRejects {
        conn: ConnId,
        list: crate::model::RejectList,
        reject: Vec<ProfileId>,
        accept: Vec<ProfileId>,
    },
    ListMatchRejects {
        conn: ConnId,
        list: crate::model::RejectList,
    },
    /// Replace what the active profile shows others. See
    /// [`crate::model::PublicProfile`].
    SetPublicProfile {
        conn: ConnId,
        profile: crate::model::PublicProfile,
    },
    /// Another player's card, connected or not.
    GetPlayerCard {
        conn: ConnId,
        profile: ProfileId,
    },
    /// The same player, for PES 2021's co-op profile screen. A command of its
    /// own, because the reply is a different command and a title cannot tell
    /// the two cards apart from the card alone.
    GetCoopProfile {
        conn: ConnId,
        profile: ProfileId,
    },
    /// Send a short mail. `sent_at` is stamped by the connection, because the
    /// World keeps no clock.
    SendMail {
        conn: ConnId,
        to: ProfileId,
        subject: String,
        body: String,
        sent_at: u64,
    },
    ListMail {
        conn: ConnId,
        folder: crate::model::MailFolder,
    },
    /// One mail from a folder, in full.
    ReadMail {
        conn: ConnId,
        folder: crate::model::MailFolder,
        mail: crate::ids::MailId,
    },
    /// Remove a mail from one of this player's folders. The other party's copy
    /// is untouched.
    DeleteMail {
        conn: ConnId,
        folder: crate::model::MailFolder,
        mail: crate::ids::MailId,
    },

    // --- Groups, called clubs in game ---
    //
    // Twenty-two requests, all inferred.
    // Most name nothing, because the server already knows which group the
    // sender is in and what they are allowed to do in it.
    SearchGroups {
        conn: ConnId,
        query: PlayerQuery,
    },
    GetGroupInfo {
        conn: ConnId,
        group: GroupId,
    },
    CreateGroup {
        conn: ConnId,
        name: String,
    },
    /// Ask to join. The leader answers later.
    ApplyToGroup {
        conn: ConnId,
        group: GroupId,
    },
    CancelGroupApplication {
        conn: ConnId,
    },
    /// A leader's answer to somebody who applied.
    DecideOnApplicant {
        conn: ConnId,
        profile: ProfileId,
        accept: bool,
    },
    ListApplicants {
        conn: ConnId,
    },
    InviteToGroup {
        conn: ConnId,
        profile: ProfileId,
    },
    RespondToGroupInvite {
        conn: ConnId,
        accept: bool,
    },
    CancelGroupInvite {
        conn: ConnId,
    },
    KickFromGroup {
        conn: ConnId,
        profile: ProfileId,
        reason: String,
    },
    ListGroupMembers {
        conn: ConnId,
    },
    ListGroupMatches {
        conn: ConnId,
        group: GroupId,
    },
    /// Post a message to a group's board.
    MessageGroup {
        conn: ConnId,
        group: GroupId,
        text: String,
    },
    ListGroupBans {
        conn: ConnId,
    },
    /// The leader lifts a ban on a player (inferred: the request carries the id
    /// of a row of the ban list).
    UnbanFromGroup {
        conn: ConnId,
        profile: ProfileId,
    },
    /// The leader bans a player from the group. No client request is known to
    /// carry this; it is the producer the ban list needs.
    BanFromGroup {
        conn: ConnId,
        profile: ProfileId,
    },
    /// The leader withdraws an offer of leadership they made.
    CancelLeadershipOffer {
        conn: ConnId,
    },
    /// A request naming a row of the group's board of posts by its 16-bit key
    /// (PES6 `0x5087`). What it does to the post is not read from the client, so
    /// the World checks the sender is in a group and nothing more.
    ActOnGroupPostByKey {
        conn: ConnId,
        key: u16,
    },
    /// The same by the post's 32-bit id, which the client confirms with the
    /// author's name on screen (PES6 `0x5089`).
    ActOnGroupPostById {
        conn: ConnId,
        id: i32,
    },
    OfferLeadership {
        conn: ConnId,
        profile: ProfileId,
    },
    RespondToLeadership {
        conn: ConnId,
        accept: bool,
    },
    LeaveGroup {
        conn: ConnId,
        reason: String,
    },
    DisbandGroup {
        conn: ConnId,
    },
    /// Swap a member between "can invite" and "cannot".
    ToggleInvitePermission {
        conn: ConnId,
        profile: ProfileId,
    },
    SetRecruiting {
        conn: ConnId,
        recruiting: u8,
        comment: String,
    },
    SetGroupComment {
        conn: ConnId,
        comment: String,
    },

    // --- Lobbies and rooms, as the later key-value titles use them ---
    /// Enter a lobby, leaving whichever one this connection is already in.
    ///
    /// A title can put a player in a lobby without being asked: a quick match
    /// search places a searcher in the first lobby of its title with space
    /// (see [`Command::QuickMatch`]). The same player can later open the lobby
    /// screen and pick one, which [`Command::JoinLobby`] would refuse as
    /// `AlreadyInLobby`. Entering the lobby the connection is already in is
    /// answered as a join and nobody else is told twice.
    EnterLobby {
        conn: ConnId,
        lobby: LobbyId,
    },
    /// Place the caller in the lobby its group keeps for its members' rooms,
    /// creating the lobby with the first member. Silent: the caller is answered
    /// with [`Message::Accepted`] only, and nobody is told it arrived, because
    /// the client asked to set a current community, not to enter a block.
    EnterGroupLobby {
        conn: ConnId,
        group: GroupId,
    },
    /// Take the caller out of the group lobby it is in, with the same silence
    /// as [`Command::EnterGroupLobby`].
    LeaveGroupLobby {
        conn: ConnId,
    },
    /// A line of chat for the caller's room, not its lobby.
    ///
    /// [`Command::Chat`] reaches everyone in the lobby. PES 2017 and PES 2021
    /// chat inside a room and can name who a line is for or who it is kept
    /// from, so this reaches only the room, narrowed by `audience`.
    RoomChat {
        conn: ConnId,
        text: String,
        audience: ChatAudience,
    },
    /// Hand an opaque body to the other occupants of the caller's room.
    ///
    /// The World neither reads nor keeps `body`; `channel` is the title's own
    /// tag for what it is (a request id), which the title's profile maps to
    /// the push it renders. The sender does not hear it back, and a caller
    /// outside a room relays to nobody. At most [`MAX_ROOM_RELAY_LEN`] bytes;
    /// longer bodies are dropped.
    RelayToRoom {
        conn: ConnId,
        channel: u16,
        body: Vec<u8>,
    },
    /// Tell the rest of the caller's lobby what its room now looks like.
    ///
    /// Creating and joining a room tell the room and not the lobby; a title
    /// whose room list is a watch the server keeps current asks for this after
    /// each, so a browsing player sees the room appear and fill.
    ///
    /// `at_ms` is when the request arrived, in milliseconds on any clock that
    /// only moves forward: the World keeps none, and needs one to bound how
    /// often a room is announced.
    AnnounceRoom {
        conn: ConnId,
        at_ms: u64,
    },
    /// [`Command::AnnounceRoom`] to the whole lobby, the room's own occupants
    /// included. For a title whose client learns who is in its room from the
    /// room list, the creator's own room among them.
    AnnounceRoomToAll {
        conn: ConnId,
        at_ms: u64,
    },
    /// The requester's room list, then [`Command::AnnounceRoom`] to everyone
    /// else in the lobby, the room's other occupants included. For a title
    /// whose clients count a room's members from the room list alone.
    RelistRoom {
        conn: ConnId,
        at_ms: u64,
    },
    /// Name the guest playing beside this player on the same machine, or clear
    /// it with `None`.
    SetGuest {
        conn: ConnId,
        guest: Option<String>,
    },
    /// The room's owner puts another occupant out of the room.
    KickFromRoom {
        conn: ConnId,
        profile: ProfileId,
    },

    /// The connection went away, cleanly or otherwise.
    Disconnected {
        conn: ConnId,
    },

    // --- Admin actions, issued by the web panel rather than by a client ---
    //
    // These never originate from a packet, so there is no `Operation` to
    // refuse them under: the panel is trusted to name a real account, room or
    // connection, and a name that no longer exists is simply a no-op.
    /// End every live connection on this account. Used when an admin bans an
    /// account: the ban itself is enforced at login (`pes-storage-sqlite`'s
    /// `LoginBackend::login*` already refuses a banned account), so this is
    /// what makes the ban take effect on a session already under way.
    AdminDisconnectAccount {
        account: UserId,
    },
    /// End one specific connection, named by the operator's own view of who
    /// is online (`World::online_players`).
    AdminKickConn {
        conn: ConnId,
    },
    /// End the server's side of a connection whose client said it is leaving
    /// and waits for the server to close (PES 2009's `0x0003`: its login
    /// sequence sends it, then waits up to 120 s for the socket to close
    /// before dialling the next service). Sent after [`Command::Disconnected`],
    /// which has already done the leaving.
    Hangup {
        conn: ConnId,
    },
    /// Bytes a title's client sends with a room it creates and expects back
    /// in the room's record, stored as given on the sender's room. PES 2009's
    /// `0x4310` ends in six setting bytes (match type, team category and
    /// others) that its room search reads back out of `0x4302`. `friendly`
    /// is the title's own reading of them: a Friendly Match room, whose
    /// matches count toward no rating.
    SetRoomOptions {
        conn: ConnId,
        options: Vec<u8>,
        friendly: bool,
    },
    /// Several commands applied in order as one, their outcomes concatenated:
    /// for a request that is more than one step of the World's (PES 2009's
    /// room creation is a create, its options, and the creator's own peer
    /// record).
    Batch(Vec<Command>),
    /// Refuse this account's chat until `until` (Unix seconds). Lifted early
    /// with [`Command::AdminUnmuteAccount`], or by its own expiry.
    AdminMuteAccount {
        account: UserId,
        until: i64,
    },
    AdminUnmuteAccount {
        account: UserId,
    },
    /// A server-originated line to every live connection of one account -
    /// the delivery path `pes_server::notify`'s in-game channel uses to hand
    /// a player a verification or password-reset code without email. Reuses
    /// [`Message::ChatPosted`] the same way [`World::broadcast_notice`] does
    /// for a server-wide announcement, scoped to one account's connections
    /// instead of everyone's.
    AdminNotifyAccount {
        account: UserId,
        text: String,
    },
    /// Close a room the way its owner leaving would: every occupant goes back
    /// to the lobby, and a match in progress is abandoned under the room's
    /// usual leave rule (`World::remove_from_room`), not a special case.
    AdminCloseRoom {
        lobby: LobbyId,
        room: RoomId,
    },
    /// A group action from the panel. `by` is the acting account, or `None`
    /// for an operator. See `crate::world::PanelGroupAction`.
    PanelGroup {
        by: Option<UserId>,
        group: GroupId,
        action: crate::world::PanelGroupAction,
    },
    /// An operator's action on one title's competition. See
    /// [`crate::competition::CompetitionAdmin`].
    AdminCompetition {
        title: pes_proto::Title,
        compe: u32,
        action: crate::competition::CompetitionAdmin,
    },
    /// An operator's cup action. See [`crate::cup`].
    AdminCup {
        action: crate::cup::CupAction,
    },
    /// Close the fixed-binary season. See [`crate::records::Records::close_season`].
    CloseSeason,
    /// Flip a World switch at run time: stored settings, or comparing roster
    /// hashes before a match. `None` leaves that switch as it is.
    AdminSetSwitches {
        store_settings: Option<bool>,
        compare_roster: Option<bool>,
    },
    /// Replace a title's lobby list. See `crate::world::LobbyEdit`.
    AdminEditLobbies {
        title: pes_proto::Title,
        lobbies: Vec<crate::world::LobbyEdit>,
    },
    /// Correct or delete a recorded match. `history` is every stored match
    /// its players played. See `crate::world::MatchEdit`.
    AdminEditMatch {
        edit: crate::world::MatchEdit,
        history: Vec<crate::records::MatchRecord>,
    },
    /// Move a profile within the standings: its Online Division and the
    /// league points of the season under way (key-value titles), or its
    /// ladder points (a fixed-binary title ranked by the ladder rule, whose
    /// division follows them). A field left `None` is kept. See
    /// `World::on_admin_set_standing`.
    AdminSetStanding {
        profile: ProfileId,
        division: Option<u8>,
        season_points: Option<u32>,
        ladder: Option<u32>,
    },
    /// Rename a profile nobody is playing to a name nobody holds.
    AdminRenameProfile {
        profile: ProfileId,
        name: String,
    },
    /// Mail from the server itself, with no sender, to the profile of this
    /// name. See `World::on_admin_send_mail`.
    AdminSendMail {
        to: String,
        subject: String,
        body: String,
        sent_at: u64,
    },
    /// Keep the server's name, changed on the panel, for the next start.
    AdminSaveServerName {
        name: String,
    },
    /// Keep a server-wide record a title handler owns (PES 2021's auction
    /// house) for the next start, as [`Event::SettingSaved`]. Nothing is sent.
    SaveSetting {
        key: String,
        value: String,
    },
    /// The accounts holding the admin panel, for the in-game `#` commands.
    SetAdmins {
        accounts: Vec<UserId>,
    },
    /// The address a connection came from, as its listener saw it.
    PeerAddress {
        conn: ConnId,
        address: std::net::IpAddr,
        continent: Option<String>,
    },
    /// Turn maintenance mode on or off: no room is opened, joined or
    /// challenged, and a player whose match is recorded is disconnected.
    AdminSetMaintenance {
        on: bool,
    },
    /// The World's clock moved on: sent by the server about once a second,
    /// for whatever is due at a time rather than on a request (chat history
    /// owed, the daily jobs).
    Tick,
    /// End a match in progress as no contest: the room returns to idle with
    /// no result recorded and no penalty charged to either player, unlike a
    /// player leaving mid-match.
    AdminEndMatch {
        lobby: LobbyId,
        room: RoomId,
    },

    // --- Groups addressed by their leader, and requests that outlive a session ---
    //
    // PES 2021 calls a group a clan and names it by its owner's player id, not
    // by a group id, and lists applications and invitations for the other side
    // to answer later, possibly after reconnecting. See
    // `crate::world::clans`.
    /// Read groups, in as much detail as `view` asks for.
    ///
    /// Always answered with [`Message::GroupRecords`], empty when nothing
    /// matches, so the reply can be told apart from every other by its view.
    DescribeGroups {
        conn: ConnId,
        select: GroupSelect,
        view: GroupView,
    },
    /// The group the first of these players who is in one the asker is not in
    /// belongs to, for a card that recommends a player's community to the
    /// asker. Answered with [`Message::GroupCard`], never refused.
    DescribeGroupOf {
        conn: ConnId,
        profiles: Vec<ProfileId>,
    },

    // Team-rank matching: a room searches as one team.
    //
    // See `crate::world::teamrank`.
    /// Put the sender's room up to be paired with another searching room.
    /// Only its owner may.
    StartTeamMatch {
        conn: ConnId,
    },
    /// Take the sender's room out of the search.
    CancelTeamMatch {
        conn: ConnId,
    },

    // Session rooms: a community's waiting room for a match.
    //
    // See `crate::world::session_rooms`.
    /// Join a waiting session room opened for `key`, or open one.
    JoinSessionRoom {
        conn: ConnId,
        key: crate::session_room::SessionKey,
    },
    /// The members of the sender's session room.
    ListSessionMembers {
        conn: ConnId,
    },
    /// Start the sender's session room. Only its owner may, with two members
    /// or more.
    StartSessionRoom {
        conn: ConnId,
    },
    /// The sender is ready to play its started session room's match.
    ReadySessionRoom {
        conn: ConnId,
    },
    /// The side the sender takes in its session room's match. Changes nothing
    /// for a player in no session room.
    ChooseSessionSide {
        conn: ConnId,
        side: Side,
    },

    // Competitions. See `crate::world::competitions`.
    /// Enter competition `compe`, which holds `capacity` players, creating it
    /// if nobody has entered yet. Entering one already entered is a return
    /// to it on this connection.
    EnterCompetition {
        conn: ConnId,
        compe: u32,
        capacity: u8,
        /// Keep each place when the player's connection goes, for a title
        /// whose client leaves the service it entered from (PES6 dials a
        /// competition server of its own once it has entered). Read only
        /// when this entry creates the competition.
        keep_places: bool,
        /// When the competition ends, in Unix seconds, for a title that runs
        /// it as a league over a fixed window (PES6): no playoff is drawn,
        /// and the first tick at or after this time finishes it with the
        /// qualifying table as its result. `None` plays the playoff. Read
        /// only when this entry creates the competition.
        ends_at: Option<i64>,
    },
    /// Give up a place, or once it has started, withdraw and lose every tie
    /// still owed.
    LeaveCompetition {
        conn: ConnId,
    },
    /// The team the sender plays the competition with. The last entrant to
    /// name one starts a full competition.
    SetCompetitionTeam {
        conn: ConnId,
        team: crate::competition::CompetitionTeam,
    },
    /// How many have entered the sender's competition, pushed again as it
    /// changes; also a [`Command::ResumeCompetition`].
    WatchCompetition {
        conn: ConnId,
    },
    /// Tell the sender again that its tie in the current round is ready, if
    /// it has one still to play. For a client that was elsewhere when it
    /// was first told.
    ResumeCompetition {
        conn: ConnId,
    },
    /// Challenge another member, answer or withdraw a challenge, or list
    /// them. See [`crate::member_challenge`].
    MemberChallenge {
        conn: ConnId,
        request: crate::member_challenge::Request,
    },
    /// A client's report of a competition match in play, to be checked and
    /// tallied. See [`crate::competition_reports`].
    CompetitionReport {
        conn: ConnId,
        report: crate::competition_reports::Report,
    },
    /// A view of a competition. See [`crate::competition::CompetitionQuery`].
    DescribeCompetition {
        conn: ConnId,
        query: crate::competition::CompetitionQuery,
    },
    /// Ask to join the group this player leads. `at` is when, in seconds since
    /// the Unix epoch, supplied by the caller because the World has no clock.
    ApplyToGroupLedBy {
        conn: ConnId,
        leader: ProfileId,
        at: i64,
    },
    /// Invite a player into the sender's group, to be answered whenever they
    /// next look. Unlike [`Command::InviteToGroup`] the target need not be
    /// connected and the invitation survives either side disconnecting.
    OfferGroupPlace {
        conn: ConnId,
        profile: ProfileId,
        at: i64,
    },
    /// Withdraw a standing invitation the sender's group made to this player.
    WithdrawGroupOffer {
        conn: ConnId,
        profile: ProfileId,
    },
    /// Answer the standing invitation from the group this player leads.
    AnswerGroupOffer {
        conn: ConnId,
        leader: ProfileId,
        accept: bool,
    },
    /// Answer several requests at once, each an application to the sender's
    /// group or an invitation to the sender.
    AnswerGroupRequests {
        conn: ConnId,
        requests: Vec<GroupRequestRef>,
        accept: bool,
    },
    /// The requests waiting on the sender, or the ones the sender is waiting on.
    ListGroupRequests {
        conn: ConnId,
        direction: RequestDirection,
    },
    /// Leave the group this player leads. The leader leaving ends the group,
    /// because a title that names a group by its leader has no way to hand one
    /// over.
    LeaveGroupLedBy {
        conn: ConnId,
        leader: ProfileId,
    },
    /// Change the settings of the group the sender leads. `None` leaves a
    /// setting as it is.
    SetGroupSettings {
        conn: ConnId,
        name: Option<String>,
        recruiting: Option<u8>,
        comment: Option<String>,
    },
    /// Enter a group straight away, with nobody approving: how PES 2013's
    /// communities are joined.
    JoinGroup {
        conn: ConnId,
        group: GroupId,
    },
    /// [`Command::CreateGroup`] with its description set in the same step,
    /// as PES 2013 creates a community. Answered as `CreateGroup` is.
    FoundGroup {
        conn: ConnId,
        name: String,
        comment: String,
    },

    // --- Match records ---
    /// A player's statistics and recent matches. `ProfileId(0)` is the
    /// requester's own active profile.
    ///
    /// Always answered with [`Message::PlayerRecord`], zeros for a player with
    /// no record: every read this serves has a reply the client waits for,
    /// and a player nobody has seen play has, truthfully, played nothing.
    GetPlayerRecord {
        conn: ConnId,
        profile: ProfileId,
        view: crate::records::RecordView,
    },
    /// The score of the match the requester's room is playing, as the World
    /// holds it. Always answered with [`Message::RoomScore`], empty for a
    /// player who is in no room.
    GetRoomScore {
        conn: ConnId,
    },
    /// One page of the ranking: `count` players from position `from`
    /// (counting from 0), or the page holding `around` when that player is
    /// ranked, ordered by `order`. Always answered with [`Message::Ranking`].
    GetRanking {
        conn: ConnId,
        from: u32,
        count: u32,
        around: Option<ProfileId>,
        order: crate::records::RankOrder,
    },
    /// A player's Online Division: `ProfileId(0)` is the requester's own
    /// active profile. Always answered with [`Message::Division`], a player
    /// who has not played reading as placed at the start.
    GetDivision {
        conn: ConnId,
        profile: ProfileId,
        view: crate::standings::DivisionView,
    },
    /// How many people are in each quick match mode right now, among the
    /// requester's own title. Always answered with
    /// [`Message::QuickMatchNumbers`].
    GetQuickMatchNumbers {
        conn: ConnId,
    },
}

/// Which groups a [`Command::DescribeGroups`] is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupSelect {
    /// The groups these players lead, in the order asked, skipping any who
    /// lead none.
    LedBy(Vec<ProfileId>),
    /// These groups, in the order asked, skipping any that do not exist.
    Ids(Vec<GroupId>),
    /// The group the asking player is a member of.
    Own,
    /// A page of every group, filtered.
    Search {
        /// Matched case-insensitively anywhere in the name. Empty matches all.
        name: String,
        /// Only groups taking applications.
        recruiting_only: bool,
        /// Only the group the asking player is a member of.
        joined_only: bool,
        offset: usize,
        limit: usize,
    },
}

/// How much of each group a [`Command::DescribeGroups`] wants, which is also
/// which screen asked. One value per question a title asks, so a reply can be
/// routed back to the request that caused it by this alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupView {
    /// One group in full: settings, members, standings.
    Info,
    /// A page of groups in full, from a search.
    Listing,
    /// Name and leader only.
    Summaries,
    /// The settings the leader edits.
    Settings,
    /// The members and whether each is connected.
    Roster,
}

/// Which way a [`Command::ListGroupRequests`] looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestDirection {
    /// Waiting on the asking player: applications to the group they lead, and
    /// invitations to them.
    Incoming,
    /// Waiting on somebody else: the asking player's own application, and the
    /// invitations their group has made.
    Outgoing,
}

/// One application or invitation, named by the player on the other side of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupRequestRef {
    pub kind: crate::groups::GroupRequestKind,
    /// For an application, the applicant. For an invitation, the leader of the
    /// group that sent it.
    pub profile: ProfileId,
}

/// Where a [`Command::ScopedChat`] line goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatRoute {
    /// Everyone in the lobby, kept in its scrollback.
    Lobby,
    /// Everyone in the sender's room.
    Room,
    /// One player in the lobby, and the sender.
    Private(ProfileId),
    /// The players on the sender's side of its room's match, and the sender.
    Team,
    /// The online members of the sender's group, and the sender.
    Group,
}

/// The longest body [`Command::RelayToRoom`] carries. CHOSEN: the largest
/// relayed record read so far is 65 bytes.
pub const MAX_ROOM_RELAY_LEN: usize = 1024;

/// Who a [`Command::RoomChat`] line is delivered to, among the room's occupants.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ChatAudience {
    /// Everyone in the room.
    #[default]
    Everyone,
    /// Only these players, and the sender.
    Only(Vec<ProfileId>),
    /// Everyone in the room except these players.
    Except(Vec<ProfileId>),
}

/// A player search request.
///
/// Byte 0 is a match type and the name follows (inferred): `0x01` a partial
/// match, `0x02` exact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerQuery {
    pub name: String,
    pub exact: bool,
}

impl PlayerQuery {
    /// Whether `name` satisfies this query.
    ///
    /// Case-insensitive in both modes, matching how profile names are compared
    /// everywhere else in this server.
    pub fn matches(&self, name: &str) -> bool {
        if self.name.is_empty() {
            return false;
        }
        let (a, b) = (name.to_uppercase(), self.name.to_uppercase());
        if self.exact {
            a == b
        } else {
            a.contains(&b)
        }
    }
}

/// A domain-level message for a client.
///
/// Deliberately not a packet. The title profile renders these into wire form, which
/// is what allows one World to serve titles with different packet layouts.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // messages are built and rendered once each; boxing would touch every construction site
pub enum Message {
    /// What co-op tells a player. See [`crate::coop`].
    Coop(crate::coop::CoopMessage),
    /// The command could not be carried out.
    ///
    /// Carries which operation failed, not merely why. Protocols in this family
    /// answer each command on its own reply packet, so a refusal that did not
    /// say what it refused could not be delivered.
    Rejected {
        operation: Operation,
        reason: Reject,
    },

    LoggedIn {
        display_name: Name,
        profiles: Vec<Profile>,
    },
    /// The profiles on the authenticated account.
    ProfileList(Vec<Profile>),
    /// A profile slot was named.
    ProfileCreated {
        profile: Profile,
        slot: u8,
    },
    /// A profile slot was cleared.
    ProfileDeleted {
        profile: ProfileId,
        slot: u8,
    },
    /// Sides were assigned. Echoed to every occupant, with the request body
    /// as the assigning client sent it (see [`Command::AssignSides`]).
    SidesAssigned {
        slots: Vec<SideAssignment>,
        request: Vec<u8>,
    },
    /// The sides this connection sent were taken, acknowledged to it before
    /// [`Message::SidesAssigned`] reaches the room.
    SidesAcknowledged,
    /// The match this connection started is starting, acknowledged to it
    /// after [`Message::MatchStarting`] reaches the room. PES6's `0x4361`: a
    /// starter never sent it stays on a blank room screen while the other
    /// players move on to side selection (observed, 2026-09-29).
    MatchStartAcknowledged,
    /// A match state report was taken. PES6's `0x4378`, answered to every
    /// `0x4377` (inferred).
    MatchStateAcknowledged,
    /// A lag-out was taken (PES6's `0x437c`, four zero bytes, the default
    /// answer).
    LagOutAcknowledged,
    /// A request was carried out, where the title answers success with a
    /// plain status on the reply packet it would refuse it on. Fixed-binary
    /// titles send four zero bytes on the id after the request (inferred).
    Accepted {
        operation: Operation,
    },
    /// Game settings changed. Relayed to every occupant unchanged.
    GameSettings(Vec<u8>),
    /// The settings this connection sent were taken, acknowledged to it
    /// before [`Message::GameSettings`] reaches the room.
    GameSettingsAcknowledged,
    /// Who is in the room and who of them is taking part: every occupant, in
    /// room order, each with its position and its participant slot.
    ParticipationChanged {
        occupants: Vec<RoomOccupant>,
    },
    /// The spectator flag this connection asked for is set.
    SpectatingAcknowledged,
    /// Every participant said ready, so the room moved to the next pre-match
    /// screen. `step` counts the screens passed since the match was started:
    /// 0 is side selection, 1 match settings, 2 team selection, 3 kit
    /// selection, 4 formation and 5 the match itself. See
    /// `pes_proto::TitleSpec::steps_match_setup`.
    MatchSetupAdvanced {
        step: u8,
    },
    /// Everyone in a lobby, and the room each seated one is in.
    ///
    /// `seated` names only the players who are in a room; anyone not listed
    /// there is in the lobby itself.
    LobbyUserList {
        users: Vec<Profile>,
        seated: Vec<(ProfileId, RoomId)>,
    },
    /// One profile's full detail.
    ProfileDetail(Profile),
    /// Where to reach a peer, or nothing if they are not here.
    PeerLocation {
        peer: Option<PeerRecord>,
    },
    /// A room's owner changed.
    /// `password` is the room's, for the new owner: a PES 2017 owner takes a
    /// room over by setting its options again, password included.
    RoomOwnerChanged {
        room: RoomId,
        owner: ProfileId,
        password: Option<String>,
    },
    /// Room settings, relayed unchanged.
    RoomSettings(Vec<u8>),
    /// Spectator connection details, relayed unchanged.
    SpectatorInfo(Vec<u8>),
    /// A profile was selected on the login service. `detail` is the profile
    /// as a record shows it (its stats, rank and recent teams laid over it),
    /// for a title whose answer carries the record (PES6's `0x3042`, READ
    /// `0xb76a00`); `None` where nobody built one.
    ProfileSelected {
        profile: ProfileId,
        name: Name,
        detail: Option<Box<Profile>>,
    },
    /// A profile was selected on the lobby service.
    ///
    /// Distinct from [`Message::ProfileSelected`] because the two services answer
    /// on different packets with different bodies, and a client on one would not
    /// understand the other's.
    LobbyProfileSelected(Box<Profile>),

    LobbyList(Vec<LobbySummary>),
    LobbyJoined {
        lobby: LobbyId,
        scrollback: Vec<ChatMessage>,
    },
    LobbyLeft {
        lobby: LobbyId,
    },
    /// Someone else entered or left the lobby.
    LobbyOccupantArrived {
        profile: Profile,
    },
    LobbyOccupantLeft {
        profile: ProfileId,
    },
    /// A lobby occupant entered `room` (`seated`) or left it for the lobby.
    /// Sent to the whole lobby, the mover included, on a title whose lobby
    /// keeps a player record for each occupant
    /// (`pes_proto::TitleSpec::lobby_player_records`). The room is named
    /// either way because the PES5 record names the room just left.
    LobbyOccupantMoved {
        profile: Profile,
        room: RoomId,
        seated: bool,
    },

    /// Every room in the lobby, in full.
    ///
    /// Clients are sent complete room state rather than a listing summary, so
    /// this carries the same detail as [`Message::RoomUpdated`].
    RoomList(Vec<RoomDetail>),
    /// The invitations waiting for the receiver, oldest first. See
    /// [`Command::ListRoomInvitations`].
    RoomInvitations(Vec<RoomInvitation>),
    /// An invitation has just been added to the receiver's list (see
    /// [`Command::InviteToRoom`]), sent to the invited player's connection so
    /// a client that fetches its list only when told to can do so.
    RoomInvitationReceived(RoomInvitation),
    /// `match_time` is the first byte of the room's last game settings, once
    /// it has any: PES6's `0x4321` carries it after the status, and the
    /// client stores it where its game-settings parser puts that byte (read
    /// from the client).
    RoomJoined {
        room: RoomId,
        match_time: Option<u8>,
    },
    RoomLeft {
        room: RoomId,
    },
    RoomOccupantArrived {
        profile: ProfileId,
    },
    /// Somebody left the recipient's room: who, under what name, and the
    /// room's name, which PES5's notice to the room's owner carries.
    RoomOccupantLeft {
        profile: ProfileId,
        name: Name,
        room_name: String,
    },

    /// The addresses of everyone in the room, for direct peer connection.
    ///
    /// The title profile renders this as whatever begin/entry/end sequence its
    /// protocol requires.
    /// Where the other players in a room can be reached.
    ///
    /// `relay` says the addresses in `peers` must be **replaced** with relay
    /// endpoints before this goes out, because at least one participant cannot
    /// be reached directly. The World decides it and does not act on it:
    /// allocating a relay endpoint means binding a socket, and the World does no
    /// I/O. See `crate::model::PeerAddresses` and `World::room_is_relayed`.
    ///
    /// It names the host rather than being a flag, because a relay pair is
    /// directional and the substitution cannot be done without knowing which end
    /// is which. Match topology in this family is a star, so the legs are host
    /// to joiner and every one of them needs the host named. A bare `true` would
    /// leave the runtime guessing from record order, which nothing guarantees.
    ///
    /// `arrived` is set on the copy sent to the players already in a room when
    /// somebody joins it, and names the joiner. PES6 and PES 2009 tell those
    /// players about one arrival with a single `0x4330` carrying the joiner's
    /// record, and the PES6 client adds a room member only from that packet: a
    /// room owner sent the whole list again kept showing an empty room
    /// (observed, 2026-09-29). Titles with no such notice ignore it.
    PeerAddresses {
        room: RoomId,
        peers: Vec<PeerRecord>,
        relay: Option<ProfileId>,
        arrived: Option<ProfileId>,
    },

    ChatPosted(ChatMessage),
    /// An opaque body another occupant of the room handed to
    /// [`Command::RelayToRoom`], pushed to everyone else in the room.
    RoomRelayed {
        channel: u16,
        body: Vec<u8>,
    },
    /// A player named, or cleared, the guest playing beside them. Sent to that
    /// player as the answer to [`Command::SetGuest`].
    GuestSet {
        profile: ProfileId,
        guest: Option<Name>,
    },
    /// `profile` was put out of `room` by its owner, `by`. Sent to both of
    /// them: to the owner it answers [`Command::KickFromRoom`], to the player
    /// removed it comes before the [`Message::RoomLeft`] the removal produces.
    KickedFromRoom {
        room: RoomId,
        profile: ProfileId,
        by: ProfileId,
    },
    /// A key-value-era match in the recipient's room is over.
    MatchResult {
        room: RoomId,
        winner: Option<crate::model::Side>,
        reason: MatchEndReason,
        score: crate::model::Score,
        /// Who played each side, as the match reported it. PES 2021's result
        /// lists both players by side.
        home: Option<ProfileId>,
        away: Option<ProfileId>,
        /// What the match did to each player's rating, points and division,
        /// home first. Empty when nothing was recorded: no contest, or sides
        /// never reported. See [`crate::standings`].
        lines: Vec<crate::standings::ResultLine>,
        /// The session the match was played in, for a match in a started
        /// session room; `None` for any other.
        session: Option<crate::session_room::SessionMatch>,
    },
    /// The recipient's opponent gave the match up.
    OpponentGaveUp,
    /// A [`Command::SendNotice`] from another member of the recipient's room.
    NoticeReceived {
        from: ProfileId,
        data: String,
        channel: NoticeChannel,
    },

    /// Someone's ready flag changed. `code` is the byte they sent, which the
    /// fixed-binary era passes on unchanged (0, 1, 3 or 4).
    ReadyChanged {
        profile: ProfileId,
        ready: bool,
        code: u8,
    },
    /// The room is moving into team selection, with these participants.
    MatchStarting {
        participants: Vec<ProfileId>,
    },
    /// A captain's team choice.
    TeamSelected {
        profile: ProfileId,
        team: u16,
    },
    /// A room changed. Sent after anything that alters its state or occupancy.
    RoomUpdated(RoomDetail),
    /// The match finished with this score.
    MatchFinished {
        room: RoomId,
        score: Score,
    },

    /// A quick match search has started.
    QuickMatchSearching,
    /// A quick match search was given up.
    QuickMatchCancelled,
    /// Somebody else reserved the room this search is holding.
    ///
    /// Unsolicited: it arrives whenever the pairing completes, not in answer to
    /// anything the client just sent.
    QuickMatchFound {
        room: RoomId,
    },
    /// Everyone paired into a quick match room, in the order they searched;
    /// the first is its owner. Sent to each of them alongside
    /// [`Message::QuickMatchFound`], for a title that tells its players who
    /// they were paired with and how to reach them (PES 2013's
    /// `MSG_QUICK_MATCH_MEMBER_NOTICE_NTL`).
    QuickMatchPaired {
        room: RoomId,
        members: Vec<QuickMatchMember>,
    },
    /// Every member of a room has reported whether it reached the others;
    /// `ok` when all did. See [`Command::ReportMatchCheck`].
    MatchCheckVerdict {
        ok: bool,
    },
    /// A room-mate's relayed address. See [`Command::SendTurnAddress`].
    TurnAddressReceived {
        address: String,
        size: i64,
    },
    /// Which room the search reserved, if any, and who the asking player was
    /// paired with. `opponent` is `None` when there is nobody to name: no
    /// pairing, or the other member has gone.
    QuickMatchRoom {
        room: Option<RoomId>,
        opponent: Option<QuickMatchOpponent>,
    },
    /// The PES5-era quick match reply, which never carries a result.
    QuickMatchLegacyEmpty,
    /// A quick match message to a connection whose current search came by
    /// [`Command::LegacyQuickMatch`]: [`Message::QuickMatchSearching`],
    /// [`Message::QuickMatchCancelled`], [`Message::QuickMatchFound`],
    /// [`Message::QuickMatchPaired`], [`Message::QuickMatchRoom`], or a
    /// [`Message::Rejected`] for one of the three quick match operations.
    /// Profiles that have no such request never receive it.
    LegacyQuickMatch(Box<Message>),
    /// Players whose name matched a search.
    PlayerSearchResults(Vec<crate::model::SearchHit>),

    // --- Friends and blocking ---
    /// The offer was passed on. Says nothing about whether it is accepted.
    FriendRequestSent,
    /// Somebody is offering friendship. Unsolicited, to the target.
    FriendRequestReceived {
        from: ProfileId,
    },
    /// The offer this connection answered is settled.
    FriendRequestAnswered,
    /// The offer this connection made was accepted. Unsolicited, to the asker.
    FriendRequestAccepted,
    /// The offer this connection made will not be accepted.
    ///
    /// Carries why, because the recorded session sends a different code for a declined
    /// offer than for one that could not fit in somebody's list, and the client
    /// shows a different message for each.
    FriendRequestFailed {
        reason: FriendFailure,
    },
    /// The offer this connection made was withdrawn, acknowledged to the sender.
    FriendRequestCancelled,
    /// A friend was removed, acknowledged to the remover with the profile it
    /// named. PES5's `0x4512` carries that id and its parser deletes the
    /// list entry that matches it (READ, `0x83b460`).
    FriendRemoved {
        profile: ProfileId,
    },
    PlayerBlocked,
    PlayerUnblocked,
    /// The friends and blocked list, in one response.
    ///
    /// One list, not two. The recorded session keeps both in a single table with a flag
    /// and returns them together, with the flag in the record.
    FriendList(Vec<SocialEntry>),
    /// The friends list for the network menu: the same people as
    /// [`Message::FriendList`], blocked players included with their flag, in
    /// the menu's own record. PES6 shows friends only; PES5 fills its friend
    /// and block lists from it.
    MenuFriendList(Vec<SocialEntry>),
    /// One person joined this connection's friends or blocked list. Sent beside
    /// [`Message::FriendList`] for a dialect whose client keeps the list and
    /// takes changes one entry at a time (PES5's `0x4524`).
    FriendListEntryAdded(SocialEntry),
    /// One person left this connection's friends or blocked list (PES5's
    /// `0x4525`).
    FriendListEntryRemoved {
        profile: ProfileId,
    },
    /// Stored messages.
    InboxList(Vec<InboxMessage>),
    /// Friends and outstanding requests, each half its own list. See
    /// [`Command::ListSocial`].
    SocialOverview {
        friends: Vec<SocialEntry>,
        sent: Vec<SocialEntry>,
        received: Vec<SocialEntry>,
    },
    /// A follow update was applied.
    FollowsUpdated,
    /// A follow's lock flag was set.
    FollowLocked,
    FollowList(Vec<crate::model::FollowEntry>),
    /// A refusal update was applied; carries the list as it now stands, which
    /// PES 2021's co-op list reads back in the same reply. Each entry's
    /// `blocked` is false: the list says what they are.
    MatchRejectsUpdated {
        list: crate::model::RejectList,
        entries: Vec<SocialEntry>,
    },
    MatchRejectList {
        list: crate::model::RejectList,
        entries: Vec<SocialEntry>,
    },
    PublicProfileSet,
    PlayerCard(Box<crate::model::PlayerCard>),
    /// The answer to [`Command::GetCoopProfile`].
    CoopProfile(Box<crate::model::PlayerCard>),
    /// The mail this connection sent was stored.
    MailSent {
        mail: crate::ids::MailId,
    },
    /// A mail arrived. Unsolicited, to the recipient's connections.
    MailReceived(Box<crate::model::Mail>),
    MailList {
        folder: crate::model::MailFolder,
        mails: Vec<crate::model::Mail>,
    },
    MailDetail {
        folder: crate::model::MailFolder,
        mail: Box<crate::model::Mail>,
    },
    MailDeleted {
        folder: crate::model::MailFolder,
    },

    // --- The PES5 challenge flow ---
    /// Somebody is challenging for this room. Unsolicited, to its owner, who
    /// is shown the challenger's profile.
    ChallengeReceived {
        challenger: Box<Profile>,
        ping: u8,
    },
    /// The challenge this connection made was accepted.
    ChallengeAccepted {
        room: RoomId,
    },
    /// The challenge this connection made will not happen.
    ///
    /// Covers a refusal by the owner and a room that could not be challenged at
    /// all. The recorded session sends one code for both.
    ChallengeRefused,
    /// The challenge this connection was answering is settled, acknowledged to
    /// the owner. Carries who and where, which the owner's screen shows.
    ChallengeSettled {
        challenger: Name,
        room: RoomId,
        room_name: String,
    },
    /// A challenge was withdrawn. Unsolicited, to the room's owner.
    ChallengeWithdrawn,
    /// The withdrawal was acknowledged to whoever made it.
    ChallengeCancelled,
    /// The challenger the room's owner was answering dropped. Unsolicited, to
    /// the owner.
    ChallengerDropped,
    /// A match in the recipient's room ended because a player in it dropped.
    MatchAbandonedByDrop,
    /// The room's match length changed, confirmed to whoever set it.
    MatchTimeSet {
        minutes: u8,
    },
    /// The requester's own answer to a participation toggle.
    ///
    /// Separate from the [`Message::ParticipationChanged`] broadcast the room
    /// gets. The recorded session sends both: the room is told who is playing, and the
    /// player who asked is told what happened to their own request. A client that got only the broadcast
    /// would be waiting on a packet that never came.
    ///
    /// `requested` is what they asked for; `effective` is what they got, which
    /// differs when a server refuses the change.
    ///
    /// `slot` is the requester's participant slot afterwards, `None` when it
    /// is not taking part.
    ParticipationAcknowledged {
        requested: bool,
        effective: bool,
        slot: Option<u8>,
    },
    /// The requester's own answer to a ready toggle. See
    /// [`Message::ParticipationAcknowledged`] for why this is separate from the
    /// broadcast.
    ReadyAcknowledged,
    /// A favourite player was stored.
    FavouritePlayerSet,
    /// The settings this profile uploaded, or that it has none.
    ///
    /// `blobs` empty means none are stored. The client is told that explicitly
    /// rather than left waiting, because it asks for settings on every login.
    Settings {
        profile: ProfileId,
        blobs: Vec<Vec<u8>>,
    },
    /// A goal was recorded, acknowledged to the client that reported it.
    ///
    /// Separate from the score broadcast that goes to the room. The captured
    /// server answers the reporting client on its own packet and updates
    /// everyone else on another, and a client waiting on the first would hang if
    /// it only got the second.
    GoalRecorded,
    /// A quick match report was taken. PES6 answers each on the id after the
    /// request, four zero bytes (observed, `0x6061`, `0x6071`, `0x6081`,
    /// `0x6091`, `0x60c1`).
    QuickMatchReported(QuickMatchReport),
    /// What a quick match did to its players, answering
    /// [`Command::EndQuickMatch`]. The same table a room match's return to the
    /// menu is answered with ([`Message::MatchExited`]); empty `lines` when
    /// nothing was recorded.
    QuickMatchEnded {
        participants: Vec<ProfileId>,
        lines: Vec<crate::standings::ResultLine>,
    },
    /// The settings a quick match client sent ([`Command::RelayQuickMatchSettings`]),
    /// relayed unchanged to the other player.
    QuickMatchSettings(Vec<u8>),
    /// The sender's acknowledgement of [`Command::RelayQuickMatchSettings`].
    /// PES6 answers on `0x6041`, a u32 status (observed answered with 0, and
    /// the setup carried on).
    QuickMatchSettingsTaken,
    /// A record of [`Command::RelayQuickMatch`], unchanged, to the other
    /// player.
    QuickMatchRelayed {
        kind: QuickMatchRelay,
        body: Vec<u8>,
    },
    /// The sender's acknowledgement of [`Command::RelayQuickMatch`].
    QuickMatchRelayTaken {
        kind: QuickMatchRelay,
    },
    /// A quick match player's ready byte, to the other player, as a room's
    /// ready ([`Message::ReadyChanged`]) goes to the rest of the room.
    QuickMatchReadyChanged {
        profile: ProfileId,
        code: u8,
    },
    /// The other player of a paired quick match left it before kickoff. PES6
    /// `0x60c0` from the server, as the room match's `0x437e`: READ, both
    /// reach the same handler (`0xa5883d`), which on a quick match pre-match
    /// screen answers `0x60c2` and ends the match setup (`0xa64fe0`,
    /// `0xa51c40`). Without it the player who stayed waits at the screen for
    /// good (observed at "Kit selection [1/4]", 2026-10-04).
    QuickMatchOpponentLeft,
    /// A room match's setup lost a participant before kickoff, told to the
    /// players still in the room. PES6 `0x437e`, an empty packet. READ: its
    /// handler (`0xa5883d`) is the one a quick match's server `0x60c0`
    /// reaches; in a room it answers with the client's `0x437b` and leaves
    /// the setup screens (`0xa63ac0`), so a player who stayed is not left at
    /// "Kit selection" for good.
    RoomSetupAbandoned,
    /// A player's exit from a match was recorded, acknowledged to them.
    ///
    /// Carries what the room's last match did to each of its players:
    /// `participants` in participant-slot order, and a line for each one the
    /// match recorded. Empty `lines` when nothing was recorded.
    MatchExited {
        participants: Vec<ProfileId>,
        lines: Vec<crate::standings::ResultLine>,
    },

    // --- Groups ---
    GroupSearchResults(Vec<GroupSummary>),
    /// One group in full.
    GroupInfo(Box<GroupDetail>),
    GroupCreated {
        group: GroupId,
    },
    GroupApplied,
    GroupApplicationCancelled,
    GroupApplicantDecided,
    /// Who is waiting on the leader.
    ApplicantList(Vec<GroupMember>),
    GroupInviteSent,
    /// Somebody is offering a place in their group. Unsolicited, to the target.
    GroupInviteReceived {
        from: ProfileId,
    },
    /// The invitation this connection answered is settled.
    GroupInviteAnswered,
    /// The invitation this connection sent was answered. Unsolicited.
    ///
    /// Carries the outcome as the recorded session does, on one packet with a code,
    /// rather than as two packets.
    GroupInviteResolved {
        outcome: GroupInviteOutcome,
    },
    GroupInviteCancelled,
    GroupMemberKicked,
    GroupMemberList(Vec<GroupMember>),
    /// A group's recent matches. Always empty; the recorded session has no group-match
    /// reporting either.
    GroupMatchList(Vec<Score>),
    GroupMessagePosted,
    /// A group's ban list, oldest ban first.
    GroupBanList(Vec<GroupMember>),
    /// The ban on a player was lifted.
    GroupBanLifted,
    /// The offer of leadership this connection made was withdrawn.
    LeadershipOfferCancelled,
    /// A request on a board post was accepted.
    GroupPostKeyHandled,
    GroupPostIdHandled,
    LeadershipOffered,
    /// Somebody is offering leadership. Unsolicited, to the target.
    LeadershipOfferReceived {
        from: ProfileId,
    },
    /// The offer this connection answered is settled.
    ///
    /// Rendered with a five-byte body, which is the one place in this protocol a
    /// status is not four. See the title profile.
    LeadershipAnswered,
    /// The offer this connection made was answered. Unsolicited.
    LeadershipResolved {
        accepted: bool,
    },
    GroupLeft,
    GroupDisbanded,
    InvitePermissionChanged,
    RecruitingChanged,
    GroupCommentChanged,

    // --- Groups addressed by their leader ---
    /// The answer to [`Command::DescribeGroups`], carrying the view it asked
    /// for. `total` is how many matched before paging, and `offset` where
    /// this page starts among them.
    GroupRecords {
        view: GroupView,
        groups: Vec<crate::model::GroupRecord>,
        total: usize,
        offset: usize,
    },
    /// The answer to [`Command::ListGroupRequests`].
    GroupRequests {
        direction: RequestDirection,
        requests: Vec<crate::model::GroupRequestRow>,
    },
    GroupPlaceOffered,
    GroupOfferWithdrawn,
    GroupOfferAnswered,
    /// The answer to [`Command::AnswerGroupRequests`], saying which way.
    GroupRequestsAnswered {
        accepted: bool,
    },
    GroupSettingsChanged,
    /// The answer to [`Command::JoinGroup`].
    GroupEntered {
        group: GroupId,
    },
    /// The answer to [`Command::DescribeGroupOf`]: the player it is about and
    /// that player's group. A group the asker is already in is never the
    /// answer. With no such group, `group` is `None` and `profile` is the
    /// first listed player in no group at all, whose card a title may fill
    /// from its own records; `profile` is `None` too when every listed player
    /// is in the asker's group, so there is nothing to show.
    GroupCard {
        profile: Option<ProfileId>,
        name: Name,
        group: Option<Box<crate::model::GroupRecord>>,
    },

    /// How a team-rank search stands. See [`TeamMatchUpdate`].
    TeamMatch(TeamMatchUpdate),
    /// How a session room stands. See
    /// [`crate::session_room::SessionRoomUpdate`].
    SessionRoom(crate::session_room::SessionRoomUpdate),
    /// How a competition stands. See
    /// [`crate::competition::CompetitionUpdate`].
    Competition(crate::competition::CompetitionUpdate),
    /// What a challenge between members tells a connection. See
    /// [`crate::member_challenge::Notice`].
    MemberChallenge(crate::member_challenge::Notice),

    // --- Match records ---
    /// The answer to [`Command::GetPlayerRecord`], carrying the view it asked
    /// for.
    PlayerRecord(Box<crate::records::PlayerRecord>),
    /// The answer to [`Command::GetRoomScore`]: `None` when the requester is in
    /// no room.
    RoomScore(Option<Box<RoomScore>>),
    /// The answer to [`Command::GetRanking`].
    Ranking(Box<crate::records::Ranking>),
    /// The answer to [`Command::GetDivision`], carrying the view it asked for.
    Division(Box<crate::standings::DivisionReport>),
    /// The answer to [`Command::GetQuickMatchNumbers`].
    QuickMatchNumbers(QuickMatchNumbers),
}

/// The people in each quick match mode of one title, for the Quick Match menu's
/// data panel.
///
/// A person counts once whether the search is still waiting for an opponent or
/// the match is being played, and a console with a local guest counts two.
/// Friendly 1 vs 1 has no row on the panel and is not counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QuickMatchNumbers {
    pub rank_1vs1: u32,
    pub rank_2vs2: u32,
    pub free_2vs2: u32,
}

/// The running score of a room's match, by side and period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomScore {
    pub home_team: Option<u16>,
    pub away_team: Option<u16>,
    pub home_goals: crate::model::PeriodGoals,
    pub away_goals: crate::model::PeriodGoals,
}

/// Which stream a [`Command::SendNotice`] travels on. Every title with notices
/// has the first; PES 2021 also has the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoticeChannel {
    #[default]
    Sync,
    System,
    /// A room's own notices: PES 2017's lobby room shares each member's team
    /// through `CMD_SEND_NOTICE`/`CMD_WATCH_NOTICE`.
    Room,
    /// What a room's owner decided for its match, relayed to every named
    /// member, the owner included: PES 2010's `CMD_WATCH_DECIDE_*` pushes,
    /// which its own client reads as well (`data` is the whole push, rendered).
    Decided,
}

/// How a group invitation ended, as the recorded session distinguishes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupInviteOutcome {
    Accepted,
    Declined,
    GroupFull,
}

/// Why a friend request will not be honoured.
///
/// The recorded session distinguishes these by error code on the same packet, so
/// collapsing them would change what the client shows the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FriendFailure {
    /// The other player said no, or their invitation window closed.
    Declined,
    /// The asker withdrew the offer. Sent to the player it was made to.
    Withdrawn,
    /// The asker's own list is full.
    OwnListFull,
    /// The answering player's list is full.
    TheirListFull,
    /// Anything else.
    Failed,
}

/// What a client asked for.
///
/// A domain concept rather than a wire one: it names the request, and a title
/// profile decides which packet answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Authenticate,
    SelectProfile,
    SelectProfileSlot,
    SelectProfileNamed,
    ListProfiles,
    CreateProfile,
    DeleteProfile,
    ListLobbies,
    JoinLobby,
    LeaveLobby,
    EnterGroupLobby,
    LeaveGroupLobby,
    ListRooms,
    ListLobbyUsers,
    GetProfileDetail,
    LookupPeer,
    SetRoomOwner,
    SetRoomName,
    RelayRoomSettings,
    RelaySpectatorInfo,
    SetComment,
    SetFavouritePlayer,
    SetFavouriteTeam,
    SetProfileCard,
    InviteToRoom,
    SetRoomInviteOnly,
    ListRoomInvitations,
    UploadSettings,
    RequestSettings,
    SaveProfileData,
    CreateRoom,
    JoinRoom,
    LeaveRoom,
    SetParticipation,
    Spectate,
    RequestPeerAddresses,
    Chat,
    SendNotice,
    ReportMatch,
    SetReady,
    StartMatch,
    SelectTeam,
    ReportMatchState,
    SetMatchTime,
    ReportGoal,
    ReportClock,
    EndMatch,
    CancelParticipationFor,
    AssignSides,
    SetGameSettings,
    Challenge,
    RespondToChallenge,
    CancelChallenge,
    QuickMatch,
    CancelQuickMatch,
    AcceptQuickMatch,
    ReportMatchCheck,
    GetQuickMatch,
    QuickMatchLegacy,
    SearchPlayers,
    AddFriend,
    RespondToFriendRequest,
    CancelFriendRequest,
    RemoveFriend,
    BlockPlayer,
    UnblockPlayer,
    ListFriends,
    ListInbox,
    ListSocial,
    UpdateFollows,
    LockFollow,
    ListFollows,
    UpdateMatchRejects,
    ListMatchRejects,
    /// The co-op list's operations, apart from the match list's because each
    /// list is answered on its own command. See [`crate::model::RejectList`].
    UpdateCoopRejects,
    ListCoopRejects,
    SetPublicProfile,
    GetPlayerCard,
    GetCoopProfile,
    SendMail,
    /// Each mail operation has one per folder, because PES 2013 answers each
    /// folder on its own command. See [`crate::model::MailFolder`].
    ListMail,
    ListSentMail,
    ReadMail,
    ReadSentMail,
    DeleteMail,
    DeleteSentMail,
    SearchGroups,
    GetGroupInfo,
    CreateGroup,
    ApplyToGroup,
    CancelGroupApplication,
    DecideOnApplicant,
    ListApplicants,
    InviteToGroup,
    RespondToGroupInvite,
    CancelGroupInvite,
    KickFromGroup,
    ListGroupMembers,
    ListGroupMatches,
    MessageGroup,
    ListGroupBans,
    UnbanFromGroup,
    BanFromGroup,
    CancelLeadershipOffer,
    ActOnGroupPostByKey,
    ActOnGroupPostById,
    OfferLeadership,
    RespondToLeadership,
    LeaveGroup,
    DisbandGroup,
    ToggleInvitePermission,
    SetRecruiting,
    SetGroupComment,
    SetGuest,
    KickFromRoom,
    OfferGroupPlace,
    WithdrawGroupOffer,
    AnswerGroupOffer,
    /// [`Command::AnswerGroupRequests`] accepting.
    AcceptGroupRequests,
    /// [`Command::AnswerGroupRequests`] declining.
    DeclineGroupRequests,
    SetGroupSettings,
    JoinGroup,
}

/// Why a command was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reject {
    NotPlaying,
    NotACaptain,
    /// Two players' game data differ (their roster hashes), and the
    /// deployment compares them.
    RosterMismatch,
    /// Taking part asked for again within [`crate::world::PARTICIPATION_LOCKOUT_SECS`]
    /// of the room's owner cancelling it (`0x4380`).
    RecentlyCancelled,
    /// The server is in maintenance mode.
    Maintenance,
    /// Two players' `CMD_CHECK_CHEAT` reports differ (their entry or param
    /// checksums), and the deployment compares them.
    ///
    /// **Chosen**, not observed: this is a separate variant from
    /// [`Reject::RosterMismatch`] because the two features are configured and
    /// reported independently (roster hash at fixed-binary login,
    /// checksums from a key-value era's own anti-tamper command), but nothing
    /// establishes that a real client tells the two refusals apart on the
    /// commands that can carry either, so both are rendered as the same wire
    /// code wherever `RosterMismatch` already is. See
    /// `pes_era_keyvalue::cheat`.
    ChecksumMismatch,
    WrongPhase,
    NotAuthenticated,
    /// The login names an account that is online from another address. A
    /// separate variant from [`Reject::NotAuthenticated`] so a key-value
    /// title can answer `CMD_LOGIN` with the result the client lists for it
    /// (`ERR_ALREADYLOGGEDIN`).
    AlreadyLoggedIn,
    NoProfileSelected,
    AlreadyInLobby,
    NotInLobby,
    LobbyFull,
    NoSuchLobby,
    NoSuchRoom,
    RoomFull,
    WrongPassword,
    /// The room admits only players its owner invited, and this one was not.
    NotInvited,
    AlreadyInRoom,
    NotInRoom,
    NameTooLong,
    /// Another room in this lobby already has this name.
    RoomNameTaken,
    /// Another account already uses this profile name.
    ///
    /// Names are unique across the whole deployment, case-insensitively, which
    /// the recorded session schema enforces with a unique index under a case-insensitive
    /// collation.
    ProfileNameTaken,
    /// No such profile slot. Accounts hold a fixed number.
    NoSuchSlot,
    /// Participation was cancelled by a captain and has not cooled down.
    ParticipationOnCooldown,
    /// The slot already holds a profile.
    SlotOccupied,
    TooManyRooms,
    RateLimited,
    /// A quick match search is already running on this connection.
    AlreadySearching,
    /// Nothing to cancel or report: no search is running.
    NotSearching,
    /// No challenge is outstanding to answer or withdraw.
    NoSuchChallenge,
    /// A challenge for this room is already waiting on its owner.
    ChallengePending,
    /// The room has no owner to ask.
    NoRoomOwner,
    /// The two players are not running the same game.
    ///
    /// The recorded session checks this before letting a challenge through, because a
    /// match between two builds desynchronises.
    TitleMismatch,

    // --- Friends and blocking ---
    /// The friends list is at its cap.
    FriendListFull,
    /// The block list is at its cap.
    BlockListFull,
    AlreadyFriends,
    NotFriends,
    AlreadyBlocked,
    NotBlocked,
    /// A player cannot friend or block themselves.
    CannotTargetSelf,
    /// No friend request is outstanding to answer or withdraw.
    NoSuchRequest,
    /// A request between these two players is already outstanding.
    RequestPending,
    /// That player is not connected.
    ///
    /// Friending needs the other player present: the offer is delivered to their
    /// screen and answered there. The recorded session has the same requirement and
    /// handles it by crashing on a null connection.
    PlayerNotHere,
    /// The follow list is at its cap.
    FollowListFull,
    /// There is no such follow to lock.
    NotFollowing,
    /// The match-reject list is at its cap.
    RejectListFull,
    /// A co-op room admits only players of another co-op level.
    CoopLevelNotMet,
    /// A co-op room admits only players of a better courtesy rating.
    CoopMannerNotMet,
    /// The recipient's inbox is at its cap.
    MailboxFull,
    /// No such mail in that folder.
    NoSuchMail,
    // --- Groups ---
    NoSuchGroup,
    AlreadyInGroup,
    NotInGroup,
    /// The operation needs the group's leader and this player is not.
    NotLeader,
    /// This player may not invite others into the group.
    NotPermitted,
    GroupFull,
    /// Another group already has this name.
    GroupNameTaken,
    /// This player is banned from that group.
    BannedFromGroup,
    /// A leader cannot leave a group that still has other members.
    LeaderMustHandOver,

    /// An external system owns this, and it is read-only here.
    ///
    /// Carries no URL: where to go is a deployment's business and belongs in the
    /// title profile, which is what renders a refusal. See
    /// `docs/community-services.md` section 5.
    ManagedExternally,
    /// The operation needs the room's owner and this player is not.
    NotRoomOwner,
    /// An admin muted this account's chat and the mute has not expired.
    Muted,
}

/// Something the runtime should do. The World never performs these itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Send to one connection.
    Send { conn: ConnId, message: Message },
    /// Send the same message to several connections.
    ///
    /// Kept as one effect rather than N sends so the runtime can serialize the body
    /// once and share it. That sharing is the broadcast optimization, and splitting
    /// this into individual sends here would silently discard it.
    Broadcast {
        conns: Vec<ConnId>,
        message: Message,
    },
    /// Close a connection.
    Disconnect { conn: ConnId },
}

/// Which audience a logged chat line reached, for [`Event::ChatLogged`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ChatScope {
    Lobby,
    Room,
    /// The sender's group, named so the moderation log can tell which one -
    /// unlike the bare `Group` this replaces, which had nothing to name it by.
    Group {
        group: crate::ids::GroupId,
    },
    Private {
        to: ProfileId,
    },
}

/// A durable fact. Consumed by storage and by hooks, never by the World.
///
/// Serializable because it is what gets written to the write-ahead log. This is the
/// only type in the domain layer that persistence sees, which keeps the rest of the
/// model free to change without a migration.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Event {
    PlayerOnline {
        profile: ProfileId,
    },
    PlayerOffline {
        profile: ProfileId,
    },
    /// The title (`pes_proto::Title::as_str`) a profile was created or
    /// selected under. Profile ids are one counter across titles, so this is
    /// the only record of which title's player a profile is; it is what scopes
    /// a title's ranking pages. Idempotent, and written again on every
    /// selection so a profile created before it existed is tagged the next
    /// time its player logs in.
    ProfileTitled {
        profile: ProfileId,
        title: String,
    },
    /// The profile an account selected, so a restarted World lists the
    /// account under it. Friendships and blocks are between accounts and a
    /// fixed-binary client's lists are of profiles; without this an account
    /// is listed as its first profile until it next selects one. Written on
    /// every selection; the last one wins.
    ProfileChosen {
        user: UserId,
        profile: ProfileId,
    },
    /// `slot` is the one the client named, which is where the profile stays:
    /// the client addresses profiles by slot, and an account with a gap has
    /// its later profiles where they were, not moved up.
    ProfileCreated {
        profile: ProfileId,
        user: UserId,
        name: String,
        slot: u8,
    },
    ProfileDeleted {
        profile: ProfileId,
        user: UserId,
    },
    /// A record a client set about its own player. See
    /// [`Command::SaveProfileData`]; a later event with the same `profile` and
    /// `key` replaces this one.
    ProfileDataSaved {
        profile: ProfileId,
        key: String,
        fields: Vec<(String, String)>,
    },
    RoomCreated {
        room: RoomId,
        lobby: LobbyId,
        by: ProfileId,
    },
    RoomClosed {
        room: RoomId,
    },
    ChatPosted {
        lobby: LobbyId,
        from: ProfileId,
        text: String,
    },
    /// An admin asked in game for a shutdown at `HH:MM` (`#shutdown`), as
    /// typed; the server schedules it as the panel's shutdown does.
    ShutdownRequested {
        at: String,
    },
    /// A chat line of this account hit a banned word (and was replaced), for
    /// the server's automatic sanctions.
    BannedWordUsed {
        account: UserId,
        /// The line as written, kept with the sanction it brings.
        #[serde(default)]
        line: String,
    },
    /// An account logged in on `title` from `address`, for the operator's
    /// login log and its shared-address report.
    LoginRecorded {
        account: UserId,
        address: String,
        title: String,
        at: i64,
    },
    /// A logged-in session ended, for the same log as
    /// [`Event::LoginRecorded`].
    LogoutRecorded {
        account: UserId,
        address: String,
        title: String,
        at: i64,
    },
    /// The roster hash a fixed-binary login carried, as hex, kept per
    /// account.
    RosterHashSeen {
        account: UserId,
        roster: String,
    },
    /// A title's lobby list as an operator last edited it, kept for the next
    /// start.
    LobbiesSaved {
        title: String,
        lobbies: Vec<crate::world::LobbyEdit>,
    },
    /// An operator changed a recorded match's score, or deleted it (`None`).
    MatchEdited {
        match_id: MatchId,
        record: Option<Box<crate::records::MatchRecord>>,
    },
    /// A profile's whole record, recounted after a match was edited.
    StatsRecounted {
        profile: ProfileId,
        stats: Box<crate::records::PlayerStats>,
    },
    /// An operator renamed a profile.
    ProfileRenamed {
        profile: ProfileId,
        name: String,
    },
    /// A server setting an operator changed at run time, kept for the next
    /// start (`server_name`).
    SettingSaved {
        key: String,
        value: String,
    },
    /// The durable twin of [`Event::ChatPosted`], carrying what a moderation
    /// log needs and that one does not: when, on which title, and whether the
    /// line was lobby-wide, room-scoped or a private message. Kept as its own
    /// variant rather than added fields on `ChatPosted`, so a log entry
    /// written before this existed still deserializes unchanged.
    ChatLogged {
        at: i64,
        /// `Title::as_str()`, not the enum itself: `Title` carries no `serde`
        /// impl, and giving it one for this alone would be a wider change
        /// than a log record needs.
        title: String,
        scope: ChatScope,
        lobby: LobbyId,
        from: ProfileId,
        from_name: String,
        text: String,
    },
    /// An admin muted this account's chat, durably: see
    /// `Command::AdminMuteAccount`. A later mute on the same account replaces
    /// this one rather than stacking, both in storage and in the World's own
    /// in-memory map.
    AccountMuted {
        account: UserId,
        until: i64,
    },
    /// The mute above was lifted early, through `Command::AdminUnmuteAccount`.
    AccountUnmuted {
        account: UserId,
    },
    MatchStarted {
        match_id: MatchId,
        room: RoomId,
        home: ProfileId,
        away: ProfileId,
    },
    MatchCompleted {
        match_id: MatchId,
        home: ProfileId,
        away: ProfileId,
        score: (u8, u8),
        /// The whole of the match as history keeps it: who won and why, goals
        /// by period, teams, names and date. Storage counts statistics from
        /// it with the World's own rule (`crate::records`).
        ///
        /// `None` in a log written before it was carried, where the score is
        /// all there is and decides.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        record: Option<Box<crate::records::MatchRecord>>,
    },
    /// A match that was set up ended without being played to a result: either
    /// before kickoff (a pairing or room match whose setup was dropped, or a
    /// no contest that was never played), or after kickoff by a walkout, a
    /// forfeit, a give-up or an abnormal end.
    ///
    /// For an operator's counters and lists only (`pes_server::observe`);
    /// storage projects nothing from it, since the records and
    /// `MatchAbandoned` already carry what history keeps. Names and title
    /// travel in the event because the players may be gone by the time a
    /// consumer looks.
    MatchEndedEarly {
        room: RoomId,
        /// The title's stable name, [`pes_proto::Title::as_str`].
        title: String,
        home: String,
        away: String,
        kicked_off: bool,
    },
    /// A player left while a match was under way.
    ///
    /// Recorded separately because it counts against the player, and because the
    /// result is not a normal one.
    MatchAbandoned {
        match_id: MatchId,
        room: RoomId,
        by: ProfileId,
    },

    // --- Friends and blocking ---
    //
    // Account-scoped, like the graph they describe. A projector writing these to
    // profile-scoped storage expands them; that expansion belongs in
    // the projector, not here.
    FriendAdded {
        a: UserId,
        b: UserId,
    },
    FriendRemoved {
        a: UserId,
        b: UserId,
    },
    PlayerBlocked {
        by: UserId,
        target: UserId,
    },
    PlayerUnblocked {
        by: UserId,
        target: UserId,
    },
    /// Directed, like a block. See `crate::social`.
    PlayerFollowed {
        by: UserId,
        target: UserId,
    },
    PlayerUnfollowed {
        by: UserId,
        target: UserId,
    },
    FollowLockChanged {
        by: UserId,
        target: UserId,
        locked: bool,
    },
    MatchRejectAdded {
        by: UserId,
        target: UserId,
        list: crate::model::RejectList,
    },
    MatchRejectRemoved {
        by: UserId,
        target: UserId,
        list: crate::model::RejectList,
    },
    /// The whole of what a profile shows others, not a delta, so the latest
    /// event is the state.
    PublicProfileChanged {
        profile: ProfileId,
        favourite_team: String,
        favourite_player: String,
        intro: String,
    },
    /// A cup changed: created, entered, drawn, decided. The whole cup, to
    /// be stored as one row. See [`crate::cup`].
    CupSaved {
        cup: Box<crate::cup::Cup>,
    },
    /// A cup was deleted (`CupAction::Delete`); its row goes too.
    CupDeleted {
        cup: u32,
    },
    /// A fixed-binary season closed: every placed player's row, for the
    /// history. Storage starts their counts again, as the World did.
    SeasonClosed {
        season: u32,
        rows: Vec<crate::records::SeasonRow>,
        /// When it closed, Unix seconds; 0 in a log written before this was
        /// carried.
        #[serde(default)]
        closed_at: i64,
    },
    /// Profile-scoped at both ends, like the mail it records. Names are not
    /// carried: they are the profiles' own and stored with them.
    MailSent {
        mail: crate::ids::MailId,
        from: ProfileId,
        to: ProfileId,
        subject: String,
        body: String,
        sent_at: u64,
    },
    /// One end removed its copy. See [`crate::model::Mail`].
    MailDeleted {
        mail: crate::ids::MailId,
        folder: crate::model::MailFolder,
    },
    /// The recipient opened a mail. See `Mail::read`.
    MailRead {
        mail: crate::ids::MailId,
    },

    // --- Groups ---
    GroupCreated {
        group: GroupId,
        by: UserId,
        name: String,
    },
    GroupJoined {
        group: GroupId,
        user: UserId,
    },
    GroupLeft {
        group: GroupId,
        user: UserId,
    },
    GroupKicked {
        group: GroupId,
        user: UserId,
        by: UserId,
    },
    /// A member's role changed: a permission toggle or a handover.
    GroupRoleChanged {
        group: GroupId,
        user: UserId,
        role: u8,
    },
    GroupDisbanded {
        group: GroupId,
        by: UserId,
    },
    /// The group's free text or recruiting state changed; carries all three as
    /// they now stand, so storage can keep them without asking the World, and
    /// the name when this change set it (`None` when it did not).
    ///
    /// `serde(default)` on each, because a log written before they were carried
    /// holds this event with the group id alone, and replaying it must still
    /// read.
    GroupDetailsChanged {
        group: GroupId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default)]
        comment: String,
        #[serde(default)]
        recruiting: u8,
        #[serde(default)]
        recruit_comment: String,
    },
    /// A match concluded in the group's own lobby; carries the group's total
    /// as it now stands, so storage keeps it without asking the World.
    GroupMatchCounted {
        group: GroupId,
        matches: u16,
    },
    /// A player asked to join. Waiting on the leader until closed.
    GroupApplied {
        group: GroupId,
        user: UserId,
        at: i64,
    },
    /// An application is no longer waiting: withdrawn, declined, accepted (a
    /// [`Event::GroupJoined`] says so as well) or overtaken by another group.
    GroupApplicationClosed {
        group: GroupId,
        user: UserId,
    },
    /// A group invited a player, to be answered later. The standing kind of
    /// invitation; the fixed-binary era's live one is not stored.
    GroupInvited {
        group: GroupId,
        by: UserId,
        user: UserId,
        at: i64,
    },
    /// A standing invitation is no longer waiting, for any reason.
    GroupInvitationClosed {
        group: GroupId,
        user: UserId,
    },

    // --- Match records ---
    /// The team a match report names for a side is not the team its player
    /// entered the match with. Flagged for the operator and acted on by
    /// nothing: the match goes on and is recorded as reported.
    TeamMismatch {
        profile: ProfileId,
        side: crate::model::Side,
        chosen: u16,
        reported: u16,
    },
    /// The teams of a match already recorded, reported after its result.
    /// `None` leaves a side's team as it was.
    MatchTeamsRecorded {
        match_id: MatchId,
        home: Option<u16>,
        away: Option<u16>,
    },

    /// A competition changed; `None` once it is over and gone. Carries the
    /// whole record, which is small, so storage keeps one row per
    /// competition and a restart reads back exactly what the World held.
    CompetitionSaved {
        /// The title the competition belongs to, as `Title::as_str` spells it
        /// (empty for none); with `compe` it names the
        /// row, since the same cup is one competition per title.
        title: String,
        compe: u32,
        record: Option<crate::competition::CompetitionRecord>,
    },
}

/// What a ready-toggle asked for.
///
/// The wire carries a single byte and the recorded session treats four values
/// distinctly. Two of them are only meaningful after a match has finished, which
/// is why this is an enum rather than a flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadyState {
    /// Withdraw readiness. After a match, leave it.
    NotReady,
    /// Ready to play.
    Ready,
    /// Play again, choosing teams afresh.
    PlayAgainNewTeams,
    /// Play again with the same teams.
    PlayAgainSameTeams,
    /// A value the recorded session ignores. Carried rather than dropped so an
    /// unexpected one shows up in a log instead of silently reading as
    /// `NotReady`.
    Other(u8),
}

impl ReadyState {
    /// Decode the wire byte.
    pub fn from_code(code: u8) -> Self {
        match code {
            0 => ReadyState::NotReady,
            1 => ReadyState::Ready,
            3 => ReadyState::PlayAgainNewTeams,
            4 => ReadyState::PlayAgainSameTeams,
            other => ReadyState::Other(other),
        }
    }

    pub fn code(self) -> u8 {
        match self {
            ReadyState::NotReady => 0,
            ReadyState::Ready => 1,
            ReadyState::PlayAgainNewTeams => 3,
            ReadyState::PlayAgainSameTeams => 4,
            ReadyState::Other(c) => c,
        }
    }

    /// Whether this counts towards the room's ready tally.
    pub fn is_ready(self) -> bool {
        matches!(self, ReadyState::Ready)
    }
}

/// One slot of a side assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideAssignment {
    pub profile: ProfileId,
    pub side: Side,
    /// The slot's player leads its side. A title that names leaders sends one
    /// per side (PES6: byte 7 of the slot, READ from the client, which marks
    /// the lowest-numbered eligible participant of each side). A title or a
    /// request that names none leaves every slot `false`, and the World falls
    /// back to the first two slots.
    pub leader: bool,
}

/// What one command produced.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub effects: Vec<Effect>,
    pub events: Vec<Event>,
}

impl Command {
    /// Whether this command can change who is in which group, so the World
    /// brings its connected profiles' groups up to date after it.
    pub fn changes_groups(&self) -> bool {
        matches!(
            self,
            Command::CreateGroup { .. }
                | Command::ApplyToGroup { .. }
                | Command::CancelGroupApplication { .. }
                | Command::DecideOnApplicant { .. }
                | Command::RespondToGroupInvite { .. }
                | Command::KickFromGroup { .. }
                | Command::RespondToLeadership { .. }
                | Command::LeaveGroup { .. }
                | Command::DisbandGroup { .. }
                | Command::ToggleInvitePermission { .. }
                | Command::SetGroupSettings { .. }
                | Command::ApplyToGroupLedBy { .. }
                | Command::AnswerGroupOffer { .. }
                | Command::AnswerGroupRequests { .. }
                | Command::LeaveGroupLedBy { .. }
                | Command::JoinGroup { .. }
                | Command::FoundGroup { .. }
                | Command::PanelGroup { .. }
        )
    }
}

impl Outcome {
    pub fn send(conn: ConnId, message: Message) -> Self {
        Self {
            effects: vec![Effect::Send { conn, message }],
            events: Vec::new(),
        }
    }

    pub fn reject(conn: ConnId, operation: Operation, reason: Reject) -> Self {
        Self::send(conn, Message::Rejected { operation, reason })
    }

    pub fn with_send(mut self, conn: ConnId, message: Message) -> Self {
        self.effects.push(Effect::Send { conn, message });
        self
    }

    pub fn with_broadcast(mut self, conns: Vec<ConnId>, message: Message) -> Self {
        // An empty broadcast is a no-op; dropping it here keeps effect lists free of
        // sends that would fan out to nobody.
        if !conns.is_empty() {
            self.effects.push(Effect::Broadcast { conns, message });
        }
        self
    }

    pub fn with_event(mut self, event: Event) -> Self {
        self.events.push(event);
        self
    }

    pub fn with_disconnect(mut self, conn: ConnId) -> Self {
        self.effects.push(Effect::Disconnect { conn });
        self
    }

    /// This outcome followed by another's effects and events.
    pub fn merged(mut self, other: Outcome) -> Self {
        self.effects.extend(other.effects);
        self.events.extend(other.events);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.effects.is_empty() && self.events.is_empty()
    }
}

/// An invitation into a room, waiting for its invitee. See
/// [`Command::InviteToRoom`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomInvitation {
    pub from: ProfileId,
    pub name: String,
    pub lobby: LobbyId,
    pub room: RoomId,
    /// Unix seconds.
    pub at: i64,
}

/// One player paired into a quick match. See [`Message::QuickMatchPaired`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickMatchMember {
    pub profile: Profile,
    pub addresses: PeerAddresses,
    /// The member searched with local guest players beside them (PES 2013's
    /// `has_guestplayer`, which makes a ranked search a 2 vs 2). Searches pair
    /// only within one [`QuickMatchCriteria::mode`], so in a pairing either
    /// every member has guests or none does.
    ///
    /// [`QuickMatchCriteria::mode`]: crate::model::QuickMatchCriteria::mode
    pub guests: bool,
}

/// Which quick match set-up record [`Command::RelayQuickMatch`] carries.
/// READ from the PES6 client (dump): `0x60a0` (sender `0xb6f1a0`) writes two
/// entries of a u32 profile id and four u8, and `0x60a2`'s parser
/// (`0xb6f2c0`) reads a u8 and then the same two entries, which it applies
/// to the participant whose id matches (`+0x7c8`..); `0x60b0` (`0xb6f490`)
/// writes sixteen u8 and `0x60b2`'s parser (`0xb6f640`) reads the same
/// sixteen, in the sender's order, into `+0x878`..`+0x887`. So each is the
/// request relayed, the sides with one byte in front as the room's sides
/// relay (`0x436b`) carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickMatchRelay {
    Sides,
    Options,
}

/// What a quick match client reports about its match, in the order a real
/// match sends them. Each has a room-match counterpart with the same body
/// (read from the client: the sender for the quick match packet and the sender
/// for the room packet are two arms of one function, `0xa61980` for the ready
/// byte, for example), which is why they reach the same match state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickMatchReport {
    /// The reporter chose a team (PES6 `0x6060`, as `0x4373`).
    TeamSelected { team: u16 },
    /// Both teams from one report, home first (PES 2009's `0x6060`).
    TeamsSelected { home: u16, away: u16 },
    /// The reporter's ready state (`0x6070`, as `0x436f`): 1 is ready.
    Ready { state: u8 },
    /// The match changed state (`0x6080`, as `0x4377`). `playing` is whether
    /// the state is one of the periods of play; the title decides that.
    State { playing: bool, state: u8 },
    /// A goal (`0x6090`, as `0x4375`), the side byte zero for home.
    Goal { side: Side },
    /// A scored penalty-shoot-out kick (PES 2008's two-byte `0x6090`, class
    /// byte 5: OBSERVED, two clients). The side it counts for. Kept in the
    /// penalties period, apart from the goals of play.
    ShootoutGoal { side: Side },
    /// A goal with who scored it (PES 2009's `0x6090`, laid out as its
    /// `0x4375`): the side it counts for, the player controlling the
    /// footballer who scored (zero for none) and whether that footballer
    /// plays for the other side. See [`Command::ReportGoalBy`].
    GoalBy {
        side: Side,
        player: ProfileId,
        own_goal: bool,
    },
    /// The reporter lost its link to the other player (`0x60c0`, as the
    /// `0x437b` lag-out).
    LinkLost,
    /// The reporter left the match setup because the server told it the other
    /// player had (`0x60c2`). READ: the client sends it from `0xa64fe0`, which
    /// the handler of a server `0x60c0` calls on the pre-match screens, and
    /// goes back to its menu at once; the reply `0x60c3` has no case in the
    /// client's router, so the acknowledgement is for the log only.
    SetupLeft,
    /// The reporter left the quick match (`0x60f0`, as the room's `0x432a`
    /// exit). READ: `0xa616e0` sends it, and the reply `0x60f1` has no case in
    /// the client's router either.
    Exit,
}

/// The other player of a quick match, as the asking player is told of them
/// (PES5/PES6 `0x6031`: the client is given its opponent's record, not a
/// room to join).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickMatchOpponent {
    pub member: QuickMatchMember,
    /// The asking player's own addresses; the client is also told the port
    /// it is to use itself.
    pub own: PeerAddresses,
    /// Whether the asking player holds the first seat, the room's owner.
    pub first: bool,
}

/// How a team-rank search stands, told to the room or rooms it concerns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamMatchUpdate {
    /// The room is searching. Answers [`Command::StartTeamMatch`].
    Searching { room: RoomId },
    /// The room is no longer searching. Answers [`Command::CancelTeamMatch`].
    Cancelled,
    /// A [`Command::StartTeamMatch`] was refused. Carried here rather than
    /// as [`Message::Rejected`] because only the key-value era searches this
    /// way, and an operation of its own would have to be named by every
    /// dialect's refusal table.
    Refused(Reject),
    /// Two rooms were paired and are now one: `room`, holding both teams.
    /// Sent to every member of both.
    Found {
        room: RoomId,
        users: Vec<TeamMatchUser>,
    },
}

/// One player of a paired team-rank match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamMatchUser {
    pub profile: Profile,
    pub addresses: PeerAddresses,
    /// Home is the team that searched first.
    pub side: Side,
    /// Hosts the match: the home team's leader.
    pub owner: bool,
    /// Leads a team: the owner of the room it searched from.
    pub leader: bool,
}

/// One report about a key-value-era match. See [`Command::ReportMatch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchReport {
    /// Who leads each side.
    Sides {
        home: Option<ProfileId>,
        away: Option<ProfileId>,
        /// The other players the report seats, each on its side, when the
        /// title's report lists every player (a key-value `envlist`). Empty
        /// where it names only the leaders; the room's session or co-op
        /// match then decides who else counts.
        extras: Vec<(ProfileId, Side)>,
    },
    /// The period now being played.
    Period(crate::model::Period),
    /// A goal counted for this side.
    Goal { side: crate::model::Side },
    /// A goal for this side, reported with the match clock it was scored at.
    /// One side and clock is one goal, however many players report it: both
    /// clients of a PES 2017 match send `CMD_ADD_SCORE` for each goal, with
    /// the same `gtimer` (observed, 2026-09-30).
    GoalAt {
        side: crate::model::Side,
        clock: u32,
    },
    /// The match is over.
    Ended { reason: MatchEndReason },
    /// The reporting player gave the match up.
    GaveUp,
    /// The game's team ids for each side. `None` for a side the report did
    /// not name.
    Teams {
        home: Option<u16>,
        away: Option<u16>,
    },
    /// The reporting player's post-match screens closed: its part in this
    /// match is over, and a rematch needs it to enter again.
    LeftGame,
}

/// Why a key-value-era match ended, as the result tells both players.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MatchEndReason {
    /// Played to the end; the score decides.
    Normal,
    /// One player gave up; the other wins.
    GaveUp,
    /// The opponent disconnected; the one who reported it wins.
    Forfeited,
    /// One side had too few fit players; the other side wins.
    Injury { winner: crate::model::Side },
    /// Abandoned for deliberate own goals; nobody wins.
    OwnGoal,
    /// Abandoned for any other reason; nobody wins.
    Abnormal,
}
