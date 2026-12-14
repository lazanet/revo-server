//! Group record layouts.
//!
//! Every one is inferred, and the recorded session never sends any of these
//! packets. So unlike the room and player records there is no second reading
//! and no capture to check against, and
//! each layout is a transcription of one file rather than a corroborated
//! finding.
//!
//! # Rows come several to a packet
//!
//! The room and player lists send one packet per entry. Every list here packs
//! rows into one packet and splits at a fixed count: six for groups and members,
//! eight for applicants (inferred).

use pes_world::groups::{Group, GroupRole};
use pes_world::model::{GroupMember, GroupSummary};

use crate::write_padded;

/// Name field width, shared by every group and player record.
pub const GROUP_NAME_LEN: usize = 48;

/// Bytes per row in a group list, `0x5022`.
pub const GROUP_SUMMARY_LEN: usize = 4 + GROUP_NAME_LEN;

/// Groups per `0x5022` packet.
pub const GROUPS_PER_PACKET: usize = 6;

/// Bytes per row in a member list, `0x5062`.
///
/// The same 164-byte record the abandoned friends-list encoder used, which is
/// why that dead code exists: it was copied from here.
pub const GROUP_MEMBER_LEN: usize = 4 + GROUP_NAME_LEN + 112;

/// Members per `0x5062` packet.
pub const MEMBERS_PER_PACKET: usize = 6;

/// Bytes per row in an applicant list, `0x503c`.
///
/// Sixty: the profile id **twice**, then the name, then four bytes of padding.
/// The repeat is in the encoder plainly and is not a transcription slip; what
/// the second copy is for is not established.
pub const GROUP_APPLICANT_LEN: usize = 4 + 4 + GROUP_NAME_LEN + 4;

/// Applicants per `0x503c` packet.
pub const APPLICANTS_PER_PACKET: usize = 8;

/// Bytes per row in a ban list, `0x5090`.
///
/// READ from the client's entry parser (`0xb750f0`): a u32 profile id, then a
/// 48-byte name, repeated until the packet runs out. The client keeps up to 40
/// rows (0x28) in records of 56 bytes, of which it fills these 52.
pub const GROUP_BAN_LEN: usize = 4 + GROUP_NAME_LEN;

/// Bans per `0x5090` packet. CHOSEN: the parser reads to the end of the body, so
/// any count fits; six matches the other group lists.
pub const BANS_PER_PACKET: usize = 6;

/// Most rows the client keeps of a ban list (READ: the loop bound at `0xb75137`).
pub const BANS_KEPT: usize = 40;

/// Total length of the group info record, `0x5025`.
pub const GROUP_INFO_LEN: usize = 4 + 4 + 48 + 16 + 4 + 48 + 519;

/// Lobby field width inside a member record.
pub const MEMBER_LOBBY_NAME_LEN: usize = 32;

/// Sentinel for a member who is not in a lobby.
pub const MEMBER_NO_LOBBY: u8 = 0xff;

/// Constant written after the lobby name (inferred).
///
/// The value is surprising, which
/// is as much as anyone knows about it. Copied rather than interpreted.
pub const MEMBER_LOBBY_MARKER: u8 = 0x03;

/// One row of a group list.
pub fn group_summary_record(summary: &GroupSummary) -> Vec<u8> {
    let mut out = Vec::with_capacity(GROUP_SUMMARY_LEN);
    out.extend_from_slice(&summary.id.get().to_be_bytes());
    write_padded(&mut out, &summary.name, GROUP_NAME_LEN);
    debug_assert_eq!(out.len(), GROUP_SUMMARY_LEN);
    out
}

/// One row of an applicant list.
pub fn group_applicant_record(member: &GroupMember) -> Vec<u8> {
    let mut out = Vec::with_capacity(GROUP_APPLICANT_LEN);
    let id = member.profile.get().to_be_bytes();
    // Twice (inferred).
    out.extend_from_slice(&id);
    out.extend_from_slice(&id);
    write_padded(&mut out, member.name.as_str(), GROUP_NAME_LEN);
    out.extend_from_slice(&[0; 4]);
    debug_assert_eq!(out.len(), GROUP_APPLICANT_LEN);
    out
}

/// One row of a member list.
///
/// Field offsets, all inferred:
///
/// ```text
///   0   4  profile id
///   4  48  name
///  52   1  role
///  53   1  division
///  54   2  rating
///  56   2  server id
///  58   1  lobby index, or 0xff for none
///  59  32  lobby name
///  91   1  a constant 3
///  92   1  lobby type
///  93  71  unwritten
/// ```
///
/// A group-match count can also land at offset 92, on top of the lobby type,
/// which reads as an off-by-one and is not reproduced: the field is left at 93, and zero either way until group matches
/// exist to count.
pub fn group_member_record(member: &GroupMember) -> Vec<u8> {
    let mut out = vec![0u8; GROUP_MEMBER_LEN];
    out[0..4].copy_from_slice(&member.profile.get().to_be_bytes());
    let name = member.name.as_str().as_bytes();
    let n = name.len().min(GROUP_NAME_LEN);
    out[4..4 + n].copy_from_slice(&name[..n]);
    out[52] = member.role.code();
    out[53] = member.division;
    out[54..56].copy_from_slice(&member.rating.to_be_bytes());
    match member.lobby {
        Some(lobby) => {
            out[58] = lobby;
            let lname = member.lobby_name.as_bytes();
            let ln = lname.len().min(MEMBER_LOBBY_NAME_LEN);
            out[59..59 + ln].copy_from_slice(&lname[..ln]);
            out[91] = MEMBER_LOBBY_MARKER;
        }
        None => out[58] = MEMBER_NO_LOBBY,
    }
    out
}

/// Read a member row back. For tests and the corpus tooling.
pub fn read_group_member(body: &[u8]) -> Option<(i32, String, GroupRole, Option<u8>)> {
    if body.len() < GROUP_MEMBER_LEN {
        return None;
    }
    let id = i32::from_be_bytes([body[0], body[1], body[2], body[3]]);
    let name =
        String::from_utf8_lossy(body[4..52].split(|b| *b == 0).next().unwrap_or(&[])).into_owned();
    let lobby = (body[58] != MEMBER_NO_LOBBY).then_some(body[58]);
    Some((id, name, GroupRole::from_code(body[52]), lobby))
}

/// The group info record, `0x5025`.
///
/// Offsets, inferred. The first four bytes are never written, so they are zeros here too rather than being closed up:
///
/// ```text
///   0   4  unwritten
///   4   4  group id
///   8  48  name
///  56   4  league position
///  60   4  points
///  64   2  matches
///  66   2  victories
///  68   2  defeats
///  70   2  draws
///  72   4  leader profile id
///  76  48  leader name
/// 124   1  members
/// 125   1  seats
/// 126   4  level
/// 130   1  recruiting flag
/// 131 256  recruiting comment
/// 387 256  group comment
/// ```
pub fn group_info_record(group: &Group, leader: Option<&GroupMember>, members: u8) -> Vec<u8> {
    let mut out = vec![0u8; GROUP_INFO_LEN];
    out[4..8].copy_from_slice(&group.id.get().to_be_bytes());
    let name = group.name.as_bytes();
    let n = name.len().min(GROUP_NAME_LEN);
    out[8..8 + n].copy_from_slice(&name[..n]);
    out[56..60].copy_from_slice(&group.position.to_be_bytes());
    out[60..64].copy_from_slice(&group.points.to_be_bytes());
    out[64..66].copy_from_slice(&group.matches.to_be_bytes());
    out[66..68].copy_from_slice(&group.victories.to_be_bytes());
    out[68..70].copy_from_slice(&group.defeats.to_be_bytes());
    out[70..72].copy_from_slice(&group.draws.to_be_bytes());
    if let Some(leader) = leader {
        out[72..76].copy_from_slice(&leader.profile.get().to_be_bytes());
        let lname = leader.name.as_str().as_bytes();
        let ln = lname.len().min(GROUP_NAME_LEN);
        out[76..76 + ln].copy_from_slice(&lname[..ln]);
    }
    out[124] = members;
    out[125] = group.slots;
    out[126..130].copy_from_slice(&group.level.to_be_bytes());
    out[130] = group.recruiting;
    copy_text(&mut out, 131, &group.recruit_comment, 256);
    copy_text(&mut out, 387, &group.comment, 256);
    out
}

/// One row of the ban list: profile id, then the name padded to 48.
pub fn group_ban_record(member: &GroupMember) -> Vec<u8> {
    let mut out = vec![0u8; GROUP_BAN_LEN];
    out[0..4].copy_from_slice(&member.profile.get().to_be_bytes());
    let name = member.name.as_str().as_bytes();
    let n = name.len().min(GROUP_NAME_LEN - 1);
    out[4..4 + n].copy_from_slice(&name[..n]);
    out
}

fn copy_text(out: &mut [u8], at: usize, text: &str, width: usize) {
    let bytes = text.as_bytes();
    let n = bytes.len().min(width.saturating_sub(1));
    out[at..at + n].copy_from_slice(&bytes[..n]);
}

/// Split rows into packets of at most `per_packet`.
///
/// Every group list does this and the counts differ per list, so it is one
/// helper rather than three loops. An empty list produces no packets at all,
/// (inferred): lists are bracketed by markers and the entry packet is simply
/// absent when there is nothing to put in it.
pub fn chunk_rows(rows: Vec<Vec<u8>>, per_packet: usize) -> Vec<Vec<u8>> {
    rows.chunks(per_packet)
        .map(|chunk| chunk.concat())
        .collect()
}
