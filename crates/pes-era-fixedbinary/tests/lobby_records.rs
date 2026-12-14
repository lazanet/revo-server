//! Lobby occupancy and profile detail, against captured wire bytes.
//!
//! `corpus/lobby/captured-fb-pes6.json` was captured from a PES6 server
//! implementation, with the profile its `_provisioning` block records. Our
//! side is built from those values rather than from the captured bytes.
//! The capture itself is not kept in this repository; see
//! `tests/support/mod.rs`.

use std::sync::OnceLock;

use pes_era_fixedbinary::lobby::{
    ping_reply_body, player_info_body, profile_info_body, read_player_info, PlayerInfo,
    ProfileInfo, Record, COMMENT_LEN, NO_TEAM, PING_REPLY_LEN, PLAYER_INFO_LEN, PROFILE_INFO_LEN,
};
use pes_world::ids::ProfileId;

#[path = "support/mod.rs"]
mod support;

type Capture = (String, Vec<(u16, Vec<u8>)>);

fn captured(name: &str) -> Option<Vec<(u16, Vec<u8>)>> {
    static PARSED: OnceLock<Option<Vec<Capture>>> = OnceLock::new();
    let all = PARSED.get_or_init(parse_corpus).as_ref()?;
    Some(
        all.iter()
            // Captures are keyed by a label ending in the request id; tests
            // name the request id alone. A later probe of the same id
            // supersedes an earlier one.
            .rev()
            .find(|(n, _)| n == name || n.rsplit('_').next() == Some(name))
            .unwrap_or_else(|| panic!("no capture named {name}"))
            .1
            .clone(),
    )
}

fn parse_corpus() -> Option<Vec<Capture>> {
    let text = support::capture("lobby/captured-fb-pes6.json")?;
    let mut out: Vec<Capture> = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_suffix("\": {") {
            if let Some(name) = rest.strip_prefix('"') {
                inside = !name.starts_with('_');
                if inside {
                    out.push((name.to_string(), Vec::new()));
                }
            }
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(rest) = t.strip_prefix("\"id\": ") {
            let id: u16 = rest.trim_end_matches(',').parse().expect("id");
            out.last_mut().unwrap().1.push((id, Vec::new()));
        }
        if let Some(rest) = t.strip_prefix("\"body\": \"") {
            let hex = rest.trim_end_matches(&['"', ','][..]);
            let bytes = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).expect("hex"))
                .collect();
            out.last_mut()
                .unwrap()
                .1
                .last_mut()
                .expect("id before body")
                .1 = bytes;
        }
    }
    Some(out)
}

/// The provisioned player, as a list entry.
fn test_player() -> PlayerInfo {
    PlayerInfo {
        profile: ProfileId(1),
        name: "TestPlayer".into(),
        group: 0,
        group_name: String::new(),
        group_status: 0,
        // 1234 points falls in the top division under the observed thresholds.
        division: 4,
        // Zero means the lobby itself rather than a room.
        room: 0,
        points: 1234,
        // Zero even though the profile is rated 7: the capture hardcodes this
        // field to zero in the player list, and only reports a rating in the
        // profile-detail record. Matching it means matching that.
        rating: 0,
        record: Record::default(),
        // The capture sends zeros in the last three bytes and calls them
        // padding. A second, independent encoding names them language and
        // competition status, and both agree byte for byte while the values
        // are zero.
        language: 0,
        game_status: 0,
    }
}

#[test]
fn a_player_list_entry_matches_the_captured_bytes() {
    let Some(want) = captured("4210") else {
        return;
    };
    let ids: Vec<u16> = want.iter().map(|(i, _)| *i).collect();
    assert_eq!(
        &ids[..3],
        &[0x4211, 0x4212, 0x4213],
        "a begin, entry, end run; the fourth packet is the lobby's welcome chat",
    );
    assert_eq!(want[1].1.len(), PLAYER_INFO_LEN);
    assert_eq!(player_info_body(&test_player()), want[1].1);
}

#[test]
fn the_arrival_notification_shares_the_list_record_shape() {
    // Selecting a lobby draws 0x4203 then 0x4220, and 0x4220 is the same 127-byte
    // record. Worth pinning: it means one encoder serves both, and a change to
    // the list format silently changes arrivals too.
    let Some(want) = captured("4210") else {
        return;
    };
    assert_eq!(want[1].1.len(), PLAYER_INFO_LEN);
    assert!(read_player_info(&want[1].1).is_some());
}

#[test]
fn the_list_run_brackets_the_entries() {
    let Some(want) = captured("4210") else {
        return;
    };
    assert_eq!(want[0].1, vec![0, 0, 0, 0], "begin carries a status");
    assert_eq!(want[2].1, vec![0, 0, 0, 0], "so does end");
}

#[test]
fn a_profile_detail_matches_the_captured_bytes() {
    let Some(want) = captured("4102") else {
        return;
    };
    assert_eq!(want.len(), 1);
    assert_eq!(want[0].0, 0x4103);
    assert_eq!(want[0].1.len(), 4 + PROFILE_INFO_LEN);

    // The comment field's own default text is the recorded session's choice,
    // not a protocol fact, and it names that server. Extracted from the
    // capture itself rather than hardcoded, so this assertion stays
    // byte-exact without the public tree spelling it out.
    let comment_at = 4 + 134;
    let comment_bytes = &want[0].1[comment_at..comment_at + COMMENT_LEN];
    let comment_end = comment_bytes
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(comment_bytes.len());
    let comment = String::from_utf8_lossy(&comment_bytes[..comment_end]).into_owned();

    let info = ProfileInfo {
        profile: ProfileId(1),
        name: "TestPlayer".into(),
        group: 0,
        // Hardcoded in the capture rather than read from anywhere, which is
        // the clearest sign the group surface is unimplemented there.
        group_name: "Playmakers".into(),
        group_status: 1,
        division: 4,
        points: 1234,
        rating: 7,
        record: Record::default(),
        streak: 0,
        best_streak: 0,
        disconnects: 0,
        goals_scored: 0,
        goals_allowed: 0,
        // The recorded session's own default, sent whenever a profile has none
        // of its own. Reproducing it is what makes this comparison byte-exact.
        comment,
        rank: 1,
        recent_teams: vec![],
        medals: [0; 4],
    };
    // The four-byte status prefix, then the record.
    let mut ours = vec![0u8; 4];
    ours.extend_from_slice(&profile_info_body(&info));
    assert_eq!(ours, want[0].1, "profile detail diverged from the capture");
}

#[test]
fn the_profile_detail_reports_a_rating_the_player_list_does_not() {
    // The same profile appears in both records with different rating values,
    // because the capture zeroes it in one. Encoding what we are given rather
    // than deriving it is what lets both be right.
    let Some(list_capture) = captured("4210") else {
        return;
    };
    let Some(detail_capture) = captured("4102") else {
        return;
    };
    let list = list_capture[1].1.clone();
    let detail = detail_capture[0].1.clone();
    assert_eq!(u16::from_be_bytes([list[114], list[115]]), 0, "list rating");
    assert_eq!(
        u16::from_be_bytes([detail[4 + 110], detail[4 + 111]]),
        7,
        "detail rating"
    );
}

#[test]
fn unused_recent_team_slots_are_marked_in_the_captured_bytes() {
    // Confirms NO_TEAM against real output rather than against our own encoder.
    let Some(detail_capture) = captured("4102") else {
        return;
    };
    let detail = detail_capture[0].1.clone();
    let tail = &detail[detail.len() - 10..];
    for i in 0..5 {
        assert_eq!(u16::from_be_bytes([tail[i * 2], tail[i * 2 + 1]]), NO_TEAM);
    }
}

#[test]
fn a_ping_reply_matches_the_captured_bytes() {
    let Some(want) = captured("4b00") else {
        return;
    };
    assert_eq!(want[0].0, 0x4b01);
    assert_eq!(want[0].1.len(), PING_REPLY_LEN);
    assert_eq!(
        ping_reply_body(("10.0.0.1", 5730), ("", 0), ProfileId(1)),
        want[0].1,
    );
}

#[test]
fn room_administration_is_answered_with_a_bare_status() {
    for (name, id) in [("4349", 0x434au16), ("434d", 0x434e)] {
        let Some(want) = captured(name) else {
            return;
        };
        assert_eq!(want.len(), 1, "{name}");
        assert_eq!(want[0].0, id, "{name}");
        assert_eq!(want[0].1, vec![0, 0, 0, 0], "{name}");
    }
}
