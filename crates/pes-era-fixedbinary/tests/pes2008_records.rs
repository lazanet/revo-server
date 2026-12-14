//! PES 2008's records and requests, against the layouts read from its client.
//!
//! Each length is the sum of the reads the client's parser makes (see
//! `pes_era_fixedbinary::pes2008`), and each request body is one a retail
//! client sent (OBSERVED, 2026-10-08).

use pes_era_fixedbinary::ids;
use pes_era_fixedbinary::pes2008;
use pes_era_fixedbinary::profile_pes2008::Pes2008Profile;
use pes_proto::{Packet, Title};
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::Message;
use pes_world::ids::{LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{
    MatchPhase, MatchState, Name, PeriodGoals, Profile, RoomDetail, RoomOccupant,
};
use pes_world::{Command, ConnId};

fn profile(id: i32, name: &str) -> Profile {
    Profile::new(ProfileId(id), UserId(id as u32), Name::new(name))
}

fn room() -> RoomDetail {
    RoomDetail {
        id: RoomId(10),
        name: "Room Zoran2008".into(),
        locked: false,
        occupants: vec![RoomOccupant {
            profile: ProfileId(15),
            is_owner: true,
            is_match_starter: false,
            side: None,
            spectator: false,
            position: 0,
            participant_slot: None,
        }],
        match_state: MatchState {
            phase: MatchPhase::Idle,
            home: None,
            away: None,
            home_team: None,
            away_team: None,
            home_goals: PeriodGoals([0; 5]),
            away_goals: PeriodGoals([0; 5]),
            clock: 0,
            state: 0,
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

fn render(message: &Message) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    Pes2008Profile::new().render(message, &mut out);
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

fn packet(id: u16, body: Vec<u8>) -> Packet {
    Packet { id, count: 0, body }
}

#[test]
fn the_profile_is_pes2008s() {
    assert_eq!(Pes2008Profile::new().variant(), Title::Pes2008);
}

#[test]
fn the_gate_names_the_main_service_on_0x2301() {
    let mut out = PacketBuf::new();
    assert!(Pes2008Profile::new().handle_directly(&packet(0x2300, vec![]), &mut out));
    let (id, body) = out.iter().next().unwrap();
    assert_eq!(id, 0x2301);
    assert_eq!(
        body,
        [0, 0, 0, 0, 0x01, 0x2c],
        "300, the main service's server-list tail"
    );
}

#[test]
fn profile_select_also_joins_the_titles_lobby_with_the_reported_addresses() {
    // The retail client's 0x4100, OBSERVED.
    let body =
        hex("0000003139322e3136382e302e313439000000166b3139322e3136382e302e313439000000166b100000");
    let conn = ConnId(7);
    let parsed = Pes2008Profile::new()
        .with_lobby_offset(4)
        .parse(conn, &packet(ids::PROFILE_SELECT_LOBBY, body));
    let Parsed::Command(Command::Batch(cmds)) = parsed else {
        panic!("{parsed:?}")
    };
    assert!(matches!(
        cmds[0],
        Command::SelectProfileSlot { slot: 0, .. }
    ));
    let Command::JoinLobbyReportingAddresses {
        lobby, addresses, ..
    } = &cmds[1]
    else {
        panic!("{cmds:?}")
    };
    assert_eq!(*lobby, LobbyId(5));
    assert_eq!(addresses.primary.addr, "192.168.0.149");
    assert_eq!(addresses.primary.port, 5739);
}

#[test]
fn a_room_is_created_from_its_128_byte_name_and_nine_option_bytes() {
    let mut body = b"Room Zoran2008".to_vec();
    body.resize(128, 0);
    body.extend_from_slice(&hex("0a0201000000020000"));
    let parsed = Pes2008Profile::new().parse(ConnId(1), &packet(ids::ROOM_CREATE, body));
    let Parsed::Command(Command::Batch(cmds)) = parsed else {
        panic!("{parsed:?}")
    };
    let Command::CreateRoom { name, password, .. } = &cmds[0] else {
        panic!("{cmds:?}")
    };
    assert_eq!(name, "Room Zoran2008");
    assert_eq!(*password, None);
    let Command::SetRoomOptions {
        options, friendly, ..
    } = &cmds[1]
    else {
        panic!("{cmds:?}")
    };
    assert_eq!(options.len(), pes2008::CREATE_OPTIONS_LEN);
    assert!(*friendly, "created from the Friendly Match Menu");
}

#[test]
fn the_replies_are_the_lengths_the_parsers_read() {
    let p = profile(15, "Zoran2008");
    let lengths = |m: Message| {
        render(&m)
            .into_iter()
            .map(|(id, b)| (id, b.len()))
            .collect::<Vec<_>>()
    };

    assert_eq!(
        lengths(Message::ProfileList(vec![p.clone()])),
        vec![(0x3012, 4 + 3 * 66)]
    );
    let confirm = render(&Message::LobbyProfileSelected(Box::new(p.clone())));
    assert_eq!(confirm[0].0, 0x4101);
    assert_eq!(confirm[0].1.len(), 44);
    assert_eq!(
        confirm[0].1[40],
        pes2008::ROOM_SLOTS as u8,
        "the room slot count the client keeps"
    );
    assert_eq!(
        lengths(Message::ProfileDetail(p.clone())),
        vec![(0x4103, 361)]
    );
    assert_eq!(
        lengths(Message::RoomList(vec![room()])),
        vec![(0x4301, 4), (0x4302, 238), (0x4303, 4)]
    );
    assert_eq!(lengths(Message::RoomUpdated(room()))[0], (0x4306, 207));
    assert_eq!(
        lengths(Message::MatchExited {
            participants: vec![ProfileId(15)],
            lines: vec![]
        }),
        vec![(0x4384, 32)]
    );
}

#[test]
fn a_listed_room_passes_the_clients_own_check() {
    // READ, 0xb1c2c0: capacity 2, players 0..2, time 5/10/15, category 0..3,
    // flag 0/1, or the search does not show the room.
    let mut detail = room();
    detail.client_options = hex("0a0201000000020000");
    let body = pes2008::room_list_record(&detail);
    let at = |o: usize| i32::from_be_bytes([body[o], body[o + 1], body[o + 2], body[o + 3]]);
    assert_eq!(at(0x84), 2);
    assert_eq!(at(0x88), 1);
    assert_eq!(&body[0x8c..0x90], &[10, 2, 1, 0]);
    // With no options from the creator, still a room the client shows.
    assert_eq!(pes2008::room_list_record(&room())[0x8c], 10);
}

#[test]
fn a_rooms_peer_run_names_its_owner_before_the_end_marker() {
    use pes_world::model::{PeerAddresses, PeerRecord, SocketAddrPair};
    let profile = Pes2008Profile::new();
    let mut out = PacketBuf::new();
    profile.render(&Message::RoomUpdated(room()), &mut out);
    let peer = |id: i32| PeerRecord {
        profile: ProfileId(id),
        addresses: PeerAddresses {
            primary: SocketAddrPair {
                addr: "192.168.0.149".into(),
                port: 5739,
            },
            secondary: SocketAddrPair {
                addr: "192.168.0.149".into(),
                port: 5739,
            },
            ntl: None,
        },
        participant_slot: None,
    };
    let mut out = PacketBuf::new();
    profile.render(
        &Message::PeerAddresses {
            room: RoomId(10),
            peers: vec![peer(15), peer(16)],
            relay: None,
            arrived: None,
        },
        &mut out,
    );
    let ids: Vec<u16> = out.iter().map(|(id, _)| id).collect();
    assert_eq!(ids, vec![0x4346, 0x4347, 0x4347, 0x434c, 0x4348]);
    assert_eq!(out.iter().nth(3).unwrap().1, &15i32.to_be_bytes());
}

#[test]
fn the_room_state_puts_the_name_and_slots_where_the_parser_reads_them() {
    let body = pes2008::room_state_record(&room());
    assert_eq!(&body[0..4], &10i32.to_be_bytes());
    assert_eq!(&body[6..20], b"Room Zoran2008");
    // The first slot after the 128-byte name and the clock.
    assert_eq!(&body[135..139], &15i32.to_be_bytes());
    assert_eq!(body[139], 1, "owner");
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn the_owners_start_kickoff_and_end_reach_the_world() {
    let p = Pes2008Profile::new();
    let conn = ConnId(3);
    let Parsed::Command(Command::Batch(cmds)) = p.parse(
        conn,
        &packet(ids::PLAYER_SETTINGS_SET, hex("0000000f00000010")),
    ) else {
        panic!()
    };
    assert!(matches!(cmds[0], Command::StartMatch { .. }));
    let Command::AssignSides { slots, .. } = &cmds[1] else {
        panic!()
    };
    assert_eq!(
        (slots[0].profile, slots[1].profile),
        (ProfileId(15), ProfileId(16))
    );
    assert!(matches!(
        p.parse(conn, &packet(0x7170, vec![])),
        Parsed::Command(Command::ReportMatchState { playing: true, .. })
    ));
    assert!(matches!(
        p.parse(conn, &packet(ids::MATCH_STATE_UPDATE, vec![6])),
        Parsed::Command(Command::ReportMatchState {
            playing: false,
            state: 10,
            ..
        })
    ));
    assert!(matches!(
        p.parse(conn, &packet(0x7180, vec![])),
        Parsed::Consumed
    ));
}

#[test]
fn the_quick_match_record_has_its_32_byte_field_after_the_primary_address() {
    use pes_world::model::{PeerAddresses, SocketAddrPair};
    let addresses = PeerAddresses {
        primary: SocketAddrPair {
            addr: "192.168.0.149".into(),
            port: 5739,
        },
        secondary: SocketAddrPair {
            addr: "10.0.0.2".into(),
            port: 5740,
        },
        ntl: None,
    };
    let body = pes2008::quick_record_body(true, &profile(15, "Zoran2008"), &addresses, 5740);
    assert_eq!(body.len(), 423);
    assert_eq!(&body[350..363], b"192.168.0.149");
    assert!(body[366..398].iter().all(|b| *b == 0));
    assert_eq!(
        &body[400..402],
        &5739u16.to_be_bytes(),
        "the primary port after the two bytes"
    );
    assert_eq!(&body[402..410], b"10.0.0.2");
}

#[test]
fn the_quick_matchs_kickoff_and_end_reach_the_world() {
    use pes_world::command::QuickMatchReport;
    let p = Pes2008Profile::new();
    let conn = ConnId(4);
    assert!(matches!(
        p.parse(conn, &packet(0x6140, vec![])),
        Parsed::Command(Command::ReportQuickMatch {
            report: QuickMatchReport::State { playing: true, .. },
            ..
        })
    ));
    assert!(matches!(
        p.parse(conn, &packet(ids::QUICK_MATCH_STATE, vec![6])),
        Parsed::Command(Command::ReportQuickMatch {
            report: QuickMatchReport::State {
                playing: false,
                state: 10
            },
            ..
        })
    ));
    assert!(matches!(
        p.parse(conn, &packet(0x6150, vec![])),
        Parsed::Consumed
    ));
    assert!(matches!(
        p.parse(
            conn,
            &packet(ids::QUICK_MATCH_SIDES, hex("000000100000000f"))
        ),
        Parsed::Command(Command::RelayQuickMatch { .. })
    ));
}

#[test]
fn the_web_list_is_three_records_with_the_ranking_url_first_as_type_0() {
    let body = pes2008::web_list_body();
    assert_eq!(body.len(), 3 * 129, "the three records 0xb03830 reads");
    assert_eq!(body[0], 0, "0xb1c600 takes the first type-0 record");
    assert!(body[1..].starts_with(pes2008::RANKING_URL.as_bytes()));
    assert_eq!((body[129], body[258]), (1, 2));
}

#[test]
fn an_invitation_is_the_58_bytes_the_parser_reads() {
    use pes_world::command::RoomInvitation;
    let invitation = RoomInvitation {
        from: ProfileId(15),
        name: "Zoran2008".into(),
        lobby: LobbyId(5),
        room: RoomId(10),
        at: 1_791_464_480,
    };
    let out = render(&Message::RoomInvitations(vec![
        invitation.clone(),
        invitation,
    ]));
    let ids: Vec<u16> = out.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, vec![0x4c01, 0x4c02, 0x4c03]);
    let body = &out[1].1;
    assert_eq!(body.len(), 2 * pes2008::INVITATION_LEN);
    assert_eq!(&body[0..4], &10i32.to_be_bytes());
    assert_eq!(&body[4..13], b"Zoran2008");
    assert_eq!(&body[54..58], &15i32.to_be_bytes());
    assert_eq!(
        &body[58..62],
        &10i32.to_be_bytes(),
        "the second entry follows at once"
    );
}

#[test]
fn the_invited_player_is_told_on_0x4c21_and_the_inviter_answered_on_0x4c22_and_0x4c23() {
    use pes_world::command::{Operation, RoomInvitation};
    let invitation = RoomInvitation {
        from: ProfileId(15),
        name: "Zoran2008".into(),
        lobby: LobbyId(5),
        room: RoomId(10),
        at: 0,
    };
    assert_eq!(
        render(&Message::RoomInvitationReceived(invitation)),
        vec![(0x4c21, vec![])]
    );
    let ids: Vec<u16> = render(&Message::Accepted {
        operation: Operation::InviteToRoom,
    })
    .into_iter()
    .map(|(id, _)| id)
    .collect();
    assert_eq!(ids, vec![0x4c22, 0x4c23]);
}

#[test]
fn accepting_an_invitation_is_answered_with_the_rooms_record() {
    let profile = Pes2008Profile::new();
    // OBSERVED: room 10's invitation from profile 15, on tail 300.
    let parsed = profile.parse(
        ConnId(2),
        &packet(pes2008::INVITATION_ACCEPT, hex("0000000a0000000f012c")),
    );
    assert!(matches!(parsed, Parsed::Command(Command::ListRooms { .. })));
    let accept = packet(pes2008::INVITATION_ACCEPT, hex("0000000a0000000f012c"));
    let mut parked = pes_runtime::Parked::new();
    let park = profile.park(&accept).expect("the accept is parked");
    parked.park(&park.command, park.correlation);
    let list = Message::RoomList(vec![room()]);
    let mut out = PacketBuf::new();
    profile.render_with(profile.correlation(&parked, &list), &list, &mut out);
    let replies: Vec<(u16, Vec<u8>)> = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].0, pes2008::INVITATION_ACCEPT_REPLY);
    assert_eq!(&replies[0].1[..4], &[0, 0, 0, 0]);
    assert_eq!(&replies[0].1[4..], &pes2008::room_list_record(&room())[..]);
    // A room search clears it, so the next list is a list again.
    let search = profile
        .park(&packet(0x4300, vec![]))
        .expect("a search is parked");
    parked.park(&search.command, search.correlation);
    let mut out = PacketBuf::new();
    profile.render_with(profile.correlation(&parked, &list), &list, &mut out);
    assert_eq!(out.iter().next().unwrap().0, 0x4301);
}

#[test]
fn a_two_byte_quick_match_goal_with_class_five_is_a_shootout_kick() {
    use pes_world::command::QuickMatchReport;
    use pes_world::model::Side;
    let p = Pes2008Profile::new();
    for (body, side) in [([1u8, 5], Side::Away), ([0, 5], Side::Home)] {
        let parsed = p.parse(ConnId(1), &packet(ids::QUICK_MATCH_GOAL, body.to_vec()));
        let Parsed::Command(Command::ReportQuickMatch { report, .. }) = parsed else {
            panic!("{parsed:?}")
        };
        assert_eq!(report, QuickMatchReport::ShootoutGoal { side });
    }
}
