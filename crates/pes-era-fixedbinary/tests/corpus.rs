//! Byte-exact comparison against the recorded session.
//!
//! These vectors were captured from the recorded session answering a real
//! request, with a user and profile provisioned in its database. Matching
//! them byte for byte is the only meaningful correctness bar for a title
//! profile: the client fails silently on a wrong byte, so a test that merely
//! round-trips our own encoder would prove nothing about whether a real
//! client would accept the output. The captures themselves are not kept in
//! this repository; see `tests/support/mod.rs`.

use pes_era_fixedbinary::{profile_list_body, PROFILE_RECORD_LEN, PROFILE_SLOTS};
use pes_world::ids::{ProfileId, UserId};
use pes_world::model::{Name, Profile};

#[path = "support/mod.rs"]
mod support;

/// Body of the `0x3012` response the recorded session carried for an account holding
/// one profile: id 1, name "TestPlayer", 1234 points, rating 7, no games
/// played.
const PROFILE_LIST_CAPTURE: &str = concat!(
    "00000000000000000154657374506c61796572000000000000000000000000000000",
    "00000000000000000000000000000000000000000000000000000004000004d20007",
    "00000100000000000000000000000000000000000000000000000000000000000000",
    "00000000000000000000000000000000000000000000000000000000000000000000",
    "02000000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000000",
);

fn hex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).expect("valid hex"))
        .collect()
}

fn test_player() -> Profile {
    Profile {
        id: ProfileId(1),
        user: UserId(1),
        slot: 0,
        name: Name::new("TestPlayer"),
        points: 1234,
        rating: 7,
        disconnects: 0,
        play_seconds: 0,
        games: 0,
        comment: String::new(),
        favourite_player: 0,
        favourite_team: 0,
        card: Vec::new(),
        rank: 0,
        recent_teams: Vec::new(),
        settings: [None, None],
        stats: Default::default(),
        group: None,
        medals: Default::default(),
        competitions: Default::default(),
    }
}

#[test]
fn profile_list_matches_the_captured_bytes() {
    let expected = hex(PROFILE_LIST_CAPTURE);
    assert_eq!(expected.len(), 202, "captured body should be 202 bytes");

    let ours = profile_list_body(&[test_player()]);

    assert_eq!(
        ours.len(),
        expected.len(),
        "length differs from the captured bytes"
    );
    if ours != expected {
        // Report the first divergence rather than dumping 202 bytes twice.
        let at = ours
            .iter()
            .zip(&expected)
            .position(|(a, b)| a != b)
            .unwrap_or(0);
        panic!(
            "diverges at byte {at}: ours={:02x} captured={:02x}\n ours: {}\n cap:  {}",
            ours[at],
            expected[at],
            hex_of(&ours[at.saturating_sub(4)..(at + 8).min(ours.len())]),
            hex_of(&expected[at.saturating_sub(4)..(at + 8).min(expected.len())]),
        );
    }
}

fn hex_of(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[test]
fn the_response_is_a_fixed_size_regardless_of_profile_count() {
    // The client relies on the fixed length, so unused slots are zeroed rather
    // than omitted.
    let expected = 4 + PROFILE_SLOTS * PROFILE_RECORD_LEN;
    assert_eq!(profile_list_body(&[]).len(), expected);
    assert_eq!(profile_list_body(&[test_player()]).len(), expected);
}

#[test]
fn an_empty_account_yields_all_zero_slots_after_the_index() {
    let body = profile_list_body(&[]);
    for slot in 0..PROFILE_SLOTS {
        let start = 4 + slot * PROFILE_RECORD_LEN;
        assert_eq!(
            body[start], slot as u8,
            "slot index should still be written"
        );
        assert!(
            body[start + 1..start + PROFILE_RECORD_LEN]
                .iter()
                .all(|b| *b == 0),
            "slot {slot} should be zeroed"
        );
    }
}

#[test]
fn an_overlong_name_is_truncated_rather_than_overflowing_the_record() {
    let mut p = test_player();
    // Name is capped at 16 by the domain type, but the record field is 48, so the
    // record must stay exactly sized whatever arrives.
    p.name = Name::new("A".repeat(200));
    let body = profile_list_body(&[p]);
    assert_eq!(body.len(), 4 + PROFILE_SLOTS * PROFILE_RECORD_LEN);
}

#[test]
fn division_is_encoded_from_points() {
    // The recorded session computed division 4 for 1234 points; that byte sits at a
    // fixed offset in the record.
    let body = profile_list_body(&[test_player()]);
    let division_offset = 4 + 1 + 4 + 48 + 4;
    assert_eq!(body[division_offset], 4);
}

// --- Lobby list -----------------------------------------------------------

use pes_era_fixedbinary::{lobby_list_body, profile_selected_body, LOBBY_RECORD_LEN};
use pes_world::ids::LobbyId;
use pes_world::model::LobbySummary;

/// Read the last captured response body matching a label.
///
/// A label can repeat: pushes arrive as several snapshots, and only the final one
/// reflects everything that happened.
fn captured_last(file: &str, label: &str, response_id: &str) -> Option<Vec<u8>> {
    let text = support::capture(file)?;
    let mut found = None;
    for line in text.lines() {
        let v: serde_json::Value = serde_json::from_str(line).expect("valid corpus line");
        if v["label"] == label {
            for r in v["responses"].as_array().expect("responses array") {
                if r["id"] == response_id {
                    found = Some(hex(r["body"].as_str().expect("hex body")));
                }
            }
        }
    }
    Some(found.unwrap_or_else(|| panic!("no {response_id} captured for {label:?} in {file}")))
}

/// Read a captured response body out of a corpus file.
fn captured(file: &str, label: &str, response_id: &str) -> Option<Vec<u8>> {
    let text = support::capture(file)?;
    for line in text.lines() {
        let v: serde_json::Value = serde_json::from_str(line).expect("valid corpus line");
        if v["label"] == label {
            for r in v["responses"].as_array().expect("responses array") {
                if r["id"] == response_id {
                    return Some(hex(r["body"].as_str().expect("body is a hex string")));
                }
            }
        }
    }
    panic!("no {response_id} captured for {label:?} in {file}");
}

/// The nine lobbies the recorded session was configured with, in order.
fn captured_lobby_config() -> Vec<LobbySummary> {
    const DEFAULT: u8 = 0x5f;
    [
        ("Russia", DEFAULT),
        ("England", DEFAULT),
        ("Italy", DEFAULT),
        ("Spain", DEFAULT),
        ("Germany", DEFAULT),
        ("EuroLeague", DEFAULT),
        // Restricted by game type.
        ("Playground", 0x01),
        // Records no statistics.
        ("Training", 0x20),
        ("Guest Lobby", DEFAULT),
    ]
    .iter()
    .enumerate()
    .map(|(i, (name, type_code))| LobbySummary {
        id: LobbyId(i as u16),
        name: (*name).into(),
        occupants: 0,
        capacity: 100,
        type_code: *type_code,
    })
    .collect()
}

#[test]
fn lobby_list_matches_the_captured_bytes() {
    let Some(expected) = captured("captured-fb-lobby.jsonl", "get lobbies", "0x4201") else {
        return;
    };
    let ours = lobby_list_body(&captured_lobby_config());

    assert_eq!(
        ours.len(),
        expected.len(),
        "length differs from the captured bytes"
    );
    if ours != expected {
        let at = ours
            .iter()
            .zip(&expected)
            .position(|(a, b)| a != b)
            .unwrap_or(0);
        panic!(
            "diverges at byte {at}: ours={:02x} captured={:02x}",
            ours[at], expected[at]
        );
    }
}

#[test]
fn a_lobby_record_is_type_then_name_then_occupancy() {
    let mut lobbies = captured_lobby_config();
    lobbies.truncate(1);
    lobbies[0].occupants = 0x0102;

    let body = lobby_list_body(&lobbies);
    assert_eq!(&body[0..2], &[0, 1], "count prefix");
    assert_eq!(body[2], 0x5f, "type code");
    assert_eq!(
        &body[3..9],
        b"Russia",
        "name starts immediately after the type"
    );
    let occ = LOBBY_RECORD_LEN + 2 - 2;
    assert_eq!(
        &body[occ..occ + 2],
        &[0x01, 0x02],
        "occupancy at the record tail"
    );
}

#[test]
fn an_empty_lobby_list_is_just_a_zero_count() {
    assert_eq!(lobby_list_body(&[]), vec![0, 0]);
}

// --- Profile selected -----------------------------------------------------

#[test]
fn profile_selected_matches_the_captured_bytes() {
    let Some(expected) = captured("captured-fb-lobby.jsonl", "select profile", "0x3042") else {
        return;
    };
    let ours = profile_selected_body("TestPlayer");

    assert_eq!(
        ours.len(),
        expected.len(),
        "length differs from the captured bytes"
    );
    assert_eq!(ours, expected);
}

#[test]
fn profile_selected_is_a_fixed_length() {
    // The client relies on the length, so a short name must not shorten it.
    assert_eq!(profile_selected_body("").len(), 0x18e);
    assert_eq!(profile_selected_body("A").len(), 0x18e);
    assert_eq!(profile_selected_body(&"A".repeat(500)).len(), 0x18e);
}

// --- Peer address exchange ------------------------------------------------
//
// The reason the server exists. These vectors come from two synthetic clients
// joining the same room on the recorded session, with distinct addresses chosen
// so every field can be checked rather than merely round-tripped.

use pes_era_fixedbinary::{peer_notify_body, peer_record_body, NOT_PARTICIPATING};
use pes_world::model::{PeerAddresses, PeerRecord, SocketAddrPair};

fn peer(profile: i32, ip1: &str, p1: u16, ip2: &str, p2: u16) -> PeerRecord {
    PeerRecord {
        profile: ProfileId(profile),
        addresses: PeerAddresses {
            primary: SocketAddrPair {
                addr: ip1.into(),
                port: p1,
            },
            secondary: SocketAddrPair {
                addr: ip2.into(),
                port: p2,
            },
            ntl: None,
        },
        // The capture was taken before either player had joined the
        // participating list, so both carry the absent value.
        participant_slot: None,
    }
}

#[test]
fn peer_record_matches_the_captured_bytes() {
    // What the joining client received: the host's addresses.
    let Some(expected) = captured("captured-fb-room.jsonl", "B: join room", "0x4347") else {
        return;
    };
    let ours = peer_record_body(&peer(1, "203.0.113.10", 5730, "192.168.1.10", 5731));

    assert_eq!(ours.len(), 75, "record should be 75 bytes");
    assert_eq!(ours.len(), expected.len());
    assert_eq!(ours, expected);
}

#[test]
fn arrival_notification_matches_the_captured_bytes() {
    // What the host received: the joiner's addresses. Same fields, four more
    // bytes of leading padding.
    let Some(expected) = captured("captured-fb-room.jsonl", "A: push after B joins", "0x4330")
    else {
        return;
    };
    let ours = peer_notify_body(&peer(4, "203.0.113.20", 5740, "192.168.1.20", 5741));

    assert_eq!(ours.len(), 79, "notification should be 79 bytes");
    assert_eq!(ours.len(), expected.len());
    assert_eq!(ours, expected);
}

#[test]
fn the_two_forms_differ_only_in_leading_padding() {
    let p = peer(1, "203.0.113.10", 5730, "192.168.1.10", 5731);
    let record = peer_record_body(&p);
    let notify = peer_notify_body(&p);
    assert_eq!(notify.len() - record.len(), 4);
    assert_eq!(
        &record[32..],
        &notify[36..],
        "fields after the padding are identical"
    );
}

#[test]
fn addresses_are_zero_padded_ascii_not_packed_octets() {
    // A natural assumption would be four packed bytes. The wire carries text.
    let ours = peer_record_body(&peer(1, "203.0.113.10", 5730, "192.168.1.10", 5731));
    assert_eq!(&ours[32..44], b"203.0.113.10");
    assert_eq!(
        &ours[44..48],
        &[0, 0, 0, 0],
        "remainder of the field is zeroed"
    );
}

#[test]
fn participation_is_a_slot_index_not_a_flag() {
    // Confirmed against the recorded session: toggling participation moves the
    // value from 0xff to the participant's index, so the first participant is 0.
    let absent = peer_record_body(&peer(1, "1.2.3.4", 1, "5.6.7.8", 2));
    assert_eq!(*absent.last().expect("non-empty"), NOT_PARTICIPATING);

    let mut p = peer(1, "1.2.3.4", 1, "5.6.7.8", 2);
    p.participant_slot = Some(0);
    assert_eq!(*peer_record_body(&p).last().unwrap(), 0);
    p.participant_slot = Some(1);
    assert_eq!(*peer_record_body(&p).last().unwrap(), 1);
}

#[test]
fn an_overlong_address_cannot_overflow_the_record() {
    let mut p = peer(1, "1.2.3.4", 1, "5.6.7.8", 2);
    p.addresses.primary.addr = "9".repeat(200);
    assert_eq!(peer_record_body(&p).len(), 75);
}

// --- Chat and inbound parsing ---------------------------------------------

use pes_era_fixedbinary::{
    chat_body, parse_chat_request, parse_create_room, parse_lobby_select, ChatScope,
    CHAT_HEADER_LEN,
};

#[test]
fn chat_matches_a_recorded_session_message_byte_for_byte() {
    // A system announcement the recorded session carries on lobby entry: profile 0,
    // sender "SYSTEM", lobby scope.
    let Some(expected) = captured("captured-fb-room.jsonl", "B: get room list", "0x4402") else {
        return;
    };
    let text = "Date: Mon Aug 31 22:17:09 2026 UTC";
    let ours = chat_body(ChatScope::Lobby, [0, 0, 0, 0], 0, "SYSTEM", text);

    assert_eq!(
        ours.len(),
        expected.len(),
        "length differs from the captured bytes"
    );
    assert_eq!(ours, expected);
}

#[test]
fn the_chat_header_is_a_fixed_width() {
    let body = chat_body(ChatScope::Lobby, [1, 2, 3, 4], 7, "abcd", "hi");
    assert_eq!(&body[2..6], &[1, 2, 3, 4], "opaque bytes echoed verbatim");
    assert_eq!(&body[6..10], &7i32.to_be_bytes());
    assert_eq!(&body[CHAT_HEADER_LEN..], b"hi\0\0");
}

#[test]
fn an_unrecognised_chat_scope_is_echoed_rather_than_reinterpreted() {
    let scope = ChatScope::from_code(0x4242);
    assert_eq!(scope, ChatScope::Other(0x4242));
    assert_eq!(chat_body(scope, [0; 4], 1, "n", "t")[0..2], [0x42, 0x42]);
}

#[test]
fn overlong_chat_is_truncated_on_a_character_boundary() {
    // Multi-byte characters must not be split, or the result is invalid UTF-8.
    let text = "\u{1F600}".repeat(60); // 240 bytes of 4-byte characters
    let body = chat_body(ChatScope::Lobby, [0; 4], 1, "n", &text);
    let payload = &body[CHAT_HEADER_LEN..body.len() - 2];
    assert!(payload.len() <= 126);
    assert!(
        std::str::from_utf8(payload).is_ok(),
        "truncation split a character"
    );
}

#[test]
fn chat_requests_round_trip_through_the_parser() {
    let mut req = Vec::new();
    req.extend_from_slice(&0x0108u16.to_be_bytes()); // room scope
    req.extend_from_slice(&[9, 8, 7, 6]);
    req.extend_from_slice(&42i32.to_be_bytes());
    req.extend_from_slice(b"well played\0trailing garbage");

    let (scope, opaque, target, text) = parse_chat_request(&req).expect("parses");
    assert_eq!(scope, ChatScope::Room);
    assert_eq!(opaque, [9, 8, 7, 6]);
    assert_eq!(target, 42);
    assert_eq!(text, "well played", "text stops at the terminator");
}

#[test]
fn a_truncated_chat_request_is_rejected_rather_than_panicking() {
    assert!(parse_chat_request(&[0, 1]).is_none());
    assert!(parse_chat_request(&[]).is_none());
}

#[test]
fn lobby_selection_yields_the_reported_addresses() {
    // Built exactly as the harness sends it, so this pins the offsets that made an
    // earlier short probe draw no response at all.
    let mut req = vec![3u8];
    let pad = |s: &str, n: usize, out: &mut Vec<u8>| {
        let b = s.as_bytes();
        out.extend_from_slice(b);
        out.extend(std::iter::repeat_n(0, n - b.len()));
    };
    pad("203.0.113.10", 16, &mut req);
    req.extend_from_slice(&5730u16.to_be_bytes());
    pad("192.168.1.10", 16, &mut req);
    req.extend_from_slice(&5731u16.to_be_bytes());
    req.extend_from_slice(&0u16.to_be_bytes());

    let (lobby, addrs) = parse_lobby_select(&req).expect("parses");
    assert_eq!(lobby, 3);
    assert_eq!(addrs.primary.addr, "203.0.113.10");
    assert_eq!(addrs.primary.port, 5730);
    assert_eq!(addrs.secondary.addr, "192.168.1.10");
    assert_eq!(addrs.secondary.port, 5731);
}

#[test]
fn a_lobby_selection_too_short_to_carry_addresses_is_rejected() {
    // The failure that produced no response from the recorded session.
    assert!(parse_lobby_select(&[0, 0]).is_none());
}

#[test]
fn room_creation_parses_name_and_optional_password() {
    let mut req = vec![0u8; 80];
    req[..8].copy_from_slice(b"TestRoom");
    req[64] = 0;
    let (name, password) = parse_create_room(&req).expect("parses");
    assert_eq!(name, "TestRoom");
    assert_eq!(password, None);

    req[64] = 1;
    req[65..70].copy_from_slice(b"hunt2");
    let (_, password) = parse_create_room(&req).expect("parses");
    assert_eq!(password.as_deref(), Some("hunt2"));
}

// --- Room state -----------------------------------------------------------

use pes_era_fixedbinary::{
    read_room_state, room_state_body, PeriodScores, RoomSlot, ROOM_SLOTS, ROOM_STATE_LEN, UNSET,
};

/// The last room-state packet from a real match: teams 11 and 22, one goal each
/// in the first half, clock 45.
fn captured_room_state() -> Option<Vec<u8>> {
    captured_last("captured-fb-match.jsonl", "B: push during match", "0x4306")
}

#[test]
fn a_captured_room_state_re_encodes_byte_for_byte() {
    // The strongest check available: decode a packet the recorded session
    // produced, re-encode it, and require the bytes back exactly. Any field
    // misread or any byte left unmodelled shows up here.
    let Some(wire) = captured_room_state() else {
        return;
    };
    assert_eq!(wire.len(), ROOM_STATE_LEN);

    let state = read_room_state(&wire).expect("decodes");
    let re = room_state_body(&state);

    assert_eq!(re.len(), wire.len());
    if re != wire {
        let at = re.iter().zip(&wire).position(|(a, b)| a != b).unwrap_or(0);
        panic!(
            "diverges at byte {at}: ours={:02x} captured={:02x}",
            re[at], wire[at]
        );
    }
}

#[test]
fn a_captured_room_state_decodes_to_the_match_that_was_played() {
    let Some(wire) = captured_room_state() else {
        return;
    };
    let state = read_room_state(&wire).expect("decodes");

    assert_eq!(state.name, "TestRoom");
    assert_eq!(state.clock, 45);
    assert_eq!(state.match_state, 1, "first half");
    assert_eq!(state.home_team, Some(11));
    assert_eq!(state.away_team, Some(22));
    assert_eq!(state.score(), (1, 1), "one goal each");
}

#[test]
fn goals_are_recorded_per_period_not_as_a_total() {
    // Easy to misread from a single capture: during a first half only the first
    // bucket ever moves, so a one-byte total looks plausible until extra time.
    let Some(wire) = captured_room_state() else {
        return;
    };
    let state = read_room_state(&wire).expect("decodes");
    assert_eq!(state.home_goals.0[0], 1, "first half");
    assert_eq!(
        state.home_goals.0[1..],
        [0, 0, 0, 0],
        "later periods untouched"
    );

    let full = PeriodScores([1, 2, 0, 1, 3]);
    assert_eq!(
        full.total(),
        7,
        "the scoreboard total is the sum of periods"
    );
}

#[test]
fn both_occupants_appear_with_their_roles() {
    let Some(wire) = captured_room_state() else {
        return;
    };
    let state = read_room_state(&wire).expect("decodes");
    let occupants: Vec<&RoomSlot> = state.occupants().collect();

    assert_eq!(occupants.len(), 2);
    assert_eq!(occupants[0].profile, 1);
    assert!(occupants[0].is_owner, "the host created the room");
    assert_eq!(occupants[0].side, 0, "home");
    assert_eq!(occupants[1].profile, 4);
    assert!(!occupants[1].is_owner);
    assert_eq!(occupants[1].side, 1, "away");
}

#[test]
fn an_empty_slot_is_not_all_zeroes() {
    // Side and participation are explicitly unset rather than zero, and zero is a
    // meaningful value for both, so a naive zero-filled slot would read as a home
    // player who intends to play.
    let state = pes_era_fixedbinary::RoomState::default();
    let body = room_state_body(&state);

    for i in 0..ROOM_SLOTS {
        let o = 71 + i * 10;
        assert_eq!(body[o + 6], UNSET, "slot {i} side should be unset");
        assert_eq!(body[o + 9], UNSET, "slot {i} participation should be unset");
    }
}

#[test]
fn an_unchosen_team_survives_a_round_trip_as_absent() {
    // Team 0 is valid, so absence needs its own encoding.
    let state = pes_era_fixedbinary::RoomState {
        home_team: None,
        away_team: Some(0),
        ..Default::default()
    };

    let decoded = read_room_state(&room_state_body(&state)).expect("decodes");
    assert_eq!(decoded.home_team, None);
    assert_eq!(decoded.away_team, Some(0));
}

#[test]
fn a_full_room_round_trips() {
    let mut state = pes_era_fixedbinary::RoomState {
        room_id: 9,
        phase: 7,
        match_state: 3,
        name: "Four Player Room".into(),
        clock: 88,
        home_team: Some(300),
        away_team: Some(7),
        home_goals: PeriodScores([2, 1, 0, 0, 4]),
        away_goals: PeriodScores([1, 1, 0, 0, 3]),
        locked: true,
        ..Default::default()
    };
    for (i, slot) in state.slots.iter_mut().enumerate() {
        *slot = RoomSlot {
            profile: 100 + i as i32,
            is_owner: i == 0,
            is_match_starter: i == 0,
            side: (i % 2) as u8,
            spectator: i == 3,
            position: i as u8,
            participate: 0xff,
        };
    }

    let body = room_state_body(&state);
    assert_eq!(
        body.len(),
        ROOM_STATE_LEN,
        "length is fixed regardless of content"
    );
    assert_eq!(read_room_state(&body).expect("decodes"), state);
    assert_eq!(state.score(), (7, 5));
}

#[test]
fn an_overlong_room_name_cannot_overflow_the_packet() {
    let state = pes_era_fixedbinary::RoomState {
        name: "x".repeat(500),
        ..Default::default()
    };
    assert_eq!(room_state_body(&state).len(), ROOM_STATE_LEN);
}

#[test]
fn a_short_body_is_rejected() {
    assert!(read_room_state(&[0u8; 10]).is_none());
}

// --- Status replies, ready notices and the room list ----------------------

use pes_era_fixedbinary::{
    read_ready_notice, read_status, ready_notice_body, status_body, write_room_list, RoomState,
    STATUS_OK,
};

#[test]
fn every_captured_acknowledgement_is_a_success_status() {
    // The recorded session answers these commands with a bare status code, and
    // every one captured during a successful session is zero.
    for (label, id) in [
        ("A: ready", "0x4370"),
        ("A: select team", "0x4374"),
        ("A: goal home", "0x4376"),
        ("A: state first half", "0x4378"),
        ("A: clock", "0x4386"),
        ("A: start match", "0x4361"),
    ] {
        let Some(body) = captured("captured-fb-match.jsonl", label, id) else {
            return;
        };
        assert_eq!(read_status(&body), Some(STATUS_OK), "{label} {id}");
        assert_eq!(body, status_body(STATUS_OK), "{label} {id} bytes");
    }
}

#[test]
fn an_error_status_is_a_large_negative_value() {
    // Errors are not small codes: the recorded session carries values like
    // 0xfffffff0, which is why the field is read as signed.
    let wrong_password = status_body(0xfffffddau32 as i32);
    assert_eq!(wrong_password, [0xff, 0xff, 0xfd, 0xda]);
    assert!(read_status(&wrong_password).unwrap() < 0);
}

#[test]
fn a_status_body_of_the_wrong_length_is_rejected() {
    assert!(read_status(&[0, 0]).is_none());
    assert!(read_status(&[0; 8]).is_none());
}

#[test]
fn a_ready_notice_names_the_player_and_their_state() {
    // Captured when the second player readied: profile 4, ready.
    let Some(body) = captured_last("captured-fb-match.jsonl", "B: ready", "0x4371") else {
        return;
    };
    let (profile, code) = read_ready_notice(&body).expect("parses");
    assert_eq!(code, 1, "the request byte, unchanged");
    assert!(matches!(profile, 1 | 4), "unexpected profile {profile}");
    assert_eq!(ready_notice_body(profile, code), body, "re-encodes exactly");
}

#[test]
fn a_ready_notice_round_trips_every_request_byte() {
    for code in [0, 1, 3, 4] {
        let body = ready_notice_body(77, code);
        assert_eq!(read_ready_notice(&body), Some((77, code)));
    }
}

#[test]
fn the_room_list_wraps_entries_in_markers() {
    // A single packet cannot hold an arbitrary number of rooms, so the list is a
    // start marker, one entry each, then an end marker.
    let rooms: Vec<RoomState> = (1..=3)
        .map(|i| RoomState {
            room_id: i,
            name: format!("Room {i}"),
            ..Default::default()
        })
        .collect();

    let mut out = pes_runtime::PacketBuf::new();
    write_room_list(&mut out, &rooms);

    let ids: Vec<u16> = out.iter().map(|(id, _)| id).collect();
    assert_eq!(ids, vec![0x4301, 0x4302, 0x4302, 0x4302, 0x4303]);

    let entry = out.get(1).expect("first entry").1;
    assert_eq!(
        entry.len(),
        ROOM_STATE_LEN,
        "entries share the room-state layout"
    );
    assert_eq!(read_room_state(entry).unwrap().name, "Room 1");
}

#[test]
fn an_empty_room_list_is_just_the_two_markers() {
    let mut out = pes_runtime::PacketBuf::new();
    write_room_list(&mut out, &[]);
    assert_eq!(
        out.iter().map(|(id, _)| id).collect::<Vec<_>>(),
        vec![0x4301, 0x4303]
    );
}

#[test]
fn a_captured_room_list_entry_shares_the_room_state_layout() {
    // 0x4302 and 0x4306 carry the same structure, so a client parses both the
    // same way and this implementation reuses one encoder for both.
    let Some(entry) = captured("captured-fb-match.jsonl", "B: get room list", "0x4302") else {
        return;
    };
    assert_eq!(entry.len(), ROOM_STATE_LEN);

    let state = read_room_state(&entry).expect("decodes as room state");
    assert_eq!(state.name, "TestRoom");
    assert_eq!(room_state_body(&state), entry, "re-encodes byte for byte");
}

/// Picking a team, in both dialects.
///
/// The two disagree on more than the packet id. PES6 answers `0x4374` with four
/// zeros and then pushes fresh room state to everyone; PES5 answers `0x4367`
/// with a **one** and tells nobody else. Neither is derivable from the other, or
/// from the shapes around them: every other acknowledgement in the 2005 service
/// is four zeros.
///
/// This server sent nothing at all for either until a PES5 capture was taken.
/// The PES6 bytes had been sitting in `corpus/captured-fb-match.jsonl` since that
/// corpus was recorded, with no test reading them, which is why the hole
/// survived: the World broadcast a message no profile rendered, and a broadcast
/// nobody renders is silence.
mod team_selection {
    use super::*;
    use pes_era_fixedbinary::{profile_pes5::Pes5Profile, Pes6Profile};
    use pes_runtime::{PacketBuf, TitleProfile};
    use pes_world::command::Message;
    use pes_world::ids::ProfileId;

    fn rendered<P: TitleProfile>(profile: &P) -> Vec<(u16, Vec<u8>)> {
        let mut out = PacketBuf::new();
        profile.render(
            &Message::TeamSelected {
                profile: ProfileId(1),
                team: 11,
            },
            &mut out,
        );
        out.iter().map(|(id, b)| (id, b.to_vec())).collect()
    }

    #[test]
    fn pes6_answers_on_0x4374_with_the_captured_body() {
        let Some(expected) = captured("captured-fb-match.jsonl", "A: select team", "0x4374") else {
            return;
        };
        assert_eq!(rendered(&Pes6Profile::new()), vec![(0x4374, expected)]);
    }

    #[test]
    fn pes5_answers_on_0x4367_with_the_captured_body() {
        let Some(expected) = captured("five/session-match.jsonl", "A: select team", "0x4367")
        else {
            return;
        };
        assert_eq!(
            expected,
            vec![0, 0, 0, 1],
            "a one, not the usual four zeros"
        );
        assert_eq!(rendered(&Pes5Profile::new()), vec![(0x4367, expected)]);
    }

    /// The two bodies differ, which is the part a shared encoder would get
    /// wrong. Asserted directly so the difference cannot be quietly collapsed.
    #[test]
    fn the_two_dialects_disagree_on_the_body_as_well_as_the_id() {
        let Some(six) = captured("captured-fb-match.jsonl", "A: select team", "0x4374") else {
            return;
        };
        let Some(five) = captured("five/session-match.jsonl", "A: select team", "0x4367") else {
            return;
        };
        assert_ne!(six, five);
    }
}

/// A goal, in the 2006 dialect.
///
/// The reply id was in the refusal table, so a *rejected* goal was answered and
/// an accepted one was not. The bytes had been in this corpus since it was
/// recorded. Found by the render-coverage guard in `tests/silence.rs`, which
/// exists because the same shape of hole cost a packet capture to find in
/// `TeamSelected`.
#[test]
fn a_goal_is_acknowledged_with_the_captured_body() {
    use pes_era_fixedbinary::Pes6Profile;
    use pes_runtime::{PacketBuf, TitleProfile};
    use pes_world::command::Message;

    let Some(expected) = captured("captured-fb-match.jsonl", "A: goal home", "0x4376") else {
        return;
    };
    let mut out = PacketBuf::new();
    Pes6Profile::new().render(&Message::GoalRecorded, &mut out);
    let got: Vec<(u16, Vec<u8>)> = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
    assert_eq!(got, vec![(0x4376, expected)]);
}

/// PES5's lobby and room replies, against the recorded session of
/// its PES5 configuration answered.
///
/// The PES5 table used to render none of these: a lobby list, a
/// profile-selected reply, a player record and a room-creation answer all
/// reached the World and produced nothing on the wire.
mod pes5_session {
    use super::*;
    use pes_era_fixedbinary::pes5;
    use pes_era_fixedbinary::profile_pes5::Pes5Profile;
    use pes_runtime::{PacketBuf, TitleProfile};
    use pes_world::command::Message;
    use pes_world::ids::RoomId;

    fn rendered(message: &Message) -> Vec<(u16, Vec<u8>)> {
        let mut out = PacketBuf::new();
        Pes5Profile::new().render(message, &mut out);
        out.iter().map(|(id, b)| (id, b.to_vec())).collect()
    }

    #[test]
    fn the_profile_selected_reply_is_the_captured_one() {
        let Some(expected) = captured("five/session-lobby.jsonl", "A: select profile", "0x3042")
        else {
            return;
        };
        let msg = Message::ProfileSelected {
            profile: ProfileId(1),
            name: Name::new("TestPlayer"),
            detail: None,
        };
        assert_eq!(rendered(&msg), vec![(0x3042, expected)]);
    }

    #[test]
    fn the_lobby_list_is_the_captured_one() {
        // The same nine lobbies the PES6 capture was taken with; the PES5
        // configuration of the recorded session lists them identically.
        let Some(expected) = captured("five/session-lobby.jsonl", "A: get lobbies", "0x4201")
        else {
            return;
        };
        let got = rendered(&Message::LobbyList(captured_lobby_config()));
        assert_eq!(got, vec![(0x4201, expected)]);
    }

    #[test]
    fn a_lobby_arrival_is_the_captured_player_record() {
        let Some(expected) = captured("five/session-lobby.jsonl", "A: select lobby", "0x4220")
        else {
            return;
        };
        let msg = Message::LobbyOccupantArrived {
            profile: test_player(),
        };
        assert_eq!(rendered(&msg), vec![(0x4220, expected)]);
    }

    #[test]
    fn a_room_creation_is_answered_on_0x4311() {
        let Some(expected) = captured("five/session-match.jsonl", "A: create room", "0x4311")
        else {
            return;
        };
        assert_eq!(
            rendered(&Message::RoomJoined {
                room: RoomId(2),
                match_time: None
            }),
            vec![(0x4311, expected)]
        );
    }

    #[test]
    fn a_system_chat_line_is_the_captured_one() {
        let Some(expected) = captured("five/session-lobby.jsonl", "A: get user list", "0x4402")
        else {
            return;
        };
        let text = String::from_utf8_lossy(
            expected[pes5::CHAT_HEADER_LEN..]
                .split(|b| *b == 0)
                .next()
                .unwrap(),
        )
        .into_owned();
        let msg = Message::ChatPosted(pes_world::model::ChatMessage {
            from: ProfileId(0),
            from_name: Name::new("SYSTEM"),
            text,
            echo: None,
        });
        assert_eq!(rendered(&msg), vec![(0x4402, expected)]);
    }
}
