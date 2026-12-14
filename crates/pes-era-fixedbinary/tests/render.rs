//! What the profile puts on the wire for each domain message.
//!
//! The encoders are verified against captured packets elsewhere. These tests
//! check the other half: that a domain message actually reaches the right
//! encoder and comes out under the right packet id. An encoder nothing calls
//! contributes nothing.

use pes_era_fixedbinary::ids;
use pes_era_fixedbinary::*;
use pes_proto::Framing;
use pes_runtime::{PacketBuf, TitleProfile};
use pes_world::command::{Message, Operation, Reject};
use pes_world::ids::{LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{
    ChatMessage, MatchPhase, MatchState, Name, PeriodGoals, Profile, RoomDetail, RoomOccupant, Side,
};

fn render(message: &Message) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    Pes6Profile::new().render(message, &mut out);
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

fn ids_of(message: &Message) -> Vec<u16> {
    render(message).into_iter().map(|(id, _)| id).collect()
}

fn detail() -> RoomDetail {
    RoomDetail {
        id: RoomId(3),
        name: "TestRoom".into(),
        locked: false,
        occupants: vec![
            RoomOccupant {
                profile: ProfileId(1),
                is_owner: true,
                is_match_starter: true,
                side: Some(Side::Home),
                spectator: false,
                position: 0,
                participant_slot: Some(0),
            },
            RoomOccupant {
                profile: ProfileId(4),
                is_owner: false,
                is_match_starter: false,
                side: Some(Side::Away),
                spectator: false,
                position: 1,
                participant_slot: Some(1),
            },
        ],
        match_state: MatchState {
            phase: MatchPhase::Playing,
            home: Some(ProfileId(1)),
            away: Some(ProfileId(4)),
            home_team: Some(11),
            away_team: Some(22),
            home_goals: PeriodGoals([1, 0, 0, 0, 0]),
            away_goals: PeriodGoals([1, 0, 0, 0, 0]),
            clock: 45,
            state: 1,
            setup_step: 0,
            extras: vec![],
            goals_scored: Vec::new(),
            returning: Vec::new(),
            walked_out: Vec::new(),
        },
        match_minutes: 10,
        client_options: Vec::new(),
    }
}

#[test]
fn a_room_update_renders_the_room_state_packet() {
    let packets = render(&Message::RoomUpdated(detail()));
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].0, 0x4306);
    assert_eq!(packets[0].1.len(), ROOM_STATE_LEN);

    let decoded = read_room_state(&packets[0].1).expect("decodes");
    assert_eq!(decoded.name, "TestRoom");
    assert_eq!(decoded.clock, 45);
    assert_eq!(decoded.home_team, Some(11));
    assert_eq!(decoded.away_team, Some(22));
    assert_eq!(decoded.score(), (1, 1));
}

#[test]
fn occupant_roles_survive_the_projection() {
    let packets = render(&Message::RoomUpdated(detail()));
    let decoded = read_room_state(&packets[0].1).expect("decodes");
    let occupants: Vec<_> = decoded.occupants().collect();

    assert_eq!(occupants.len(), 2);
    assert!(occupants[0].is_owner);
    assert_eq!(occupants[0].side, 0, "home");
    assert_eq!(occupants[1].side, 1, "away");
    assert_eq!(occupants[1].participate, 1, "second participant is slot 1");
    assert_eq!(occupants[0].participate, 0, "first participant is slot 0");
}

#[test]
fn goals_reach_the_wire_in_their_own_periods() {
    // A total would collapse these, and the client shows periods separately.
    let mut d = detail();
    d.match_state.home_goals = PeriodGoals([1, 2, 0, 0, 3]);
    let packets = render(&Message::RoomUpdated(d));
    let decoded = read_room_state(&packets[0].1).expect("decodes");
    assert_eq!(decoded.home_goals.0, [1, 2, 0, 0, 3]);
    assert_eq!(decoded.score().0, 6);
}

#[test]
fn a_room_list_renders_markers_around_each_room() {
    let rooms = vec![detail(), detail()];
    assert_eq!(
        ids_of(&Message::RoomList(rooms)),
        vec![0x4301, 0x4302, 0x4302, 0x4303]
    );
}

#[test]
fn chat_renders_as_a_chat_packet_carrying_sender_and_text() {
    let msg = Message::ChatPosted(ChatMessage {
        from: ProfileId(7),
        from_name: Name::new("abcd"),
        text: "well played".into(),
        echo: None,
    });
    let packets = render(&msg);
    assert_eq!(packets[0].0, ids::CHAT_REPLY);
    let body = &packets[0].1;
    assert_eq!(&body[6..10], &7i32.to_be_bytes(), "sender profile");
    assert_eq!(&body[10..14], b"abcd", "sender name");
    assert!(body.ends_with(b"well played\0\0"));
}

#[test]
fn a_ready_change_renders_the_ready_notice() {
    let packets = render(&Message::ReadyChanged {
        profile: ProfileId(4),
        ready: true,
        code: 1,
    });
    assert_eq!(packets[0].0, 0x4371);
    assert_eq!(read_ready_notice(&packets[0].1), Some((4, 1)));
}

#[test]
fn login_renders_nothing_because_the_status_went_out_directly() {
    // `0x3004` is written by `handle_directly`, the only path to the command
    // that produces this message, so rendering it would send the status a
    // second time (`tests/room_and_login_wire.rs`). Nor is the profile list
    // bundled: the recorded session shows 0x3003 with 0x3004 alone and sends
    // 0x3012 only when the client asks for it with 0x3010.
    let msg = Message::LoggedIn {
        display_name: Name::new("abcd"),
        profiles: vec![Profile::new(
            ProfileId(1),
            UserId(1),
            Name::new("TestPlayer"),
        )],
    };
    assert!(render(&msg).is_empty());
}

#[test]
fn the_profile_list_is_its_own_message() {
    let msg = Message::ProfileList(vec![Profile::new(
        ProfileId(1),
        UserId(1),
        Name::new("TestPlayer"),
    )]);
    let packets = render(&msg);
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].0, 0x3012);
    assert_eq!(
        packets[0].1.len(),
        202,
        "four-byte prefix plus three 66-byte slots"
    );
}

#[test]
fn selecting_a_profile_echoes_its_name() {
    let msg = Message::ProfileSelected {
        profile: ProfileId(1),
        name: Name::new("TestPlayer"),
        detail: None,
    };
    let packets = render(&msg);
    assert_eq!(packets[0].0, 0x3042);
    assert_eq!(packets[0].1, profile_selected_body("TestPlayer"));
}

#[test]
fn joining_is_acknowledged_with_a_success_status() {
    for (msg, id) in [
        (
            Message::LobbyJoined {
                lobby: LobbyId(1),
                scrollback: vec![],
            },
            0x4203u16,
        ),
        (
            Message::RoomJoined {
                room: RoomId(1),
                match_time: None,
            },
            ids::ROOM_JOIN_REPLY,
        ),
    ] {
        let packets = render(&msg);
        assert_eq!(packets[0].0, id);
        assert_eq!(read_status(&packets[0].1), Some(STATUS_OK));
    }
}

#[test]
fn a_refusal_is_answered_on_the_packet_that_command_replies_with() {
    // Routing by the reason instead of the operation would put a room-join
    // failure on whatever packet was answered last, and the client would either
    // ignore it or act on the wrong screen.
    for (operation, expected) in [
        (Operation::JoinRoom, ids::ROOM_JOIN_REPLY),
        (Operation::CreateRoom, 0x4311),
        (Operation::JoinLobby, 0x4203),
        (Operation::SelectTeam, 0x4374),
        (Operation::ReportGoal, 0x4376),
    ] {
        let msg = Message::Rejected {
            operation,
            reason: Reject::NotInRoom,
        };
        assert_eq!(ids_of(&msg), vec![expected], "{operation:?}");
    }
}

#[test]
fn a_refusal_carries_a_failure_status_not_a_success_one() {
    let msg = Message::Rejected {
        operation: Operation::JoinRoom,
        reason: Reject::WrongPassword,
    };
    let packets = render(&msg);
    let code = read_status(&packets[0].1).expect("a status");
    assert_ne!(code, STATUS_OK);
    assert!(code < 0, "errors are large negative values, got {code:#x}");
}

#[test]
fn a_refusal_of_a_command_with_no_reply_packet_renders_nothing() {
    // Some commands are answered by a broadcast or not at all, so there is
    // nowhere to put a refusal. Emitting one anyway would desynchronise the
    // client's expectations.
    //
    // `ListRooms` used to be in this list and is not any more. It is answered
    // with a begin, entry, end run, so a refusal has somewhere to go after all:
    // an empty run. Silence there left a client waiting on a begin that was
    // never coming, which is the failure the unhandled-packet seam exists to
    // prevent, reached by a different route. See `seam.rs`.
    for operation in [Operation::Chat, Operation::LeaveRoom, Operation::LeaveLobby] {
        let msg = Message::Rejected {
            operation,
            reason: Reject::NotInRoom,
        };
        assert!(
            ids_of(&msg).is_empty(),
            "{operation:?} should render nothing"
        );
    }
}

#[test]
fn the_peer_address_run_is_bracketed_by_markers() {
    let msg = Message::PeerAddresses {
        room: RoomId(1),
        peers: vec![],
        relay: None,
        arrived: None,
    };
    assert_eq!(ids_of(&msg), vec![ids::PEER_ADDR_BEGIN, ids::PEER_ADDR_END]);
}

#[test]
fn an_arrival_is_one_notice_carrying_the_joiner_s_record() {
    use pes_world::model::{PeerAddresses, PeerRecord, SocketAddrPair};
    let record = |id: i32, port: u16| PeerRecord {
        profile: ProfileId(id),
        addresses: PeerAddresses {
            primary: SocketAddrPair {
                addr: "192.168.0.149".into(),
                port,
            },
            secondary: SocketAddrPair {
                addr: "192.168.0.149".into(),
                port,
            },
            ntl: None,
        },
        participant_slot: None,
    };
    let msg = Message::PeerAddresses {
        room: RoomId(1),
        peers: vec![record(3, 5739), record(4, 5740)],
        relay: None,
        arrived: Some(ProfileId(4)),
    };
    let packets = render(&msg);
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].0, ids::PEER_ADDR_NOTIFY);
    assert_eq!(packets[0].1, peer_notify_body(&record(4, 5740)));
    assert_eq!(
        packets[0].1.len(),
        PEER_NOTIFY_PAD + PEER_RECORD_LEN - PEER_RECORD_PAD
    );
}

#[test]
fn the_profile_declares_its_framing_and_variant() {
    let p = Pes6Profile::new();
    assert_eq!(*p.framing(), Framing::PES6);
    assert_eq!(p.variant(), pes_proto::Title::Pes6);
    assert_eq!(Pes6Profile::we2007().variant(), pes_proto::Title::We2007);
}

#[test]
fn refusals_answered_with_their_own_bodies() {
    let refused = |operation, reason| render(&Message::Rejected { operation, reason });
    assert_eq!(
        refused(Operation::JoinRoom, Reject::NoSuchRoom),
        vec![(0x4321, vec![0, 0, 0, 1])]
    );
    assert_eq!(
        refused(Operation::JoinRoom, Reject::RoomFull),
        vec![(0x4321, vec![0xff, 0xff, 0xfe, 0x09])]
    );
    assert_eq!(
        refused(Operation::JoinRoom, Reject::WrongPassword),
        vec![(0x4321, vec![0xff, 0xff, 0xfd, 0xda])]
    );
    // On 0x3042, the only id the client routes (READ, 0xb76a00).
    let mut select = vec![0u8; 0x18e];
    select[..4].copy_from_slice(&[0xff; 4]);
    assert_eq!(
        refused(Operation::SelectProfile, Reject::NoSuchSlot),
        vec![(0x3042, select)]
    );
    assert_eq!(
        refused(Operation::GetProfileDetail, Reject::NoSuchRoom),
        vec![(0x4103, vec![])]
    );
}

#[test]
fn a_long_chat_line_is_cut_to_126_bytes() {
    let mut body = vec![0x00, 0x01, 0, 0, 0, 0, 0, 0, 0, 0];
    body.extend(std::iter::repeat_n(b'x', 300));
    let (_, _, _, text) = parse_chat_request(&body).expect("parses");
    assert_eq!(text.len(), 126);
}

#[test]
fn the_network_menu_lists_friends_in_53_byte_rows() {
    use pes_world::model::SocialEntry;
    let friend = SocialEntry {
        profile: ProfileId(7),
        name: Name::new("pal"),
        blocked: false,
        online: true,
        location: None,
    };
    let packets = render(&Message::MenuFriendList(vec![friend]));
    let ids: Vec<u16> = packets.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, vec![0x3082, 0x3084, 0x3086]);
    assert_eq!(packets[1].1.len(), 53);
    assert_eq!(&packets[1].1[..5], &[0, 0, 0, 7, 0]);
    assert_eq!(
        render(&Message::MenuFriendList(vec![])).len(),
        2,
        "no rows, no 0x3084"
    );
}

#[test]
fn the_network_menu_carries_blocked_players_with_flag_one() {
    use pes_world::model::SocialEntry;
    let entry = |id, blocked| SocialEntry {
        profile: ProfileId(id),
        name: Name::new("pal"),
        blocked,
        online: true,
        location: None,
    };
    let packets = render(&Message::MenuFriendList(vec![
        entry(7, false),
        entry(8, true),
    ]));
    assert_eq!(packets[1].1.len(), 106);
    assert_eq!(&packets[1].1[..5], &[0, 0, 0, 7, 0]);
    assert_eq!(&packets[1].1[53..58], &[0, 0, 0, 8, 1]);
}
