//! The peer lookups through the real lobby chain and a real World: one reply
//! each, carrying the request's `rqid`. `CMD_GET_IPANDPORT_NTL` is answered
//! with `result` alone (see `crate::pes2013_menu`, `IPANDPORT_NTL`: the full
//! reply made room matches hang, observed).

use std::collections::HashMap;

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Effect, Event};
use pes_world::ids::{LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, ConnId, LobbyConfig, World};

struct Net {
    world: World,
    links: HashMap<ConnId, LobbyProfile>,
    render: LobbyProfile,
    parked: HashMap<ConnId, Parked>,
    inbox: HashMap<ConnId, Vec<KvMessage>>,
    events: Vec<Event>,
}

fn decode_all(out: &PacketBuf) -> Vec<KvMessage> {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut messages = Vec::new();
    let mut pieces: Vec<u8> = Vec::new();
    for (id, body) in out.iter() {
        match envelope::Chunk::of(id) {
            None => messages
                .push(envelope::decode_body(&cipher, body).expect("a reply we sent decodes")),
            Some(kind) => {
                let plain = envelope::decrypt_body(&cipher, body).expect("decrypts");
                let (slice, _) = envelope::chunk_slice(kind, &plain).expect("parses");
                pieces.extend_from_slice(slice);
                if kind == envelope::Chunk::Last {
                    let text = String::from_utf8_lossy(&pieces)
                        .trim_end_matches('\0')
                        .to_string();
                    messages.push(KvMessage::parse_payload(&text));
                    pieces.clear();
                }
            }
        }
    }
    messages
}

fn service() -> LobbyProfile {
    LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default())
}

impl Net {
    fn new() -> Self {
        Self::with_world(World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Open Community".into(),
            capacity: 20,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::Pes2013,
        }]))
    }

    fn with_world(world: World) -> Self {
        Self {
            world,
            links: HashMap::new(),
            render: service(),
            parked: HashMap::new(),
            inbox: HashMap::new(),
            events: Vec::new(),
        }
    }

    fn apply(&mut self, command: Command) {
        let outcome = self.world.apply(command);
        self.events.extend(outcome.events);
        for effect in outcome.effects {
            let (conns, message) = match effect {
                Effect::Send { conn, message } => (vec![conn], message),
                Effect::Broadcast { conns, message } => (conns, message),
                Effect::Disconnect { .. } => continue,
            };
            for to in conns {
                let parked = self.parked.entry(to).or_default().clone();
                let correlation = self.render.correlation(&parked, &message);
                let mut out = PacketBuf::new();
                self.render.render_for(to, correlation, &message, &mut out);
                self.inbox.entry(to).or_default().extend(decode_all(&out));
            }
        }
    }

    /// Signed in with a player chosen, and in no lobby: the competition menus
    /// are reached from the online menu.
    fn seat(&mut self, n: u64) -> ConnId {
        let conn = ConnId(n);
        let id = n as u32;
        self.links.insert(conn, service());
        self.apply(Command::Connected {
            conn,
            title: Title::Pes2013,
        });
        self.apply(Command::Authenticated {
            conn,
            account: Account {
                id: UserId(id),
                display_name: Name::new(format!("user{n}")),
                external_id: None,
                relay: RelayPolicy::Direct,
            },
            profiles: vec![Profile::new(
                ProfileId(id as i32),
                UserId(id),
                Name::new(format!("p{n}")),
            )],
        });
        self.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(id as i32),
        });
        self.take(conn);
        conn
    }

    fn send(
        &mut self,
        conn: ConnId,
        command: &str,
        rqid: i64,
        fields: impl FnOnce(&mut KvMessage),
    ) {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, rqid)
            .set_text(envelope::MSG, command)
            .set_text(envelope::SVRTYPE, Context::Lobby.svrtype());
        fields(&mut m);
        let packet = Packet::new(
            ENVELOPE_ID,
            rqid as u32,
            envelope::encode_body(&LoginCipher::pes2013().unwrap(), &m).unwrap(),
        );
        let link = self.links[&conn].clone();
        if let Some(park) = link.park(&packet) {
            self.parked
                .entry(conn)
                .or_default()
                .park(&park.command, park.correlation);
        }
        let mut commands = Vec::new();
        let mut direct = PacketBuf::new();
        if link.handle_directly(&packet, &mut direct) {
            self.inbox
                .entry(conn)
                .or_default()
                .extend(decode_all(&direct));
        } else if let Parsed::Command(c) = link.parse(conn, &packet) {
            commands.push(c);
        }
        commands.extend(link.side_effect(conn, &packet));
        for command in commands {
            self.apply(command);
        }
    }

    fn take(&mut self, conn: ConnId) -> Vec<KvMessage> {
        self.inbox.remove(&conn).unwrap_or_default()
    }

    /// Ask, and return the one answer.
    #[allow(dead_code)] // helper for tests that expect exactly one reply
    fn ask(
        &mut self,
        conn: ConnId,
        command: &str,
        rqid: i64,
        fields: impl FnOnce(&mut KvMessage),
    ) -> KvMessage {
        self.send(conn, command, rqid, fields);
        let got = self.take(conn);
        let m = one(&got, command).clone();
        assert_eq!(
            m.num("rqid"),
            Some(rqid),
            "{command} answers its request: {m:?}"
        );
        m
    }
}

fn one<'a>(got: &'a [KvMessage], command: &str) -> &'a KvMessage {
    let named: Vec<_> = got
        .iter()
        .filter(|m| m.command() == Some(command))
        .collect();
    assert_eq!(named.len(), 1, "one {command}: {got:?}");
    named[0]
}

/// The report a retail PES 2013 sends, fields as observed on the wire.
fn report(m: &mut KvMessage) {
    let observed = KvMessage::parse_payload(
        r#"ntl_nat_type=271581233,host_addr={address_family=1,sa_data="16620000C0A80095000000000000"},reflexive_addr={address_family=1,sa_data="16620000C0A80095000000000000"},relayed_addr={address_family=1,sa_data="0000000000000000000000000000"}"#,
    );
    m.set_num("ntl_nat_type", observed.num("ntl_nat_type").unwrap());
    for key in ["host_addr", "reflexive_addr", "relayed_addr"] {
        m.set_record(key, observed.record(key).unwrap().clone());
    }
}

#[test]
fn each_peer_lookup_gets_one_reply_and_the_ntl_one_only_its_result() {
    let mut net = Net::new();
    let (a, b) = (net.seat(1), net.seat(2));
    for c in [a, b] {
        net.apply(Command::JoinLobby {
            conn: c,
            lobby: LobbyId(1),
        });
        net.send(c, "CMD_SEND_IPANDPORT_NTL", 4, report);
        net.take(c);
    }
    net.send(b, "CMD_GET_IPANDPORT_NTL", 33, |m| {
        m.set_num("pid", 1);
    });
    let got = net.take(b);
    assert_eq!(got.len(), 1, "exactly one reply: {got:?}");
    let reply = one(&got, "CMD_GET_IPANDPORT_NTL");
    assert_eq!(reply.num("rqid"), Some(33));
    assert_eq!(reply.text("result"), Some("NOERR"));
    let fields: Vec<&str> = reply.iter().map(|(k, _)| k).collect();
    assert_eq!(fields.len(), 3, "msg, result and rqid only: {reply:?}");
    assert!(net
        .take(a)
        .iter()
        .all(|m| !m.command().unwrap_or("").starts_with("CMD_GET_IPANDPORT")));

    // The non-NTL lookup is answered under its own name, alone.
    net.send(b, "CMD_GET_IPANDPORT", 34, |m| {
        m.set_num("pid", 1);
    });
    let got = net.take(b);
    assert_eq!(got.len(), 1, "exactly one reply: {got:?}");
    assert_eq!(one(&got, "CMD_GET_IPANDPORT").num("rqid"), Some(34));
}
