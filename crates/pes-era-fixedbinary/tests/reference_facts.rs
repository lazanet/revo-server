//! Layouts and behaviour taken from `docs/pes5-pes6-reference-facts.md`.
//!
//! Every fact these tests hold the code to is inferred, not what a client
//! reads. Where a captured session covers the same bytes, the test checks the
//! capture as well, because a capture outranks a reading of source.

use pes_era_fixedbinary::profile_pes2009::Pes2009Profile;
use pes_era_fixedbinary::profile_pes5::Pes5Profile;
use pes_era_fixedbinary::{ids, Pes6Profile};
use pes_proto::{Packet, Title};
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Effect, Message, ReadyState, SideAssignment};
use pes_world::ids::{LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Participation, Profile, RelayPolicy, Side};
use pes_world::world::{LobbyConfig, LOBBY_TYPE_DEFAULT};
use pes_world::{Command, ConnId, World};

#[path = "support/mod.rs"]
mod support;

const CONN: ConnId = ConnId(1);

fn hex(s: &str) -> Vec<u8> {
    let s: String = s.split_whitespace().collect();
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).expect("hex"))
        .collect()
}

fn parse<P: TitleProfile>(profile: &P, id: u16, body: &[u8]) -> Option<Command> {
    match profile.parse(CONN, &Packet::new(id, 1, body.to_vec())) {
        Parsed::Command(c) => Some(c),
        _ => None,
    }
}

fn render<P: TitleProfile>(profile: &P, message: &Message) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    profile.render(message, &mut out);
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

/// A captured request, by label, from a corpus session.
fn captured_request(file: &str, label: &str) -> Option<Vec<u8>> {
    let text = support::capture(file)?;
    for line in text.lines() {
        let v: serde_json::Value = serde_json::from_str(line).expect("valid corpus line");
        if v["label"] == label {
            return Some(hex(v["request"]["body"].as_str().expect("request body")));
        }
    }
    panic!("no request labelled {label:?} in {file}");
}

fn lobby_of(command: Option<Command>) -> Option<LobbyId> {
    match command? {
        Command::JoinLobbyReportingAddresses { lobby, .. } => Some(lobby),
        _ => None,
    }
}

// --- Lobby select counts from zero (section 6) ------------------------------

/// A `0x4202` body naming `position`, with room for both address pairs.
fn lobby_select(position: u8) -> Vec<u8> {
    let mut body = vec![0u8; 39];
    body[0] = position;
    body[1..10].copy_from_slice(b"127.0.0.1");
    body[19..28].copy_from_slice(b"127.0.0.1");
    body
}

#[test]
fn the_first_lobby_is_byte_zero_on_every_fixed_binary_title() {
    assert_eq!(
        lobby_of(parse(
            &Pes6Profile::new(),
            ids::LOBBY_SELECT,
            &lobby_select(0)
        )),
        Some(LobbyId(1))
    );
    assert_eq!(
        lobby_of(parse(
            &Pes5Profile::new(),
            ids::LOBBY_SELECT,
            &lobby_select(0)
        )),
        Some(LobbyId(1))
    );
    assert_eq!(
        lobby_of(parse(
            &Pes2009Profile::new(),
            ids::LOBBY_SELECT,
            &lobby_select(0)
        )),
        Some(LobbyId(1))
    );
}

#[test]
fn a_title_whose_lobbies_start_later_is_offset_by_its_first_id() {
    // PES6's lobbies are the World's 5 to 8 when another title's four come first.
    let six = Pes6Profile::new().with_lobby_offset(4);
    assert_eq!(
        lobby_of(parse(&six, ids::LOBBY_SELECT, &lobby_select(0))),
        Some(LobbyId(5))
    );
    assert_eq!(
        lobby_of(parse(&six, ids::LOBBY_SELECT, &lobby_select(3))),
        Some(LobbyId(8))
    );
    let nine = Pes2009Profile::new().with_lobby_offset(4);
    assert_eq!(
        lobby_of(parse(&nine, ids::LOBBY_SELECT, &lobby_select(2))),
        Some(LobbyId(7))
    );
}

#[test]
fn the_captured_pes6_selection_names_the_first_lobby() {
    // Both players of the captured PES6 session send a zero and the captured
    // server seats them in its first lobby (observed).
    for label in ["A: select lobby", "B: select lobby"] {
        let Some(body) = captured_request("captured-fb-match.jsonl", label) else {
            return;
        };
        assert_eq!(body[0], 0, "{label}");
        assert_eq!(
            lobby_of(parse(&Pes6Profile::new(), ids::LOBBY_SELECT, &body)),
            Some(LobbyId(1)),
            "{label}"
        );
    }
}

// --- A World to drive --------------------------------------------------------

fn world_for(title: Title) -> World {
    World::new(vec![LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: LOBBY_TYPE_DEFAULT,
        title,
    }])
}

fn player(n: i32) -> Profile {
    Profile::new(
        ProfileId(n),
        UserId(n as u32),
        Name::new(format!("player{n}")),
    )
}

/// Log `n` in on `title`, select its profile and seat it in the lobby.
fn arrive(world: &mut World, title: Title, n: i32) -> ConnId {
    let conn = ConnId(n as u64);
    world.apply(Command::Connected { conn, title });
    world.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n as u32),
            display_name: Name::new(format!("user{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![player(n)],
    });
    world.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n),
    });
    world.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

/// Every message one connection receives from `effects`, in order.
fn to(effects: &[Effect], conn: ConnId) -> Vec<Message> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send { conn: c, message } if *c == conn => Some(message.clone()),
            Effect::Broadcast { conns, message } if conns.contains(&conn) => Some(message.clone()),
            _ => None,
        })
        .collect()
}

/// The packet ids one connection receives from `effects`, rendered by `profile`.
fn wire_ids<P: TitleProfile>(profile: &P, effects: &[Effect], conn: ConnId) -> Vec<u16> {
    to(effects, conn)
        .iter()
        .flat_map(|m| render(profile, m))
        .map(|(id, _)| id)
        .collect()
}

fn create_room(world: &mut World, conn: ConnId) -> (Vec<Effect>, RoomId) {
    let out = world.apply(Command::CreateRoom {
        conn,
        name: "Room".into(),
        password: None,
        capacity: None,
    });
    let room = to(&out.effects, conn)
        .iter()
        .find_map(|m| match m {
            Message::RoomJoined { room, .. } => Some(*room),
            _ => None,
        })
        .expect("room created");
    (out.effects, room)
}

fn captured_response(file: &str, label: &str, id: &str) -> Option<Vec<u8>> {
    let text = support::capture(file)?;
    for line in text.lines() {
        let v: serde_json::Value = serde_json::from_str(line).expect("valid corpus line");
        if v["label"] == label {
            for r in v["responses"].as_array().expect("responses") {
                if r["id"] == id {
                    return Some(hex(r["body"].as_str().expect("body")));
                }
            }
        }
    }
    panic!("no {id} for {label:?} in {file}");
}

// --- Room exit and lobby presence (sections 5.9 and 7) ----------------------

#[test]
fn leaving_a_room_is_answered_on_0x432b_in_both_dialects() {
    let left = Message::RoomLeft { room: RoomId(3) };
    assert_eq!(
        render(&Pes6Profile::new(), &left),
        vec![(0x432b, vec![0; 4])]
    );
    assert_eq!(
        render(&Pes5Profile::new(), &left),
        vec![(0x432b, vec![0; 4])]
    );
    assert_eq!(
        render(&Pes2009Profile::new(), &left),
        vec![(0x432b, vec![0; 4])]
    );
}

#[test]
fn the_last_one_out_closes_the_room_on_0x4305() {
    let mut w = world_for(Title::Pes6);
    let host = arrive(&mut w, Title::Pes6, 1);
    let watcher = arrive(&mut w, Title::Pes6, 2);
    let (_, room) = create_room(&mut w, host);

    let out = w.apply(Command::LeaveRoom { conn: host });
    let six = Pes6Profile::new();
    // The leaver is answered; the lobby is shown the emptied room, then told
    // it is gone.
    let host_ids = wire_ids(&six, &out.effects, host);
    assert!(host_ids.contains(&0x432b), "{host_ids:x?}");
    let watcher_ids = wire_ids(&six, &out.effects, watcher);
    let closed = watcher_ids
        .iter()
        .position(|id| *id == 0x4305)
        .expect("0x4305");
    let updated = watcher_ids
        .iter()
        .position(|id| *id == 0x4306)
        .expect("0x4306");
    assert!(updated < closed, "{watcher_ids:x?}");
    assert!(watcher_ids.contains(&0x4222), "{watcher_ids:x?}");
    let body = to(&out.effects, watcher)
        .iter()
        .flat_map(|m| render(&six, m))
        .find(|(id, _)| *id == 0x4305)
        .unwrap()
        .1;
    assert_eq!(body, room.get().to_be_bytes());
}

#[test]
fn a_room_with_someone_left_in_it_is_not_closed() {
    let mut w = world_for(Title::Pes6);
    let host = arrive(&mut w, Title::Pes6, 1);
    let guest = arrive(&mut w, Title::Pes6, 2);
    let (_, room) = create_room(&mut w, host);
    w.apply(Command::JoinRoom {
        conn: guest,
        room,
        password: None,
    });
    let out = w.apply(Command::LeaveRoom { conn: guest });
    assert!(!wire_ids(&Pes6Profile::new(), &out.effects, host).contains(&0x4305));
}

/// The captured PES6 session's first player: profile 1, 1234 points.
fn captured_pes6_player() -> Profile {
    Profile {
        points: 1234,
        ..Profile::new(ProfileId(1), UserId(1), Name::new("TestPlayer"))
    }
}

#[test]
fn the_arrival_record_is_the_captured_pes6_one() {
    let Some(want) = captured_response("captured-fb-match.jsonl", "A: select lobby", "0x4220")
    else {
        return;
    };
    let got = render(
        &Pes6Profile::new(),
        &Message::LobbyOccupantArrived {
            profile: captured_pes6_player(),
        },
    );
    assert_eq!(got, vec![(0x4220, want)]);
}

#[test]
fn a_seated_player_record_is_the_captured_pes6_one() {
    // After creating room 3.
    let Some(want) = captured_response("captured-fb-match.jsonl", "A: create room", "0x4222")
    else {
        return;
    };
    let moved = Message::LobbyOccupantMoved {
        profile: captured_pes6_player(),
        room: RoomId(3),
        seated: true,
    };
    assert_eq!(render(&Pes6Profile::new(), &moved), vec![(0x4222, want)]);
}

#[test]
fn a_pes6_player_back_in_the_lobby_is_in_room_zero() {
    let moved = Message::LobbyOccupantMoved {
        profile: player(4),
        room: RoomId(3),
        seated: false,
    };
    let got = render(&Pes6Profile::new(), &moved);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, 0x4222);
    assert_eq!(&got[0].1[106..110], &[0, 0, 0, 0]);
}

#[test]
fn a_departure_is_the_profile_id_on_0x4221() {
    let left = Message::LobbyOccupantLeft {
        profile: ProfileId(7),
    };
    assert_eq!(
        render(&Pes6Profile::new(), &left),
        vec![(0x4221, vec![0, 0, 0, 7])]
    );
    assert_eq!(
        render(&Pes5Profile::new(), &left),
        vec![(0x4221, vec![0, 0, 0, 7])]
    );
}

#[test]
fn the_pes5_departure_is_the_captured_one() {
    let Some(want) = captured_response("five/session-match.jsonl", "B: match exit", "0x4221")
    else {
        return;
    };
    let left = Message::LobbyOccupantLeft {
        profile: ProfileId(1),
    };
    assert_eq!(render(&Pes5Profile::new(), &left), vec![(0x4221, want)]);
}

#[test]
fn the_pes5_seating_records_are_the_captured_ones() {
    let test_player = Profile::new(ProfileId(1), UserId(1), Name::new("TestPlayer"));
    // Seated in room 2 on creating it, then back in the lobby with the room
    // just left still named.
    for (label, seated) in [("A: create room", true), ("B: match exit", false)] {
        let Some(want) = captured_response("five/session-match.jsonl", label, "0x4222") else {
            return;
        };
        let moved = Message::LobbyOccupantMoved {
            profile: test_player.clone(),
            room: RoomId(2),
            seated,
        };
        assert_eq!(
            render(&Pes5Profile::new(), &moved),
            vec![(0x4222, want)],
            "{label}"
        );
    }
}

#[test]
fn a_user_list_names_the_room_a_seated_player_is_in() {
    let list = Message::LobbyUserList {
        users: vec![player(1), player(2)],
        seated: vec![(ProfileId(2), RoomId(9))],
    };
    let six = render(&Pes6Profile::new(), &list);
    let rows: Vec<&Vec<u8>> = six
        .iter()
        .filter(|(id, _)| *id == 0x4212)
        .map(|(_, b)| b)
        .collect();
    assert_eq!(&rows[0][106..110], &[0, 0, 0, 0]);
    assert_eq!(&rows[1][106..110], &[0, 0, 0, 9]);

    let five = render(&Pes5Profile::new(), &list);
    let rows: Vec<&Vec<u8>> = five
        .iter()
        .filter(|(id, _)| *id == 0x4212)
        .map(|(_, b)| b)
        .collect();
    assert_eq!(rows[0][20], 0);
    assert_eq!((rows[1][20], &rows[1][21..25]), (1, &[0u8, 0, 0, 9][..]));
}

#[test]
fn creating_and_leaving_a_room_keeps_the_whole_lobby_s_records_current() {
    let mut w = world_for(Title::Pes6);
    let host = arrive(&mut w, Title::Pes6, 1);
    let watcher = arrive(&mut w, Title::Pes6, 2);
    let (effects, room) = create_room(&mut w, host);
    for conn in [host, watcher] {
        let seated = to(&effects, conn).iter().any(
            |m| matches!(m, Message::LobbyOccupantMoved { room: r, seated: true, .. } if *r == room),
        );
        assert!(seated, "{conn:?}");
    }
    // As captured: the room record, the creator's answer, then the seating
    // (`0x4306`, `0x4311`, `0x4222`).
    let host_msgs = to(&effects, host);
    let record = host_msgs
        .iter()
        .position(|m| matches!(m, Message::RoomUpdated(_)))
        .unwrap();
    let moved = host_msgs
        .iter()
        .position(|m| matches!(m, Message::LobbyOccupantMoved { .. }))
        .unwrap();
    let joined = host_msgs
        .iter()
        .position(|m| matches!(m, Message::RoomJoined { .. }))
        .unwrap();
    assert!(record < joined && joined < moved);

    let out = w.apply(Command::LeaveRoom { conn: host });
    for conn in [host, watcher] {
        let back = to(&out.effects, conn)
            .iter()
            .any(|m| matches!(m, Message::LobbyOccupantMoved { seated: false, .. }));
        assert!(back, "{conn:?}");
    }
}

#[test]
fn founding_a_group_shows_the_lobby_the_founder_s_new_record() {
    let mut w = world_for(Title::Pes6);
    let founder = arrive(&mut w, Title::Pes6, 1);
    let watcher = arrive(&mut w, Title::Pes6, 2);
    let out = w.apply(Command::CreateGroup {
        conn: founder,
        name: "Playmakers".into(),
    });
    let effects = out.effects;
    for conn in [founder, watcher] {
        let record = to(&effects, conn)
            .into_iter()
            .find_map(|m| match m {
                Message::LobbyOccupantMoved { profile, .. } => Some(profile),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{conn:?} was not shown the record"));
        let six = render(
            &Pes6Profile::new(),
            &Message::LobbyOccupantMoved {
                profile: record,
                room: RoomId(0),
                seated: false,
            },
        );
        let body = &six[0].1;
        assert_ne!(&body[52..56], &[0, 0, 0, 0], "group id");
        assert_eq!(&body[56..66], b"Playmakers");
        assert_eq!(
            body[104], 2,
            "a leader is written as a member who may invite"
        );
    }
    // Leaving takes it off again.
    let out = w.apply(Command::DisbandGroup { conn: founder });
    let cleared = to(&out.effects, watcher).into_iter().any(
        |m| matches!(m, Message::LobbyOccupantMoved { profile, .. } if profile.group.is_none()),
    );
    assert!(cleared);
}

#[test]
fn a_key_value_lobby_is_not_sent_seating_records() {
    let mut w = world_for(Title::Pes2013);
    let host = arrive(&mut w, Title::Pes2013, 1);
    let (effects, _) = create_room(&mut w, host);
    assert!(!to(&effects, host)
        .iter()
        .any(|m| matches!(m, Message::LobbyOccupantMoved { .. })));
}

// --- The match flow in a PES6 room (section 7) -------------------------------

/// A PES6 room with a host and a guest in it, neither taking part yet.
fn pes6_room() -> (World, ConnId, ConnId, RoomId) {
    let mut w = world_for(Title::Pes6);
    let host = arrive(&mut w, Title::Pes6, 1);
    let guest = arrive(&mut w, Title::Pes6, 2);
    let (_, room) = create_room(&mut w, host);
    w.apply(Command::JoinRoom {
        conn: guest,
        room,
        password: None,
    });
    (w, host, guest, room)
}

fn take_part(w: &mut World, conn: ConnId) -> Vec<Effect> {
    w.apply(Command::SetParticipation {
        conn,
        participation: Participation::Playing,
    })
    .effects
}

fn wire<P: TitleProfile>(profile: &P, effects: &[Effect], conn: ConnId) -> Vec<(u16, Vec<u8>)> {
    to(effects, conn)
        .iter()
        .flat_map(|m| render(profile, m))
        .collect()
}

fn phase_of(effects: &[Effect], conn: ConnId) -> Option<u8> {
    wire(&Pes6Profile::new(), effects, conn)
        .into_iter()
        .rfind(|(id, _)| *id == 0x4306)
        .map(|(_, body)| body[4])
}

#[test]
fn sides_are_answered_on_0x436a_before_the_room_hears_them() {
    let (mut w, host, guest, _) = pes6_room();
    let body = pes_era_fixedbinary::side_assignment_body(&[
        SideAssignment {
            profile: ProfileId(1),
            side: Side::Home,
            leader: false,
        },
        SideAssignment {
            profile: ProfileId(2),
            side: Side::Away,
            leader: false,
        },
    ]);
    let command = parse(&Pes6Profile::new(), ids::PLAYER_SETTINGS_SET, &body).map(|c| match c {
        Command::AssignSides { slots, request, .. } => Command::AssignSides {
            conn: host,
            slots,
            request,
        },
        other => other,
    });
    let out = w.apply(command.expect("parses"));
    let ids: Vec<u16> = wire(&Pes6Profile::new(), &out.effects, host)
        .iter()
        .map(|(id, _)| *id)
        .collect();
    // The captured PES6 session answers the sender in this order.
    assert_eq!(ids, vec![0x436a, 0x436b, 0x4306]);
    assert!(!wire(&Pes6Profile::new(), &out.effects, guest)
        .iter()
        .any(|(id, _)| *id == 0x436a));
    if let Some(want) = captured_response("captured-fb-match.jsonl", "A: player settings", "0x436a")
    {
        assert_eq!(
            render(&Pes6Profile::new(), &Message::SidesAcknowledged),
            vec![(0x436a, want)]
        );
    }
}

#[test]
fn game_settings_are_answered_on_0x436d_before_the_room_hears_them() {
    let (mut w, host, guest, _) = pes6_room();
    let out = w.apply(Command::SetGameSettings {
        conn: host,
        settings: vec![1, 2, 3],
    });
    // Then the room record, after a settings change (inferred).
    let ids = |conn| {
        wire(&Pes6Profile::new(), &out.effects, conn)
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(host), vec![0x436d, 0x436e, 0x4306]);
    assert_eq!(ids(guest), vec![0x436e, 0x4306]);
    let relayed = wire(&Pes6Profile::new(), &out.effects, guest)
        .into_iter()
        .find(|(id, _)| *id == 0x436e);
    assert_eq!(relayed, Some((0x436e, vec![1, 2, 3])));
}

#[test]
fn a_refused_side_or_setting_is_answered_on_the_sender_s_own_id() {
    use pes_world::command::{Operation, Reject};
    for (operation, id) in [
        (Operation::AssignSides, 0x436a),
        (Operation::SetGameSettings, 0x436d),
    ] {
        let refused = Message::Rejected {
            operation,
            reason: Reject::NotInRoom,
        };
        assert_eq!(
            render(&Pes6Profile::new(), &refused),
            vec![(id, vec![0xff; 4])],
            "{operation:?}"
        );
    }
}

#[test]
fn spectating_is_answered_on_0x4367_and_leaves_participation_alone() {
    let (mut w, host, guest, _) = pes6_room();
    take_part(&mut w, guest);
    let command = parse(&Pes6Profile::new(), ids::ROOM_SPECTATOR_TOGGLE, &[1]).expect("parses");
    assert!(matches!(command, Command::Spectate { .. }));
    let out = w.apply(Command::Spectate {
        conn: guest,
        watch: true,
    });
    assert_eq!(
        wire(&Pes6Profile::new(), &out.effects, guest),
        vec![(0x4367, vec![0; 4])]
    );
    assert!(to(&out.effects, host).is_empty(), "nobody else is told");

    // The guest is still the room's first participant, and now also flagged
    // as a spectator in the room record.
    let listed = w.apply(Command::ListRooms { conn: host });
    let room = to(&listed.effects, host)
        .into_iter()
        .find_map(|m| match m {
            Message::RoomList(rooms) => rooms.into_iter().next(),
            _ => None,
        })
        .expect("a room");
    let guest_slot = room
        .occupants
        .iter()
        .find(|o| o.profile == ProfileId(2))
        .unwrap();
    assert_eq!(guest_slot.participant_slot, Some(0));
    assert!(guest_slot.spectator);
    let host_slot = room
        .occupants
        .iter()
        .find(|o| o.profile == ProfileId(1))
        .unwrap();
    assert!(
        !host_slot.spectator,
        "the captured room record shows 0 for a player who never asked"
    );
}

#[test]
fn the_ready_notice_carries_the_request_byte_unchanged() {
    for code in [0u8, 1, 3, 4] {
        let msg = Message::ReadyChanged {
            profile: ProfileId(9),
            ready: code == 1,
            code,
        };
        assert_eq!(
            render(&Pes6Profile::new(), &msg),
            vec![(0x4371, vec![0, 0, 0, 9, code])]
        );
    }
}

#[test]
fn the_participation_answer_carries_the_slot_or_ff() {
    let (mut w, host, guest, _) = pes6_room();
    let first = take_part(&mut w, guest);
    let second = take_part(&mut w, host);
    let answer = |effects: &[Effect], conn| {
        wire(&Pes6Profile::new(), effects, conn)
            .into_iter()
            .find(|(id, _)| *id == 0x4364)
            .unwrap()
            .1
    };
    // Slots follow the order players took part in, not room order
    // (inferred): the guest took
    // part first and keeps slot 0, the host gets 1.
    assert_eq!(answer(&first, guest), vec![0, 0, 0, 0, 1, 0]);
    assert_eq!(answer(&second, host), vec![0, 0, 0, 0, 1, 1]);
    let out = w.apply(Command::SetParticipation {
        conn: guest,
        participation: Participation::Spectating,
    });
    assert_eq!(answer(&out.effects, guest), vec![0, 0, 0, 0, 0, 0xff]);
}

#[test]
fn every_occupant_is_listed_in_0x4365_with_its_position() {
    let (mut w, host, guest, _) = pes6_room();
    let out = take_part(&mut w, guest);
    for conn in [host, guest] {
        let status = wire(&Pes6Profile::new(), &out, conn)
            .into_iter()
            .find(|(id, _)| *id == 0x4365)
            .expect("0x4365 to every occupant")
            .1;
        assert_eq!(
            status,
            hex("00000001 00 ff  00000002 01 00  00000000 00 ff  00000000 00 ff"),
            "host at 0 watching, guest at 1 in slot 0, then empty entries"
        );
    }
    // Sent to the room before the requester is answered.
    let ids: Vec<u16> = wire(&Pes6Profile::new(), &out, guest)
        .iter()
        .map(|(id, _)| *id)
        .collect();
    let status = ids.iter().position(|id| *id == 0x4365).unwrap();
    let answer = ids.iter().position(|id| *id == 0x4364).unwrap();
    assert!(status < answer, "{ids:x?}");
}

#[test]
fn a_room_steps_through_the_pre_match_screens_as_everyone_readies() {
    let (mut w, host, guest, _) = pes6_room();
    take_part(&mut w, host);
    take_part(&mut w, guest);
    // Readies before the start leave the room idle and count for nothing.
    let early = w.apply(Command::SetReady {
        conn: host,
        state: ReadyState::Ready,
    });
    assert_eq!(phase_of(&early.effects, host), Some(1));

    let started = w.apply(Command::StartMatch { conn: host });
    assert_eq!(phase_of(&started.effects, host), Some(2), "side selection");

    for phase in 3..=7u8 {
        if phase == 5 {
            // Team selection ends only once both teams are chosen, which a
            // real client does before its ready (observed, two PES6 clients).
            w.apply(Command::SelectTeam {
                conn: host,
                team: 1,
            });
            w.apply(Command::SelectTeam {
                conn: guest,
                team: 2,
            });
        }
        let one = w.apply(Command::SetReady {
            conn: host,
            state: ReadyState::Ready,
        });
        assert!(
            !wire(&Pes6Profile::new(), &one.effects, host)
                .iter()
                .any(|(id, _)| *id == 0x4344),
            "one participant of two is not everyone"
        );
        let both = w.apply(Command::SetReady {
            conn: guest,
            state: ReadyState::Ready,
        });
        for conn in [host, guest] {
            let advanced: Vec<(u16, Vec<u8>)> = wire(&Pes6Profile::new(), &both.effects, conn)
                .into_iter()
                .filter(|(id, _)| *id == 0x4344)
                .collect();
            assert_eq!(advanced, vec![(0x4344, vec![phase])], "to every occupant");
        }
        assert_eq!(phase_of(&both.effects, host), Some(phase));
    }

    // Past the formation screen, a ready no longer moves the room.
    for conn in [host, guest] {
        let out = w.apply(Command::SetReady {
            conn,
            state: ReadyState::Ready,
        });
        assert!(!wire(&Pes6Profile::new(), &out.effects, host)
            .iter()
            .any(|(id, _)| *id == 0x4344));
    }
}

#[test]
fn a_withdrawn_ready_holds_the_room_on_its_screen() {
    let (mut w, host, guest, _) = pes6_room();
    take_part(&mut w, host);
    take_part(&mut w, guest);
    w.apply(Command::StartMatch { conn: host });
    w.apply(Command::SetReady {
        conn: host,
        state: ReadyState::Ready,
    });
    w.apply(Command::SetReady {
        conn: host,
        state: ReadyState::NotReady,
    });
    let out = w.apply(Command::SetReady {
        conn: guest,
        state: ReadyState::Ready,
    });
    assert!(!wire(&Pes6Profile::new(), &out.effects, host)
        .iter()
        .any(|(id, _)| *id == 0x4344));
    assert_eq!(phase_of(&out.effects, host), Some(2));
}

#[test]
fn the_captured_start_puts_the_room_at_side_selection() {
    let Some(captured) = captured_response("captured-fb-match.jsonl", "A: start match", "0x4306")
    else {
        return;
    };
    assert_eq!(captured[4], pes_era_fixedbinary::ROOM_PHASE_SIDE_SELECT);
}

// --- The 0x4384 points table (section 4) -------------------------------------

/// Play a PES6 match to a 1-0 home win and come back to the menu.
fn played_match() -> (World, ConnId, ConnId, Vec<Effect>) {
    let (mut w, host, guest, _) = pes6_room();
    take_part(&mut w, host);
    take_part(&mut w, guest);
    w.apply(Command::StartMatch { conn: host });
    w.apply(Command::ReportMatchState {
        conn: host,
        playing: true,
        state: 1,
    });
    w.apply(Command::ReportGoal {
        conn: host,
        side: Side::Home,
    });
    let out = w.apply(Command::EndMatch { conn: host });
    (w, host, guest, out.effects)
}

fn points_table(effects: &[Effect], conn: ConnId) -> Vec<u8> {
    let tables: Vec<Vec<u8>> = wire(&Pes6Profile::new(), effects, conn)
        .into_iter()
        .filter(|(id, _)| *id == 0x4384)
        .map(|(_, body)| body)
        .collect();
    assert_eq!(tables.len(), 1, "one table");
    tables.into_iter().next().unwrap()
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

fn i32_at(b: &[u8], at: usize) -> i32 {
    i32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

#[test]
fn coming_back_to_the_menu_is_answered_with_the_points_table() {
    let (_, host, _, effects) = played_match();
    let table = points_table(&effects, host);
    assert_eq!(table.len(), 112);
    assert_eq!(&table[..4], &[0, 0, 0, 0]);

    // Participants in slot order: the host sits first.
    assert_eq!(i32_at(&table, 4), 1);
    assert_eq!(i32_at(&table, 4 + 22), 2);
    // The winner's points on the profile's own scale: one win from nothing
    // is 467, all of it added. Totals are after the match.
    assert_eq!(u16_at(&table, 8), 467);
    assert_eq!(i32_at(&table, 10), 467);
    assert_eq!(&table[14..22], &[0; 8], "the four unnamed fields");
    let (after, before) = (u16_at(&table, 22), u16_at(&table, 24));
    assert!(after > before, "winner {before} -> {after}");
    // A first match raises the loser's points too: the formula's fading
    // term dominates a record of one match (27 from nothing).
    assert_eq!(u16_at(&table, 8 + 22), 27);
    assert!(
        u16_at(&table, 22 + 22) < u16_at(&table, 24 + 22),
        "loser's rating fell"
    );
    // Two unused entries and the zero group block.
    assert!(table[4 + 44..].iter().all(|b| *b == 0));
}

#[test]
fn every_occupant_coming_back_gets_the_same_table_and_the_match_is_recorded_once() {
    let (mut w, host, guest, effects) = played_match();
    let first = points_table(&effects, host);
    let again = w.apply(Command::EndMatch { conn: guest });
    assert_eq!(points_table(&again.effects, guest), first);
    assert!(again.events.is_empty(), "{:?}", again.events);
}

#[test]
fn an_unused_entry_is_twenty_two_zero_bytes() {
    let body = pes_era_fixedbinary::match_points_body(&[ProfileId(5)], &[]);
    assert_eq!(body.len(), 112);
    assert_eq!(
        i32_at(&body, 4),
        5,
        "a participant with nothing recorded is its id"
    );
    assert!(body[8..].iter().all(|b| *b == 0));
}

// --- Chat scopes (sections 5.4 and 7) ----------------------------------------

/// A `0x4400` body: scope, four bytes to echo, a target profile, the text.
fn chat_request(scope: u16, opaque: [u8; 4], target: i32, text: &str) -> Vec<u8> {
    let mut body = scope.to_be_bytes().to_vec();
    body.extend_from_slice(&opaque);
    body.extend_from_slice(&target.to_be_bytes());
    body.extend_from_slice(text.as_bytes());
    body.push(0);
    body
}

const OPAQUE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];

#[test]
fn pes6_routes_a_chat_line_by_its_scope() {
    use pes_world::command::ChatRoute;
    let six = Pes6Profile::new();
    let route = |scope: u16| match parse(&six, ids::CHAT, &chat_request(scope, OPAQUE, 7, "hi")) {
        Some(Command::ScopedChat { route, echo, .. }) => {
            let [a, b] = scope.to_be_bytes();
            assert_eq!(echo, [a, b, 0xff, 0xff, 0xff, 0xff]);
            Some(route)
        }
        Some(Command::Chat { .. }) => None,
        other => panic!("{scope:#06x}: {other:?}"),
    };
    assert_eq!(route(0x0001), Some(ChatRoute::Lobby));
    assert_eq!(route(0x0108), Some(ChatRoute::Room));
    assert_eq!(route(0x0105), Some(ChatRoute::Room), "match chat");
    assert_eq!(route(0x0107), Some(ChatRoute::Room), "stadium chat");
    assert_eq!(route(0x0002), Some(ChatRoute::Private(ProfileId(7))));
    // The other inferred channels: group, team, private typed in a room. None of them is a lobby line.
    assert_eq!(route(0x0004), Some(ChatRoute::Group));
    assert_eq!(route(0x0109), Some(ChatRoute::Team));
    assert_eq!(route(0x0102), Some(ChatRoute::Private(ProfileId(7))));
}

#[test]
fn a_room_line_reaches_the_room_and_echoes_its_scope() {
    let (mut w, host, guest, _) = pes6_room();
    let watcher = arrive(&mut w, Title::Pes6, 3);
    let command = parse(
        &Pes6Profile::new(),
        ids::CHAT,
        &chat_request(0x0108, [1, 2, 3, 4], 0, "gl"),
    )
    .map(|c| match c {
        Command::ScopedChat {
            route, echo, text, ..
        } => Command::ScopedChat {
            conn: host,
            route,
            echo,
            text,
        },
        other => other,
    })
    .expect("parses");
    let out = w.apply(command);
    for conn in [host, guest] {
        let lines: Vec<Vec<u8>> = wire(&Pes6Profile::new(), &out.effects, conn)
            .into_iter()
            .filter(|(id, _)| *id == 0x4402)
            .map(|(_, b)| b)
            .collect();
        assert_eq!(lines.len(), 1, "{conn:?}");
        assert_eq!(
            &lines[0][..6],
            &[0x01, 0x08, 1, 2, 3, 4],
            "scope and request bytes 2..6"
        );
        assert_eq!(i32_at(&lines[0], 6), 1, "sender");
    }
    assert!(
        to(&out.effects, watcher).is_empty(),
        "the lobby outside the room hears nothing"
    );
}

#[test]
fn a_private_line_reaches_its_target_and_the_sender_only() {
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    let c = arrive(&mut w, Title::Pes6, 3);
    let out = w.apply(Command::ScopedChat {
        conn: a,
        route: pes_world::command::ChatRoute::Private(ProfileId(2)),
        echo: [0, 2, 0xff, 0xff, 0xff, 0xff],
        text: "psst".into(),
    });
    for conn in [a, b] {
        let line = wire(&Pes6Profile::new(), &out.effects, conn);
        assert_eq!(line.len(), 1, "{conn:?}");
        assert_eq!(&line[0].1[..6], &[0, 2, 0xff, 0xff, 0xff, 0xff]);
    }
    assert!(to(&out.effects, c).is_empty());
}

#[test]
fn a_line_nothing_requested_is_lobby_chat_with_zeros() {
    let chat = Message::ChatPosted(pes_world::model::ChatMessage {
        from: ProfileId(0),
        from_name: Name::new("SYSTEM"),
        text: "hello".into(),
        echo: None,
    });
    assert_eq!(
        &render(&Pes6Profile::new(), &chat)[0].1[..6],
        &[0, 1, 0, 0, 0, 0]
    );
    assert_eq!(
        &render(&Pes5Profile::new(), &chat)[0].1[..5],
        &[0, 0, 0, 0, 0]
    );
}

#[test]
fn pes5_echoes_the_first_scope_byte_and_the_request_bytes() {
    let five = Pes5Profile::new();
    let Some(Command::ScopedChat { route, echo, .. }) = parse(
        &five,
        ids::CHAT,
        &chat_request(0x0102, [9, 8, 7, 6], 0, "room"),
    ) else {
        panic!("a PES5 room line parses");
    };
    assert_eq!(route, pes_world::command::ChatRoute::Room);
    let chat = Message::ChatPosted(pes_world::model::ChatMessage {
        from: ProfileId(1),
        from_name: Name::new("A"),
        text: "room".into(),
        echo: Some(echo),
    });
    assert_eq!(&render(&five, &chat)[0].1[..5], &[1, 9, 8, 7, 6]);
}

// --- PES5 records (section 5) --------------------------------------------------

use pes_era_fixedbinary::pes5;

/// A PES5 profile with every counter the records carry set apart.
fn pes5_player() -> Profile {
    let mut p = Profile::new(ProfileId(0x0102_0304), UserId(1), Name::new("Alpha"));
    p.points = 500;
    p.play_seconds = 3600;
    p.games = 9;
    p.disconnects = 2;
    p.favourite_player = 77;
    p.stats.won = 5;
    p.stats.lost = 3;
    p.stats.drawn = 1;
    p.stats.win_streak = 2;
    p.stats.best_win_streak = 4;
    p.stats.goals_for = 12;
    p.stats.goals_against = 8;
    p
}

#[test]
fn the_pes5_profile_list_is_three_thirty_two_byte_records() {
    let got = render(
        &Pes5Profile::new(),
        &Message::ProfileList(vec![pes5_player()]),
    );
    assert_eq!(got.len(), 1);
    let (id, body) = &got[0];
    assert_eq!(*id, 0x3012);
    assert_eq!(body.len(), 100);
    assert_eq!(&body[..4], &[0; 4]);
    let r = &body[4..36];
    assert_eq!(r[0], 0, "slot");
    assert_eq!(i32_at(r, 1), 0x0102_0304);
    assert_eq!(&r[5..10], b"Alpha");
    assert_eq!(i32_at(r, 21), 3600, "play time");
    // Points on the inferred scale, from the record: five wins, a draw
    // and three losses.
    let shown = pes5_player().fixed_points();
    assert_eq!(
        r[25],
        pes_world::model::division_of(shown),
        "division from the points shown"
    );
    assert_eq!(i32_at(r, 26), shown as i32);
    assert_eq!(u16_at(r, 30), 9, "games");
    // The empty slots are their index and zeros.
    assert_eq!(body[36], 1);
    assert!(body[37..68].iter().all(|b| *b == 0));
    assert_eq!(body[68], 2);
}

#[test]
fn the_pes5_profile_detail_record_is_fifty_seven_bytes() {
    let r = pes5::profile_detail_record(&pes5_player());
    assert_eq!(r.len(), 57);
    assert_eq!(i32_at(&r, 0), 0x0102_0304);
    assert_eq!(&r[4..9], b"Alpha");
    let shown = pes5_player().fixed_points();
    assert_eq!(r[20], pes_world::model::division_of(shown));
    assert_eq!(i32_at(&r, 21), shown as i32);
    let counters: Vec<u16> = (0..7).map(|i| u16_at(&r, 25 + 2 * i)).collect();
    assert_eq!(
        counters,
        vec![9, 5, 3, 1, 2, 4, 2],
        "games, wins, losses, draws, streaks, disconnects"
    );
    assert_eq!(u16_at(&r, 39), 0);
    assert_eq!(u16_at(&r, 41), 12, "goals scored");
    assert_eq!(u16_at(&r, 43), 0);
    assert_eq!(u16_at(&r, 45), 8, "goals conceded");
    assert_eq!(u16_at(&r, 47), 0, "favourite team");
    assert_eq!(i32_at(&r, 49), 77, "favourite player");
    assert_eq!(i32_at(&r, 53), 0, "rank");
}

#[test]
fn a_pes5_lobby_profile_confirmation_is_0x4101_then_0x4103() {
    let five = Pes5Profile::new();
    assert!(matches!(
        parse(&five, ids::PROFILE_SELECT_LOBBY, &[1, 0, 0]),
        Some(Command::SelectProfileSlot { slot: 1, .. })
    ));
    assert!(matches!(
        parse(&five, ids::PROFILE_GET, &[0, 0, 0, 9]),
        Some(Command::GetProfileDetail {
            profile: ProfileId(9),
            ..
        })
    ));
    let got = render(
        &five,
        &Message::LobbyProfileSelected(Box::new(pes5_player())),
    );
    assert_eq!(
        got.iter().map(|(id, b)| (*id, b.len())).collect::<Vec<_>>(),
        vec![(0x4101, 41), (0x4103, 61)]
    );
    // PES6's first 41 bytes (inferred); PES6's own record runs on to 96
    // (READ, `0xb6a240`), PES5's parser is not read.
    let six = render(
        &Pes6Profile::new(),
        &Message::LobbyProfileSelected(Box::new(pes5_player())),
    );
    assert_eq!(got[0].1[..], six[0].1[..41]);
    assert_eq!(
        &got[1].1[4..],
        &pes5::profile_detail_record(&pes5_player())[..]
    );
}

#[test]
fn an_unknown_pes5_profile_is_an_empty_0x4103() {
    use pes_world::command::{Operation, Reject};
    let refused = Message::Rejected {
        operation: Operation::GetProfileDetail,
        reason: Reject::NoSuchRoom,
    };
    assert_eq!(
        render(&Pes5Profile::new(), &refused),
        vec![(0x4103, vec![])]
    );
}

#[test]
fn the_pes5_challenge_notice_is_the_captured_one() {
    let Some(want) = captured_response(
        "five/session-match.jsonl",
        "A: push: challenge notice",
        "0x4322",
    ) else {
        return;
    };
    let challenger = Profile {
        points: 500,
        ..Profile::new(ProfileId(2), UserId(2), Name::new("SecondGuy"))
    };
    let notice = Message::ChallengeReceived {
        challenger: Box::new(challenger),
        ping: 5,
    };
    assert_eq!(render(&Pes5Profile::new(), &notice), vec![(0x4322, want)]);
}

#[test]
fn both_dialects_ask_the_world_for_match_history() {
    let request = Packet::new(ids::MATCH_RESULTS_GET, 1, vec![0, 0, 0, 1]);
    let mut out = PacketBuf::new();
    assert!(!Pes5Profile::new().handle_directly(&request, &mut out));
    assert!(matches!(
        parse(&Pes5Profile::new(), ids::MATCH_RESULTS_GET, &[0, 0, 0, 1]),
        Some(Command::GetPlayerRecord {
            profile: ProfileId(1),
            ..
        })
    ));
    let mut out = PacketBuf::new();
    // An empty run is the recorded session's own choice and not evidence the
    // field does not exist; see `crate::login::FIXED`. This dialect asks the World instead,
    // the same as PES5.
    assert!(!Pes6Profile::new().handle_directly(&request, &mut out));
    assert!(matches!(
        parse(&Pes6Profile::new(), ids::MATCH_RESULTS_GET, &[0, 0, 0, 1]),
        Some(Command::GetPlayerRecord {
            profile: ProfileId(1),
            ..
        })
    ));
}

fn side(profile: i32, name: &str, team: Option<u16>, goals: u8) -> pes_world::records::MatchSide {
    pes_world::records::MatchSide {
        profile: ProfileId(profile),
        name: name.into(),
        team,
        goals: [goals, 0, 0, 0, 0],
        progress: None,
    }
}

fn played(
    id: u64,
    date: i64,
    home: pes_world::records::MatchSide,
    away: pes_world::records::MatchSide,
) -> pes_world::records::MatchRecord {
    pes_world::records::MatchRecord {
        match_id: pes_world::ids::MatchId(id),
        date,
        home,
        away,
        winner: None,
        reason: pes_world::command::MatchEndReason::Normal,
        abandoned_by: None,
        last_period: pes_world::model::Period::SecondHalf,
        duration: 0,
        started_at: 0,
        extras: Vec::new(),
        ranked: true,
        coop: None,
        season: 0,
        extra: None,
    }
}

#[test]
fn the_pes5_match_history_is_forty_six_byte_records_oldest_first() {
    let record = pes_world::records::PlayerRecord {
        view: pes_world::records::RecordView::MatchResults,
        profile: ProfileId(1),
        name: "Alpha".into(),
        stats: Default::default(),
        rank: 0,
        // Newest first, as the World lists them.
        matches: vec![
            played(
                2,
                1_000_000_000,
                side(3, "Charlie", None, 0),
                side(1, "Alpha", Some(22), 1),
            ),
            played(
                1,
                0,
                side(1, "Alpha", Some(11), 2),
                side(2, "Bravo", Some(33), 1),
            ),
        ],
        names: Vec::new(),
    };
    let got = render(
        &Pes5Profile::new(),
        &Message::PlayerRecord(Box::new(record)),
    );
    assert_eq!(got.len(), 1);
    let (id, body) = &got[0];
    assert_eq!(*id, 0x3072);
    assert_eq!(body.len(), 4 + 2 * 46);
    let first = &body[4..50];
    assert_eq!(first[0], 0);
    assert_eq!(&first[1..20], b"1970/01/01 00:00:00");
    assert_eq!(&first[20..25], b"Bravo");
    assert_eq!(i32_at(first, 36), 2);
    assert_eq!((first[40], first[41]), (2, 1), "own goals first");
    assert_eq!((u16_at(first, 42), u16_at(first, 44)), (11, 33));
    let second = &body[50..96];
    assert_eq!(&second[1..20], b"2001/09/09 01:46:40");
    assert_eq!(&second[20..27], b"Charlie");
    assert_eq!((second[40], second[41]), (1, 0));
    assert_eq!(
        (u16_at(second, 42), u16_at(second, 44)),
        (22, 0xffff),
        "no team reported"
    );
}

#[test]
fn the_pes6_match_history_is_the_client_s_own_341_byte_record() {
    // Layout read from a real PES6 client's `0x3072` parser (`0xb76fd0`); see
    // `pes6_match_result_rows`'s doc comment for the field-by-field addresses
    // and what in it is chosen rather than observed.
    let record = pes_world::records::PlayerRecord {
        view: pes_world::records::RecordView::MatchResults,
        profile: ProfileId(1),
        name: "Alpha".into(),
        stats: Default::default(),
        rank: 0,
        matches: vec![played(
            1,
            1_000,
            side(1, "Alpha", Some(11), 2),
            side(2, "Bravo", Some(33), 1),
        )],
        names: Vec::new(),
    };
    let got = render(
        &Pes6Profile::new(),
        &Message::PlayerRecord(Box::new(record)),
    );
    assert_eq!(
        got.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![0x3071, 0x3072, 0x3073]
    );
    let row = &got[1].1;
    assert_eq!(row.len(), pes_era_fixedbinary::PES6_MATCH_RESULT_LEN);
    assert_eq!(i32_at(row, 0), 1_000, "match date");
    assert_eq!(i32_at(row, 4), 1, "this player's own profile id");
    assert_eq!(i32_at(row, 8), 2, "the opponent's profile id");
    assert_eq!(&row[20..25], b"Alpha");
    assert_eq!(&row[68..73], b"Bravo");
    // The client places a name by bit 1 of this byte (side), not by slot.
    let sides: Vec<u8> = (0..4).map(|i| (row[212 + i] >> 1) & 1).collect();
    assert_eq!(
        sides,
        vec![0, 1, 0, 0],
        "own player on side 0, opponent on side 1"
    );
    assert_eq!(
        i32_at(row, 12),
        0,
        "unused slots have id 0, which every reader skips"
    );
    assert_eq!((u16_at(row, 216), u16_at(row, 218)), (11, 33));
    assert_eq!(&row[220..225], [2, 0, 0, 0, 0], "own goals by period");
    assert_eq!(&row[225..230], [1, 0, 0, 0, 0], "opponent goals by period");
}

fn pes5_room(occupants: &[i32], minutes: u8) -> pes_world::model::RoomDetail {
    pes_world::model::RoomDetail {
        id: RoomId(2),
        name: "TestRoom".into(),
        locked: false,
        occupants: occupants
            .iter()
            .enumerate()
            .map(|(i, p)| pes_world::model::RoomOccupant {
                profile: ProfileId(*p),
                is_owner: i == 0,
                is_match_starter: false,
                side: None,
                spectator: false,
                position: i as u8,
                participant_slot: None,
            })
            .collect(),
        match_state: pes_world::model::MatchState {
            home_team: Some(11),
            away_team: Some(22),
            ..Default::default()
        },
        match_minutes: minutes,
        client_options: Vec::new(),
    }
}

#[test]
fn the_pes5_room_records_are_the_captured_ones() {
    // A room list entry is 87 bytes like the room record.
    if let Some(want) = captured_response("five/session-match.jsonl", "B: get room list", "0x4302")
    {
        let got = render(
            &Pes5Profile::new(),
            &Message::RoomList(vec![pes5_room(&[1], 5)]),
        );
        assert_eq!(got[1], (0x4302, want));
    }
    // Every slot's team is zero, even after both teams were picked.
    if let Some(want) = captured_response("five/session-match.jsonl", "B: match exit", "0x4306") {
        let got = render(
            &Pes5Profile::new(),
            &Message::RoomUpdated(pes5_room(&[2], 45)),
        );
        assert_eq!(got, vec![(0x4306, want)]);
    }
}

#[test]
fn a_pes5_room_name_the_lobby_has_is_refused_with_ff_ff_ff_10() {
    let mut w = world_for(Title::Pes5);
    let a = arrive(&mut w, Title::Pes5, 1);
    let b = arrive(&mut w, Title::Pes5, 2);
    create_room(&mut w, a);
    let out = w.apply(Command::CreateRoom {
        conn: b,
        name: "Room".into(),
        password: None,
        capacity: None,
    });
    assert_eq!(
        wire(&Pes5Profile::new(), &out.effects, b),
        vec![(0x4311, vec![0xff, 0xff, 0xff, 0x10])]
    );

    // PES6's sources disagree on refusing it, so PES6 still accepts one.
    let mut w = world_for(Title::Pes6);
    let a = arrive(&mut w, Title::Pes6, 1);
    let b = arrive(&mut w, Title::Pes6, 2);
    create_room(&mut w, a);
    let out = w.apply(Command::CreateRoom {
        conn: b,
        name: "Room".into(),
        password: None,
        capacity: None,
    });
    assert!(to(&out.effects, b)
        .iter()
        .any(|m| matches!(m, Message::RoomJoined { .. })));
}

#[test]
fn a_pes5_owner_is_told_who_left_by_name() {
    let Some(want) = captured_response("five/session-match.jsonl", "B: match exit", "0x4331")
    else {
        return;
    };
    let left = Message::RoomOccupantLeft {
        profile: ProfileId(1),
        name: Name::new("TestPlayer"),
        room_name: "TestRoom".into(),
    };
    assert_eq!(render(&Pes5Profile::new(), &left), vec![(0x4331, want)]);
}

#[test]
fn a_refused_or_withdrawn_challenge_is_not_reported_as_somebody_leaving() {
    let mut w = world_for(Title::Pes5);
    let owner = arrive(&mut w, Title::Pes5, 1);
    let challenger = arrive(&mut w, Title::Pes5, 2);
    let (_, room) = create_room(&mut w, owner);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 1,
        password: None,
    });
    let refused = w.apply(Command::RespondToChallenge {
        conn: owner,
        accept: false,
    });
    assert!(!to(&refused.effects, owner)
        .iter()
        .any(|m| matches!(m, Message::RoomOccupantLeft { .. })));
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 1,
        password: None,
    });
    let withdrawn = w.apply(Command::CancelChallenge { conn: challenger });
    assert!(!to(&withdrawn.effects, owner)
        .iter()
        .any(|m| matches!(m, Message::RoomOccupantLeft { .. })));
}

// --- The room record the lobby is shown (sections 5.6 and 7) -----------------

#[test]
fn the_creator_and_the_host_are_shown_the_room_as_captured() {
    // Profiles 1 and 4, as in the captured PES6 session, whose room is 3.
    let mut w = world_for(Title::Pes6);
    let host = arrive(&mut w, Title::Pes6, 1);
    let guest = arrive(&mut w, Title::Pes6, 4);
    let created = w.apply(Command::CreateRoom {
        conn: host,
        name: "TestRoom".into(),
        password: None,
        capacity: None,
    });
    let room_record = |effects: &[Effect], conn| {
        to(effects, conn).into_iter().find_map(|m| match m {
            Message::RoomUpdated(mut detail) => {
                detail.id = RoomId(3);
                render(&Pes6Profile::new(), &Message::RoomUpdated(detail))
                    .into_iter()
                    .next()
            }
            _ => None,
        })
    };
    let shown = room_record(&created.effects, host).expect("the creator is shown its room");
    if let Some(want) = captured_response("captured-fb-match.jsonl", "A: create room", "0x4306") {
        assert_eq!(shown, (0x4306, want));
    }

    let joined = w.apply(Command::JoinRoom {
        conn: guest,
        room: RoomId(1),
        password: None,
    });
    // The announcement that follows the request finds the lobby already told.
    let again = w.apply(Command::AnnounceRoom {
        conn: guest,
        at_ms: 1,
    });
    assert!(
        room_record(&again.effects, guest).is_none(),
        "the room record was sent twice"
    );
    let to_guest = room_record(&joined.effects, guest).expect("the joiner is shown the room");
    let to_host = room_record(&joined.effects, host).expect("the host is shown the room again");
    assert_eq!(to_guest, to_host);
    if let Some(want) = captured_response("captured-fb-match.jsonl", "B: join room", "0x4306") {
        assert_eq!(to_guest, (0x4306, want));
    }
}
