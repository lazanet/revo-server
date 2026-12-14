//! A player who reconnects while the old connection is still being torn down,
//! and the option that makes a new login replace a stale session.

use pes_world::command::Effect;
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, Event, LobbyConfig, Outcome, World};

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }])
}

fn login(w: &mut World, conn: ConnId, n: u32) -> Outcome {
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    let out = w.apply(Command::Authenticated {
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
            Name::new(format!("player{n}")),
        )],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    out
}

fn seat(w: &mut World, conn: ConnId, n: u32) {
    login(w, conn, n);
    w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
}

fn disconnects(outcome: &Outcome) -> Vec<ConnId> {
    outcome
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Disconnect { conn } => Some(*conn),
            _ => None,
        })
        .collect()
}

#[test]
fn a_late_teardown_of_the_old_connection_leaves_the_new_session_online() {
    let mut w = world();
    let (old, new) = (ConnId(1), ConnId(2));
    seat(&mut w, old, 1);
    seat(&mut w, new, 1);

    let out = w.apply(Command::Disconnected { conn: old });

    assert!(
        !out.events.contains(&Event::PlayerOffline {
            profile: ProfileId(1)
        }),
        "the player is still online on the new connection"
    );
    assert!(w.online_accounts().contains(&UserId(1)));
    assert!(w.online_players().iter().any(|p| p.conn == new));
    assert_eq!(w.connection_count(), 1);

    let out = w.apply(Command::Disconnected { conn: new });
    assert!(out.events.contains(&Event::PlayerOffline {
        profile: ProfileId(1)
    }));
    assert!(!w.online_accounts().contains(&UserId(1)));
}

#[test]
fn a_new_login_replaces_the_stale_session_when_asked() {
    let mut w = world();
    w.set_replace_duplicate_login(true);
    let (old, other, new) = (ConnId(1), ConnId(2), ConnId(3));
    seat(&mut w, old, 1);
    seat(&mut w, other, 2);

    let out = login(&mut w, new, 1);

    assert_eq!(
        disconnects(&out),
        vec![old],
        "only the stale session closes"
    );
    // The runtime answers the effect with this command; the new session keeps
    // its place through it.
    let out = w.apply(Command::Disconnected { conn: old });
    assert!(!out.events.contains(&Event::PlayerOffline {
        profile: ProfileId(1)
    }));
    assert!(w.online_accounts().contains(&UserId(1)));
}

#[test]
fn logins_do_not_replace_sessions_unless_asked() {
    let mut w = world();
    seat(&mut w, ConnId(1), 1);
    let out = login(&mut w, ConnId(2), 1);
    assert!(disconnects(&out).is_empty());
}
