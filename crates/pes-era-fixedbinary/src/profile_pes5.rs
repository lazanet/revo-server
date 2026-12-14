//! The PES5 dialect's dispatch table.
//!
//! A separate table, not a flag on the PES6 one. Seven ids mean different things
//! in the two dialects, and a flag would have to be consulted at exactly those
//! seven arms and nowhere else: the shape of a bug waiting for the eighth.
//!
//! Everything under the table carries over unchanged. Same codec, same framing,
//! same obfuscation, same login payload, same World, same runtime. What this
//! file holds is the arms that differ and the challenge flow PES6 does not have.
//!
//! # What PES5 does not have
//!
//! Two-a-side and a rating, both of which `pes_proto::TitleSpec` already records.
//! So `AssignSides` and the four-slot player-settings packet have no PES5
//! equivalent, and the profile records are narrower.
//!
//! Nor groups (`0x50xx`) or PES6's quick match (`0x6020`): the client's own
//! message table (`corpus/pes5/reference/message-table.txt`, READ from
//! `pes5.exe`) sends neither. It does send the friend mutations
//! (`0x4504`-`0x4522`) and mail (`0x4700`, `0x4780`); their layouts and replies below are READ from the
//! client's senders and parsers (addresses are virtual addresses in
//! `pes5.exe`, which is not packed).
//!
//! # Layouts from one source
//!
//! The profile list `0x3012`, the lobby profile confirmation `0x4101`, the
//! profile detail `0x4103`, the challenge notice `0x4322` and the match
//! history `0x3072` are inferred (docs/pes5-pes6-reference-facts.md, section
//! 5). Of them only `0x4322` is in the captured PES5 session. The rest are the
//! first thing a PES5 client run has to settle.

use pes_proto::{Framing, Packet, Title};
use pes_runtime::{PacketBuf, Parsed, RequestKey, TitleProfile, UnhandledReply};
use pes_world::command::{Message, Operation};
use pes_world::model::Side;
use pes_world::{Command, ConnId};

use crate::login;
use crate::pes5;
use crate::{
    be_i32, ids, parse_chat_request, parse_create_profile, parse_lobby_select, parse_player_search,
    status_body, SETTINGS_FIRST_SLOT, STATUS_OK,
};

/// Ids whose meaning differs between the two dialects.
///
/// Listed here so the difference is a fact the code states rather than something
/// a reader has to notice by comparing two match statements. The
/// `the_dialects_disagree_on_exactly_these` test holds the two tables to it.
pub const COLLIDING_IDS: &[(u16, &str, &str)] = &[
    (0x4110, "set favourite team", "set comment"),
    (
        0x4300,
        "room list, four-byte player slots",
        "room list, full room records",
    ),
    (0x4310, "create room", "create room, different body"),
    (0x4320, "challenge a room's owner", "join a room"),
    (0x4360, "toggle ready", "start match"),
    (0x4366, "select team", "become spectator"),
    (
        0x4400,
        "chat, sixteen-byte names",
        "chat, forty-eight-byte names",
    ),
];

// --- Ids this dialect has that PES6 does not --------------------------------

/// Challenge a room's owner for a match. Room id, then a ping byte at offset 20.
pub const CHALLENGE: u16 = 0x4320;
/// Answer to a challenge, to whoever made it.
pub const CHALLENGE_REPLY: u16 = 0x4321;
/// A challenge has arrived. Unsolicited, to the room's owner.
pub const CHALLENGE_NOTICE: u16 = 0x4322;
/// The room owner's answer. One byte, 1 accepts.
pub const CHALLENGE_RESPOND: u16 = 0x4323;
/// A challenge was withdrawn. Unsolicited, to the room's owner.
pub const CHALLENGE_WITHDRAWN: u16 = 0x4324;
/// Withdraw a challenge.
pub const CHALLENGE_CANCEL: u16 = 0x4325;
pub const CHALLENGE_CANCEL_REPLY: u16 = 0x4326;
/// The owner's confirmation: challenger name and room name.
pub const CHALLENGE_SETTLED: u16 = 0x4330;

/// Set the match length. One byte, in units of five minutes.
pub const MATCH_TIME_SET: u16 = 0x4364;
pub const MATCH_TIME_SET_REPLY: u16 = 0x4365;
/// Pick a team. Two bytes.
pub const TEAM_SELECT: u16 = 0x4366;
pub const TEAM_SELECT_REPLY: u16 = 0x4367;
/// A goal. One byte: zero is the home side.
pub const GOAL_SCORED: u16 = 0x4368;
pub const GOAL_SCORED_REPLY: u16 = 0x4369;
/// The match changed state. One byte. READ: the sender `0x83cd00` is called by
/// `0x496990`, which the room screens' step machine reaches when the state it
/// last sent (`0x3b7cc7c`) differs from the current one (`0x3b7cc7d`), the
/// same shape as the PES6 client's `0x4377` report. The reply's parser
/// (`0x83cd60`) reads a u32 status.
pub const MATCH_STATE_REPORT: u16 = 0x436a;
pub const MATCH_STATE_REPORT_REPLY: u16 = 0x436b;
/// Leave a match. Two bytes: side, then how it ended. The last player of a
/// running match to send it records the match.
pub const MATCH_EXIT: u16 = 0x4370;
pub const MATCH_EXIT_REPLY: u16 = 0x4371;
/// Toggle ready. One byte.
pub const READY_TOGGLE: u16 = 0x4360;
/// The ready state, echoed to the room.
pub const READY_NOTICE: u16 = 0x4362;
/// Both players are ready. Carries a single byte, always 4.
pub const MATCH_START: u16 = 0x4344;
/// Answer to a ready toggle, to the player who sent it. Four zero bytes,
/// observed.
pub const READY_TOGGLE_REPLY: u16 = 0x4361;
/// Answer to a room creation. Four zero bytes, observed.
pub const ROOM_CREATE_REPLY: u16 = 0x4311;
/// Set the favourite team. Two bytes.
pub const FAVOURITE_TEAM_SET: u16 = 0x4110;
pub const FAVOURITE_TEAM_SET_REPLY: u16 = 0x4112;
/// Set the favourite player. Four bytes.
pub const FAVOURITE_PLAYER_SET: u16 = 0x4114;
pub const FAVOURITE_PLAYER_SET_REPLY: u16 = 0x4116;

// --- Friends, READ from the client's senders and parsers ---------------------
//
// Every reply here is routed by the lobby dispatchers (`0x8417a0`, `0x8427d0`,
// `0x843950`), and each parser named reads one u32 into the client's status
// word unless it says otherwise.

/// Offer friendship. No body (`0x83b130` writes none); see
/// `Command::AddRoomOpponentAsFriend`.
pub const FRIEND_OFFER_MAKE: u16 = 0x4504;

/// Mail delete and its answer (READ: sender `0x83ae40`, parser `0x83aed0`).
pub const MAIL_DELETE: u16 = crate::ids::MAIL_DELETE;
pub const MAIL_DELETE_REPLY: u16 = crate::ids::MAIL_DELETE_REPLY;
/// A mail opened, and its answer (READ: sender `0x83ad80`, a u32 mail id and
/// a u8; parser `0x83adf0`, one u32 status). The inbox screen sends it with
/// the u8 1 the first time it opens a mail whose per-mail flag is clear
/// (`0x47cc40`, through `0x479820`, which sets that flag, `+0x23c` of the
/// screen's copy, to the same byte). The flag is the `0x4784` record's u8
/// (`0x4a7020`: `+0x23c` is `record.u8 == 1`), so 1 is "read".
pub const MAIL_READ: u16 = crate::ids::MAIL_READ;
pub const MAIL_READ_REPLY: u16 = crate::ids::MAIL_READ_REPLY;
/// The offer's outcome, to whoever made it: a u32 status (`0x83b180`). The
/// room handler at `0x486fe5` moves to its accepted state on 0 and to a
/// failure state on anything else. PES6 answers the offer on `0x4505`
/// first, which this client does not route.
pub const FRIEND_OFFER_RESULT: u16 = 0x4506;
/// Somebody is offering friendship. No body: `0x83b1d0` reads none, and the
/// room handler opens its dialog on the id alone (`0x486469`).
pub const FRIEND_OFFER_NOTICE: u16 = 0x4507;
/// The offer this player was looking at was withdrawn: a u32 (`0x83b3b0`).
/// The handler that takes `0x4509` (`0x4869c7`) closes the offer on it and on
/// `0x450a` alike (`0x486b88`); that `0x450d` is the withdrawal, `0x450b`'s
/// counterpart to the other player, is INFERRED from that and the numbering.
pub const FRIEND_OFFER_WITHDRAWN: u16 = 0x450d;
/// A removed friend's profile id: `0x83b460` reads one u32 and deletes the
/// friends-list entry holding it. Not a status.
pub const FRIEND_REMOVED: u16 = 0x4512;
/// Somebody joined this player's friends or blocked list: i32 profile, u8
/// flag, 16-byte name (`0x83afd0`). The client files the entry in the first
/// free slot of a 70-entry list without looking for an existing one, and
/// counts flag 0 and non-zero apart; that non-zero means blocked is INFERRED
/// (PES6's list rows flag a blocked player with 1).
pub const FRIEND_ENTRY_ADDED: u16 = 0x4524;
/// Somebody left that list: i32 profile (`0x83b0b0`, which clears every
/// entry holding it).
pub const FRIEND_ENTRY_REMOVED: u16 = 0x4525;
/// Width of the name in a `0x4524` entry (`push $0x10`, `0x83b059`).
pub const FRIEND_ENTRY_NAME_LEN: usize = 16;
/// The flag a blocked player's `0x4524` entry carries. INFERRED; see
/// [`FRIEND_ENTRY_ADDED`].
pub const FRIEND_ENTRY_BLOCKED: u8 = 1;

/// The profile-selection reply. The client routes `0x3042` and not PES6's
/// `0x3041` (READ: the message table), and its parser (`0x83d9e0`) reads a
/// u32 status before the record, so a refusal is this packet with the code
/// in front of an empty record.
pub const PROFILE_SELECT_REPLY: u16 = 0x3042;

/// A player's recent matches, in answer to `0x3070`. PES6 answers the same
/// request with an empty `0x3071`/`0x3073` run instead.
pub const MATCH_RESULTS_REPLY: u16 = 0x3072;

/// Somebody left the room: to its owner, the leaver's name and the room's.
pub const ROOM_OCCUPANT_LEFT: u16 = 0x4331;

/// The body refusing a room name the lobby already has, on `0x4311`.
pub const ROOM_NAME_TAKEN_BODY: [u8; 4] = [0xff, 0xff, 0xff, 0x10];

/// The byte the recorded session carries when both players are ready.
///
/// Four, with no explanation anywhere. Copied and not interpreted.
pub const MATCH_START_BODY: u8 = 4;

/// The failure body a refused challenge carries.
///
/// `00 00 00 01`, not a negative status code. The recorded session sends it for every
/// refusal on this path: a missing room, an ownerless room, a version mismatch,
/// a roster-hash mismatch and an outright decline all produce the same four
/// bytes, so the client is told a challenge failed and never why.
pub const CHALLENGE_REFUSED_BODY: [u8; 4] = [0, 0, 0, 1];

/// Success body for a team pick.
///
/// A one, where every other acknowledgement in this service is four zeros. The
/// same reply in PES6 sends four zeros, so the two dialects disagree on the body
/// as well as on the packet id. Observed on two independently recorded sessions.
pub const TEAM_SELECT_OK: [u8; 4] = [0, 0, 0, 1];

/// PES5, WE9 and WE9LE.
#[derive(Debug, Clone)]
pub struct Pes5Profile {
    framing: Framing,
    title: Title,
    /// Where `0x3003`'s bearer token is checked. `None` authenticates every
    /// token against an unpersisted account derived from it, as PES6's profile
    /// does without a gate. See [`Self::with_login_gate`].
    login: Option<pes_identity::LoginGate>,
    /// Handed from [`TitleProfile::handle_directly`] to
    /// [`TitleProfile::side_effect`] for one `0x3003`, as in PES6's profile.
    pending_login: std::sync::Arc<std::sync::Mutex<Option<crate::PendingLogin>>>,
    /// Added to the lobby byte of `0x4202`. See [`Self::with_lobby_offset`].
    lobby_offset: u16,
    /// The deployment's access rules. See [`crate::access`].
    access: Option<std::sync::Arc<crate::access::AccessPolicy>>,
    /// Where this connection came from. See [`Self::with_source`].
    source: Option<std::net::IpAddr>,
    /// See [`crate::Pes6Profile::with_observed_address`].
    observed_address: bool,
}

impl Default for Pes5Profile {
    fn default() -> Self {
        Self::new()
    }
}

impl Pes5Profile {
    pub fn new() -> Self {
        Self::for_title(Title::Pes5)
    }

    /// A profile for one of the sibling titles.
    ///
    /// WE9 and WE9LE share every layout with PES5 and are told apart by the port
    /// they arrive on, the same way WE2007 is told apart from PES6.
    pub fn for_title(title: Title) -> Self {
        debug_assert_eq!(title.era(), pes_proto::Era::FixedBinary);
        Self {
            framing: Framing::PES6,
            title,
            login: None,
            pending_login: std::sync::Arc::new(std::sync::Mutex::new(None)),
            access: None,
            source: None,
            observed_address: false,
            lobby_offset: 0,
        }
    }

    pub fn unsigned(mut self) -> Self {
        self.framing = self.framing.unsigned();
        self
    }

    /// Check `0x3003`'s bearer token against this gate before authenticating
    /// the session.
    ///
    /// The token is the same sixteen bytes PES6 sends (inferred), and the
    /// account panel stores the same digest
    /// for PES5, WE9 and WE9 LE that it stores for PES6 (**chosen**: no client
    /// of these three has confirmed the digest; see `docs/setup.md`).
    pub fn with_login_gate(mut self, gate: pes_identity::LoginGate) -> Self {
        self.login = Some(gate);
        self
    }

    /// Apply `policy` to logins. See [`crate::access`].
    pub fn with_access(mut self, policy: std::sync::Arc<crate::access::AccessPolicy>) -> Self {
        self.access = Some(policy);
        self
    }

    /// Where this connection came from, for `policy`'s IP pinning. See
    /// [`crate::access::AccessPolicy::check_login_ip`].
    pub fn with_source(mut self, ip: std::net::IpAddr) -> Self {
        self.source = Some(ip);
        self
    }

    /// See [`crate::Pes6Profile::with_observed_address`].
    pub fn with_observed_address(mut self, on: bool) -> Self {
        self.observed_address = on;
        self
    }

    /// Where this title's lobbies start in the World's id space: the id of its
    /// first lobby, less one.
    ///
    /// The lobby byte of `0x4202` is a position in the list the client was
    /// sent, counted from zero (**inferred**; a captured PES5 session selects
    /// the first lobby with a zero and the server seats the player there,
    /// **observed**). The World lists a
    /// title's lobbies in id order with consecutive ids, so the id is the
    /// offset plus the position plus one.
    pub fn with_lobby_offset(mut self, offset: u16) -> Self {
        self.lobby_offset = offset;
        self
    }
}

impl TitleProfile for Pes5Profile {
    fn framing(&self) -> &Framing {
        &self.framing
    }

    fn variant(&self) -> Title {
        self.title
    }

    fn describe(&self, id: u16) -> &'static str {
        // The shared table names most ids correctly for both dialects. Where the
        // two disagree it names the PES6 meaning, so those are answered here.
        match id {
            CHALLENGE => "CHALLENGE",
            CHALLENGE_RESPOND => "CHALLENGE_RESPOND",
            CHALLENGE_CANCEL => "CHALLENGE_CANCEL",
            READY_TOGGLE => "READY_TOGGLE",
            TEAM_SELECT => "TEAM_SELECT",
            FAVOURITE_TEAM_SET => "FAVOURITE_TEAM_SET",
            other => ids::name(other),
        }
    }

    fn parse(&self, conn: ConnId, packet: &Packet) -> Parsed {
        let body = &packet.body;
        Parsed::from_body(match packet.id {
            // Answered in `handle_directly`, which checks the credential and
            // hands the account to `side_effect`. Reaching here means a caller
            // invoked `parse` directly.
            ids::LOGIN_AUTH => return Parsed::Consumed,

            // --- Shared with PES6, same meaning and same body ---
            //
            // Each of these means the same on PES5 and PES6, so PES6's parser is
            // the PES5 parser: **inferred**.
            ids::PROFILE_SELECT => be_i32(body).map(|profile| Command::SelectProfile {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),
            ids::PROFILES_GET => Some(Command::ListProfiles { conn }),
            // The lobby service's profile confirmation and profile detail, one
            // the same for both dialects (inferred): a slot byte, and a profile
            // id.
            ids::PROFILE_SELECT_LOBBY => body
                .first()
                .map(|slot| Command::SelectProfileSlot { conn, slot: *slot }),
            ids::PROFILE_GET => be_i32(body).map(|profile| Command::GetProfileDetail {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),
            // A profile id. PES5's handler answers with the player's recent
            // matches, where PES6's answers an empty run from the login
            // table (inferred,
            // docs/pes5-pes6-reference-facts.md, section 5.9).
            ids::MATCH_RESULTS_GET => be_i32(body).map(|profile| Command::GetPlayerRecord {
                conn,
                profile: pes_world::ids::ProfileId(profile),
                view: pes_world::records::RecordView::MatchResults,
            }),
            // One slot byte, then a name of up to sixteen bytes (inferred),
            // which is PES5's name width anyway.
            ids::PROFILE_CREATE => parse_create_profile(body)
                .map(|(slot, name)| Command::CreateProfile { conn, slot, name }),
            ids::PROFILE_DELETE => body
                .first()
                .map(|slot| Command::DeleteProfile { conn, slot: *slot }),
            ids::LOBBY_LIST_GET => Some(match body.first() {
                Some(&language) => Command::ListLobbiesAs { conn, language },
                None => Command::ListLobbies { conn },
            }),
            // The lobby byte, then two address and port pairs at the offsets
            // PES6 uses (inferred).
            // The observed PES5 session sends 39 bytes, two more than the
            // parser reads.
            ids::LOBBY_SELECT => parse_lobby_select(body).map(|(position, addresses)| {
                Command::JoinLobbyReportingAddresses {
                    conn,
                    lobby: pes_world::ids::LobbyId(
                        self.lobby_offset
                            .saturating_add(u16::from(position))
                            .saturating_add(1),
                    ),
                    addresses: if self.observed_address {
                        crate::profile_pes2009::resolve_addresses(addresses, self.source)
                    } else {
                        addresses
                    },
                }
            }),
            ids::LOBBY_USER_LIST_GET => Some(Command::ListLobbyUsers { conn }),
            ids::ROOM_LIST_GET => Some(Command::ListRooms { conn }),
            ids::ROOM_EXIT => Some(Command::LeaveRoom { conn }),
            ids::ROOM_SETTINGS_RELAY => Some(Command::RelayRoomSettings {
                conn,
                settings: body.to_vec(),
            }),
            ids::PING => be_i32(body).map(|profile| Command::LookupPeer {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),
            ids::DISCONNECT => Some(Command::Disconnected { conn }),
            // A u16 (READ, the sender `0x83c750`).
            FAVOURITE_TEAM_SET if body.len() >= 2 => Some(Command::SetFavouriteTeam {
                conn,
                team: u16::from_be_bytes([body[0], body[1]]),
            }),
            FAVOURITE_TEAM_SET => None,
            ids::FAVOURITE_PLAYER_SET => {
                be_i32(body).map(|player| Command::SetFavouritePlayer { conn, player })
            }
            // Settings as on PES6; see PES6's profile for why byte 2 picks the
            // slot.
            ids::SETTINGS_UPLOAD => Some(Command::UploadSettings {
                conn,
                slot: u8::from(body.get(2) != Some(&SETTINGS_FIRST_SLOT)),
                blob: body.to_vec(),
            }),
            ids::SETTINGS_GET => Some(Command::RequestSettings { conn }),
            ids::PLAYER_SEARCH => {
                parse_player_search(body).map(|query| Command::SearchPlayers { conn, query })
            }
            ids::FRIEND_LIST_GET => Some(Command::ListFriends { conn }),
            // A u32 (`0x83af20`, sent from the login steps at `0x49823e`),
            // not read here: the answer is the account's friends and blocks.
            ids::MENU_FRIENDS => Some(Command::ListMenuFriends { conn }),

            // --- Friends and mail, READ from the client's senders ---
            //
            // The same bodies as PES6's except the offer, which names nobody.
            FRIEND_OFFER_MAKE => Some(Command::AddRoomOpponentAsFriend { conn }),
            // One byte (`0x83b210`); 1 accepts, as on PES6.
            ids::FRIEND_RESPOND => body.first().map(|b| Command::RespondToFriendRequest {
                conn,
                accept: *b == crate::FRIEND_ACCEPT,
            }),
            // No body (`0x83b310`).
            ids::FRIEND_CANCEL => Some(Command::CancelFriendRequest { conn }),
            // A u32 profile id each (`0x83b400`, `0x83b4e0`, `0x83b590`).
            ids::FRIEND_REMOVE => be_i32(body).map(|profile| Command::RemoveFriend {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),
            ids::PLAYER_BLOCK => be_i32(body).map(|profile| Command::BlockPlayer {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),
            ids::PLAYER_UNBLOCK => be_i32(body).map(|profile| Command::UnblockPlayer {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),
            // PES6's layout exactly: u32, 512 bytes of text, i32 (`0x83aad0`).
            ids::MAIL_SEND => crate::mail::parse_send(body).map(|(to, text)| Command::SendMail {
                conn,
                to: pes_world::ids::ProfileId(to),
                subject: String::new(),
                body: text,
                sent_at: crate::mail::unix_now(),
            }),
            // Listed on the client's ids (`0x4782`, `0x4784`, `0x4786`), not
            // `0x4781`/`0x4783`, which it drops.
            ids::INBOX_GET => Some(Command::ListMail {
                conn,
                folder: pes_world::model::MailFolder::Inbox,
            }),
            // Delete (READ, sender `0x83ae40`): the mail id, a u8 that is 1
            // from the inbox screen (`0x4798e0`) and 0 from the outbox
            // (`0x477de1`), and the other party's profile id, unused here.
            // OBSERVED on a retail client (2026-10-06): the inbox's and
            // the outbox's Delete send it.
            // The u8 is always 1 from the client (see `MAIL_READ`), so any
            // `0x4790` marks the mail read.
            MAIL_READ => crate::mail::named_mail(body).map(|mail| Command::ReadMail {
                conn,
                folder: pes_world::model::MailFolder::Inbox,
                mail,
            }),
            MAIL_DELETE => crate::mail::named_mail(body).map(|mail| Command::DeleteMail {
                conn,
                folder: crate::mail::deleted_from(body),
                mail,
            }),
            // PES5's own quick match, READ from pes5.exe: the search, its
            // cancel and the opponent request all have empty bodies. The
            // menu's game settings are not sent, so every search is the
            // same one (CHOSEN).
            ids::QUICK_MATCH_LEGACY => Some(Command::QuickMatch {
                conn,
                criteria: pes_world::model::QuickMatchCriteria::default(),
            }),
            ids::QUICK_MATCH_LEGACY_CANCEL => Some(Command::CancelQuickMatch { conn }),
            ids::QUICK_MATCH_LEGACY_OPPONENT_GET => Some(Command::GetQuickMatch { conn }),

            // --- Shared ids, PES5 bodies ---
            //
            // A thirty-two byte name and the password flag one byte after it,
            // where PES6 has sixty-four and the flag straight after.
            ids::ROOM_CREATE => {
                pes5::parse_create_room(body).map(|(name, password)| Command::CreateRoom {
                    conn,
                    name,
                    password,
                    capacity: None,
                })
            }
            // The request is PES6's layout; the scopes are not all PES6's.
            // The scope and the four bytes after it ride along, so every
            // delivery can echo them.
            ids::CHAT => match parse_chat_request(body) {
                None => None,
                Some((scope, opaque, target, text)) => {
                    use pes_world::command::ChatRoute;
                    let route = match scope.code() {
                        pes5::CHAT_SCOPE_LOBBY => ChatRoute::Lobby,
                        pes5::CHAT_SCOPE_ROOM => ChatRoute::Room,
                        pes5::CHAT_SCOPE_PRIVATE => {
                            ChatRoute::Private(pes_world::ids::ProfileId(target))
                        }
                        // Any other scope is dropped without a reply (inferred).
                        // Consumed rather than unhandled, because the seam would
                        // answer it on `0x4401`, which nothing sends.
                        _ => return Parsed::Consumed,
                    };
                    let echo = crate::chat_echo(scope, opaque);
                    Some(Command::ScopedChat {
                        conn,
                        route,
                        echo,
                        text,
                    })
                }
            },

            // --- The challenge flow, which PES6 does not have ---
            CHALLENGE => {
                pes5::parse_challenge(body).map(|(room, ping, password)| Command::Challenge {
                    conn,
                    room: pes_world::ids::RoomId(room),
                    ping,
                    password,
                })
            }
            CHALLENGE_RESPOND => body.first().map(|b| Command::RespondToChallenge {
                conn,
                // One accepts. The recorded session compares against 1 exactly, so a
                // stray value declines.
                accept: *b == 1,
            }),
            CHALLENGE_CANCEL => Some(Command::CancelChallenge { conn }),

            // --- The match, which PES5 drives on its own ids ---
            //
            // PES6 moved all three: it sets match length inside its game-settings
            // packet, reports goals on `0x4375` and ends a match on `0x4383`.
            //
            // **The recorded session serves them to PES6 clients anyway**, because its
            // PES6 class inherits from its PES5 one and does not override them.
            // That is an artifact of how it is written rather than a decision,
            // and this project does not copy it: a PES6 client never sends these,
            // and if one ever did, answering it with PES5's meaning would be a
            // guess where the unhandled seam gives a named refusal and a log line.
            //
            // The id space really does diverge around here. `0x4369` is PES5's
            // goal acknowledgement and PES6's player-settings *request*, which is
            // the same number travelling in opposite directions in the two
            // dialects.
            MATCH_TIME_SET => body.first().map(|b| Command::SetMatchTime {
                conn,
                // The wire counts fifths of an hour. Converting here keeps the
                // unit out of the domain, which deals in minutes.
                minutes: b.saturating_mul(pes5::MATCH_TIME_UNIT),
            }),
            // State 0 is "not started" (inferred, as on PES6) and names no
            // period. Any other state marks the match as in play and records
            // the state for the lobby's room record. CHOSEN: no state ends the
            // match here, because PES5's values were not observed and its
            // match is recorded on `0x4370`, which the client sends at full
            // time.
            MATCH_STATE_REPORT if body.first() == Some(&0) => return Parsed::Consumed,
            MATCH_STATE_REPORT => body.first().map(|state| Command::ReportMatchState {
                conn,
                playing: true,
                state: *state,
            }),
            GOAL_SCORED => body.first().map(|b| Command::ReportGoal {
                conn,
                // Zero is the home side. The recorded session tests only for zero, so
                // anything else is away.
                side: if *b == 0 { Side::Home } else { Side::Away },
            }),
            // Two bytes: the sender's side and a second byte (READ, the
            // sender `0x83cdb0`). The second byte is not taken as a
            // disconnect: at a normal full time both clients sent `side, 1`
            // and then `side, 0` on leaving the result screen (OBSERVED
            // 2026-10-14; the first from `0x4973f0` while `0x3b7cc71` is 1,
            // the second from `0x497480`, both called at `0x484c96`), and
            // reading 1 as a disconnect discarded that match as a mutual one.
            // What the flag means is not read. A player who drops ends the
            // match through the disconnect path instead. The last player to
            // report records the match.
            MATCH_EXIT => Some(Command::ReportMatchExit {
                conn,
                abnormal: false,
            }),

            // --- Colliding ids, read the PES5 way ---
            //
            // `0x4360` is a ready toggle here and a match start in PES6, and
            // `0x4366` picks a team here and turns you into a spectator there.
            // Getting either backwards produces a server that answers every
            // packet and plays no matches.
            READY_TOGGLE => body.first().map(|b| Command::SetReady {
                conn,
                state: pes_world::command::ReadyState::from_code(*b),
            }),
            TEAM_SELECT if body.len() >= 2 => Some(Command::SelectTeam {
                conn,
                team: u16::from_be_bytes([body[0], body[1]]),
            }),
            TEAM_SELECT => None,

            _ => return Parsed::Unhandled(RequestKey::Id(packet.id)),
        })
    }

    fn render(&self, message: &Message, out: &mut PacketBuf) {
        match message {
            // The three acknowledgements PES5 sends on its own ids. Each is the
            // four-byte success this service uses everywhere.
            Message::MatchTimeSet { .. } => out.push(MATCH_TIME_SET_REPLY, &login::OK),
            // Not the four-byte success the others use. The recorded session answers a
            // team pick with a one in the low byte, and it answers only the
            // picker. Both are observed in `corpus/five/session-match.jsonl`;
            // neither is derivable from the surrounding shapes, and this server
            // sent nothing at all here until the capture was taken.
            Message::TeamSelected { .. } => out.push(TEAM_SELECT_REPLY, &TEAM_SELECT_OK),
            Message::GoalRecorded => out.push(GOAL_SCORED_REPLY, &login::OK),
            Message::MatchStateAcknowledged => {
                out.push(MATCH_STATE_REPORT_REPLY, &status_body(STATUS_OK))
            }
            Message::MatchExited { .. } => out.push(MATCH_EXIT_REPLY, &login::OK),

            // The answer to `0x3080`, which is where the client's own friend
            // and block list starts (READ): `0x3082` (`0x83af80`) empties the
            // list at `+0x95c8`, each `0x3084` (`0x83e0b0`) appends
            // `pes5::login_friend_row`s up to 70, and the screens' lists are
            // rebuilt from it (`0x493590`). Without the rows a friend made in
            // an earlier session is gone from both lists.
            Message::MenuFriendList(entries) => {
                out.push(0x3082, &status_body(STATUS_OK));
                let rows: Vec<Vec<u8>> = entries
                    .iter()
                    .take(pes5::LOGIN_FRIEND_ROWS_KEPT)
                    .map(pes5::login_friend_row)
                    .collect();
                for chunk in rows.chunks(pes5::LOGIN_FRIEND_ROWS_PER_PACKET) {
                    out.push(0x3084, &chunk.concat());
                }
                out.push(0x3086, &[]);
            }
            Message::Accepted {
                operation: Operation::SelectProfile,
            } => out.push(PROFILE_SELECT_REPLY, &profile_select_refusal(STATUS_OK)),
            Message::Accepted { operation } => {
                if let Some(id) = reply_packet_for(*operation) {
                    out.push(id, &status_body(STATUS_OK));
                }
            }
            Message::Rejected {
                operation: Operation::QuickMatch,
                ..
            } => {
                // The client's "Could not find an opponent" (OBSERVED with 1).
                out.push(
                    crate::QUICK_MATCH_LEGACY_REPLY,
                    &crate::QUICK_MATCH_LEGACY_BODY,
                )
            }
            // A cancel with no search is over already; the client waits in
            // its cancel state for this reply.
            Message::Rejected {
                operation: Operation::CancelQuickMatch,
                ..
            } => out.push(ids::QUICK_MATCH_LEGACY_ENDED, &status_body(STATUS_OK)),
            Message::Rejected { operation, reason } => {
                // Every refusal on the challenge path is the same four bytes,
                // matching the recorded session, which sends one code for a missing
                // room, an ownerless room, a version mismatch and a decline.
                if matches!(operation, Operation::Challenge)
                    && matches!(reason, pes_world::command::Reject::WrongPassword)
                {
                    // The code the recorded session shows a wrong room
                    // password with.
                    out.push(CHALLENGE_REPLY, &status_body(crate::error_code(*reason)));
                } else if matches!(operation, Operation::Challenge) {
                    out.push(CHALLENGE_REPLY, &CHALLENGE_REFUSED_BODY);
                } else if matches!(operation, Operation::LeaveRoom) {
                    // A room exit or a match exit outside a room is answered
                    // as done, four zero bytes (inferred); the client routes
                    // both replies (READ: `0x432b` parser `0x83c920`,
                    // `0x4371` parser `0x83ce20`).
                    out.push(ids::ROOM_EXIT_REPLY, &status_body(STATUS_OK));
                } else if matches!(operation, Operation::EndMatch) {
                    out.push(MATCH_EXIT_REPLY, &status_body(STATUS_OK));
                } else if matches!(operation, Operation::SelectProfile) {
                    out.push(
                        PROFILE_SELECT_REPLY,
                        &profile_select_refusal(crate::error_code(*reason)),
                    );
                } else if matches!(operation, Operation::ReadMail) {
                    out.push(MAIL_READ_REPLY, &status_body(crate::error_code(*reason)));
                } else if matches!(operation, Operation::DeleteMail | Operation::DeleteSentMail) {
                    out.push(MAIL_DELETE_REPLY, &status_body(crate::error_code(*reason)));
                } else if matches!(operation, Operation::ListSentMail) {
                    // The inbox half was refused too and already ended the
                    // list; a second end would be noise.
                } else if matches!(operation, Operation::ListMail | Operation::ListInbox) {
                    crate::mail::write_refused_list(out, crate::error_code(*reason));
                } else if matches!(operation, Operation::GetProfileDetail) {
                    // An unknown profile is `0x4103` with nothing in it, in
                    // the one source (inferred,
                    // docs/pes5-pes6-reference-facts.md, section 5.3).
                    out.push(ids::PROFILE_SELECT_LOBBY_INFO, &[]);
                } else if matches!(
                    (operation, reason),
                    (
                        Operation::CreateRoom,
                        pes_world::command::Reject::RoomNameTaken
                    )
                ) {
                    // A name the lobby already has, in the one source
                    // (inferred,
                    // docs/pes5-pes6-reference-facts.md, section 5.6).
                    out.push(ROOM_CREATE_REPLY, &ROOM_NAME_TAKEN_BODY);
                } else if let Some((begin, end)) = crate::empty_list_for(*operation) {
                    // A refused list is an empty list, for the reason PES6's
                    // profile gives: a client waiting on a begin marker hangs.
                    out.push(begin, &status_body(STATUS_OK));
                    out.push(end, &status_body(STATUS_OK));
                } else if let Some(id) = reply_packet_for(*operation) {
                    out.push(id, &status_body(crate::error_code(*reason)));
                }
            }

            // --- The challenge flow ---
            Message::ChallengeReceived { challenger, ping } => out.push(
                CHALLENGE_NOTICE,
                &pes5::challenge_notice_body(challenger, *ping),
            ),
            Message::ChallengeAccepted { .. } => {
                out.push(CHALLENGE_REPLY, &pes5::challenge_accept_reply())
            }
            Message::ChallengeRefused => out.push(CHALLENGE_REPLY, &CHALLENGE_REFUSED_BODY),
            Message::ChallengeSettled {
                challenger,
                room_name,
                ..
            } => out.push(
                CHALLENGE_SETTLED,
                &pes5::challenge_accepted_body(challenger.as_str(), room_name),
            ),
            Message::ChallengeWithdrawn => out.push(CHALLENGE_WITHDRAWN, &status_body(STATUS_OK)),
            Message::ChallengeCancelled => {
                out.push(CHALLENGE_CANCEL_REPLY, &status_body(STATUS_OK))
            }
            // READ: the owner's challenge screens (`0x488997`, `0x488b31`,
            // `0x488cdc`) treat `0x4327` (a u32 status, parser `0x83c140`)
            // as they treat `0x4324`: with status 0 the dialog closes and the
            // room screen comes back (screen 10). Sent when the challenger
            // drops rather than withdraws (chosen split).
            Message::ChallengerDropped => out.push(0x4327, &status_body(STATUS_OK)),
            // READ: `0x4375` with no body (parser `0x83d0d0` reads only the
            // header) makes the room screens leave the match (`0x486b5a`:
            // the match screen is closed and the room's sub-state reset).
            // Sent to the players left when one drops mid-match (inferred).
            Message::MatchAbandonedByDrop => out.push(0x4375, &[]),
            // The same push for a setup that lost a player before kickoff:
            // the survivor is on the team screens of the match, which that
            // handler leaves (inferred; the mid-match use was observed to
            // return the client to its room screen).
            Message::RoomSetupAbandoned => out.push(0x4375, &[]),

            // --- Shared shapes, PES5 layouts ---
            Message::RoomUpdated(detail) => {
                out.push_with(0x4306, |body| {
                    body.extend_from_slice(&pes5::room_state_body(&room_state_from(detail)))
                });
                crate::write_room_closed(out, detail);
            }
            // Four zero bytes to the leaver. Inferred, docs/pes5-pes6-reference-facts.md, section 5.9.
            Message::RoomLeft { .. } => out.push(ids::ROOM_EXIT_REPLY, &status_body(STATUS_OK)),
            Message::RoomList(rooms) => {
                out.push(0x4301, &status_body(STATUS_OK));
                for room in rooms {
                    out.push_with(0x4302, |body| {
                        body.extend_from_slice(&pes5::room_list_body(&room_state_from(room)))
                    });
                }
                out.push(0x4303, &status_body(STATUS_OK));
            }
            // The byte the player sent, unchanged (inferred).
            Message::ReadyChanged { code, .. } => {
                out.push(READY_NOTICE, &[*code]);
            }
            Message::MatchStarting { .. } => out.push(MATCH_START, &[MATCH_START_BODY]),
            Message::LobbyJoined { .. } => out.push(0x4203, &status_body(STATUS_OK)),
            // A PES5 player enters a room by creating it or by challenging its
            // owner, and a challenge is answered with `ChallengeAccepted`, so
            // this is always a creation. **Observed**: a captured PES5 server
            // answers `0x4310` with four zero bytes on `0x4311`.
            Message::RoomJoined { .. } => out.push(ROOM_CREATE_REPLY, &status_body(STATUS_OK)),

            // --- Lobby records, PES5 layouts ---
            //
            // The lobby list and the profile-selected reply are byte for byte
            // PES6's in the observed PES5 session: 317 bytes for nine lobbies,
            // and 398 bytes with the name at sixteen.
            Message::LobbyList(lobbies) => {
                out.push_with(0x4201, |body| {
                    body.extend_from_slice(&crate::lobby_list_body(lobbies))
                });
            }
            Message::ProfileSelected { name, .. } => {
                out.push_with(0x3042, |body| {
                    body.extend_from_slice(&crate::profile_selected_body(name.as_str()))
                });
            }

            // --- Profile records, PES5 layouts ---
            //
            // Inferred,
            // docs/pes5-pes6-reference-facts.md, sections 5.1 to 5.3 and 5.9.
            Message::ProfileList(profiles) => out.push(0x3012, &pes5::profile_list_body(profiles)),
            // `0x4101` is PES6's 41 bytes (inferred); `0x4103` follows with the
            // PES5 detail record.
            Message::LobbyProfileSelected(profile) => {
                out.push_with(ids::PROFILE_SELECT_LOBBY_REPLY, |b| {
                    b.extend_from_slice(&status_body(STATUS_OK));
                    b.extend_from_slice(&profile.id.get().to_be_bytes());
                    b.extend_from_slice(&crate::PROFILE_SELECT_TAIL);
                });
                out.push_with(ids::PROFILE_SELECT_LOBBY_INFO, |b| {
                    b.extend_from_slice(&status_body(STATUS_OK));
                    b.extend_from_slice(&pes5::profile_detail_record(profile));
                });
            }
            Message::ProfileDetail(profile) => out.push_with(ids::PROFILE_SELECT_LOBBY_INFO, |b| {
                b.extend_from_slice(&status_body(STATUS_OK));
                b.extend_from_slice(&pes5::profile_detail_record(profile));
            }),
            // Only `0x3070` asks for a player's record on this dialect.
            Message::PlayerRecord(record) => {
                out.push(MATCH_RESULTS_REPLY, &pes5::match_results_body(record))
            }
            // Thirty-one byte player records, one per packet between the
            // markers, **observed**. A seated player's record carries its room,
            // inferred,
            // docs/pes5-pes6-reference-facts.md, section 5.9.
            Message::LobbyUserList { users, seated } => {
                out.push(0x4211, &status_body(STATUS_OK));
                for user in users {
                    let room = crate::seated_room(seated, user.id);
                    let room = (room != 0).then_some(room);
                    out.push(
                        0x4212,
                        &pes5::player_record(user.id.get(), user.name.as_str(), room),
                    );
                }
                out.push(0x4213, &status_body(STATUS_OK));
            }
            // To everyone in the lobby, the arriving player included, after
            // `0x4203` (observed, `corpus/five/session-lobby.jsonl`).
            Message::LobbyOccupantArrived { profile } => out.push(
                0x4220,
                &pes5::player_record(profile.id.get(), profile.name.as_str(), None),
            ),
            // To the room's owner when somebody leaves and anyone remains: the
            // leaver's name and the room's, the same two fields `0x4330`
            // carries. Inferred,
            // docs/pes5-pes6-reference-facts.md, section 5.9; observed in
            // `corpus/five/session-match.jsonl`. A PES5 room holds two, so
            // whoever remains is its owner.
            Message::RoomOccupantLeft {
                name, room_name, ..
            } => out.push(
                ROOM_OCCUPANT_LEFT,
                &pes5::challenge_accepted_body(name.as_str(), room_name),
            ),
            // The profile id alone, observed in `corpus/five/session-match.jsonl`.
            Message::LobbyOccupantLeft { profile } => {
                out.push(ids::LOBBY_USER_LEFT, &profile.get().to_be_bytes())
            }
            // Observed on creating a room, on a challenge and on leaving, in
            // `corpus/five/session-match.jsonl`.
            Message::LobbyOccupantMoved {
                profile,
                room,
                seated,
            } => out.push(
                ids::LOBBY_USER_MOVED,
                &pes5::seating_record(profile.id.get(), profile.name.as_str(), *seated, room.get()),
            ),
            // The first scope byte of the request and the four bytes after the
            // scope, echoed: 0 for a lobby or private line, 1 for a room line
            // (inferred,
            // docs/pes5-pes6-reference-facts.md, section 5.4). A line no
            // request produced goes out as 0 with zeros (inferred).
            Message::ChatPosted(chat) => {
                let (scope, opaque) = match chat.echo {
                    Some([a, _, c, d, e, f]) => (a, [c, d, e, f]),
                    None => (0, [0; 4]),
                };
                out.push(
                    ids::CHAT_REPLY,
                    &pes5::chat_body(
                        scope,
                        opaque,
                        chat.from.get(),
                        chat.from_name.as_str(),
                        &chat.text,
                    ),
                )
            }

            // --- Shared handlers, shared bodies ---
            //
            // The same on PES5 and PES6 (inferred), so the bodies probed on PES6
            // are the bodies PES5 gets. None of them carries a name field.
            Message::ReadyAcknowledged => out.push(READY_TOGGLE_REPLY, &login::OK),
            Message::ProfileCreated { .. } => out.push(0x3022, &status_body(STATUS_OK)),
            Message::ProfileDeleted { .. } => out.push(0x3032, &status_body(STATUS_OK)),
            Message::FavouritePlayerSet => {
                out.push(ids::FAVOURITE_PLAYER_SET_REPLY, &status_body(STATUS_OK))
            }
            Message::Settings { profile, blobs } => crate::write_settings(out, *profile, blobs),
            Message::PeerLocation { peer } => crate::write_peer_location(out, peer.as_ref()),
            Message::RoomSettings(settings) => out.push(ids::ROOM_SETTINGS_RELAY, settings),
            Message::QuickMatchLegacyEmpty => out.push(
                crate::QUICK_MATCH_LEGACY_REPLY,
                &crate::QUICK_MATCH_LEGACY_BODY,
            ),
            // Quick match, READ from pes5.exe (docs/pes5-pes6-parity.md): the
            // client takes a status of 0 on `0x4a01` as "searching", `0x4a04`
            // with 0 as "an opponent was found", and `0x4a03` as the end of
            // the search. `QuickMatchFound` is the notice `QuickMatchPaired`
            // is sent with, so it renders nothing of its own.
            Message::QuickMatchSearching => {
                out.push(crate::QUICK_MATCH_LEGACY_REPLY, &status_body(STATUS_OK))
            }
            Message::QuickMatchPaired { .. } => {
                out.push(ids::QUICK_MATCH_LEGACY_FOUND, &status_body(STATUS_OK))
            }
            Message::QuickMatchFound { .. } => {}
            Message::QuickMatchCancelled => {
                out.push(ids::QUICK_MATCH_LEGACY_ENDED, &status_body(STATUS_OK))
            }
            Message::QuickMatchRoom {
                opponent: Some(o), ..
            } => {
                out.push(
                    ids::QUICK_MATCH_LEGACY_OPPONENT,
                    &pes5::quick_opponent_body(o.first, &o.member.profile),
                );
                // CHOSEN, to be checked on two clients: a room match tells each
                // client about the other with `0x4330`, the packet the client
                // adds a room member from, and a quick match otherwise sends
                // none, so both sat on "Now Loading".
                let peer = pes_world::model::PeerRecord {
                    profile: o.member.profile.id,
                    addresses: o.member.addresses.clone(),
                    participant_slot: Some(if o.first { 1 } else { 0 }),
                };
                out.push(ids::PEER_ADDR_NOTIFY, &crate::peer_notify_body(&peer));
            }
            // The partner went between the two steps: any status other than
            // 0 ends the search on the client's end path.
            Message::QuickMatchRoom { opponent: None, .. } => {
                out.push(ids::QUICK_MATCH_LEGACY_ENDED, &1u32.to_be_bytes())
            }
            // --- Friends, on the ids this client routes ---
            //
            // The client routes no answer to `0x4504` itself (no `0x4505`);
            // the asker waits for `0x4506`.
            Message::FriendRequestSent => {}
            Message::FriendRequestReceived { .. } => out.push(FRIEND_OFFER_NOTICE, &[]),
            Message::FriendRequestAccepted => {
                out.push(FRIEND_OFFER_RESULT, &status_body(STATUS_OK))
            }
            Message::FriendRequestFailed {
                reason: pes_world::command::FriendFailure::Withdrawn,
            } => out.push(
                FRIEND_OFFER_WITHDRAWN,
                &status_body(crate::friend_failure_code(
                    pes_world::command::FriendFailure::Withdrawn,
                )),
            ),
            Message::FriendRequestFailed { reason } => out.push(
                FRIEND_OFFER_RESULT,
                &status_body(crate::friend_failure_code(*reason)),
            ),
            Message::FriendRequestAnswered => {
                out.push(ids::FRIEND_RESPOND_REPLY, &status_body(STATUS_OK))
            }
            Message::FriendRequestCancelled => {
                out.push(ids::FRIEND_CANCEL_REPLY, &status_body(STATUS_OK))
            }
            Message::FriendRemoved { profile } => {
                out.push(FRIEND_REMOVED, &profile.get().to_be_bytes())
            }
            Message::PlayerBlocked => out.push(ids::PLAYER_BLOCK_REPLY, &status_body(STATUS_OK)),
            Message::PlayerUnblocked => {
                out.push(ids::PLAYER_UNBLOCK_REPLY, &status_body(STATUS_OK))
            }
            Message::FriendListEntryAdded(entry) => out.push_with(FRIEND_ENTRY_ADDED, |b| {
                b.extend_from_slice(&entry.profile.get().to_be_bytes());
                b.push(if entry.blocked {
                    FRIEND_ENTRY_BLOCKED
                } else {
                    0
                });
                crate::write_padded(b, entry.name.as_str(), FRIEND_ENTRY_NAME_LEN);
            }),
            Message::FriendListEntryRemoved { profile } => {
                out.push(FRIEND_ENTRY_REMOVED, &profile.get().to_be_bytes())
            }

            // --- Mail, PES6's packets with PES5's name width ---
            Message::MailSent { .. } => out.push(ids::MAIL_SEND_REPLY, &status_body(STATUS_OK)),
            // `0x47a1`, one u32 status (READ, parser `0x83aed0`).
            Message::MailDeleted { .. } => out.push(MAIL_DELETE_REPLY, &status_body(STATUS_OK)),
            // `0x4791`, one u32 status (READ, parser `0x83adf0`).
            Message::MailDetail { .. } => out.push(MAIL_READ_REPLY, &status_body(STATUS_OK)),
            // One `0x4780` lists both folders: the inbox from the request,
            // the outbox from `side_effect`, the end marker after the second.
            Message::MailList {
                folder: pes_world::model::MailFolder::Inbox,
                mails,
            } => crate::mail::pes5::write_received(out, mails),
            Message::MailList {
                folder: pes_world::model::MailFolder::Sent,
                mails,
            } => crate::mail::pes5::write_sent(out, mails),
            // Not produced for this dialect, which lists through
            // `Command::ListMail`; rendered on the client's ids anyway.
            Message::InboxList(messages) => {
                let mails: Vec<pes_world::model::Mail> = messages
                    .iter()
                    .map(|m| pes_world::model::Mail {
                        id: pes_world::ids::MailId(0),
                        from: m.from,
                        from_name: m.from_name.clone(),
                        to: pes_world::ids::ProfileId(0),
                        to_name: pes_world::model::Name::new(""),
                        subject: m.subject.clone(),
                        body: m.body.clone(),
                        sent_at: m.sent_at,
                        read: false,
                    })
                    .collect();
                crate::mail::pes5::write_list(out, &mails);
            }
            // PES5's own record, READ from its parser; see
            // `pes5::search_hit_record`.
            Message::PlayerSearchResults(found) => {
                out.push(0x4601, &status_body(STATUS_OK));
                for chunk in found.chunks(pes5::SEARCH_HITS_PER_PACKET) {
                    out.push(
                        0x4602,
                        &chunk
                            .iter()
                            .flat_map(pes5::search_hit_record)
                            .collect::<Vec<u8>>(),
                    );
                }
                out.push(0x4603, &status_body(STATUS_OK));
            }
            Message::FriendList(entries) => {
                out.push(ids::FRIEND_LIST_BEGIN, &status_body(STATUS_OK));
                let rows: Vec<Vec<u8>> = entries
                    .iter()
                    .take(pes5::FRIEND_ROWS_MAX)
                    .map(pes5::friend_status_row)
                    .collect();
                for chunk in rows.chunks(pes5::FRIEND_ROWS_PER_PACKET) {
                    out.push(ids::FRIEND_LIST_ENTRY, &chunk.concat());
                }
                out.push(ids::FRIEND_LIST_END, &status_body(STATUS_OK));
            }

            // Anything else has no PES5 rendering yet. Silence here is the one
            // place it is acceptable: the World produces messages for both
            // dialects and a message this one has no packet for is not a gap in
            // the dispatch table.
            _ => {}
        }
    }

    fn handle_directly(&self, packet: &Packet, out: &mut PacketBuf) -> bool {
        // PES5 and PES6 answer both of these the same way (observed for the
        // heartbeat). A dialect that answered them differently would be
        // diverging from shared behaviour, not from a PES5 one.
        //
        // Found by the polyglot test: this profile had neither, so a PES5
        // heartbeat fell through to the unhandled-packet seam and came back as a
        // four-byte status on `0x0006` where the client expects its own bytes
        // echoed on `0x0005`.
        if packet.id == ids::HEARTBEAT {
            out.push(ids::HEARTBEAT, &packet.body);
            return true;
        }
        // The in-match competition reports, the same layouts as PES6's
        // (READ from both clients).
        if crate::compe_reports::handle(packet, out) {
            return true;
        }
        // The same credential check as PES6, on the same bytes (inferred).
        if packet.id == ids::LOGIN_AUTH {
            let (code, pending) = crate::login_decision(
                self.title,
                self.login.as_ref(),
                self.access.as_deref(),
                &packet.body,
                self.source,
            );
            out.push(ids::LOGIN_AUTH_REPLY, &code);
            *self.pending_login.lock().expect("no panic holds this lock") = Some(pending);
            return true;
        }
        // PES5's match history comes from the World (see `parse`); the fixed
        // table's row for it is PES6's empty run.
        if packet.id == ids::MATCH_RESULTS_GET {
            return false;
        }
        // The friend and block list at login comes from the World too.
        if packet.id == ids::MENU_FRIENDS {
            return false;
        }
        if let Some(reply) = crate::login::fixed_reply(packet.id) {
            for (id, body) in reply {
                out.push_with(*id, |b| body.render(b));
            }
            return true;
        }
        false
    }

    fn side_effect(&self, conn: ConnId, packet: &Packet) -> Option<Command> {
        if let Some(command) = crate::compe_reports::command(conn, packet) {
            return Some(command);
        }
        match packet.id {
            // `0x3087` is not here. It was taken as the match record, but the
            // client's code says it opens a blob upload: READ,
            // `0x83e330` (called from `0x478653`) sends `0x3087` (an i32 and
            // the caller's u32), `0x3088` per chunk of up to 0x3fc bytes and
            // an empty `0x3089`, the shape the settings come back in. It is
            // answered from the fixed table and the chunks are stored by
            // `0x3088`'s parse; the match is recorded on `0x4370`.
            ids::LOGIN_AUTH => crate::authenticated(
                conn,
                self.pending_login
                    .lock()
                    .expect("no panic holds this lock")
                    .take(),
            ),
            // The whole lobby hears about a new room, `0x4306` and `0x4222`,
            // **observed** in the PES5 session. The World's
            // creation sends the lobby the creator's `0x4222` and answers the
            // creator, so the room itself is announced after it.
            ids::ROOM_CREATE => Some(Command::AnnounceRoom {
                conn,
                at_ms: crate::monotonic_ms(),
            }),
            // The sent half of the mail list; see `render`.
            ids::INBOX_GET => Some(Command::ListMail {
                conn,
                folder: pes_world::model::MailFolder::Sent,
            }),
            _ => None,
        }
    }

    fn unhandled_reply(&self, key: &RequestKey) -> Option<UnhandledReply> {
        // The same default handler the recorded session has, shared by both dialects:
        // request id plus one, four zero bytes of success.
        Some(UnhandledReply::default_for(key.envelope()))
    }
}

/// Project a room into the PES5 wire shape.
fn room_state_from(detail: &pes_world::model::RoomDetail) -> pes5::RoomState {
    pes5::RoomState {
        id: detail.id.get(),
        name: detail.name.clone(),
        locked: detail.locked,
        // Set by `0x4364`. The recorded session's rooms open at 1 (five
        // minutes) where the World's open at ten; either is a default nobody
        // has chosen yet, and the owner's own setting is what matters.
        match_minutes: detail.match_minutes,
        // Each slot's team is the player's own team field, which the one
        // source never sets, so it is always zero (inferred, docs/pes5-pes6-reference-facts.md, section 5.9), and
        // the captured PES5 session shows zero there after both teams were
        // picked (observed, `corpus/five/session-match.jsonl`).
        slots: detail
            .occupants
            .iter()
            .map(|o| pes5::RoomSlot {
                profile: o.profile.get(),
                team: 0,
            })
            .collect(),
    }
}

/// `0x3042` carrying `code` and an empty record: the parser (`0x83d9e0`) reads
/// the u32 status, then the record, from the same body.
fn profile_select_refusal(code: i32) -> Vec<u8> {
    let mut body = crate::profile_selected_body("");
    body[..4].copy_from_slice(&code.to_be_bytes());
    body
}

/// Reply packet a refused operation is answered on.
///
/// The operations whose request id this dialect reads differently are answered
/// on its own reply ids; everything else on the id PES6's table names, since
/// the request is the same one.
fn reply_packet_for(operation: Operation) -> Option<u16> {
    Some(match operation {
        Operation::Challenge => CHALLENGE_REPLY,
        // A refused answer to a challenge is not sent: `0x4330` is the only
        // reply id, and its parser reads a 16-byte name and a 32-byte room
        // name (READ, `0x83c2e0`), not a status, so four bytes there are
        // garbage (inferred: nothing is the known answer).
        Operation::RespondToChallenge => return None,
        Operation::CancelChallenge => CHALLENGE_CANCEL_REPLY,
        Operation::SelectTeam => TEAM_SELECT_REPLY,
        Operation::SetFavouriteTeam => FAVOURITE_TEAM_SET_REPLY,
        // Observed: a captured PES5 server answers a ready toggle on `0x4361`
        // and broadcasts the state on `0x4362`.
        Operation::SetReady => READY_TOGGLE_REPLY,
        Operation::SetMatchTime => MATCH_TIME_SET_REPLY,
        Operation::ReportGoal => GOAL_SCORED_REPLY,
        Operation::CreateRoom => ROOM_CREATE_REPLY,
        // READ: the client routes `0x4506` and not `0x4505`, and a non-zero
        // status there is its failure.
        Operation::AddFriend => FRIEND_OFFER_RESULT,
        Operation::SelectProfile => PROFILE_SELECT_REPLY,
        // PES5's `0x4110` is the favourite team; it has no comment request,
        // and the client routes no `0x4111`.
        Operation::SetComment => return None,
        other => return crate::reply_packet_for(other),
    })
}
