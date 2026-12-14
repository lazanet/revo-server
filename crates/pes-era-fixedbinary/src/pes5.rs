//! Layouts the PES5 dialect does not share with PES6.
//!
//! Most of the era is common; this file is the difference. Two things drive it:
//! PES5 has no two-a-side and no rating, so its records are narrower, and it has
//! a **challenge** flow where PES6 has a room join.
//!
//! # The challenge flow
//!
//! PES6 lets a player walk into a room. PES5 makes them ask its owner:
//!
//! ```text
//! challenger  0x4320 room id + a ping byte
//!             -> the challenger is put in the room straight away
//!             -> every lobby occupant gets 0x4306 room state and 0x4222 player info
//!             -> the owner gets 0x4322: the challenger's profile and their ping
//! owner       0x4323 one byte, 1 accepts
//!    accept   -> challenger gets 0x4321 success
//!             -> owner gets 0x4330: challenger name and room name
//!    decline  -> the challenger is taken back out of the room
//!             -> every lobby occupant gets the room state and player info again
//!             -> challenger gets 0x4321 failure
//! challenger  0x4325 withdraw
//!             -> owner gets 0x4324, challenger gets 0x4326
//! ```
//!
//! The order matters and is easy to get backwards: the challenger enters the room
//! **before** the owner has agreed, and a decline removes them. So a refused
//! challenge is visible to the whole lobby for as long as it takes the owner to
//! answer.

use crate::write_padded;

/// Room name field, both in a room record and in a challenge acceptance.
pub const ROOM_NAME_LEN: usize = 32;

/// Profile name field in this dialect.
///
/// Sixteen, where PES6 uses forty-eight. The narrower field is the clearest
/// single sign that a PES6 record has been reused by mistake.
pub const PROFILE_NAME_LEN: usize = 16;

/// Bytes before the player slots in a room-state record.
///
/// Room id, a constant 1, the password flag, the name, and the match time.
pub const ROOM_STATE_HEADER_LEN: usize = 4 + 1 + 1 + ROOM_NAME_LEN + 1;

/// Bytes per player slot in a room-state record: id, team, five spare.
pub const ROOM_STATE_SLOT_LEN: usize = 11;

/// Bytes the slot region occupies however many players are in the room.
pub const ROOM_STATE_SLOT_REGION: usize = 48;

/// Total length of a room-state record, `0x4306`, and of a room-list entry,
/// `0x4302`.
///
/// **87 in the recorded session, which builds it inconsistently.** It builds
/// the room record in seven places. Five pad the slot region with `48 - 11n`,
/// where a slot is eleven bytes, which keeps the record 87 bytes whatever the
/// occupancy. Two, both in the challenge flow, pad with `48 - 4n`, which grows
/// it by seven bytes per player. The five whose arithmetic closes are followed
/// (inferred, docs/pes5-pes6-reference-facts.md,
/// section 5.9), and the captured PES5 session carries 87-byte records on both
/// ids (observed, `corpus/five/session-match.jsonl`).
///
/// The `slot_region_is_constant` test is what pins it.
pub const ROOM_STATE_LEN: usize = ROOM_STATE_HEADER_LEN + ROOM_STATE_SLOT_REGION;

/// Offset of the byte the client tests to decide that a room needs a password:
/// the fourth of the four bytes after the two eleven-byte player slots.
///
/// READ from `pes5.exe`: the `0x4302` and `0x4306` parsers (`0x83bc10`,
/// `0x83c480`) store that byte at entry offset `0x2f`, and the challenge
/// confirmation (`0x489d43` through `0x4a60d0`, `0x4a6070`) reads a nonzero
/// there as "ask for a password" before it sends `0x4320`. The flag at wire
/// offset 5, which this server also sets, is stored at entry offset 9 and is
/// not what that test reads.
pub const ROOM_STATE_LOCK_AT: usize = ROOM_STATE_HEADER_LEN + 2 * ROOM_STATE_SLOT_LEN + 3;

/// The constant byte at offset 4 of a room record.
///
/// Always 1 in the recorded session, in all four builders, with no explanation. Copied
/// and not interpreted.
pub const ROOM_STATE_MARKER: u8 = 1;

/// Match time is carried in units of five minutes.
///
/// The recorded session divides by five on the way out and multiplies by five on the
/// way in, so a 30-minute match travels as 6.
pub const MATCH_TIME_UNIT: u8 = 5;

/// One player in a room-state record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RoomSlot {
    pub profile: i32,
    pub team: u16,
}

/// A PES5 room, as `0x4306` and `0x4302` carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomState {
    pub id: i32,
    pub name: String,
    pub locked: bool,
    /// Minutes. Encoded as fifths.
    pub match_minutes: u8,
    pub slots: Vec<RoomSlot>,
}

/// Encode a room-state record, `0x4306`.
pub fn room_state_body(room: &RoomState) -> Vec<u8> {
    let mut out = Vec::with_capacity(ROOM_STATE_LEN);
    write_room_header(&mut out, room);
    for slot in &room.slots {
        out.extend_from_slice(&slot.profile.to_be_bytes());
        out.extend_from_slice(&slot.team.to_be_bytes());
        out.extend_from_slice(&[0; ROOM_STATE_SLOT_LEN - 6]);
    }
    // Pad the slot region to its full width, which is what keeps the record a
    // constant length however many players are in the room.
    out.resize(ROOM_STATE_LEN, 0);
    out[ROOM_STATE_LOCK_AT] = room.locked as u8;
    out
}

/// Encode a room-list entry, `0x4302`.
///
/// The same header, then **four** bytes per player instead of eleven: a list
/// entry carries who is in a room and a room record carries what they are doing
/// there. The two are easy to confuse because they share a prefix and an id
/// three apart. The player region is padded to the same 48 bytes, so an entry
/// is 87 bytes whatever the occupancy (inferred,
/// docs/pes5-pes6-reference-facts.md, section 5.9; observed at 87 bytes with
/// one player in the captured PES5 session).
pub fn room_list_body(room: &RoomState) -> Vec<u8> {
    let mut out = Vec::with_capacity(ROOM_STATE_LEN);
    write_room_header(&mut out, room);
    for slot in room.slots.iter().take(ROOM_STATE_SLOT_REGION / 4) {
        out.extend_from_slice(&slot.profile.to_be_bytes());
    }
    out.resize(ROOM_STATE_LEN, 0);
    out[ROOM_STATE_LOCK_AT] = room.locked as u8;
    out
}

fn write_room_header(out: &mut Vec<u8>, room: &RoomState) {
    out.extend_from_slice(&room.id.to_be_bytes());
    out.push(ROOM_STATE_MARKER);
    out.push(room.locked as u8);
    write_padded(out, &room.name, ROOM_NAME_LEN);
    out.push(room.match_minutes / MATCH_TIME_UNIT);
}

/// Read a room-state record back. For tests and the corpus tooling.
pub fn read_room_state(body: &[u8]) -> Option<RoomState> {
    if body.len() < ROOM_STATE_LEN {
        return None;
    }
    let mut slots = Vec::new();
    let mut at = ROOM_STATE_HEADER_LEN;
    // The client reads two slots and then four flag bytes, one of which is
    // the password flag, so the bytes after the second slot are not a third.
    while at + ROOM_STATE_SLOT_LEN <= ROOM_STATE_LOCK_AT - 3 {
        let profile = i32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
        if profile == 0 {
            break;
        }
        slots.push(RoomSlot {
            profile,
            team: u16::from_be_bytes([body[at + 4], body[at + 5]]),
        });
        at += ROOM_STATE_SLOT_LEN;
    }
    Some(RoomState {
        id: i32::from_be_bytes([body[0], body[1], body[2], body[3]]),
        name: String::from_utf8_lossy(
            body[6..6 + ROOM_NAME_LEN]
                .split(|b| *b == 0)
                .next()
                .unwrap_or(&[]),
        )
        .into_owned(),
        locked: body[5] != 0,
        match_minutes: body[38] * MATCH_TIME_UNIT,
        slots,
    })
}

/// Body of the acceptance a room's owner receives, `0x4330`.
///
/// The challenger's name at sixteen bytes and the room's at thirty-two.
pub const CHALLENGE_ACCEPTED_LEN: usize = PROFILE_NAME_LEN + ROOM_NAME_LEN;

pub fn challenge_accepted_body(challenger: &str, room: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(CHALLENGE_ACCEPTED_LEN);
    write_padded(&mut out, challenger, PROFILE_NAME_LEN);
    write_padded(&mut out, room, ROOM_NAME_LEN);
    out
}

/// Where the challenger's ping sits in a `0x4322` notice.
///
/// The recorded session pads the challenger's profile record out to `0x57` and then
/// appends the ping byte the challenge request carried at offset 20, followed by
/// two zeros.
pub const CHALLENGE_NOTICE_PING_AT: usize = 0x57;
pub const CHALLENGE_NOTICE_LEN: usize = CHALLENGE_NOTICE_PING_AT + 3;

/// Offset of the ping byte in a `0x4320` challenge request.
pub const CHALLENGE_PING_AT: usize = 20;

/// Where the room password sits in a `0x4320` challenge request, and its width.
///
/// READ: the client's sender (`0x83be90`) writes the room id, then sixteen
/// bytes from a caller-supplied buffer, then the ping byte.
pub const CHALLENGE_PASSWORD_AT: usize = 4;
pub const CHALLENGE_PASSWORD_LEN: usize = 16;

/// Parse a challenge request: a room id, a sixteen-byte password field, and
/// a ping byte twenty bytes in. An empty field is no password.
pub fn parse_challenge(body: &[u8]) -> Option<(i32, u8, Option<String>)> {
    if body.len() <= CHALLENGE_PING_AT {
        return None;
    }
    let room = i32::from_be_bytes([body[0], body[1], body[2], body[3]]);
    let field = &body[CHALLENGE_PASSWORD_AT..CHALLENGE_PASSWORD_AT + CHALLENGE_PASSWORD_LEN];
    let password = crate::read_cstr(field, 0);
    let password = (!password.is_empty()).then_some(password);
    Some((room, body[CHALLENGE_PING_AT], password))
}

/// Body the recorded session carries a challenger whose challenge was accepted, `0x4321`.
///
/// Four zero bytes of status, then the byte values 5 through 0x50 in order.
///
/// **That ramp is not a layout anybody worked out.** It is
/// `range(5, 0x51)` written literally in the recorded session, which is what somebody
/// does to see which byte the client reacts to and then never comes back to.
/// It is reproduced because the client is known to accept it, and flagged
/// because the moment anyone learns what those bytes mean this is where the
/// answer goes.
pub fn challenge_accept_reply() -> Vec<u8> {
    let mut out = vec![0u8; 4];
    out.extend((5u8..=0x50).collect::<Vec<u8>>());
    out
}

// --- Room creation ----------------------------------------------------------

/// Width of the room name in a `0x4310` request.
///
/// Thirty-two, half of PES6's sixty-four and the same width the room record
/// carries. **Inferred**: the name is bytes 0..32, and nothing after it is read
/// until the password flag.
pub const CREATE_ROOM_NAME_LEN: usize = ROOM_NAME_LEN;

/// Offset of the password flag in a `0x4310` request.
///
/// Thirty-three, not thirty-two: the handler skips one byte after the name and
/// reads the flag from the next. What byte 32 carries is not established.
/// **Inferred**, same source.
pub const CREATE_ROOM_PASSWORD_FLAG_AT: usize = 33;

/// Where the password starts, and its width. **Inferred**, same source.
pub const CREATE_ROOM_PASSWORD_AT: usize = 34;
pub const CREATE_ROOM_PASSWORD_LEN: usize = 16;

/// Parse a `0x4310` room-creation request: a name, then a password when the
/// flag byte is 1.
///
/// A body that stops before the flag is malformed. A body that sets the flag
/// and stops inside the password field keeps what it carried (inferred:
/// trailing zeros are stripped from whatever the slice holds), so a short password is
/// read short rather than refused.
pub fn parse_create_room(body: &[u8]) -> Option<(String, Option<String>)> {
    if body.len() <= CREATE_ROOM_PASSWORD_FLAG_AT {
        return None;
    }
    let name = crate::read_cstr(&body[..CREATE_ROOM_NAME_LEN], 0);
    let password = (body[CREATE_ROOM_PASSWORD_FLAG_AT] == 1).then(|| {
        let end = body
            .len()
            .min(CREATE_ROOM_PASSWORD_AT + CREATE_ROOM_PASSWORD_LEN);
        crate::read_cstr(&body[..end], CREATE_ROOM_PASSWORD_AT)
    });
    Some((name, password))
}

// --- The player record ------------------------------------------------------

/// Length of a PES5 player record, carried by `0x4212`, `0x4220` and `0x4222`.
///
/// Thirty-one bytes where PES6's is 127: no group fields, no rating, and a
/// sixteen-byte name. **Observed** at this length on all three ids in a session
/// against a recorded PES5 session
/// (not kept in this repository).
pub const PLAYER_RECORD_LEN: usize = 4 + PROFILE_NAME_LEN + 1 + 4 + PLAYER_RECORD_TAIL;

/// Offset of the state byte in a player record.
///
/// **Observed** as 1 on the `0x4222` that follows a room creation or a
/// challenge, and 0 on arrival in the lobby and after a match exit. What else
/// it can hold is not established, so it is written as those two values only.
pub const PLAYER_STATE_AT: usize = 4 + PROFILE_NAME_LEN;

/// Offset of the room id in a player record. **Observed**: it carries the room's
/// own id, the same number the room record opens with.
pub const PLAYER_ROOM_AT: usize = PLAYER_STATE_AT + 1;

/// Trailing bytes of a player record. Zero in every observed record; their
/// meaning is not established.
pub const PLAYER_RECORD_TAIL: usize = 6;

/// Encode a PES5 player record.
///
/// `room` is the room the player is seated in, or `None` in the lobby.
pub fn player_record(profile: i32, name: &str, room: Option<i32>) -> Vec<u8> {
    seating_record(profile, name, room.is_some(), room.unwrap_or(0))
}

/// Encode a PES5 player record with the state byte and the room given apart.
///
/// A player who has just left a room is sent with the state byte 0 and the
/// id of the room they left, not zero: the `0x4222` that follows a match exit
/// in the captured PES5 session carries both (observed,
/// `corpus/five/session-match.jsonl`).
pub fn seating_record(profile: i32, name: &str, seated: bool, room: i32) -> Vec<u8> {
    let mut out = Vec::with_capacity(PLAYER_RECORD_LEN);
    out.extend_from_slice(&profile.to_be_bytes());
    write_padded(&mut out, name, PROFILE_NAME_LEN);
    out.push(u8::from(seated));
    out.extend_from_slice(&room.to_be_bytes());
    out.resize(PLAYER_RECORD_LEN, 0);
    out
}

// --- Profile records ----------------------------------------------------------
//
// Every layout in this section is inferred,
// docs/pes5-pes6-reference-facts.md, section 5, and no PES5 client has read
// any of them from this server.

/// Profile records a `0x3012` list always carries, one per slot.
pub const PROFILE_SLOTS: usize = 3;

/// Bytes per record in a `0x3012` profile list: slot, id, a sixteen-byte
/// name, play time, division, points and games. PES6's is 66, with a
/// 48-byte name and a rating.
pub const PROFILE_RECORD_LEN: usize = 1 + 4 + PROFILE_NAME_LEN + 4 + 1 + 4 + 2;

/// Encode the body of a `0x3012` profile list: a status, then one record per
/// slot, an empty slot being its index followed by zeros. 100 bytes.
///
/// Profiles fill the slots in the order the World lists them, as PES6's list
/// does.
pub fn profile_list_body(profiles: &[pes_world::model::Profile]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + PROFILE_SLOTS * PROFILE_RECORD_LEN);
    out.extend_from_slice(&[0; 4]);
    for slot in 0..PROFILE_SLOTS {
        out.push(slot as u8);
        match profiles.iter().find(|p| p.slot as usize == slot) {
            Some(p) => {
                out.extend_from_slice(&p.id.get().to_be_bytes());
                write_padded(&mut out, p.name.as_str(), PROFILE_NAME_LEN);
                out.extend_from_slice(&p.play_seconds.to_be_bytes());
                out.push(p.fixed_division());
                out.extend_from_slice(&p.fixed_points().to_be_bytes());
                out.extend_from_slice(&p.games.to_be_bytes());
            }
            None => out.extend(std::iter::repeat_n(0u8, PROFILE_RECORD_LEN - 1)),
        }
    }
    out
}

/// Length of the profile detail record `0x4103` carries after its status,
/// and the challenge notice `0x4322` opens with.
pub const PROFILE_DETAIL_LEN: usize = 57;

/// Encode a PES5 profile detail record.
///
/// Id, sixteen-byte name, division, points, then u16 counters: games (wins,
/// losses and draws together), wins, losses, draws, current and best win
/// streak, disconnects, a zero u16, goals scored, a zero u16, goals conceded,
/// favourite team; then favourite player and rank as i32.
///
/// Rank is [`Profile::rank`](pes_world::model::Profile::rank), as in PES6's record: the World
/// ranks players only for the key-value era's reads.
pub fn profile_detail_record(p: &pes_world::model::Profile) -> Vec<u8> {
    let short = |v: u32| v.min(u32::from(u16::MAX)) as u16;
    let s = &p.stats;
    let mut out = Vec::with_capacity(PROFILE_DETAIL_LEN);
    out.extend_from_slice(&p.id.get().to_be_bytes());
    write_padded(&mut out, p.name.as_str(), PROFILE_NAME_LEN);
    out.push(p.fixed_division());
    out.extend_from_slice(&p.fixed_points().to_be_bytes());
    let games = s.won.saturating_add(s.lost).saturating_add(s.drawn);
    for counter in [
        games,
        s.won,
        s.lost,
        s.drawn,
        s.win_streak,
        s.best_win_streak,
    ] {
        out.extend_from_slice(&short(counter).to_be_bytes());
    }
    out.extend_from_slice(&p.disconnects.to_be_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&short(s.goals_for).to_be_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&short(s.goals_against).to_be_bytes());
    out.extend_from_slice(&p.favourite_team.to_be_bytes());
    out.extend_from_slice(&p.favourite_player.to_be_bytes());
    out.extend_from_slice(&(p.rank.min(i32::MAX as u32) as i32).to_be_bytes());
    debug_assert_eq!(out.len(), PROFILE_DETAIL_LEN);
    out
}

/// Encode a `0x4322` challenge notice: the challenger's detail record, zeros
/// to [`CHALLENGE_NOTICE_PING_AT`], the ping the challenge carried, and two
/// zero bytes. The captured PES5 session's notice matches this byte for byte
/// (observed, `corpus/five/session-match.jsonl`).
pub fn challenge_notice_body(challenger: &pes_world::model::Profile, ping: u8) -> Vec<u8> {
    let mut out = profile_detail_record(challenger);
    out.resize(CHALLENGE_NOTICE_PING_AT, 0);
    out.push(ping);
    out.extend_from_slice(&[0, 0]);
    out
}

// --- Match history ------------------------------------------------------------

/// Bytes per match in a `0x3072` history.
pub const MATCH_RESULT_LEN: usize = 46;
/// The most matches a `0x3072` history carries.
pub const MATCH_RESULTS_MAX: usize = 10;
/// Width of the date string in a history record, `YYYY/MM/DD HH:MM:SS`.
pub const MATCH_DATE_LEN: usize = 19;

/// Encode the body of a `0x3072` match history: a status, then up to ten
/// 46-byte records, oldest first.
///
/// A record is a zero byte, the date as `YYYY/MM/DD HH:MM:SS`, the opponent's
/// sixteen-byte name and profile id, the player's goals and the opponent's
/// (one byte each), and the player's team and the opponent's (u16 each). A
/// team the match never reported is `ffff`, this era's mark for no team
/// (chosen). The date is when the World recorded the match, in UTC.
pub fn match_results_body(record: &pes_world::records::PlayerRecord) -> Vec<u8> {
    let mut out = vec![0u8; 4];
    let mut matches: Vec<&pes_world::records::MatchRecord> =
        record.matches.iter().take(MATCH_RESULTS_MAX).collect();
    // The World lists them newest first.
    matches.reverse();
    for m in matches {
        let Some(side) = m.side_of(record.profile) else {
            continue;
        };
        let (own, opponent) = (m.side(side), m.side(side.other()));
        out.push(0);
        write_padded(&mut out, &match_date(m.date), MATCH_DATE_LEN);
        write_padded(&mut out, &opponent.name, PROFILE_NAME_LEN);
        out.extend_from_slice(&opponent.profile.get().to_be_bytes());
        out.push(own.total().min(u32::from(u8::MAX)) as u8);
        out.push(opponent.total().min(u32::from(u8::MAX)) as u8);
        out.extend_from_slice(&own.team.unwrap_or(crate::NO_TEAM).to_be_bytes());
        out.extend_from_slice(&opponent.team.unwrap_or(crate::NO_TEAM).to_be_bytes());
    }
    out
}

/// The same history as [`match_results_body`], one 46-byte record per entry
/// and no status, for a dialect that sends each row on its own packet.
pub fn match_result_rows(record: &pes_world::records::PlayerRecord) -> Vec<Vec<u8>> {
    let body = match_results_body(record);
    body[4..]
        .chunks(MATCH_RESULT_LEN)
        .map(<[u8]>::to_vec)
        .collect()
}

/// `YYYY/MM/DD HH:MM:SS` for a time in Unix seconds, UTC.
pub fn match_date(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    // Howard Hinnant's days-to-civil, for the proleptic Gregorian calendar.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}/{month:02}/{day:02} {:02}:{:02}:{:02}",
        secs / 3_600,
        secs % 3_600 / 60,
        secs % 60
    )
}

// --- Chat -------------------------------------------------------------------

/// Chat scopes as a PES5 client sends them in the first two bytes of `0x4400`.
///
/// **Inferred**: the pair is one of exactly these three values. The room scope differs from PES6's
/// (`0x0108`, see [`crate::ChatScope`]); the other two agree.
pub const CHAT_SCOPE_LOBBY: u16 = 0x0001;
pub const CHAT_SCOPE_PRIVATE: u16 = 0x0002;
pub const CHAT_SCOPE_ROOM: u16 = 0x0102;

/// Bytes before the text in a `0x4402` chat line.
///
/// One scope byte, the four bytes echoed from the request, the sender's profile
/// id and a sixteen-byte name. PES6 carries both scope bytes and a forty-eight
/// byte name, for fifty-eight. **Observed** at this width on a system line from
/// a recorded session running PES5; the per-field reading of a player's line is
/// **inferred** from its chat handler, which builds both the same way.
pub const CHAT_HEADER_LEN: usize = 1 + 4 + 4 + PROFILE_NAME_LEN;

/// Encode a `0x4402` chat line.
///
/// `scope` is the first byte of the scope the request arrived with, which is
/// all that is echoed (inferred): lobby and private lines both go out as 0, a
/// room line as 1.
pub fn chat_body(scope: u8, opaque: [u8; 4], from: i32, name: &str, text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(CHAT_HEADER_LEN + text.len() + 2);
    out.push(scope);
    out.extend_from_slice(&opaque);
    out.extend_from_slice(&from.to_be_bytes());
    write_padded(&mut out, name, PROFILE_NAME_LEN);
    let mut end = text.len().min(crate::CHAT_MAX_TEXT);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    out.extend_from_slice(&text.as_bytes()[..end]);
    out.extend_from_slice(&[0, 0]);
    out
}

// --- Friend status rows (`0x4582`) ---------------------------------------------

/// Bytes of one `0x4582` row. READ, parser `0x83b6f0`: an i32, a u16, a u8,
/// a 32-byte string, a 32-byte string, a u8 and a u8, rows back to back until
/// the packet runs out.
pub const FRIEND_ROW_LEN: usize = 4 + 2 + 1 + 32 + 32 + 1 + 1;

/// Rows the client keeps: READ, `0x83b6f0` stops at 50 (`cmp $0x32`), and
/// `0x4581` clears a 50-row array (`0x83b690`).
pub const FRIEND_ROWS_MAX: usize = 50;

/// Rows per `0x4582` packet: fourteen fill 1022 bytes, inside the 1044-byte
/// body the client's packet buffer holds (READ: body at `+0x24`, length at
/// `+0x438`, `0x846a80`). The split is chosen; the parser carries its count
/// across packets.
pub const FRIEND_ROWS_PER_PACKET: usize = 14;

/// The state byte that makes the client show a friend's first string: READ,
/// `0x4a6f90` copies it to the display only when the byte at `+0x49` is 2.
pub const FRIEND_STATE_SHOWN: u8 = 2;

/// The status byte for a player who is online and in no lobby. READ: the
/// status the client's screens draw (`0x4795c0` for a friend, `0x4796d0` for
/// a search hit) is 4 for state 2, 5 for state 3 and 6 for states 4 and 5.
/// Seen on a retail client (2026-10-06): state 2 reads "Match Lobby" over
/// the lobby's name, state 3 "Network menu".
pub const STATE_NETWORK_MENU: u8 = 3;

/// The status byte the client draws as "Competition" (states 4 and 5 both;
/// seen on a retail client, 2026-10-06), sent while the player's room is
/// playing its match ([`pes_world::model::PlayerLocation::in_match`]). A
/// player seated in a room with no match under way is shown as in its lobby
/// ([`FRIEND_STATE_SHOWN`], CHOSEN). The room name is copied for display
/// whatever the state (READ, `0x4a6f90`, `0x4a7140`).
pub const STATE_COMPETITION: u8 = 4;

/// The id a friend row or search hit names the player's server by. READ:
/// `0x4795c0` and `0x4796d0` show a player as logged out when the u16 is 0
/// and otherwise look it up (`0x490ab0`) among the server list's entries by
/// the u16 at `+0x3e`, which is the entry's last field. Read out of a running
/// client (2026-10-06): this server's main entry carries 2 there, its PES5
/// code (`pes_service_gate::config::ServerRole::code`).
pub const MAIN_SERVER_ID: u16 = 2;

/// Server id, lobby index and state for a player at `at`, or, outside any
/// lobby, in the network menu when `online` and logged out otherwise: what a
/// friend row and a search hit share.
fn whereabouts(at: Option<&pes_world::model::PlayerLocation>, online: bool) -> (u16, u8, u8) {
    match at {
        Some(at) if at.in_match => (MAIN_SERVER_ID, at.lobby_index, STATE_COMPETITION),
        Some(at) => (MAIN_SERVER_ID, at.lobby_index, FRIEND_STATE_SHOWN),
        None if online => (MAIN_SERVER_ID, 0, STATE_NETWORK_MENU),
        None => (0, 0, 0),
    }
}

/// One `0x4582` row: what the client shows beside a friend it already lists.
///
/// The client matches the row to its friend and block lists by the i32 at
/// the front (READ, `0x4a8a18`), so that is the profile id. The u16 is the
/// server id ([`MAIN_SERVER_ID`]; 0 shows "Logout") and the state byte after
/// the strings is the status ([`FRIEND_STATE_SHOWN`], [`STATE_NETWORK_MENU`]). The client shows the first
/// string when the state is [`FRIEND_STATE_SHOWN`] and the second whenever it
/// is not empty (READ, `0x4a6f90`); this server puts the lobby and the room
/// there (inferred, from where the client shows them). The u8 after the u16
/// is the lobby's index (inferred, as in a search hit; the screens' script
/// reads it through `0x477790`), and the last byte goes as zero.
pub fn friend_status_row(entry: &pes_world::model::SocialEntry) -> Vec<u8> {
    let mut row = Vec::with_capacity(FRIEND_ROW_LEN);
    row.extend_from_slice(&entry.profile.get().to_be_bytes());
    let at = entry.location.as_ref().filter(|_| entry.online);
    let (server, lobby_index, state) = whereabouts(at, entry.online);
    row.extend_from_slice(&server.to_be_bytes());
    row.push(lobby_index);
    let (lobby, room) = match at {
        Some(at) => (at.lobby.as_str(), at.room.as_deref().unwrap_or("")),
        None => ("", ""),
    };
    write_padded(&mut row, lobby, 32);
    write_padded(&mut row, room, 32);
    row.push(state);
    row.push(0);
    debug_assert_eq!(row.len(), FRIEND_ROW_LEN);
    row
}

// --- The friend and block list at login (`0x3084`) ------------------------------

/// Bytes of one `0x3084` row. READ, parser `0x83e0b0`: an i32 profile id, a
/// u8, a 16-byte name, rows back to back to the end of the packet.
pub const LOGIN_FRIEND_ROW_LEN: usize = 4 + 1 + 16;

/// Rows the client keeps: `0x83e0b0` stops at 70 (`cmp ebx,0x46`).
pub const LOGIN_FRIEND_ROWS_KEPT: usize = 70;

/// Rows per `0x3084` packet: 48 fill 1008 bytes, inside the 1044-byte body
/// (chosen; the parser carries its count across packets).
pub const LOGIN_FRIEND_ROWS_PER_PACKET: usize = 48;

/// One `0x3084` row. The byte is 0 for a friend and 1 for a blocked player:
/// `0x83e0b0` counts zero and non-zero apart, and the rebuild at `0x493590`
/// files 0 in the friend list and 1 in the block list (READ).
pub fn login_friend_row(entry: &pes_world::model::SocialEntry) -> Vec<u8> {
    let mut row = Vec::with_capacity(LOGIN_FRIEND_ROW_LEN);
    row.extend_from_slice(&entry.profile.get().to_be_bytes());
    row.push(u8::from(entry.blocked));
    write_padded(&mut row, entry.name.as_str(), PROFILE_NAME_LEN);
    debug_assert_eq!(row.len(), LOGIN_FRIEND_ROW_LEN);
    row
}

// --- Player search hits (`0x4602`) ---------------------------------------------

/// Bytes of one PES5 `0x4602` record: READ, parser `0x83b8c0`: an i32, a
/// 16-byte name, a u16, a 32-byte string, a u8, a 32-byte string, a u8 and a
/// u8, records back to back to the end of the packet, a hundred kept.
pub const SEARCH_HIT_LEN: usize = 4 + 16 + 2 + 32 + 1 + 32 + 1 + 1;

/// Records per `0x4602` packet: eleven fill 979 bytes, inside the client's
/// 1044-byte packet body (chosen; the parser carries its count across
/// packets).
pub const SEARCH_HITS_PER_PACKET: usize = 11;

/// One PES5 `0x4602` record. Field order READ (`0x83b8c0`): profile id,
/// name, the server id ([`MAIN_SERVER_ID`], 0 when offline: READ,
/// `0x4796d0` shows "Logout" for 0), the lobby's name, the lobby's index
/// (`0xff` when not in one, inferred from PES6's record), the room's name,
/// the state byte (as on a friend row: the lobby name is copied for display
/// only at [`FRIEND_STATE_SHOWN`], READ `0x4a7140`) and one byte not
/// identified (zero).
pub fn search_hit_record(hit: &pes_world::model::SearchHit) -> Vec<u8> {
    let mut b = Vec::with_capacity(SEARCH_HIT_LEN);
    b.extend_from_slice(&hit.profile.id.get().to_be_bytes());
    write_padded(&mut b, hit.profile.name.as_str(), PROFILE_NAME_LEN);
    let at = hit.location.as_ref();
    // A hit carries a location only for a player in a lobby; one online
    // elsewhere reads as logged out.
    let (server, _, state) = whereabouts(at, false);
    b.extend_from_slice(&server.to_be_bytes());
    write_padded(&mut b, at.map_or("", |l| l.lobby.as_str()), 32);
    b.push(at.map_or(0xff, |l| l.lobby_index));
    write_padded(&mut b, at.and_then(|l| l.room.as_deref()).unwrap_or(""), 32);
    b.push(state);
    b.push(0);
    debug_assert_eq!(b.len(), SEARCH_HIT_LEN);
    b
}

// --- Quick match (`0x4a0x`) -------------------------------------------------

/// Bytes of the `0x4a11` opponent record (READ, parser `0x83d2e0`).
pub const QUICK_OPPONENT_LEN: usize = 138;

/// Encode the body of `0x4a11`: the opponent a quick match search found.
///
/// The widths and order are READ from the parser. Its meaning is INFERRED from
/// the leading fields following [`profile_detail_record`]'s order: a flag,
/// then the opponent's id, name, division, points and seven u16 counters
/// (games, wins, losses, draws, current and best streak, disconnects). The
/// rest, which the client copies into its match state, is zero (CHOSEN): two
/// u32 and a u16, a u32 and a u32, fifteen u16, then a repeat of the name, a
/// 32-byte text field and two bytes.
///
/// `host` tells the receiving client it builds and sends the match settings;
/// the guest waits for them.
pub fn quick_opponent_body(host: bool, p: &pes_world::model::Profile) -> Vec<u8> {
    let short = |v: u32| v.min(u32::from(u16::MAX)) as u16;
    let s = &p.stats;
    let mut out = Vec::with_capacity(QUICK_OPPONENT_LEN);
    out.push(u8::from(host));
    out.extend_from_slice(&p.id.get().to_be_bytes());
    write_padded(&mut out, p.name.as_str(), PROFILE_NAME_LEN);
    out.push(p.fixed_division());
    out.extend_from_slice(&p.fixed_points().to_be_bytes());
    let games = s.won.saturating_add(s.lost).saturating_add(s.drawn);
    for counter in [
        games,
        s.won,
        s.lost,
        s.drawn,
        s.win_streak,
        s.best_win_streak,
    ] {
        out.extend_from_slice(&short(counter).to_be_bytes());
    }
    out.extend_from_slice(&p.disconnects.to_be_bytes());
    out.extend_from_slice(&[0; 4 + 4 + 2 + 4 + 4 + 30]);
    write_padded(&mut out, p.name.as_str(), PROFILE_NAME_LEN);
    out.extend_from_slice(&[0; 32 + 2]);
    debug_assert_eq!(out.len(), QUICK_OPPONENT_LEN);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room() -> RoomState {
        RoomState {
            id: 3,
            name: "TestRoom".into(),
            locked: true,
            match_minutes: 30,
            slots: vec![
                RoomSlot {
                    profile: 7,
                    team: 11,
                },
                RoomSlot {
                    profile: 9,
                    team: 22,
                },
            ],
        }
    }

    #[test]
    fn the_slot_region_is_a_constant_width() {
        // The finding this file exists to record. A room record is 87 bytes with
        // any number of players in it, because the slot region is padded to a
        // fixed 48. Three of the recorded session's four builders pad with `48 - n*4`
        // against an eleven-byte slot, which grows the record by seven bytes per
        // player; only the fourth closes.
        for count in 0..=4 {
            let mut r = room();
            r.slots = (0..count)
                .map(|n| RoomSlot {
                    profile: n + 1,
                    team: 0,
                })
                .collect();
            assert_eq!(room_state_body(&r).len(), ROOM_STATE_LEN, "{count} players");
        }
        assert_eq!(ROOM_STATE_LEN, 87);
    }

    #[test]
    fn a_locked_room_carries_the_flag_the_client_tests() {
        let mut r = room();
        for body in [room_state_body(&r), room_list_body(&r)] {
            assert_eq!(body[ROOM_STATE_LOCK_AT], 1);
        }
        r.locked = false;
        for body in [room_state_body(&r), room_list_body(&r)] {
            assert_eq!(body[ROOM_STATE_LOCK_AT], 0);
        }
        assert_eq!(ROOM_STATE_LOCK_AT, 64);
    }

    #[test]
    fn a_room_record_round_trips() {
        let decoded = read_room_state(&room_state_body(&room())).expect("decodes");
        assert_eq!(decoded.id, 3);
        assert_eq!(decoded.name, "TestRoom");
        assert!(decoded.locked);
        assert_eq!(decoded.match_minutes, 30);
        assert_eq!(decoded.slots, room().slots);
    }

    #[test]
    fn match_time_travels_in_fifths() {
        // A 30-minute match goes out as 6. Sending the minutes directly would
        // give the client a 150-minute match.
        let body = room_state_body(&room());
        assert_eq!(body[38], 6);
        assert_eq!(read_room_state(&body).unwrap().match_minutes, 30);
    }

    #[test]
    fn a_list_entry_is_four_bytes_a_player_and_a_record_is_eleven() {
        // The two share a prefix and their ids are three apart, so confusing
        // them is easy and produces a room list the client reads as garbage.
        let list = room_list_body(&room());
        assert_eq!(
            &list[..ROOM_STATE_HEADER_LEN],
            &room_state_body(&room())[..ROOM_STATE_HEADER_LEN]
        );
        assert_eq!(
            &list[ROOM_STATE_HEADER_LEN..ROOM_STATE_HEADER_LEN + 4],
            &7i32.to_be_bytes()
        );
        assert_eq!(
            &list[ROOM_STATE_HEADER_LEN + 4..ROOM_STATE_HEADER_LEN + 8],
            &9i32.to_be_bytes()
        );
        assert!(list[ROOM_STATE_HEADER_LEN + 8..]
            .iter()
            .enumerate()
            .all(|(n, b)| *b == 0 || ROOM_STATE_HEADER_LEN + 8 + n == ROOM_STATE_LOCK_AT));
    }

    #[test]
    fn a_list_entry_is_padded_to_a_constant_width() {
        for count in 0..=4 {
            let mut r = room();
            r.slots = (0..count)
                .map(|n| RoomSlot {
                    profile: n + 1,
                    team: 0,
                })
                .collect();
            assert_eq!(room_list_body(&r).len(), ROOM_STATE_LEN, "{count} players");
        }
    }

    #[test]
    fn a_name_is_sixteen_bytes_not_forty_eight() {
        // The clearest sign that a PES6 record has been reused by mistake.
        let body = challenge_accepted_body("abcd", "TestRoom");
        assert_eq!(body.len(), CHALLENGE_ACCEPTED_LEN);
        assert_eq!(&body[0..4], b"abcd");
        assert!(body[4..PROFILE_NAME_LEN].iter().all(|b| *b == 0));
        assert_eq!(&body[PROFILE_NAME_LEN..PROFILE_NAME_LEN + 8], b"TestRoom");
    }

    #[test]
    fn an_over_long_name_is_truncated_to_its_field() {
        let body = challenge_accepted_body(&"x".repeat(40), &"y".repeat(60));
        assert_eq!(body.len(), CHALLENGE_ACCEPTED_LEN);
    }

    #[test]
    fn a_challenge_request_carries_a_room_and_a_ping_twenty_bytes_apart() {
        let mut body = vec![0u8; 24];
        body[0..4].copy_from_slice(&42i32.to_be_bytes());
        body[CHALLENGE_PING_AT] = 0x63;
        assert_eq!(parse_challenge(&body), Some((42, 0x63, None)));
        // A body that stops before the ping is malformed, not a default: the
        // ping is echoed back to the owner and a wrong one misreports the
        // connection quality the owner is deciding on.
        assert_eq!(parse_challenge(&body[..CHALLENGE_PING_AT]), None);
    }

    #[test]
    fn a_challenge_request_carries_the_room_password_after_the_room_id() {
        let mut body = vec![0u8; 24];
        body[0..4].copy_from_slice(&42i32.to_be_bytes());
        body[CHALLENGE_PASSWORD_AT..CHALLENGE_PASSWORD_AT + 6].copy_from_slice(b"secret");
        body[CHALLENGE_PING_AT] = 1;
        assert_eq!(
            parse_challenge(&body),
            Some((42, 1, Some("secret".to_string())))
        );
    }

    #[test]
    fn the_acceptance_reply_reproduces_the_captured_byte_ramp() {
        let reply = challenge_accept_reply();
        assert_eq!(&reply[..4], &[0, 0, 0, 0]);
        assert_eq!(reply[4], 5);
        assert_eq!(*reply.last().unwrap(), 0x50);
        assert_eq!(reply.len(), 4 + (0x50 - 5 + 1));
    }

    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn a_lobby_player_record_matches_the_captured_bytes() {
        // `0x4220` on selecting a lobby, from the PES5 session capture.
        let want = hex("00000001 54657374506c61796572000000000000 00 00000000 000000000000");
        assert_eq!(player_record(1, "TestPlayer", None), want);
        assert_eq!(want.len(), PLAYER_RECORD_LEN);
    }

    #[test]
    fn a_seated_player_record_carries_the_state_byte_and_the_room() {
        // `0x4222` after creating room 2, from the same capture.
        let want = hex("00000001 54657374506c61796572000000000000 01 00000002 000000000000");
        assert_eq!(player_record(1, "TestPlayer", Some(2)), want);
    }

    #[test]
    fn a_system_chat_line_matches_the_captured_bytes() {
        let want = hex("00 00000000 00000000 53595354454d00000000000000000000
             446174653a20576564205365702020322030363a32343a323220323032362055544300 00");
        let body = chat_body(0, [0; 4], 0, "SYSTEM", "Date: Wed Sep  2 06:24:22 2026 UTC");
        assert_eq!(body, want);
        assert_eq!(&body[CHAT_HEADER_LEN..CHAT_HEADER_LEN + 4], b"Date");
    }

    #[test]
    fn a_room_name_is_thirty_two_bytes_and_the_flag_is_at_thirty_three() {
        let mut body = vec![0u8; 50];
        body[..8].copy_from_slice(b"TestRoom");
        // Byte 32 is skipped (inferred); a stray value there must not
        // be read as the flag or leak into the name.
        body[32] = 1;
        assert_eq!(parse_create_room(&body), Some(("TestRoom".into(), None)));

        body[CREATE_ROOM_PASSWORD_FLAG_AT] = 1;
        body[CREATE_ROOM_PASSWORD_AT..CREATE_ROOM_PASSWORD_AT + 4].copy_from_slice(b"pass");
        assert_eq!(
            parse_create_room(&body),
            Some(("TestRoom".into(), Some("pass".into())))
        );

        // A name that fills its field is not continued into the byte after it.
        let mut full = vec![b'x'; 34];
        full[33] = 0;
        assert_eq!(
            parse_create_room(&full).unwrap().0.len(),
            CREATE_ROOM_NAME_LEN
        );

        assert_eq!(
            parse_create_room(&body[..CREATE_ROOM_PASSWORD_FLAG_AT]),
            None
        );
    }

    #[test]
    fn the_request_a_captured_pes5_server_accepted_creates_testroom() {
        // The 65-byte body of `0x4310` in the PES5 session capture, which the
        // recorded session answered by creating "TestRoom" with no password.
        let mut body = vec![0u8; 65];
        body[..8].copy_from_slice(b"TestRoom");
        assert_eq!(parse_create_room(&body), Some(("TestRoom".into(), None)));
    }
}
