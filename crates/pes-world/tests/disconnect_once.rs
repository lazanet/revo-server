//! A dropped connection is torn down once, however many layers notice it.
//!
//! The runtime applies `Disconnected` both when a reader sees the socket close
//! and when it closes a connection itself (idle sweep, a refused login, a kick),
//! so the World has to treat the second one as nothing.

use pes_world::command::{Effect, Event};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, LobbyConfig, Outcome, World};

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2013,
    }])
}

fn player(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n));
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes2013,
    });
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
    w.apply(Command::EnterLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

fn count(out: &Outcome, wanted: &Event) -> usize {
    out.events.iter().filter(|e| *e == wanted).count()
}

#[test]
fn the_second_disconnect_of_a_connection_does_nothing() {
    let mut w = world();
    let (a, b) = (player(&mut w, 1), player(&mut w, 2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });

    let first = w.apply(Command::Disconnected { conn: b });
    assert_eq!(
        count(
            &first,
            &Event::PlayerOffline {
                profile: ProfileId(2)
            }
        ),
        1
    );
    assert!(!first.effects.is_empty(), "the owner is told b left");

    let second = w.apply(Command::Disconnected { conn: b });
    assert!(second.effects.is_empty(), "{:?}", second.effects);
    assert!(second.events.is_empty(), "{:?}", second.events);
    assert_eq!(w.connection_count(), 1);
}

#[test]
fn an_emptied_room_closes_once_when_both_layers_report_the_drop() {
    let mut w = world();
    let a = player(&mut w, 1);
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });

    let first = w.apply(Command::Disconnected { conn: a });
    let second = w.apply(Command::Disconnected { conn: a });
    let closed = Event::RoomClosed { room: RoomId(1) };
    assert!(
        count(&first, &closed) == 1 && count(&second, &closed) == 0,
        "{:?} / {:?}",
        first.events,
        second.events
    );
    assert!(second
        .effects
        .iter()
        .all(|e| !matches!(e, Effect::Disconnect { .. })));
}
