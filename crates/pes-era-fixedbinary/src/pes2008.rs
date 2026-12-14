//! PES 2008's record layouts, where they differ from PES6's and PES 2009's.
//!
//! Every layout here is READ from a dump of the running client
//! (`PES2008.exe`, the 1.00 release; addresses are virtual). Its replies are read
//! by per-command parsers that call a small set of readers: `u32` at
//! 0x82bed0 and 0x82bde0, `u16` at 0x82be60 and 0x82bf50, `u8` at 0x82bea0
//! and 0x82bf90, and a string of `%esi` bytes at 0x82bda0, with some bytes
//! and words read inline. A record's layout is the run of those calls.
//!
//! Most of what PES 2008 reads is PES6's: the profile list (`0x3012`, three
//! slots), the profile reply (`0x3042`), the lobby list (`0x4201`), the
//! 127-byte player record (`0x4212`, `0x4220`, `0x4222`), the 75-byte peer
//! record (`0x4347`), the match start (`0x4362`, 37 bytes), participation
//! (`0x4365`, four entries) and its reply (`0x4364`, six bytes). What is
//! here is what is not.

use pes_world::model::{Profile, RoomDetail};

use crate::lobby::{self, ProfileInfo};
use crate::{status_body, write_padded, STATUS_OK};

/// `0x2301`, the gate's answer to `0x2300`: a status and the server the
/// client goes to next.
///
/// READ: the parser (0xb037d0) keeps the `u16` at network-state offset
/// 0x34a2, and 0xb18930 dials the server-list entry whose last field equals
/// it, failing with "An error has occurred." when none does (OBSERVED
/// 2026-10-08 with PES 2009's `00 00 00 00 01 31`: 305 is no entry's). The
/// main service's entry carries [`crate::pes2009::MAIN_SERVER_TAIL`], so that
/// is the value (CHOSEN: the lobby service is where the client goes after
/// its login service).
pub fn gate_2301_body() -> [u8; 6] {
    let mut b = [0u8; 6];
    b[4..].copy_from_slice(&crate::pes2009::MAIN_SERVER_TAIL.to_be_bytes());
    b
}

/// The web service's host, the one the client names for its version check
/// (READ: `https://pes2008web.winning-eleven.net/pes7pc_e/chkver/...` in the
/// image).
pub const WEB_HOST: &str = "pes2008web.winning-eleven.net";

/// The ranking board's URL on the web list. The host is [`WEB_HOST`]; the
/// path is CHOSEN, since nothing in the client names it: the client posts to
/// whatever URL the list's type-0 record carries.
pub const RANKING_URL: &str = "http://pes2008web.winning-eleven.net/pes7pc_e/ranking/getrank.html";

/// Records in one `0x2202`, and the width of each URL.
///
/// READ: the parser (0xb03830) reads exactly three records from one packet,
/// each a `u8` type and a 128-byte URL, into the table at network-state
/// offset 0x330c (stride 0x83, type at +0x81). 0xb1c600 returns the first
/// record whose type is 0, and both ranking requests (0x82458c and 0x824680)
/// post to that record's URL.
pub const WEB_RECORDS: usize = 3;
pub const WEB_URL_LEN: usize = 128;

/// `0x2201`, the web list's head: two `u32`s.
///
/// READ: the parser (0xb038f0) reads the first into network-state offset
/// 0x34b8, which the router (0xc24xxx) treats as a failure when non-zero,
/// and the second into 0x349c. The second is CHOSEN as 0: nothing shows what
/// it means, and a 4-byte head, which every earlier run sent, leaves it
/// whatever the packet buffer held.
pub const WEB_LIST_HEAD: [u8; 8] = [0; 8];

/// `0x2202`, the web list: the ranking URL as type 0, then two empty records
/// of types 1 and 2 (CHOSEN, so no second record also reads as type 0).
pub fn web_list_body() -> Vec<u8> {
    let mut out = Vec::with_capacity(WEB_RECORDS * (1 + WEB_URL_LEN));
    for (kind, url) in [(0u8, RANKING_URL), (1, ""), (2, "")] {
        out.push(kind);
        write_padded(&mut out, url, WEB_URL_LEN);
    }
    out
}

/// One `0x4c02` invitation.
pub const INVITATION_LEN: usize = 58;

/// Encode one `0x4c02` entry: PES 2009's first 58 bytes, the room id, the
/// inviter's name in 48 bytes, the server-list tail of the server the room
/// is on, and the inviter's profile id.
///
/// READ: the parser (0xb063d0) reads entries until the body ends, at most
/// ten, each a `u32`, a 48-byte string, a `u16` and a `u32`, into 0xd0-byte
/// slots; PES 2009's 68-byte entries would read every one after the first
/// ten bytes late. Which field is which is INFERRED from PES 2009's entry,
/// whose first 58 bytes have the same shape.
pub fn invitation_entry(i: &pes_world::command::RoomInvitation) -> Vec<u8> {
    let mut out = crate::pes2009::invitation_entry(i, 0);
    out.truncate(INVITATION_LEN);
    out
}

/// `0x4c10`, the request for the list of players the Invite menu offers. It
/// has no body (READ: the sender at 0xb0d52a stores the id and sends).
pub const GAMER_LIST: u16 = 0x4c10;

/// Length of one `0x4c12` record.
///
/// READ (the parser at 0xb06250): a `u32`, a 48-byte name and a `u32`, read
/// until the body ends, at most twenty. The reply router (0xc244a0) takes
/// `0x4c11` (a status; nonzero marks the list unavailable) and copies the
/// parsed list into the menu on it (0xc234e0), ten entries at most, two
/// `u32`s each and the name; `0x4c12` itself has no case in the router and
/// `0x4c13` closes the sequence.
pub const GAMER_RECORD_LEN: usize = 4 + 48 + 4;

/// One `0x4c12` record: the player's profile id, name, and a zero.
///
/// The profile id as the first `u32` and the zero in the second are CHOSEN:
/// the client's code stores both and shows the name, and nothing read says
/// what the second one is.
pub fn gamer_record(profile: &Profile) -> Vec<u8> {
    let mut out = Vec::with_capacity(GAMER_RECORD_LEN);
    out.extend_from_slice(&profile.id.get().to_be_bytes());
    write_padded(&mut out, profile.name.as_str(), lobby::NAME_LEN);
    out.extend_from_slice(&0u32.to_be_bytes());
    debug_assert_eq!(out.len(), GAMER_RECORD_LEN);
    out
}

/// Accepting a room invitation (OBSERVED: sent on "Proceed?" after
/// choosing an invitation under Accept invitation).
pub const INVITATION_ACCEPT: u16 = 0x7150;

/// The answer to [`INVITATION_ACCEPT`]: a status, then the room's record.
///
/// READ: the parser (0xb0a760) reads a `u32` status (0 or 0xfffffe05 goes
/// on), then the fields `0x4302`'s parser reads, in the same order, into a
/// 0xfc-byte room slot, so the body is the status and
/// [`room_list_record`]. Any other status shows "Unable to join the Match
/// Room you were invited to." (OBSERVED with a status alone).
pub const INVITATION_ACCEPT_REPLY: u16 = 0x7151;

/// Bytes after the room name in `0x4310`.
///
/// OBSERVED (2026-10-08): 137-byte bodies, the 128-byte name and nine bytes;
/// READ (the sender around 0xb0f7f9): three bytes, a `u32` and two bytes
/// after the name. There is no password: the create form has "Limit
/// invitations" where PES6 and PES 2009 have one.
pub const CREATE_OPTIONS_LEN: usize = 9;

/// Parse `0x4310`: the room name and the option bytes after it.
pub fn parse_create_room(body: &[u8]) -> Option<(String, Vec<u8>)> {
    if body.len() < ROOM_NAME_LEN {
        return None;
    }
    let name = String::from_utf8_lossy(
        body[..ROOM_NAME_LEN]
            .split(|b| *b == 0)
            .next()
            .unwrap_or(&[]),
    )
    .into_owned();
    let end = body.len().min(ROOM_NAME_LEN + CREATE_OPTIONS_LEN);
    Some((name, body[ROOM_NAME_LEN..end].to_vec()))
}

/// Length of a `0x6031` quick-match opponent record.
pub const QUICK_RECORD_LEN: usize = crate::pes2009::QUICK_RECORD_LEN + QUICK_RECORD_EXTRA;
/// The 32 bytes PES 2008's record has after the primary address.
const QUICK_RECORD_EXTRA: usize = 32;
/// Where they go in PES 2009's record: after the status, seat, profile
/// part, comment, `u32` and the 16-byte primary address.
const QUICK_RECORD_EXTRA_AT: usize = 4 + 1 + 4 + 48 + 1 + 4 + 2 + 18 + 8 + 256 + 4 + 16;

/// Encode `0x6031`, the paired opponent.
///
/// READ (0xb06b20): PES 2009's record (`pes2009::quick_record_body`) with a
/// 32-byte field after the primary address, read as a string (0xb06cf2) and
/// sent as zeros (CHOSEN: what it holds is not read). The reply router marks
/// the client's `0x6030` step done on `0x6031` itself (0xc24xxx, the
/// `0x6031` case sets the flag at network-state offset 0x50f94), so PES
/// 2009's `0x6032`/`0x6033` run is not sent; the client routes neither.
pub fn quick_record_body(
    seat: bool,
    profile: &Profile,
    addresses: &pes_world::model::PeerAddresses,
    own_port: u16,
) -> Vec<u8> {
    let mut out = crate::pes2009::quick_record_body(seat, profile, addresses, own_port);
    let tail = out.split_off(QUICK_RECORD_EXTRA_AT);
    out.extend_from_slice(&[0; QUICK_RECORD_EXTRA]);
    out.extend_from_slice(&tail);
    debug_assert_eq!(out.len(), QUICK_RECORD_LEN);
    out
}

/// Encode `0x60d1`, the quick match's points table: `0x4384`'s two 14-byte
/// entries (READ: 0xb074b0 reads the same run as 0xb07560).
pub fn quick_points_body(
    participants: &[pes_world::ids::ProfileId],
    lines: &[pes_world::standings::ResultLine],
) -> Vec<u8> {
    match_points_body(participants, lines)
}

/// Length of one `0x3072` match record.
///
/// READ (0xb046b0): a `u32` date, two `u32` profile ids, two 48-byte names,
/// a byte per player, the two teams as `u16`, five goal bytes per side and
/// five more bytes, records read until the body ends. PES 2009's record from
/// the same start, cut where PES 2008's ends: its 26 bytes more would be read
/// as a second record.
pub const MATCH_RESULT_LEN: usize = 4 + 8 + 96 + 2 + 4 + 10 + 5;

/// Encode the `0x3072` records, newest first, as PES 2009's are.
pub fn match_result_rows(record: &pes_world::records::PlayerRecord) -> Vec<Vec<u8>> {
    crate::pes2009::match_result_rows(record)
        .into_iter()
        .map(|mut row| {
            row.truncate(MATCH_RESULT_LEN);
            row
        })
        .collect()
}

/// Room slots this client reads in a room-state record.
///
/// READ: the `0x4306` parser (0xb08780) reads as many slots as a byte the
/// `0x4101` parser (0xb0c7b0) stored (its first `u8` after the 32-byte
/// field, kept at network-state offset 0x34a0), clamped to 4..8, and the
/// `0x4365` parser (0xb07d10) reads the same number of entries. The value is
/// this server's to send; four is PES6's slot count and a match is one
/// against one (CHOSEN).
pub const ROOM_SLOTS: usize = 4;

/// Length of `0x4101`: status, profile id, a 32-byte field and four bytes.
pub const PROFILE_CONFIRM_LEN: usize = 4 + 4 + 32 + 4;

/// Encode `0x4101`.
///
/// READ (0xb0c7b0): a status, the profile id, a 32-byte field, then four
/// bytes, the first of which is the room slot count ([`ROOM_SLOTS`]). PES6's
/// body is this with a fifth byte and the group name after it; PES 2008 has
/// no groups here. The 32-byte field is PES6's captured run, whose meaning
/// nobody has read (observed for PES6, carried over).
pub fn profile_confirm_body(profile: &Profile) -> Vec<u8> {
    let mut b = Vec::with_capacity(PROFILE_CONFIRM_LEN);
    b.extend_from_slice(&status_body(STATUS_OK));
    b.extend_from_slice(&profile.id.0.to_be_bytes());
    b.extend_from_slice(&crate::PROFILE_SELECT_TAIL[..32]);
    b.push(ROOM_SLOTS as u8);
    b.extend_from_slice(&[0, 0, 0]);
    debug_assert_eq!(b.len(), PROFILE_CONFIRM_LEN);
    b
}

/// Length of `0x4103`.
pub const PROFILE_DETAIL_LEN: usize =
    4 + 4 + 48 + 1 + 4 + 10 * 2 + 4 + 4 + lobby::COMMENT_LEN + 4 + 2 + 5 * 2;

/// Encode `0x4103`, a player's profile.
///
/// READ (0xb0ad60): a status, the profile id, a 48-byte name, a byte, a
/// `u32`, ten `u16`, two `u32`, the 256-byte comment, a `u32`, two bytes and
/// five `u16`. That is PES6's record without the group (its `u32` and 48-byte
/// name) and one of its two bytes, with two more `u16` in the run of
/// counters. Fields are given PES6's meanings in PES6's order (INFERRED):
/// division, points, rating, matches, wins, losses, draws, streak, best
/// streak, disconnects and two unnamed counters (zero, CHOSEN), goals for
/// and against, comment, rank, two unnamed bytes (zero) and the five most
/// recent teams.
pub fn profile_detail_body(profile: &Profile) -> Vec<u8> {
    let info: ProfileInfo = crate::pes2009::profile_info(profile);
    let mut out = Vec::with_capacity(PROFILE_DETAIL_LEN);
    out.extend_from_slice(&status_body(STATUS_OK));
    out.extend_from_slice(&info.profile.get().to_be_bytes());
    write_padded(&mut out, &info.name, lobby::NAME_LEN);
    out.push(info.division);
    out.extend_from_slice(&info.points.to_be_bytes());
    for v in [
        info.rating,
        info.record.matches(),
        info.record.wins,
        info.record.losses,
        info.record.draws,
        info.streak,
        info.best_streak,
        info.disconnects,
        0,
        0,
    ] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out.extend_from_slice(&info.goals_scored.to_be_bytes());
    out.extend_from_slice(&info.goals_allowed.to_be_bytes());
    write_padded(&mut out, &info.comment, lobby::COMMENT_LEN);
    out.extend_from_slice(&info.rank.to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    for i in 0..lobby::RECENT_TEAMS {
        let team = info.recent_teams.get(i).copied().unwrap_or(lobby::NO_TEAM);
        out.extend_from_slice(&team.to_be_bytes());
    }
    debug_assert_eq!(out.len(), PROFILE_DETAIL_LEN);
    out
}

/// Encode a 127-byte player record (`0x4212`, `0x4220`, `0x4222`).
///
/// READ (0xb0c3c0, 0xb0c130): PES6's record. The rating is sent, as for PES
/// 2009, where PES6's recorded session zeroes it.
pub fn player_record(profile: &Profile, room: i32) -> Vec<u8> {
    lobby::player_info_body(&crate::pes2009::player_info(profile, room))
}

/// Records per `0x4212` packet. READ: the parser (0xb0c3c0) reads records
/// until the body ends, up to a hundred in all; five fit in one body (CHOSEN,
/// PES 2009's number).
pub const PLAYERS_PER_PACKET: usize = 5;

/// Length of a `0x4302` room-list record.
pub const ROOM_LIST_RECORD_LEN: usize = 4 + 128 + 4 + 4 + 4 + 48 + 1 + 16 + 2 + 16 + 2 + 4 + 3 + 2;

/// Width of a room name, in both room records and in `0x4310`.
pub const ROOM_NAME_LEN: usize = 128;

/// The room's four option bytes, which both room records carry: the match
/// time, the team category, the creator's third option byte and a flag.
///
/// READ (0xb1c2c0, which every listed room passes before the search shows
/// it): the match time at list-record offset 0x90 must be 5, 10 or 15, the
/// team category at 0x91 0 to 3, and the byte at 0x93 0 or 1; a room failing
/// any of them is not shown, and a search that shows none says "could not be
/// found" (OBSERVED with zeros there). The creator's `0x4310` sends the
/// match time and the category first among its option bytes (OBSERVED: 10
/// minutes and National+Club as `0a 02`). The third byte is the creator's
/// third (CHOSEN, by position) and the flag zero (CHOSEN). A room with no
/// options from its creator reads as ten minutes, category 0 (CHOSEN).
fn room_options(detail: &RoomDetail) -> [u8; 4] {
    let o = &detail.client_options;
    let time = o
        .first()
        .copied()
        .filter(|t| matches!(t, 5 | 10 | 15))
        .unwrap_or(10);
    let category = o.get(1).copied().filter(|c| *c <= 3).unwrap_or(0);
    [time, category, o.get(2).copied().unwrap_or(0), 0]
}

/// Encode a `0x4302` room-list record.
///
/// READ (0xb0a950, and 0xb1c2c0 for what each field must hold): room id, a
/// 128-byte name, the room's capacity (a `u32` that must be 2), its players
/// (a `u32` of 0 to 2), the four option bytes ([`room_options`]), a 48-byte
/// name the search list shows (taken as the owner's; the room's view carries
/// no names, so it is empty, CHOSEN), a byte, a 16-byte address and its port,
/// a second address and port, a `u32` the client keeps (taken as the owner's
/// profile id, INFERRED from its place after the addresses), three bytes and a
/// `u16`. Every field not named is zero (CHOSEN).
pub fn room_list_record(detail: &RoomDetail) -> Vec<u8> {
    let state = crate::room_state_from(detail);
    let owner = detail
        .occupants
        .iter()
        .find(|o| o.is_owner)
        .or(detail.occupants.first());
    let players = detail
        .occupants
        .iter()
        .filter(|o| !o.spectator)
        .count()
        .min(ROOM_CAPACITY as usize);
    let mut out = Vec::with_capacity(ROOM_LIST_RECORD_LEN);
    out.extend_from_slice(&state.room_id.to_be_bytes());
    write_padded(&mut out, &state.name, ROOM_NAME_LEN);
    out.extend_from_slice(&ROOM_CAPACITY.to_be_bytes());
    out.extend_from_slice(&(players as i32).to_be_bytes());
    out.extend_from_slice(&room_options(detail));
    out.extend_from_slice(&[0; lobby::NAME_LEN]);
    out.push(0);
    out.extend_from_slice(&[0; 16 + 2 + 16 + 2]);
    out.extend_from_slice(&owner.map(|o| o.profile.get()).unwrap_or(0).to_be_bytes());
    out.extend_from_slice(&[0; 3]);
    out.extend_from_slice(&[0; 2]);
    debug_assert_eq!(out.len(), ROOM_LIST_RECORD_LEN);
    out
}

/// A room's capacity in its list record. READ: 0xb1c2c0 shows a room only
/// when this is 2, one player a side.
pub const ROOM_CAPACITY: i32 = 2;

/// Length of a `0x4306` room-state record with [`ROOM_SLOTS`] slots.
pub const ROOM_STATE_LEN: usize =
    4 + 1 + 1 + ROOM_NAME_LEN + 1 + ROOM_SLOTS * crate::SLOT_LEN + 2 * (2 + 11) + 6;

/// Encode a `0x4306` room-state record.
///
/// READ (0xb08780): room id, phase, match state, a 128-byte name, the clock,
/// [`ROOM_SLOTS`] slots of PES6's ten bytes, then for each side a `u16` team
/// and eleven bytes, then six bytes, four of which land where `0x4302`'s
/// option bytes do. PES6's record in this order, with the name twice as
/// wide, each side's five goal periods followed by six more bytes (zero,
/// CHOSEN) and the room options last.
pub fn room_state_record(detail: &RoomDetail) -> Vec<u8> {
    let state = crate::room_state_from(detail);
    let mut out = Vec::with_capacity(ROOM_STATE_LEN);
    out.extend_from_slice(&state.room_id.to_be_bytes());
    out.push(state.phase);
    out.push(state.match_state);
    write_padded(&mut out, &state.name, ROOM_NAME_LEN);
    out.push(state.clock);
    for i in 0..ROOM_SLOTS {
        let slot = detail
            .occupants
            .get(i)
            .map(crate::room_slot_from)
            .unwrap_or_default();
        out.extend_from_slice(&slot.profile.to_be_bytes());
        out.push(slot.is_owner as u8);
        out.push(slot.is_match_starter as u8);
        out.push(slot.side);
        out.push(slot.spectator as u8);
        out.push(slot.position);
        out.push(slot.participate);
    }
    for (team, goals) in [
        (state.home_team, state.home_goals),
        (state.away_team, state.away_goals),
    ] {
        out.extend_from_slice(&team.unwrap_or(crate::NO_TEAM).to_be_bytes());
        out.extend_from_slice(&goals.0);
        out.extend_from_slice(&[0; 11 - crate::SCORE_PERIODS]);
    }
    // In the order the parser files them: option bytes 2 and 3, two bytes of
    // the room entry's own (0x10a, 0x10b), then option bytes 0 and 1.
    let o = room_options(detail);
    out.extend_from_slice(&[o[2], o[3], 0, 0, o[0], o[1]]);
    debug_assert_eq!(out.len(), ROOM_STATE_LEN);
    out
}

/// Entries in a `0x4384` points table.
pub const MATCH_POINTS_ENTRIES: usize = 2;
/// Bytes per entry.
pub const MATCH_POINTS_ENTRY_LEN: usize = 14;
/// Length of `0x4384`.
pub const MATCH_POINTS_LEN: usize = 4 + MATCH_POINTS_ENTRIES * MATCH_POINTS_ENTRY_LEN;

/// Encode `0x4384`.
///
/// READ (0xb07560): a status, then two entries of `u32` profile id, `u16`,
/// `u32`, `u16`, `u16`, filing the last two in reverse, as PES 2009's first
/// fourteen bytes per entry are. Given PES 2009's meanings: points added,
/// points total, rating after, rating before (INFERRED).
pub fn match_points_body(
    participants: &[pes_world::ids::ProfileId],
    lines: &[pes_world::standings::ResultLine],
) -> Vec<u8> {
    crate::pes2009::points_table(
        participants,
        lines,
        MATCH_POINTS_ENTRIES,
        MATCH_POINTS_ENTRY_LEN,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lengths_are_the_sums_of_the_reads() {
        assert_eq!(PROFILE_CONFIRM_LEN, 44);
        assert_eq!(PROFILE_DETAIL_LEN, 361);
        assert_eq!(ROOM_LIST_RECORD_LEN, 238);
        assert_eq!(ROOM_STATE_LEN, 207);
        assert_eq!(MATCH_POINTS_LEN, 32);
    }
}
