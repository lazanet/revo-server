//! A PES6 room whose members are both relayed hands out relay endpoints in
//! every record the client dials from.

use std::net::SocketAddr;

use pes_era_fixedbinary::Pes6Profile;
use pes_proto::Title;
use pes_runtime::relay::{RelayAllocator, RelayLeg, RelayLegId, RelayRouter};
use pes_runtime::{PacketBuf, TitleProfile};
use pes_world::command::{Effect, Message};
use pes_world::ids::{LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, PeerAddresses, Profile, RelayPolicy, SocketAddrPair};
use pes_world::world::{LobbyConfig, LOBBY_TYPE_DEFAULT};
use pes_world::{Command, ConnId, World};

struct Fixed(u64);

impl RelayAllocator for Fixed {
    fn take(&mut self) -> Option<RelayLeg> {
        self.0 += 1;
        let ep = |port: u64| -> SocketAddr { format!("203.0.113.7:{port}").parse().unwrap() };
        Some(RelayLeg {
            id: RelayLegId(self.0),
            joiner_endpoint: ep(30000 + self.0 * 2),
            host_endpoint: ep(30001 + self.0 * 2),
        })
    }
    fn release(&mut self, _: RelayLegId) {}
    fn is_live(&self, _: RelayLegId) -> bool {
        true
    }
}

fn pair(addr: &str) -> SocketAddrPair {
    SocketAddrPair {
        addr: addr.into(),
        port: 5739,
    }
}

fn arrive(world: &mut World, n: i32, policy: RelayPolicy) -> ConnId {
    let conn = ConnId(n as u64);
    world.apply(Command::Connected {
        conn,
        title: Title::Pes6,
    });
    world.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n as u32),
            display_name: Name::new(format!("user{n}")),
            external_id: None,
            relay: policy,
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
    world.apply(Command::JoinLobbyReportingAddresses {
        conn,
        lobby: LobbyId(1),
        addresses: PeerAddresses {
            primary: pair(&format!("95.180.70.{n}")),
            secondary: pair(&format!("192.168.0.{n}")),
            ntl: None,
        },
    });
    conn
}

fn wire(profile: &Pes6Profile, effects: &[Effect], conn: ConnId) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    for e in effects {
        match e {
            Effect::Send { conn: c, message } if *c == conn => profile.render(message, &mut out),
            Effect::Broadcast { conns, message } if conns.contains(&conn) => {
                profile.render(message, &mut out)
            }
            _ => {}
        }
    }
    out.iter().map(|(id, b)| (id, b.to_vec())).collect()
}

fn text_at(body: &[u8]) -> String {
    String::from_utf8_lossy(body.split(|b| *b == 0).next().unwrap()).into_owned()
}

/// Every address string in a run of peer records or lookups.
fn addresses_in(packets: &[(u16, Vec<u8>)]) -> Vec<String> {
    let mut found = Vec::new();
    for (_, body) in packets {
        for window in 0..body.len() {
            let s = &body[window..];
            if s.starts_with(b"198.51.100.")
                || s.starts_with(b"192.168.")
                || s.starts_with(b"203.0.113.")
            {
                found.push(text_at(s));
            }
        }
    }
    found
}

fn setup(host_policy: RelayPolicy, guest_policy: RelayPolicy) -> (World, ConnId, ConnId) {
    let mut world = World::new(vec![LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: LOBBY_TYPE_DEFAULT,
        title: Title::Pes6,
    }]);
    let host = arrive(&mut world, 3, host_policy);
    let guest = arrive(&mut world, 4, guest_policy);
    (world, host, guest)
}

fn profile_of(conn: ConnId) -> Option<ProfileId> {
    Some(ProfileId(conn.0 as i32))
}

#[test]
fn a_joiner_and_host_in_a_relayed_room_dial_the_relay() {
    let (mut world, host, guest) = setup(RelayPolicy::Relayed, RelayPolicy::Relayed);
    let created = world.apply(Command::CreateRoom {
        conn: host,
        name: "Room".into(),
        password: None,
        capacity: None,
    });
    let room = created
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::RoomJoined { room, .. },
                ..
            } => Some(*room),
            _ => None,
        })
        .expect("room");
    let joined = world.apply(Command::JoinRoom {
        conn: guest,
        room,
        password: None,
    });
    let mut router = RelayRouter::new(Fixed(0));
    let effects = router.rewrite(joined.effects, profile_of);
    let profile = Pes6Profile::new();

    let to_guest = addresses_in(&wire(&profile, &effects, guest));
    assert!(!to_guest.is_empty());
    assert!(
        to_guest.iter().all(|a| a.starts_with("203.0.113.")),
        "joiner: {to_guest:?}"
    );
    let to_host = addresses_in(&wire(&profile, &effects, host));
    assert!(!to_host.is_empty());
    assert!(
        to_host.iter().all(|a| a.starts_with("203.0.113.")),
        "host: {to_host:?}"
    );
}

fn lobby_select_body(primary: &str, secondary: &str) -> Vec<u8> {
    let mut body = vec![0u8];
    for addr in [primary, secondary] {
        let mut field = [0u8; 16];
        field[..addr.len()].copy_from_slice(addr.as_bytes());
        body.extend_from_slice(&field);
        body.extend_from_slice(&5739u16.to_be_bytes());
    }
    body
}

fn reported_by(profile: &Pes6Profile) -> PeerAddresses {
    use pes_proto::Packet;
    use pes_runtime::Parsed;
    let packet = Packet::new(
        pes_era_fixedbinary::ids::LOBBY_SELECT,
        1,
        lobby_select_body("192.168.0.149", "192.168.0.149"),
    );
    match profile.parse(ConnId(1), &packet) {
        Parsed::Command(Command::JoinLobbyReportingAddresses { addresses, .. }) => addresses,
        other => panic!("{other:?}"),
    }
}

#[test]
fn observed_address_replaces_a_private_primary_with_the_connection_source() {
    let source = "198.51.100.19".parse().unwrap();
    let off = reported_by(&Pes6Profile::new().with_source(source));
    assert_eq!(off.primary.addr, "192.168.0.149");
    let on = reported_by(
        &Pes6Profile::new()
            .with_source(source)
            .with_observed_address(true),
    );
    assert_eq!(on.primary.addr, "198.51.100.19");
    assert_eq!(on.secondary.addr, "192.168.0.149");
}

/// Both accounts relayed, the room's records as the World sends them in the
/// observed setup, then rewritten: nothing the client dials is a player's own
/// address, and each side gets a different port.
#[test]
fn each_end_of_a_relayed_pair_is_given_its_own_relay_port() {
    let (mut world, host, guest) = setup(RelayPolicy::Relayed, RelayPolicy::Relayed);
    let created = world.apply(Command::CreateRoom {
        conn: host,
        name: "Room".into(),
        password: None,
        capacity: None,
    });
    let room = created
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::RoomJoined { room, .. },
                ..
            } => Some(*room),
            _ => None,
        })
        .unwrap();
    let joined = world.apply(Command::JoinRoom {
        conn: guest,
        room,
        password: None,
    });
    let mut router = RelayRouter::new(Fixed(0));
    let effects = router.rewrite(joined.effects, profile_of);
    let profile = Pes6Profile::new();
    let host_sees = addresses_in(&wire(&profile, &effects, host));
    let guest_sees = addresses_in(&wire(&profile, &effects, guest));
    assert!(host_sees.iter().all(|a| a.starts_with("203.0.113.7")));
    assert!(guest_sees.iter().all(|a| a.starts_with("203.0.113.7")));
    assert_eq!(router.stats().fallbacks, 0);
}
