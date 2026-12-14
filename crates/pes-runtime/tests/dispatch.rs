//! Pipeline tests: World effects through the dispatcher and onto the wire.
//!
//! The profile here is a stand-in. Real PES6 body layouts are not known yet and come
//! from the recorded corpus; what these tests exercise is the title-agnostic
//! machinery, which is the part that has to be right before layouts matter.

use pes_proto::{Decoder, Framing, DEFAULT_MAX_BODY};
use pes_runtime::{Dispatcher, Outbox, PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Effect, Message};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::RelayPolicy;
use pes_world::model::{Account, Name, PeerAddresses, Profile, SocketAddrPair};
use pes_world::{Command, LobbyConfig, World};

/// Packet ids these tests drive, copied from the PES6 table.
///
/// Local rather than imported, and that is the point of the move: `pes-server`
/// is era-neutral, and a title crate depends on it, so importing one here would
/// be a cycle. These tests use a stub profile anyway; the ids only have to be
/// distinct and recognisable.
#[allow(dead_code)]
mod ids {
    pub const HEARTBEAT: u16 = 0x0005;
    pub const LOGIN_AUTH: u16 = 0x3003;
    pub const LOGIN_AUTH_REPLY: u16 = 0x3004;
    pub const PROFILE_SELECT: u16 = 0x3040;
    pub const LOBBY_SELECT: u16 = 0x4202;
    pub const LOBBY_USER_LIST_GET: u16 = 0x4210;
    pub const LOBBY_USER_LEFT: u16 = 0x4221;
    pub const ROOM_CREATE: u16 = 0x4310;
    pub const ROOM_JOIN: u16 = 0x4320;
    pub const ROOM_JOIN_REPLY: u16 = 0x4321;
    pub const PEER_ADDR_REQUEST: u16 = 0x4345;
    pub const PEER_ADDR_BEGIN: u16 = 0x4346;
    pub const PEER_ADDR_RECORD: u16 = 0x4347;
    pub const PEER_ADDR_END: u16 = 0x4348;
    pub const CHAT: u16 = 0x4400;
}

/// Stand-in profile. Body layouts are placeholders; packet ids are the real ones.
struct StubProfile {
    framing: Framing,
}

impl StubProfile {
    fn new() -> Self {
        Self {
            framing: Framing::PES6,
        }
    }
}

impl TitleProfile for StubProfile {
    fn framing(&self) -> &Framing {
        &self.framing
    }

    fn variant(&self) -> pes_proto::Title {
        pes_proto::Title::Pes6
    }

    fn render(&self, message: &Message, out: &mut PacketBuf) {
        match message {
            Message::ChatPosted(c) => out.push(ids::CHAT, c.text.as_bytes()),
            Message::LobbyOccupantArrived { profile } => {
                out.push(ids::LOBBY_USER_LIST_GET, &profile.id.get().to_be_bytes())
            }
            Message::LobbyOccupantLeft { profile } => {
                out.push(ids::LOBBY_USER_LEFT, &profile.get().to_be_bytes())
            }
            Message::RoomJoined { room, .. } => {
                out.push(ids::ROOM_JOIN_REPLY, &room.get().to_be_bytes())
            }
            // The shape that makes coalescing matter: a marker, one packet per peer,
            // then a closing marker.
            Message::PeerAddresses { peers, .. } => {
                out.push(ids::PEER_ADDR_BEGIN, &[]);
                for p in peers {
                    out.push_with(ids::PEER_ADDR_RECORD, |body| {
                        body.extend_from_slice(&p.profile.get().to_be_bytes());
                        body.extend_from_slice(p.addresses.primary.addr.as_bytes());
                    });
                }
                out.push(ids::PEER_ADDR_END, &[]);
            }
            // Everything else has no wire form in this stand-in.
            _ => {}
        }
    }

    /// These tests drive the dispatcher directly rather than through a socket, so
    /// no inbound parsing is exercised. The socket path is covered by
    /// `runtime_e2e.rs`.
    fn parse(&self, _conn: ConnId, _packet: &pes_proto::Packet) -> Parsed {
        Parsed::Consumed
    }
}

fn decode(bytes: &[u8]) -> Vec<(u16, u32, Vec<u8>)> {
    let mut d = Decoder::new(DEFAULT_MAX_BODY);
    d.feed(bytes);
    let mut out = Vec::new();
    while let Some(p) = d
        .next_packet()
        .expect("dispatcher must emit a valid stream")
    {
        out.push((p.id, p.count, p.body));
    }
    out
}

fn chat(text: &str) -> Message {
    Message::ChatPosted(pes_world::model::ChatMessage {
        from: ProfileId(1),
        from_name: Name::new("p1"),
        text: text.into(),
        echo: None,
    })
}

#[test]
fn broadcast_bytes_match_individual_sends_exactly() {
    // The guarantee the whole broadcast optimization rests on. If these diverge,
    // some recipients receive different bytes from others, and the failure would be
    // invisible until a client hangs.
    let conns: Vec<ConnId> = (1..=5).map(ConnId).collect();

    let mut broadcast = Dispatcher::new(StubProfile::new());
    for c in &conns {
        broadcast.register(*c);
    }
    broadcast.apply(&[Effect::Broadcast {
        conns: conns.clone(),
        message: chat("hello"),
    }]);

    let mut individual = Dispatcher::new(StubProfile::new());
    for c in &conns {
        individual.register(*c);
    }
    let sends: Vec<Effect> = conns
        .iter()
        .map(|c| Effect::Send {
            conn: *c,
            message: chat("hello"),
        })
        .collect();
    individual.apply(&sends);

    for c in &conns {
        assert_eq!(
            broadcast.outbox(*c).unwrap().ready(),
            individual.outbox(*c).unwrap().ready(),
            "divergence for {c}"
        );
    }
}

#[test]
fn each_connection_keeps_its_own_counter() {
    // Counters are per connection, and they are digest inputs. A shared counter
    // would produce digests that only validate for one recipient.
    let mut d = Dispatcher::new(StubProfile::new());
    d.register(ConnId(1));
    d.register(ConnId(2));

    // Connection 1 gets three extra packets first.
    for _ in 0..3 {
        d.apply(&[Effect::Send {
            conn: ConnId(1),
            message: chat("x"),
        }]);
    }
    d.apply(&[Effect::Broadcast {
        conns: vec![ConnId(1), ConnId(2)],
        message: chat("y"),
    }]);

    let c1 = decode(d.outbox(ConnId(1)).unwrap().ready().unwrap());
    let c2 = decode(d.outbox(ConnId(2)).unwrap().ready().unwrap());
    assert_eq!(c1.iter().map(|p| p.1).collect::<Vec<_>>(), vec![1, 2, 3, 4]);
    assert_eq!(c2.iter().map(|p| p.1).collect::<Vec<_>>(), vec![1]);

    // Same message, different counters, therefore different bytes. That is exactly
    // why the digest cannot be shared.
    assert_eq!(c1[3].2, c2[0].2, "bodies should match");
    assert_ne!(c1[3].1, c2[0].1, "counters should differ");
}

#[test]
fn a_burst_coalesces_into_one_buffer() {
    // A room join renders a marker, one record per peer and a closing marker. All of
    // it must land in one buffer so it leaves as one write.
    let mut d = Dispatcher::new(StubProfile::new());
    let conn = ConnId(1);
    d.register(conn);

    let peers: Vec<_> = (1..=8)
        .map(|n| pes_world::model::PeerRecord {
            profile: ProfileId(n),
            addresses: PeerAddresses {
                primary: SocketAddrPair {
                    addr: format!("10.0.0.{n}"),
                    port: 5730,
                },
                secondary: SocketAddrPair::default(),
                ntl: None,
            },
            participant_slot: Some(0),
        })
        .collect();

    d.apply(&[Effect::Send {
        conn,
        message: Message::PeerAddresses {
            room: RoomId(1),
            peers,
            relay: None,
            arrived: None,
        },
    }]);

    let bytes = d.outbox(conn).unwrap().ready().expect("dirty");
    let packets = decode(bytes);
    assert_eq!(packets.len(), 10, "begin + 8 records + end");
    assert_eq!(packets[0].0, ids::PEER_ADDR_BEGIN);
    assert_eq!(packets[9].0, ids::PEER_ADDR_END);

    // One contiguous buffer, so one syscall.
    assert_eq!(d.dirty().count(), 1);
}

#[test]
fn messages_without_a_wire_form_produce_nothing() {
    let mut d = Dispatcher::new(StubProfile::new());
    d.register(ConnId(1));
    d.apply(&[Effect::Send {
        conn: ConnId(1),
        message: Message::LobbyList(vec![]),
    }]);
    assert!(!d.outbox(ConnId(1)).unwrap().is_dirty());
    assert_eq!(d.dirty().count(), 0);
}

#[test]
fn an_overflowing_connection_is_reported_for_closing() {
    let mut d = Dispatcher::new(StubProfile::new());
    d.register_with(ConnId(1), Outbox::with_capacity(128));
    d.register(ConnId(2));

    let closing = d.apply(&[Effect::Broadcast {
        conns: vec![ConnId(1), ConnId(2)],
        message: chat(&"x".repeat(500)),
    }]);

    assert_eq!(closing, vec![ConnId(1)]);
    assert!(
        d.outbox(ConnId(2)).unwrap().is_dirty(),
        "healthy peer unaffected"
    );
}

#[test]
fn one_slow_peer_does_not_block_the_others() {
    // The property that matters at thousands of sockets: a stalled client is
    // condemned and freed, and everyone else in the same broadcast is served.
    let mut d = Dispatcher::new(StubProfile::new());
    let conns: Vec<ConnId> = (1..=4).map(ConnId).collect();
    d.register_with(ConnId(2), Outbox::with_capacity(64));
    for c in [ConnId(1), ConnId(3), ConnId(4)] {
        d.register(c);
    }

    let closing = d.apply(&[Effect::Broadcast {
        conns: conns.clone(),
        message: chat(&"y".repeat(200)),
    }]);

    assert_eq!(closing, vec![ConnId(2)]);
    assert_eq!(
        d.outbox(ConnId(2)).unwrap().pending(),
        0,
        "condemned buffer freed"
    );
    for c in [ConnId(1), ConnId(3), ConnId(4)] {
        assert!(
            d.outbox(c).unwrap().is_dirty(),
            "{c} should have been served"
        );
    }
}

#[test]
fn disconnect_effects_are_reported_and_deduplicated() {
    let mut d = Dispatcher::new(StubProfile::new());
    d.register(ConnId(1));
    let closing = d.apply(&[
        Effect::Disconnect { conn: ConnId(1) },
        Effect::Disconnect { conn: ConnId(1) },
    ]);
    assert_eq!(closing, vec![ConnId(1)]);
}

#[test]
fn effects_for_unknown_connections_are_ignored() {
    // A connection can close between the World producing an effect and the runtime
    // applying it. That race must not panic.
    let mut d = Dispatcher::new(StubProfile::new());
    d.register(ConnId(1));
    let closing = d.apply(&[
        Effect::Send {
            conn: ConnId(99),
            message: chat("gone"),
        },
        Effect::Broadcast {
            conns: vec![ConnId(1), ConnId(99)],
            message: chat("hi"),
        },
    ]);
    assert!(closing.is_empty());
    assert!(d.outbox(ConnId(1)).unwrap().is_dirty());
}

#[test]
fn world_and_dispatcher_compose_over_a_real_session() {
    // End to end: two players reach a room, and everything the World emitted arrives
    // as a decodable packet stream.
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "England".into(),
        capacity: 50,
        max_rooms: 10,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]);
    let mut d = Dispatcher::new(StubProfile::new());

    let seat = |w: &mut World, d: &mut Dispatcher, n: u32| {
        let conn = ConnId(n as u64);
        d.register(conn);
        for cmd in [
            Command::Connected {
                conn,
                title: pes_proto::Title::Pes6,
            },
            Command::Authenticated {
                conn,
                account: Account {
                    id: UserId(n),
                    display_name: Name::new(format!("u{n}")),
                    external_id: None,
                    relay: RelayPolicy::Direct,
                },
                profiles: vec![Profile::new(
                    ProfileId(n as i32),
                    UserId(n),
                    Name::new(format!("p{n}")),
                )],
            },
            Command::SelectProfile {
                conn,
                profile: ProfileId(n as i32),
            },
            Command::ReportAddresses {
                conn,
                addresses: PeerAddresses {
                    primary: SocketAddrPair {
                        addr: format!("10.0.0.{n}"),
                        port: 5730,
                    },
                    secondary: SocketAddrPair::default(),
                    ntl: None,
                },
            },
            Command::JoinLobby {
                conn,
                lobby: LobbyId(1),
            },
        ] {
            let out = w.apply(cmd);
            d.apply(&out.effects);
        }
        conn
    };

    let a = seat(&mut w, &mut d, 1);
    let b = seat(&mut w, &mut d, 2);

    let out = w.apply(Command::CreateRoom {
        conn: a,
        name: "room".into(),
        password: None,
        capacity: None,
    });
    d.apply(&out.effects);
    let out = w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    d.apply(&out.effects);

    // Each player learns of the other: the joiner in its run (which names
    // the others only, as the captured PES6 join does), the owner in the
    // arrival's addresses, which this stub renders as a run too.
    for (conn, other) in [(a, 2), (b, 1)] {
        let bytes = d.outbox(conn).unwrap().ready().expect("should have output");
        let packets = decode(bytes);
        let named: Vec<i32> = packets
            .iter()
            .filter_map(|(id, _, body)| match *id {
                ids::PEER_ADDR_RECORD => Some(i32::from_be_bytes(body[0..4].try_into().unwrap())),
                _ => None,
            })
            .collect();
        assert!(
            named.contains(&other),
            "{conn} was not told of peer {other}: {named:?}"
        );
    }
}

/// A profile that records every connection `Dispatcher::remove` tells it to
/// forget, standing in for a title whose handlers keep their own
/// connection-keyed state outside the World (see
/// `pes_era_keyvalue::service::ContextHandler::forget`).
struct ForgetTrackingProfile {
    framing: Framing,
    forgotten: std::sync::Arc<std::sync::Mutex<Vec<ConnId>>>,
}

impl TitleProfile for ForgetTrackingProfile {
    fn framing(&self) -> &Framing {
        &self.framing
    }

    fn variant(&self) -> pes_proto::Title {
        pes_proto::Title::Pes6
    }

    fn render(&self, _message: &Message, _out: &mut PacketBuf) {}

    fn parse(&self, _conn: ConnId, _packet: &pes_proto::Packet) -> Parsed {
        Parsed::Consumed
    }

    fn forget(&self, conn: ConnId) {
        self.forgotten.lock().unwrap().push(conn);
    }
}

#[test]
fn removing_a_connection_reaches_the_profiles_own_forget() {
    // This is the one link the four connection-keyed leaks documented in
    // docs/architecture-review.md (pes2021_world.rs's players()/matches(),
    // bridge.rs's client_views(), pes2021_rooms.rs's SHARED) all depend on:
    // each is released from a ContextHandler::forget that this dispatcher
    // method has to actually call, or fixing every handler individually would
    // still leak because nothing ever reached them.
    let forgotten = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut d = Dispatcher::new(ForgetTrackingProfile {
        framing: Framing::PES6,
        forgotten: forgotten.clone(),
    });

    let conns: Vec<ConnId> = (1..=5).map(ConnId).collect();
    for c in &conns {
        d.register(*c);
    }
    for c in &conns {
        d.remove(*c);
    }

    let mut seen = forgotten.lock().unwrap().clone();
    seen.sort_by_key(|c| c.0);
    assert_eq!(
        seen, conns,
        "every removed connection must reach the profile's forget"
    );

    // `Dispatcher::remove` on an already-removed connection is a real thing
    // that happens (a race between the World's own Disconnect effect and the
    // read loop's own closure): it calls forget a second time, harmlessly,
    // because every handler that owns connection-keyed state removes by key
    // from a map, and removing an absent key is a no-op. Never aliasing a
    // stale entry (`ConnId` is never reused, see `pes_world::ids`) is what
    // makes that safe rather than merely convenient.
    d.remove(conns[0]);
    assert_eq!(
        forgotten.lock().unwrap().len(),
        conns.len() + 1,
        "a second remove still reaches forget"
    );
}
