//! PES 2009's record layouts.
//!
//! PES 2009 speaks PES6's frame and PES6's packet ids. What changed is the size
//! of most data bodies, and this file holds each one. The PES6 encoders are
//! reused wherever the new record is the old one with bytes added, so a field
//! PES6 has verified keeps PES6's code.
//!
//! # Evidence, and its grade
//!
//! Every layout here is read from the canned reply bodies a recorded session
//! sends a PES 2009 client (`docs/coverage.md`). Several of
//! those bodies carry uninitialised memory from a 32-bit Linux process and a
//! 2008 timestamp, so they are inferred to be replays of Konami's own server
//! output. That makes them evidence of what a client **tolerates**, the grade
//! of a recorded session: sizes and offsets are observed, meanings
//! are inferred from PES6. Two retail clients have since read these records
//! from this server through a match (OBSERVED, 2026-10-07; `STATUS.md`, "PES
//! 2009 on two retail clients"), which confirms that they are accepted, not
//! what every field means. Values the replay carries that this project cannot derive from
//! World state are labelled **observed-from-replay** where they are copied and
//! **chosen** where zeros stand in for residue.
//!
//! Request layouts are not covered by that evidence at all: the tool never
//! reads a request. PES 2009 requests are parsed with PES6's parsers, which is
//! **inferred**, except where the client's own sender has been read
//! (`0x4310`, `0x4202`, and `auth.php`'s form) and noted where it is used.

use pes_world::command::Operation;
use pes_world::model::{PeerRecord, Profile, RoomDetail};

use crate::lobby::{self, PlayerInfo, ProfileInfo};
use crate::{
    participate_byte, room_slot_from, room_state_from, write_padded, ParticipationEntry,
    PEER_ADDR_LEN, STATUS_OK,
};

/// The client build a PES 2009 server names in its profile detail and in every
/// room record. Observed-from-replay; **inferred** to be the version a room's
/// players must share.
pub const CLIENT_VERSION: &str = "1.00.02";

/// The UDP port every peer record in the replay names. Observed-from-replay,
/// and used only where a client reported none of its own (**chosen**).
pub const DEFAULT_GAME_PORT: u16 = 5739;

/// The lobby type every lobby in the replay's `0x4201` carries. PES6's
/// ordinary lobby is `0x5f`; the encoding is not mapped for either title.
pub const LOBBY_TYPE: u8 = 0x1f;

// --- The 800-byte table ------------------------------------------------------

/// Slots in the table `0x4101`, `0x4330` and `0x4347` carry.
pub const TEAM_TABLE_SLOTS: usize = 400;
/// Bytes the table occupies.
pub const TEAM_TABLE_LEN: usize = TEAM_TABLE_SLOTS * 2;
/// An unused slot.
pub const TEAM_TABLE_EMPTY: u16 = 0xffff;

/// The table's filled slots, observed-from-replay, identical in `0x4101`,
/// `0x4330` and every `0x4347` the replay sends.
///
/// Four hundred big-endian `u16` slots, of which these 194 hold distinct values
/// between 1 and 1832 and the rest `0xffff`. **Inferred** to be team ids, with
/// `0xffff` for an empty slot the way PES6 marks an unchosen team; what the
/// list selects is unknown. Sent unchanged because nothing here can compute
/// it, and a peer record the client parses at a fixed offset cannot leave it
/// out.
pub const TEAM_TABLE: [u16; 194] = [
    0x0079, 0x000c, 0x0077, 0x0066, 0x006d, 0x0007, 0x0064, 0x006c, 0x0005, 0x0032, 0x0008, 0x0078,
    0x002d, 0x000a, 0x0067, 0x007d, 0x0006, 0x006e, 0x000e, 0x0065, 0x00ac, 0x006a, 0x0011, 0x00b5,
    0x007c, 0x000d, 0x00b3, 0x0109, 0x014d, 0x00c5, 0x0069, 0x007a, 0x010b, 0x00b0, 0x00ad, 0x00ce,
    0x041b, 0x0075, 0x0018, 0x00b1, 0x0071, 0x0023, 0x0028, 0x00b2, 0x00be, 0x006f, 0x000f, 0x0001,
    0x00ee, 0x00bf, 0x0103, 0x001f, 0x001d, 0x0072, 0x008b, 0x0035, 0x0147, 0x006b, 0x00c1, 0x0026,
    0x001c, 0x001a, 0x0073, 0x00c2, 0x0039, 0x00c7, 0x001e, 0x0030, 0x018c, 0x0076, 0x002c, 0x0031,
    0x0190, 0x0074, 0x00f0, 0x0085, 0x00c0, 0x0024, 0x0034, 0x00da, 0x060e, 0x0027, 0x0143, 0x04c2,
    0x0083, 0x016a, 0x000b, 0x00ca, 0x0082, 0x0009, 0x0010, 0x00cd, 0x010a, 0x00c6, 0x001b, 0x0037,
    0x0141, 0x00c8, 0x0012, 0x002f, 0x01a2, 0x00ea, 0x0102, 0x0084, 0x0165, 0x0111, 0x0015, 0x0033,
    0x00d8, 0x0108, 0x010e, 0x0087, 0x0013, 0x002e, 0x0070, 0x00f1, 0x0003, 0x0422, 0x00db, 0x00ba,
    0x0105, 0x00b4, 0x00ae, 0x0086, 0x0107, 0x04d0, 0x008a, 0x00d9, 0x0014, 0x0022, 0x044b, 0x018f,
    0x019f, 0x00f2, 0x0002, 0x00bc, 0x0021, 0x019e, 0x0004, 0x00dd, 0x00ef, 0x04e4, 0x05f8, 0x00ec,
    0x002a, 0x0635, 0x0195, 0x010d, 0x04b3, 0x06d2, 0x0025, 0x00d5, 0x04c0, 0x0199, 0x0140, 0x0104,
    0x048c, 0x00d4, 0x04b7, 0x0173, 0x0017, 0x0038, 0x0016, 0x019d, 0x04bf, 0x00f6, 0x00fa, 0x00f4,
    0x0728, 0x062f, 0x00f5, 0x00fb, 0x06aa, 0x0036, 0x018b, 0x062e, 0x04c7, 0x00ff, 0x04cb, 0x04ad,
    0x0153, 0x016b, 0x00f8, 0x04b5, 0x00fc, 0x00f3, 0x00f7, 0x015d, 0x06c5, 0x015f, 0x0170, 0x0408,
    0x00fd, 0x0407,
];

/// Append the 800-byte table.
pub fn write_team_table(out: &mut Vec<u8>) {
    for slot in 0..TEAM_TABLE_SLOTS {
        let value = TEAM_TABLE.get(slot).copied().unwrap_or(TEAM_TABLE_EMPTY);
        out.extend_from_slice(&value.to_be_bytes());
    }
}

// --- Statuses one byte longer than PES6's -----------------------------------

/// Length of `0x3004` and `0x4321`, observed at five bytes where PES6 has four.
///
/// Whether the fifth byte is a field or residue of the capture is not known.
/// It is sent as zero, which is what the replay carries.
pub const WIDE_STATUS_LEN: usize = 5;

/// A status on one of the two replies PES 2009 widened.
pub fn wide_status(code: i32) -> [u8; WIDE_STATUS_LEN] {
    let c = code.to_be_bytes();
    [c[0], c[1], c[2], c[3], 0]
}

/// Whether a reply id carries [`WIDE_STATUS_LEN`] bytes instead of four.
pub fn is_wide_status(reply: u16) -> bool {
    matches!(
        reply,
        crate::ids::LOGIN_AUTH_REPLY | crate::ids::ROOM_JOIN_REPLY
    )
}

// --- Login service ----------------------------------------------------------

/// Profile slots a PES 2009 account shows: one, where PES6 shows three.
pub const PROFILE_SLOTS: usize = 1;

/// Length of a `0x3012` profile list: a status and one 66-byte PES6 record.
pub const PROFILE_LIST_LEN: usize = 4 + PROFILE_SLOTS * crate::PROFILE_RECORD_LEN;

/// Encode `0x3012`.
///
/// Only the account's slot-0 profile is shown. The client names a profile by
/// slot elsewhere (`0x4100`), so showing a profile from another slot in the
/// only position the client has would make it select an empty slot.
pub fn profile_list_body(profiles: &[Profile]) -> Vec<u8> {
    let mut out = Vec::with_capacity(PROFILE_LIST_LEN);
    out.extend_from_slice(&crate::status_body(STATUS_OK));
    crate::write_profile_record(&mut out, 0, profiles.iter().find(|p| p.slot == 0));
    out
}

/// Length of a `0x3042` profile-selected reply, the same as PES6's.
pub const PROFILE_SELECTED_LEN: usize = crate::PROFILE_SELECTED_LEN;

/// Encode `0x3042`.
///
/// **Inferred** layout: a status, then the profile-detail record from its name
/// onwards, without the profile id. The replay's non-zero bytes sit exactly
/// four bytes before the same run in its `0x4103`, where they fall on PES6's
/// division, rating, record, disconnect and goals fields. The domain message
/// carries only the name, so everything after it is zero (**chosen**, and what
/// PES6's reply sends). The name field is 48 bytes wide on that reading, where
/// PES6's encoder writes 16; names are 16 at most, so the bytes are the same.
pub fn profile_selected_body(name: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(PROFILE_SELECTED_LEN);
    out.extend_from_slice(&crate::status_body(STATUS_OK));
    write_padded(&mut out, name, lobby::NAME_LEN);
    out.resize(PROFILE_SELECTED_LEN, 0);
    out
}

// --- Network menu -----------------------------------------------------------

/// Length of `0x4101`.
pub const PROFILE_CONFIRM_LEN: usize = 929;

/// What follows the table in `0x4101`, observed-from-replay.
///
/// `00 00 00 00 08`, zeros, then a run of big-endian values: 60, 1 000 000,
/// 100, 500, 150, 1, 4, 6, 8, 2000, 1, 300, 783, 3661, 100 000, 100 001.
/// Field boundaries in that run are a best reading and nothing establishes
/// what any of them mean. Copied rather than interpreted, the way PES6's
/// thirty-three-byte tail of the same reply is.
pub const PROFILE_CONFIRM_TAIL: [u8; 121] = [
    0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3c, 0x00, 0x0f,
    0x42, 0x40, 0x00, 0x00, 0x00, 0x64, 0x00, 0x01, 0xf4, 0x00, 0x00, 0x00, 0x00, 0x96, 0x00, 0x00,
    0x00, 0x01, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00,
    0x07, 0xd0, 0x01, 0x00, 0x00, 0x01, 0x2c, 0x00, 0x00, 0x03, 0x0f, 0x00, 0x00, 0x0e, 0x4d, 0x00,
    0x00, 0x01, 0x86, 0xa0, 0x00, 0x01, 0x86, 0xa1, 0x00,
];

/// Encode `0x4101`: a status, the profile id, the table, then the tail.
///
/// PES6's reply is the same status and id followed by a 33-byte constant.
pub fn profile_confirm_body(profile: &Profile) -> Vec<u8> {
    let mut out = Vec::with_capacity(PROFILE_CONFIRM_LEN);
    out.extend_from_slice(&crate::status_body(STATUS_OK));
    out.extend_from_slice(&profile.id.get().to_be_bytes());
    write_team_table(&mut out);
    out.extend_from_slice(&PROFILE_CONFIRM_TAIL);
    debug_assert_eq!(out.len(), PROFILE_CONFIRM_LEN);
    out
}

/// Length of `0x4103`.
pub const PROFILE_DETAIL_LEN: usize = 526;

/// Bytes PES 2009 adds after PES6's 422-byte profile detail.
pub const PROFILE_DETAIL_TAIL_LEN: usize = PROFILE_DETAIL_LEN - 4 - lobby::PROFILE_INFO_LEN;

/// Encode `0x4103`.
///
/// The first 422 bytes are PES6's status and profile detail, field for field:
/// the replay's non-zero bytes land on PES6's division, rating, matches,
/// losses, disconnects, goals conceded and first recent team, and the four
/// recent-team slots after it read `0xffff` as PES6 marks them. They are
/// filled from the profile.
///
/// The 104 bytes after that are PES 2009's own. The first 28 (422..450) are
/// the profile card the player set on `0x4120`, field for field (READ: the
/// client's `0x4103` reader, `pes2009.exe` 0xd06c40, reads `u32, u16, u8, u8,
/// u8, u16, u16, u16, u32, u8, u32, u32` there, and its `0x4120` builder,
/// 0xd09330, writes the same run); see [`PROFILE_CARD_LEN`]. A profile that
/// never sent one gets the replay's card, `30 00 00 00 01 00 00 0f e8 4e` at
/// 432 (observed-from-replay; a retail client shows it as favourite team
/// Ireland, favourite player Victor Valdes and location Paraguay, OBSERVED
/// 2026-10-07). The rest is observed-from-replay as well: `30` at 467, ten
/// `ff` at 492 and [`CLIENT_VERSION`] at 510. What those mean is not known.
pub fn profile_detail_body(profile: &Profile) -> Vec<u8> {
    let mut out = Vec::with_capacity(PROFILE_DETAIL_LEN);
    out.extend_from_slice(&crate::status_body(STATUS_OK));
    out.extend_from_slice(&lobby::profile_info_body(&profile_info(profile)));
    let base = out.len();
    out.resize(PROFILE_DETAIL_LEN, 0);
    let mut put = |at: usize, bytes: &[u8]| out[at..at + bytes.len()].copy_from_slice(bytes);
    if profile.card.is_empty() {
        put(
            432,
            &[0x30, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x0f, 0xe8, 0x4e],
        );
    } else {
        put(
            PROFILE_CARD_AT,
            &profile.card[..profile.card.len().min(PROFILE_CARD_LEN)],
        );
    }
    put(467, &[0x30]);
    put(492, &[0xff; 10]);
    put(510, CLIENT_VERSION.as_bytes());
    debug_assert_eq!(base, 422);
    out
}

/// Where the profile card sits in `0x4103`.
pub const PROFILE_CARD_AT: usize = 422;
/// Length of the profile card: the fixed part of `0x4120` (READ, see
/// [`profile_detail_body`]).
pub const PROFILE_CARD_LEN: usize = 28;

/// `0x4120`, the player's own profile card.
pub const PROFILE_CARD_SET: u16 = 0x4120;

/// Parse `0x4120`: the 28-byte card, then the profile comment as a
/// NUL-terminated string (READ: `pes2009.exe` 0xd09330 writes the card's
/// fields, then a string with its terminator). The comment lands where the
/// profile detail carries PES6's comment, at 138. A body too short for the
/// card is refused.
pub fn parse_profile_card(body: &[u8]) -> Option<(Vec<u8>, String)> {
    let card = body.get(..PROFILE_CARD_LEN)?.to_vec();
    let comment = body[PROFILE_CARD_LEN..]
        .split(|b| *b == 0)
        .next()
        .unwrap_or(&[]);
    Some((card, String::from_utf8_lossy(comment).into_owned()))
}

pub(crate) fn profile_info(profile: &Profile) -> ProfileInfo {
    ProfileInfo {
        rating: rating(profile),
        ..crate::profile_info_from(profile)
    }
}

/// The rating a PES 2009 record shows: the profile's, or for a player with no
/// rated match the World's start (`pes_world::standings::START_RATING`). The
/// replay's two players sit at 500 and 486, where a PES6 capture shows zero
/// for a new player, so this title is given the start and PES6 is not.
pub(crate) fn rating(profile: &Profile) -> u16 {
    if profile.rating == 0 {
        pes_world::standings::START_RATING.min(u32::from(u16::MAX)) as u16
    } else {
        profile.rating
    }
}

// --- Lobby ------------------------------------------------------------------

/// Length of a player record: PES6's 127 bytes and 56 of PES 2009's own.
pub const PLAYER_RECORD_LEN: usize = 183;

/// Offset of the one byte in the 56-byte tail the replay ever sets.
pub const PLAYER_TAIL_MARK_AT: usize = 171;

/// That byte's value, observed-from-replay.
///
/// `0x3c` in every copy of the first player's record and `0x42` in the
/// second's, so it is a per-player value; which one is not known. Every player
/// is sent the first player's value.
pub const PLAYER_TAIL_MARK: u8 = 0x3c;

/// Records per `0x4212` packet.
///
/// **Chosen.** The replay puts both of its players' records in one `0x4212`,
/// where PES6 sends one per packet, so the client reads several. It splits its
/// eleven 167-byte web-list records six and five, which is what a limit near
/// 1024 bytes per body produces, and five 183-byte records fit under it.
pub const PLAYERS_PER_PACKET: usize = 5;

/// Project a profile into a PES 2009 player record's PES6 part.
///
/// PES6's projection zeroes the rating because a captured PES6 server does.
/// The PES 2009 replay carries one (500 and 486), so this one sends it; see
/// [`rating`].
pub fn player_info(profile: &Profile, room: i32) -> PlayerInfo {
    PlayerInfo {
        rating: rating(profile),
        room,
        ..crate::player_info_from(profile)
    }
}

/// Encode a 183-byte player record, for `0x4212`, `0x4220` and `0x4222`.
pub fn player_record(info: &PlayerInfo) -> Vec<u8> {
    let mut out = lobby::player_info_body(info);
    out.resize(PLAYER_RECORD_LEN, 0);
    out[PLAYER_TAIL_MARK_AT] = PLAYER_TAIL_MARK;
    out
}

// --- Rooms ------------------------------------------------------------------

/// Length of a room record, in `0x4302` and `0x4306`.
pub const ROOM_RECORD_LEN: usize = 324;
/// Slots a room record carries: eight, where PES6's carries four.
pub const ROOM_SLOTS: usize = 8;
/// Offset of the first slot. PES6's is 71.
pub const ROOM_SLOTS_AT: usize = 135;
/// Offset of the room's settings bytes.
pub const ROOM_SETTINGS_AT: usize = 235;
/// The settings bytes every room record in the replay carries,
/// observed-from-replay. Meaning unknown.
pub const ROOM_SETTINGS: [u8; 3] = [0x04, 0x01, 0x03];
/// Offset of the room's seven option bytes, 232..239, which the client reads
/// one byte at a time after the away team's goals and one skipped byte
/// (READ: `pes2009.exe` 0xd0a1d0).
pub const ROOM_OPTIONS_AT: usize = 232;

/// Bytes the client appends to `0x4310` after the name and password: six
/// option bytes at 144..150 (READ: `pes2009.exe` 0xd25fe0 writes a 128-byte
/// name, a 16-byte password and six bytes).
pub const CREATE_OPTIONS_AT: usize = 144;
/// How many.
pub const CREATE_OPTIONS_LEN: usize = 6;

/// Parse `0x4310`: a 128-byte name, a 16-byte password (empty for an open
/// room) and the option bytes (READ, see [`CREATE_OPTIONS_AT`]). PES6's
/// layout has a 64-byte name and a flag byte, which reads a PES 2009 room's
/// password as part of its name.
pub fn parse_create_room(body: &[u8]) -> Option<(String, Option<String>)> {
    if body.len() < CREATE_OPTIONS_AT {
        return None;
    }
    let text = |bytes: &[u8]| {
        String::from_utf8_lossy(bytes.split(|b| *b == 0).next().unwrap_or(&[])).into_owned()
    };
    let name = text(&body[..128]);
    let password = Some(text(&body[128..CREATE_OPTIONS_AT])).filter(|p| !p.is_empty());
    Some((name, password))
}

/// The position of the match type among the creator's six option bytes
/// (READ: 0xd3b950 passes 0 or 1 there).
pub const CREATE_MATCH_TYPE_AT: usize = 5;

/// The match type of a Friendly Match room: OBSERVED 2026-10-07, a room
/// created as Ranking Match sent `00 02 00 02 00 00` and one created as
/// Friendly Match `00 03 00 04 00 01`.
pub const MATCH_TYPE_FRIENDLY: u8 = 1;

/// The seven record bytes from the six the creator sent.
///
/// What is READ: the client keeps record byte 236 as the room's match type,
/// which it treats as valid only when it is 0 or 1 (`pes2009.exe` 0xd026a0,
/// used by the room search and the lobby's player statuses), and the
/// creator's sixth byte is that match type (0xd3b950 passes 0 or 1 there).
/// Byte 235 is the room's capacity and 237 its team category (**inferred**:
/// the creator's fourth byte is a player count of 2 to 4 and the second a
/// team category code, and the replay's record carries 4 and 3 in those
/// places). The remaining three go to 232, 233 and 238 in the order they
/// come (**chosen**: nothing read places them). With nothing from the
/// creator the replay's `04 01 03` is used, as before.
pub fn room_options(sent: &[u8]) -> [u8; 7] {
    if sent.len() < CREATE_OPTIONS_LEN {
        let mut out = [0u8; 7];
        out[3..6].copy_from_slice(&ROOM_SETTINGS);
        return out;
    }
    [sent[0], sent[2], 0, sent[3], sent[5], sent[1], sent[4]]
}

/// Offset of [`CLIENT_VERSION`] in a room record.
pub const ROOM_VERSION_AT: usize = 307;

/// Encode a 324-byte room record from the World's view of the room.
///
/// PES6's fields in PES6's order, with three differences:
///
/// - 64 bytes between the name and the clock (70..134) that PES6 does not
///   have, zero in the replay (**inferred** to be a 64-byte field; sent as
///   zeros, **chosen**). The clock is put at 134, the byte before the slots,
///   which is where PES6 has it relative to them.
/// - eight 10-byte slots from 135, each PES6's slot.
/// - a tail after the away goals: PES6's padding byte and lock flag (229,
///   230), four zero bytes, [`ROOM_SETTINGS`] at 235 and [`CLIENT_VERSION`]
///   at 307. The lock flag's position is **inferred** from PES6's order; the
///   replay's rooms are all unlocked, so it does not show one.
///
/// The team and goal fields between 215 and 229 are read from `0xffff`
/// markers and zero runs in the replay.
pub fn room_record(detail: &RoomDetail) -> Vec<u8> {
    let state = room_state_from(detail);
    let mut out = Vec::with_capacity(ROOM_RECORD_LEN);
    out.extend_from_slice(&state.room_id.to_be_bytes());
    out.push(state.phase);
    out.push(state.match_state);
    write_padded(&mut out, &state.name, crate::ROOM_NAME_LEN);
    out.resize(ROOM_SLOTS_AT - 1, 0);
    out.push(state.clock);
    for i in 0..ROOM_SLOTS {
        let slot = detail
            .occupants
            .get(i)
            .map(room_slot_from)
            .unwrap_or_default();
        out.extend_from_slice(&slot.profile.to_be_bytes());
        out.push(slot.is_owner as u8);
        out.push(slot.is_match_starter as u8);
        out.push(slot.side);
        out.push(slot.spectator as u8);
        out.push(slot.position);
        out.push(slot.participate);
    }
    out.extend_from_slice(&state.home_team.unwrap_or(crate::NO_TEAM).to_be_bytes());
    out.extend_from_slice(&state.home_goals.0);
    out.extend_from_slice(&state.away_team.unwrap_or(crate::NO_TEAM).to_be_bytes());
    out.extend_from_slice(&state.away_goals.0);
    out.push(0);
    out.push(state.locked as u8);
    out.resize(ROOM_OPTIONS_AT, 0);
    out.extend_from_slice(&room_options(&detail.client_options));
    out.resize(ROOM_VERSION_AT, 0);
    out.extend_from_slice(CLIENT_VERSION.as_bytes());
    out.resize(ROOM_RECORD_LEN, 0);
    out
}

// --- Peer records -----------------------------------------------------------

/// Length of a `0x4347` peer record.
pub const PEER_RECORD_LEN: usize = 851;
/// Length of a `0x4330` arrival notice.
pub const PEER_NOTIFY_LEN: usize = 847;
/// Zero bytes after a `0x4347` record's participation byte, which `0x4330`
/// does not have. Observed.
pub const PEER_RECORD_TRAILER: usize = 8;

/// Write the table, then PES6's address block.
///
/// Primary address and port, secondary address and port, the profile id, two
/// bytes, and the participation byte. The two bytes read `00 00` in the
/// replay's owner record and `01 01` in its joiner record; PES6 sends zero and
/// nothing establishes what they carry, so zero is sent (**chosen**).
fn write_peer_block(out: &mut Vec<u8>, peer: &PeerRecord) {
    write_team_table(out);
    write_padded(out, &peer.addresses.primary.addr, PEER_ADDR_LEN);
    out.extend_from_slice(&peer.addresses.primary.port.to_be_bytes());
    write_padded(out, &peer.addresses.secondary.addr, PEER_ADDR_LEN);
    out.extend_from_slice(&peer.addresses.secondary.port.to_be_bytes());
    out.extend_from_slice(&peer.profile.get().to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.push(participate_byte(peer.participant_slot));
}

/// Encode `0x4347`: the table where PES6 has 32 bytes of padding, the address
/// block, and eight zero bytes.
pub fn peer_record_body(peer: &PeerRecord) -> Vec<u8> {
    let mut out = Vec::with_capacity(PEER_RECORD_LEN);
    write_peer_block(&mut out, peer);
    out.resize(PEER_RECORD_LEN, 0);
    out
}

/// Encode `0x4330`: four zero bytes, the table, and the address block. PES6's
/// `0x4330` is likewise four bytes longer in front than its `0x4347`.
pub fn peer_notify_body(peer: &PeerRecord) -> Vec<u8> {
    let mut out = Vec::with_capacity(PEER_NOTIFY_LEN);
    out.extend_from_slice(&[0; 4]);
    write_peer_block(&mut out, peer);
    debug_assert_eq!(out.len(), PEER_NOTIFY_LEN);
    out
}

// --- Match ------------------------------------------------------------------

/// Participant entries in a PES 2009 `0x4384` points table.
pub const MATCH_POINTS_ENTRIES: usize = 8;
/// Bytes per entry.
pub const MATCH_POINTS_ENTRY_LEN: usize = 21;
/// Length of a `0x4384` points table: a status and eight entries.
pub const MATCH_POINTS_LEN: usize = 4 + MATCH_POINTS_ENTRIES * MATCH_POINTS_ENTRY_LEN;

/// Encode `0x4384`, what the match did to each participant.
///
/// READ (`pes2009.exe` 0xd06a40, the reader behind the parser at 0xd1ca30): a
/// status, then eight entries of `u32` profile id, `u16`, `u32`, `u16`,
/// `u16`, one byte and six bytes. PES6's 22-byte entry is profile id, points
/// added, points total, four unnamed `u16`, rating after and rating before;
/// PES 2009 drops the four and adds the seven bytes. The client keeps the two
/// `u16` after the total as a pair per side and files the second of them
/// first (READ, 0xd18c80), so they are taken as rating after then rating
/// before, PES6's order (**inferred**). The single byte is kept for the first
/// two entries only and the six bytes switch on per-player unlocks (READ,
/// 0xd18e89); both are sent as zero (**chosen**).
pub fn match_points_body(
    participants: &[pes_world::ids::ProfileId],
    lines: &[pes_world::standings::ResultLine],
) -> Vec<u8> {
    points_table(
        participants,
        lines,
        MATCH_POINTS_ENTRIES,
        MATCH_POINTS_ENTRY_LEN,
    )
}

/// Participant entries in a PES 2009 `0x60d1`, the quick match's table.
pub const QUICK_POINTS_ENTRIES: usize = 4;
/// Bytes per `0x60d1` entry.
pub const QUICK_POINTS_ENTRY_LEN: usize = 22;
/// Length of `0x60d1`.
pub const QUICK_POINTS_LEN: usize = 4 + QUICK_POINTS_ENTRIES * QUICK_POINTS_ENTRY_LEN;

/// Encode `0x60d1`: a status and four entries of `u32` profile id, `u16`,
/// `u32`, `u16`, `u16` and eight bytes (READ: `pes2009.exe` 0xd11ee0, behind
/// the parser at 0xd1c890). The fields are given [`match_points_body`]'s
/// meanings (**inferred**: the same run as `0x4384`'s entry with one more
/// byte).
pub fn quick_points_body(
    participants: &[pes_world::ids::ProfileId],
    lines: &[pes_world::standings::ResultLine],
) -> Vec<u8> {
    points_table(
        participants,
        lines,
        QUICK_POINTS_ENTRIES,
        QUICK_POINTS_ENTRY_LEN,
    )
}

pub(crate) fn points_table(
    participants: &[pes_world::ids::ProfileId],
    lines: &[pes_world::standings::ResultLine],
    entries: usize,
    entry_len: usize,
) -> Vec<u8> {
    let short = |v: u32| v.min(u32::from(u16::MAX)) as u16;
    let len = 4 + entries * entry_len;
    let mut out = Vec::with_capacity(len);
    out.extend_from_slice(&crate::status_body(STATUS_OK));
    for profile in participants.iter().take(entries) {
        let start = out.len();
        out.extend_from_slice(&profile.get().to_be_bytes());
        if let Some(line) = lines.iter().find(|l| l.profile == *profile) {
            let after = line.stats.fixed_points();
            let before = crate::before_match(&line.stats, line.progress.points).fixed_points();
            out.extend_from_slice(&short(after.saturating_sub(before)).to_be_bytes());
            out.extend_from_slice(&(after.min(i32::MAX as u32) as i32).to_be_bytes());
            out.extend_from_slice(&short(line.progress.rating_after).to_be_bytes());
            out.extend_from_slice(&short(line.progress.rating_before).to_be_bytes());
        }
        out.resize(start + entry_len, 0);
    }
    out.resize(len, 0);
    out
}

/// Length of `0x4362`.
pub const MATCH_START_LEN: usize = 81;
/// Participant id slots in `0x4362`: `(0x41 - 1) / 4`.
pub const MATCH_START_IDS: usize = 16;
/// Offset of the first per-participant byte run.
pub const MATCH_START_FIRST_RUN_AT: usize = 0x41;
/// Offset of the second.
pub const MATCH_START_SECOND_RUN_AT: usize = 0x49;
/// The value each participant has in the first run, observed-from-replay.
pub const MATCH_START_FIRST_RUN: u8 = 0x3c;
/// The value each participant has in the second run, observed-from-replay.
pub const MATCH_START_SECOND_RUN: u8 = 0x02;

/// Encode `0x4362`.
///
/// PES6's tag byte and participant ids, then two eight-byte runs holding one
/// byte per participant. The replay's two-player start reads `02`, the two
/// profile ids at 1 and 5, zeros, `3c 3c` at 0x41 and `02 02` at 0x49; the
/// reading of 0x41..0x51 as two per-participant runs is **inferred**, and the
/// values are observed-from-replay.
pub fn match_start_body(participants: &[i32]) -> Vec<u8> {
    let mut out = vec![0u8; MATCH_START_LEN];
    out[0] = crate::MATCH_START_TAG;
    for (i, profile) in participants.iter().take(MATCH_START_IDS).enumerate() {
        out[1 + i * 4..5 + i * 4].copy_from_slice(&profile.to_be_bytes());
    }
    for i in 0..participants.len().min(8) {
        out[MATCH_START_FIRST_RUN_AT + i] = MATCH_START_FIRST_RUN;
        out[MATCH_START_SECOND_RUN_AT + i] = MATCH_START_SECOND_RUN;
    }
    out
}

/// Length of `0x4365`: eight of PES6's six-byte entries.
pub const PARTICIPATION_STATUS_LEN: usize = ROOM_SLOTS * crate::PARTICIPATION_SLOT_LEN;

/// Encode `0x4365`.
pub fn participation_status_body(entries: &[ParticipationEntry]) -> Vec<u8> {
    let mut out = Vec::with_capacity(PARTICIPATION_STATUS_LEN);
    for i in 0..ROOM_SLOTS {
        let e = entries.get(i).copied().unwrap_or_default();
        out.extend_from_slice(&e.profile.to_be_bytes());
        out.push(e.position);
        out.push(participate_byte(e.slot));
    }
    out
}

/// Length of `0x4364`.
pub const PARTICIPATE_REPLY_LEN: usize = 8;

/// Encode `0x4364`.
///
/// The replay sends `00 00 00 00 01 00 00 00`. PES6's reply is a status, the
/// requested state and the effective state, which would put a one at 5 for a
/// request that took effect; the replay has a zero there. So this sends the
/// status and the requested state, then three zero bytes, which is the
/// replay's shape; what the last three carry is not known.
pub fn participate_reply_body(requested: bool) -> [u8; PARTICIPATE_REPLY_LEN] {
    let mut out = [0u8; PARTICIPATE_REPLY_LEN];
    out[4] = u8::from(requested);
    out
}

// --- Lobby list -------------------------------------------------------------

/// The most lobbies `0x4201` can carry: the client reads at most ten records
/// and stops early at the end of the body (READ: `pes2009.exe` 0xd20d80, a
/// `u16` count then up to ten PES6 lobby records). Four were listed and
/// entered by two retail clients (OBSERVED, 2026-10-07), so a deployment's
/// own lobby count stands, cut to ten.
pub const MAX_LOBBIES: usize = 10;

// --- Room rename -------------------------------------------------------------

/// Parse `0x434d`, the owner's room management: a 128-byte name, a byte that
/// is nonzero when a password follows, and a 16-byte password (READ:
/// `pes2009.exe` 0xd23db0 writes the name, the flag and the password; 145
/// bytes OBSERVED 2026-10-07). PES6's reader takes a 64-byte name with the
/// flag at 64, which reads a PES 2009 room as having no password and cleared
/// the lock on every rename.
pub fn parse_rename(body: &[u8]) -> Option<(String, Option<String>)> {
    if body.len() < RENAME_FLAG_AT + 1 {
        return None;
    }
    let text = |bytes: &[u8]| {
        String::from_utf8_lossy(bytes.split(|b| *b == 0).next().unwrap_or(&[])).into_owned()
    };
    let name = text(&body[..RENAME_FLAG_AT]);
    let password = (body[RENAME_FLAG_AT] != 0)
        .then(|| text(&body[RENAME_FLAG_AT + 1..body.len().min(RENAME_FLAG_AT + 17)]))
        .filter(|p| !p.is_empty());
    Some((name, password))
}

/// Offset of the password flag in `0x434d`.
pub const RENAME_FLAG_AT: usize = 128;

// --- Match history -----------------------------------------------------------

/// Length of one `0x3072` match record.
///
/// READ (`pes2009.exe` 0xd082c0, called once per record by the `0x3072`
/// parser at 0xd10440): `u32` date, two `u32` profile ids, two 48-byte names,
/// one flag byte per player, the two teams as `u16`, five goal bytes per
/// side, four bytes, two eight-byte fields, three bytes and two `u32`. PES6's
/// record has four player slots and is 341 bytes; read by a PES 2009 client
/// it lost both names and showed its tail as a second match dated 1970
/// (OBSERVED 2026-10-07).
pub const MATCH_RESULT_LEN: usize = 155;

/// Encode a profile's `0x3072` records, newest first, at most
/// [`crate::PES6_MATCH_RESULTS_MAX`] (the parser's own bound, 20, READ).
///
/// The recording player is the first slot and its opponent the second, with
/// PES6's side bit (bit 1) set on the opponent's flag byte (**inferred** from
/// PES6, `crate::pes6_match_result_rows`, where it is what puts one name on
/// each side). Everything after the goals is zero (**chosen**).
pub fn match_result_rows(record: &pes_world::records::PlayerRecord) -> Vec<Vec<u8>> {
    let mut matches: Vec<&pes_world::records::MatchRecord> = record
        .matches
        .iter()
        .take(crate::PES6_MATCH_RESULTS_MAX)
        .collect();
    matches.reverse();
    let mut out = Vec::with_capacity(matches.len());
    for m in matches {
        let Some(side) = m.side_of(record.profile) else {
            continue;
        };
        let (own, opponent) = (m.side(side), m.side(side.other()));
        let mut row = Vec::with_capacity(MATCH_RESULT_LEN);
        row.extend_from_slice(&(u32::try_from(m.date.max(0)).unwrap_or(0)).to_be_bytes());
        row.extend_from_slice(&own.profile.get().to_be_bytes());
        row.extend_from_slice(&opponent.profile.get().to_be_bytes());
        write_padded(&mut row, &own.name, crate::PROFILE_NAME_LEN);
        write_padded(&mut row, &opponent.name, crate::PROFILE_NAME_LEN);
        row.extend_from_slice(&[0, 0b10]);
        row.extend_from_slice(&own.team.unwrap_or(crate::NO_TEAM).to_be_bytes());
        row.extend_from_slice(&opponent.team.unwrap_or(crate::NO_TEAM).to_be_bytes());
        row.extend_from_slice(&own.goals);
        row.extend_from_slice(&opponent.goals);
        row.resize(MATCH_RESULT_LEN, 0);
        out.push(row);
    }
    out
}

// --- Ranking match page ------------------------------------------------------

/// `0x4e20`: a `u32` profile id (the player's own unless the task names one),
/// a mode byte, and two `u32` (READ: builder 0xd0a070). Sent by the Ranking
/// sub-menu (olMenuNetRankSub, update 0xd48ac0).
pub const RANK_PAGE: u16 = 0x4e20;
/// The status answering [`RANK_PAGE`]. The client converts the page it holds
/// when this arrives with a zero status (READ: reply router 0xd1a277 calls
/// 0xd16030), so the records go before it.
pub const RANK_PAGE_STATUS: u16 = 0x4e21;
/// One record of the page. The client appends every record it reads to the
/// page, up to 20 (READ: parser 0xd211d0); a body holds one, because a
/// record is longer than half of the 1024-byte packet body.
pub const RANK_PAGE_RECORD: u16 = 0x4e22;
/// The empty marker that ends the page: the reply router stores the status,
/// sets the screen's done flag (`+0x5fc20`) and converts the page again
/// (READ: 0xd1a6c9).
pub const RANK_PAGE_END: u16 = 0x4e23;
/// Records a page holds (READ: 0xd211d0 and 0xd16030 stop at 20).
pub const RANK_PAGE_MAX: usize = 20;
/// Length of one [`RANK_PAGE_RECORD`] body: a `u32` date, eight `u32` ids,
/// eight 48-byte names, two `u16`, eight slot bytes, twenty bytes (five per
/// side, then ten), eight 8-byte values, eight slot bytes, two `u32` and
/// twenty-seven bytes (READ: 0xd07a60).
pub const RANK_PAGE_RECORD_LEN: usize = 559;

/// The profile id a [`RANK_PAGE`] names, zero meaning the requester's own.
/// `None` for a body without the leading `u32` and the mode byte.
pub fn parse_rank_request(body: &[u8]) -> Option<i32> {
    if body.len() < 5 {
        return None;
    }
    Some(i32::from_be_bytes([body[0], body[1], body[2], body[3]]))
}

/// Encode a profile's [`RANK_PAGE_RECORD`] bodies in the World's order, at
/// most [`RANK_PAGE_MAX`].
///
/// Laid out as the shorter `0x3072` record is (OBSERVED 2026-10-07 for that
/// one): the asked player in the first slot, the opponent in the second with
/// the side bit on its slot byte, both teams, five goal bytes per side.
/// INFERRED from the converter 0xd16030: byte `0x220` is "finished" (it makes
/// the client compute a win or a loss for the viewer) and `0x221` is the
/// number of players on the first side. Every other byte is zero (CHOSEN):
/// what the other slot bytes and the two trailing `u32` mean sits behind
/// script natives that were not read.
pub fn rank_page_records(record: &pes_world::records::PlayerRecord) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for m in record.matches.iter().take(RANK_PAGE_MAX) {
        let Some(side) = m.side_of(record.profile) else {
            continue;
        };
        let (own, opponent) = (m.side(side), m.side(side.other()));
        let mut row = Vec::with_capacity(RANK_PAGE_RECORD_LEN);
        row.extend_from_slice(&(u32::try_from(m.date.max(0)).unwrap_or(0)).to_be_bytes());
        let mut ids = [0i32; 8];
        ids[0] = own.profile.get();
        ids[1] = opponent.profile.get();
        for id in ids {
            row.extend_from_slice(&id.to_be_bytes());
        }
        write_padded(&mut row, &own.name, crate::PROFILE_NAME_LEN);
        write_padded(&mut row, &opponent.name, crate::PROFILE_NAME_LEN);
        row.resize(row.len() + 6 * crate::PROFILE_NAME_LEN, 0);
        row.extend_from_slice(&own.team.unwrap_or(crate::NO_TEAM).to_be_bytes());
        row.extend_from_slice(&opponent.team.unwrap_or(crate::NO_TEAM).to_be_bytes());
        row.extend_from_slice(&[0, 0b10, 0, 0, 0, 0, 0, 0]);
        row.extend_from_slice(&own.goals);
        row.extend_from_slice(&opponent.goals);
        row.resize(row.len() + 10, 0);
        row.resize(row.len() + 64 + 8 + 8, 0);
        row.extend_from_slice(&[1, 1, 0]);
        row.resize(RANK_PAGE_RECORD_LEN, 0);
        out.push(row);
    }
    out
}

/// `0x43f0`, empty: the network message menu's poll (READ: 0xd09cf0).
pub const MESSAGE_POLL: u16 = 0x43f0;
/// The answer to [`MESSAGE_POLL`]: one `u32` the client keeps with a "new"
/// flag its menus poll (READ: 0xd2b935 stores it at session `+0x3b68`).
pub const MESSAGE_POLL_REPLY: u16 = 0x43f1;

/// The `u32` of [`MESSAGE_POLL_REPLY`]: the inbox mails the player has not
/// opened (INFERRED from the menu's name; what the client does with a
/// non-zero value is the thing a client run shows).
pub fn unread_mail(mails: &[pes_world::model::Mail]) -> u32 {
    mails.iter().filter(|m| !m.read).count() as u32
}

// --- Quick match --------------------------------------------------------------

/// Length of `0x6021`: a status, then `u8, u16, u16, u8, u32, u32` (READ:
/// `pes2009.exe` 0xd120f0). PES6's is empty.
pub const QUICK_SEARCH_REPLY_LEN: usize = 18;

/// Encode `0x6021`. The six bytes after the status are the search the client
/// sent on `0x6020` (six bytes, OBSERVED, with the same `u8, u16, u16, u8`
/// shape), echoed (**inferred**: the client keeps them as the match's
/// conditions); the two `u32` are zero (**chosen**).
pub fn quick_search_reply_body(criteria: &[u8]) -> Vec<u8> {
    let mut out = crate::status_body(STATUS_OK).to_vec();
    out.extend_from_slice(&criteria[..criteria.len().min(6)]);
    out.resize(QUICK_SEARCH_REPLY_LEN, 0);
    out
}

/// Length of `0x6022`: a status, then the opponent's primary address and
/// port and secondary address and port (READ: `pes2009.exe` 0xd1bf40 reads a
/// 16-byte string, a `u16`, a 16-byte string and a `u16` after the status).
/// PES6's is four zero bytes.
pub const QUICK_FOUND_LEN: usize = 4 + 2 * (PEER_ADDR_LEN + 2);

/// Encode `0x6022` for the player paired with `opponent`.
pub fn quick_found_body(opponent: &pes_world::model::PeerAddresses) -> Vec<u8> {
    let mut out = crate::status_body(STATUS_OK).to_vec();
    write_padded(&mut out, &opponent.primary.addr, PEER_ADDR_LEN);
    out.extend_from_slice(&opponent.primary.port.to_be_bytes());
    write_padded(&mut out, &opponent.secondary.addr, PEER_ADDR_LEN);
    out.extend_from_slice(&opponent.secondary.port.to_be_bytes());
    out
}

/// Length of a `0x6031` opponent record and of the `0x6033` own record.
///
/// READ (`pes2009.exe` 0xd1bd10): status, `u8` seat, `u32` profile id,
/// 48-byte name, `u8`, `u32`, `u16`, nine `u16`, two `u32`, a 256-byte
/// comment, `u32`, the 16-byte primary address, two `u8`, the primary port,
/// the 16-byte secondary address, its port, the asker's own port and a `u8`.
/// PES6's 502-byte record has a second player and fifteen more `u16`; read by
/// a PES 2009 client its addresses fall inside the comment.
pub const QUICK_RECORD_LEN: usize = 391;

/// Encode one player's quick-match record (`0x6031`, `0x6033`).
///
/// `seat` is nonzero for the player holding the first seat, PES6's meaning
/// (**inferred**). Fields the code followed does not name are zero
/// (**chosen**).
pub fn quick_record_body(
    seat: bool,
    profile: &Profile,
    addresses: &pes_world::model::PeerAddresses,
    own_port: u16,
) -> Vec<u8> {
    let mut out = crate::status_body(STATUS_OK).to_vec();
    out.push(u8::from(seat));
    out.extend_from_slice(&profile.id.get().to_be_bytes());
    write_padded(&mut out, profile.name.as_str(), crate::PROFILE_NAME_LEN);
    out.resize(out.len() + 1 + 4 + 2 + 18 + 8, 0);
    write_padded(&mut out, &profile.comment, 256);
    out.extend_from_slice(&0u32.to_be_bytes());
    write_padded(&mut out, &addresses.primary.addr, PEER_ADDR_LEN);
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&addresses.primary.port.to_be_bytes());
    write_padded(&mut out, &addresses.secondary.addr, PEER_ADDR_LEN);
    out.extend_from_slice(&addresses.secondary.port.to_be_bytes());
    out.extend_from_slice(&own_port.to_be_bytes());
    out.push(0);
    debug_assert_eq!(out.len(), QUICK_RECORD_LEN);
    out
}

/// Encode `0x6032`: a status and the 800-byte table (READ: `pes2009.exe`
/// 0xd1bbe0 reads a status and eighty runs of five `u16`).
pub fn quick_table_body() -> Vec<u8> {
    let mut out = crate::status_body(STATUS_OK).to_vec();
    write_team_table(&mut out);
    out
}

// --- Gate -------------------------------------------------------------------

/// Bytes per `0x2202` web-list record: an index, a 134-byte URL field and a
/// 32-byte field.
pub const WEB_RECORD_LEN: usize = 167;
/// Width of the URL field.
pub const WEB_URL_LEN: usize = 134;
/// Width of the field after it. **Inferred** to hold a hex digest or key.
pub const WEB_DIGEST_LEN: usize = 32;
/// Records per `0x2202` packet: six, then five. Observed.
pub const WEB_RECORDS_PER_PACKET: usize = 6;

/// The eleven URLs the replay's web list names, in its order. Observed.
///
/// The hostnames are Konami's and are left as they are: a client reaches them
/// through its DNS redirect, which is how the replay's own users reached them
/// too.
pub const WEB_URLS: [&str; 11] = [
    "http://pes2009web.winning-eleven.net/pes09pc/web/ranking/pesgetrank.html",
    "http://pes2009web.winning-eleven.net/pes09pc/web/ranking/pesRankingWeek.html",
    "http://pes2009web.winning-eleven.net/pes09pc/web/pc_spec/pc_spec.php",
    "http://pes2009web.winning-eleven.net/pes09pc/web/dlcontents/download.php",
    "http://pes2009web.winning-eleven.net/pes09pc/web/dlcontents/download_desc.php",
    "https://id.konami.net/quick/selectCountry.jsp",
    "https://id.konami.net/login.do",
    "https://pes2009web.winning-eleven.net/pes09pc/web/konamiid/auth.php",
    "http://pes2009web.winning-eleven.net/pes09pc/web/fdvideo/fdvideo.php",
    "http://pes2009web.winning-eleven.net/pes09pc/web/agreement/pc/eula_pes_en.txt",
    "http://pes2009web.winning-eleven.net/pes09pc/web/agreement/pc/eula_konami_en.txt",
];

/// The one complete value the replay has in a record's 32-byte field, on the
/// download list (record 3). Observed-from-replay. Every other record holds
/// zeros or the residue of an earlier value, and is sent zeros (**chosen**).
pub const WEB_DOWNLOAD_DIGEST: &[u8; 32] = b"47c7b270869e4d54507a427a7aae932c";

/// Encode one `0x2202` record.
pub fn web_record(index: u8, url: &str, digest: Option<&[u8; WEB_DIGEST_LEN]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(WEB_RECORD_LEN);
    out.push(index);
    // One byte short of the field so the URL is always terminated.
    write_padded(
        &mut out,
        &url[..url.len().min(WEB_URL_LEN - 1)],
        WEB_URL_LEN,
    );
    match digest {
        Some(d) => out.extend_from_slice(d),
        None => out.extend_from_slice(&[0; WEB_DIGEST_LEN]),
    }
    out
}

/// The `0x2202` bodies, in order.
pub fn web_list_packets() -> Vec<Vec<u8>> {
    let rows: Vec<Vec<u8>> = WEB_URLS
        .iter()
        .enumerate()
        .map(|(i, url)| web_record(i as u8, url, (i == 3).then_some(WEB_DOWNLOAD_DIGEST)))
        .collect();
    crate::groups::chunk_rows(rows, WEB_RECORDS_PER_PACKET)
}

/// The `0x2201` that opens the web list. Observed: a zero status and then
/// `00 00 00 06`, **inferred** to count the first packet's records.
pub const WEB_LIST_BEGIN: [u8; 8] = [0, 0, 0, 0, 0, 0, 0, 6];

/// `0x2300`, which PES6's tables do not have. Answered on `0x2301`.
pub const GATE_2300: u16 = 0x2300;
/// Its reply, observed: `00 00 00 00 01 31`. Meaning unknown; the last two
/// bytes read as ASCII `\x011`.
pub const GATE_2301_BODY: [u8; 6] = [0, 0, 0, 0, 0x01, 0x31];

/// Where `0x3003` carries the CD key, once decrypted.
///
/// READ: the builder (`pes2009.exe` 0xd11570) writes a 32-byte string, a
/// 16-byte digest, two bytes, two more 16-byte digests, the 8-byte constant
/// `PC  1.00`, the 20-character key from the registry, and two 16-byte
/// version strings, 142 bytes, and encrypts them under PES6's Blowfish key.
/// OBSERVED: a retail client's `0x3003` (2026-10-07) decrypts that way, with
/// its own key at 90..110. None of the fields read so far is derived from
/// the Konami ID password, which goes to `auth.php` instead.
pub const LOGIN_CD_KEY: std::ops::Range<usize> = 90..110;

/// The CD key a PES 2009 `0x3003` carries, or `None` for a body too short
/// or not a key.
pub fn login_cd_key(body: &[u8]) -> Option<String> {
    let mut plain = body.get(..body.len() / 8 * 8)?.to_vec();
    pes_proto::crypt::LoginCipher::pes6()
        .ok()?
        .decrypt(&mut plain)
        .ok()?;
    let key = plain.get(LOGIN_CD_KEY)?;
    let key = key.split(|b| *b == 0).next().unwrap_or(&[]);
    (!key.is_empty() && key.iter().all(u8::is_ascii_alphanumeric))
        .then(|| String::from_utf8_lossy(key).into_owned())
}

/// The sixteen-byte digest a PES 2009 `0x3003` carries at 32..48, or `None`
/// for a body too short.
///
/// OBSERVED (2026-11-01, two retail clients): bytes 0..32 are `"1"` and NULs
/// in every login, not the Game ID, and 32..48 is
/// `MD5("1" || the server's 0x3002 reply || the Game ID typed for auth.php)`
/// ([`pes_identity::pes2009_game_login_digest`]). It is the only place the
/// Game ID appears in the packet.
pub fn login_digest(body: &[u8]) -> Option<[u8; 16]> {
    let mut plain = body.get(..body.len() / 8 * 8)?.to_vec();
    pes_proto::crypt::LoginCipher::pes6()
        .ok()?
        .decrypt(&mut plain)
        .ok()?;
    plain.get(32..48)?.try_into().ok()
}

/// The CD key a PES 2008 `0x3003` carries, or `None` for a body too short or
/// not a key.
///
/// OBSERVED (2026-10-25, retail client, registered mode): the login is 96
/// bytes under PES6's Blowfish key and the 20-character key NUL-padded to 32
/// bytes is its first field; a key linked on the panel matched and the same
/// client with no link was refused. A body that does not begin with an
/// alphanumeric run is not read as carrying a key.
pub fn login_cd_key_2008(body: &[u8]) -> Option<String> {
    let mut plain = body.get(..body.len() / 8 * 8)?.to_vec();
    pes_proto::crypt::LoginCipher::pes6()
        .ok()?
        .decrypt(&mut plain)
        .ok()?;
    let key = plain.get(..32)?;
    let key = key.split(|b| *b == 0).next().unwrap_or(&[]);
    (!key.is_empty() && key.iter().all(u8::is_ascii_alphanumeric))
        .then(|| String::from_utf8_lossy(key).into_owned())
}

/// `0x3120`, the last request of the login service. Answered on `0x3121`
/// and `0x3123`; see `Pes2009Profile::handle_directly`.
pub const LOGIN_3120: u16 = 0x3120;

/// `0x4c00`, the player's received room invitations, which PES6's tables do
/// not have. Answered with `0x4c01` (a status), `0x4c02` (the entries) and
/// `0x4c03` (READ: `pes2009.exe` 0xd284b0 routes the three, 0xd1b4d0 reads up
/// to ten entries); the replay sends `0x4c01` and `0x4c03`, four zero bytes
/// each (observed), an empty list.
pub const MENU_4C00: u16 = 0x4c00;

/// `0x4c10`, a list of the same `0x4c11`/`0x4c12`/`0x4c13` shape whose
/// entries are a `u32`, a 48-byte name, a `u32` and a byte (READ: 0xd07990).
/// What it lists is not read; it is answered empty (**chosen**).
pub const INVITE_4C10: u16 = 0x4c10;

/// `0x4c20`, an invitation into the sender's room for the player it names:
/// a 48-byte name and one byte (READ: `pes2009.exe` 0xd09fc0, 49 bytes
/// OBSERVED 2026-10-07).
pub const INVITE_BY_NAME: u16 = 0x4c20;

/// `0x4c30`, two `u32` (READ: 0xd09d50), answered on `0x4c31` with a status
/// (READ: 0xd20970). OBSERVED 2026-10-07: sent when the invitation list is
/// opened, carrying the player's own profile id and zero; taken as the list
/// having been read (**inferred**) and answered with the status alone.
pub const INVITATIONS_READ: u16 = 0x4c30;

/// `0x43c1`, one state byte (READ: `pes2009.exe` 0xd25350 builds it from a
/// value the lobby scene picks among 4, 5, 6 and 10; 0xd23510 sends the quick
/// match's `0x6070` from the same call). It is the room match's twin of
/// `0x6070`. The client has no case for `0x43c2` or any other id near it
/// (READ: message table), so nothing is sent back (**inferred** from the
/// client's silence on the id, no capture).
pub const ROOM_STATE_43C1: u16 = 0x43c1;

/// `0x60c5`, one `u32`, the quick match's twin of the room's `0x437b` lag-out
/// (READ: the facade 0xd3a810 sends `0x437b` from 0xd25230 in a room and
/// `0x60c5` from 0xd25190 in a quick match, from the same four call sites).
/// PES6 reports the same thing on `0x60c0`, which this client never sends.
/// Answered on `0x60c6`, a status (READ: parser 0xd1b690).
pub const QUICK_LAG_OUT: u16 = 0x60c5;
/// The status answering [`QUICK_LAG_OUT`].
pub const QUICK_LAG_OUT_REPLY: u16 = 0x60c6;

/// `0x60c7`, an empty packet the client sends the moment it reads `0x60c4`,
/// and `0x437e` the moment it reads `0x437d` (READ: the reply router's case
/// at 0xd19f66 calls the facade 0xd3a7a0, which picks 0xd24f90 or 0xd25090).
/// This server never sends `0x60c4` or `0x437d`, so it is an acknowledgement
/// of a push that does not happen; the client has no case for `0x60c8`.
pub const QUICK_ACK_60C7: u16 = 0x60c7;

/// `0x6101`, one `u32` (READ: 0xd12520), the quick match's twin of the room's
/// `0x4420` (the facade 0xd37b50 picks 0xd263e0 or 0xd264a0). The client
/// reads no `0x6102`, so the default status has no case; the quick match's
/// one status the client reads in this run of ids is `0x6103` (a `u32`,
/// parser 0xd1fe00), which it is answered with (**inferred**).
pub const QUICK_6101: u16 = 0x6101;
/// The status answering [`QUICK_6101`].
pub const QUICK_6101_REPLY: u16 = 0x6103;

/// `0x6131`, a signed `u32` code and, when it is not zero, a `u32` profile
/// id (READ: 0xd0f710). The client sends it where a peer connection check
/// gives up, with code `-1033` (0xfffffbf7) at every one of the twelve call
/// sites in 0xd321d0 and 0xd338f0. No `0x6132` exists in the client, so it is
/// taken without a reply.
pub const QUICK_PEER_REPORT: u16 = 0x6131;

/// `0x6180`, empty (READ: 0xd12240), the quick match's twin of `0x43f0`
/// (0xd37cb0 sends 0xd22f20's `0x43f0` in a room and this in a quick match,
/// for the network message menu's four call sites); `0x43f0` is answered on `0x43f1` with one `u32`, which the client keeps as a value its
/// menus poll (READ: 0xd2b935 stores it and sets a flag read by 0xd3d710).
/// The client has no `0x6181`, so the quick match's is taken without a reply.
pub const QUICK_6180: u16 = 0x6180;

/// `0x4410`, the in-match demo chat: a byte and eight entries of a `u32` and
/// four raw bytes, 65 bytes (READ: `pes2009.exe` sender; the push's parser is
/// 0xd068c0). Answered on `0x4411` with a status, and pushed to the room's
/// other occupants as `0x4412` with the same body (**inferred** from the
/// push's parser reading the same byte and eight entries).
pub const DEMO_CHAT: u16 = 0x4410;
/// The status answering [`DEMO_CHAT`].
pub const DEMO_CHAT_REPLY: u16 = 0x4411;
/// The push [`DEMO_CHAT`] becomes for the other occupants.
pub const DEMO_CHAT_PUSH: u16 = 0x4412;
/// Length of a [`DEMO_CHAT`] request and of its push: a byte and eight
/// entries of eight bytes.
pub const DEMO_CHAT_LEN: usize = 1 + 8 * 8;

/// `0x4420`, one `u32` (READ), the in-match demo chat's second request.
/// Answered on `0x4421` with a status and pushed to the others as `0x4422`
/// with an empty body (READ: the client's parser for it reads no field).
pub const DEMO_SIGNAL: u16 = 0x4420;
/// The status answering [`DEMO_SIGNAL`].
pub const DEMO_SIGNAL_REPLY: u16 = 0x4421;
/// The push [`DEMO_SIGNAL`] becomes for the other occupants.
pub const DEMO_SIGNAL_PUSH: u16 = 0x4422;
/// Length of a [`DEMO_SIGNAL`] request.
pub const DEMO_SIGNAL_LEN: usize = 4;

/// The reply and push ids for a request that is relayed to the room, with the
/// body the push carries. `None` for any other id or a body of the wrong size,
/// which the profile then neither relays nor refuses (the request is still
/// answered, as the client waits for its status).
pub fn demo_relay_push(request: u16, body: &[u8]) -> Option<(u16, Vec<u8>)> {
    match request {
        DEMO_CHAT if body.len() == DEMO_CHAT_LEN => Some((DEMO_CHAT_PUSH, body.to_vec())),
        DEMO_SIGNAL if body.len() == DEMO_SIGNAL_LEN => Some((DEMO_SIGNAL_PUSH, Vec::new())),
        _ => None,
    }
}

/// The last field of the main service's `0x2003` server-list record, 300 in
/// PES 2009's replayed list (observed). The client keeps it at offset 0x3e of
/// its server entry (READ: `pes2009.exe` 0xd0afb0 parses the record into a
/// 64-byte entry) and compares it with an invitation's server field to decide
/// whether the inviter is on the server it is on.
pub const MAIN_SERVER_TAIL: u16 = 300;

/// Length of one `0x4c02` entry.
///
/// READ (`pes2009.exe` 0xd07880 parses, 0xd1b4d0 lists, 0xd180b0 files the
/// entry as a message, 0xd50190 takes an accepted one): `u32`, a 48-byte
/// name, `u16`, `u32`, `u16`, two bytes, `u32` and two bytes. What the client
/// does with each, READ from the code that follows an accepted invitation:
///
/// - the first `u32` is the room: the lobby scene looks it up in its room
///   list by room id (0xd45730 calls 0xd026a0), and an invitation whose room
///   is not there is dropped with an error;
/// - the name is the inviter's, shown as "From";
/// - the `u16` at 52 is the server, compared with the last field of the
///   server-list entry the client is on (0xd45730, 0xd5f540); a different
///   value sends the client through a server change. [`MAIN_SERVER_TAIL`];
/// - the `u32` at 54 is a profile id the client looks for among the room's
///   occupants (0xd51c60), so the inviter's;
/// - the low byte of the `u16` at 58 is the lobby, compared with the index
///   of the lobby the client is in (0xd5e1e0) and selected when it differs
///   (0xd5e390);
/// - the `u32` at 62 is the time it was sent, shown under the message;
/// - the byte at 66, when not zero, changes the step the client takes after
///   accepting (0xd50190: 15 instead of 9); not followed further.
///
/// The bytes at 60, 61, 66 and 67 are sent as zero (**chosen**).
pub const INVITATION_LEN: usize = 68;

/// Encode one `0x4c02` entry; `lobby_index` is the lobby's position in the
/// client's lobby list.
pub fn invitation_entry(i: &pes_world::command::RoomInvitation, lobby_index: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(INVITATION_LEN);
    out.extend_from_slice(&i.room.get().to_be_bytes());
    write_padded(&mut out, &i.name, crate::PROFILE_NAME_LEN);
    out.extend_from_slice(&MAIN_SERVER_TAIL.to_be_bytes());
    out.extend_from_slice(&i.from.get().to_be_bytes());
    out.extend_from_slice(&lobby_index.to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&(u32::try_from(i.at.max(0)).unwrap_or(0)).to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    debug_assert_eq!(out.len(), INVITATION_LEN);
    out
}

/// Parse `0x4c20`'s name. An empty name is a name nobody has, refused by
/// the World like any other.
pub fn parse_invite_by_name(body: &[u8]) -> Option<String> {
    let name = &body[..crate::PROFILE_NAME_LEN.min(body.len())];
    Some(String::from_utf8_lossy(name.split(|b| *b == 0).next().unwrap_or(&[])).into_owned())
}

/// The operations whose refusal lands on a widened reply. See
/// [`is_wide_status`].
pub fn refusal_is_wide(operation: Operation) -> bool {
    crate::reply_packet_for(operation).is_some_and(is_wide_status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_four_hundred_slots_with_the_observed_head() {
        let mut out = Vec::new();
        write_team_table(&mut out);
        assert_eq!(out.len(), TEAM_TABLE_LEN);
        assert_eq!(&out[..4], &[0x00, 0x79, 0x00, 0x0c]);
        assert_eq!(&out[194 * 2..194 * 2 + 2], &[0xff, 0xff]);
        assert!(out[388..].iter().all(|b| *b == 0xff));
    }

    #[test]
    fn the_web_list_is_six_records_then_five() {
        let packets = web_list_packets();
        assert_eq!(
            packets.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![1002, 835]
        );
        let rec3 = &packets[0][3 * WEB_RECORD_LEN..4 * WEB_RECORD_LEN];
        assert_eq!(rec3[0], 3);
        assert!(rec3[1..].starts_with(
            b"http://pes2009web.winning-eleven.net/pes09pc/web/dlcontents/download.php\0"
        ));
        assert_eq!(&rec3[1 + WEB_URL_LEN..], WEB_DOWNLOAD_DIGEST);
        assert_eq!(packets[1][0], 6, "the second packet starts at index 6");
    }

    #[test]
    fn a_room_record_carries_its_creators_options() {
        assert_eq!(room_options(&[]), [0, 0, 0, 4, 1, 3, 0]);
        // Match type (the sixth byte) lands on 236, which the client reads as
        // 0 or 1; capacity on 235; team category on 237.
        assert_eq!(room_options(&[9, 2, 8, 4, 7, 1]), [9, 8, 0, 4, 1, 2, 7]);
    }

    #[test]
    fn a_create_request_has_a_128_byte_name_and_a_16_byte_password() {
        let mut body = vec![0u8; 150];
        body[..5].copy_from_slice(b"Hello");
        assert_eq!(parse_create_room(&body), Some(("Hello".into(), None)));
        assert_eq!(parse_create_room(&body[..100]), None);
    }

    #[test]
    fn the_demo_chat_push_repeats_the_request_and_the_signal_push_is_empty() {
        let mut chat = vec![7u8];
        for i in 0..8u32 {
            chat.extend_from_slice(&i.to_be_bytes());
            chat.extend_from_slice(&[i as u8, 1, 2, 3]);
        }
        assert_eq!(chat.len(), 65);
        assert_eq!(
            demo_relay_push(DEMO_CHAT, &chat),
            Some((0x4412, chat.clone()))
        );
        assert_eq!(demo_relay_push(DEMO_CHAT, &chat[..64]), None);
        assert_eq!(
            demo_relay_push(DEMO_SIGNAL, &[0, 0, 0, 9]),
            Some((0x4422, vec![]))
        );
        assert_eq!(demo_relay_push(DEMO_SIGNAL, &[0, 0, 9]), None);
        assert_eq!(demo_relay_push(0x4430, &[0, 0, 0, 9]), None);
    }
}
