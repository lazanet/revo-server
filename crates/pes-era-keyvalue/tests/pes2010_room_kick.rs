//! PES 2010's room owner removing a member, through the real profile and a
//! real World. The kick is the only thing here PES 2010 does not share with
//! the PES 2011+ dialect.

use std::collections::HashMap;

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::Effect;
use pes_world::ids::{LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, ConnId, LobbyConfig, World};

struct Net {
    world: World,
    links: HashMap<ConnId, LobbyProfile>,
    render: LobbyProfile,
    parked: HashMap<ConnId, Parked>,
    inbox: HashMap<ConnId, Vec<KvMessage>>,
}

fn service() -> LobbyProfile {
    LobbyProfile::menu_and_rooms(Title::Pes2010, MenuHandler::default())
}

fn decode_all(out: &PacketBuf) -> Vec<KvMessage> {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut messages = Vec::new();
    let mut pieces: Vec<u8> = Vec::new();
    for (id, body) in out.iter() {
        match envelope::Chunk::of(id) {
            None => messages.push(envelope::decode_body(&cipher, body).expect("decodes")),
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

impl Net {
    fn new() -> Self {
        let world = World::new((1..=2).map(|i| LobbyConfig {
            id: LobbyId(i),
            name: format!("Block {i}"),
            capacity: 10,
            max_rooms: 4,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::Pes2010,
        }));
        Self {
            world,
            links: HashMap::new(),
            render: service(),
            parked: HashMap::new(),
            inbox: HashMap::new(),
        }
    }

    /// Signed in, a player chosen, in block 1.
    fn seat(&mut self, n: u64) -> ConnId {
        let conn = ConnId(n);
        let id = n as u32;
        self.links.insert(conn, service());
        self.world.apply(Command::Connected {
            conn,
            title: Title::Pes2010,
        });
        self.world.apply(Command::Authenticated {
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
        self.world.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(id as i32),
        });
        self.world.apply(Command::JoinLobby {
            conn,
            lobby: LobbyId(1),
        });
        conn
    }

    fn send(&mut self, conn: ConnId, command: &str, rqid: i64, nums: &[(&str, i64)]) {
        self.send_with(conn, command, rqid, &[("name", "room")], nums)
    }

    fn send_with(
        &mut self,
        conn: ConnId,
        command: &str,
        rqid: i64,
        texts: &[(&str, &str)],
        nums: &[(&str, i64)],
    ) {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, rqid)
            .set_text(envelope::MSG, command)
            .set_text(envelope::SVRTYPE, Context::Lobby.svrtype());
        for (k, v) in texts {
            m.set_text(k, v);
        }
        for (k, v) in nums {
            m.set_num(k, *v);
        }
        let packet = Packet::new(
            ENVELOPE_ID,
            rqid as u32,
            envelope::encode_body(&LoginCipher::pes2013().unwrap(), &m).unwrap(),
        );
        let link = &self.links[&conn];
        if let Some(park) = link.park(&packet) {
            self.parked
                .entry(conn)
                .or_default()
                .park(&park.command, park.correlation);
        }
        let mut commands = Vec::new();
        let mut direct = PacketBuf::new();
        if link.handle_directly(&packet, &mut direct) {
            let replies: Vec<KvMessage> = decode_all(&direct);
            self.inbox.entry(conn).or_default().extend(replies);
        } else if let Parsed::Command(c) = link.parse(conn, &packet) {
            commands.push(c);
        }
        commands.extend(link.side_effect(conn, &packet));
        for command in commands {
            for effect in self.world.apply(command).effects {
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
                    let replies: Vec<KvMessage> = decode_all(&out);
                    self.inbox.entry(to).or_default().extend(replies);
                }
            }
        }
    }

    fn take(&mut self, conn: ConnId) -> Vec<KvMessage> {
        self.inbox.remove(&conn).unwrap_or_default()
    }
}

fn one<'a>(messages: &'a [KvMessage], command: &str) -> &'a KvMessage {
    let found: Vec<_> = messages
        .iter()
        .filter(|m| m.command() == Some(command))
        .collect();
    assert_eq!(found.len(), 1, "expected one {command}: {messages:?}");
    found[0]
}

/// Alice owns a room Bob is in.
fn owned_room(base: u64) -> (Net, ConnId, ConnId) {
    let mut net = Net::new();
    let (a, b) = (net.seat(base + 1), net.seat(base + 2));
    net.send(a, "CMD_CREATEJOIN_ROOM", 5, &[]);
    let room = one(&net.take(a), "CMD_CREATEJOIN_ROOM")
        .num("room_id")
        .expect("room_id");
    net.send(b, "CMD_JOIN_ROOM", 6, &[("room_id", room)]);
    net.take(a);
    net.take(b);
    (net, a, b)
}

#[test]
fn the_owner_removes_a_member_and_both_are_told() {
    let (mut net, a, b) = owned_room(9400);
    net.send(a, "CMD_KICK_ROOMMEMBER", 7, &[("target_pid", 9402)]);
    let got = net.take(a);
    let kick = one(&got, "CMD_KICK_ROOMMEMBER");
    assert_eq!(
        (kick.num("rqid"), kick.text("result")),
        (Some(7), Some("NOERR"))
    );
    let got = net.take(b);
    let state = one(&got, "CMD_WATCH_ROOMSTATE");
    assert_eq!(
        (state.text("event"), state.num("owner_pid")),
        (Some("Kicked"), Some(9401))
    );

    // Out already, its own leave still succeeds.
    net.send(b, "CMD_LEAVE_ROOM", 8, &[]);
    let got = net.take(b);
    let left = one(&got, "CMD_LEAVE_ROOM");
    assert_eq!(
        (left.num("rqid"), left.text("result")),
        (Some(8), Some("NOERR"))
    );
}

#[test]
fn only_the_owner_removes_anyone() {
    let (mut net, _, b) = owned_room(9500);
    net.send(b, "CMD_KICK_ROOMMEMBER", 7, &[("target_pid", 9501)]);
    let got = net.take(b);
    let refused = one(&got, "CMD_KICK_ROOMMEMBER");
    assert_eq!(
        (refused.num("rqid"), refused.text("result")),
        (Some(7), Some("ERR_NOTROOMOWNER"))
    );
}
