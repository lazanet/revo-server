//! Lobby occupancy and profile detail.
//!
//! Two records, both verified against the recorded session. They are the
//! largest fixed layouts in the protocol and they share a prefix, which is worth
//! noticing: the first fourteen fields of a profile-detail record are the first
//! fourteen of a player-list record, in the same order.
//!
//! Both carry group fields that the recorded session fills with zeros and a
//! constant name. That is the club surface at `0x5020`-`0x50f2`, present in
//! the wire format long before anything here served it. Kept as real fields rather than padding, so the group work is a
//! matter of filling them in.

use pes_world::ids::ProfileId;

/// Width of a name field in both records.
pub const NAME_LEN: usize = 48;
/// Width of the group-name field.
pub const GROUP_NAME_LEN: usize = 48;
/// Width of the free-text comment in a profile-detail record.
pub const COMMENT_LEN: usize = 256;
/// Recent teams reported in a profile-detail record.
pub const RECENT_TEAMS: usize = 5;
/// Marks a recent-team slot as unused.
pub const NO_TEAM: u16 = 0xffff;

/// Length of a `0x4212` player-list record, and of the `0x4220` arrival
/// notification that shares its shape.
pub const PLAYER_INFO_LEN: usize = 127;
/// Length of a profile-detail body, excluding its four-byte status prefix.
pub const PROFILE_INFO_LEN: usize = 418;

/// Win, loss and draw counts, plus what is derived from them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Record {
    pub wins: u16,
    pub losses: u16,
    pub draws: u16,
}

impl Record {
    /// Matches played, which the wire carries separately from the components.
    pub fn matches(&self) -> u16 {
        self.wins
            .saturating_add(self.losses)
            .saturating_add(self.draws)
    }
}

/// One entry in a lobby's player list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlayerInfo {
    pub profile: ProfileId,
    pub name: String,
    pub group: i32,
    pub group_name: String,
    pub group_status: u8,
    pub division: u8,
    /// Room the player is in, or zero for the lobby itself.
    pub room: i32,
    pub points: i32,
    /// The rating (inferred; also read as a category).
    pub rating: u16,
    pub record: Record,
    /// Language (inferred). Zero in the capture.
    pub language: u16,
    /// `0` idle, `1` in competition (inferred). Zero in the capture.
    pub game_status: u8,
}

/// A profile's full detail.
///
/// Shares its first fourteen fields with [`PlayerInfo`], minus the room id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileInfo {
    pub profile: ProfileId,
    pub name: String,
    pub group: i32,
    pub group_name: String,
    pub group_status: u8,
    pub division: u8,
    pub points: i32,
    pub rating: u16,
    pub record: Record,
    pub streak: u16,
    pub best_streak: u16,
    pub disconnects: u16,
    pub goals_scored: i32,
    pub goals_allowed: i32,
    /// Free text the player sets with `0x4110`.
    pub comment: String,
    pub rank: i32,
    /// Teams most recently used. Unfilled slots are [`NO_TEAM`].
    pub recent_teams: Vec<u16>,
    /// Cup medals: competition gold and silver, winners' cup gold and
    /// silver (inferred order).
    pub medals: [u16; 4],
}

fn write_padded(out: &mut Vec<u8>, value: &str, width: usize) {
    crate::write_padded(out, value, width)
}

fn read_string(body: &[u8]) -> String {
    let end = body.iter().position(|b| *b == 0).unwrap_or(body.len());
    String::from_utf8_lossy(&body[..end]).into_owned()
}

/// Encode a `0x4212` player-list record.
pub fn player_info_body(info: &PlayerInfo) -> Vec<u8> {
    let mut out = Vec::with_capacity(PLAYER_INFO_LEN);
    out.extend_from_slice(&info.profile.get().to_be_bytes());
    write_padded(&mut out, &info.name, NAME_LEN);
    out.extend_from_slice(&info.group.to_be_bytes());
    write_padded(&mut out, &info.group_name, GROUP_NAME_LEN);
    out.push(info.group_status);
    out.push(info.division);
    out.extend_from_slice(&info.room.to_be_bytes());
    out.extend_from_slice(&info.points.to_be_bytes());
    out.extend_from_slice(&info.rating.to_be_bytes());
    out.extend_from_slice(&info.record.matches().to_be_bytes());
    out.extend_from_slice(&info.record.wins.to_be_bytes());
    out.extend_from_slice(&info.record.losses.to_be_bytes());
    out.extend_from_slice(&info.record.draws.to_be_bytes());
    // Three zero bytes in the capture, inferred to be a `u16` language and a
    // byte for whether the player is in a competition. Both readings agree
    // byte for byte while the values are zero.
    out.extend_from_slice(&info.language.to_be_bytes());
    out.push(info.game_status);
    debug_assert_eq!(out.len(), PLAYER_INFO_LEN);
    out
}

/// Decode a `0x4212` player-list record.
pub fn read_player_info(body: &[u8]) -> Option<PlayerInfo> {
    if body.len() < PLAYER_INFO_LEN {
        return None;
    }
    let be32 = |at: usize| i32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
    let be16 = |at: usize| u16::from_be_bytes([body[at], body[at + 1]]);
    Some(PlayerInfo {
        profile: ProfileId(be32(0)),
        name: read_string(&body[4..4 + NAME_LEN]),
        group: be32(52),
        group_name: read_string(&body[56..56 + GROUP_NAME_LEN]),
        group_status: body[104],
        division: body[105],
        room: be32(106),
        points: be32(110),
        rating: be16(114),
        record: Record {
            wins: be16(118),
            losses: be16(120),
            draws: be16(122),
        },
        language: be16(124),
        game_status: body[126],
    })
}

/// Encode a profile-detail body, without its four-byte status prefix.
pub fn profile_info_body(info: &ProfileInfo) -> Vec<u8> {
    let mut out = Vec::with_capacity(PROFILE_INFO_LEN);
    out.extend_from_slice(&info.profile.get().to_be_bytes());
    write_padded(&mut out, &info.name, NAME_LEN);
    out.extend_from_slice(&info.group.to_be_bytes());
    write_padded(&mut out, &info.group_name, GROUP_NAME_LEN);
    out.push(info.group_status);
    out.push(info.division);
    out.extend_from_slice(&info.points.to_be_bytes());
    out.extend_from_slice(&info.rating.to_be_bytes());
    out.extend_from_slice(&info.record.matches().to_be_bytes());
    out.extend_from_slice(&info.record.wins.to_be_bytes());
    out.extend_from_slice(&info.record.losses.to_be_bytes());
    out.extend_from_slice(&info.record.draws.to_be_bytes());
    out.extend_from_slice(&info.streak.to_be_bytes());
    out.extend_from_slice(&info.best_streak.to_be_bytes());
    out.extend_from_slice(&info.disconnects.to_be_bytes());
    out.extend_from_slice(&info.goals_scored.to_be_bytes());
    out.extend_from_slice(&info.goals_allowed.to_be_bytes());
    write_padded(&mut out, &info.comment, COMMENT_LEN);
    out.extend_from_slice(&info.rank.to_be_bytes());
    // Record offsets 394..408: competition gold and silver medals, an unknown
    // u16, winners' cup gold and silver medals, an unknown u16, an unknown byte
    // and the language byte, or the language as a u16 at 406 (inferred,
    // docs/pes5-pes6-reference-facts.md, section 7). A
    // recorded session sends zeros for every one. This sends the medals from
    // finished cups at 394, 396, 400 and 402, and zeros elsewhere.
    let [cg, cs, wg, ws] = info.medals;
    out.extend_from_slice(&cg.to_be_bytes());
    out.extend_from_slice(&cs.to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&wg.to_be_bytes());
    out.extend_from_slice(&ws.to_be_bytes());
    out.extend_from_slice(&[0u8; 4]);
    for i in 0..RECENT_TEAMS {
        let team = info.recent_teams.get(i).copied().unwrap_or(NO_TEAM);
        out.extend_from_slice(&team.to_be_bytes());
    }
    debug_assert_eq!(out.len(), PROFILE_INFO_LEN);
    out
}

/// Length of a `0x4b01` ping reply.
pub const PING_REPLY_LEN: usize = 44;
/// Width of an address field in a ping reply.
pub const PING_ADDR_LEN: usize = 16;

/// Encode a `0x4b01` ping reply.
///
/// Status, then both address and port pairs, then the profile they belong to.
/// The same pair of addresses the peer-address exchange carries, which is what
/// makes this a directory lookup rather than a measurement: the server never
/// pings anything.
pub fn ping_reply_body(
    primary: (&str, u16),
    secondary: (&str, u16),
    profile: ProfileId,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(PING_REPLY_LEN);
    out.extend_from_slice(&0i32.to_be_bytes());
    write_padded(&mut out, primary.0, PING_ADDR_LEN);
    out.extend_from_slice(&primary.1.to_be_bytes());
    write_padded(&mut out, secondary.0, PING_ADDR_LEN);
    out.extend_from_slice(&secondary.1.to_be_bytes());
    out.extend_from_slice(&profile.get().to_be_bytes());
    debug_assert_eq!(out.len(), PING_REPLY_LEN);
    out
}

/// Ping reply for a profile that is not in this lobby.
///
/// Four `0xff` bytes and nothing else, which is a shorter packet rather than a
/// full reply carrying an error.
pub const PING_UNKNOWN: [u8; 4] = [0xff, 0xff, 0xff, 0xff];

/// A room name that another room in this lobby already holds.
///
/// The recorded session refuses a rename with this rather than with the generic
/// failure, so it has its own code.
pub const ROOM_NAME_TAKEN: i32 = -1;

/// Width of the name field in a `0x434d` rename request.
pub const RENAME_NAME_LEN: usize = 63;

/// Parse a `0x434d` room-rename request.
///
/// A name, then a flag saying whether a password applies, then the password.
/// The flag matters: a rename that clears the flag also clears the password, so
/// reading only the password field would leave a room locked.
pub fn parse_rename(body: &[u8]) -> Option<(String, Option<String>)> {
    if body.len() < 65 {
        return None;
    }
    let name = read_string(&body[..RENAME_NAME_LEN]);
    let password = if body[64] == 1 {
        let end = body.len().min(80);
        Some(read_string(&body[65..end])).filter(|p: &String| !p.is_empty())
    } else {
        None
    };
    Some((name, password))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_player_record_is_one_hundred_and_twenty_seven_bytes() {
        // Captured live at exactly this length. A record that drifts by a byte
        // shifts every entry after it in the list.
        assert_eq!(
            player_info_body(&PlayerInfo::default()).len(),
            PLAYER_INFO_LEN
        );
    }

    #[test]
    fn a_profile_record_is_four_hundred_and_eighteen_bytes() {
        // Plus the four-byte status prefix, giving the 422 captured live.
        assert_eq!(
            profile_info_body(&ProfileInfo::default()).len(),
            PROFILE_INFO_LEN
        );
        assert_eq!(PROFILE_INFO_LEN + 4, 422);
    }

    #[test]
    fn a_player_record_round_trips() {
        let info = PlayerInfo {
            profile: ProfileId(1),
            name: "TestPlayer".into(),
            group: 0,
            group_name: String::new(),
            group_status: 0,
            division: 4,
            room: 7,
            points: 1234,
            rating: 9,
            record: Record {
                wins: 3,
                losses: 2,
                draws: 1,
            },
            language: 0,
            game_status: 0,
        };
        assert_eq!(read_player_info(&player_info_body(&info)), Some(info));
    }

    #[test]
    fn matches_are_derived_rather_than_stored() {
        // The wire carries the total alongside its components, so the two can
        // disagree. Deriving it means they cannot.
        let r = Record {
            wins: 3,
            losses: 2,
            draws: 1,
        };
        assert_eq!(r.matches(), 6);
        let body = player_info_body(&PlayerInfo {
            record: r,
            ..Default::default()
        });
        assert_eq!(u16::from_be_bytes([body[116], body[117]]), 6);
    }

    #[test]
    fn a_long_name_is_truncated_rather_than_shifting_the_record() {
        let info = PlayerInfo {
            name: "x".repeat(100),
            ..Default::default()
        };
        assert_eq!(player_info_body(&info).len(), PLAYER_INFO_LEN);
    }

    #[test]
    fn unused_recent_team_slots_are_marked_not_zeroed() {
        // Zero is a valid team id, so absence needs its own value.
        let body = profile_info_body(&ProfileInfo {
            recent_teams: vec![7],
            ..Default::default()
        });
        let tail = &body[PROFILE_INFO_LEN - RECENT_TEAMS * 2..];
        assert_eq!(u16::from_be_bytes([tail[0], tail[1]]), 7);
        for i in 1..RECENT_TEAMS {
            assert_eq!(u16::from_be_bytes([tail[i * 2], tail[i * 2 + 1]]), NO_TEAM);
        }
    }

    #[test]
    fn the_trailing_bytes_round_trip() {
        // Padding in the capture, named fields as inferred. Encoding them as real fields is byte-identical while they are zero,
        // which is what a deployment that does not set them sends.
        let info = PlayerInfo {
            language: 0x0102,
            game_status: 1,
            ..Default::default()
        };
        let body = player_info_body(&info);
        assert_eq!(&body[124..127], &[0x01, 0x02, 0x01]);
        let back = read_player_info(&body).unwrap();
        assert_eq!(back.language, 0x0102);
        assert_eq!(back.game_status, 1);
    }

    #[test]
    fn the_two_records_share_a_prefix() {
        // The first fourteen fields match, minus the room id the player list
        // carries. Worth pinning: an edit to one that forgets the other would
        // pass every other test here.
        let player = player_info_body(&PlayerInfo {
            profile: ProfileId(5),
            name: "Same".into(),
            ..Default::default()
        });
        let profile = profile_info_body(&ProfileInfo {
            profile: ProfileId(5),
            name: "Same".into(),
            ..Default::default()
        });
        assert_eq!(
            player[..106],
            profile[..106],
            "id, name, group and division"
        );
    }

    #[test]
    fn a_ping_reply_is_forty_four_bytes() {
        let body = ping_reply_body(("10.0.0.1", 5730), ("", 0), ProfileId(1));
        assert_eq!(body.len(), PING_REPLY_LEN);
        assert_eq!(&body[4..12], b"10.0.0.1");
        assert_eq!(u16::from_be_bytes([body[20], body[21]]), 5730);
        assert_eq!(i32::from_be_bytes(body[40..44].try_into().unwrap()), 1);
    }

    #[test]
    fn a_rename_carries_a_password_flag_not_just_a_password() {
        // Clearing the flag clears the password. Reading only the password field
        // would leave a room locked after its owner unlocked it.
        let mut body = vec![0u8; 80];
        body[..7].copy_from_slice(b"MyRoom\0");
        body[64] = 1;
        body[65..69].copy_from_slice(b"pass");
        assert_eq!(
            parse_rename(&body),
            Some(("MyRoom".into(), Some("pass".into())))
        );

        body[64] = 0;
        assert_eq!(parse_rename(&body), Some(("MyRoom".into(), None)));
    }

    #[test]
    fn a_short_rename_request_is_malformed() {
        assert_eq!(parse_rename(&[0u8; 10]), None);
    }
}
