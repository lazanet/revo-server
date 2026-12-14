//! PES 2009's room behaviour where it differs from PES6's: room options the
//! creator sent come back in the room's record, a participation toggle sends
//! no address records, and a hangup closes the connection.

use pes_world::command::{Effect, Message};
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, LobbyConfig, Outcome, World};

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

fn messages(outcome: &Outcome) -> Vec<Message> {
    outcome
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send { message, .. } | Effect::Broadcast { message, .. } => {
                Some(message.clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_room_keeps_the_options_its_creator_sent() {
    let mut w = world();
    let a = player(&mut w, 1);
    let out = w.apply(Command::Batch(vec![
        Command::CreateRoom {
            conn: a,
            name: "R".into(),
            password: None,
            capacity: None,
        },
        Command::SetRoomOptions {
            conn: a,
            options: vec![0, 2, 0, 2, 0, 0],
            friendly: false,
        },
        Command::RequestPeerAddresses { conn: a },
    ]));
    let sent = messages(&out);
    assert!(
        sent.iter().any(
            |m| matches!(m, Message::RoomUpdated(d) if d.client_options == vec![0, 2, 0, 2, 0, 0])
        ),
        "{sent:?}"
    );
    assert!(
        sent.iter()
            .any(|m| matches!(m, Message::PeerAddresses { .. })),
        "{sent:?}"
    );
}

#[test]
fn a_participation_toggle_sends_no_address_records() {
    let mut w = world();
    let a = player(&mut w, 1);
    let b = player(&mut w, 2);
    w.apply(Command::CreateRoom {
        conn: a,
        name: "R".into(),
        password: None,
        capacity: None,
    });
    let room = match messages(&w.apply(Command::ListRooms { conn: b }))
        .into_iter()
        .find_map(|m| match m {
            Message::RoomList(rooms) => rooms.first().map(|r| r.id),
            _ => None,
        }) {
        Some(room) => room,
        None => panic!("no room listed"),
    };
    w.apply(Command::JoinRoom {
        conn: b,
        room,
        password: None,
    });
    let out = w.apply(Command::SetParticipation {
        conn: b,
        participation: pes_world::model::Participation::Playing,
    });
    assert!(!messages(&out)
        .iter()
        .any(|m| matches!(m, Message::PeerAddresses { .. })));
}

#[test]
fn a_hangup_closes_the_connection() {
    let mut w = world();
    let a = player(&mut w, 1);
    let out = w.apply(Command::Hangup { conn: a });
    assert!(out
        .effects
        .iter()
        .any(|e| matches!(e, Effect::Disconnect { conn } if *conn == a)));
}
