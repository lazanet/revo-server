//! `Command::RelayToRoom` reaches the other occupants of the sender's room
//! and nobody else.

use pes_world::command::{Effect, Message};
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, LobbyConfig, World};

const TITLE: pes_proto::Title = pes_proto::Title::Pes2009;

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby 1".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: 0x1f,
        title: TITLE,
    }])
}

fn player(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n));
    w.apply(Command::Connected { conn, title: TITLE });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n),
            display_name: Name::new(format!("user{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(
            ProfileId(n as i32),
            UserId(n),
            Name::new(format!("p{n}")),
        )],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

fn recipients(effects: &[Effect]) -> Vec<ConnId> {
    effects
        .iter()
        .flat_map(|e| match e {
            Effect::Broadcast {
                conns,
                message: Message::RoomRelayed { .. },
            } => conns.clone(),
            Effect::Send {
                conn,
                message: Message::RoomRelayed { .. },
            } => vec![*conn],
            _ => vec![],
        })
        .collect()
}

#[test]
fn only_the_other_occupants_of_the_senders_room_receive_a_relay() {
    let mut w = world();
    let (a, b, outsider) = (player(&mut w, 1), player(&mut w, 2), player(&mut w, 3));
    let rooms = w.apply(Command::CreateRoom {
        conn: a,
        name: "R".into(),
        password: None,
        capacity: None,
    });
    let room = rooms
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::RoomJoined { room, .. },
                ..
            } => Some(*room),
            _ => None,
        })
        .expect("the creator is told its room");
    w.apply(Command::JoinRoom {
        conn: b,
        room,
        password: None,
    });

    let out = w.apply(Command::RelayToRoom {
        conn: a,
        channel: 0x4410,
        body: vec![1, 2, 3],
    });
    assert_eq!(recipients(&out.effects), vec![b]);
    assert!(out.effects.iter().any(|e| matches!(
        e,
        Effect::Broadcast { message: Message::RoomRelayed { channel: 0x4410, body }, .. }
            if body == &[1, 2, 3]
    )));

    let out = w.apply(Command::RelayToRoom {
        conn: outsider,
        channel: 0x4410,
        body: vec![9],
    });
    assert!(recipients(&out.effects).is_empty());
}
