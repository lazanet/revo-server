//! A peer's address goes to somebody in the same lobby (inferred), and to
//! nobody outside it.

use pes_world::command::{Effect, Message, Reject};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{
    Account, Name, PeerAddresses, Profile, QuickMatchCriteria, RelayPolicy, SocketAddrPair,
};
use pes_world::{Command, LobbyConfig, Outcome, World};

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }])
}

fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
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
    let addr = SocketAddrPair {
        addr: format!("10.0.0.{n}"),
        port: 5730,
    };
    w.apply(Command::ReportAddresses {
        conn,
        addresses: PeerAddresses {
            primary: addr.clone(),
            secondary: addr,
            ntl: None,
        },
    });
    w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

fn lookup(w: &mut World, conn: ConnId, profile: i32) -> Outcome {
    w.apply(Command::LookupPeer {
        conn,
        profile: ProfileId(profile),
    })
}

fn found(out: &Outcome) -> Option<String> {
    out.effects.iter().find_map(|e| match e {
        Effect::Send {
            message: Message::PeerLocation { peer },
            ..
        } => Some(
            peer.as_ref()
                .map(|p| p.addresses.primary.addr.clone())
                .unwrap_or_default(),
        ),
        _ => None,
    })
}

#[test]
fn a_room_mate_s_address_is_given() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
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
    assert_eq!(found(&lookup(&mut w, b, 1)).as_deref(), Some("10.0.0.1"));
    assert_eq!(found(&lookup(&mut w, a, 2)).as_deref(), Some("10.0.0.2"));
}

/// Somebody in the same lobby but not the same room is answered: PES5 pings
/// a room's owner from the lobby before challenging it (inferred: anyone in
/// the lobby is answered).
#[test]
fn a_lobby_mate_s_address_is_given() {
    let mut w = world();
    let (a, b, c) = (seated(&mut w, 1), seated(&mut w, 2), seated(&mut w, 3));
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
    assert_eq!(found(&lookup(&mut w, c, 1)).as_deref(), Some("10.0.0.1"));
    assert_eq!(found(&lookup(&mut w, a, 3)).as_deref(), Some("10.0.0.3"));
}

/// Somebody in no lobby, or another one, is answered as if offline.
#[test]
fn a_stranger_s_address_is_not() {
    let mut w = world();
    let a = seated(&mut w, 1);
    let d = seated(&mut w, 4);
    w.apply(Command::LeaveLobby { conn: d });
    assert_eq!(found(&lookup(&mut w, a, 4)).as_deref(), Some(""));
}

#[test]
fn an_unauthenticated_connection_is_refused() {
    let mut w = world();
    seated(&mut w, 1);
    let stranger = ConnId(99);
    w.apply(Command::Connected {
        conn: stranger,
        title: pes_proto::Title::Pes6,
    });
    let out = lookup(&mut w, stranger, 1);
    assert!(matches!(
        out.effects.as_slice(),
        [Effect::Send {
            message: Message::Rejected {
                reason: Reject::NotAuthenticated,
                ..
            },
            ..
        }]
    ));
}

/// Two searchers a pairing holds seats for, before either sits down.
#[test]
fn a_paired_opponent_s_address_is_given() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    let criteria = QuickMatchCriteria {
        minutes: 10,
        similar_rating: false,
        chat: true,
        mode: 0,
        unranked: false,
    };
    w.apply(Command::QuickMatch { conn: a, criteria });
    w.apply(Command::QuickMatch { conn: b, criteria });
    assert_eq!(found(&lookup(&mut w, a, 2)).as_deref(), Some("10.0.0.2"));
}

/// The player pinged learns the asker's address too (inferred).
#[test]
fn the_player_pinged_is_sent_the_asker_s_address() {
    let mut w = world();
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    let out = lookup(&mut w, a, 2);
    let to_b = out.effects.iter().find_map(|e| match e {
        Effect::Send {
            conn,
            message: Message::PeerLocation { peer: Some(p) },
        } if *conn == b => Some(p.profile),
        _ => None,
    });
    assert_eq!(to_b, Some(ProfileId(1)));
}
