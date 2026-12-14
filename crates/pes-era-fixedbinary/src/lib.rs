//! The fixed-binary era: PES5, WE9, WE9LE, PES6, WE2007 and PES 2009.
//!
//! One crate for the whole generation, because the generation is one protocol
//! with two dialects. The packet ids, the record encoders, the login tables and
//! the reply-shape table are shared; what each title brings is a dispatch table
//! and the handful of layouts where it differs. See `pes_proto::Era`.
//!
//! # Seven ids mean different things in the two dialects
//!
//! | Id | PES5 | PES6 |
//! |---|---|---|
//! | `0x4110` | set favourite team | set comment |
//! | `0x4300` | room list, 4-byte player slots | room list, full room records |
//! | `0x4310` | create room | create room, different body |
//! | `0x4320` | **challenge** a room's owner | **join** a room |
//! | `0x4360` | toggle ready | start match |
//! | `0x4366` | select team | become spectator |
//! | `0x4400` | chat, 16-byte names | chat, 48-byte names |
//!
//! That is why the dispatch table is per title and not a flag. A flag would have
//! to be consulted at each of those seven arms and nowhere else, which is the
//! shape of a bug waiting for the eighth.
//!
//! # Verification
//!
//! Every layout was checked against the recorded session, whose responses are
//! the specification. Anything not yet verified is absent rather than guessed: a
//! plausible guess here costs more than a gap, because a wrong byte makes the
//! client hang with no error.
//!
//! See `corpus/` for captures.

pub mod access;
pub mod compe_reports;
pub mod groups;
pub mod ids;
pub mod lobby;
pub mod login;
pub mod mail;
pub mod pes2008;
pub mod pes2009;
pub mod pes5;
pub mod pes6_compe;
pub mod profile_pes2008;
pub mod profile_pes2009;
pub mod profile_pes5;
pub mod replies;

use pes_proto::{Framing, Packet};
use pes_runtime::{PacketBuf, Parsed, RequestKey, TitleProfile, UnhandledReply};
use pes_world::command::GroupInviteOutcome;
use pes_world::command::{Message, QuickMatchReport};
use pes_world::command::{Operation, Reject, SideAssignment};
use pes_world::model::{
    GroupMember, GroupSummary, LobbySummary, MatchPhase, PeerAddresses, PeerRecord, Profile,
    RoomDetail, Side, SocialEntry, SocketAddrPair,
};
use pes_world::{Command, ConnId};

/// Profile slots a PES6 account exposes.
///
/// The recorded session always returns this many records, padding unused slots
/// with zeros, so the response is a fixed 202 bytes regardless of how many
/// profiles exist.
pub const PROFILE_SLOTS: usize = 3;

/// Bytes per profile record in a `0x3012` response.
pub const PROFILE_RECORD_LEN: usize = 66;

/// Width of the name field in a profile record. PES5 uses 16; PES6 widened it.
pub const PROFILE_NAME_LEN: usize = 48;

/// Offset of the credential within the login payload's ciphertext.
///
/// The recorded session hex-encodes these bytes and looks them up directly. It
/// never decrypts the payload to authenticate, which is why a credential is a
/// bearer token rather than a password.
pub const CREDENTIAL_RANGE: core::ops::Range<usize> = 32..48;

/// Write `value` zero-padded to `width` bytes, truncating if it does not fit.
pub(crate) fn write_padded(out: &mut Vec<u8>, value: &str, width: usize) {
    let bytes = value.as_bytes();
    // Cut on a character boundary, so a multibyte name never ends in half a
    // character.
    let mut n = bytes.len().min(width);
    while n > 0 && !value.is_char_boundary(n) {
        n -= 1;
    }
    out.extend_from_slice(&bytes[..n]);
    out.extend(std::iter::repeat_n(0u8, width - n));
}

/// Bytes a PES6 client reads for one `0x3072` history row.
///
/// **Observed**, read from a running PES6 client's own image
/// (`tools/ghidra/README.md` pipeline; dump 2026-09-30): the parser is
/// `FUN_00b76fd0` at `0xb76fd0`, reached from `0x3072`'s command-id check at
/// the same address, and it decodes a *batch* of records out of one packet
/// (up to twenty, `0x14`, stopping early when the packet runs out of bytes),
/// each one built from these typed field readers in this order (all
/// big-endian, confirmed from their own bodies: `FUN_00b79690`/`0xb79690` is
/// `read_u32`, `FUN_00b795c0`/`0xb795c0` is `read_u16`, `FUN_00b79550`/
/// `0xb79550` is `read_u8`, `FUN_00b79730`/`0xb79730` is a fixed-width byte
/// copy that NUL-terminates, called with `0x30` = 48 - PES6's own name width
/// (`PROFILE_NAME_LEN`), not PES5's 16):
///
///   u32                     (chosen: match date, unix seconds; no reader found)
///   u32 x4                  (player id per slot; a slot with id 0 is skipped by every reader)
///   name(48) x4             (player name per slot, same order)
///   u8 x4                   (per slot: bit 1 is the SIDE, 0 left column, 1 right column)
///   u16 x2                  (team id of side 0, then side 1)
///   u8 x10                  (goals by period, side 0's five then side 1's)
///   u8                      (mode; one reader, `0xadff40`, copies it into the row view)
///   u32 x2                  (per side, a group id; nonzero makes the row show the next name)
///   name(48) x2             (per side, that group's name)
///   u8 x4                   (per slot; the row view's third per-player byte, default 5)
///   u8                      (nonzero: the match went to penalties, see below)
///   u8                      (no reader found)
///
/// 341 bytes total.
///
/// **Observed**, read from the record's accessors (`0xadfc80`-`0xadff70`,
/// the only code that touches the client's copy of these rows, reached
/// through `*(ctx + 0x4cac)`): the row does not place names by slot. Each
/// accessor walks the four slots and keeps those whose id is nonzero and
/// whose flag byte's bit 1 equals the side it was asked for (`0xadfd60`
/// counts them, `0xadfe40` returns the n-th id, `0xadfdc0` the n-th name,
/// `0xadfec0` the n-th third byte). The row builder (`0xabfa70`) asks for
/// side 0 then side 1. A row whose flag bytes all have bit 1 clear therefore
/// puts every named player in the left column and leaves the right column
/// with none, which is what a real client showed ("3C player1" over "3C
/// second" on the left, "COM" on the right) whichever slot the opponent
/// occupied: the slot never mattered. The client draws "COM" for a side with
/// no players (inferred: the string is drawn from the layout, and its only
/// data-side trigger consistent with the observation is an empty side).
/// Sending the recording player in side 0 and the opponent in side 1 is
/// therefore what puts one name on each side.
///
/// The scores are `goals[0] + goals[1]` of each side (`0xabfb63` loop sums
/// entries 0 and 1 only); entries 2-4 are read as extra time and penalties.
///
/// What is still zeroed: the two co-op partner slots (this project's
/// `MatchRecord::extras` carries no names), the per-side group id and name
/// (no group is recorded per match), the mode byte, the per-slot third byte
/// (0 was sent when "3C" appeared; what the client draws for other values is
/// not read), the penalties flag (the goals array carries the shoot-out
/// count, but the client's use of the flag is only seen clearing the
/// penalty fields when it is zero), and the last byte.
pub const PES6_MATCH_RESULT_LEN: usize = 341;

/// The most matches a single PES6 client-side buffer holds, read from the
/// parser's own bound (`0x14`, `FUN_00b76fd0`).
pub const PES6_MATCH_RESULTS_MAX: usize = 20;

/// Encode PES6's own `0x3072` rows for `record`, newest first truncated to
/// [`PES6_MATCH_RESULTS_MAX`]; see [`PES6_MATCH_RESULT_LEN`] for the layout
/// and what in it is inferred rather than observed.
pub fn pes6_match_result_rows(record: &pes_world::records::PlayerRecord) -> Vec<Vec<u8>> {
    let mut matches: Vec<&pes_world::records::MatchRecord> =
        record.matches.iter().take(PES6_MATCH_RESULTS_MAX).collect();
    matches.reverse();
    let mut out = Vec::with_capacity(matches.len());
    for m in matches {
        let Some(side) = m.side_of(record.profile) else {
            continue;
        };
        let (own, opponent) = (m.side(side), m.side(side.other()));
        let mut row = Vec::with_capacity(PES6_MATCH_RESULT_LEN);
        row.extend_from_slice(&(u32::try_from(m.date.max(0)).unwrap_or(0)).to_be_bytes());
        // Slots 0 and 1 are this player (side 0) and the opponent (side 1); the
        // other two are co-op partners this project's record has no names for.
        row.extend_from_slice(&own.profile.get().to_be_bytes());
        row.extend_from_slice(&opponent.profile.get().to_be_bytes());
        row.extend_from_slice(&0u32.to_be_bytes());
        row.extend_from_slice(&0u32.to_be_bytes());
        write_padded(&mut row, &own.name, PROFILE_NAME_LEN);
        write_padded(&mut row, &opponent.name, PROFILE_NAME_LEN);
        write_padded(&mut row, "", PROFILE_NAME_LEN);
        write_padded(&mut row, "", PROFILE_NAME_LEN);
        // Bit 1 of each slot's flag byte is the side; see the layout doc.
        row.extend_from_slice(&[0, 0b10, 0, 0]);
        row.extend_from_slice(&own.team.unwrap_or(crate::NO_TEAM).to_be_bytes());
        row.extend_from_slice(&opponent.team.unwrap_or(crate::NO_TEAM).to_be_bytes());
        row.extend_from_slice(&own.goals);
        row.extend_from_slice(&opponent.goals);
        row.push(0);
        row.extend_from_slice(&0u32.to_be_bytes());
        row.extend_from_slice(&0u32.to_be_bytes());
        write_padded(&mut row, "", PROFILE_NAME_LEN);
        write_padded(&mut row, "", PROFILE_NAME_LEN);
        row.extend_from_slice(&[0, 0, 0, 0]);
        row.extend_from_slice(&[0, 0]);
        debug_assert_eq!(row.len(), PES6_MATCH_RESULT_LEN);
        out.push(row);
    }
    out
}

/// A profile's wins, losses and draws, as the World counted them
/// (`pes_world::records`), in the fixed-binary record's 16-bit fields.
fn record_from(profile: &Profile) -> lobby::Record {
    let n = |v: u32| v.min(u32::from(u16::MAX)) as u16;
    let s = &profile.stats;
    lobby::Record {
        wins: n(s.won),
        losses: n(s.lost),
        draws: n(s.drawn),
    }
}

/// A profile's group id, name and role byte (offset 104 of both records).
///
/// The role byte's meanings (inferred; no capture has a group in it): 1 is a
/// member, 2 a member who may invite, 4 an applicant, and 3 crashes the client
/// or leaves the group menu unloaded. A leader is therefore written as 2, the nearest value
/// that is not known to break the client (chosen).
fn group_of(profile: &Profile) -> (i32, String, u8) {
    use pes_world::groups::GroupRole;
    let Some(g) = &profile.group else {
        return (0, String::new(), 0);
    };
    let role = match g.role {
        GroupRole::None => return (0, String::new(), 0),
        GroupRole::Member => 1,
        GroupRole::Recruiter | GroupRole::Leader => 2,
        GroupRole::Applicant => 4,
    };
    (g.id.get(), g.name.clone(), role)
}

/// Project a domain profile into a lobby-list entry.
///
/// The rating is deliberately dropped. The recorded session hardcodes it to zero
/// in this record and reports a real one only in the profile-detail record, so
/// carrying it here would diverge from captured bytes.
///
/// `points` and the win, loss and draw counts are the World's
/// (`pes_world::records`, `pes_world::standings`). Their offsets are
/// verified against the recorded session; what each holds is INFERRED, and a
/// brand-new player's zeros
/// are what the capture shows.
pub fn player_info_from(profile: &Profile) -> lobby::PlayerInfo {
    let (group, group_name, group_status) = group_of(profile);
    lobby::PlayerInfo {
        profile: profile.id,
        name: profile.name.as_str().to_string(),
        group,
        group_name,
        group_status,
        division: profile.fixed_division(),
        room: 0,
        points: profile.fixed_points() as i32,
        // Zero in every capture; the rating where the deployment asks for it.
        rating: if pes_world::records::scoring().lobby_rating {
            profile.stats.current_rating().min(u32::from(u16::MAX)) as u16
        } else {
            0
        },
        record: record_from(profile),
        language: 0,
        game_status: 0,
    }
}

/// Project a domain profile into a profile-detail record.
///
/// Division, points, rating, the win, loss and draw counts, both streaks,
/// disconnections and goals are the World's: `points` and `rating` are laid
/// over the profile as matches end (`pes_world::records::Records::overlay`,
/// rules in `pes_world::standings`), and the counters come from its record.
/// Offsets verified against the recorded session; meanings INFERRED. `rank` and
/// `recent_teams` are whatever the World laid over the profile
/// (`World::profile_as_shown`).
pub fn profile_info_from(profile: &Profile) -> lobby::ProfileInfo {
    let (group, group_name, group_status) = group_of(profile);
    lobby::ProfileInfo {
        profile: profile.id,
        name: profile.name.as_str().to_string(),
        group,
        group_name,
        group_status,
        division: profile.fixed_division(),
        points: profile.fixed_points() as i32,
        rating: profile.rating,
        record: record_from(profile),
        streak: profile.stats.win_streak.min(u32::from(u16::MAX)) as u16,
        best_streak: profile.stats.best_win_streak.min(u32::from(u16::MAX)) as u16,
        disconnects: profile.disconnects,
        goals_scored: profile.stats.goals_for.min(i32::MAX as u32) as i32,
        goals_allowed: profile.stats.goals_against.min(i32::MAX as u32) as i32,
        comment: profile.comment.clone(),
        rank: profile.rank.min(i32::MAX as u32) as i32,
        recent_teams: profile.recent_teams.clone(),
        medals: [
            profile.medals.competition_gold,
            profile.medals.competition_silver,
            profile.medals.winners_gold,
            profile.medals.winners_silver,
        ],
    }
}

/// The match state that means a first half has begun.
///
/// The value that creates a match on the recorded session. Sending anything else
/// leaves it with no match, after which it accepts every later command and
/// discards it, which is how an earlier capture came to look as though the room
/// carried no match data at all.
pub const MATCH_STATE_FIRST_HALF: u8 = 1;

/// The match state that means the match is over.
///
/// States 2 to 9 are halftime, the second half, extra time and penalties, all
/// still a match in play; 10 is the end (inferred, and observed: a real PES6 owner reported 1 throughout a match
/// and 10 at the final whistle, 2026-09-29).
pub const MATCH_STATE_FINISHED: u8 = 10;

/// Bytes per slot in a `0x4369` side assignment.
pub const SIDE_SLOT_LEN: usize = 8;
/// Slots a side assignment carries.
pub const SIDE_SLOTS: usize = 4;

/// Parse a `0x4369` side assignment.
///
/// Four slots of eight bytes: a big-endian profile id, a side byte (0 home, 1
/// away, `ff` for an empty slot), two bytes this server does not interpret and
/// a team-leader byte. READ: the sender `0xb6d8e0` writes each slot from a
/// 16-byte participant entry as its id, then the entry's bytes 8, 9, 10 and
/// 11, and the `0x436b` parser (`0xb71be0`) files those four bytes back as
/// side, two flags and leader; the client's own side logic (`0xa60be0`) flags
/// the lowest-numbered eligible participant of each side as that side's
/// leader, and the team-selection step runs only on leaders (`0xa64180`).
/// The client writes all four slots from a four-entry array, so a slot's
/// position means something: an empty slot (profile id 0) stays in its place,
/// as profile 0, and the World ignores it.
pub fn parse_side_assignment(body: &[u8]) -> Option<Vec<SideAssignment>> {
    if body.len() < SIDE_SLOTS * SIDE_SLOT_LEN {
        return None;
    }
    Some(
        (0..SIDE_SLOTS)
            .map(|i| {
                let at = i * SIDE_SLOT_LEN;
                let profile =
                    i32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
                SideAssignment {
                    profile: pes_world::ids::ProfileId(profile),
                    side: if body[at + 4] == 1 {
                        Side::Away
                    } else {
                        Side::Home
                    },
                    leader: body[at + 7] != 0,
                }
            })
            .collect(),
    )
}

/// Status code for a profile name another account already holds.
///
/// Observed live against the recorded session, which is the only reason to
/// believe it: no source comment names it.
pub const PROFILE_NAME_TAKEN: i32 = 0xfffffefcu32 as i32;

/// Width of the name field in a PES5 profile-creation request.
pub const CREATE_NAME_LEN: usize = 16;

/// Width of the name field in a PES6 profile-creation request: READ, the
/// sender `0xb76b80` writes a u8 slot and a 48-byte name.
pub const PES6_CREATE_NAME_LEN: usize = 48;

/// Parse a `0x3020` profile-creation request.
///
/// One slot byte, then the name. The recorded session reads the name as everything
/// after the slot byte up to the first NUL, so a request carrying no terminator
/// is still valid and the field width is a maximum rather than a fixed size.
pub fn parse_create_profile(body: &[u8]) -> Option<(u8, String)> {
    parse_create_profile_up_to(body, CREATE_NAME_LEN)
}

/// [`parse_create_profile`] with the dialect's name width: at most `width`
/// bytes, cut back to a character boundary so a multibyte name never ends in
/// half a character.
pub fn parse_create_profile_up_to(body: &[u8], width: usize) -> Option<(u8, String)> {
    let slot = *body.first()?;
    let rest = body.get(1..)?;
    let end = rest
        .iter()
        .position(|b| *b == 0)
        .unwrap_or(rest.len())
        .min(width);
    let field = &rest[..end];
    // A character the width cut through is dropped; anything else that is not
    // UTF-8 is replaced, as before.
    let field = match std::str::from_utf8(field) {
        Err(e) if e.error_len().is_none() => &field[..e.valid_up_to()],
        _ => field,
    };
    Some((slot, String::from_utf8_lossy(field).into_owned()))
}

/// Read a big-endian `i32` from the front of a body.
///
/// `None` rather than a panic or a zero on a short body, so the caller can report
/// it as malformed instead of acting on a value that was never sent.
pub(crate) fn be_i32(body: &[u8]) -> Option<i32> {
    let bytes: [u8; 4] = body.get(..4)?.try_into().ok()?;
    Some(i32::from_be_bytes(bytes))
}

/// Encode one profile record.
///
/// Layout verified against the recorded session: index, id, name padded to 48, play time,
/// division, points, rating, games. All integers big-endian.
pub fn write_profile_record(out: &mut Vec<u8>, index: u8, profile: Option<&Profile>) {
    out.push(index);
    match profile {
        Some(p) => {
            out.extend_from_slice(&p.id.get().to_be_bytes());
            write_padded(out, p.name.as_str(), PROFILE_NAME_LEN);
            out.extend_from_slice(&p.play_seconds.to_be_bytes());
            out.push(p.fixed_division());
            out.extend_from_slice(&p.fixed_points().to_be_bytes());
            out.extend_from_slice(&p.rating.to_be_bytes());
            out.extend_from_slice(&p.games.to_be_bytes());
        }
        None => {
            // An empty slot is the same record shape, zeroed. The client relies on
            // the fixed length, so the slot cannot simply be omitted.
            out.extend(std::iter::repeat_n(0u8, PROFILE_RECORD_LEN - 1));
        }
    }
}

/// Encode the body of a `0x3012` profile-list response.
pub fn profile_list_body(profiles: &[Profile]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + PROFILE_SLOTS * PROFILE_RECORD_LEN);
    out.extend_from_slice(&[0, 0, 0, 0]);
    for slot in 0..PROFILE_SLOTS {
        write_profile_record(
            &mut out,
            slot as u8,
            profiles.iter().find(|p| p.slot as usize == slot),
        );
    }
    out
}

/// Bytes per lobby record in a `0x4201` response.
pub const LOBBY_RECORD_LEN: usize = 35;

/// Width of the name field in a lobby record.
pub const LOBBY_NAME_LEN: usize = 32;

/// Total length of a `0x3042` profile-selected response.
pub const PROFILE_SELECTED_LEN: usize = 0x18e;

/// Width of the name field in a profile-selected response.
///
/// Narrower than the 48-byte field in a profile record; the two are not the same
/// width, which is the kind of detail that only a capture settles.
pub const PROFILE_SELECTED_NAME_LEN: usize = 16;

/// Encode the body of a `0x4201` lobby-list response.
///
/// Layout verified against the recorded session: a count, then one record per
/// lobby of type code, name padded to 32, and current occupancy.
pub fn lobby_list_body(lobbies: &[LobbySummary]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + lobbies.len() * LOBBY_RECORD_LEN);
    out.extend_from_slice(&(lobbies.len() as u16).to_be_bytes());
    for l in lobbies {
        out.push(l.type_code);
        write_padded(&mut out, &l.name, LOBBY_NAME_LEN);
        out.extend_from_slice(&l.occupants.to_be_bytes());
    }
    out
}

/// Encode the body of a `0x3042` profile-selected response.
///
/// Fixed length regardless of content, with the name near the front and the
/// remainder zeroed. The trailing space is not mapped; the recorded session carries
/// zeros, so zeros are what is sent here.
pub fn profile_selected_body(name: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(PROFILE_SELECTED_LEN);
    out.extend_from_slice(&[0, 0, 0, 0]);
    write_padded(&mut out, name, PROFILE_SELECTED_NAME_LEN);
    out.resize(PROFILE_SELECTED_LEN, 0);
    out
}

/// Bytes of PES6's `0x3042` the client reads: READ, parser `0xb76a00`, all
/// big-endian: a u32 status, name[48], u32, string[48], u8, u8, u32, seven
/// u16, u32, u32, string[256], u32, u32.
pub const PROFILE_SELECTED_READ_LEN: usize =
    4 + 48 + 4 + 48 + 1 + 1 + 4 + 7 * 2 + 4 + 4 + 256 + 4 + 4;

/// Encode PES6's `0x3042` from the selected profile's record.
///
/// The field order is READ (`0xb76a00`); what each field holds is inferred
/// from the `0x4103` record, which carries the same run: name, group id, group
/// name, group role byte, division, points, then rating, matches, wins,
/// losses, draws, streak and best streak as the seven u16, goals for and
/// against, the comment, the rank, and a u32 not identified (zero). The body
/// stays [`PROFILE_SELECTED_LEN`] long, the captured length (observed), so the
/// last two bytes are zeros the client does not read.
pub fn profile_selected_record_body(info: &lobby::ProfileInfo) -> Vec<u8> {
    let mut out = Vec::with_capacity(PROFILE_SELECTED_LEN);
    out.extend_from_slice(&status_body(STATUS_OK));
    write_padded(&mut out, &info.name, 48);
    out.extend_from_slice(&info.group.to_be_bytes());
    write_padded(&mut out, &info.group_name, 48);
    out.push(info.group_status);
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
    ] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    out.extend_from_slice(&info.goals_scored.to_be_bytes());
    out.extend_from_slice(&info.goals_allowed.to_be_bytes());
    write_padded(&mut out, &info.comment, 256);
    out.extend_from_slice(&info.rank.to_be_bytes());
    out.extend_from_slice(&[0; 4]);
    debug_assert_eq!(out.len(), PROFILE_SELECTED_READ_LEN);
    out.resize(PROFILE_SELECTED_LEN, 0);
    out
}

/// Leading zero padding in a `0x4347` peer record.
pub const PEER_RECORD_PAD: usize = 32;

/// Length of a `0x4347` peer-address record.
///
/// The padding, both address and port pairs, the profile, an unmapped `u16` and
/// the participation byte. This is the packet that makes peer-to-peer play work,
/// so a wrong offset here means two clients never find each other while nothing
/// on the server looks broken. A second inferred layout agrees; see
/// `tests/cross_check.rs`.
pub const PEER_RECORD_LEN: usize = PEER_RECORD_PAD + 16 + 2 + 16 + 2 + 4 + 2 + 1;

/// Leading zero padding in a `0x4330` arrival notification.
///
/// Four bytes longer than a `0x4347` record for reasons that are not apparent;
/// the fields after the padding are identical. Verified against a captured
/// server, so the difference is real rather than a misreading.
pub const PEER_NOTIFY_PAD: usize = 36;

/// Width of an address field. Addresses travel as zero-padded ASCII text, not as
/// packed octets.
pub const PEER_ADDR_LEN: usize = 16;

/// Participation value for someone who is not participating.
///
/// Participants are identified by their slot: the first is 0, the second is 1.
/// Anyone not in that list is `0xff`. Confirmed by toggling participation on a
/// live recorded session and watching the value change from `0xff` to the slot
/// index.
pub const NOT_PARTICIPATING: u8 = 0xff;

/// Encode a participation slot for the wire.
pub fn participate_byte(slot: Option<u8>) -> u8 {
    slot.unwrap_or(NOT_PARTICIPATING)
}

/// Decode a participation byte back into a slot.
pub fn participate_slot(value: u8) -> Option<u8> {
    (value != NOT_PARTICIPATING).then_some(value)
}

/// Encode a peer address record after `pad` leading zero bytes.
///
/// Layout verified against the recorded session: padding, primary address and
/// port, secondary address and port, profile id, an unidentified field, and the
/// participation byte. Clients use these to connect to each other directly; the
/// server never carries match traffic.
pub fn write_peer_record(out: &mut Vec<u8>, pad: usize, peer: &PeerRecord) {
    out.extend(std::iter::repeat_n(0u8, pad));
    write_padded(out, &peer.addresses.primary.addr, PEER_ADDR_LEN);
    out.extend_from_slice(&peer.addresses.primary.port.to_be_bytes());
    write_padded(out, &peer.addresses.secondary.addr, PEER_ADDR_LEN);
    out.extend_from_slice(&peer.addresses.secondary.port.to_be_bytes());
    out.extend_from_slice(&peer.profile.get().to_be_bytes());
    // Purpose unknown; the recorded session carries zero.
    out.extend_from_slice(&0u16.to_be_bytes());
    // Same participation encoding as a room slot.
    out.push(participate_byte(peer.participant_slot));
}

/// Body of a `0x4347` peer record, as sent inside a begin/record/end run.
pub fn peer_record_body(peer: &PeerRecord) -> Vec<u8> {
    let mut out = Vec::new();
    write_peer_record(&mut out, PEER_RECORD_PAD, peer);
    out
}

/// Body of a `0x4330` notification that a player joined a room.
pub fn peer_notify_body(peer: &PeerRecord) -> Vec<u8> {
    let mut out = Vec::new();
    write_peer_record(&mut out, PEER_NOTIFY_PAD, peer);
    out
}

// --- Friends and blocking ---------------------------------------------------

/// Bytes of one `0x4582` row, a friend's whereabouts. READ, parser
/// `0xb6bbc0`: i32, u16, u8, 32 bytes, u8, u8, u32, 64 bytes, u8, rows back
/// to back until the packet runs out. The row carries no name: the client
/// keeps names from `0x4524` and matches a row to its friend by the i32
/// (`0xa81466`..`0xa81591`).
pub const FRIEND_STATUS_ROW_LEN: usize = 4 + WHEREABOUTS_LEN;

/// Rows the client keeps: `0xb6bbc0` stops at 50 (`cmp $0x32`).
pub const FRIEND_STATUS_ROWS_MAX: usize = 50;

/// Rows per `0x4582` packet: nine fill 990 bytes, inside the 1024 bytes the
/// client's readers allow a body (READ: `0xb79730` refuses past `0x400`).
/// The split is chosen; the parser carries its count across packets.
pub const FRIEND_STATUS_ROWS_PER_PACKET: usize = 9;

/// The tail a friend row and a search hit share: u16 server id, u8 lobby
/// index, 32-byte lobby name, u8 state, u8, u32 room id, 64-byte room name,
/// u8 (READ, `0xb6bbc0` and `0xb6bde0`).
pub const WHEREABOUTS_LEN: usize = 2 + 1 + 32 + 1 + 1 + 4 + 64 + 1;

/// The id a friend row or search hit names the player's server by. READ:
/// the client looks the u16 up among the server list's entries by the u16 at
/// `+0x3e`, the entry's last field (`0xa510f0`), and gets nothing for 0.
/// This server's main entry, the one whose lobbies the player is in, carries
/// 3 there for PES6 (`pes_service_gate::config::ServerRole::code`).
pub const MAIN_SERVER_ID: u16 = 3;

/// The state byte after the lobby name: 3 in a lobby, 4 online outside one,
/// 5 in a match under way. READ: the client keeps it at `+0x49` of its
/// merged record and turns it into the status its screens draw at
/// `0xa93ed0` (3 and 8 to 4, 4 to 5, 5 and 6 to 6, anything else to 0,
/// which shows "Offline"), and copies the lobby name for display only at 3
/// (`0xa7c60b`). That is PES5's mapping one higher (PES5 draws status 4, 5
/// and 6 as "Match Lobby", "Network menu" and "Competition"), so the
/// meanings are INFERRED from PES5's.
pub const STATE_IN_LOBBY: u8 = 3;
/// See [`STATE_IN_LOBBY`].
pub const STATE_NETWORK_MENU: u8 = 4;
/// See [`STATE_IN_LOBBY`].
pub const STATE_COMPETITION: u8 = 5;

/// Write the whereabouts tail for a player at `at`, or, outside any lobby,
/// in the network menu when `online` and logged out otherwise (server id 0).
pub fn write_whereabouts(
    out: &mut Vec<u8>,
    at: Option<&pes_world::model::PlayerLocation>,
    online: bool,
) {
    let (server, state) = match at {
        Some(at) if at.in_match => (MAIN_SERVER_ID, STATE_COMPETITION),
        Some(_) => (MAIN_SERVER_ID, STATE_IN_LOBBY),
        None if online => (MAIN_SERVER_ID, STATE_NETWORK_MENU),
        None => (0, 0),
    };
    out.extend_from_slice(&server.to_be_bytes());
    out.push(at.map_or(0xff, |l| l.lobby_index));
    write_padded(out, at.map_or("", |l| l.lobby.as_str()), 32);
    out.push(state);
    out.push(0);
    out.extend_from_slice(&at.map_or(0, |l| l.room_id).to_be_bytes());
    write_padded(out, at.and_then(|l| l.room.as_deref()).unwrap_or(""), 64);
    out.push(0);
}

/// One `0x4582` row: where a friend the client already lists is.
pub fn friend_status_row(entry: &SocialEntry) -> Vec<u8> {
    let mut out = Vec::with_capacity(FRIEND_STATUS_ROW_LEN);
    out.extend_from_slice(&entry.profile.get().to_be_bytes());
    let at = entry.location.as_ref().filter(|_| entry.online);
    write_whereabouts(&mut out, at, entry.online);
    debug_assert_eq!(out.len(), FRIEND_STATUS_ROW_LEN);
    out
}

/// Name field width in a friends list row.
///
/// 48, the same width the player list and the profile detail use, not the 16 a
/// name is limited to. The recorded session truncates to 48 and pads with NULs.
pub const FRIEND_NAME_LEN: usize = 48;

/// Bytes per row in a `0x3084` matches-menu friends list.
///
/// A profile id, a flag (0 for a friend and 1 for a block, inferred) and the
/// 48-byte name.
pub const MENU_FRIEND_RECORD_LEN: usize = 5 + FRIEND_NAME_LEN;

/// The friends-list flag byte, as a client was observed to read it.
///
/// What each value did on screen (inferred; the only account of this field):
///
/// ```text
/// 0  the list does not load properly
/// 1  cannot invite
/// 2  can invite
/// 3  can invite, and I appear first in the list
/// 4-6 cannot invite, and the list does not load fully
/// ```
///
/// So the field is not a boolean and zero is not a safe default. Two is what a
/// friend who can be invited gets.
pub const FRIEND_FLAG_INVITABLE: u8 = 2;

/// The flag for a blocked player.
///
/// One: present in the list, not invitable. A block stored as 1 in this field
/// lands on "cannot invite", which is the right behaviour.
pub const FRIEND_FLAG_BLOCKED: u8 = 1;

/// Error code the recorded session carries when a friends list is full.
///
/// `0xfffffd00 + 166` (inferred). `WrongPassword` at `0xfffffdda` is the same
/// family, which is some evidence that the base is real.
pub const FRIEND_LIST_FULL: i32 = 0xfffffda6u32 as i32;

/// Error code for an offer that will not be accepted.
///
/// `0xfffffd00 + 245` (inferred), both when the other player declines and when
/// the asker withdraws; its effect is to close the invitation window
/// (inferred).
pub const FRIEND_OFFER_DECLINED: i32 = 0xfffffdf5u32 as i32;

/// Rows the client keeps from `0x3084` (READ, parser `0xb6b3c0` stops at 70).
pub const MENU_FRIEND_ROWS_KEPT: usize = 70;

/// Rows per `0x3084` packet (CHOSEN: the 48 PES5's login rows use, which fits
/// the client's packet body).
pub const MENU_FRIEND_ROWS_PER_PACKET: usize = 48;

/// Build one `0x3084` row, which carries the flag byte the lobby list drops.
pub fn menu_friend_record(profile: i32, flag: u8, name: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(MENU_FRIEND_RECORD_LEN);
    out.extend_from_slice(&profile.to_be_bytes());
    out.push(flag);
    write_padded(&mut out, name, FRIEND_NAME_LEN);
    debug_assert_eq!(out.len(), MENU_FRIEND_RECORD_LEN);
    out
}

/// Read a NUL-terminated string starting at `at`, bounded by the body.
///
/// The recorded session reads these with `strlen`, so a body with no NUL runs to its
/// end rather than being refused. Returns empty when `at` is past the end, which
/// is what a request carrying only its fixed fields looks like.
pub fn read_cstr(body: &[u8], at: usize) -> String {
    if at >= body.len() {
        return String::new();
    }
    String::from_utf8_lossy(body[at..].split(|b| *b == 0).next().unwrap_or(&[])).into_owned()
}

/// Parse a leader's answer to an applicant: a profile id then a decision byte.
pub fn parse_applicant_decision(body: &[u8]) -> Option<(i32, bool)> {
    if body.len() < 5 {
        return None;
    }
    let profile = i32::from_be_bytes([body[0], body[1], body[2], body[3]]);
    Some((profile, body[4] == GROUP_ACCEPT))
}

/// Error code the recorded session carries when a group cannot be created.
///
/// `0xfffffd42` (inferred). Same `0xfffffdXX` family as the other codes in
/// this protocol.
pub const GROUP_NAME_TAKEN: i32 = 0xfffffd42u32 as i32;

/// The request byte that accepts a group invitation or leadership.
pub const GROUP_ACCEPT: u8 = 1;

/// Body length of the leadership answer, `0x50a4`.
///
/// **Five, and it is the only status in this protocol that is not four**
/// (inferred). The default answer would be four, which is not evidence either
/// way.
pub const LEADERSHIP_REPLY_LEN: usize = 5;

/// Notice codes on `0x50a6`, telling an outgoing leader what happened.
///
/// One byte, not a status. Zero for accepted and two for declined (inferred).
/// Why two rather than one is not established.
pub const LEADERSHIP_ACCEPTED: u8 = 0;
pub const LEADERSHIP_DECLINED: u8 = 2;

// --- Quick match and search -------------------------------------------------

/// Reply id for the PES5-era quick match request.
pub const QUICK_MATCH_LEGACY_REPLY: u16 = 0x4a01;

/// Body the recorded session carries on `0x4a01`.
///
/// Not a status code and not zeros. The recorded session sends exactly these four
/// bytes for "no results", and then drops the player out of the lobby.
/// Whether the one is a count, a code or a flag is not established; it is copied
/// rather than interpreted.
pub const QUICK_MATCH_LEGACY_BODY: [u8; 4] = [0, 0, 0, 1];

/// Body of `0x4a11`, the opponent a legacy quick match found.
///
/// READ: the parser (`0xb6e410`) reads the same fields in the same order as
/// the `0x6031` result record ([`quick_match_result_body`]) without that
/// record's leading status word: u8, i32, 48 bytes, i32, 48 bytes, u8, u8,
/// i32, u16, seven u16, i32, i32, 256 bytes, i32, five u16 triples, 16 bytes,
/// 32 bytes, u8, u8, u16, 16 bytes, u16, u16, u8. So it is that record from
/// byte 4.
pub fn legacy_quick_match_opponent_body(
    opponent: &pes_world::command::QuickMatchOpponent,
) -> Vec<u8> {
    quick_match_result_body(opponent)[4..].to_vec()
}

/// A quick match message to a connection whose search came by `0x4a00`, on
/// the ids PES6's legacy quick match code reads.
///
/// READ: the parsers for `0x4a01`, `0x4a03` and `0x4a04` (`0xb6e280`,
/// `0xb6e320`, `0xb6e370`) each read one i32. That `0` means searching, found
/// and ended, and that anything else ends the search, is INFERRED from
/// PES5's client, whose parsers have the same shape. The pairing is
/// announced with `0x4a04` and the opponent comes on `0x4a11` when the
/// client asks with `0x4a10`; `0x6031` is not sent, since that client never
/// asked for a room.
fn render_legacy_quick_match(message: &Message, out: &mut PacketBuf) {
    match message {
        Message::QuickMatchSearching => out.push(QUICK_MATCH_LEGACY_REPLY, &status_body(STATUS_OK)),
        Message::QuickMatchPaired { .. } => {
            out.push(ids::QUICK_MATCH_LEGACY_FOUND, &status_body(STATUS_OK))
        }
        Message::QuickMatchFound { .. } => {}
        Message::QuickMatchCancelled => {
            out.push(ids::QUICK_MATCH_LEGACY_ENDED, &status_body(STATUS_OK))
        }
        Message::QuickMatchRoom {
            opponent: Some(o), ..
        } => out.push(
            ids::QUICK_MATCH_LEGACY_OPPONENT,
            &legacy_quick_match_opponent_body(o),
        ),
        // The partner went between the two steps: any other status ends
        // the search (INFERRED, as above).
        Message::QuickMatchRoom { opponent: None, .. } => {
            out.push(ids::QUICK_MATCH_LEGACY_ENDED, &status_body(1))
        }
        Message::Rejected { operation, .. } => match operation {
            pes_world::command::Operation::QuickMatch => {
                out.push(QUICK_MATCH_LEGACY_REPLY, &QUICK_MATCH_LEGACY_BODY)
            }
            _ => out.push(ids::QUICK_MATCH_LEGACY_ENDED, &status_body(1)),
        },
        _ => {}
    }
}

/// Bytes of criteria a quick match request carries.
pub const QUICK_MATCH_CRITERIA_LEN: usize = 3;

/// Body of the quick match acknowledgement, `0x6021`.
///
/// **Empty, and that was worth probing for.** Empty and four zero bytes were
/// both inferred. An earlier version of this file sent four, reasoning that four is the width of every other status in this
/// protocol and that a client reading a fixed four bytes would stall on an
/// empty body.
///
/// Probing the recorded session settled it, and not the way that reasoning
/// went. `0x6021` really does come back with a zero-length body, while `0x6024`
/// and `0x6031` come back with four bytes from the same server's default
/// answer. So the width is specifically empty here.
///
/// Four zero bytes are what [`QUICK_MATCH_NOTICE_BODY`] uses for the other
/// quick match packets.
pub const QUICK_MATCH_SEARCH_REPLY_BODY: [u8; 0] = [];

/// Body of the inferred quick match packets.
///
/// `0x6022`, `0x6024` and, in shape, `0x6031`: four zero bytes, which is also
/// the default answer to `0x6023` and `0x6030` (observed).
pub const QUICK_MATCH_NOTICE_BODY: [u8; 4] = [0; 4];

/// Result `0x6031` carries when there is no opponent to name.
///
/// **Observed** in the PES6 client (`0xb6ea90`, the `0x6031` parser, and the
/// quick match state machine at `0xa84420`): the packet opens with a result
/// word, and only zero lets the client read the opponent record and go on
/// (states 8 to 0xb); any other value ends the search and returns to the menu.
/// The value itself is **chosen**: `-1`, the all-ones word the client uses
/// elsewhere for failure. Zero would be read as success and be followed by an
/// empty opponent, which is what an earlier version of this server sent (the
/// result was the room id, or zero for none).
pub const QUICK_MATCH_NO_ROOM: i32 = -1;

/// Bytes of a successful `0x6031`, from the parser's field sequence.
pub const QUICK_MATCH_RESULT_LEN: usize = 502;

/// The body of a successful `0x6031`: the asking player's opponent.
///
/// **Observed** field order and widths, read from the PES6 client
/// (`FUN_00b6ea90` at `0xb6ea90`; big-endian throughout, names as fixed-width
/// NUL-terminated copies via `0xb79730`). What the client does with each
/// field, read from the code that turns the parsed record into a match
/// (`0xa7f020`, whose sources are the same context slots the parser fills):
///
///   u32   result, zero for success
///   u8    seat: nonzero when the asking player is the first of the two
///         (chosen from that code: with it set the client puts itself in the
///         first match slot and the opponent in the second, and the other way
///         round when it is clear)
///   u32   opponent profile id
///   name(48)  opponent name
///   u32, name(48)  a second player on the opponent's side (zero: none)
///   u8, u8, u32, i16, u16 x7, u32, u32  unread by the code followed; zero
///   name(256)  unread by the code followed; empty
///   u32, u16 x15  unread by the code followed; zero
///   name(16)  opponent's primary address (a dotted-quad string)
///   name(32)  opponent name again, in the narrower slot the match record has
///   u8, u8    unread by the code followed; zero
///   i16   opponent's primary port
///   name(16), i16  opponent's secondary address and port
///   i16   the asking player's own primary port (the match record stores it as
///         the player's own port, twice)
///   u8    unread by the code followed; zero
///
/// The two address pairs are what the client hands its peer-to-peer layer;
/// they are the values each player reported when it selected its lobby
/// (`parse_lobby_select`). Whether the two clients then connect and start the
/// match is not established.
pub fn quick_match_result_body(opponent: &pes_world::command::QuickMatchOpponent) -> Vec<u8> {
    let theirs = &opponent.member;
    let mut out = Vec::with_capacity(QUICK_MATCH_RESULT_LEN);
    out.extend_from_slice(&0i32.to_be_bytes());
    out.push(u8::from(opponent.first));
    out.extend_from_slice(&theirs.profile.id.get().to_be_bytes());
    write_padded(&mut out, theirs.profile.name.as_str(), PROFILE_NAME_LEN);
    out.extend_from_slice(&0u32.to_be_bytes());
    write_padded(&mut out, "", PROFILE_NAME_LEN);
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&[0u8; 14]);
    out.extend_from_slice(&[0u8; 8]);
    write_padded(&mut out, "", 256);
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&[0u8; 30]);
    write_padded(&mut out, &theirs.addresses.primary.addr, PEER_ADDR_LEN);
    write_padded(&mut out, theirs.profile.name.as_str(), 32);
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&theirs.addresses.primary.port.to_be_bytes());
    write_padded(&mut out, &theirs.addresses.secondary.addr, PEER_ADDR_LEN);
    out.extend_from_slice(&theirs.addresses.secondary.port.to_be_bytes());
    out.extend_from_slice(&opponent.own.primary.port.to_be_bytes());
    out.push(0);
    debug_assert_eq!(out.len(), QUICK_MATCH_RESULT_LEN);
    out
}

/// Search type byte in a `0x4600` request.
///
/// `0x01` is a partial match and `0x02` exact (inferred).
pub const SEARCH_EXACT: u8 = 0x02;

/// Longest name a `0x4600` request carries.
///
/// Sixteen bytes (inferred), the same width as a PES5 profile name.
pub const SEARCH_NAME_LEN: usize = 16;

/// Parse the three criteria bytes of a quick match request.
///
/// A shorter body is refused rather than padded. The three fields are
/// independent, so a missing one is not a default: it is a request whose meaning
/// is unknown.
pub fn parse_quick_match(body: &[u8]) -> Option<pes_world::model::QuickMatchCriteria> {
    if body.len() < QUICK_MATCH_CRITERIA_LEN {
        return None;
    }
    Some(pes_world::model::QuickMatchCriteria::from_bytes([
        body[0], body[1], body[2],
    ]))
}

/// Parse a player search request: a match-type byte then a NUL-padded name.
pub fn parse_player_search(body: &[u8]) -> Option<pes_world::command::PlayerQuery> {
    let kind = *body.first()?;
    let end = (1 + SEARCH_NAME_LEN).min(body.len());
    let name =
        String::from_utf8_lossy(body[1..end].split(|b| *b == 0).next().unwrap_or(&[])).into_owned();
    Some(pes_world::command::PlayerQuery {
        name,
        exact: kind == SEARCH_EXACT,
    })
}

/// Bytes preceding the message text in a `0x4402` chat packet.
pub const CHAT_HEADER_LEN: usize = 58;

/// Width of the sender-name field in a chat packet.
pub const CHAT_NAME_LEN: usize = 48;

/// Longest message body, excluding its terminator.
pub const CHAT_MAX_TEXT: usize = 126;

/// Chat scope, taken from the first two bytes of a chat packet.
///
/// PES6's values (inferred, docs/pes5-pes6-reference-facts.md, section 7). The first byte is where the line was typed, 0 the lobby and 1 a room;
/// the second is the channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatScope {
    /// Everyone in the lobby.
    Lobby,
    /// Everyone in the room.
    Room,
    /// A single recipient.
    Private,
    /// Chat during a match, to the room.
    Match,
    /// Chat from the stadium, to the room.
    Stadium,
    /// A scope this implementation does not recognise. Carried through so an
    /// unknown value is echoed rather than reinterpreted.
    Other(u16),
}

impl ChatScope {
    pub fn from_code(code: u16) -> Self {
        match code {
            0x0001 => ChatScope::Lobby,
            0x0108 => ChatScope::Room,
            0x0002 => ChatScope::Private,
            0x0105 => ChatScope::Match,
            0x0107 => ChatScope::Stadium,
            other => ChatScope::Other(other),
        }
    }

    pub fn code(self) -> u16 {
        match self {
            ChatScope::Lobby => 0x0001,
            ChatScope::Room => 0x0108,
            ChatScope::Private => 0x0002,
            ChatScope::Match => 0x0105,
            ChatScope::Stadium => 0x0107,
            ChatScope::Other(c) => c,
        }
    }
}

/// The six bytes of a chat request its delivery echoes: the scope, then the
/// four bytes after it.
pub fn chat_echo(scope: ChatScope, opaque: [u8; 4]) -> [u8; 6] {
    let [a, b] = scope.code().to_be_bytes();
    [a, b, opaque[0], opaque[1], opaque[2], opaque[3]]
}

/// Encode the body of a `0x4402` chat packet.
///
/// Layout verified against the recorded session message: scope, four bytes echoed
/// from the request, sender profile id, sender name padded to 48, then the text
/// terminated by two NUL bytes.
///
/// `opaque` is echoed from the originating request. Its meaning is unknown, so it
/// is passed through rather than synthesised.
pub fn chat_body(scope: ChatScope, opaque: [u8; 4], from: i32, name: &str, text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(CHAT_HEADER_LEN + text.len() + 2);
    out.extend_from_slice(&scope.code().to_be_bytes());
    out.extend_from_slice(&opaque);
    out.extend_from_slice(&from.to_be_bytes());
    write_padded(&mut out, name, CHAT_NAME_LEN);

    // Truncate on a character boundary so the text stays valid UTF-8.
    let mut end = text.len().min(CHAT_MAX_TEXT);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    out.extend_from_slice(&text.as_bytes()[..end]);
    out.extend_from_slice(&[0, 0]);
    out
}

/// Parse an inbound `0x4400` chat request.
///
/// Returns the scope, the four opaque bytes to echo, the target profile for a
/// private message, and the text.
pub fn parse_chat_request(body: &[u8]) -> Option<(ChatScope, [u8; 4], i32, String)> {
    if body.len() < 10 {
        return None;
    }
    // Cut to 126 bytes, on a character boundary (inferred); a longer line is
    // shortened, not refused.
    const CHAT_TEXT_MAX: usize = 126;
    let scope = ChatScope::from_code(u16::from_be_bytes([body[0], body[1]]));
    let opaque = [body[2], body[3], body[4], body[5]];
    let target = i32::from_be_bytes([body[6], body[7], body[8], body[9]]);
    let mut text = body[10..]
        .split(|b| *b == 0)
        .next()
        .map(|t| String::from_utf8_lossy(t).into_owned())
        .unwrap_or_default();
    if text.len() > CHAT_TEXT_MAX {
        let mut end = CHAT_TEXT_MAX;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    Some((scope, opaque, target, text))
}

/// Parse an inbound `0x4202` lobby-selection request.
///
/// The client reports the addresses its peers should dial as part of selecting a
/// lobby rather than as a separate command, which is easy to miss: a request too
/// short to carry them draws no response at all.
pub fn parse_lobby_select(body: &[u8]) -> Option<(u8, PeerAddresses)> {
    if body.len() < 37 {
        return None;
    }
    let read_addr = |at: usize| -> String {
        String::from_utf8_lossy(
            body[at..at + PEER_ADDR_LEN]
                .split(|b| *b == 0)
                .next()
                .unwrap_or(&[]),
        )
        .into_owned()
    };
    Some((
        body[0],
        PeerAddresses {
            primary: SocketAddrPair {
                addr: read_addr(1),
                port: u16::from_be_bytes([body[17], body[18]]),
            },
            secondary: SocketAddrPair {
                addr: read_addr(19),
                port: u16::from_be_bytes([body[35], body[36]]),
            },
            ntl: None,
        },
    ))
}

/// Parse an inbound `0x4310` room-creation request.
pub fn parse_create_room(body: &[u8]) -> Option<(String, Option<String>)> {
    if body.len() < 65 {
        return None;
    }
    let name =
        String::from_utf8_lossy(body[0..64].split(|b| *b == 0).next().unwrap_or(&[])).into_owned();
    let password = if body[64] == 1 && body.len() >= 80 {
        Some(
            String::from_utf8_lossy(body[65..80].split(|b| *b == 0).next().unwrap_or(&[]))
                .into_owned(),
        )
    } else {
        None
    };
    Some((name, password))
}

/// PES6 and WE2007.
#[derive(Debug, Clone)]
pub struct Pes6Profile {
    framing: Framing,
    variant: pes_proto::Title,
    /// What a player search puts between its markers. See [`SearchEntries`].
    search_entries: SearchEntries,
    /// Where `0x3003`'s bearer token is checked against the account table.
    ///
    /// `None` means every login succeeds against a fresh, unpersisted account
    /// derived from the token itself - the same "every login succeeds"
    /// behaviour this service has always had, made to actually authenticate
    /// the session rather than answer nothing. See [`Self::with_login_gate`].
    login: Option<pes_identity::LoginGate>,
    /// Handed from [`Self::handle_directly`] to [`Self::side_effect`] for one
    /// `0x3003`, so the account resolved while writing the wire reply is the
    /// same one the World is told about a moment later on the same turn.
    ///
    /// A per-connection profile is built fresh for each socket (see
    /// `pes_server`'s `serve`), so this never has to distinguish one
    /// connection's login from another's; only ever one request is in flight
    /// on it at a time, because `handle_directly` and `side_effect` are
    /// called back to back on the same task before the next packet is read.
    pub(crate) pending_login: std::sync::Arc<std::sync::Mutex<Option<PendingLogin>>>,
    /// Added to the lobby byte of `0x4202`. See [`Self::with_lobby_offset`].
    lobby_offset: u16,
    /// The deployment's access rules. See [`crate::access`].
    pub(crate) access: Option<std::sync::Arc<access::AccessPolicy>>,
    /// Where this connection came from, for [`access::AccessPolicy::check_login_ip`].
    /// `None` when nothing set it, which that check treats as unpinnable
    /// rather than as a bypass.
    pub(crate) source: Option<std::net::IpAddr>,
    /// Hand peers the address the connection came from rather than the one
    /// the client reported. See [`Self::with_observed_address`].
    observed_address: bool,
    /// Where a Competition's entrants are sent. See
    /// [`Self::with_competition_server`].
    competition: pes6_compe::Server,
    /// Whether this profile serves PES6's Competition. Off for a title that
    /// borrows this profile and gives the same ids other meanings.
    competitions: bool,
}

/// What a `0x3003` decided, held for `side_effect`: the outcome and the
/// roster hash the login carried.
pub(crate) type PendingLogin = (LoginOutcome, Option<[u8; 16]>);

/// Check a `0x3003`: its credential, then the deployment's access rules (see
/// [`crate::access`]). Returns the `0x3004` code, the outcome and the roster
/// hash.
pub(crate) fn login_decision(
    title: pes_proto::Title,
    gate: Option<&pes_identity::LoginGate>,
    policy: Option<&access::AccessPolicy>,
    body: &[u8],
    peer: Option<std::net::IpAddr>,
) -> ([u8; 4], PendingLogin) {
    let resolved = resolve_login(gate, body);
    link_login(gate, title, &resolved);
    decide_login(title, resolved, policy, body, peer)
}

/// Record at the login that the account is the World user it authenticated
/// as. This family keys a player by the account's own id (READ: the World
/// account `resolve_login` returns), so the link is the identity map.
pub(crate) fn link_login(
    gate: Option<&pes_identity::LoginGate>,
    title: pes_proto::Title,
    outcome: &LoginOutcome,
) {
    if let (Some(gate), LoginOutcome::Ok(account)) = (gate, outcome) {
        gate.link_user(title.as_str(), i64::from(account.id.get()), account.id);
    }
}

/// [`login_decision`] for a credential already resolved.
pub(crate) fn decide_login(
    title: pes_proto::Title,
    resolved: LoginOutcome,
    policy: Option<&access::AccessPolicy>,
    body: &[u8],
    peer: Option<std::net::IpAddr>,
) -> ([u8; 4], PendingLogin) {
    match resolved {
        LoginOutcome::Ok(account) => {
            let roster = access::roster_hash(title, body);
            if let Some(p) = policy {
                // At the user cap a new player is refused; one already online
                // moving between services is not (chosen: refusing it would
                // strand a player halfway through the login sequence).
                if p.at_capacity() && !p.is_online(account.id) {
                    return (login::LOGIN_REFUSED, (LoginOutcome::Refused, None));
                }
                if p.refuse_duplicate_login && p.is_online(account.id) {
                    return (access::LOGIN_ALREADY_ONLINE, (LoginOutcome::Refused, None));
                }
                if p.enforce_roster && roster.is_none() {
                    return (access::LOGIN_ROSTER_REFUSED, (LoginOutcome::Refused, None));
                }
                // A stolen bearer token (see docs/security.md) still resolves
                // to a real account above; this is the only check standing
                // between that and a session. Reuses the plain credential
                // refusal code rather than minting a new one, since nothing
                // establishes how a real client renders a code it has never
                // been sent.
                if !p.check_login_ip(account.id, peer) {
                    return (login::LOGIN_REFUSED, (LoginOutcome::Refused, None));
                }
            }
            (login::OK, (LoginOutcome::Ok(account), roster))
        }
        LoginOutcome::Refused => (login::LOGIN_REFUSED, (LoginOutcome::Refused, None)),
    }
}

/// The World command a successful login becomes.
pub(crate) fn authenticated(conn: ConnId, pending: Option<PendingLogin>) -> Option<Command> {
    match pending {
        Some((LoginOutcome::Ok(account), Some(roster))) => Some(Command::AuthenticatedWithRoster {
            conn,
            account,
            roster,
        }),
        Some((LoginOutcome::Ok(account), None)) => Some(Command::Authenticated {
            conn,
            account,
            profiles: Vec::new(),
        }),
        // A refused login already got its wire reply from `handle_directly`;
        // there is nothing for the World to record.
        Some((LoginOutcome::Refused, _)) | None => None,
    }
}

/// What checking `0x3003`'s credential decided.
#[derive(Debug, Clone)]
pub(crate) enum LoginOutcome {
    Ok(pes_world::model::Account),
    Refused,
}

impl Default for Pes6Profile {
    fn default() -> Self {
        Self::new()
    }
}

impl Pes6Profile {
    pub fn new() -> Self {
        Self {
            framing: Framing::PES6,
            variant: pes_proto::Title::Pes6,
            search_entries: SearchEntries::default(),
            login: None,
            pending_login: std::sync::Arc::new(std::sync::Mutex::new(None)),
            access: None,
            source: None,
            lobby_offset: 0,
            observed_address: false,
            // CHOSEN for a profile nobody configured: loopback on the main
            // service's port.
            competition: pes6_compe::Server::new("127.0.0.1", pes_proto::ports::MAIN_SERVICE),
            competitions: true,
        }
    }

    /// Replace the primary address a client reports in `0x4202` with the one
    /// its connection came from, where that one is routable (see
    /// [`crate::profile_pes2009::resolve_addresses`]). Off by default: a
    /// client behind NAT reports its LAN address, which reaches nobody
    /// outside, but a deployment behind its own NAT sees every player from
    /// one address (chosen to be the operator's call).
    pub fn with_observed_address(mut self, on: bool) -> Self {
        self.observed_address = on;
        self
    }

    /// The address and port a Competition's details give as its server. The
    /// client leaves the lobby service for it once it has entered (READ,
    /// `0xa89a33`), and this service answers the competition's requests too,
    /// so it is this service's own advertised address and port.
    /// Leave PES6's Competition ids to whatever else answers them.
    pub fn without_competitions(mut self) -> Self {
        self.competitions = false;
        self
    }

    /// The cups the panel edits. Without this a profile offers the built-in
    /// set, always open.
    pub fn with_competition_cups(mut self, cups: pes6_compe::SharedCups) -> Self {
        self.competition.cups = cups;
        self
    }

    pub fn with_competition_server(mut self, ip: &str, port: u16) -> Self {
        self.competition.ip = ip.to_owned();
        self.competition.port = port;
        self
    }

    /// The match time PES6's Competition cups announce, in minutes: `default`
    /// for a cup not named in `cups`, `(competition id, minutes)` otherwise.
    /// A value that is not one of [`pes6_compe::MATCH_MINUTES`] announces the
    /// default of [`pes6_compe::DEFAULT_MATCH_MINUTES`].
    pub fn with_competition_match_minutes(mut self, default: u8, cups: Vec<(u32, u8)>) -> Self {
        self.competition.match_minutes = default;
        self.competition.cup_match_minutes = cups;
        self
    }

    /// Where this title's lobbies start in the World's id space: the id of its
    /// first lobby, less one.
    ///
    /// The lobby byte of `0x4202` is a position in the `0x4201` list, counted
    /// from zero (inferred, docs/pes5-pes6-reference-facts.md, section 6), and the captured PES6
    /// session selects the first lobby with a zero (observed,
    /// `corpus/captured-fb-match.jsonl`). The World lists a title's lobbies in
    /// id order with consecutive ids, so the id is the offset plus the
    /// position plus one.
    pub fn with_lobby_offset(mut self, offset: u16) -> Self {
        self.lobby_offset = offset;
        self
    }

    /// The World's id for the lobby at `position` in this title's list.
    pub fn lobby_at(&self, position: u8) -> pes_world::ids::LobbyId {
        pes_world::ids::LobbyId(
            self.lobby_offset
                .saturating_add(u16::from(position))
                .saturating_add(1),
        )
    }

    /// A profile for WE2007, which shares every layout with PES6.
    pub fn we2007() -> Self {
        Self {
            variant: pes_proto::Title::We2007,
            ..Self::new()
        }
    }

    /// Stop computing the digest on packets this profile sends.
    ///
    /// The field is still written at full width, zero-filled, so the frame layout
    /// is unchanged. See [`pes_proto::Framing::sign_outbound`] for what that rests
    /// on and why it is off by default. Inbound packets are still verified.
    pub fn unsigned(mut self) -> Self {
        self.framing = self.framing.unsigned();
        self
    }

    /// Choose what a player search renders between its markers.
    ///
    /// The default is the client's own record (READ).
    pub fn with_search_entries(mut self, entries: SearchEntries) -> Self {
        self.search_entries = entries;
        self
    }

    /// Check `0x3003`'s bearer token against this gate before authenticating
    /// the session.
    pub fn with_login_gate(mut self, gate: pes_identity::LoginGate) -> Self {
        self.login = Some(gate);
        self
    }

    /// Apply `policy` to logins. See [`crate::access`].
    pub fn with_access(mut self, policy: std::sync::Arc<access::AccessPolicy>) -> Self {
        self.access = Some(policy);
        self
    }

    /// Where this connection came from, for `policy`'s IP pinning. A profile
    /// with no source set never gets pinned or refused on that basis; see
    /// [`access::AccessPolicy::check_login_ip`].
    pub fn with_source(mut self, ip: std::net::IpAddr) -> Self {
        self.source = Some(ip);
        self
    }
}

/// What `0x3003`'s bearer token resolves to, checked against `gate` when one
/// is wired.
///
/// Shared by both dialects because the login packet is: PES5 and PES6 carry the
/// same sixteen bytes at [`CREDENTIAL_RANGE`] (inferred).
pub(crate) fn resolve_login(gate: Option<&pes_identity::LoginGate>, body: &[u8]) -> LoginOutcome {
    let Some(bytes) = credential_from_login(body) else {
        // Too short to carry a credential at all. Not a format this
        // service has ever accepted, so it is refused rather than given
        // an ephemeral account.
        return LoginOutcome::Refused;
    };
    let credential = pes_identity::Credential::BearerToken(bytes.to_vec());
    // Used only as a display name, either for a brand-new account this
    // service provisions or for the ephemeral one built below when no
    // backend is configured at all. Nothing reads it as a login name; the
    // client never sends one on this packet.
    let default_name = format!(
        "player-{}",
        pes_identity::bearer_hex(&bytes[..8.min(bytes.len())])
    );
    match gate {
        Some(gate) => match gate.check(&credential, &default_name) {
            pes_identity::Resolution::Ok(account) => LoginOutcome::Ok(to_world_account(account)),
            pes_identity::Resolution::Refused(_) | pes_identity::Resolution::Unknown => {
                LoginOutcome::Refused
            }
        },
        // No backend at all: derive an id from the token itself, so the
        // same token reconnecting within this process's lifetime is
        // consistently the same session, without anything being written
        // to disk. This is the seam a deployment fills in by wiring a
        // gate; see `pes_server`'s `run`, which always does for a real
        // deployment because `Config::database` defaults to `pes.db`.
        None => LoginOutcome::Ok(pes_world::model::Account {
            id: pes_world::ids::UserId(fnv1a(bytes)),
            display_name: pes_world::model::Name::new(default_name),
            external_id: None,
            relay: pes_world::model::RelayPolicy::Direct,
        }),
    }
}

/// [`pes_identity::Account`] carries a [`pes_identity::AccountStatus`] the
/// World does not need: by the time [`Pes6Profile::resolve_login`] has an
/// `Ok`, the account is already known usable.
pub(crate) fn to_world_account(account: pes_identity::Account) -> pes_world::model::Account {
    pes_world::model::Account {
        id: account.id,
        display_name: account.display_name,
        external_id: account.external_id,
        relay: account.relay,
    }
}

/// A small, fast, non-cryptographic hash, for turning a bearer token into a
/// session id when nothing persists accounts at all. Collisions here cost two
/// unrelated unpersisted sessions the same id for as long as the process runs
/// and neither reconnects with the other's token, which is a much narrower
/// window than this hash's real use would need to worry about.
fn fnv1a(bytes: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for b in bytes {
        hash ^= u32::from(*b);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    // Zero is reserved elsewhere as "no account"; a token that hashes to it
    // is vanishingly unlikely but not impossible, and folding it up costs
    // nothing.
    if hash == 0 {
        1
    } else {
        hash
    }
}

impl TitleProfile for Pes6Profile {
    fn framing(&self) -> &Framing {
        &self.framing
    }

    fn describe(&self, id: u16) -> &'static str {
        ids::name(id)
    }

    fn variant(&self) -> pes_proto::Title {
        // WE2007 shares these layouts and is distinguished by its login port, so
        // a deployment serving it constructs this profile with that variant.
        self.variant
    }

    fn render(&self, message: &Message, out: &mut PacketBuf) {
        match message {
            Message::Competition(update) if self.competitions => {
                pes6_compe::render(update, &self.competition, out)
            }
            // Each command is answered on its own reply packet, so a refusal is
            // routed by the operation that failed rather than by the reason.
            Message::Rejected { operation, reason } => {
                // A refused list gets an empty list, not silence. A captured
                // server always answers these with a run, and a client waiting
                // on a begin it never receives hangs exactly the way the
                // unhandled-packet seam exists to prevent. Found by running
                // every service at once and asking an unauthenticated
                // connection for a room list.
                if let Some((id, body)) = quick_match_refusal(*operation) {
                    // Quick match is the one place a refusal is rendered as a
                    // recorded session's ordinary reply rather than as an error code.
                    //
                    // The recorded session cannot refuse either of these: it holds no
                    // search state, so `0x6020` always answers with an empty
                    // `0x6021` and `0x6023` always reaches the default handler,
                    // which sends four zero bytes. Sending an error status
                    // instead would put four bytes on `0x6021` where every
                    // successful search sends none, and a client reading a fixed
                    // size would see one of the two wrong.
                    //
                    // This is not the silence the seam exists to prevent. The
                    // client is answered on the packet it is waiting for, and a
                    // refused search then learns from `0x6030` that no room was
                    // found, which is the same exchange a search matching nobody
                    // produces. The refusal still reaches the log.
                    out.push(id, body);
                } else if matches!(operation, Operation::ListMail | Operation::ListInbox) {
                    mail::write_refused_list(out, error_code(*reason));
                } else if matches!(operation, Operation::ListSentMail) {
                    // The inbox half was refused too and already ended the
                    // list.
                } else if matches!(operation, Operation::ReadMail) {
                    out.push(ids::MAIL_READ_REPLY, &status_body(error_code(*reason)));
                } else if matches!(operation, Operation::DeleteMail | Operation::DeleteSentMail) {
                    out.push(ids::MAIL_DELETE_REPLY, &status_body(error_code(*reason)));
                } else if matches!(operation, Operation::RequestPeerAddresses) {
                    // The same empty markers a successful run has.
                    out.push(ids::PEER_ADDR_BEGIN, &[]);
                    out.push(ids::PEER_ADDR_END, &[]);
                } else if let Some((begin, end)) = empty_list_for(*operation) {
                    out.push(begin, &status_body(STATUS_OK));
                    out.push(end, &status_body(STATUS_OK));
                } else if let Some((id, body)) = pes6_refusal(*operation, *reason) {
                    out.push(id, &body);
                } else if let Some(id) = reply_packet_for(*operation) {
                    out.push(id, &status_body(error_code(*reason)));
                    // The PES6 client has no case for `0x4505` (READ,
                    // corpus/pes6/reference/message-table.txt): a refused
                    // request leaves the asker on "Awaiting opponent's reply"
                    // until `0x4506` or `0x450a` arrives. `0x450a` is the
                    // failure the World already sends on a decline; sending it
                    // here as well ends the wait (INFERRED: it goes to whoever
                    // made the offer).
                    if *operation == Operation::AddFriend {
                        out.push(ids::FRIEND_OFFER_FAILED, &status_body(error_code(*reason)));
                    }
                }
            }
            // The client's own 96-byte record; see `profile_select_lobby_body`.
            Message::LobbyProfileSelected(profile) => {
                out.push(
                    ids::PROFILE_SELECT_LOBBY_REPLY,
                    &profile_select_lobby_body(profile),
                );
                out.push_with(ids::PROFILE_SELECT_LOBBY_INFO, |b| {
                    b.extend_from_slice(&status_body(STATUS_OK));
                    b.extend_from_slice(&lobby::profile_info_body(&profile_info_from(profile)));
                });
            }
            // The second byte is the requester's participant slot, or `ff`
            // (inferred, docs/pes5-pes6-reference-facts.md, section 7).
            Message::ParticipationAcknowledged {
                requested, slot, ..
            } => {
                out.push_with(ids::PARTICIPATE_TOGGLE_REPLY, |b| {
                    b.extend_from_slice(&status_body(STATUS_OK));
                    b.push(u8::from(*requested));
                    b.push(participate_byte(*slot));
                });
            }
            // Four zero bytes, the shape of the captured session; the request
            // byte appended is the alternative (inferred,
            // docs/pes5-pes6-reference-facts.md, section 7).
            Message::SpectatingAcknowledged => {
                out.push(ids::ROOM_SPECTATOR_TOGGLE_REPLY, &status_body(STATUS_OK))
            }
            // The new phase, one byte: side selection is 2, so a step is two
            // less than the phase it reaches (inferred, docs/pes5-pes6-reference-facts.md, section 7).
            Message::MatchSetupAdvanced { step } => {
                out.push(ids::ROOM_PHASE, &[setup_phase(*step)])
            }
            Message::ReadyAcknowledged => {
                out.push(ids::READY_TOGGLE_REPLY, &status_body(STATUS_OK))
            }
            Message::FavouritePlayerSet => {
                out.push(ids::FAVOURITE_PLAYER_SET_REPLY, &status_body(STATUS_OK))
            }
            // Either the profile id, meaning "settings follow", or the word that
            // means none are stored. Then the blobs themselves, on the same id
            // the client uploaded them with.
            Message::Settings { profile, blobs } => write_settings(out, *profile, blobs),
            Message::LobbyJoined { .. } => out.push(0x4203, &status_body(STATUS_OK)),

            // --- Quick match ---
            //
            // The acknowledgement is empty and the rest are four bytes. That is
            // not an inconsistency, it is what the recorded session carries;
            // see `QUICK_MATCH_SEARCH_REPLY_BODY`.
            Message::QuickMatchSearching => {
                out.push(ids::QUICK_GAME_SEARCH_REPLY, &QUICK_MATCH_SEARCH_REPLY_BODY)
            }
            Message::QuickMatchCancelled => {
                out.push(ids::QUICK_GAME_CANCEL_REPLY, &QUICK_MATCH_NOTICE_BODY)
            }
            // Carries no room id. The client asks for that separately with
            // `0x6030`, which is the only reason that request exists.
            Message::QuickMatchFound { .. } => {
                out.push(ids::QUICK_GAME_FOUND, &QUICK_MATCH_NOTICE_BODY)
            }
            // The opponent's record, not a room to join. Without an opponent
            // the result word alone tells the client the search is over.
            Message::QuickMatchRoom {
                opponent: Some(opponent),
                ..
            } => {
                out.push(ids::QUICK_GAME_RESULT, &quick_match_result_body(opponent));
            }
            Message::QuickMatchRoom { opponent: None, .. } => {
                out.push(ids::QUICK_GAME_RESULT, &QUICK_MATCH_NO_ROOM.to_be_bytes());
            }
            Message::QuickMatchReported(report) => {
                let reply = match report {
                    QuickMatchReport::TeamSelected { .. }
                    | QuickMatchReport::TeamsSelected { .. } => ids::QUICK_MATCH_TEAM + 1,
                    QuickMatchReport::Ready { .. } => ids::QUICK_MATCH_READY + 1,
                    QuickMatchReport::State { .. } => ids::QUICK_MATCH_STATE + 1,
                    QuickMatchReport::Goal { .. }
                    | QuickMatchReport::GoalBy { .. }
                    | QuickMatchReport::ShootoutGoal { .. } => ids::QUICK_MATCH_GOAL + 1,
                    QuickMatchReport::LinkLost => ids::QUICK_MATCH_LINK_LOST + 1,
                    QuickMatchReport::SetupLeft => ids::QUICK_MATCH_SETUP_LEFT + 1,
                    QuickMatchReport::Exit => ids::QUICK_MATCH_EXIT + 1,
                };
                out.push(reply, &status_body(STATUS_OK))
            }
            // The room match's points table on the quick match's id. The client
            // reads the same status, four 22-byte entries and two 10-byte
            // group entries from it (`0xb6dd00`).
            Message::QuickMatchEnded {
                participants,
                lines,
            } => out.push(
                ids::QUICK_MATCH_POINTS,
                &match_points_body(participants, lines),
            ),
            // The sender's settings on the same id to the other player, as
            // `0x4350` is relayed in a room; the sender's own answer is the
            // u32 status `0x6041`'s parser reads (`0xb6fb10`).
            Message::QuickMatchSettings(settings) => out.push(ids::QUICK_MATCH_SETTINGS, settings),
            Message::QuickMatchSettingsTaken => {
                out.push(ids::QUICK_MATCH_SETTINGS + 1, &status_body(STATUS_OK))
            }
            // The other player's sides behind a zero byte, as the room's
            // `0x436b` (READ: `0x60a2`'s parser reads a u8 and the two
            // entries `0x60a0` carries); the options unchanged on `0x60b2`.
            // The sender's answers are the u32 status `0x60a1`/`0x60b1` read.
            Message::QuickMatchRelayed {
                kind: pes_world::command::QuickMatchRelay::Sides,
                body,
            } => out.push_with(ids::QUICK_MATCH_SIDES_RELAY, |b| {
                b.extend_from_slice(&player_settings_body(body))
            }),
            Message::QuickMatchRelayed {
                kind: pes_world::command::QuickMatchRelay::Options,
                body,
            } => out.push(ids::QUICK_MATCH_OPTIONS_RELAY, body),
            Message::QuickMatchRelayTaken { kind } => {
                let id = match kind {
                    pes_world::command::QuickMatchRelay::Sides => ids::QUICK_MATCH_SIDES,
                    pes_world::command::QuickMatchRelay::Options => ids::QUICK_MATCH_OPTIONS,
                };
                out.push(id + 1, &status_body(STATUS_OK))
            }
            Message::QuickMatchReadyChanged { profile, code } => out
                .push_with(ids::QUICK_MATCH_READY_NOTICE, |b| {
                    b.extend_from_slice(&ready_notice_body(profile.get(), *code))
                }),
            // The server's `0x60c0`: its parser (`0xb6fd50`) reads no body.
            Message::QuickMatchOpponentLeft => out.push(ids::QUICK_MATCH_LINK_LOST, &[]),
            // The room match's twin of the line above: `0x437e` reaches the
            // same client handler (READ, `0xa5883d`), whose parser (`0xb6d480`)
            // reads no body.
            Message::RoomSetupAbandoned => out.push(ids::ROOM_SETUP_ABANDONED, &[]),
            Message::QuickMatchLegacyEmpty => {
                out.push(QUICK_MATCH_LEGACY_REPLY, &QUICK_MATCH_LEGACY_BODY)
            }
            Message::LegacyQuickMatch(inner) => render_legacy_quick_match(inner, out),

            // A bounded run, like every other list. Entries are deliberately not
            // rendered: see `write_player_search`.
            Message::PlayerSearchResults(found) => {
                write_player_search(out, found, self.search_entries)
            }

            // --- Friends and blocking ---
            //
            // Every acknowledgement here is a four-byte status. That is not an
            // assumption: all six were probed against the recorded session,
            // which answers each of them at four bytes.
            Message::FriendRequestSent => out.push(ids::FRIEND_ADD_REPLY, &status_body(STATUS_OK)),
            Message::FriendRequestReceived { from } => {
                out.push(ids::FRIEND_OFFER, &from.get().to_be_bytes())
            }
            Message::FriendRequestAnswered => {
                out.push(ids::FRIEND_RESPOND_REPLY, &status_body(STATUS_OK))
            }
            Message::FriendRequestAccepted => {
                out.push(ids::FRIEND_ADD_ACCEPTED, &status_body(STATUS_OK))
            }
            Message::FriendRequestFailed { reason } => out.push(
                ids::FRIEND_OFFER_FAILED,
                &status_body(friend_failure_code(*reason)),
            ),
            Message::FriendRequestCancelled => {
                out.push(ids::FRIEND_CANCEL_REPLY, &status_body(STATUS_OK))
            }
            Message::FriendRemoved { .. } => {
                out.push(ids::FRIEND_REMOVE_REPLY, &status_body(STATUS_OK))
            }
            Message::PlayerBlocked => out.push(ids::PLAYER_BLOCK_REPLY, &status_body(STATUS_OK)),
            Message::PlayerUnblocked => {
                out.push(ids::PLAYER_UNBLOCK_REPLY, &status_body(STATUS_OK))
            }
            Message::FriendList(entries) => write_friend_list(out, entries),
            // One entry into the client's friend list, pushed after a change
            // (READ, parser `0xb6b480`: u32 profile id, u8 flag, name[48],
            // kept in the first free of 70 slots; flag 0 counts a friend and
            // anything else the other list, which is taken to be the blocked
            // one, inferred).
            Message::FriendListEntryAdded(entry) => out.push_with(0x4524, |b| {
                b.extend_from_slice(&menu_friend_record(
                    entry.profile.get(),
                    u8::from(entry.blocked),
                    entry.name.as_str(),
                ))
            }),
            // A player left the room (READ, parser `0xb713b0`: u32 status,
            // u32 profile id, u8 the parser reads and does not use; it takes
            // the player out of the room's member, address and participant
            // tables). Sent before the room record and the lobby player
            // record, as the room exit already orders them.
            Message::RoomOccupantLeft { profile, .. } => out.push_with(0x4331, |b| {
                b.extend_from_slice(&[0; 4]);
                b.extend_from_slice(&profile.get().to_be_bytes());
                b.push(0);
            }),
            // One entry out of it (READ, parser `0xb6b560`: u32 profile id).
            Message::FriendListEntryRemoved { profile } => {
                out.push(0x4525, &profile.get().to_be_bytes())
            }
            // The network-menu answer: a status that empties the client's
            // list, the entries in `0x3084` packets of 53-byte rows (id, flag,
            // name) and an empty end. READ (parser `0xb6b3c0`): up to 70 rows
            // are kept and a flag of 0 counts a friend, anything else the
            // other list. The Block Chat screen is drawn from that list, so
            // blocked players ride along with flag 1; leaving them out emptied
            // the screen after every block (OBSERVED, "Not registered.").
            Message::MenuFriendList(entries) => {
                out.push(0x3082, &status_body(STATUS_OK));
                let rows: Vec<Vec<u8>> = entries
                    .iter()
                    .take(MENU_FRIEND_ROWS_KEPT)
                    .map(|e| {
                        menu_friend_record(e.profile.get(), u8::from(e.blocked), e.name.as_str())
                    })
                    .collect();
                for chunk in rows.chunks(MENU_FRIEND_ROWS_PER_PACKET) {
                    out.push(0x3084, &chunk.concat());
                }
                out.push(0x3086, &[]);
            }
            // Unreachable from this dialect, which lists `0x4780` through
            // `Command::ListMail`, and rendered on the client's ids anyway so
            // nothing this profile sends lands on an id the client drops.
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
                mail::write_list(out, &mails);
            }
            Message::MailSent { .. } => out.push(ids::MAIL_SEND_REPLY, &status_body(STATUS_OK)),
            // One `0x4780` answer: the status and the received mail, then the
            // sent mail flagged for the outbox and the end marker.
            Message::MailList {
                folder: pes_world::model::MailFolder::Inbox,
                mails,
            } => mail::write_received(out, mails, mail::NAME_LEN, mail::MAX_LISTED),
            Message::MailList {
                folder: pes_world::model::MailFolder::Sent,
                mails,
            } => mail::write_sent(out, mails, mail::NAME_LEN, mail::MAX_LISTED),
            Message::MailDetail { .. } => out.push(ids::MAIL_READ_REPLY, &status_body(STATUS_OK)),
            Message::MailDeleted { .. } => {
                out.push(ids::MAIL_DELETE_REPLY, &status_body(STATUS_OK))
            }

            // --- Groups ---
            //
            // Four bytes on every acknowledgement except the leadership answer,
            // which is five. See `LEADERSHIP_REPLY_LEN`.
            Message::GroupCreated { .. } => {
                out.push(ids::GROUP_CREATE_REPLY, &status_body(STATUS_OK))
            }
            Message::GroupApplied => out.push(ids::GROUP_APPLY_REPLY, &status_body(STATUS_OK)),
            Message::GroupApplicationCancelled => {
                out.push(ids::GROUP_APPLY_CANCEL_REPLY, &status_body(STATUS_OK))
            }
            Message::GroupApplicantDecided => {
                out.push(ids::GROUP_APPLICANT_DECIDE_REPLY, &status_body(STATUS_OK))
            }
            Message::GroupInviteSent => out.push(ids::GROUP_INVITE_REPLY, &status_body(STATUS_OK)),
            Message::GroupInviteReceived { from } => {
                out.push(ids::GROUP_INVITE_OFFER, &from.get().to_be_bytes())
            }
            Message::GroupInviteAnswered => {
                out.push(ids::GROUP_INVITE_RESPOND_REPLY, &status_body(STATUS_OK))
            }
            Message::GroupInviteResolved { outcome } => write_invite_outcome(out, *outcome),
            Message::GroupInviteCancelled => {
                out.push(ids::GROUP_INVITE_CANCEL_REPLY, &status_body(STATUS_OK))
            }
            Message::GroupMemberKicked => out.push(ids::GROUP_KICK_REPLY, &status_body(STATUS_OK)),
            Message::GroupMessagePosted => {
                out.push(ids::GROUP_MESSAGE_REPLY, &status_body(STATUS_OK))
            }
            Message::LeadershipOffered => {
                out.push(ids::GROUP_LEADER_OFFER_REPLY, &status_body(STATUS_OK))
            }
            Message::LeadershipOfferReceived { from } => {
                out.push(ids::GROUP_LEADER_OFFERED, &from.get().to_be_bytes())
            }
            // The five-byte one.
            Message::LeadershipAnswered => out.push(
                ids::GROUP_LEADER_RESPOND_REPLY,
                &[0u8; LEADERSHIP_REPLY_LEN],
            ),
            // One byte, not a status.
            Message::LeadershipResolved { accepted } => out.push(
                ids::GROUP_LEADER_RESOLVED,
                &[if *accepted {
                    LEADERSHIP_ACCEPTED
                } else {
                    LEADERSHIP_DECLINED
                }],
            ),
            Message::GroupLeft => out.push(ids::GROUP_LEAVE_REPLY, &status_body(STATUS_OK)),
            Message::GroupDisbanded => out.push(ids::GROUP_DISBAND_REPLY, &status_body(STATUS_OK)),
            Message::InvitePermissionChanged => {
                out.push(ids::GROUP_PERMISSION_TOGGLE_REPLY, &status_body(STATUS_OK))
            }
            Message::RecruitingChanged => {
                out.push(ids::GROUP_RECRUITING_SET_REPLY, &status_body(STATUS_OK))
            }
            Message::GroupCommentChanged => {
                out.push(ids::GROUP_COMMENT_SET_REPLY, &status_body(STATUS_OK))
            }
            Message::GroupInfo(detail) => write_group_info(out, detail),
            Message::GroupSearchResults(found) => write_group_search(out, found),
            Message::GroupMemberList(members) => write_group_members(out, members),
            Message::ApplicantList(applicants) => write_group_applicants(out, applicants),
            Message::GroupMatchList(_) => {
                out.push(ids::GROUP_MATCHES_BEGIN, &status_body(STATUS_OK));
                out.push(ids::GROUP_MATCHES_END, &status_body(STATUS_OK));
            }
            Message::GroupBanList(rows) => write_group_bans(out, rows),
            Message::GroupBanLifted => out.push(ids::GROUP_UNBAN_REPLY, &status_body(STATUS_OK)),
            Message::LeadershipOfferCancelled => {
                out.push(ids::GROUP_LEADER_CANCEL_REPLY, &status_body(STATUS_OK))
            }
            Message::GroupPostKeyHandled => {
                out.push(ids::GROUP_POST_BY_KEY_REPLY, &status_body(STATUS_OK))
            }
            Message::GroupPostIdHandled => {
                out.push(ids::GROUP_POST_BY_ID_REPLY, &status_body(STATUS_OK))
            }
            // The match time follows once the room has game settings
            // (inferred); the client reads that byte on success.
            Message::RoomJoined { match_time, .. } => out.push_with(0x4321, |b| {
                b.extend_from_slice(&status_body(STATUS_OK));
                b.extend(match_time);
            }),
            Message::RoomList(rooms) => {
                let states: Vec<RoomState> = rooms.iter().map(room_state_from).collect();
                write_room_list(out, &states);
            }
            Message::RoomUpdated(detail) => {
                out.push_with(0x4306, |body| {
                    body.extend_from_slice(&room_state_body(&room_state_from(detail)))
                });
                write_room_closed(out, detail);
            }
            // Four zero bytes to the leaver. Inferred,
            // docs/pes5-pes6-reference-facts.md, section 7.
            Message::RoomLeft { .. } => out.push(ids::ROOM_EXIT_REPLY, &status_body(STATUS_OK)),
            // The lobby's player records: the arriving player's own and
            // everyone else's on `0x4220`, a departure as the profile id on
            // `0x4221`, and a move into or out of a room on `0x4222` with the
            // room id in the record. Observed in the captured PES6 session
            // for `0x4220` and `0x4222`; `0x4221` is inferred, docs/pes5-pes6-reference-facts.md,
            // section 7.
            Message::LobbyOccupantArrived { profile } => out
                .push_with(ids::LOBBY_USER_ARRIVED, |body| {
                    body.extend_from_slice(&lobby::player_info_body(&player_info_from(profile)))
                }),
            Message::LobbyOccupantLeft { profile } => {
                out.push(ids::LOBBY_USER_LEFT, &profile.get().to_be_bytes())
            }
            //
            // A player back in the lobby is written with room zero, as the
            // user list writes a player not in a room (inferred). The room just
            // left and `ff ff ff ff` are the alternatives; neither is taken,
            // since the PES6 record has no in-room flag to tell the reader which
            // it is (chosen).
            Message::LobbyOccupantMoved {
                profile,
                room,
                seated,
            } => out.push_with(ids::LOBBY_USER_MOVED, |body| {
                let info = lobby::PlayerInfo {
                    room: if *seated { room.get() } else { 0 },
                    ..player_info_from(profile)
                };
                body.extend_from_slice(&lobby::player_info_body(&info))
            }),
            Message::ChatPosted(chat) => {
                out.push_with(ids::CHAT_REPLY, |body| {
                    // The scope and four bytes the request carried, echoed. A
                    // line no request produced goes out as lobby chat with
                    // zeros, which is what the recorded session carries for lines
                    // it originates itself.
                    let (scope, opaque) = match chat.echo {
                        Some([a, b, c, d, e, f]) => (
                            ChatScope::from_code(u16::from_be_bytes([a, b])),
                            [c, d, e, f],
                        ),
                        None => (ChatScope::Lobby, [0; 4]),
                    };
                    body.extend_from_slice(&chat_body(
                        scope,
                        opaque,
                        chat.from.get(),
                        chat.from_name.as_str(),
                        &chat.text,
                    ))
                });
            }
            // Layouts below were verified against captures long before anything
            // could produce them. Wiring them is what makes a match reachable
            // over the wire rather than only inside the domain.
            Message::MatchStarting { participants } => {
                out.push_with(0x4362, |body| {
                    let ids: Vec<i32> = participants.iter().map(|p| p.get()).collect();
                    body.extend_from_slice(&match_start_body(&ids))
                });
            }
            // Observed in the captured PES6 session: four zero bytes to the
            // sender, then the sides to the room.
            // Four zero bytes to the starter, after `0x4362` to the room
            // (inferred); the client's
            // room dispatcher consumes `0x4361`.
            Message::MatchStartAcknowledged => out.push(0x4361, &status_body(STATUS_OK)),
            Message::MatchStateAcknowledged => out.push(0x4378, &status_body(STATUS_OK)),
            Message::LagOutAcknowledged => out.push(0x437c, &status_body(STATUS_OK)),
            Message::Accepted { operation } => {
                if let Some(id) = reply_packet_for(*operation) {
                    out.push(id, &status_body(STATUS_OK));
                }
            }
            Message::SidesAcknowledged => {
                out.push(ids::PLAYER_SETTINGS_SET_REPLY, &status_body(STATUS_OK))
            }
            // The request as the client sent it, behind a zero byte, which is
            // what the recorded session forwards. Re-encoding it from `slots` lost
            // each slot's team-leader byte and the `ff` side of an empty slot,
            // and a real PES6 client then opened team selection with nobody
            // controlling either team (observed, 2026-09-29).
            Message::SidesAssigned { request, .. } => {
                out.push_with(ids::PLAYER_SETTINGS_RELAY, |body| {
                    body.extend_from_slice(&player_settings_body(request))
                });
            }
            // Inferred, docs/pes5-pes6-reference-facts.md, section 7.
            Message::GameSettingsAcknowledged => {
                out.push(ids::GAME_SETTINGS_SET_REPLY, &status_body(STATUS_OK))
            }
            Message::GameSettings(settings) => out.push(ids::GAME_SETTINGS_RELAY, settings),
            // Every occupant, each with its room position and its participant
            // slot or `ff` (inferred,
            // docs/pes5-pes6-reference-facts.md, section 7).
            Message::ParticipationChanged { occupants } => {
                out.push_with(ids::PARTICIPATION_STATUS, |body| {
                    body.extend_from_slice(&participation_status_body(&participation_entries(
                        occupants,
                    )))
                });
            }
            // The byte the sender sent, unchanged (inferred,
            // docs/pes5-pes6-reference-facts.md, section 7).
            Message::ReadyChanged { profile, code, .. } => {
                out.push_with(0x4371, |body| {
                    body.extend_from_slice(&ready_notice_body(profile.get(), *code))
                });
            }
            // Nothing: `0x3004` has already gone out from `handle_directly`,
            // which is the only path to `Command::Authenticated` and so to this
            // message. Rendering it as well sent the reply twice where a
            // recorded session sends it once (`tests/room_and_login_wire.rs`).
            // The profile list is not bundled either: the recorded session carries
            // `0x3012` only when the client asks with `0x3010`.
            Message::LoggedIn { .. } => {}
            // Both are answered with a bare status. The client re-reads the
            // list with 0x3010 afterwards rather than being told the new id.
            Message::ProfileCreated { .. } => out.push(0x3022, &status_body(STATUS_OK)),
            Message::ProfileDeleted { .. } => out.push(0x3032, &status_body(STATUS_OK)),
            Message::ProfileList(profiles) => {
                out.push_with(0x3012, |body| {
                    body.extend_from_slice(&profile_list_body(profiles))
                });
            }
            // The selected profile's record when the World built one, the
            // name alone otherwise.
            Message::ProfileSelected { name, detail, .. } => {
                let body = match detail {
                    Some(p) => profile_selected_record_body(&profile_info_from(p)),
                    None => profile_selected_body(name.as_str()),
                };
                out.push(0x3042, &body);
            }
            // A seated player's record carries the room id (inferred,
            // docs/pes5-pes6-reference-facts.md, section 7).
            Message::LobbyUserList { users, seated } => {
                out.push(0x4211, &status_body(STATUS_OK));
                for user in users {
                    out.push_with(0x4212, |body| {
                        let info = lobby::PlayerInfo {
                            room: seated_room(seated, user.id),
                            ..player_info_from(user)
                        };
                        body.extend_from_slice(&lobby::player_info_body(&info))
                    });
                }
                out.push(0x4213, &status_body(STATUS_OK));
            }
            Message::ProfileDetail(profile) => {
                out.push_with(0x4103, |body| {
                    body.extend_from_slice(&status_body(STATUS_OK));
                    body.extend_from_slice(&lobby::profile_info_body(&profile_info_from(profile)));
                });
            }
            Message::PeerLocation { peer } => write_peer_location(out, peer.as_ref()),
            // This used to send PES5's 46-byte record here unconditionally. A real
            // PES6 client's own `0x3072` parser (`0xb76fd0`, see
            // `pes6_match_result_rows`) reads a 341-byte record, not PES5's;
            // scoped to `Title::Pes6` because that dump is the only evidence,
            // and every other fixed-binary title still gets PES5's layout,
            // which is what its own client was captured accepting.
            // `0x3071` status, a row per match on `0x3072`, `0x3073` end
            // (observed for the empty case, which the recorded session carries as
            // the two markers alone).
            Message::PlayerRecord(record) => {
                out.push(0x3071, &status_body(STATUS_OK));
                if self.variant == pes_proto::Title::Pes6 {
                    for row in pes6_match_result_rows(record) {
                        out.push(profile_pes5::MATCH_RESULTS_REPLY, &row);
                    }
                } else {
                    for row in pes5::match_result_rows(record) {
                        out.push(profile_pes5::MATCH_RESULTS_REPLY, &row);
                    }
                }
                out.push(0x3073, &status_body(STATUS_OK));
            }
            // A goal is acknowledged and the room then receives fresh room state,
            // which the World broadcasts separately. This server sent nothing at
            // all here: the reply id was in the refusal table, so a rejected
            // goal was answered and an accepted one was not. The bytes have been
            // in the corpus since it was recorded.
            Message::GoalRecorded => out.push(ids::GOAL_SCORED_REPLY, &status_body(STATUS_OK)),
            // Four zeros here, where PES5 sends a one on its own packet id. A
            // recorded session answers the picker and then pushes fresh room state to
            // the room, which the World produces separately; see
            // `TitleSpec::publishes_team_selection`.
            Message::TeamSelected { .. } => {
                out.push(ids::TEAM_SELECTED_REPLY, &status_body(STATUS_OK))
            }
            // The points table in answer to `0x4383` (layout READ from the
            // client, `0xb6dd00`), filled from the World's standings.
            Message::MatchExited {
                participants,
                lines,
            } => out.push(ids::MATCH_POINTS, &match_points_body(participants, lines)),
            // The room hears the new owner's profile id; the requester's own
            // `0x434a` is `Message::Accepted` (inferred, and the client's room
            // dispatcher consumes `0x434c`).
            Message::RoomOwnerChanged { owner, .. } => out.push(0x434c, &owner.get().to_be_bytes()),
            Message::RoomSettings(settings) => out.push(ids::ROOM_SETTINGS_RELAY, settings),
            Message::SpectatorInfo(info) => out.push(ids::SPECTATOR_INFO_RELAY, info),
            Message::LobbyList(lobbies) => {
                out.push_with(0x4201, |body| {
                    body.extend_from_slice(&lobby_list_body(lobbies))
                });
            }
            // Peers are sent as a marker, one record each, then a closing marker.
            // The run is what makes coalescing worth having: a full room is a
            // dozen packets that must leave as one write.
            // Players already in the room are told about one arrival with a
            // single `0x4330`; the client adds a room member only from that
            // packet (read from the client: its `0x4330` parser writes the room
            // member table, its `0x4347` parser only the address table).
            Message::PeerAddresses {
                peers,
                arrived: Some(joiner),
                ..
            } if peers.iter().any(|p| p.profile == *joiner) => {
                let peer = peers
                    .iter()
                    .find(|p| p.profile == *joiner)
                    .expect("checked by the guard");
                out.push(ids::PEER_ADDR_NOTIFY, &peer_notify_body(peer));
            }
            Message::PeerAddresses { peers, .. } => {
                out.push(ids::PEER_ADDR_BEGIN, &[]);
                for peer in peers {
                    out.push_with(ids::PEER_ADDR_RECORD, |body| {
                        write_peer_record(body, PEER_RECORD_PAD, peer)
                    });
                }
                out.push(ids::PEER_ADDR_END, &[]);
            }
            // Layouts below this point are not yet verified against a captured
            // server, so they are deliberately not rendered. Adding a guess would
            // hang the client rather than fail visibly.
            _ => {}
        }
    }

    fn parse(&self, conn: ConnId, packet: &Packet) -> Parsed {
        if let Some(command) =
            pes6_compe::parse(conn, packet, &self.competition).filter(|_| self.competitions)
        {
            return Parsed::from_body(command);
        }
        let body = &packet.body;
        Parsed::from_body(match packet.id {
            // Answered in `handle_directly`, which can write the wire reply a
            // credential check needs and hand the resolved account to
            // `side_effect` on the same turn; `parse` can do neither. Reaching
            // here at all means `handle_directly` already claimed this id, so
            // this arm is unreachable from the real dispatch path and exists
            // only for a caller that calls `parse` directly. Consumed rather
            // than unhandled either way: nothing is missing.
            ids::LOGIN_AUTH => return Parsed::Consumed,

            // No length guard on the arm. A guard would push a short body down to
            // the wildcard, where it would be recorded as an id nobody has
            // implemented, which is the opposite of the truth and would send
            // whoever reads the coverage report to write a handler that already
            // exists.
            ids::PROFILE_SELECT => be_i32(body).map(|profile| Command::SelectProfile {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),

            // Lobby selection carries the peer addresses, so it produces two
            // commands' worth of information. The addresses are reported first
            // because a join that lands before them would publish an empty record.
            // The lobby byte counts from zero; see `with_lobby_offset`.
            ids::LOBBY_SELECT => parse_lobby_select(body).map(|(position, addresses)| {
                Command::JoinLobbyReportingAddresses {
                    conn,
                    lobby: self.lobby_at(position),
                    addresses: if self.observed_address {
                        crate::profile_pes2009::resolve_addresses(addresses, self.source)
                    } else {
                        addresses
                    },
                }
            }),

            ids::PROFILES_GET => Some(Command::ListProfiles { conn }),

            // Slot index, then a NUL-padded 48-byte name (READ, `0xb76b80`).
            // Creation names one of a fixed set of slots rather than
            // appending, which is why the request carries an index.
            ids::PROFILE_CREATE => parse_create_profile_up_to(body, PES6_CREATE_NAME_LEN)
                .map(|(slot, name)| Command::CreateProfile { conn, slot, name }),

            ids::PROFILE_DELETE => body
                .first()
                .map(|slot| Command::DeleteProfile { conn, slot: *slot }),
            ids::LOBBY_LIST_GET => Some(Command::ListLobbies { conn }),
            ids::ROOM_LIST_GET => Some(Command::ListRooms { conn }),
            ids::LOBBY_USER_LIST_GET => Some(Command::ListLobbyUsers { conn }),

            ids::PROFILE_GET => be_i32(body).map(|profile| Command::GetProfileDetail {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),

            // A profile id. An empty run (see `login::FIXED`'s old `0x3070`
            // row) is the recorded session's choice, not evidence the field does
            // not exist on the wire, so this dialect answers from the World's
            // own record instead (layout: `pes6_match_result_rows`, READ).
            ids::MATCH_RESULTS_GET => be_i32(body).map(|profile| Command::GetPlayerRecord {
                conn,
                profile: pes_world::ids::ProfileId(profile),
                view: pes_world::records::RecordView::MatchResults,
            }),

            // Named a ping, but nothing is measured: the reply is the same
            // address pair the peer-address exchange carries.
            ids::PING => be_i32(body).map(|profile| Command::LookupPeer {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),

            ids::ROOM_SET_OWNER => be_i32(body).map(|profile| Command::SetRoomOwner {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),

            // One request renames and sets the password, so omitting the flag
            // clears the password rather than leaving it.
            ids::ROOM_SET_NAME => {
                lobby::parse_rename(body).map(|(name, password)| Command::SetRoomName {
                    conn,
                    name,
                    password,
                })
            }

            ids::ROOM_SETTINGS_RELAY => Some(Command::RelayRoomSettings {
                conn,
                settings: body.to_vec(),
            }),

            // Connection details for the players in a match, forwarded to the
            // people watching rather than to everyone.
            ids::SPECTATOR_INFO_RELAY => Some(Command::RelaySpectatorInfo {
                conn,
                info: body.to_vec(),
            }),

            ids::PROFILE_SELECT_LOBBY => body
                .first()
                .map(|slot| Command::SelectProfileSlot { conn, slot: *slot }),
            // The challenge flow. PES6 has no way to start one, since it joins
            // rooms directly, but the recorded session registers these handlers for it
            // by inheritance and a client that somehow sent one would otherwise
            // be refused. They mean the same thing in both dialects.
            profile_pes5::CHALLENGE_RESPOND => body.first().map(|b| Command::RespondToChallenge {
                conn,
                accept: *b == 1,
            }),
            profile_pes5::CHALLENGE_CANCEL => Some(Command::CancelChallenge { conn }),
            ids::FAVOURITE_PLAYER_SET => {
                be_i32(body).map(|player| Command::SetFavouritePlayer { conn, player })
            }
            // Byte 2 selects the slot. The recorded session compares it against 3 and
            // nobody has documented why, so the comparison is copied and the
            // reason is not invented.
            ids::SETTINGS_UPLOAD => Some(Command::UploadSettings {
                conn,
                slot: u8::from(body.get(2) != Some(&SETTINGS_FIRST_SLOT)),
                blob: body.to_vec(),
            }),
            ids::SETTINGS_GET => Some(Command::RequestSettings { conn }),
            ids::PROFILE_COMMENT_SET => Some(Command::SetComment {
                conn,
                comment: String::from_utf8_lossy(body.split(|b| *b == 0).next().unwrap_or(&[]))
                    .into_owned(),
            }),

            ids::ROOM_CREATE => {
                parse_create_room(body).map(|(name, password)| Command::CreateRoom {
                    conn,
                    name,
                    password,
                    capacity: None,
                })
            }

            ids::ROOM_JOIN => be_i32(body).map(|room| Command::JoinRoom {
                conn,
                room: pes_world::ids::RoomId(room),
                // The password is optional. A body carrying only the room id is
                // a join to an open room, not a malformed request.
                password: (body.len() >= 19)
                    .then(|| {
                        String::from_utf8_lossy(
                            body[4..19].split(|b| *b == 0).next().unwrap_or(&[]),
                        )
                        .into_owned()
                    })
                    .filter(|p| !p.is_empty()),
            }),

            // --- Match lifecycle ---
            //
            // Request layouts read from the recorded session's PES6 handlers.
            // Every one of these was previously unparsed, so the domain modelled
            // a match nothing could drive.
            ids::MATCH_START => Some(Command::StartMatch { conn }),

            // One byte: 1 to take part, anything else to stop.
            ids::ROOM_PARTICIPATE_TOGGLE => body.first().map(|b| Command::SetParticipation {
                conn,
                participation: if *b == 1 {
                    pes_world::model::Participation::Playing
                } else {
                    pes_world::model::Participation::Spectating
                },
            }),

            // Sets the spectator flag and nothing else: participation is the
            // separate `0x4363` toggle. The body, one byte (inferred), is not
            // otherwise read.
            // One byte, 1 or 0; a client seen sending it sent 1, so no byte
            // is taken as 1.
            ids::ROOM_SPECTATOR_TOGGLE => Some(Command::Spectate {
                conn,
                watch: body.first() != Some(&0),
            }),

            // Four eight-byte slots: profile id, side byte, two flag bytes and
            // a team-leader byte (see `parse_side_assignment`).
            ids::PLAYER_SETTINGS_SET => {
                parse_side_assignment(body).map(|slots| Command::AssignSides {
                    conn,
                    slots,
                    request: body.to_vec(),
                })
            }

            // Opaque. Match length, injuries, penalties; relayed unchanged.
            ids::GAME_SETTINGS_SET => Some(Command::SetGameSettings {
                conn,
                settings: body.to_vec(),
            }),

            // One byte with four meanings, two of which only apply once a match
            // has finished. See `ReadyState`.
            ids::READY_TOGGLE => body.first().map(|b| Command::SetReady {
                conn,
                state: pes_world::command::ReadyState::from_code(*b),
            }),

            ids::TEAM_SELECTED if body.len() >= 2 => Some(Command::SelectTeam {
                conn,
                team: u16::from_be_bytes([body[0], body[1]]),
            }),
            ids::TEAM_SELECTED => None,

            // Zero is the home side, anything else away.
            ids::GOAL_SCORED => body.first().map(|b| Command::ReportGoal {
                conn,
                side: if *b == 0 { Side::Home } else { Side::Away },
            }),

            // State 0 is "not started" (inferred): it
            // neither starts a match nor ends one, and it names no period.
            ids::MATCH_STATE_UPDATE if body.first() == Some(&0) => return Parsed::Consumed,
            ids::MATCH_STATE_UPDATE => body.first().map(|state| Command::ReportMatchState {
                conn,
                playing: (MATCH_STATE_FIRST_HALF..MATCH_STATE_FINISHED).contains(state),
                state: *state,
            }),

            // Names its target rather than the sender: a captain removes someone
            // else from the match.
            ids::MATCH_CANCEL_PARTICIPATION => {
                be_i32(body).map(|profile| Command::CancelParticipationFor {
                    conn,
                    profile: pes_world::ids::ProfileId(profile),
                })
            }

            ids::MATCH_MENU_RETURN => Some(Command::EndMatch { conn }),

            ids::MATCH_CLOCK_UPDATE => body.first().map(|clock| Command::ReportClock {
                conn,
                clock: *clock,
            }),

            ids::ROOM_EXIT => Some(Command::LeaveRoom { conn }),
            ids::PEER_ADDR_REQUEST => Some(Command::RequestPeerAddresses { conn }),

            // Routed by scope, and the scope and the four bytes after it are
            // echoed on every delivery (inferred,
            // docs/pes5-pes6-reference-facts.md, section 7). A scope with no
            // known PES6 name stays a lobby line with nothing echoed.
            ids::CHAT => parse_chat_request(body).map(|(scope, opaque, target, text)| {
                let echo = chat_echo(scope, opaque);
                // Routed by the channel, the scope's second byte (inferred):
                // the first byte only says where the line was typed. Any
                // channel with no known name goes to the room, never to the
                // lobby, which is where a team or group line used to leak.
                use pes_world::command::ChatRoute;
                let channel = match scope {
                    ChatScope::Lobby => 1,
                    ChatScope::Private => 2,
                    ChatScope::Room => 8,
                    ChatScope::Match => 5,
                    ChatScope::Stadium => 7,
                    ChatScope::Other(code) => (code & 0xff) as u8,
                };
                let route = match channel {
                    1 => ChatRoute::Lobby,
                    2 | 3 => ChatRoute::Private(pes_world::ids::ProfileId(target)),
                    4 => ChatRoute::Group,
                    9 => ChatRoute::Team,
                    _ => ChatRoute::Room,
                };
                Command::ScopedChat {
                    conn,
                    route,
                    echo,
                    text,
                }
            }),

            ids::DISCONNECT => Some(Command::Disconnected { conn }),
            ids::MENU_FRIENDS => Some(Command::ListMenuFriends { conn }),
            ids::LAG_OUT => Some(Command::LagOut { conn }),

            // --- Quick match and search ---
            //
            // Request layouts inferred.
            ids::QUICK_GAME_SEARCH => {
                parse_quick_match(body).map(|criteria| Command::QuickMatch { conn, criteria })
            }
            ids::QUICK_GAME_CANCEL => Some(Command::CancelQuickMatch { conn }),
            ids::QUICK_GAME_RESULT_GET => Some(Command::GetQuickMatch { conn }),
            // A paired quick match reports on the same bodies a room match
            // does; see `pes_world::command::QuickMatchReport`.
            ids::QUICK_MATCH_SETTINGS => Some(Command::RelayQuickMatchSettings {
                conn,
                settings: body.to_vec(),
            }),
            ids::QUICK_MATCH_SIDES if body.len() >= 16 => Some(Command::RelayQuickMatch {
                conn,
                kind: pes_world::command::QuickMatchRelay::Sides,
                body: body[..16].to_vec(),
            }),
            ids::QUICK_MATCH_OPTIONS if body.len() >= 16 => Some(Command::RelayQuickMatch {
                conn,
                kind: pes_world::command::QuickMatchRelay::Options,
                body: body[..16].to_vec(),
            }),
            ids::QUICK_MATCH_SIDES | ids::QUICK_MATCH_OPTIONS => None,
            ids::QUICK_MATCH_TEAM if body.len() >= 2 => Some(Command::ReportQuickMatch {
                conn,
                report: QuickMatchReport::TeamSelected {
                    team: u16::from_be_bytes([body[0], body[1]]),
                },
            }),
            ids::QUICK_MATCH_TEAM => None,
            ids::QUICK_MATCH_READY => body.first().map(|state| Command::ReportQuickMatch {
                conn,
                report: QuickMatchReport::Ready { state: *state },
            }),
            ids::QUICK_MATCH_STATE => body.first().map(|state| Command::ReportQuickMatch {
                conn,
                report: QuickMatchReport::State {
                    playing: (MATCH_STATE_FIRST_HALF..MATCH_STATE_FINISHED).contains(state),
                    state: *state,
                },
            }),
            ids::QUICK_MATCH_GOAL => body.first().map(|b| Command::ReportQuickMatch {
                conn,
                report: QuickMatchReport::Goal {
                    side: if *b == 0 { Side::Home } else { Side::Away },
                },
            }),
            ids::QUICK_MATCH_LINK_LOST => Some(Command::ReportQuickMatch {
                conn,
                report: QuickMatchReport::LinkLost,
            }),
            ids::QUICK_MATCH_SETUP_LEFT => Some(Command::ReportQuickMatch {
                conn,
                report: QuickMatchReport::SetupLeft,
            }),
            ids::QUICK_MATCH_EXIT => Some(Command::ReportQuickMatch {
                conn,
                report: QuickMatchReport::Exit,
            }),
            ids::QUICK_MATCH_END => Some(Command::EndQuickMatch { conn }),
            // Sent only from a Competition (OBSERVED, two clients,
            // 2026-10-14); the ordinary lobby quick match is `0x6020`. The
            // request has an empty body, so the search is a qualifying one:
            // the World pairs it within the asker's own competition.
            ids::QUICK_MATCH_LEGACY => Some(Command::LegacyQuickMatch {
                conn,
                criteria: pes_world::model::QuickMatchCriteria {
                    mode: pes_world::competition::QUALIFYING_SEARCH,
                    ..Default::default()
                },
            }),
            ids::QUICK_MATCH_LEGACY_CANCEL => Some(Command::CancelQuickMatch { conn }),
            ids::QUICK_MATCH_LEGACY_OPPONENT_GET => Some(Command::GetQuickMatch { conn }),
            ids::PLAYER_SEARCH => {
                parse_player_search(body).map(|query| Command::SearchPlayers { conn, query })
            }

            // --- Friends and blocking ---
            //
            // Four of the six mutations carry a four-byte profile id and nothing
            // else. `FRIEND_RESPOND` carries one byte, and `FRIEND_CANCEL`
            // carries nothing at all: the server already knows who the offer was
            // to, which is why it has to remember.
            ids::FRIEND_ADD => be_i32(body).map(|profile| Command::AddFriend {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),
            ids::FRIEND_RESPOND => body.first().map(|b| Command::RespondToFriendRequest {
                conn,
                // One accepts; anything else declines (inferred), so reading it
                // as `!= 0` would accept on a value that declines.
                accept: *b == FRIEND_ACCEPT,
            }),
            ids::FRIEND_CANCEL => Some(Command::CancelFriendRequest { conn }),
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
            ids::FRIEND_LIST_GET => Some(Command::ListFriends { conn }),
            // The client's own mail; see `crate::mail`. One `0x4780` lists
            // both folders: the inbox here, the outbox from `side_effect`.
            ids::INBOX_GET => Some(Command::ListMail {
                conn,
                folder: pes_world::model::MailFolder::Inbox,
            }),
            ids::MAIL_SEND => mail::parse_send(body).map(|(to, text)| Command::SendMail {
                conn,
                to: pes_world::ids::ProfileId(to),
                subject: String::new(),
                body: text,
                sent_at: mail::unix_now(),
            }),
            ids::MAIL_READ => mail::named_mail(body).map(|mail| Command::ReadMail {
                conn,
                folder: pes_world::model::MailFolder::Inbox,
                mail,
            }),
            ids::MAIL_DELETE => mail::named_mail(body).map(|mail| Command::DeleteMail {
                conn,
                folder: mail::deleted_from(body),
                mail,
            }),

            // --- Groups ---
            //
            // Most carry nothing: the server already knows which group the
            // sender is in and what they may do in it, which is why so many of
            // these are bare. The ones that do carry something follow two shapes
            // already used elsewhere: a four-byte id, or an id then a string.
            ids::GROUP_SEARCH => {
                parse_player_search(body).map(|query| Command::SearchGroups { conn, query })
            }
            ids::GROUP_INFO_GET => be_i32(body).map(|group| Command::GetGroupInfo {
                conn,
                group: pes_world::ids::GroupId(group),
            }),
            ids::GROUP_CREATE => Some(Command::CreateGroup {
                conn,
                name: read_cstr(body, 0),
            }),
            ids::GROUP_APPLY => be_i32(body).map(|group| Command::ApplyToGroup {
                conn,
                group: pes_world::ids::GroupId(group),
            }),
            ids::GROUP_APPLY_CANCEL => Some(Command::CancelGroupApplication { conn }),
            // Four bytes then a decision byte, which is why the length guard is
            // in the parser rather than on the arm.
            ids::GROUP_APPLICANT_DECIDE => {
                parse_applicant_decision(body).map(|(profile, accept)| Command::DecideOnApplicant {
                    conn,
                    profile: pes_world::ids::ProfileId(profile),
                    accept,
                })
            }
            ids::GROUP_APPLICANTS_GET => Some(Command::ListApplicants { conn }),
            ids::GROUP_INVITE => be_i32(body).map(|profile| Command::InviteToGroup {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),
            ids::GROUP_INVITE_RESPOND => body.first().map(|b| Command::RespondToGroupInvite {
                conn,
                accept: *b == GROUP_ACCEPT,
            }),
            ids::GROUP_INVITE_CANCEL => Some(Command::CancelGroupInvite { conn }),
            // A profile id then a reason the leader typed.
            ids::GROUP_KICK => be_i32(body).map(|profile| Command::KickFromGroup {
                conn,
                profile: pes_world::ids::ProfileId(profile),
                reason: read_cstr(body, 4),
            }),
            ids::GROUP_MEMBERS_GET => Some(Command::ListGroupMembers { conn }),
            ids::GROUP_MATCHES_GET => be_i32(body).map(|group| Command::ListGroupMatches {
                conn,
                group: pes_world::ids::GroupId(group),
            }),
            ids::GROUP_MESSAGE => be_i32(body).map(|group| Command::MessageGroup {
                conn,
                group: pes_world::ids::GroupId(group),
                text: read_cstr(body, 4),
            }),
            ids::GROUP_BANS_GET => Some(Command::ListGroupBans { conn }),
            // READ: the sender writes one big-endian u16 (0xb74d8f).
            ids::GROUP_POST_BY_KEY => (body.len() >= 2).then(|| Command::ActOnGroupPostByKey {
                conn,
                key: u16::from_be_bytes([body[0], body[1]]),
            }),
            ids::GROUP_POST_BY_ID => {
                be_i32(body).map(|id| Command::ActOnGroupPostById { conn, id })
            }
            ids::GROUP_UNBAN => be_i32(body).map(|profile| Command::UnbanFromGroup {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),
            ids::GROUP_LEADER_CANCEL => Some(Command::CancelLeadershipOffer { conn }),
            ids::GROUP_LEADER_OFFER => be_i32(body).map(|profile| Command::OfferLeadership {
                conn,
                profile: pes_world::ids::ProfileId(profile),
            }),
            ids::GROUP_LEADER_RESPOND => body.first().map(|b| Command::RespondToLeadership {
                conn,
                accept: *b == GROUP_ACCEPT,
            }),
            ids::GROUP_LEAVE => Some(Command::LeaveGroup {
                conn,
                reason: read_cstr(body, 0),
            }),
            ids::GROUP_DISBAND => Some(Command::DisbandGroup { conn }),
            ids::GROUP_PERMISSION_TOGGLE => {
                be_i32(body).map(|profile| Command::ToggleInvitePermission {
                    conn,
                    profile: pes_world::ids::ProfileId(profile),
                })
            }
            // A flag byte then a comment. The flag is carried as a byte rather
            // than a boolean: what values beyond zero mean is not established.
            ids::GROUP_RECRUITING_SET => body.first().map(|b| Command::SetRecruiting {
                conn,
                recruiting: *b,
                comment: read_cstr(body, 1),
            }),
            ids::GROUP_COMMENT_SET => Some(Command::SetGroupComment {
                conn,
                comment: read_cstr(body, 0),
            }),

            // Everything else has no handler. Returning early rather than
            // falling through to `None` is the whole point: the runtime counts
            // it, logs the first sighting, and refuses it where `replies` names a
            // status packet. A silent drop leaves the client waiting forever,
            // which is indistinguishable from a network fault.
            //
            // Note what this arm does not cover. An id above with a body that
            // will not parse comes out of `from_body` as `Parsed::Malformed`
            // instead, so the report can tell work nobody has done from a handler
            // that is wrong.
            _ => return Parsed::Unhandled(RequestKey::Id(packet.id)),
        })
    }

    fn park(&self, packet: &Packet) -> Option<pes_runtime::Park> {
        room_request(packet.id)
    }

    fn correlation(
        &self,
        parked: &pes_runtime::Parked,
        message: &Message,
    ) -> pes_runtime::Correlation {
        room_correlation(parked, message)
    }

    fn render_with(
        &self,
        correlation: pes_runtime::Correlation,
        message: &Message,
        out: &mut PacketBuf,
    ) {
        if correlation == ROOM_BY_CREATE && matches!(message, Message::RoomJoined { .. }) {
            out.push(ids::ROOM_CREATE_REPLY, &status_body(STATUS_OK));
            return;
        }
        self.render(message, out)
    }

    fn unhandled_reply(&self, key: &RequestKey) -> Option<UnhandledReply> {
        // This era names commands by packet id, so the envelope is the command.
        let id = key.envelope();
        // Shaped after the recorded session's behaviour rather than invented: the
        // login, network-menu and main services answer anything unhandled on
        // `id + 1` with four zero bytes (observed), and real clients work
        // against that. Where the reply table says the reply is a list, an
        // empty list is sent instead, because a lone status packet where the client expects
        // a begin, entry, end run is a shape it does not know.
        Some(match replies::shape_for(id) {
            Some(replies::ReplyShape::Status(reply)) => UnhandledReply::status(reply),
            Some(replies::ReplyShape::List { begin, end, .. }) => {
                UnhandledReply::empty_list(begin, end)
            }
            Some(replies::ReplyShape::Bounded { begin, end }) => {
                UnhandledReply::empty_list(begin, end)
            }
            // The recorded session answers these with nothing. Answering would put a
            // packet on the wire the client is not waiting for.
            Some(replies::ReplyShape::Silent) => return None,
            // Answered in a shape not yet understood, or not in a captured
            // server's table at all. Both land on its default handler.
            Some(replies::ReplyShape::Other) | None => UnhandledReply::default_for(id),
        })
    }

    fn handle_directly(&self, packet: &Packet, out: &mut PacketBuf) -> bool {
        // Heartbeats are echoed on every service and carry no domain meaning.
        if packet.id == ids::HEARTBEAT {
            out.push(ids::HEARTBEAT, &packet.body);
            return true;
        }
        if compe_reports::handle(packet, out) {
            return true;
        }
        if self.competitions && pes6_compe::handle_directly(packet, out, &self.competition) {
            return true;
        }
        // Checking the bearer token needs a lookup this crate's `render`/`parse`
        // split has no room for - `parse` cannot write bytes and the World
        // does no I/O - so it happens here, the way every other constant on
        // this service already answers here. What follows is not a constant:
        // it is [`login_decision`], stashed for [`Self::side_effect`] to
        // turn into `Command::Authenticated` a moment later on the same turn.
        if packet.id == ids::LOGIN_AUTH {
            let (code, pending) = login_decision(
                self.variant,
                self.login.as_ref(),
                self.access.as_deref(),
                &packet.body,
                self.source,
            );
            out.push(ids::LOGIN_AUTH_REPLY, &code);
            *self.pending_login.lock().expect("no panic holds this lock") = Some(pending);
            return true;
        }
        // The network menu's friends list comes from the World.
        if packet.id == ids::MENU_FRIENDS {
            return false;
        }
        // Match history comes from the World now too; see `parse` and the
        // `Message::PlayerRecord` arm in `render`.
        if packet.id == ids::MATCH_RESULTS_GET {
            return false;
        }
        // PES6's own `0x3052`, with the server's time where the client reads
        // a date.
        if packet.id == 0x3050
            && matches!(
                self.variant,
                pes_proto::Title::Pes6 | pes_proto::Title::We2007
            )
        {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            out.push(0x3052, &login::dated_3052_body(now));
            return true;
        }
        // A large part of the login service is constants. Answering them here
        // keeps them out of the World, which has nothing to contribute to them.
        if let Some(reply) = login::fixed_reply(packet.id) {
            for (id, body) in reply {
                out.push_with(*id, |b| body.render(b));
            }
            return true;
        }
        false
    }

    fn side_effect(&self, conn: ConnId, packet: &Packet) -> Option<Command> {
        if let Some(command) = compe_reports::command(conn, packet) {
            return Some(command);
        }
        if let Some(command) = pes6_compe::side_effect(conn, packet).filter(|_| self.competitions) {
            return Some(command);
        }
        if matches!(packet.id, ids::ROOM_CREATE | ids::ROOM_JOIN) {
            return Some(Command::AnnounceRoom {
                conn,
                at_ms: monotonic_ms(),
            });
        }
        // The sent half of the mail list; see `render`.
        if packet.id == ids::INBOX_GET {
            return Some(Command::ListMail {
                conn,
                folder: pes_world::model::MailFolder::Sent,
            });
        }
        if packet.id != ids::LOGIN_AUTH {
            return None;
        }
        // Taken rather than cloned: this connection's next login (a client
        // does not send a second one without reconnecting, but nothing here
        // should rely on that) must not replay a stale decision if somehow it
        // did.
        authenticated(
            conn,
            self.pending_login
                .lock()
                .expect("no panic holds this lock")
                .take(),
        )
    }
}

/// How the World's one room-entry message is told apart on the wire.
///
/// A creation and a join both end in `Message::RoomJoined`, and a captured
/// server answers them on different ids: `0x4311` for `0x4310` and `0x4321` for
/// `0x4320` (observed, `corpus/captured-fb-room.jsonl`; a recorded session's
/// replay answers creation on `0x4311` too). So the request is parked under
/// one name, and the reply renders by whichever the connection sent last.
const ROOM_REQUEST: &str = "fixed-binary room entry";
/// The parked value for a creation. A join, and a quick match, which ends in a
/// join, park [`ROOM_BY_JOIN`].
pub(crate) const ROOM_BY_CREATE: pes_runtime::Correlation = 1;
pub(crate) const ROOM_BY_JOIN: pes_runtime::Correlation = 2;

pub(crate) fn room_request(id: u16) -> Option<pes_runtime::Park> {
    let correlation = match id {
        ids::ROOM_CREATE => ROOM_BY_CREATE,
        ids::ROOM_JOIN | ids::QUICK_GAME_SEARCH => ROOM_BY_JOIN,
        _ => return None,
    };
    Some(pes_runtime::Park {
        command: ROOM_REQUEST.into(),
        correlation,
    })
}

pub(crate) fn room_correlation(
    parked: &pes_runtime::Parked,
    message: &Message,
) -> pes_runtime::Correlation {
    match message {
        Message::RoomJoined { .. } => parked
            .get(ROOM_REQUEST)
            .unwrap_or(pes_runtime::UNCORRELATED),
        _ => pes_runtime::UNCORRELATED,
    }
}

/// Milliseconds on a clock that only moves forward, for
/// [`Command::AnnounceRoom`], which needs one and is not given one by the
/// runtime.
pub(crate) fn monotonic_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

/// The constant run of a `0x4101` reply after the profile id.
///
/// Thirty-three bytes the recorded session carries after the profile id, transcribed
/// exactly (observed). Nobody has decoded them. PES5 sends them as the whole
/// tail; PES6's record continues past them (see [`profile_select_lobby_body`]).
pub const PROFILE_SELECT_TAIL: [u8; 33] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x80, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xc0, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x02, 0x01,
    0x00,
];

/// Length of PES6's `0x4101` body.
///
/// READ (parser `0xb6a240`): a u32 status, a u32 profile id, a 32-byte field,
/// five u8, a 48-byte string and three u8: 96 bytes. A 41-byte body leaves the
/// client reading 55 bytes of whatever its buffer held.
pub const PROFILE_SELECT_LOBBY_LEN: usize = 96;

/// Offset of the group name in PES6's `0x4101` body (READ, `0xb6a240`: the
/// 48-byte string after the status, id, 32-byte field and five bytes).
pub const PROFILE_SELECT_GROUP_NAME_AT: usize = 4 + 4 + 32 + 5;

/// PES6's `0x4101`: status, profile id, the captured 33-byte run, four zero
/// bytes (the 37 bytes the client reads as a 32-byte field and five u8),
/// the player's group name padded to 48 and three zero bytes (chosen: the
/// 37 bytes keep the captured run, the trailing bytes are not read).
pub fn profile_select_lobby_body(profile: &Profile) -> Vec<u8> {
    let mut b = Vec::with_capacity(PROFILE_SELECT_LOBBY_LEN);
    b.extend_from_slice(&status_body(STATUS_OK));
    b.extend_from_slice(&profile.id.0.to_be_bytes());
    b.extend_from_slice(&PROFILE_SELECT_TAIL);
    b.extend_from_slice(&[0; 4]);
    debug_assert_eq!(b.len(), PROFILE_SELECT_GROUP_NAME_AT);
    let (_, group_name, _) = group_of(profile);
    write_padded(&mut b, &group_name, 48);
    b.extend_from_slice(&[0; 3]);
    debug_assert_eq!(b.len(), PROFILE_SELECT_LOBBY_LEN);
    b
}

/// Byte 2 of a settings upload that selects the first slot.
///
/// The recorded session compares against this and nobody has documented why. It is
/// copied rather than explained.
pub const SETTINGS_FIRST_SLOT: u8 = 3;

/// Extract the credential from a login payload.
///
/// Takes the payload exactly as received. Returns `None` if it is too short to
/// contain the field.
pub fn credential_from_login(payload: &[u8]) -> Option<&[u8]> {
    payload.get(CREDENTIAL_RANGE)
}

// --- Room state (0x4306) ---------------------------------------------------

/// Length of a `0x4306` room-state packet.
pub const ROOM_STATE_LEN: usize = 131;

/// Player slots a room always reports, padded out when fewer are present.
pub const ROOM_SLOTS: usize = 4;

/// Bytes per player slot.
pub const SLOT_LEN: usize = 10;

/// Scoring periods reported per side: first half, second half, two extra-time
/// halves, and penalties.
///
/// Scores are per period rather than a single total, which is easy to miss from
/// one capture: during a first half only the first bucket ever moves.
pub const SCORE_PERIODS: usize = 5;

/// Width of the room-name field.
pub const ROOM_NAME_LEN: usize = 64;

/// Marks a side or participation value as unset.
pub const UNSET: u8 = 0xff;
/// Marks a team id as unchosen. Zero is a valid team, so absence needs its own value.
pub const NO_TEAM: u16 = 0xffff;

/// One occupant as reported in a room-state packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomSlot {
    pub profile: i32,
    pub is_owner: bool,
    pub is_match_starter: bool,
    /// 0 home, 1 away, [`UNSET`] before sides are assigned.
    pub side: u8,
    pub spectator: bool,
    pub position: u8,
    /// [`PARTICIPATE_PLAYING`] for a player, or another value for a spectator.
    pub participate: u8,
}

impl Default for RoomSlot {
    /// An unoccupied slot, which is not all zeroes: side and participation are
    /// explicitly unset.
    fn default() -> Self {
        Self {
            profile: 0,
            is_owner: false,
            is_match_starter: false,
            side: UNSET,
            spectator: false,
            position: 0,
            participate: UNSET,
        }
    }
}

/// Goals scored by one side, broken down by period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PeriodScores(pub [u8; SCORE_PERIODS]);

impl PeriodScores {
    /// Total across every period.
    pub fn total(&self) -> u32 {
        self.0.iter().map(|g| *g as u32).sum()
    }
}

/// A decoded `0x4306` room-state packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomState {
    pub room_id: i32,
    pub phase: u8,
    pub match_state: u8,
    pub name: String,
    pub clock: u8,
    pub slots: [RoomSlot; ROOM_SLOTS],
    pub home_team: Option<u16>,
    pub away_team: Option<u16>,
    pub home_goals: PeriodScores,
    pub away_goals: PeriodScores,
    pub locked: bool,
    /// Competition flag, chat setting and two bytes of unknown purpose.
    ///
    /// Carried verbatim rather than modelled: the recorded session carries a fixed
    /// pattern here and nothing is known about what varies it.
    pub trailer: [u8; 4],
}

impl Default for RoomState {
    fn default() -> Self {
        Self {
            room_id: 0,
            phase: 1,
            match_state: 0,
            name: String::new(),
            clock: 0,
            slots: [RoomSlot::default(); ROOM_SLOTS],
            home_team: None,
            away_team: None,
            home_goals: PeriodScores::default(),
            away_goals: PeriodScores::default(),
            locked: false,
            trailer: [0x00, 0x02, 0x00, 0x00],
        }
    }
}

impl RoomState {
    /// Occupied slots, in order.
    pub fn occupants(&self) -> impl Iterator<Item = &RoomSlot> {
        self.slots.iter().filter(|s| s.profile != 0)
    }

    /// Aggregate score across all periods, as a scoreboard would show it.
    pub fn score(&self) -> (u32, u32) {
        (self.home_goals.total(), self.away_goals.total())
    }
}

fn read_team(b: &[u8], at: usize) -> Option<u16> {
    let v = u16::from_be_bytes([b[at], b[at + 1]]);
    (v != NO_TEAM).then_some(v)
}

/// Decode a `0x4306` body.
pub fn read_room_state(body: &[u8]) -> Option<RoomState> {
    if body.len() < ROOM_STATE_LEN {
        return None;
    }
    let mut slots = [RoomSlot::default(); ROOM_SLOTS];
    for (i, slot) in slots.iter_mut().enumerate() {
        let o = 71 + i * SLOT_LEN;
        *slot = RoomSlot {
            profile: i32::from_be_bytes([body[o], body[o + 1], body[o + 2], body[o + 3]]),
            is_owner: body[o + 4] != 0,
            is_match_starter: body[o + 5] != 0,
            side: body[o + 6],
            spectator: body[o + 7] != 0,
            position: body[o + 8],
            participate: body[o + 9],
        };
    }
    let mut home_goals = [0u8; SCORE_PERIODS];
    home_goals.copy_from_slice(&body[113..113 + SCORE_PERIODS]);
    let mut away_goals = [0u8; SCORE_PERIODS];
    away_goals.copy_from_slice(&body[120..120 + SCORE_PERIODS]);

    Some(RoomState {
        room_id: i32::from_be_bytes([body[0], body[1], body[2], body[3]]),
        phase: body[4],
        match_state: body[5],
        name: String::from_utf8_lossy(
            body[6..6 + ROOM_NAME_LEN]
                .split(|b| *b == 0)
                .next()
                .unwrap_or(&[]),
        )
        .into_owned(),
        clock: body[70],
        slots,
        home_team: read_team(body, 111),
        away_team: read_team(body, 118),
        home_goals: PeriodScores(home_goals),
        away_goals: PeriodScores(away_goals),
        locked: body[126] != 0,
        trailer: [body[127], body[128], body[129], body[130]],
    })
}

/// Encode a `0x4306` body.
pub fn room_state_body(state: &RoomState) -> Vec<u8> {
    let mut out = Vec::with_capacity(ROOM_STATE_LEN);
    out.extend_from_slice(&state.room_id.to_be_bytes());
    out.push(state.phase);
    out.push(state.match_state);
    write_padded(&mut out, &state.name, ROOM_NAME_LEN);
    out.push(state.clock);

    for slot in &state.slots {
        out.extend_from_slice(&slot.profile.to_be_bytes());
        out.push(slot.is_owner as u8);
        out.push(slot.is_match_starter as u8);
        out.push(slot.side);
        out.push(slot.spectator as u8);
        out.push(slot.position);
        out.push(slot.participate);
    }

    out.extend_from_slice(&state.home_team.unwrap_or(NO_TEAM).to_be_bytes());
    out.extend_from_slice(&state.home_goals.0);
    out.extend_from_slice(&state.away_team.unwrap_or(NO_TEAM).to_be_bytes());
    out.extend_from_slice(&state.away_goals.0);

    out.push(0); // padding
    out.push(state.locked as u8);
    out.extend_from_slice(&state.trailer);
    out
}

// --- Status replies and list framing ---------------------------------------

/// Length of a status reply body.
pub const STATUS_LEN: usize = 4;

/// Status code meaning the request succeeded.
pub const STATUS_OK: i32 = 0;

/// Status code for a request no handler exists for.
///
/// The generic failure code, deliberately: the recorded session has specific
/// codes for a handful of conditions and a catch-all for everything else, and
/// inventing a distinct "not implemented" code risks the client reacting to it in
/// a way we have not observed. A refusal the client understands beats a novel one.
pub const NOT_IMPLEMENTED: i32 = -1;

/// Encode a status reply.
///
/// Most commands are answered with a bare four-byte code: zero for success, and
/// a title-specific value otherwise. The recorded session sends codes such as
/// `0xfffffff0` for a duplicate room name and `0xfffffdda` for a wrong room
/// password, so the field is signed and errors are large negative values.
pub fn status_body(code: i32) -> [u8; STATUS_LEN] {
    code.to_be_bytes()
}

/// Read a status reply, if the body is the right size.
pub fn read_status(body: &[u8]) -> Option<i32> {
    (body.len() == STATUS_LEN).then(|| i32::from_be_bytes([body[0], body[1], body[2], body[3]]))
}

/// Encode a `0x4371` ready-state notification.
///
/// Sent to the rest of the room when someone marks themselves ready: the
/// profile, then the byte its `0x436f` carried, unchanged (0, 1, 3 or 4).
pub fn ready_notice_body(profile: i32, code: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(5);
    out.extend_from_slice(&profile.to_be_bytes());
    out.push(code);
    out
}

/// Parse a `0x4371` ready-state notification into the profile and its byte.
pub fn read_ready_notice(body: &[u8]) -> Option<(i32, u8)> {
    (body.len() >= 5).then(|| {
        (
            i32::from_be_bytes([body[0], body[1], body[2], body[3]]),
            body[4],
        )
    })
}

/// Render a room list as the packets it occupies.
///
/// A start marker, one entry per room, then an end marker. Rooms are carried in
/// the same structure as a room-state update, so a client parses both the same
/// way and this reuses [`room_state_body`].
///
/// The split exists because a single packet cannot hold an arbitrary number of
/// rooms; the same idiom carries the peer-address exchange.
/// How a player search renders the players it found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchEntries {
    /// The client's own 158-byte record (READ, parser `0xb6bde0`); see
    /// [`search_hit_record`].
    #[default]
    ClientRecord,
    /// Send the begin and end markers with nothing between them, as a
    /// recorded session does.
    Omit,
    /// Send each hit as the 127-byte record `0x4212` carries: the guess this
    /// server made before the client was read. Kept for comparison.
    PlayerList,
}

/// Bytes of one PES6 `0x4602` record: READ, parser `0xb6bde0`, all
/// big-endian: u32, name[48], then the tail a friend row has
/// ([`WHEREABOUTS_LEN`]). No status in front; records run to the end of the
/// packet.
pub const SEARCH_HIT_LEN: usize = 4 + 48 + WHEREABOUTS_LEN;

/// Records per PES6 `0x4602` packet (chosen: 948 bytes, inside the client's
/// packet buffer; the parser carries its count across packets).
pub const SEARCH_HITS_PER_PACKET: usize = 6;

/// One PES6 `0x4602` record: profile id, name and where the player is
/// ([`write_whereabouts`]; a hit with no location is logged out). Field
/// order READ (`0xb6bde0`).
pub fn search_hit_record(hit: &pes_world::model::SearchHit) -> Vec<u8> {
    let mut b = Vec::with_capacity(SEARCH_HIT_LEN);
    b.extend_from_slice(&hit.profile.id.get().to_be_bytes());
    write_padded(&mut b, hit.profile.name.as_str(), 48);
    write_whereabouts(&mut b, hit.location.as_ref(), hit.location.is_some());
    debug_assert_eq!(b.len(), SEARCH_HIT_LEN);
    b
}

/// The request byte that accepts a friendship offer.
///
/// One. Anything else declines (inferred), so the field is not a boolean the
/// client sends.
pub const FRIEND_ACCEPT: u8 = 1;

/// Status code for a failed friendship offer.
pub(crate) fn friend_failure_code(reason: pes_world::command::FriendFailure) -> i32 {
    use pes_world::command::FriendFailure;
    match reason {
        // The same code for a decline and for a withdrawal, `0xfffffd00 + 245`
        // (inferred); its effect is to close the invitation window, which is
        // what both need.
        FriendFailure::Declined | FriendFailure::Withdrawn => FRIEND_OFFER_DECLINED,
        FriendFailure::OwnListFull | FriendFailure::TheirListFull => FRIEND_LIST_FULL,
        FriendFailure::Failed => -1,
    }
}

/// Render stored settings: either the profile id, meaning "settings follow",
/// or the word that means none are stored, then the blobs themselves on the
/// same id the client uploaded them with, then an empty `0x3089`.
pub fn write_settings(out: &mut PacketBuf, profile: pes_world::ids::ProfileId, blobs: &[Vec<u8>]) {
    if blobs.is_empty() {
        out.push(
            ids::SETTINGS_REPLY,
            &login::SETTINGS_UNAVAILABLE.to_be_bytes(),
        );
        return;
    }
    out.push_with(ids::SETTINGS_REPLY, |b| {
        b.extend_from_slice(&status_body(STATUS_OK));
        b.extend_from_slice(&profile.0.to_be_bytes());
    });
    for blob in blobs {
        out.push(ids::SETTINGS_UPLOAD, blob);
    }
    // The end of the run, empty, as the client's own upload ends.
    out.push(0x3089, &[]);
}

/// Render the answer to a ping, `0x4b01`: the peer's address pairs, or four
/// bytes and nothing else for a player the server does not know, which is a
/// shorter packet rather than a full reply carrying an error.
pub fn write_peer_location(out: &mut PacketBuf, peer: Option<&PeerRecord>) {
    match peer {
        Some(p) => out.push_with(0x4b01, |body| {
            body.extend_from_slice(&lobby::ping_reply_body(
                (p.addresses.primary.addr.as_str(), p.addresses.primary.port),
                (
                    p.addresses.secondary.addr.as_str(),
                    p.addresses.secondary.port,
                ),
                p.profile,
            ))
        }),
        None => out.push(0x4b01, &lobby::PING_UNKNOWN),
    }
}

/// Render the friends' whereabouts: a status, the rows nine to a packet,
/// an end.
///
/// An empty list sends the markers and no entry packet at all (observed).
pub fn write_friend_list(out: &mut PacketBuf, entries: &[SocialEntry]) {
    out.push(ids::FRIEND_LIST_BEGIN, &status_body(STATUS_OK));
    let rows: Vec<Vec<u8>> = entries
        .iter()
        .take(FRIEND_STATUS_ROWS_MAX)
        .map(friend_status_row)
        .collect();
    for chunk in rows.chunks(FRIEND_STATUS_ROWS_PER_PACKET) {
        out.push(ids::FRIEND_LIST_ENTRY, &chunk.concat());
    }
    out.push(ids::FRIEND_LIST_END, &status_body(STATUS_OK));
}

/// Render an inbox.
///
/// Always empty in practice. `0x4782` is the entry id by position between the
/// markers, which is how every other bounded list in this protocol is laid out,
/// but nothing has ever sent one and its record layout is unknown. So a message
/// list renders its markers and drops the messages, and the gap is recorded here
/// rather than by the domain pretending no message could exist.
pub fn write_inbox(out: &mut PacketBuf, _messages: &[pes_world::model::InboxMessage]) {
    out.push(ids::INBOX_BEGIN, &status_body(STATUS_OK));
    out.push(ids::INBOX_END, &status_body(STATUS_OK));
}

/// Render the outcome of a group invitation, to whoever sent it.
///
/// One packet with two shapes (inferred): a **one-byte** zero on acceptance
/// and a **four-byte** error code when the group filled up, both on `0x5046`. Reproducing that inconsistency
/// is the point; smoothing it over would be a guess about which one the client
/// actually reads.
pub fn write_invite_outcome(out: &mut PacketBuf, outcome: GroupInviteOutcome) {
    match outcome {
        GroupInviteOutcome::Accepted => out.push(ids::GROUP_INVITE_RESOLVED, &[0u8]),
        GroupInviteOutcome::Declined => out.push(
            ids::GROUP_INVITE_WITHDRAWN,
            &status_body(FRIEND_OFFER_DECLINED),
        ),
        GroupInviteOutcome::GroupFull => {
            out.push(ids::GROUP_INVITE_RESOLVED, &status_body(FRIEND_LIST_FULL))
        }
    }
}

/// Render a group search result.
pub fn write_group_search(out: &mut PacketBuf, found: &[GroupSummary]) {
    out.push(ids::GROUP_SEARCH_BEGIN, &status_body(STATUS_OK));
    let rows = found.iter().map(groups::group_summary_record).collect();
    for packet in groups::chunk_rows(rows, groups::GROUPS_PER_PACKET) {
        out.push(ids::GROUP_SEARCH_ENTRY, &packet);
    }
    out.push(ids::GROUP_SEARCH_END, &status_body(STATUS_OK));
}

/// Render a group member list.
pub fn write_group_members(out: &mut PacketBuf, members: &[GroupMember]) {
    out.push(ids::GROUP_MEMBERS_BEGIN, &status_body(STATUS_OK));
    let rows = members.iter().map(groups::group_member_record).collect();
    for packet in groups::chunk_rows(rows, groups::MEMBERS_PER_PACKET) {
        out.push(ids::GROUP_MEMBERS_ENTRY, &packet);
    }
    out.push(ids::GROUP_MEMBERS_END, &status_body(STATUS_OK));
}

/// Render a group's ban list.
pub fn write_group_bans(out: &mut PacketBuf, rows: &[GroupMember]) {
    out.push(ids::GROUP_BANS_BEGIN, &status_body(STATUS_OK));
    let rows = rows
        .iter()
        .take(groups::BANS_KEPT)
        .map(groups::group_ban_record)
        .collect();
    for packet in groups::chunk_rows(rows, groups::BANS_PER_PACKET) {
        out.push(ids::GROUP_BANS_ENTRY, &packet);
    }
    out.push(ids::GROUP_BANS_END, &status_body(STATUS_OK));
}

/// Render a list of players waiting on the leader.
pub fn write_group_applicants(out: &mut PacketBuf, applicants: &[GroupMember]) {
    out.push(ids::GROUP_APPLICANTS_BEGIN, &status_body(STATUS_OK));
    let rows = applicants
        .iter()
        .map(groups::group_applicant_record)
        .collect();
    for packet in groups::chunk_rows(rows, groups::APPLICANTS_PER_PACKET) {
        out.push(ids::GROUP_APPLICANTS_ENTRY, &packet);
    }
    out.push(ids::GROUP_APPLICANTS_END, &status_body(STATUS_OK));
}

/// Render one group in full.
///
/// A group whose leader has never been seen on this shard renders with the
/// leader fields zeroed rather than not at all: the record is fixed-length and a
/// missing name cannot shorten it.
pub fn write_group_info(out: &mut PacketBuf, detail: &pes_world::model::GroupDetail) {
    out.push_with(ids::GROUP_INFO, |body| {
        body.extend_from_slice(&groups::group_info_record(
            &detail.group,
            detail.leader.as_ref(),
            detail.members,
        ))
    });
}

/// Render a player search result.
///
/// Always bracketed by the begin and end markers, whatever [`SearchEntries`]
/// says about what goes between them. A client waiting on a begin that never
/// arrives hangs, which is the failure the unhandled-packet seam exists to
/// prevent, and an empty result is still a result.
pub fn write_player_search(
    out: &mut PacketBuf,
    found: &[pes_world::model::SearchHit],
    entries: SearchEntries,
) {
    out.push(0x4601, &status_body(STATUS_OK));
    match entries {
        SearchEntries::ClientRecord => {
            for chunk in found.chunks(SEARCH_HITS_PER_PACKET) {
                out.push(
                    0x4602,
                    &chunk
                        .iter()
                        .flat_map(search_hit_record)
                        .collect::<Vec<u8>>(),
                );
            }
        }
        SearchEntries::PlayerList => {
            for hit in found {
                out.push_with(0x4602, |body| {
                    body.extend_from_slice(&lobby::player_info_body(&player_info_from(
                        &hit.profile,
                    )))
                });
            }
        }
        SearchEntries::Omit => {}
    }
    out.push(0x4603, &status_body(STATUS_OK));
}

/// The room a lobby user list says `profile` is in, or zero for the lobby.
pub fn seated_room(
    seated: &[(pes_world::ids::ProfileId, pes_world::ids::RoomId)],
    profile: pes_world::ids::ProfileId,
) -> i32 {
    seated
        .iter()
        .find(|(p, _)| *p == profile)
        .map_or(0, |(_, r)| r.get())
}

/// Tell a lobby that a room has gone, after the room update that emptied it.
///
/// The World reports a closed room as an update with nobody in it. Both
/// dialects answer that with the emptied room on `0x4306`, which every
/// profile already sends, and then the room id alone on `0x4305` (inferred,
/// docs/pes5-pes6-reference-facts.md, sections 5.9 and 7).
pub fn write_room_closed(out: &mut PacketBuf, detail: &RoomDetail) {
    if detail.occupants.is_empty() {
        out.push(ids::ROOM_CLOSED, &detail.id.get().to_be_bytes());
    }
}

pub fn write_room_list(out: &mut PacketBuf, rooms: &[RoomState]) {
    out.push(0x4301, &status_body(STATUS_OK));
    for room in rooms {
        out.push_with(0x4302, |body| {
            body.extend_from_slice(&room_state_body(room))
        });
    }
    out.push(0x4303, &status_body(STATUS_OK));
}

// --- Domain to wire --------------------------------------------------------

/// The empty run a refused list operation is answered with.
///
/// Separate from [`reply_packet_for`] because these are not status-shaped: the
/// client is waiting for a begin and an end, and a lone status packet in their
/// place is a shape it does not know. The ids come from `replies`, which read
/// them out of the recorded session's handlers.
pub fn empty_list_for(operation: Operation) -> Option<(u16, u16)> {
    let request = match operation {
        Operation::ListRooms => ids::ROOM_LIST_GET,
        Operation::ListLobbyUsers => ids::LOBBY_USER_LIST_GET,
        Operation::RequestPeerAddresses => ids::PEER_ADDR_REQUEST,
        Operation::SearchPlayers => ids::PLAYER_SEARCH,
        Operation::ListFriends => ids::FRIEND_LIST_GET,
        Operation::ListInbox => ids::INBOX_GET,
        Operation::SearchGroups => ids::GROUP_SEARCH,
        Operation::ListApplicants => ids::GROUP_APPLICANTS_GET,
        Operation::ListGroupMembers => ids::GROUP_MEMBERS_GET,
        Operation::ListGroupMatches => ids::GROUP_MATCHES_GET,
        Operation::ListGroupBans => ids::GROUP_BANS_GET,
        _ => return None,
    };
    match replies::shape_for(request) {
        Some(replies::ReplyShape::List { begin, end, .. }) => Some((begin, end)),
        Some(replies::ReplyShape::Bounded { begin, end }) => Some((begin, end)),
        _ => None,
    }
}

/// Quick match refusals, which are answered as the recorded session shows a success.
///
/// `None` for everything else. See the `Rejected` arm of the renderer for why
/// these two are special and why it is not a hole in the seam.
pub fn quick_match_refusal(operation: Operation) -> Option<(u16, &'static [u8])> {
    match operation {
        Operation::QuickMatch => {
            Some((ids::QUICK_GAME_SEARCH_REPLY, &QUICK_MATCH_SEARCH_REPLY_BODY))
        }
        Operation::CancelQuickMatch => {
            Some((ids::QUICK_GAME_CANCEL_REPLY, &QUICK_MATCH_NOTICE_BODY))
        }
        _ => None,
    }
}

/// Refusals answered with a body of their own rather than an error code
/// (inferred). `None` for everything else.
fn pes6_refusal(operation: Operation, reason: Reject) -> Option<(u16, Vec<u8>)> {
    Some(match (operation, reason) {
        (Operation::JoinRoom, Reject::NoSuchRoom) => (ids::ROOM_JOIN_REPLY, vec![0, 0, 0, 1]),
        (Operation::JoinRoom, Reject::RoomFull) => {
            (ids::ROOM_JOIN_REPLY, 0xfffffe09u32.to_be_bytes().to_vec())
        }
        // A full lobby: `fffffe09`, the room-full code, then a byte the
        // client does not read (READ, parser `0xb6a5e0` reads one u32 status;
        // the trailing `01` is inferred).
        (Operation::JoinLobby, Reject::LobbyFull) => (0x4203, vec![0xff, 0xff, 0xfe, 0x09, 0x01]),
        // A name the lobby already has, where the deployment refuses one:
        // `ffffff10` (inferred). A rename keeps the all-ones observed live.
        (Operation::CreateRoom, Reject::RoomNameTaken) => {
            (0x4311, 0xffffff10u32.to_be_bytes().to_vec())
        }
        // No settings to give: the word that means none are stored
        // (observed).
        (Operation::RequestSettings, _) => (
            ids::SETTINGS_REPLY,
            login::SETTINGS_UNAVAILABLE.to_be_bytes().to_vec(),
        ),
        // Taking part refused because the two players' game data differ
        // (inferred).
        // Six bytes, the shape of an accepted answer (READ, parser
        // `0xb717c0`: a u32 status, then two u8): the request (taking part)
        // and no slot.
        (Operation::SetParticipation, Reject::RosterMismatch) => {
            (0x4364, vec![0, 0, 0, 1, 1, 0xff])
        }
        // Asked again too soon after the owner cancelled it: `fffffdb6`
        // (inferred), the request, no slot.
        (Operation::SetParticipation, Reject::RecentlyCancelled) => {
            (0x4364, vec![0xff, 0xff, 0xfd, 0xb6, 1, 0xff])
        }
        // A refused selection on `0x3042`, the only id the client routes for
        // it (READ, `0xb76a00`, which reads the status and then the whole
        // record whatever the status): `ffffffff` (chosen) in front of an
        // empty record.
        (Operation::SelectProfile, _) => (0x3042, {
            let mut body = profile_selected_body("");
            body[..4].copy_from_slice(&[0xff; 4]);
            body
        }),
        // An unknown profile: the detail packet with nothing in it.
        (Operation::GetProfileDetail, _) => (ids::PROFILE_SELECT_LOBBY_INFO, Vec::new()),
        _ => return None,
    })
}

/// Reply packet a refused operation is answered on.
///
/// `None` for operations the recorded session shows with a broadcast rather
/// than a reply, where there is nowhere to put a refusal.
pub fn reply_packet_for(operation: Operation) -> Option<u16> {
    Some(match operation {
        // An upload is answered by the commit that follows it, not on its own
        // packet, so a refusal has nowhere to go.
        Operation::UploadSettings => return None,
        Operation::Authenticate => ids::LOGIN_AUTH_REPLY,
        Operation::ListProfiles => 0x3012,
        Operation::CreateProfile => 0x3022,
        Operation::DeleteProfile => 0x3032,
        Operation::SelectProfile => 0x3042,
        Operation::JoinLobby => 0x4203,
        Operation::CreateRoom => 0x4311,
        Operation::JoinRoom => ids::ROOM_JOIN_REPLY,
        Operation::SetReady => 0x4370,
        Operation::StartMatch => 0x4361,
        Operation::SelectTeam => 0x4374,
        Operation::ReportMatchState => 0x4378,
        // PES6 sets match length through its game-settings packet rather than
        // through `0x4364`, so a refusal here has nowhere PES6-specific to go.
        // The PES5 profile overrides it; see `crate::profile_pes5`.
        Operation::SelectProfileSlot => ids::PROFILE_SELECT_LOBBY_REPLY,
        // Same reply packet: this generation names a profile by slot, and
        // selection by name is the key-value era's spelling of the same
        // operation. Nothing here sends it, but a refusal still needs
        // somewhere to go rather than falling through to silence.
        Operation::SelectProfileNamed => ids::PROFILE_SELECT_LOBBY_REPLY,
        Operation::SetFavouritePlayer => ids::FAVOURITE_PLAYER_SET_REPLY,
        // PES5's alone; its own table answers it on `0x4112`. PES6 reads
        // `0x4110` as a comment.
        Operation::SetFavouriteTeam => 0x4112,
        // A refused settings request still answers on the packet the client is
        // waiting on, carrying the word that means none are stored. Refusing it
        // silently would leave a client that asks on every login waiting.
        Operation::RequestSettings => ids::SETTINGS_REPLY,
        Operation::SetMatchTime => 0x4365,
        Operation::ReportGoal => 0x4376,
        Operation::ReportClock => 0x4386,
        Operation::CancelParticipationFor => 0x4381,
        // On the sender's own answer, not on the room's relay: the sender is
        // answered on the id after the request (inferred,
        // docs/pes5-pes6-reference-facts.md, section 7).
        Operation::AssignSides => ids::PLAYER_SETTINGS_SET_REPLY,
        Operation::SetGameSettings => ids::GAME_SETTINGS_SET_REPLY,
        Operation::SetParticipation => 0x4364,
        Operation::Spectate => ids::ROOM_SPECTATOR_TOGGLE_REPLY,
        Operation::SetRoomOwner => 0x434a,
        Operation::SetRoomName => 0x434e,
        Operation::RelaySpectatorInfo => 0x4352,
        Operation::SetComment => 0x4111,
        Operation::SetProfileCard => 0x4121,
        // PES 2009's room invitations, rendered by its own profile.
        Operation::InviteToRoom => 0x4c21,
        Operation::ListRoomInvitations => 0x4c01,
        Operation::SendMail => ids::MAIL_SEND_REPLY,
        // Answered by `mail::write_refused_list` before this table is asked.
        Operation::ListMail => return None,
        Operation::LookupPeer => 0x4b01,
        Operation::GetProfileDetail => 0x4103,
        Operation::QuickMatch => ids::QUICK_GAME_SEARCH_REPLY,
        Operation::CancelQuickMatch => ids::QUICK_GAME_CANCEL_REPLY,
        Operation::GetQuickMatch => ids::QUICK_GAME_RESULT,
        Operation::QuickMatchLegacy => QUICK_MATCH_LEGACY_REPLY,
        Operation::AddFriend => ids::FRIEND_ADD_REPLY,
        Operation::RespondToFriendRequest => ids::FRIEND_RESPOND_REPLY,
        Operation::CancelFriendRequest => ids::FRIEND_CANCEL_REPLY,
        // At request + 2, for both success and failure (inferred); the default
        // `0x4511` establishes nothing. See
        // `ids::FRIEND_REMOVE_REPLY`.
        Operation::RemoveFriend => ids::FRIEND_REMOVE_REPLY,
        Operation::BlockPlayer => ids::PLAYER_BLOCK_REPLY,
        Operation::UnblockPlayer => ids::PLAYER_UNBLOCK_REPLY,
        // Groups. Every one at request + 1 (inferred and observed).
        Operation::GetGroupInfo => ids::GROUP_INFO,
        Operation::CreateGroup => ids::GROUP_CREATE_REPLY,
        Operation::ApplyToGroup => ids::GROUP_APPLY_REPLY,
        Operation::CancelGroupApplication => ids::GROUP_APPLY_CANCEL_REPLY,
        Operation::DecideOnApplicant => ids::GROUP_APPLICANT_DECIDE_REPLY,
        Operation::InviteToGroup => ids::GROUP_INVITE_REPLY,
        Operation::RespondToGroupInvite => ids::GROUP_INVITE_RESPOND_REPLY,
        Operation::CancelGroupInvite => ids::GROUP_INVITE_CANCEL_REPLY,
        Operation::KickFromGroup => ids::GROUP_KICK_REPLY,
        Operation::MessageGroup => ids::GROUP_MESSAGE_REPLY,
        Operation::ActOnGroupPostByKey => ids::GROUP_POST_BY_KEY_REPLY,
        Operation::ActOnGroupPostById => ids::GROUP_POST_BY_ID_REPLY,
        Operation::UnbanFromGroup => ids::GROUP_UNBAN_REPLY,
        Operation::CancelLeadershipOffer => ids::GROUP_LEADER_CANCEL_REPLY,
        // No client request produces a ban, so there is no reply to refuse on.
        Operation::BanFromGroup => return None,
        Operation::OfferLeadership => ids::GROUP_LEADER_OFFER_REPLY,
        Operation::RespondToLeadership => ids::GROUP_LEADER_RESPOND_REPLY,
        Operation::LeaveGroup => ids::GROUP_LEAVE_REPLY,
        Operation::DisbandGroup => ids::GROUP_DISBAND_REPLY,
        Operation::ToggleInvitePermission => ids::GROUP_PERMISSION_TOGGLE_REPLY,
        Operation::SetRecruiting => ids::GROUP_RECRUITING_SET_REPLY,
        Operation::SetGroupComment => ids::GROUP_COMMENT_SET_REPLY,
        // Answered by the list itself, or by a broadcast, so a refusal has no
        // packet of its own.
        Operation::ListLobbyUsers | Operation::RelayRoomSettings => return None,
        // The PES5 challenge flow, which this dialect does not have. See
        // `profile_pes5`.
        Operation::Challenge | Operation::RespondToChallenge | Operation::CancelChallenge => {
            return None
        }
        // Answered by the data itself, or by nothing at all, so a refusal has no
        // packet of its own.
        Operation::ListLobbies
        | Operation::ListRooms
        | Operation::LeaveLobby
        | Operation::LeaveRoom
        | Operation::RequestPeerAddresses
        | Operation::Chat
        | Operation::EndMatch => return None,
        // Produced only by the key-value era (CMD_SEND_NOTICE, the in-match
        // reports behind Command::ReportMatch, the quick match accept, and the
        // settings kept behind Command::SaveProfileData).
        Operation::SendNotice
        | Operation::SaveProfileData
        | Operation::ReportMatch
        | Operation::AcceptQuickMatch
        | Operation::ReportMatchCheck
        | Operation::SetGuest
        | Operation::KickFromRoom => return None,
        // Follows, match rejects, the public profile, player cards, mail and
        // the friend overview are routed by the key-value era only; this
        // dialect sends none of them.
        Operation::ListSocial
        | Operation::UpdateFollows
        | Operation::LockFollow
        | Operation::ListFollows
        | Operation::UpdateMatchRejects
        | Operation::ListMatchRejects
        | Operation::UpdateCoopRejects
        | Operation::ListCoopRejects
        | Operation::SetPublicProfile
        | Operation::GetPlayerCard
        | Operation::GetCoopProfile
        | Operation::ListSentMail
        | Operation::ReadMail
        | Operation::ReadSentMail
        | Operation::DeleteMail
        | Operation::DeleteSentMail => return None,
        // Groups named by their leader and standing requests, which only PES
        // 2021's clan commands produce.
        // Groups named by their leader, standing requests and joining without
        // approval, which only PES 2021's clans and PES 2013's communities
        // produce.
        Operation::OfferGroupPlace
        | Operation::WithdrawGroupOffer
        | Operation::AnswerGroupOffer
        | Operation::AcceptGroupRequests
        | Operation::DeclineGroupRequests
        | Operation::SetGroupSettings
        | Operation::JoinGroup => return None,
        // Answered by an empty list. See `empty_list_for`.
        Operation::SearchPlayers
        | Operation::ListFriends
        | Operation::ListInbox
        | Operation::SearchGroups
        | Operation::ListApplicants
        | Operation::ListGroupMembers
        | Operation::ListGroupMatches
        | Operation::SetRoomInviteOnly
        | Operation::EnterGroupLobby
        | Operation::LeaveGroupLobby
        | Operation::ListGroupBans => return None,
    })
}

/// Status code for a refusal.
///
/// Two codes are known from the recorded session: a duplicate room name and a
/// wrong room password. Everything else uses a generic failure, because
/// inventing plausible codes would risk a client reacting to the wrong one.
pub fn error_code(reason: Reject) -> i32 {
    match reason {
        Reject::WrongPassword => 0xfffffddau32 as i32,
        Reject::NameTooLong => 0xfffffff0u32 as i32,
        // Observed live: renaming a room to one this lobby already has draws all
        // ones rather than the generic failure.
        Reject::RoomNameTaken => lobby::ROOM_NAME_TAKEN,
        // Observed live: creating a profile whose name another account already
        // holds draws exactly this.
        Reject::ProfileNameTaken => PROFILE_NAME_TAKEN,
        // Inferred.
        Reject::FriendListFull | Reject::BlockListFull => FRIEND_LIST_FULL,
        Reject::NoSuchRequest => FRIEND_OFFER_DECLINED,
        // Refusing to create a group draws this rather than the generic
        // failure (inferred).
        Reject::GroupNameTaken => GROUP_NAME_TAKEN,
        Reject::GroupFull => FRIEND_LIST_FULL,
        _ => -1,
    }
}

/// Project one room occupant into its wire slot.
pub fn room_slot_from(occupant: &pes_world::model::RoomOccupant) -> RoomSlot {
    RoomSlot {
        profile: occupant.profile.get(),
        is_owner: occupant.is_owner,
        is_match_starter: occupant.is_match_starter,
        side: match occupant.side {
            Some(Side::Home) => 0,
            Some(Side::Away) => 1,
            None => UNSET,
        },
        spectator: occupant.spectator,
        position: occupant.position,
        participate: participate_byte(occupant.participant_slot),
    }
}

/// Room phase byte of a room with no match started.
pub const ROOM_PHASE_IDLE: u8 = 1;
/// Room phase byte of side selection, the first screen a started match opens.
pub const ROOM_PHASE_SIDE_SELECT: u8 = 2;
/// Room phase byte of a match under way.
pub const ROOM_PHASE_PLAYING: u8 = 7;
/// Room phase byte of a finished match.
pub const ROOM_PHASE_FINISHED: u8 = 8;
/// Room phase once some of a match's players have left the result screen
/// ("series ended", inferred).
pub const ROOM_PHASE_SERIES_ENDING: u8 = 10;

/// The room phase a started match is at after `step` pre-match screens.
pub fn setup_phase(step: u8) -> u8 {
    ROOM_PHASE_SIDE_SELECT + step.min(pes_world::model::SETUP_STEPS)
}

/// Project a room into its wire form.
pub fn room_state_from(detail: &RoomDetail) -> RoomState {
    let m = &detail.match_state;
    let mut slots = [RoomSlot::default(); ROOM_SLOTS];
    for (slot, occupant) in slots.iter_mut().zip(&detail.occupants) {
        *slot = room_slot_from(occupant);
    }
    RoomState {
        room_id: detail.id.get(),
        // The room phases (inferred,
        // docs/pes5-pes6-reference-facts.md, section 7): idle until the match
        // is started, however many have said ready before it, then side
        // selection and the screens after it, then the match and its end.
        phase: match m.phase {
            MatchPhase::Idle | MatchPhase::Ready => ROOM_PHASE_IDLE,
            MatchPhase::TeamSelect => setup_phase(m.setup_step),
            MatchPhase::Playing => ROOM_PHASE_PLAYING,
            MatchPhase::Finished => ROOM_PHASE_FINISHED,
            MatchPhase::SeriesEnding => ROOM_PHASE_SERIES_ENDING,
        },
        match_state: m.state,
        name: detail.name.clone(),
        clock: m.clock,
        slots,
        home_team: m.home_team,
        away_team: m.away_team,
        home_goals: PeriodScores(m.home_goals.0),
        away_goals: PeriodScores(m.away_goals.0),
        locked: detail.locked,
        ..RoomState::default()
    }
}

// --- Match start, player settings and participation ------------------------

/// Length of a `0x4371` ready notice: a profile id and a flag.
pub const READY_NOTICE_LEN: usize = 5;

/// Length of a `0x4362` match-start notification.
pub const MATCH_START_LEN: usize = 37;

/// Leading byte of a match-start notification. Purpose unknown; a captured
/// server sends this value and nothing has been seen to vary it.
pub const MATCH_START_TAG: u8 = 0x02;

/// Encode a `0x4362` match-start notification.
///
/// A tag byte followed by the participating profiles in slot order, zero-padded
/// to a fixed length.
pub fn match_start_body(participants: &[i32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(MATCH_START_LEN);
    out.push(MATCH_START_TAG);
    for profile in participants {
        out.extend_from_slice(&profile.to_be_bytes());
    }
    out.resize(MATCH_START_LEN, 0);
    out
}

/// Read the participating profiles from a `0x4362` notification.
pub fn read_match_start(body: &[u8]) -> Option<Vec<i32>> {
    if body.len() < MATCH_START_LEN {
        return None;
    }
    let mut out = Vec::new();
    let mut at = 1;
    while at + 4 <= MATCH_START_LEN {
        let profile = i32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
        // Zero marks the end of the list rather than a profile.
        if profile == 0 {
            break;
        }
        out.push(profile);
        at += 4;
    }
    Some(out)
}

/// Re-encode a side assignment into the `0x4369` request layout.
///
/// The recorded session forwards the request bytes it received rather than
/// rebuilding them, so this exists to reproduce that shape from the domain's
/// view of it. Slots the assignment does not fill are zeroed, which is how an
/// empty slot appears on the wire.
pub fn side_assignment_body(slots: &[SideAssignment]) -> Vec<u8> {
    let mut out = vec![0u8; SIDE_SLOTS * SIDE_SLOT_LEN];
    for (i, slot) in slots.iter().take(SIDE_SLOTS).enumerate() {
        let at = i * SIDE_SLOT_LEN;
        out[at..at + 4].copy_from_slice(&slot.profile.get().to_be_bytes());
        out[at + 4] = match slot.side {
            Side::Home => 0,
            Side::Away => 1,
        };
        out[at + 7] = u8::from(slot.leader);
    }
    out
}

/// Encode a `0x436b` player-settings broadcast.
///
/// The recorded session prefixes a zero byte to the request it received and
/// forwards that unchanged, so the body is echoed rather than re-derived.
pub fn player_settings_body(request: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + request.len());
    out.push(0);
    out.extend_from_slice(request);
    out
}

/// Length of a `0x4384` points table.
pub const MATCH_POINTS_LEN: usize = 112;
/// Bytes per participant entry in a `0x4384` points table.
pub const MATCH_POINTS_ENTRY_LEN: usize = 22;
/// Participant entries a `0x4384` points table always carries.
pub const MATCH_POINTS_ENTRIES: usize = 4;

/// Encode a `0x4384` points table: what the match just played did to each of
/// its participants.
///
/// Inferred, docs/pes5-pes6-reference-facts.md, section 4, and the field order
/// READ from the client (`0xb6dd00`). A status, then four 22-byte entries:
/// profile id, points this match added (u16), points total after it (i32),
/// four unnamed u16 fields, rating after it (u16), rating before it (u16). An
/// unused entry is 22 zero bytes. Then two groups' id, points added and points
/// total, left zero: the World keeps no group points.
///
/// The numbers are the World's (`pes_world::standings`), whose rules are
/// chosen. A participant the match recorded nothing for is its id and zeros.
pub fn match_points_body(
    participants: &[pes_world::ids::ProfileId],
    lines: &[pes_world::standings::ResultLine],
) -> Vec<u8> {
    let short = |v: u32| v.min(u32::from(u16::MAX)) as u16;
    let mut out = Vec::with_capacity(MATCH_POINTS_LEN);
    out.extend_from_slice(&status_body(STATUS_OK));
    for profile in participants.iter().take(MATCH_POINTS_ENTRIES) {
        out.extend_from_slice(&profile.get().to_be_bytes());
        match lines.iter().find(|l| l.profile == *profile) {
            Some(line) => {
                // On the profile's own scale (`PlayerStats::fixed_points`),
                // which can fall; a fall is shown as nothing added.
                let after = line.stats.fixed_points();
                let before = before_match(&line.stats, line.progress.points).fixed_points();
                let total = after.min(i32::MAX as u32) as i32;
                out.extend_from_slice(&short(after.saturating_sub(before)).to_be_bytes());
                out.extend_from_slice(&total.to_be_bytes());
                out.extend_from_slice(&[0u8; 8]);
                out.extend_from_slice(&short(line.progress.rating_after).to_be_bytes());
                out.extend_from_slice(&short(line.progress.rating_before).to_be_bytes());
            }
            None => out.extend_from_slice(&[0u8; MATCH_POINTS_ENTRY_LEN - 4]),
        }
    }
    out.resize(MATCH_POINTS_LEN, 0);
    out
}

/// A record as it was before the match that added `points` league points to
/// it: three a win, one a draw, none a loss.
pub(crate) fn before_match(
    after: &pes_world::records::PlayerStats,
    points: u32,
) -> pes_world::records::PlayerStats {
    let mut before = *after;
    match points {
        3 => before.won = before.won.saturating_sub(1),
        1 => before.drawn = before.drawn.saturating_sub(1),
        _ => before.lost = before.lost.saturating_sub(1),
    }
    before.played = before.played.saturating_sub(1);
    before
}

/// Bytes per slot in a `0x4365` participation-status packet.
pub const PARTICIPATION_SLOT_LEN: usize = 6;

/// Length of a `0x4365` participation-status packet.
pub const PARTICIPATION_STATUS_LEN: usize = ROOM_SLOTS * PARTICIPATION_SLOT_LEN;

/// One entry in a participation-status packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ParticipationEntry {
    pub profile: i32,
    pub position: u8,
    /// Index among participants, or `None` for someone watching.
    pub slot: Option<u8>,
}

/// The `0x4365` entries for a room's occupants: every one of them, with its
/// room position and its participant slot, those not taking part as `ff`.
pub fn participation_entries(
    occupants: &[pes_world::model::RoomOccupant],
) -> Vec<ParticipationEntry> {
    occupants
        .iter()
        .map(|o| ParticipationEntry {
            profile: o.profile.get(),
            position: o.position,
            slot: o.participant_slot,
        })
        .collect()
}

/// Encode a `0x4365` participation-status packet.
///
/// Four entries whatever the occupancy; an empty one is `00 00 00 00 00 ff`,
/// (inferred, docs/pes5-pes6-reference-facts.md, section 7).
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

/// Decode a `0x4365` participation-status packet.
pub fn read_participation_status(body: &[u8]) -> Option<Vec<ParticipationEntry>> {
    if body.len() < PARTICIPATION_STATUS_LEN {
        return None;
    }
    Some(
        (0..ROOM_SLOTS)
            .map(|i| {
                let o = i * PARTICIPATION_SLOT_LEN;
                ParticipationEntry {
                    profile: i32::from_be_bytes([body[o], body[o + 1], body[o + 2], body[o + 3]]),
                    position: body[o + 4],
                    slot: participate_slot(body[o + 5]),
                }
            })
            .collect(),
    )
}
