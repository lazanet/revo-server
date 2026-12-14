//! PES 2009's records, byte by byte, and a two-player session through them.
//!
//! The sizes and offsets asserted here are the ones the replayed server bodies
//! in `docs/coverage.md` show. The values come from World
//! state wherever this server has it, so each test fills a record from a
//! domain value and checks the value lands where the replay puts the field.

use std::net::IpAddr;

use pes_era_fixedbinary::pes2009::{self, *};
use pes_era_fixedbinary::profile_pes2009::Pes2009Profile;
use pes_era_fixedbinary::{ids, ParticipationEntry};
use pes_proto::{Packet, Title};
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Effect, Message};
use pes_world::ids::{LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{
    Account, MatchPhase, MatchState, Name, PeerAddresses, PeerRecord, PeriodGoals, Profile,
    RelayPolicy, RoomDetail, RoomOccupant, SocketAddrPair,
};
use pes_world::{Command, ConnId, LobbyConfig, World};

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

fn be32(b: &[u8], at: usize) -> i32 {
    i32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn text(b: &[u8], at: usize, width: usize) -> String {
    String::from_utf8_lossy(b[at..at + width].split(|c| *c == 0).next().unwrap()).into_owned()
}

fn profile(id: i32, name: &str) -> Profile {
    let mut p = Profile::new(ProfileId(id), UserId(id as u32), Name::new(name));
    p.points = 44;
    p.rating = 486;
    p
}

fn occupant(id: i32, owner: bool, position: u8, slot: Option<u8>) -> RoomOccupant {
    RoomOccupant {
        profile: ProfileId(id),
        is_owner: owner,
        is_match_starter: false,
        side: None,
        spectator: false,
        position,
        participant_slot: slot,
    }
}

fn room(occupants: Vec<RoomOccupant>) -> RoomDetail {
    RoomDetail {
        id: RoomId(10),
        name: "Room Server".into(),
        locked: false,
        occupants,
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

fn peer(id: i32, primary: &str, secondary: &str, slot: Option<u8>) -> PeerRecord {
    PeerRecord {
        profile: ProfileId(id),
        addresses: PeerAddresses {
            primary: SocketAddrPair {
                addr: primary.into(),
                port: 5739,
            },
            secondary: SocketAddrPair {
                addr: secondary.into(),
                port: 5739,
            },
            ntl: None,
        },
        participant_slot: slot,
    }
}

fn render(profile: &Pes2009Profile, message: &Message) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    profile.render(message, &mut out);
    out.iter().map(|(id, b)| (id, b.to_vec())).collect()
}

// --- One encoder at a time ---------------------------------------------------

#[test]
fn a_player_record_is_pes6s_with_fifty_six_bytes_more() {
    let body = player_record(&player_info(&profile(24235, "Server"), 10));
    assert_eq!(body.len(), 183);
    assert_eq!(be32(&body, 0), 24235, "profile id at 0");
    assert_eq!(text(&body, 4, 48), "Server", "name at 4");
    assert_eq!(body[105], 0, "division at 105, from 44 points");
    assert_eq!(
        be32(&body, 106),
        10,
        "room at 106, as the replay's in-room copies"
    );
    assert_eq!(be32(&body, 110), 44, "points at 110");
    assert_eq!(
        be16(&body, 114),
        486,
        "rating at 114, which the replay carries"
    );
    assert_eq!(body[171], 0x3c, "the one tail byte the replay sets");
    assert!(body[127..171].iter().chain(&body[172..]).all(|b| *b == 0));
}

#[test]
fn a_room_record_has_eight_slots_and_the_client_version() {
    let body = room_record(&room(vec![
        occupant(24235, true, 0, Some(0)),
        occupant(2645, false, 1, None),
    ]));
    assert_eq!(body.len(), 324);
    assert_eq!(be32(&body, 0), 10, "room id");
    assert_eq!(body[4], 1, "phase, idle");
    assert_eq!(text(&body, 6, 64), "Room Server");
    assert!(
        body[70..135].iter().all(|b| *b == 0),
        "the 65 bytes the replay leaves zero"
    );

    // Slot 0, the owner, participating as slot 0: `profile 01 00 ff 00 00 00`.
    assert_eq!(be32(&body, 135), 24235);
    assert_eq!(&body[139..145], &[1, 0, 0xff, 0, 0, 0]);
    // Slot 1, the joiner at position 1, watching: `profile 00 00 ff 00 01 ff`.
    assert_eq!(be32(&body, 145), 2645);
    assert_eq!(&body[149..155], &[0, 0, 0xff, 0, 1, 0xff]);
    // Slots 2..7 empty, as the replay's: `00000000 00 00 ff 00 00 ff`.
    for i in 2..8 {
        let at = 135 + i * 10;
        assert_eq!(
            &body[at..at + 10],
            &[0, 0, 0, 0, 0, 0, 0xff, 0, 0, 0xff],
            "slot {i}"
        );
    }
    assert_eq!(be16(&body, 215), 0xffff, "no home team");
    assert_eq!(be16(&body, 222), 0xffff, "no away team");
    assert_eq!(&body[235..238], &[0x04, 0x01, 0x03]);
    assert_eq!(text(&body, 307, 17), "1.00.02");
}

#[test]
fn a_peer_record_puts_the_table_before_pes6s_address_block() {
    let body = peer_record_body(&peer(2645, "203.0.113.9", "192.168.1.5", None));
    assert_eq!(body.len(), 851);
    assert_eq!(&body[..4], &[0x00, 0x79, 0x00, 0x0c], "the table at 0");
    assert_eq!(text(&body, 800, 16), "203.0.113.9");
    assert_eq!(be16(&body, 816), 5739);
    assert_eq!(text(&body, 818, 16), "192.168.1.5");
    assert_eq!(be16(&body, 834), 5739);
    assert_eq!(be32(&body, 836), 2645);
    assert_eq!(&body[840..842], &[0, 0]);
    assert_eq!(body[842], 0xff, "not participating");
    assert!(body[843..].iter().all(|b| *b == 0), "eight trailing zeros");
}

#[test]
fn an_arrival_notice_is_four_bytes_longer_in_front() {
    let p = peer(2645, "203.0.113.9", "192.168.1.5", Some(1));
    let notify = peer_notify_body(&p);
    let record = peer_record_body(&p);
    assert_eq!(notify.len(), 847);
    assert_eq!(&notify[..4], &[0; 4]);
    assert_eq!(
        &notify[4..847],
        &record[..843],
        "the same fields, four bytes later"
    );
    assert_eq!(text(&notify, 804, 16), "203.0.113.9");
    assert_eq!(be32(&notify, 840), 2645);
    assert_eq!(notify[846], 1);
}

#[test]
fn the_network_menu_profile_reply_carries_the_id_the_table_and_the_tail() {
    let body = profile_confirm_body(&profile(24235, "Server"));
    assert_eq!(body.len(), 929);
    assert_eq!(be32(&body, 0), 0, "status");
    assert_eq!(be32(&body, 4), 24235, "profile id at 4");
    assert_eq!(&body[8..12], &[0x00, 0x79, 0x00, 0x0c], "the table at 8");
    assert_eq!(&body[808..813], &[0, 0, 0, 0, 8]);
    assert_eq!(be16(&body, 868), 60);
    assert_eq!(be32(&body, 870), 1_000_000);
    assert_eq!(&body[925..929], &[0x01, 0x86, 0xa1, 0x00]);
}

#[test]
fn the_profile_detail_is_pes6s_and_a_tail() {
    let mut p = profile(24235, "Server");
    p.points = 800;
    let body = profile_detail_body(&p);
    assert_eq!(body.len(), 526);
    assert_eq!(be32(&body, 4), 24235, "profile id at 4");
    assert_eq!(text(&body, 8, 48), "Server", "name at 8");
    assert_eq!(body[109], 4, "division at 109, where the replay's 01 is");
    assert_eq!(be32(&body, 110), 800, "points");
    assert_eq!(
        be16(&body, 114),
        486,
        "rating at 114, where the replay's 489 is"
    );
    assert_eq!(
        be16(&body, 412),
        0xffff,
        "an unused recent team, PES6's marker"
    );
    assert_eq!(&body[432..442], &[0x30, 0, 0, 0, 1, 0, 0, 0x0f, 0xe8, 0x4e]);
    assert_eq!(&body[492..502], &[0xff; 10]);
    assert_eq!(text(&body, 510, 16), "1.00.02");
}

#[test]
fn the_profile_list_has_one_slot() {
    let body = pes2009::profile_list_body(&[profile(7, "Solo")]);
    assert_eq!(body.len(), 70);
    assert_eq!(body[4], 0, "slot index");
    assert_eq!(be32(&body, 5), 7, "profile id at 5");
    assert_eq!(text(&body, 9, 48), "Solo", "name at 9");

    let mut elsewhere = profile(8, "Other");
    elsewhere.slot = 1;
    let body = pes2009::profile_list_body(&[elsewhere]);
    assert!(
        body[4..].iter().all(|b| *b == 0),
        "a profile in another slot is not shown"
    );
}

#[test]
fn the_profile_selected_reply_keeps_pes6s_length() {
    let body = pes2009::profile_selected_body("Server");
    assert_eq!(body.len(), 398);
    assert_eq!(text(&body, 4, 48), "Server");
}

#[test]
fn the_match_start_names_the_participants_and_one_byte_each() {
    let body = pes2009::match_start_body(&[2645, 24235]);
    assert_eq!(body.len(), 81);
    assert_eq!(body[0], 2);
    assert_eq!(be32(&body, 1), 2645);
    assert_eq!(be32(&body, 5), 24235);
    assert_eq!(&body[0x41..0x43], &[0x3c, 0x3c]);
    assert_eq!(&body[0x49..0x4b], &[0x02, 0x02]);
    assert!(body[0x43..0x49]
        .iter()
        .chain(&body[0x4b..])
        .all(|b| *b == 0));
}

#[test]
fn participation_is_eight_entries_and_its_reply_eight_bytes() {
    let body = pes2009::participation_status_body(&[
        ParticipationEntry {
            profile: 24235,
            position: 0,
            slot: None,
        },
        ParticipationEntry {
            profile: 2645,
            position: 1,
            slot: Some(0),
        },
    ]);
    assert_eq!(body.len(), 48);
    assert_eq!(&body[4..6], &[0x00, 0xff]);
    assert_eq!(be32(&body, 6), 2645);
    assert_eq!(&body[10..12], &[0x01, 0x00]);
    assert_eq!(
        pes2009::participate_reply_body(true),
        [0, 0, 0, 0, 1, 0, 0, 0]
    );
}

#[test]
fn two_statuses_are_five_bytes() {
    let profile = Pes2009Profile::new();
    let joined = render(
        &profile,
        &Message::RoomJoined {
            room: RoomId(1),
            match_time: None,
        },
    );
    assert_eq!(joined, vec![(ids::ROOM_JOIN_REPLY, vec![0; 5])]);
    let refused = render(
        &profile,
        &Message::Rejected {
            operation: pes_world::command::Operation::JoinRoom,
            reason: pes_world::command::Reject::RoomFull,
        },
    );
    assert_eq!(
        refused,
        vec![(ids::ROOM_JOIN_REPLY, vec![0xff, 0xff, 0xff, 0xff, 0])]
    );
}

#[test]
fn a_lobby_list_of_players_packs_five_records_to_a_packet() {
    let users: Vec<Profile> = (1..=7).map(|i| profile(i, &format!("p{i}"))).collect();
    let packets = render(
        &Pes2009Profile::new(),
        &Message::LobbyUserList {
            users,
            seated: vec![],
        },
    );
    let shape: Vec<(u16, usize)> = packets.iter().map(|(id, b)| (*id, b.len())).collect();
    assert_eq!(
        shape,
        vec![
            (0x4211, 4),
            (0x4212, 5 * 183),
            (0x4212, 2 * 183),
            (0x4213, 4)
        ]
    );
    assert_eq!(
        be32(&packets[1].1, 183),
        2,
        "the second record starts at 183"
    );
}

// --- Every request the replay answers gets an answer here ------------------

/// The requests the one source answers, with a body long enough for PES6's
/// parser where it reads one. Each must produce packets directly or reach the
/// World, never fall to the unhandled seam, and the gate's must reach the gate.
#[test]
fn every_request_the_replay_answers_is_answered() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let gate_calls = Arc::new(AtomicUsize::new(0));
    let seen = gate_calls.clone();
    let profile =
        Pes2009Profile::new().with_gate(Arc::new(move |packet: &Packet, out: &mut PacketBuf| {
            seen.fetch_add(1, Ordering::SeqCst);
            out.push(packet.id + 1, &[]);
            true
        }));
    let requests: Vec<(u16, Vec<u8>)> = vec![
        (0x0003, vec![]),
        (0x0005, vec![]),
        (0x2005, vec![]),
        (0x2006, vec![]),
        (0x2008, vec![]),
        (0x2200, vec![]),
        (0x2300, vec![]),
        (0x3001, vec![]),
        (0x3003, vec![0; 64]),
        (0x3010, vec![]),
        (0x3040, vec![0, 0, 0, 1]),
        (0x3050, vec![]),
        (0x3080, vec![]),
        (0x3100, vec![]),
        (0x3120, vec![]),
        (0x4100, vec![0]),
        (0x4102, vec![0, 0, 0, 1]),
        (0x4200, vec![]),
        (0x4202, vec![1]),
        (0x4210, vec![]),
        (0x4b00, vec![0, 0, 0, 1]),
        (0x4c00, vec![]),
        (0x4300, vec![]),
        (0x4310, vec![0; 150]),
        (0x4320, vec![0, 0, 0, 10]),
        (0x432a, vec![]),
        (0x4360, vec![]),
        (0x4363, vec![1]),
    ];
    for (id, body) in requests {
        let packet = Packet { id, count: 1, body };
        let mut out = PacketBuf::new();
        if profile.handle_directly(&packet, &mut out) {
            assert!(
                !out.is_empty(),
                "{id:#06x} was claimed and answered with nothing"
            );
            continue;
        }
        match profile.parse(ConnId(1), &packet) {
            Parsed::Command(_) | Parsed::Consumed => {}
            other => panic!("{id:#06x} is not answered: {other:?}"),
        }
    }
    assert_eq!(
        gate_calls.load(Ordering::SeqCst),
        4,
        "0x2005, 0x2006, 0x2008 and 0x2200"
    );
}

#[test]
fn the_two_new_ids_are_answered_as_the_replay_answers_them() {
    let profile = Pes2009Profile::new();
    let mut out = PacketBuf::new();
    assert!(profile.handle_directly(
        &Packet {
            id: 0x2300,
            count: 1,
            body: vec![]
        },
        &mut out
    ));
    assert_eq!(
        out.iter().collect::<Vec<_>>(),
        vec![(0x2301, &[0u8, 0, 0, 0, 1, 0x31][..])]
    );
    // `0x4c00` lists the player's room invitations: with none, the replay's
    // two four-byte markers.
    let list = render(&profile, &Message::RoomInvitations(Vec::new()));
    assert_eq!(
        list.iter()
            .map(|(id, b)| (*id, b.len()))
            .collect::<Vec<_>>(),
        vec![(0x4c01, 4), (0x4c03, 4)]
    );
}

#[test]
fn login_is_answered_on_five_bytes_and_authenticates_the_session() {
    let profile = Pes2009Profile::new();
    let packet = Packet {
        id: ids::LOGIN_AUTH,
        count: 1,
        body: vec![7; 64],
    };
    let mut out = PacketBuf::new();
    assert!(profile.handle_directly(&packet, &mut out));
    assert_eq!(
        out.iter().collect::<Vec<_>>(),
        vec![(ids::LOGIN_AUTH_REPLY, &[0u8; 5][..])]
    );
    assert!(matches!(
        profile.side_effect(ConnId(1), &packet),
        Some(Command::Authenticated { .. })
    ));
}

// --- Two players, one room ---------------------------------------------------

fn sessions_lobbies() -> Vec<LobbyConfig> {
    // A PES6 lobby first, so PES 2009's start at id 2 and the lobby byte the
    // client sends has to be moved into PES 2009's range.
    let lobby = |id: u16, title: Title| LobbyConfig {
        id: LobbyId(id),
        name: format!("Lobby {id}"),
        capacity: 100,
        max_rooms: 8,
        type_code: pes2009::LOBBY_TYPE,
        title,
    };
    vec![
        lobby(1, Title::Pes6),
        lobby(2, Title::Pes2009),
        lobby(3, Title::Pes2009),
    ]
}

fn log_in(world: &mut World, conn: ConnId, n: i32) {
    world.apply(Command::Connected {
        conn,
        title: Title::Pes2009,
    });
    world.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n as u32),
            display_name: Name::new(format!("user{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(
            ProfileId(n),
            UserId(n as u32),
            Name::new(format!("player{n}")),
        )],
    });
    world.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n),
    });
}

/// `0x4202`, with the client's own report of its addresses at PES6's offsets.
fn lobby_select(lobby: u8, primary: &str, secondary: &str) -> Vec<u8> {
    let mut body = vec![lobby];
    let mut put = |addr: &str| {
        let mut field = [0u8; 16];
        field[..addr.len()].copy_from_slice(addr.as_bytes());
        body.extend_from_slice(&field);
        body.extend_from_slice(&5739u16.to_be_bytes());
    };
    put(primary);
    put(secondary);
    body
}

fn drive(
    world: &mut World,
    profile: &Pes2009Profile,
    conn: ConnId,
    id: u16,
    body: Vec<u8>,
) -> Vec<Effect> {
    match profile.parse(conn, &Packet { id, count: 1, body }) {
        Parsed::Command(c) => world.apply(c).effects,
        other => panic!("{id:#06x}: {other:?}"),
    }
}

fn sent_to(effects: &[Effect], conn: ConnId) -> Vec<&Message> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send { conn: c, message } if *c == conn => Some(message),
            Effect::Broadcast { conns, message } if conns.contains(&conn) => Some(message),
            _ => None,
        })
        .collect()
}

#[test]
fn two_players_meet_in_a_room_and_are_given_each_others_real_addresses() {
    let mut world = World::new(sessions_lobbies());
    let (host, guest) = (ConnId(1), ConnId(2));
    let host_ip: IpAddr = "203.0.113.10".parse().unwrap();
    let guest_ip: IpAddr = "198.51.100.20".parse().unwrap();
    let host_profile = Pes2009Profile::new()
        .with_source(host_ip)
        .with_lobby_offset(1);
    let guest_profile = Pes2009Profile::new()
        .with_source(guest_ip)
        .with_lobby_offset(1);
    log_in(&mut world, host, 1);
    log_in(&mut world, guest, 2);

    // Both enter the first PES 2009 lobby, reporting only their LAN addresses.
    for (conn, p, lan) in [
        (host, &host_profile, "192.168.0.2"),
        (guest, &guest_profile, "192.168.1.3"),
    ] {
        let effects = drive(
            &mut world,
            p,
            conn,
            ids::LOBBY_SELECT,
            lobby_select(0, lan, lan),
        );
        assert!(
            sent_to(&effects, conn)
                .iter()
                .any(|m| matches!(m, Message::LobbyJoined { lobby, .. } if *lobby == LobbyId(2))),
            "lobby byte 0 is PES 2009's first lobby: {effects:?}",
        );
    }

    // The host creates a room: a 128-byte name, a 16-byte password and six
    // option bytes (READ, `pes2009.exe` 0xd25fe0).
    let mut create = vec![0u8; 150];
    create[..4].copy_from_slice(b"Mine");
    let effects = drive(&mut world, &host_profile, host, ids::ROOM_CREATE, create);
    let room = effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::RoomUpdated(d),
                ..
            }
            | Effect::Broadcast {
                message: Message::RoomUpdated(d),
                ..
            } => Some(d.id),
            _ => None,
        })
        .or_else(|| {
            effects.iter().find_map(|e| match e {
                Effect::Send {
                    message: Message::RoomJoined { room, .. },
                    ..
                } => Some(*room),
                _ => None,
            })
        })
        .expect("a room");

    // The guest joins it.
    let effects = drive(
        &mut world,
        &guest_profile,
        guest,
        ids::ROOM_JOIN,
        room.get().to_be_bytes().to_vec(),
    );
    let to_guest = sent_to(&effects, guest);
    let peers = to_guest
        .iter()
        .find_map(|m| match m {
            Message::PeerAddresses { .. } => Some(*m),
            _ => None,
        })
        .expect("the joiner is sent the room's addresses");

    let packets = render(&guest_profile, peers);
    let shape: Vec<(u16, usize)> = packets.iter().map(|(id, b)| (*id, b.len())).collect();
    assert_eq!(
        shape,
        vec![
            (ids::PEER_ADDR_BEGIN, 4),
            (ids::PEER_ADDR_RECORD, 851),
            (ids::PEER_ADDR_RECORD, 851),
            (ids::PEER_ADDR_END, 4)
        ]
    );
    let records: Vec<(i32, String, String)> = packets[1..3]
        .iter()
        .map(|(_, b)| (be32(b, 836), text(b, 800, 16), text(b, 818, 16)))
        .collect();
    assert!(
        records.contains(&(1, "203.0.113.10".into(), "192.168.0.2".into())),
        "{records:?}"
    );
    assert!(
        records.contains(&(2, "198.51.100.20".into(), "192.168.1.3".into())),
        "{records:?}"
    );

    // The host hears about the guest too.
    assert!(
        sent_to(&effects, host)
            .iter()
            .any(|m| matches!(m, Message::PeerAddresses { peers, .. } if peers.len() == 2)),
        "{effects:?}",
    );

    // And the room, as anyone listing it sees it, holds both.
    let effects = drive(
        &mut world,
        &guest_profile,
        guest,
        ids::ROOM_LIST_GET,
        vec![],
    );
    let list = sent_to(&effects, guest)
        .into_iter()
        .find(|m| matches!(m, Message::RoomList(_)))
        .expect("a room list");
    let packets = render(&guest_profile, list);
    let record = &packets
        .iter()
        .find(|(id, _)| *id == 0x4302)
        .expect("one room")
        .1;
    assert_eq!(record.len(), 324);
    assert_eq!(text(record, 6, 64), "Mine");
    assert_eq!(be32(record, 135), 1, "the host in slot 0");
    assert_eq!(be32(record, 145), 2, "the guest in slot 1");
}

// --- Read from the client, 2026-10-07 -------------------------------------------

fn session_world() -> (World, Pes2009Profile, Pes2009Profile) {
    let mut world = World::new(sessions_lobbies());
    log_in(&mut world, ConnId(1), 1);
    log_in(&mut world, ConnId(2), 2);
    let host = Pes2009Profile::new().with_lobby_offset(1);
    let guest = Pes2009Profile::new().with_lobby_offset(1);
    for (conn, p) in [(ConnId(1), &host), (ConnId(2), &guest)] {
        drive(
            &mut world,
            p,
            conn,
            ids::LOBBY_SELECT,
            lobby_select(0, "192.168.0.2", "192.168.0.2"),
        );
    }
    (world, host, guest)
}

fn create_room(world: &mut World, p: &Pes2009Profile, conn: ConnId, password: &str) -> RoomId {
    let mut create = vec![0u8; 150];
    create[..4].copy_from_slice(b"Mine");
    create[128..128 + password.len()].copy_from_slice(password.as_bytes());
    let effects = drive(world, p, conn, ids::ROOM_CREATE, create);
    effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::RoomUpdated(d),
                ..
            }
            | Effect::Broadcast {
                message: Message::RoomUpdated(d),
                ..
            } => Some(d.id),
            _ => None,
        })
        .expect("a room")
}

/// A finished match as the server stored one on 2026-10-07 (the event log's
/// `MatchCompleted`), trimmed to what these tests read.
const MATCH_JSON: &str = r#"{"match_id":64,"date":1791348665,
  "home":{"profile":9,"name":"Zoran","team":21,"goals":[0,0,0,1,0],
    "progress":{"finish":"Win","rating_before":500,"rating_after":516,"points":3,
      "standing":{"division":12,"season":0,"season_played":2,"season_points":4,"last_change":0}}},
  "away":{"profile":10,"name":"Milan","team":21,"goals":[0,0,0,0,0],
    "progress":{"finish":"Loss","rating_before":500,"rating_after":484,"points":0,
      "standing":{"division":12,"season":0,"season_played":2,"season_points":1,"last_change":0}}},
  "winner":"Home","reason":"Normal","abandoned_by":null,"last_period":"Penalties",
  "duration":1328,"ranked":true,"season":1}"#;

#[test]
fn the_points_table_is_eight_entries_of_twenty_one_bytes_with_the_ratings_after_the_total() {
    let m: pes_world::records::MatchRecord = serde_json::from_str(MATCH_JSON).unwrap();
    let progress = m.home.progress.unwrap();
    let stats = pes_world::records::PlayerStats {
        played: 1,
        won: 1,
        ..Default::default()
    };
    let line = pes_world::standings::ResultLine {
        profile: ProfileId(9),
        side: pes_world::model::Side::Home,
        team: Some(21),
        progress,
        stats,
    };
    let body = pes2009::match_points_body(&[ProfileId(9), ProfileId(10)], &[line]);
    assert_eq!(body.len(), 172);
    assert_eq!(be32(&body, 4), 9);
    assert_eq!(be16(&body, 4 + 10), 516, "rating after");
    assert_eq!(be16(&body, 4 + 12), 500, "rating before");
    assert_eq!(
        be32(&body, 4 + 21),
        10,
        "the second entry starts 21 bytes on"
    );
    let quick = pes2009::quick_points_body(&[ProfileId(9)], &[]);
    assert_eq!(quick.len(), 92);
}

#[test]
fn the_profile_card_from_0x4120_comes_back_in_the_profile_detail() {
    let (mut world, host, _) = session_world();
    // The fixed part, as a retail client sent it (location, team and player
    // chosen on its profile screen), then the comment.
    let mut body = hex("000000000000000000148d00000009000093c00000000000000000");
    body.resize(pes2009::PROFILE_CARD_LEN, 0);
    body.extend_from_slice(b"Hello09\0");
    let effects = drive(
        &mut world,
        &host,
        ConnId(1),
        pes2009::PROFILE_CARD_SET,
        body.clone(),
    );
    let replies: Vec<(u16, Vec<u8>)> = sent_to(&effects, ConnId(1))
        .into_iter()
        .flat_map(|m| render(&host, m))
        .collect();
    assert_eq!(replies, vec![(0x4121, vec![0; 4])]);

    let effects = drive(
        &mut world,
        &host,
        ConnId(1),
        ids::PROFILE_GET,
        1i32.to_be_bytes().to_vec(),
    );
    let detail = sent_to(&effects, ConnId(1))
        .into_iter()
        .flat_map(|m| render(&host, m))
        .find(|(id, _)| *id == 0x4103)
        .expect("a profile detail")
        .1;
    assert_eq!(detail.len(), 526);
    assert_eq!(&detail[422..450], &body[..28]);
    assert_eq!(text(&detail, 138, 256), "Hello09");
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn a_profile_that_set_no_card_shows_the_replays() {
    let detail = pes2009::profile_detail_body(&profile(1, "a"));
    assert_eq!(
        &detail[432..442],
        &[0x30, 0, 0, 0, 1, 0, 0, 0x0f, 0xe8, 0x4e]
    );
}

#[test]
fn both_teams_come_from_the_owners_0x4373_and_goals_keep_their_scorer() {
    let (mut world, host, guest) = session_world();
    let room = create_room(&mut world, &host, ConnId(1), "");
    drive(
        &mut world,
        &guest,
        ConnId(2),
        ids::ROOM_JOIN,
        room.get().to_be_bytes().to_vec(),
    );
    for (conn, p) in [(ConnId(1), &host), (ConnId(2), &guest)] {
        drive(&mut world, p, conn, ids::ROOM_PARTICIPATE_TOGGLE, vec![1]);
    }
    drive(&mut world, &host, ConnId(1), ids::MATCH_START, vec![]);
    let mut sides = vec![0u8; 64];
    sides[..4].copy_from_slice(&1i32.to_be_bytes());
    sides[7] = 1;
    sides[8..12].copy_from_slice(&2i32.to_be_bytes());
    sides[12] = 1;
    sides[15] = 1;
    drive(
        &mut world,
        &host,
        ConnId(1),
        ids::PLAYER_SETTINGS_SET,
        sides,
    );
    drive(
        &mut world,
        &host,
        ConnId(1),
        ids::TEAM_SELECTED,
        vec![0, 0x15, 0, 0x2a],
    );
    drive(
        &mut world,
        &host,
        ConnId(1),
        ids::MATCH_STATE_UPDATE,
        vec![1],
    );
    drive(
        &mut world,
        &host,
        ConnId(1),
        ids::GOAL_SCORED,
        vec![0, 1, 0, 0, 0, 2],
    );
    let ended = match host.parse(
        ConnId(1),
        &Packet {
            id: ids::MATCH_STATE_UPDATE,
            count: 1,
            body: vec![10],
        },
    ) {
        Parsed::Command(c) => world.apply(c),
        other => panic!("{other:?}"),
    };
    let m = ended
        .events
        .iter()
        .find_map(|e| match e {
            pes_world::command::Event::MatchCompleted {
                record: Some(r), ..
            } => Some(r.clone()),
            _ => None,
        })
        .expect("the match is recorded");
    assert!(m.ranked, "a room created without the Friendly Match type");
    assert_eq!((m.home.team, m.away.team), (Some(0x15), Some(0x2a)));
    assert_eq!(m.home.goals.iter().sum::<u8>(), 1);
    let extra = m.extra.as_ref().expect("a room match's extra");
    assert_eq!(extra.scorers.len(), 1);
    assert_eq!(extra.scorers[0].player, ProfileId(2));
    assert!(
        extra.scorers[0].own_goal,
        "a home goal scored by an away footballer"
    );
}

#[test]
fn a_renamed_room_keeps_its_password() {
    let mut body = vec![0u8; 145];
    body[..4].copy_from_slice(b"Room");
    body[128] = 1;
    body[129..133].copy_from_slice(b"pw10");
    assert_eq!(
        pes2009::parse_rename(&body),
        Some(("Room".into(), Some("pw10".into())))
    );
    body[128] = 0;
    assert_eq!(pes2009::parse_rename(&body), Some(("Room".into(), None)));
}

#[test]
fn a_join_refused_for_its_password_is_followed_by_an_answered_exit() {
    let (mut world, host, guest) = session_world();
    let room = create_room(&mut world, &host, ConnId(1), "pw09");
    let mut join = room.get().to_be_bytes().to_vec();
    join.extend_from_slice(b"bad1");
    join.resize(21, 0);
    let effects = drive(&mut world, &guest, ConnId(2), ids::ROOM_JOIN, join);
    let replies: Vec<(u16, Vec<u8>)> = sent_to(&effects, ConnId(2))
        .into_iter()
        .flat_map(|m| render(&guest, m))
        .collect();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].0, ids::ROOM_JOIN_REPLY);
    assert_ne!(&replies[0].1[..4], &[0, 0, 0, 0]);
    let effects = drive(&mut world, &guest, ConnId(2), ids::ROOM_EXIT, vec![]);
    let replies: Vec<(u16, Vec<u8>)> = sent_to(&effects, ConnId(2))
        .into_iter()
        .flat_map(|m| render(&guest, m))
        .collect();
    assert_eq!(replies, vec![(ids::ROOM_EXIT_REPLY, vec![0; 4])]);
}

#[test]
fn an_invitation_by_name_reaches_the_named_players_list() {
    let (mut world, host, guest) = session_world();
    let room = create_room(&mut world, &host, ConnId(1), "");
    let mut invite = b"PLAYER2".to_vec();
    invite.resize(49, 0);
    let effects = drive(
        &mut world,
        &host,
        ConnId(1),
        pes2009::INVITE_BY_NAME,
        invite,
    );
    let replies: Vec<u16> = sent_to(&effects, ConnId(1))
        .into_iter()
        .flat_map(|m| render(&host, m))
        .map(|(id, _)| id)
        .collect();
    assert_eq!(replies, vec![0x4c21, 0x4c22, 0x4c23]);

    let effects = drive(
        &mut world,
        &guest,
        ConnId(2),
        pes2009::MENU_4C00,
        2i32.to_be_bytes().to_vec(),
    );
    let list: Vec<(u16, Vec<u8>)> = sent_to(&effects, ConnId(2))
        .into_iter()
        .flat_map(|m| render(&guest, m))
        .collect();
    assert_eq!(
        list.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![0x4c01, 0x4c02, 0x4c03]
    );
    let entry = &list[1].1;
    assert_eq!(entry.len(), pes2009::INVITATION_LEN);
    assert_eq!(
        be32(entry, 0),
        room.get(),
        "the room the client looks up in its room list"
    );
    assert_eq!(text(entry, 4, 48), "player1");
    assert_eq!(
        be16(entry, 52),
        pes2009::MAIN_SERVER_TAIL,
        "the server, the main service's list tail"
    );
    assert_eq!(
        be32(entry, 54),
        1,
        "the profile the client looks for in the lobby's rooms"
    );
    assert_eq!(
        be16(entry, 58),
        0,
        "the client's own lobby index: PES 2009's first lobby"
    );

    // An unknown name is refused on the same replies.
    let mut unknown = b"nobody".to_vec();
    unknown.resize(49, 0);
    let effects = drive(
        &mut world,
        &host,
        ConnId(1),
        pes2009::INVITE_BY_NAME,
        unknown,
    );
    let replies: Vec<(u16, Vec<u8>)> = sent_to(&effects, ConnId(1))
        .into_iter()
        .flat_map(|m| render(&host, m))
        .collect();
    assert_eq!(
        replies.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![0x4c21, 0x4c23]
    );
    assert_ne!(replies[0].1, vec![0; 4]);
}

#[test]
fn the_match_history_record_is_one_hundred_and_fifty_five_bytes_with_both_names() {
    let m: pes_world::records::MatchRecord = serde_json::from_str(MATCH_JSON).unwrap();
    let record = pes_world::records::PlayerRecord {
        view: pes_world::records::RecordView::MatchResults,
        profile: ProfileId(10),
        name: "Milan".into(),
        stats: Default::default(),
        rank: 0,
        matches: vec![m],
        names: Vec::new(),
    };
    let rows = pes2009::match_result_rows(&record);
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.len(), pes2009::MATCH_RESULT_LEN);
    assert_eq!(
        (be32(row, 4), be32(row, 8)),
        (10, 9),
        "the recording player first"
    );
    assert_eq!(
        (text(row, 12, 48), text(row, 60, 48)),
        ("Milan".into(), "Zoran".into())
    );
    assert_eq!(&row[108..110], &[0, 0b10]);
    assert_eq!(&row[119..124], &[0, 0, 0, 1, 0], "the opponent's goals");
}

fn render_as(profile: &Pes2009Profile, request: u16, message: &Message) -> Vec<(u16, Vec<u8>)> {
    let packet = Packet {
        id: request,
        count: 1,
        body: Vec::new(),
    };
    let park = profile.park(&packet).expect("the request parks itself");
    let mut parked = pes_runtime::Parked::new();
    parked.park(&park.command, park.correlation);
    let correlation = profile.correlation(&parked, message);
    let mut out = PacketBuf::new();
    profile.render_with(correlation, message, &mut out);
    out.iter().map(|(id, b)| (id, b.to_vec())).collect()
}

fn history_of(profile: i32, name: &str) -> pes_world::records::PlayerRecord {
    let m: pes_world::records::MatchRecord = serde_json::from_str(MATCH_JSON).unwrap();
    pes_world::records::PlayerRecord {
        view: pes_world::records::RecordView::MatchResults,
        profile: ProfileId(profile),
        name: name.into(),
        stats: Default::default(),
        rank: 0,
        matches: vec![m],
        names: Vec::new(),
    }
}

#[test]
fn the_ranking_page_is_records_then_a_status_then_the_end_marker() {
    let p = Pes2009Profile::new();
    let mut body = 10u32.to_be_bytes().to_vec();
    body.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0]);
    match p.parse(
        ConnId(1),
        &Packet {
            id: pes2009::RANK_PAGE,
            count: 1,
            body: body.clone(),
        },
    ) {
        Parsed::Command(Command::GetPlayerRecord { profile, .. }) => {
            assert_eq!(profile, ProfileId(10))
        }
        other => panic!("{other:?}"),
    }
    let message = Message::PlayerRecord(Box::new(history_of(10, "Milan")));
    let out = render_as(&p, pes2009::RANK_PAGE, &message);
    assert_eq!(
        out.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![0x4e22, 0x4e21, 0x4e23]
    );
    let row = &out[0].1;
    assert_eq!(row.len(), pes2009::RANK_PAGE_RECORD_LEN);
    assert_eq!(be32(row, 4), 10, "the asked player first");
    assert_eq!(be32(row, 8), 9);
    assert_eq!(text(row, 36, 48), "Milan");
    assert_eq!(text(row, 84, 48), "Zoran");
    let teams = 4 + 32 + 8 * 48;
    assert_eq!((be16(row, teams), be16(row, teams + 2)), (21, 21));
    assert_eq!(row[teams + 5], 0b10, "the opponent's side bit");
    assert_eq!(
        &row[teams + 12..teams + 22],
        &[0, 0, 0, 0, 0, 0, 0, 0, 1, 0]
    );
    assert_eq!(&row[532..535], &[1, 1, 0]);
    assert_eq!(out[1].1, vec![0; 4], "status zero");
    assert!(out[2].1.is_empty());
    // The same record answers the match list on its own request.
    let list = render_as(&p, ids::MATCH_RESULTS_GET, &message);
    assert_eq!(list.first().map(|(id, _)| *id), Some(0x3071));
}

#[test]
fn the_message_poll_counts_the_unread_inbox() {
    let p = Pes2009Profile::new();
    match p.parse(
        ConnId(1),
        &Packet {
            id: pes2009::MESSAGE_POLL,
            count: 1,
            body: Vec::new(),
        },
    ) {
        Parsed::Command(Command::ListMail { folder, .. }) => {
            assert_eq!(folder, pes_world::model::MailFolder::Inbox)
        }
        other => panic!("{other:?}"),
    }
    let mail = |read| pes_world::model::Mail {
        id: pes_world::ids::MailId(1),
        from: ProfileId(9),
        from_name: pes_world::model::Name::new("Zoran"),
        to: ProfileId(10),
        to_name: pes_world::model::Name::new("Milan"),
        subject: "hi".into(),
        body: "hello".into(),
        sent_at: 0,
        read,
    };
    let message = Message::MailList {
        folder: pes_world::model::MailFolder::Inbox,
        mails: vec![mail(false), mail(true), mail(false)],
    };
    let out = render_as(&p, pes2009::MESSAGE_POLL, &message);
    assert_eq!(out, vec![(0x43f1, 2u32.to_be_bytes().to_vec())]);
    // The inbox list on its own request is still the list.
    let list = render_as(&p, ids::INBOX_GET, &message);
    assert!(list.iter().all(|(id, _)| *id != 0x43f1), "{list:?}");
}

#[test]
fn a_quick_match_pairing_is_answered_with_pes_2009s_records() {
    let p2009 = Pes2009Profile::new();
    let criteria = vec![1, 0, 1, 0, 1, 0];
    match p2009.parse(
        ConnId(1),
        &Packet {
            id: ids::QUICK_GAME_SEARCH,
            count: 1,
            body: criteria.clone(),
        },
    ) {
        Parsed::Command(_) => {}
        other => panic!("{other:?}"),
    }
    let ack = render(&p2009, &Message::QuickMatchSearching);
    assert_eq!(ack.len(), 1);
    assert_eq!(ack[0].1.len(), pes2009::QUICK_SEARCH_REPLY_LEN);
    assert_eq!(&ack[0].1[4..10], &criteria[..]);

    let addresses = PeerAddresses {
        primary: SocketAddrPair {
            addr: "203.0.113.9".into(),
            port: 5739,
        },
        secondary: SocketAddrPair {
            addr: "192.168.0.9".into(),
            port: 5739,
        },
        ntl: None,
    };
    let found = pes2009::quick_found_body(&addresses);
    assert_eq!(found.len(), 40);
    assert_eq!(text(&found, 4, 16), "203.0.113.9");
    let record = pes2009::quick_record_body(true, &profile(10, "Milan"), &addresses, 5739);
    assert_eq!(record.len(), pes2009::QUICK_RECORD_LEN);
    assert_eq!(be32(&record, 5), 10);
    assert_eq!(text(&record, 9, 48), "Milan");
    assert_eq!(text(&record, 350, 16), "203.0.113.9");
    assert_eq!(pes2009::quick_table_body().len(), 804);
}

#[test]
fn the_login_carries_the_cd_key_at_ninety() {
    let mut plain = vec![0u8; 144];
    plain[0] = b'1';
    plain[82..90].copy_from_slice(b"PC  1.00");
    plain[90..110].copy_from_slice(b"ABCDE12345ABCDE12345");
    pes_proto::crypt::LoginCipher::pes6()
        .unwrap()
        .encrypt(&mut plain)
        .unwrap();
    assert_eq!(
        pes2009::login_cd_key(&plain).as_deref(),
        Some("ABCDE12345ABCDE12345")
    );
    assert_eq!(pes2009::login_cd_key(&[0u8; 40]), None);
}

#[test]
fn the_lobby_list_carries_at_most_ten_lobbies() {
    let lobbies: Vec<_> = (0..12u16)
        .map(|i| pes_world::model::LobbySummary {
            id: LobbyId(i + 1),
            name: format!("L{i}"),
            occupants: 0,
            capacity: 100,
            type_code: 0x1f,
        })
        .collect();
    let packets = render(&Pes2009Profile::new(), &Message::LobbyList(lobbies));
    assert_eq!(be16(&packets[0].1, 0), 10);
}

#[test]
fn a_quick_match_goal_carries_its_scorer_as_a_room_goal_does() {
    let p2009 = Pes2009Profile::new();
    let body = vec![0, 1, 0, 0, 0, 10];
    match p2009.parse(
        ConnId(1),
        &Packet {
            id: ids::QUICK_MATCH_GOAL,
            count: 1,
            body,
        },
    ) {
        Parsed::Command(Command::ReportQuickMatch {
            report:
                pes_world::command::QuickMatchReport::GoalBy {
                    side,
                    player,
                    own_goal,
                },
            ..
        }) => {
            assert_eq!(side, pes_world::model::Side::Home);
            assert_eq!(player, ProfileId(10));
            assert!(own_goal, "scored by the away side's footballer");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_friendly_match_rooms_match_is_recorded_unranked() {
    let (mut world, host, guest) = session_world();
    // A Friendly Match room's `0x4310`, its option bytes as a retail client
    // sent them (OBSERVED 2026-10-07).
    let mut create = vec![0u8; 150];
    create[..4].copy_from_slice(b"Mine");
    create[144..150].copy_from_slice(&[0, 3, 0, 4, 0, 1]);
    let room = drive(&mut world, &host, ConnId(1), ids::ROOM_CREATE, create)
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::RoomUpdated(d),
                ..
            }
            | Effect::Broadcast {
                message: Message::RoomUpdated(d),
                ..
            } => Some(d.id),
            _ => None,
        })
        .expect("a room");
    drive(
        &mut world,
        &guest,
        ConnId(2),
        ids::ROOM_JOIN,
        room.get().to_be_bytes().to_vec(),
    );
    for (conn, p) in [(ConnId(1), &host), (ConnId(2), &guest)] {
        drive(&mut world, p, conn, ids::ROOM_PARTICIPATE_TOGGLE, vec![1]);
    }
    drive(&mut world, &host, ConnId(1), ids::MATCH_START, vec![]);
    let mut sides = vec![0u8; 64];
    sides[..4].copy_from_slice(&1i32.to_be_bytes());
    sides[7] = 1;
    sides[8..12].copy_from_slice(&2i32.to_be_bytes());
    sides[12] = 1;
    sides[15] = 1;
    drive(
        &mut world,
        &host,
        ConnId(1),
        ids::PLAYER_SETTINGS_SET,
        sides,
    );
    drive(
        &mut world,
        &host,
        ConnId(1),
        ids::MATCH_STATE_UPDATE,
        vec![1],
    );
    drive(
        &mut world,
        &host,
        ConnId(1),
        ids::GOAL_SCORED,
        vec![0, 0, 0, 0, 0, 1],
    );
    let ended = match host.parse(
        ConnId(1),
        &Packet {
            id: ids::MATCH_STATE_UPDATE,
            count: 1,
            body: vec![10],
        },
    ) {
        Parsed::Command(c) => world.apply(c),
        other => panic!("{other:?}"),
    };
    let m = ended
        .events
        .iter()
        .find_map(|e| match e {
            pes_world::command::Event::MatchCompleted {
                record: Some(r), ..
            } => Some(r.clone()),
            _ => None,
        })
        .expect("the match is recorded");
    assert!(!m.ranked);
    assert_eq!(m.home.goals.iter().sum::<u8>(), 1);
}

#[test]
fn the_quick_matchs_lag_out_is_the_link_lost_report_answered_on_0x60c6() {
    // READ: 0x60c5 (sender 0xd12390) carries one u32 and its answer is 0x60c6
    // (parser 0xd1b690, a status).
    let profile = Pes2009Profile::new();
    match profile.parse(
        ConnId(1),
        &Packet {
            id: pes2009::QUICK_LAG_OUT,
            count: 1,
            body: 7i32.to_be_bytes().to_vec(),
        },
    ) {
        Parsed::Command(Command::ReportQuickMatch {
            conn,
            report: pes_world::command::QuickMatchReport::LinkLost,
        }) => assert_eq!(conn, ConnId(1)),
        other => panic!("{other:?}"),
    }
    let reply = render(
        &profile,
        &Message::QuickMatchReported(pes_world::command::QuickMatchReport::LinkLost),
    );
    assert_eq!(reply, vec![(0x60c6, vec![0, 0, 0, 0])]);
    // The other reports keep PES6's answers.
    let team = render(
        &profile,
        &Message::QuickMatchReported(pes_world::command::QuickMatchReport::Ready { state: 1 }),
    );
    assert_eq!(team, vec![(ids::QUICK_MATCH_READY + 1, vec![0, 0, 0, 0])]);
}

#[test]
fn requests_the_client_has_no_reply_case_for_are_taken_without_one() {
    let profile = Pes2009Profile::new();
    for id in [
        pes2009::ROOM_STATE_43C1,
        pes2009::QUICK_ACK_60C7,
        pes2009::QUICK_PEER_REPORT,
        pes2009::QUICK_6180,
    ] {
        let parsed = profile.parse(
            ConnId(1),
            &Packet {
                id,
                count: 1,
                body: vec![0, 0, 0, 0],
            },
        );
        assert!(matches!(parsed, Parsed::Consumed), "{id:#06x}: {parsed:?}");
    }
}

#[test]
fn the_quick_matchs_0x6101_is_answered_on_the_status_the_client_reads() {
    let profile = Pes2009Profile::new();
    let mut out = PacketBuf::new();
    assert!(profile.handle_directly(
        &Packet {
            id: pes2009::QUICK_6101,
            count: 1,
            body: vec![0, 0, 0, 1],
        },
        &mut out
    ));
    assert_eq!(
        out.iter().collect::<Vec<_>>(),
        vec![(0x6103, &[0u8, 0, 0, 0][..])]
    );
}
