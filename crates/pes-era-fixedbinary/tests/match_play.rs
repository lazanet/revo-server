//! The match lifecycle over the wire.
//!
//! Request layouts read from the recorded session's PES6 handlers. Before this,
//! the domain modelled a whole match that nothing could drive: none of these
//! twelve requests parsed, and four verified response layouts had no message
//! that could produce them.

use pes_era_fixedbinary::ids;
use pes_era_fixedbinary::{
    match_start_body, parse_side_assignment, participation_status_body, player_settings_body,
    read_match_start, read_participation_status, side_assignment_body, Pes6Profile,
    MATCH_STATE_FIRST_HALF, SIDE_SLOTS, SIDE_SLOT_LEN,
};
use pes_proto::Packet;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Message, ReadyState, SideAssignment};
use pes_world::ids::ProfileId;
use pes_world::model::{Participation, Side};
use pes_world::{Command, ConnId};

const CONN: ConnId = ConnId(1);

fn parse(id: u16, body: Vec<u8>) -> Parsed {
    Pes6Profile::new().parse(CONN, &Packet { id, count: 1, body })
}

fn command(id: u16, body: Vec<u8>) -> Command {
    match parse(id, body) {
        Parsed::Command(c) => c,
        other => panic!("{id:#06x} did not produce a command: {other:?}"),
    }
}

fn render(message: &Message) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    Pes6Profile::new().render(message, &mut out);
    out.iter().map(|(i, b)| (i, b.to_vec())).collect()
}

// --- Requests --------------------------------------------------------------

#[test]
fn every_match_request_now_parses() {
    // The gap this closes. Each of these used to fall through to the wildcard
    // and be recorded as unimplemented.
    let cases: Vec<(u16, Vec<u8>)> = vec![
        (ids::MATCH_START, vec![]),
        (ids::ROOM_PARTICIPATE_TOGGLE, vec![1]),
        (ids::ROOM_SPECTATOR_TOGGLE, vec![]),
        (
            ids::PLAYER_SETTINGS_SET,
            vec![0; SIDE_SLOTS * SIDE_SLOT_LEN],
        ),
        (ids::GAME_SETTINGS_SET, vec![1, 2, 3]),
        (ids::READY_TOGGLE, vec![1]),
        (ids::TEAM_SELECTED, vec![0, 7]),
        (ids::GOAL_SCORED, vec![0]),
        (ids::MATCH_STATE_UPDATE, vec![1]),
        (ids::MATCH_CANCEL_PARTICIPATION, vec![0, 0, 0, 5]),
        (ids::MATCH_MENU_RETURN, vec![]),
        (ids::MATCH_CLOCK_UPDATE, vec![45]),
    ];
    assert_eq!(cases.len(), 12);
    for (id, body) in cases {
        assert!(
            matches!(parse(id, body), Parsed::Command(_)),
            "{id:#06x} still does not parse",
        );
    }
}

#[test]
fn participation_is_a_flag_and_spectating_is_unconditional() {
    match command(ids::ROOM_PARTICIPATE_TOGGLE, vec![1]) {
        Command::SetParticipation { participation, .. } => {
            assert_eq!(participation, Participation::Playing)
        }
        other => panic!("unexpected: {other:?}"),
    }
    match command(ids::ROOM_PARTICIPATE_TOGGLE, vec![0]) {
        Command::SetParticipation { participation, .. } => {
            assert_eq!(participation, Participation::Spectating)
        }
        other => panic!("unexpected: {other:?}"),
    }
    // 0x4366 sets the spectator flag and leaves participation alone
    // (inferred).
    match command(ids::ROOM_SPECTATOR_TOGGLE, vec![]) {
        Command::Spectate { .. } => {}
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn ready_carries_four_meanings_not_a_boolean() {
    // The recorded session treats 0, 1, 3 and 4 distinctly, and two of them only apply
    // once a match has finished. Reducing this to a flag would leave a room
    // stuck on the results screen, because "play again" would read as "not
    // ready".
    for (code, expected) in [
        (0u8, ReadyState::NotReady),
        (1, ReadyState::Ready),
        (3, ReadyState::PlayAgainNewTeams),
        (4, ReadyState::PlayAgainSameTeams),
    ] {
        match command(ids::READY_TOGGLE, vec![code]) {
            Command::SetReady { state, .. } => assert_eq!(state, expected, "code {code}"),
            other => panic!("unexpected: {other:?}"),
        }
    }
}

#[test]
fn an_unknown_ready_code_is_carried_rather_than_read_as_not_ready() {
    match command(ids::READY_TOGGLE, vec![9]) {
        Command::SetReady { state, .. } => {
            assert_eq!(state, ReadyState::Other(9));
            assert!(!state.is_ready());
            assert_eq!(state.code(), 9, "the original byte survives for logging");
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn a_goal_names_the_side_by_a_single_byte() {
    match command(ids::GOAL_SCORED, vec![0]) {
        Command::ReportGoal { side, .. } => assert_eq!(side, Side::Home),
        other => panic!("unexpected: {other:?}"),
    }
    match command(ids::GOAL_SCORED, vec![1]) {
        Command::ReportGoal { side, .. } => assert_eq!(side, Side::Away),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn the_first_half_state_is_the_one_that_starts_a_match() {
    // Sending anything else leaves the recorded session with no match, after
    // which it accepts every later command and discards it. That is exactly how
    // an earlier capture came to look as though the room carried no match data.
    match command(ids::MATCH_STATE_UPDATE, vec![MATCH_STATE_FIRST_HALF]) {
        Command::ReportMatchState { playing, state, .. } => {
            assert!(playing);
            assert_eq!(state, 1);
        }
        other => panic!("unexpected: {other:?}"),
    }
    match command(ids::MATCH_STATE_UPDATE, vec![3]) {
        Command::ReportMatchState { playing, state, .. } => {
            assert!(playing, "the second half is still a match in play");
            assert_eq!(state, 3, "the raw value is carried for the goal period");
        }
        other => panic!("unexpected: {other:?}"),
    }
    match command(
        ids::MATCH_STATE_UPDATE,
        vec![pes_era_fixedbinary::MATCH_STATE_FINISHED],
    ) {
        Command::ReportMatchState { playing, .. } => assert!(!playing, "state 10 ends the match"),
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn forced_cancellation_names_its_target_rather_than_the_sender() {
    match command(ids::MATCH_CANCEL_PARTICIPATION, vec![0, 0, 0, 42]) {
        Command::CancelParticipationFor { profile, .. } => {
            assert_eq!(profile, ProfileId(42))
        }
        other => panic!("unexpected: {other:?}"),
    }
}

#[test]
fn game_settings_are_carried_opaquely() {
    // The server has no reason to interpret match length or injury settings; it
    // relays them. Parsing them would be inventing meaning.
    let body = vec![9u8, 8, 7, 6, 5];
    match command(ids::GAME_SETTINGS_SET, body.clone()) {
        Command::SetGameSettings { settings, .. } => assert_eq!(settings, body),
        other => panic!("unexpected: {other:?}"),
    }
}

// --- Side assignment -------------------------------------------------------

#[test]
fn a_side_assignment_has_four_eight_byte_slots() {
    let mut body = vec![0u8; SIDE_SLOTS * SIDE_SLOT_LEN];
    body[0..4].copy_from_slice(&11i32.to_be_bytes());
    body[4] = 0; // home captain
    body[8..12].copy_from_slice(&22i32.to_be_bytes());
    body[12] = 1; // away captain

    let slots = parse_side_assignment(&body).expect("parses");
    assert_eq!(
        slots,
        vec![
            SideAssignment {
                profile: ProfileId(11),
                side: Side::Home,
                leader: false,
            },
            SideAssignment {
                profile: ProfileId(22),
                side: Side::Away,
                leader: false,
            },
            SideAssignment {
                profile: ProfileId(0),
                side: Side::Home,
                leader: false,
            },
            SideAssignment {
                profile: ProfileId(0),
                side: Side::Home,
                leader: false,
            },
        ],
    );
}

#[test]
fn an_empty_slot_keeps_its_place_as_profile_zero() {
    // A slot's position means something (the client writes a fixed
    // four-entry array, READ `0xb6d8c0`); profile zero is an empty slot,
    // which the World skips.
    let body = vec![0u8; SIDE_SLOTS * SIDE_SLOT_LEN];
    let slots = parse_side_assignment(&body).expect("parses");
    assert_eq!(slots.len(), 4);
    assert!(slots.iter().all(|s| s.profile == ProfileId(0)));
}

#[test]
fn a_short_side_assignment_is_malformed_not_partial() {
    // Half a slot table would silently assign the wrong players.
    assert_eq!(parse_side_assignment(&[0u8; 16]), None);
    assert!(matches!(
        parse(ids::PLAYER_SETTINGS_SET, vec![0; 16]),
        Parsed::Malformed
    ));
}

#[test]
fn a_side_assignment_round_trips_through_its_wire_form() {
    let slots = vec![
        SideAssignment {
            profile: ProfileId(11),
            side: Side::Home,
            leader: false,
        },
        SideAssignment {
            profile: ProfileId(22),
            side: Side::Away,
            leader: false,
        },
        SideAssignment {
            profile: ProfileId(0),
            side: Side::Home,
            leader: false,
        },
        SideAssignment {
            profile: ProfileId(0),
            side: Side::Home,
            leader: false,
        },
    ];
    let body = side_assignment_body(&slots);
    assert_eq!(
        body.len(),
        SIDE_SLOTS * SIDE_SLOT_LEN,
        "always four slots wide"
    );
    assert_eq!(parse_side_assignment(&body), Some(slots));
}

#[test]
fn the_leader_byte_of_each_slot_is_read_from_a_real_request() {
    // OBSERVED (a real PES6 client's `0x4369`, the request echoed on
    // `0x436b` below): slot 0 is player 3, home, leader; slot 1 is player 4,
    // away, leader; the two empty slots name side `ff` and lead nobody.
    let request = hex("0000000300000001000000040100000100000000ff00000000000000ff000000");
    let slots = parse_side_assignment(&request).expect("parses");
    assert_eq!(
        slots,
        vec![
            SideAssignment {
                profile: ProfileId(3),
                side: Side::Home,
                leader: true,
            },
            SideAssignment {
                profile: ProfileId(4),
                side: Side::Away,
                leader: true,
            },
            SideAssignment {
                profile: ProfileId(0),
                side: Side::Home,
                leader: false,
            },
            SideAssignment {
                profile: ProfileId(0),
                side: Side::Home,
                leader: false,
            },
        ],
    );
}

#[test]
fn a_two_against_two_request_names_one_leader_per_side_wherever_they_sit() {
    // READ: the client flags the lowest-numbered eligible participant of each
    // side (`0xa60be0`), so with the sides home, home, away, away the leaders
    // are slots 0 and 2, and with home, home, home, away they are slots 0 and
    // 3. Both survive parsing and the wire form.
    for (sides, leaders) in [
        ([0u8, 0, 1, 1], [true, false, true, false]),
        ([0, 0, 0, 1], [true, false, false, true]),
    ] {
        let mut body = vec![0u8; SIDE_SLOTS * SIDE_SLOT_LEN];
        for (i, (side, leader)) in sides.iter().zip(leaders).enumerate() {
            let at = i * SIDE_SLOT_LEN;
            body[at..at + 4].copy_from_slice(&(i as i32 + 1).to_be_bytes());
            body[at + 4] = *side;
            body[at + 7] = u8::from(leader);
        }
        let slots = parse_side_assignment(&body).expect("parses");
        assert_eq!(
            slots.iter().map(|s| s.leader).collect::<Vec<_>>(),
            leaders.to_vec()
        );
        assert_eq!(side_assignment_body(&slots), body, "nothing is lost");
    }
}

#[test]
fn a_four_player_match_start_names_all_four_in_order_and_pads_the_rest() {
    // READ (`0xb71640`): a tag byte, four profile ids, four more u32s and
    // four side bytes, 37 bytes. The first id is the host every other
    // participant dials; nothing in the list may be a spectator.
    let packets = render(&Message::MatchStarting {
        participants: vec![ProfileId(30), ProfileId(10), ProfileId(40), ProfileId(20)],
    });
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].0, 0x4362);
    let body = &packets[0].1;
    assert_eq!(body.len(), 37);
    assert_eq!(body[0], 0x02);
    for (i, id) in [30i32, 10, 40, 20].into_iter().enumerate() {
        assert_eq!(body[1 + 4 * i..5 + 4 * i], id.to_be_bytes(), "id {i}");
    }
    assert!(body[17..].iter().all(|b| *b == 0), "the rest is padding");
    assert_eq!(read_match_start(body), Some(vec![30, 10, 40, 20]));
}

// --- Responses that were unreachable ---------------------------------------

#[test]
fn a_match_start_notification_is_now_produced() {
    let packets = render(&Message::MatchStarting {
        participants: vec![ProfileId(11), ProfileId(22)],
    });
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].0, 0x4362);
    assert_eq!(read_match_start(&packets[0].1), Some(vec![11, 22]));
}

#[test]
fn a_side_assignment_is_echoed_on_the_settings_packet() {
    // A real PES6 client's 0x4369 (observed): each captain's slot ends in its
    // team-leader byte, and empty slots name side ff. Both must survive.
    let request = hex("0000000300000001000000040100000100000000ff00000000000000ff000000");
    let slots = pes_era_fixedbinary::parse_side_assignment(&request).expect("parses");
    let packets = render(&Message::SidesAssigned {
        slots,
        request: request.clone(),
    });
    assert_eq!(packets[0].0, 0x436b);
    assert_eq!(
        packets[0].1,
        player_settings_body(&request),
        "a zero byte, then the request unchanged"
    );
}

#[test]
fn game_settings_are_relayed_unchanged() {
    let settings = vec![4u8, 5, 6];
    let packets = render(&Message::GameSettings(settings.clone()));
    assert_eq!(packets[0].0, 0x436e);
    assert_eq!(packets[0].1, settings, "relayed byte for byte");
}

fn occupant(profile: i32, position: u8, slot: Option<u8>) -> pes_world::model::RoomOccupant {
    pes_world::model::RoomOccupant {
        profile: ProfileId(profile),
        is_owner: position == 0,
        is_match_starter: false,
        side: None,
        spectator: false,
        position,
        participant_slot: slot,
    }
}

#[test]
fn participation_changes_render_the_status_packet() {
    // Every occupant is listed with its room position, a watcher included,
    // (inferred).
    let packets = render(&Message::ParticipationChanged {
        occupants: vec![
            occupant(11, 0, Some(0)),
            occupant(33, 1, None),
            occupant(22, 2, Some(1)),
        ],
    });
    assert_eq!(packets[0].0, 0x4365);

    let entries = read_participation_status(&packets[0].1).expect("decodes");
    assert_eq!(
        (entries[0].profile, entries[0].position, entries[0].slot),
        (11, 0, Some(0))
    );
    assert_eq!(
        (entries[1].profile, entries[1].position, entries[1].slot),
        (33, 1, None)
    );
    assert_eq!(
        (entries[2].profile, entries[2].position, entries[2].slot),
        (22, 2, Some(1))
    );
    assert_eq!(entries[3].slot, None, "an empty slot is not participating");
    assert_eq!(&packets[0].1[18..24], &[0, 0, 0, 0, 0, 0xff]);
}

#[test]
fn the_participation_packet_is_always_four_slots_wide() {
    let packets = render(&Message::ParticipationChanged { occupants: vec![] });
    assert_eq!(packets[0].1, participation_status_body(&[]));
    assert_eq!(packets[0].1.len(), 24, "four six-byte slots");
}

#[test]
fn a_match_start_body_is_a_fixed_thirty_seven_bytes() {
    // Fixed regardless of how many take part, so a shorter list must pad rather
    // than shorten.
    for n in 0..=4 {
        let ids: Vec<i32> = (1..=n).collect();
        assert_eq!(match_start_body(&ids).len(), 37, "with {n} participants");
    }
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}
