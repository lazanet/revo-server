//! One Steam id logging in from two addresses at once (installs that share
//! a default id) is refused, not merged.

use pes_proto::Title;
use pes_world::command::Effect;
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, LobbyConfig, Outcome, World};

fn world(title: Title) -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title,
    }])
}

fn login(w: &mut World, conn: ConnId, title: Title, ip: &str) -> Outcome {
    w.apply(Command::Connected { conn, title });
    w.apply(Command::PeerAddress {
        conn,
        address: ip.parse().unwrap(),
        continent: None,
    });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(7),
            display_name: Name::new("steam"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(ProfileId(7), UserId(7), Name::new("p"))],
    })
}

fn disconnects(o: &Outcome) -> Vec<ConnId> {
    o.effects
        .iter()
        .filter_map(|e| match e {
            Effect::Disconnect { conn } => Some(*conn),
            _ => None,
        })
        .collect()
}

#[test]
fn a_second_address_is_refused_on_pes_2021() {
    let mut w = world(Title::Pes2021);
    login(&mut w, ConnId(1), Title::Pes2021, "192.0.2.1");
    let out = login(&mut w, ConnId(2), Title::Pes2021, "192.0.2.2");
    assert_eq!(disconnects(&out), vec![ConnId(2)]);
    // The refusal names its reason, so a key-value title can answer with the
    // result its client lists for `CMD_LOGIN`.
    assert!(out.effects.iter().any(|e| matches!(
        e,
        Effect::Send {
            conn: ConnId(2),
            message: pes_world::command::Message::Rejected {
                reason: pes_world::command::Reject::AlreadyLoggedIn,
                ..
            },
        }
    )));
}

#[test]
fn the_same_address_is_the_titles_own_second_connection() {
    let mut w = world(Title::Pes2021);
    login(&mut w, ConnId(1), Title::Pes2021, "192.0.2.1");
    let out = login(&mut w, ConnId(2), Title::Pes2021, "192.0.2.1");
    assert!(disconnects(&out).is_empty());
}

#[test]
fn the_replace_option_lets_the_newer_login_win() {
    let mut w = world(Title::Pes2021);
    w.set_replace_duplicate_login(true);
    login(&mut w, ConnId(1), Title::Pes2021, "192.0.2.1");
    let out = login(&mut w, ConnId(2), Title::Pes2021, "192.0.2.2");
    assert_eq!(disconnects(&out), Vec::<ConnId>::new());
}

#[test]
fn other_titles_are_not_checked_by_address() {
    let mut w = world(Title::Pes6);
    login(&mut w, ConnId(1), Title::Pes6, "192.0.2.1");
    let out = login(&mut w, ConnId(2), Title::Pes6, "192.0.2.2");
    assert!(disconnects(&out).is_empty());
}
