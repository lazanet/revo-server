//! Record sizes held against a second, independently inferred set.
//!
//! Every layout in this crate was derived from the recorded session plus live
//! probes against it. A second set of record sizes is also inferred, and where
//! the two agree a layout is confirmed rather than merely self-consistent.
//! The sizes are reproduced here as constants so a change on our side that
//! drifts from either fails rather than passes quietly.
//!
//! This file is a cross-check, not a second specification. Where the two
//! disagree, we follow the recorded session, which is verified byte-for-byte.

use pes_era_fixedbinary::lobby::{PING_REPLY_LEN, PLAYER_INFO_LEN, PROFILE_INFO_LEN};
use pes_era_fixedbinary::{
    MATCH_START_LEN, PARTICIPATION_STATUS_LEN, PEER_RECORD_LEN, READY_NOTICE_LEN,
};

/// The player-list record: `4 + 48 + 4 + 48 + 23`.
const INFERRED_PLAYER_LIST_RECORD: usize = 4 + 48 + 4 + 48 + 23;

/// The profile detail: `4 + 4 + 48 + 4 + 48 + 314`, status prefix included.
const INFERRED_PROFILE_DETAIL: usize = 4 + 4 + 48 + 4 + 48 + 314;

/// The peer-address record.
const INFERRED_PEER_RECORD: usize = 75;

/// The ping reply.
const INFERRED_PING_REPLY: usize = 44;

/// The match start notice.
const INFERRED_MATCH_START: usize = 37;

/// The ready notice.
const INFERRED_READY_NOTICE: usize = 5;

/// The participation status packet.
const INFERRED_ROOM_INFO_SHORT: usize = 24;

#[test]
fn the_player_list_record_agrees_with_the_inferred_size() {
    assert_eq!(PLAYER_INFO_LEN, INFERRED_PLAYER_LIST_RECORD);
    assert_eq!(PLAYER_INFO_LEN, 127);
}

#[test]
fn the_profile_detail_agrees_with_the_inferred_size() {
    // The inferred size counts the four-byte status prefix; we keep it
    // outside the record, so the comparison adds it back.
    assert_eq!(PROFILE_INFO_LEN + 4, INFERRED_PROFILE_DETAIL);
    assert_eq!(PROFILE_INFO_LEN + 4, 422);
}

#[test]
fn the_peer_record_agrees_with_the_inferred_size() {
    // The packet that makes peer-to-peer play work, so agreement here matters
    // more than anywhere else: a wrong offset means two clients never find each
    // other and nothing on the server looks broken.
    assert_eq!(PEER_RECORD_LEN, INFERRED_PEER_RECORD);
}

#[test]
fn the_ping_reply_agrees_with_the_inferred_size() {
    assert_eq!(PING_REPLY_LEN, INFERRED_PING_REPLY);
}

#[test]
fn the_match_start_notification_agrees_with_the_inferred_size() {
    assert_eq!(MATCH_START_LEN, INFERRED_MATCH_START);
}

#[test]
fn the_ready_notice_agrees_with_the_inferred_size() {
    assert_eq!(READY_NOTICE_LEN, INFERRED_READY_NOTICE);
}

#[test]
fn the_participation_status_packet_agrees_with_the_inferred_size() {
    assert_eq!(PARTICIPATION_STATUS_LEN, INFERRED_ROOM_INFO_SHORT);
}

/// The tail of the 127-byte player-list record after the room id.
///
/// Two inferred layouts of the first 110 bytes agree. After the room id, the
/// one this server follows is:
///
/// | Offset | Field |
/// |---|---|
/// | 110 | points, `i32` |
/// | 114 | rating, `u16` |
/// | 116 | matches, `u16` |
/// | 118 | wins, `u16` |
/// | 120 | losses, `u16` |
/// | 122 | draws, `u16` |
/// | 124 | language, `u16` |
/// | 126 | competition flag, byte |
///
/// The alternative starts at 110 with two `0x3fff` fillers and shifts wins,
/// losses and draws down. Only the client knows which field it reads; the
/// client test in `STATUS.md` stands.
#[test]
fn the_player_list_tail_is_points_rating_and_record() {
    use pes_era_fixedbinary::lobby::{player_info_body, PlayerInfo, Record};

    let info = PlayerInfo {
        points: 0x0102_0304,
        rating: 0x0506,
        record: Record {
            wins: 7,
            losses: 8,
            draws: 9,
        },
        language: 0x0a0b,
        game_status: 1,
        ..Default::default()
    };
    let b = player_info_body(&info);
    assert_eq!(&b[110..114], &[1, 2, 3, 4], "points is four bytes at 110");
    assert_eq!(&b[114..116], &[5, 6], "rating at 114");
    assert_eq!(
        u16::from_be_bytes([b[116], b[117]]),
        24,
        "matches is derived from 7+8+9, at 116"
    );
    assert_eq!(u16::from_be_bytes([b[118], b[119]]), 7, "wins at 118");
    assert_eq!(u16::from_be_bytes([b[120], b[121]]), 8, "losses at 120");
    assert_eq!(u16::from_be_bytes([b[122], b[123]]), 9, "draws at 122");
    assert_eq!(
        &b[124..127],
        &[0x0a, 0x0b, 1],
        "language and competition flag"
    );
}

/// The participation sentinel: `0xff` means **not** participating, and a
/// participant carries an index instead (inferred, and a finding this project
/// originally had backwards).
#[test]
fn the_participation_sentinel_is_ff() {
    use pes_era_fixedbinary::participate_byte;
    assert_eq!(
        participate_byte(None),
        0xff,
        "absent means not participating"
    );
    assert_eq!(
        participate_byte(Some(0)),
        0,
        "the first participant is index zero"
    );
    assert_eq!(participate_byte(Some(1)), 1);
}
