//! Packet identifiers for the fixed-binary era.
//!
//! These live in the title crate rather than in `pes-proto`, and that placement
//! is the point. A packet id is not a fact about the family's wire format; it is
//! a fact about one generation's dispatch table, and the generations disagree:
//! seven ids mean different things in PES5 and PES6, and the PES 2010 generation
//! has no numeric command ids at all because its commands are named strings
//! inside an encrypted payload. See `pes_proto::title::Era`.
//!
//! Keeping this table in the shared crate meant the era-neutral runtime could
//! reach for `ids::name(id)` and get a PES6 answer for any title. It now asks the
//! title profile instead.
//!
//! Names follow the recorded session's handler names where those convey intent,
//! and stay numeric where the semantics are still unknown. Anything named
//! `UNKNOWN_*` is a packet the recorded session shows without a documented
//! meaning; those are exactly the ones the recorded corpus has to pin down.

/// Heartbeat. Echoed back with the connection's current counter, on every service.
pub const HEARTBEAT: u16 = 0x0005;
/// Client-initiated disconnect.
pub const DISCONNECT: u16 = 0x0003;

// News / server-list service (port 10881).
pub const NEWS_GET: u16 = 0x2008;
pub const SERVER_LIST_GET: u16 = 0x2005;
pub const TIME_GET: u16 = 0x2006;
pub const WEB_SERVER_LIST_GET: u16 = 0x2200;

// Login service.
pub const LOGIN_HELLO: u16 = 0x3001;
/// Credential presentation. Payload is Blowfish-ECB encrypted; see [`crate::crypt`].
pub const LOGIN_AUTH: u16 = 0x3003;
pub const LOGIN_AUTH_REPLY: u16 = 0x3004;
pub const PROFILES_GET: u16 = 0x3010;
pub const PROFILE_CREATE: u16 = 0x3020;
pub const PROFILE_DELETE: u16 = 0x3030;
pub const PROFILE_SELECT: u16 = 0x3040;
pub const MATCH_RESULTS_GET: u16 = 0x3070;
pub const SETTINGS_ASK: u16 = 0x308a;

// Network menu / main service.
pub const LOBBY_LIST_GET: u16 = 0x4200;
pub const LOBBY_SELECT: u16 = 0x4202;
pub const LOBBY_USER_LIST_GET: u16 = 0x4210;
/// One profile's full detail, by profile id.
pub const PROFILE_GET: u16 = 0x4102;
/// Set the free text shown on a profile.
///
/// PES6 only. PES5 uses this id for the favourite team, which is one of the
/// seven ids the two generations disagree on.
pub const PROFILE_COMMENT_SET: u16 = 0x4110;
/// Select a profile on the lobby service. One byte, the profile's slot.
///
/// The login service selects a profile too, on `0x3040`. The client does it
/// again here after joining the lobby service, because that is a second
/// connection with its own session and nothing carries over between them.
pub const PROFILE_SELECT_LOBBY: u16 = 0x4100;
pub const PROFILE_SELECT_LOBBY_REPLY: u16 = 0x4101;
/// Carries the selected profile's statistics.
pub const PROFILE_SELECT_LOBBY_INFO: u16 = 0x4103;
/// Pick a favourite player. Four bytes, an identifier into the game's own
/// player database that the server stores and never resolves.
pub const FAVOURITE_PLAYER_SET: u16 = 0x4114;
pub const FAVOURITE_PLAYER_SET_REPLY: u16 = 0x4116;
/// Upload one of the client's two settings blobs.
///
/// Which slot is chosen by byte 2 of the payload: the recorded session compares it
/// against 3 and puts the packet in the first slot when it matches. That is the
/// whole of what anyone knows about the blob's structure.
pub const SETTINGS_UPLOAD: u16 = 0x3088;
/// Commit the uploaded settings.
pub const SETTINGS_STORE: u16 = 0x3089;
/// The network menu's request for its status and friends list.
pub const MENU_FRIENDS: u16 = 0x3080;
/// The client's connection to a match lagged out.
pub const LAG_OUT: u16 = 0x437b;
/// Ask for the stored settings.
pub const SETTINGS_GET: u16 = 0x308a;
/// Carries either the stored settings' profile id or a "none stored" word.
pub const SETTINGS_REPLY: u16 = 0x3087;
/// A player record for someone arriving in the lobby, the arriving player
/// included.
pub const LOBBY_USER_ARRIVED: u16 = 0x4220;
pub const LOBBY_USER_LEFT: u16 = 0x4221;
/// A player record for someone who entered or left a room, carrying the room.
pub const LOBBY_USER_MOVED: u16 = 0x4222;
pub const ROOM_LIST_GET: u16 = 0x4300;
/// A room has gone. The room id alone.
pub const ROOM_CLOSED: u16 = 0x4305;
pub const ROOM_CREATE: u16 = 0x4310;
pub const ROOM_CREATE_REPLY: u16 = 0x4311;
pub const ROOM_JOIN: u16 = 0x4320;
pub const ROOM_JOIN_REPLY: u16 = 0x4321;
pub const ROOM_EXIT: u16 = 0x432a;
pub const ROOM_EXIT_REPLY: u16 = 0x432b;

/// Peer address record pushed to occupants when someone joins.
///
/// Carries ip1/port1 and ip2/port2. This and [`PEER_ADDR_RECORD`] are the packets
/// that make peer-to-peer gameplay work; see `docs/architecture-review.md`
/// section 1.
pub const PEER_ADDR_NOTIFY: u16 = 0x4330;
/// Client requests the addresses of everyone in a room.
pub const PEER_ADDR_REQUEST: u16 = 0x4345;
/// Start marker for a run of [`PEER_ADDR_RECORD`] packets.
pub const PEER_ADDR_BEGIN: u16 = 0x4346;
/// One peer's address record.
pub const PEER_ADDR_RECORD: u16 = 0x4347;
/// End marker for a run of [`PEER_ADDR_RECORD`] packets.
pub const PEER_ADDR_END: u16 = 0x4348;

pub const ROOM_SET_OWNER: u16 = 0x4349;
/// The room's owner, a profile id, to everyone in it.
pub const ROOM_OWNER_NOTIFY: u16 = 0x434c;
pub const ROOM_SETTINGS_RELAY: u16 = 0x4350;
/// Connection details for the players in a match, forwarded to spectators.
pub const SPECTATOR_INFO_RELAY: u16 = 0x4351;
pub const ROOM_SET_NAME: u16 = 0x434d;
/// The room moved to another phase. One byte, the new phase.
pub const ROOM_PHASE: u16 = 0x4344;
pub const MATCH_START: u16 = 0x4360;
pub const ROOM_PARTICIPATE_TOGGLE: u16 = 0x4363;
/// Who in the room is taking part, to the whole room.
pub const PARTICIPATION_STATUS: u16 = 0x4365;
pub const ROOM_SPECTATOR_TOGGLE: u16 = 0x4366;
/// The answer to [`ROOM_SPECTATOR_TOGGLE`]. Four zero bytes.
pub const ROOM_SPECTATOR_TOGGLE_REPLY: u16 = 0x4367;
pub const PLAYER_SETTINGS_SET: u16 = 0x4369;
/// The sender's answer to [`PLAYER_SETTINGS_SET`], before the room hears the
/// sides on [`PLAYER_SETTINGS_RELAY`].
pub const PLAYER_SETTINGS_SET_REPLY: u16 = 0x436a;
pub const PLAYER_SETTINGS_RELAY: u16 = 0x436b;
pub const GAME_SETTINGS_SET: u16 = 0x436c;
/// The sender's answer to [`GAME_SETTINGS_SET`], before the room hears the
/// settings on [`GAME_SETTINGS_RELAY`].
pub const GAME_SETTINGS_SET_REPLY: u16 = 0x436d;
pub const GAME_SETTINGS_RELAY: u16 = 0x436e;
pub const READY_TOGGLE: u16 = 0x436f;
/// The requester's own answer to a ready toggle. Four zero bytes.
///
/// The broadcast on `0x4371` tells the room; this tells the player who asked.
/// The recorded session sends both, which is why this is not the same packet.
pub const READY_TOGGLE_REPLY: u16 = 0x4370;
/// The requester's own answer to a participation toggle.
///
/// Six bytes: the four-byte status, what was asked for, and the requester's
/// participant slot or `ff`. The broadcast on `0x4365` tells the room.
pub const PARTICIPATE_TOGGLE_REPLY: u16 = 0x4364;
pub const TEAM_SELECTED: u16 = 0x4373;
/// Answers the picker, and only the picker. The room learns from the room-state
/// push the World sends alongside it.
pub const TEAM_SELECTED_REPLY: u16 = 0x4374;
pub const GOAL_SCORED: u16 = 0x4375;
/// Acknowledges a goal. Four zeros, captured twice in
/// `corpus/captured-fb-match.jsonl`.
pub const GOAL_SCORED_REPLY: u16 = 0x4376;
pub const MATCH_STATE_UPDATE: u16 = 0x4377;
/// A captain takes another player out of the match.
///
/// Names its target by profile id rather than the sender, and starts a cooldown
/// on that player: re-participating too soon draws its own refusal.
pub const MATCH_CANCEL_PARTICIPATION: u16 = 0x4380;
pub const MATCH_MENU_RETURN: u16 = 0x4383;
/// The points table that answers [`MATCH_MENU_RETURN`].
pub const MATCH_POINTS: u16 = 0x4384;
pub const MATCH_CLOCK_UPDATE: u16 = 0x4385;
pub const CHAT: u16 = 0x4400;
/// Chat delivered to clients.
pub const CHAT_REPLY: u16 = 0x4402;
pub const PING: u16 = 0x4b00;

// --- Friends and blocking ---------------------------------------------------
//
// Reply ids are inferred. The recorded session gives these its default answer
// at request + 1, which establishes nothing beyond that it answers at all. The
// one place that matters is `FRIEND_REMOVE`, inferred at + 2.

/// Offer friendship. Four bytes: the target's profile id.
pub const FRIEND_ADD: u16 = 0x4504;
pub const FRIEND_ADD_REPLY: u16 = 0x4505;
/// The offer was accepted. Sent unsolicited to whoever made it.
pub const FRIEND_ADD_ACCEPTED: u16 = 0x4506;
/// Somebody is offering friendship. Sent unsolicited, carrying their profile id.
pub const FRIEND_OFFER: u16 = 0x4507;
/// Answer an offer. One byte: 1 accepts, 0 declines.
pub const FRIEND_RESPOND: u16 = 0x4508;
pub const FRIEND_RESPOND_REPLY: u16 = 0x4509;
/// The offer will not be honoured. Sent unsolicited to whoever made it.
pub const FRIEND_OFFER_FAILED: u16 = 0x450a;
/// Withdraw an offer.
pub const FRIEND_CANCEL: u16 = 0x450b;
pub const FRIEND_CANCEL_REPLY: u16 = 0x450c;
/// Remove a friend. Four bytes: their profile id.
pub const FRIEND_REMOVE: u16 = 0x4510;
/// Answered at request + 2, not + 1, for success and failure (inferred).
pub const FRIEND_REMOVE_REPLY: u16 = 0x4512;
/// Block chat from a player. Four bytes: their profile id.
pub const PLAYER_BLOCK: u16 = 0x4520;
pub const PLAYER_BLOCK_REPLY: u16 = 0x4521;
/// Stop blocking a player.
pub const PLAYER_UNBLOCK: u16 = 0x4522;
pub const PLAYER_UNBLOCK_REPLY: u16 = 0x4523;
/// Ask for the friends and blocked list.
pub const FRIEND_LIST_GET: u16 = 0x4580;
pub const FRIEND_LIST_BEGIN: u16 = 0x4581;
pub const FRIEND_LIST_ENTRY: u16 = 0x4582;
pub const FRIEND_LIST_END: u16 = 0x4583;
/// Ask for stored messages.
pub const INBOX_GET: u16 = 0x4780;
/// Inbox list markers once sent to both dialects. Neither client routes them; it reads [`MAIL_LIST_BEGIN`] and its siblings.
pub const INBOX_BEGIN: u16 = 0x4781;
pub const INBOX_ENTRY: u16 = 0x4782;
pub const INBOX_END: u16 = 0x4783;
/// Send a mail. PES6; see `crate::mail`.
pub const MAIL_SEND: u16 = 0x4700;
pub const MAIL_SEND_REPLY: u16 = 0x4702;
/// PES6's inbox list: a status, one record per mail, a bodyless end.
pub const MAIL_LIST_BEGIN: u16 = 0x4782;
pub const MAIL_LIST_RECORD: u16 = 0x4784;
pub const MAIL_LIST_END: u16 = 0x4786;
/// A mail opened: u32 mail id, u8 1. Answered with one u32 status. See
/// `crate::mail`.
pub const MAIL_READ: u16 = 0x4790;
pub const MAIL_READ_REPLY: u16 = 0x4791;
/// A mail deleted: u32 mail id, u8 folder, u32 other party. Answered with one
/// u32 status. See `crate::mail`.
pub const MAIL_DELETE: u16 = 0x47a0;
pub const MAIL_DELETE_REPLY: u16 = 0x47a1;

// --- Groups, called clubs in game -------------------------------------------
//
// Inferred. The recorded session gives every one its default answer at
// request + 1, which agrees on all twenty-two. See
// `corpus/seam/captured-fb-groups.json`.

/// Search groups by name. A match-type byte then a name, like `PLAYER_SEARCH`.
pub const GROUP_SEARCH: u16 = 0x5020;
pub const GROUP_SEARCH_BEGIN: u16 = 0x5021;
pub const GROUP_SEARCH_ENTRY: u16 = 0x5022;
pub const GROUP_SEARCH_END: u16 = 0x5023;
/// One group in full. Four bytes: the group id.
pub const GROUP_INFO_GET: u16 = 0x5024;
pub const GROUP_INFO: u16 = 0x5025;
/// Ask to join a group. Four bytes: the group id.
pub const GROUP_APPLY: u16 = 0x5030;
pub const GROUP_APPLY_REPLY: u16 = 0x5031;
/// Withdraw an application.
pub const GROUP_APPLY_CANCEL: u16 = 0x5032;
pub const GROUP_APPLY_CANCEL_REPLY: u16 = 0x5033;
/// A leader's answer to an applicant. Four bytes then a decision byte.
pub const GROUP_APPLICANT_DECIDE: u16 = 0x5036;
pub const GROUP_APPLICANT_DECIDE_REPLY: u16 = 0x5037;
/// Who is waiting on the leader.
pub const GROUP_APPLICANTS_GET: u16 = 0x503a;
pub const GROUP_APPLICANTS_BEGIN: u16 = 0x503b;
pub const GROUP_APPLICANTS_ENTRY: u16 = 0x503c;
pub const GROUP_APPLICANTS_END: u16 = 0x503d;
/// Offer somebody a place. Four bytes: their profile id.
pub const GROUP_INVITE: u16 = 0x5040;
pub const GROUP_INVITE_REPLY: u16 = 0x5041;
/// Somebody is offering a place. Unsolicited, carrying the inviter's profile id.
pub const GROUP_INVITE_OFFER: u16 = 0x5042;
/// Answer an offer. One byte: 1 accepts.
pub const GROUP_INVITE_RESPOND: u16 = 0x5043;
pub const GROUP_INVITE_RESPOND_REPLY: u16 = 0x5044;
/// The offer was withdrawn. Unsolicited, to whoever was offered.
pub const GROUP_INVITE_WITHDRAWN: u16 = 0x5045;
/// The offer this connection made was answered. Unsolicited.
pub const GROUP_INVITE_RESOLVED: u16 = 0x5046;
/// Withdraw an offer.
pub const GROUP_INVITE_CANCEL: u16 = 0x5047;
pub const GROUP_INVITE_CANCEL_REPLY: u16 = 0x5048;
/// Remove a member. Four bytes then a reason string.
pub const GROUP_KICK: u16 = 0x5050;
pub const GROUP_KICK_REPLY: u16 = 0x5051;
/// The group's members.
pub const GROUP_MEMBERS_GET: u16 = 0x5060;
pub const GROUP_MEMBERS_BEGIN: u16 = 0x5061;
pub const GROUP_MEMBERS_ENTRY: u16 = 0x5062;
pub const GROUP_MEMBERS_END: u16 = 0x5063;
/// The group's recent matches. Four bytes: the group id.
pub const GROUP_MATCHES_GET: u16 = 0x5070;
pub const GROUP_MATCHES_BEGIN: u16 = 0x5071;
pub const GROUP_MATCHES_ENTRY: u16 = 0x5072;
pub const GROUP_MATCHES_END: u16 = 0x5073;
/// Post to a group's board. Four bytes then a message.
pub const GROUP_MESSAGE: u16 = 0x5084;
pub const GROUP_MESSAGE_REPLY: u16 = 0x5085;
/// A request on a post of the group's board, by a 16-bit key. Read from the
/// client's sender (`0xb74d8f`): the body is that one big-endian u16. The reply
/// is a u32 status.
pub const GROUP_POST_BY_KEY: u16 = 0x5087;
pub const GROUP_POST_BY_KEY_REPLY: u16 = 0x5088;
/// The same by a 32-bit id (`0xb74e5f`); the client confirms it with the
/// author's name on screen.
pub const GROUP_POST_BY_ID: u16 = 0x5089;
pub const GROUP_POST_BY_ID_REPLY: u16 = 0x508a;
/// Lift a ban: the body is the u32 id of a row of the ban list (`0xb74f2f`).
pub const GROUP_UNBAN: u16 = 0x508b;
pub const GROUP_UNBAN_REPLY: u16 = 0x508c;
/// The group's ban list.
pub const GROUP_BANS_GET: u16 = 0x508e;
pub const GROUP_BANS_BEGIN: u16 = 0x508f;
pub const GROUP_BANS_ENTRY: u16 = 0x5090;
pub const GROUP_BANS_END: u16 = 0x5091;
/// Offer leadership to a member. Four bytes: their profile id.
pub const GROUP_LEADER_OFFER: u16 = 0x50a0;
pub const GROUP_LEADER_OFFER_REPLY: u16 = 0x50a1;
/// Somebody is offering leadership. Unsolicited, carrying their profile id.
pub const GROUP_LEADER_OFFERED: u16 = 0x50a2;
/// Withdraw the offer of leadership just made. Empty body (`0xb7498f`); the
/// reply `0x50a8` is a u32 status. Named by analogy with `0x5047` (inferred).
pub const GROUP_LEADER_CANCEL: u16 = 0x50a7;
pub const GROUP_LEADER_CANCEL_REPLY: u16 = 0x50a8;
/// Answer an offer of leadership. One byte.
pub const GROUP_LEADER_RESPOND: u16 = 0x50a3;
/// Answered with a **five-byte** body, the only one in this protocol that is not
/// four (inferred).
pub const GROUP_LEADER_RESPOND_REPLY: u16 = 0x50a4;
/// A third leadership packet, sent only for a request byte of 2 (inferred).
pub const GROUP_LEADER_OTHER: u16 = 0x50a5;
/// The offer this connection made was answered. One byte: 0 accepted, 2 declined.
pub const GROUP_LEADER_RESOLVED: u16 = 0x50a6;
/// Leave the group. A reason string.
pub const GROUP_LEAVE: u16 = 0x50b0;
pub const GROUP_LEAVE_REPLY: u16 = 0x50b1;
/// Disband the group.
pub const GROUP_DISBAND: u16 = 0x50c0;
pub const GROUP_DISBAND_REPLY: u16 = 0x50c1;
/// Swap a member between "can invite" and "cannot". Four bytes: their profile id.
pub const GROUP_PERMISSION_TOGGLE: u16 = 0x50d0;
pub const GROUP_PERMISSION_TOGGLE_REPLY: u16 = 0x50d1;
/// Set whether the group is recruiting. A flag byte then a comment.
pub const GROUP_RECRUITING_SET: u16 = 0x50e0;
pub const GROUP_RECRUITING_SET_REPLY: u16 = 0x50e1;
/// Create a group. A name.
pub const GROUP_CREATE: u16 = 0x50f0;
pub const GROUP_CREATE_REPLY: u16 = 0x50f1;
/// Set the group's comment.
pub const GROUP_COMMENT_SET: u16 = 0x50f2;
pub const GROUP_COMMENT_SET_REPLY: u16 = 0x50f3;

/// Find a player by name. Answered with a bounded list.
pub const PLAYER_SEARCH: u16 = 0x4600;
/// Quick match, the PES5-era request.
pub const QUICK_MATCH_LEGACY: u16 = 0x4a00;
/// Cancel a [`QUICK_MATCH_LEGACY`] search. Empty (READ, sender `0x83d1a0`).
pub const QUICK_MATCH_LEGACY_CANCEL: u16 = 0x4a02;
/// Ask for the opponent a search found. Empty (READ, sender `0x83d290`).
pub const QUICK_MATCH_LEGACY_OPPONENT_GET: u16 = 0x4a10;
/// The search ended: one u32, `0` as the answer to a cancel (READ, parser
/// `0x83d1f0`).
pub const QUICK_MATCH_LEGACY_ENDED: u16 = 0x4a03;
/// An opponent was found when the u32 is `0` (READ, parser `0x83d240`).
pub const QUICK_MATCH_LEGACY_FOUND: u16 = 0x4a04;
/// The opponent's record (READ, parser `0x83d2e0`).
pub const QUICK_MATCH_LEGACY_OPPONENT: u16 = 0x4a11;
/// Quick match search. Three bytes of criteria.
pub const QUICK_GAME_SEARCH: u16 = 0x6020;
/// Acknowledgement of a quick match search.
pub const QUICK_GAME_SEARCH_REPLY: u16 = 0x6021;
/// Somebody else joined the search. Unsolicited.
pub const QUICK_GAME_FOUND: u16 = 0x6022;
/// Give up on a quick match search.
pub const QUICK_GAME_CANCEL: u16 = 0x6023;
pub const QUICK_GAME_CANCEL_REPLY: u16 = 0x6024;
/// Ask which room the search found.
pub const QUICK_GAME_RESULT_GET: u16 = 0x6030;
pub const QUICK_GAME_RESULT: u16 = 0x6031;
/// A quick match client sends the match settings it wants (`0x4350`'s
/// counterpart). Answered with four zero bytes on `0x6041`.
pub const QUICK_MATCH_SETTINGS: u16 = 0x6040;
/// The reporter chose a team (`0x4373`'s counterpart). Two bytes of team, two
/// of `ffff`. Answered on `0x6061`.
pub const QUICK_MATCH_TEAM: u16 = 0x6060;
/// The reporter's ready byte (`0x436f`'s counterpart). Answered on `0x6071`.
pub const QUICK_MATCH_READY: u16 = 0x6070;
/// A player's ready byte to the other player (`0x4371`'s counterpart): u32
/// profile id, u8 (READ, parser `0xb6f8e0`).
pub const QUICK_MATCH_READY_NOTICE: u16 = 0x6072;
/// The sides, two entries of a u32 profile id and four u8 (READ, sender
/// `0xb6f1a0`). Answered on `0x60a1`; relayed on [`QUICK_MATCH_SIDES_RELAY`].
pub const QUICK_MATCH_SIDES: u16 = 0x60a0;
/// [`QUICK_MATCH_SIDES`] behind one byte (READ, parser `0xb6f2c0`).
pub const QUICK_MATCH_SIDES_RELAY: u16 = 0x60a2;
/// Sixteen option bytes (READ, sender `0xb6f490`). Answered on `0x60b1`;
/// relayed on [`QUICK_MATCH_OPTIONS_RELAY`].
pub const QUICK_MATCH_OPTIONS: u16 = 0x60b0;
/// [`QUICK_MATCH_OPTIONS`] unchanged (READ, parser `0xb6f640`).
pub const QUICK_MATCH_OPTIONS_RELAY: u16 = 0x60b2;
/// The match changed state (`0x4377`'s counterpart). Answered on `0x6081`.
pub const QUICK_MATCH_STATE: u16 = 0x6080;
/// A goal (`0x4375`'s counterpart). Answered on `0x6091`.
pub const QUICK_MATCH_GOAL: u16 = 0x6090;
/// The reporter lost its link to the other player (`0x437b`'s counterpart).
/// Answered on `0x60c1`.
pub const QUICK_MATCH_LINK_LOST: u16 = 0x60c0;
/// A room match's setup lost a participant (READ: the client routes it to the
/// handler a quick match's server `0x60c0` reaches, `0xa5883d`). No body.
pub const ROOM_SETUP_ABANDONED: u16 = 0x437e;
/// The reporter left the match setup because the server's `0x60c0` said the
/// other player had (READ: sent by `0xa64fe0`). Answered on `0x60c3`, which the
/// client's router has no case for.
pub const QUICK_MATCH_SETUP_LEFT: u16 = 0x60c2;
/// Back at the menu, asking what the match did (`0x4383`'s counterpart).
pub const QUICK_MATCH_END: u16 = 0x60d0;
/// Leaving the quick match, as `0x432a` leaves a room (READ: sent by
/// `0xa616e0`). Answered on `0x60f1`, which the client's router has no case
/// for.
pub const QUICK_MATCH_EXIT: u16 = 0x60f0;
/// The points table that answers [`QUICK_MATCH_END`], laid out as `0x4384`.
pub const QUICK_MATCH_POINTS: u16 = 0x60d1;

/// Best-effort name for a packet id, for logs and corpus dumps.
pub fn name(id: u16) -> &'static str {
    match id {
        HEARTBEAT => "HEARTBEAT",
        DISCONNECT => "DISCONNECT",
        NEWS_GET => "NEWS_GET",
        SERVER_LIST_GET => "SERVER_LIST_GET",
        TIME_GET => "TIME_GET",
        WEB_SERVER_LIST_GET => "WEB_SERVER_LIST_GET",
        LOGIN_HELLO => "LOGIN_HELLO",
        LOGIN_AUTH => "LOGIN_AUTH",
        LOGIN_AUTH_REPLY => "LOGIN_AUTH_REPLY",
        PROFILES_GET => "PROFILES_GET",
        PROFILE_CREATE => "PROFILE_CREATE",
        PROFILE_DELETE => "PROFILE_DELETE",
        PROFILE_SELECT => "PROFILE_SELECT",
        MATCH_RESULTS_GET => "MATCH_RESULTS_GET",
        SETTINGS_ASK => "SETTINGS_ASK",
        LOBBY_LIST_GET => "LOBBY_LIST_GET",
        LOBBY_SELECT => "LOBBY_SELECT",
        LOBBY_USER_LIST_GET => "LOBBY_USER_LIST_GET",
        LOBBY_USER_ARRIVED => "LOBBY_USER_ARRIVED",
        LOBBY_USER_LEFT => "LOBBY_USER_LEFT",
        LOBBY_USER_MOVED => "LOBBY_USER_MOVED",
        ROOM_LIST_GET => "ROOM_LIST_GET",
        ROOM_CLOSED => "ROOM_CLOSED",
        ROOM_CREATE => "ROOM_CREATE",
        ROOM_JOIN => "ROOM_JOIN",
        ROOM_JOIN_REPLY => "ROOM_JOIN_REPLY",
        ROOM_EXIT => "ROOM_EXIT",
        ROOM_EXIT_REPLY => "ROOM_EXIT_REPLY",
        PEER_ADDR_NOTIFY => "PEER_ADDR_NOTIFY",
        PEER_ADDR_REQUEST => "PEER_ADDR_REQUEST",
        PEER_ADDR_BEGIN => "PEER_ADDR_BEGIN",
        PEER_ADDR_RECORD => "PEER_ADDR_RECORD",
        PEER_ADDR_END => "PEER_ADDR_END",
        ROOM_SET_OWNER => "ROOM_SET_OWNER",
        ROOM_SETTINGS_RELAY => "ROOM_SETTINGS_RELAY",
        ROOM_SET_NAME => "ROOM_SET_NAME",
        ROOM_PHASE => "ROOM_PHASE",
        MATCH_START => "MATCH_START",
        ROOM_PARTICIPATE_TOGGLE => "ROOM_PARTICIPATE_TOGGLE",
        PARTICIPATION_STATUS => "PARTICIPATION_STATUS",
        ROOM_SPECTATOR_TOGGLE => "ROOM_SPECTATOR_TOGGLE",
        ROOM_SPECTATOR_TOGGLE_REPLY => "ROOM_SPECTATOR_TOGGLE_REPLY",
        PLAYER_SETTINGS_SET => "PLAYER_SETTINGS_SET",
        PLAYER_SETTINGS_SET_REPLY => "PLAYER_SETTINGS_SET_REPLY",
        PLAYER_SETTINGS_RELAY => "PLAYER_SETTINGS_RELAY",
        GAME_SETTINGS_SET => "GAME_SETTINGS_SET",
        GAME_SETTINGS_SET_REPLY => "GAME_SETTINGS_SET_REPLY",
        GAME_SETTINGS_RELAY => "GAME_SETTINGS_RELAY",
        READY_TOGGLE => "READY_TOGGLE",
        TEAM_SELECTED => "TEAM_SELECTED",
        GOAL_SCORED => "GOAL_SCORED",
        MATCH_STATE_UPDATE => "MATCH_STATE_UPDATE",
        MATCH_MENU_RETURN => "MATCH_MENU_RETURN",
        MATCH_POINTS => "MATCH_POINTS",
        MATCH_CLOCK_UPDATE => "MATCH_CLOCK_UPDATE",
        CHAT => "CHAT",
        PING => "PING",
        FRIEND_ADD => "FRIEND_ADD",
        FRIEND_ADD_REPLY => "FRIEND_ADD_REPLY",
        FRIEND_ADD_ACCEPTED => "FRIEND_ADD_ACCEPTED",
        FRIEND_OFFER => "FRIEND_OFFER",
        FRIEND_RESPOND => "FRIEND_RESPOND",
        FRIEND_RESPOND_REPLY => "FRIEND_RESPOND_REPLY",
        FRIEND_OFFER_FAILED => "FRIEND_OFFER_FAILED",
        FRIEND_CANCEL => "FRIEND_CANCEL",
        FRIEND_CANCEL_REPLY => "FRIEND_CANCEL_REPLY",
        FRIEND_REMOVE => "FRIEND_REMOVE",
        FRIEND_REMOVE_REPLY => "FRIEND_REMOVE_REPLY",
        PLAYER_BLOCK => "PLAYER_BLOCK",
        PLAYER_BLOCK_REPLY => "PLAYER_BLOCK_REPLY",
        PLAYER_UNBLOCK => "PLAYER_UNBLOCK",
        PLAYER_UNBLOCK_REPLY => "PLAYER_UNBLOCK_REPLY",
        FRIEND_LIST_GET => "FRIEND_LIST_GET",
        INBOX_GET => "INBOX_GET",
        MAIL_SEND => "MAIL_SEND",
        MAIL_SEND_REPLY => "MAIL_SEND_REPLY",
        MAIL_LIST_RECORD => "MAIL_LIST_RECORD",
        MAIL_LIST_END => "MAIL_LIST_END",
        MAIL_READ => "MAIL_READ",
        MAIL_READ_REPLY => "MAIL_READ_REPLY",
        MAIL_DELETE => "MAIL_DELETE",
        MAIL_DELETE_REPLY => "MAIL_DELETE_REPLY",
        GROUP_SEARCH => "GROUP_SEARCH",
        GROUP_INFO_GET => "GROUP_INFO_GET",
        GROUP_APPLY => "GROUP_APPLY",
        GROUP_APPLY_CANCEL => "GROUP_APPLY_CANCEL",
        GROUP_APPLICANT_DECIDE => "GROUP_APPLICANT_DECIDE",
        GROUP_APPLICANTS_GET => "GROUP_APPLICANTS_GET",
        GROUP_INVITE => "GROUP_INVITE",
        GROUP_INVITE_RESPOND => "GROUP_INVITE_RESPOND",
        GROUP_INVITE_CANCEL => "GROUP_INVITE_CANCEL",
        GROUP_KICK => "GROUP_KICK",
        GROUP_MEMBERS_GET => "GROUP_MEMBERS_GET",
        GROUP_MATCHES_GET => "GROUP_MATCHES_GET",
        GROUP_MESSAGE => "GROUP_MESSAGE",
        GROUP_BANS_GET => "GROUP_BANS_GET",
        GROUP_LEADER_OFFER => "GROUP_LEADER_OFFER",
        GROUP_LEADER_RESPOND => "GROUP_LEADER_RESPOND",
        GROUP_LEAVE => "GROUP_LEAVE",
        GROUP_DISBAND => "GROUP_DISBAND",
        GROUP_PERMISSION_TOGGLE => "GROUP_PERMISSION_TOGGLE",
        GROUP_RECRUITING_SET => "GROUP_RECRUITING_SET",
        GROUP_CREATE => "GROUP_CREATE",
        GROUP_COMMENT_SET => "GROUP_COMMENT_SET",
        PLAYER_SEARCH => "PLAYER_SEARCH",
        QUICK_MATCH_LEGACY => "QUICK_MATCH_LEGACY",
        QUICK_MATCH_LEGACY_CANCEL => "QUICK_MATCH_LEGACY_CANCEL",
        QUICK_MATCH_LEGACY_OPPONENT_GET => "QUICK_MATCH_LEGACY_OPPONENT_GET",
        QUICK_GAME_SEARCH => "QUICK_GAME_SEARCH",
        QUICK_GAME_SEARCH_REPLY => "QUICK_GAME_SEARCH_REPLY",
        QUICK_GAME_FOUND => "QUICK_GAME_FOUND",
        QUICK_GAME_CANCEL => "QUICK_GAME_CANCEL",
        QUICK_GAME_CANCEL_REPLY => "QUICK_GAME_CANCEL_REPLY",
        QUICK_GAME_RESULT_GET => "QUICK_GAME_RESULT_GET",
        QUICK_GAME_RESULT => "QUICK_GAME_RESULT",
        QUICK_MATCH_SETTINGS => "QUICK_MATCH_SETTINGS",
        QUICK_MATCH_TEAM => "QUICK_MATCH_TEAM",
        QUICK_MATCH_READY => "QUICK_MATCH_READY",
        QUICK_MATCH_READY_NOTICE => "QUICK_MATCH_READY_NOTICE",
        QUICK_MATCH_SIDES => "QUICK_MATCH_SIDES",
        QUICK_MATCH_SIDES_RELAY => "QUICK_MATCH_SIDES_RELAY",
        QUICK_MATCH_OPTIONS => "QUICK_MATCH_OPTIONS",
        QUICK_MATCH_OPTIONS_RELAY => "QUICK_MATCH_OPTIONS_RELAY",
        QUICK_MATCH_STATE => "QUICK_MATCH_STATE",
        QUICK_MATCH_GOAL => "QUICK_MATCH_GOAL",
        QUICK_MATCH_LINK_LOST => "QUICK_MATCH_LINK_LOST",
        ROOM_SETUP_ABANDONED => "ROOM_SETUP_ABANDONED",
        QUICK_MATCH_SETUP_LEFT => "QUICK_MATCH_SETUP_LEFT",
        QUICK_MATCH_EXIT => "QUICK_MATCH_EXIT",
        QUICK_MATCH_END => "QUICK_MATCH_END",
        QUICK_MATCH_POINTS => "QUICK_MATCH_POINTS",
        _ => "UNKNOWN",
    }
}
