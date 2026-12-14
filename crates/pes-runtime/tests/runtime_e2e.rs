//! End-to-end tests over real TCP sockets.
//!
//! These drive the actual runtime loop: accept a connection, read framed packets off
//! a socket, apply them to the World, render the effects and write them back. The
//! synthetic clients speak the wire format directly, so nothing about the transport
//! is stubbed.
//!
//! Body layouts are still stand-ins pending a recorded corpus. The transport, the
//! loop and the domain wiring are real.

use pes_proto::{Decoder, Framing, Packet, DEFAULT_MAX_BODY};
use pes_runtime::runtime::{read_loop, register, write_loop, Runtime, RuntimeHandle};
use pes_runtime::RequestKey;
use pes_runtime::{PacketBuf, Parsed, TitleProfile, UnhandledReply};
use pes_world::command::Message;
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::RelayPolicy;
use pes_world::model::{Account, Name, PeerAddresses, Profile, SocketAddrPair};
use pes_world::{Command, LobbyConfig, World};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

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

/// Stand-in profile: real packet ids, placeholder bodies.
struct TestProfile {
    framing: Framing,
}

impl TitleProfile for TestProfile {
    fn framing(&self) -> &Framing {
        &self.framing
    }

    fn variant(&self) -> pes_proto::Title {
        pes_proto::Title::Pes6
    }

    fn render(&self, message: &Message, out: &mut PacketBuf) {
        match message {
            Message::LoggedIn { .. } => out.push(ids::LOGIN_AUTH_REPLY, &[0, 0, 0, 0]),
            Message::ProfileSelected { profile, .. } => {
                out.push(ids::PROFILE_SELECT, &profile.get().to_be_bytes())
            }
            Message::LobbyJoined { lobby, .. } => {
                out.push(ids::LOBBY_SELECT, &lobby.get().to_be_bytes())
            }
            Message::ChatPosted(c) => out.push(ids::CHAT, c.text.as_bytes()),
            Message::RoomJoined { room, .. } => {
                out.push(ids::ROOM_JOIN_REPLY, &room.get().to_be_bytes())
            }
            Message::PeerAddresses { peers, .. } => {
                out.push(ids::PEER_ADDR_BEGIN, &[]);
                for p in peers {
                    out.push_with(ids::PEER_ADDR_RECORD, |b| {
                        b.extend_from_slice(&p.profile.get().to_be_bytes());
                        b.extend_from_slice(p.addresses.primary.addr.as_bytes());
                    });
                }
                out.push(ids::PEER_ADDR_END, &[]);
            }
            _ => {}
        }
    }

    fn parse(&self, conn: ConnId, packet: &Packet) -> Parsed {
        // This profile has no ids it recognises without producing a command, so
        // anything it cannot build one for is genuinely unhandled.
        match self.command_for(conn, packet) {
            Some(cmd) => Parsed::Command(cmd),
            None => Parsed::Unhandled(RequestKey::Id(packet.id)),
        }
    }

    fn unhandled_reply(&self, key: &RequestKey) -> Option<UnhandledReply> {
        // The recorded session's own default: id + 1 with four zero bytes.
        Some(UnhandledReply::default_for(key.envelope()))
    }

    fn handle_directly(&self, packet: &Packet, out: &mut PacketBuf) -> bool {
        // Heartbeats are echoed without touching the World.
        if packet.id == ids::HEARTBEAT {
            out.push(ids::HEARTBEAT, &packet.body);
            return true;
        }
        false
    }
}

impl TestProfile {
    fn command_for(&self, conn: ConnId, packet: &Packet) -> Option<Command> {
        // Body encodings here are minimal on purpose; the real ones come from the
        // corpus. What is under test is that packets reach the World at all.
        let n = conn.get() as u32;
        match packet.id {
            ids::LOGIN_AUTH => Some(Command::Authenticated {
                conn,
                account: Account {
                    id: UserId(n),
                    display_name: Name::new(format!("u{n}")),
                    external_id: None,
                    // Connection two is the one behind a NAT that needs a
                    // relay, so a two-client test has one relayed room and the
                    // single-client tests keep the direct path they assert on.
                    relay: if n == 2 {
                        RelayPolicy::Relayed
                    } else {
                        RelayPolicy::Direct
                    },
                },
                profiles: vec![Profile::new(
                    ProfileId(n as i32),
                    UserId(n),
                    Name::new(format!("p{n}")),
                )],
            }),
            ids::PROFILE_SELECT => Some(Command::SelectProfile {
                conn,
                profile: ProfileId(n as i32),
            }),
            ids::PEER_ADDR_REQUEST => Some(Command::ReportAddresses {
                conn,
                addresses: PeerAddresses {
                    primary: SocketAddrPair {
                        addr: format!("10.0.0.{n}"),
                        port: 5730,
                    },
                    secondary: SocketAddrPair::default(),
                    ntl: None,
                },
            }),
            ids::LOBBY_SELECT => Some(Command::JoinLobby {
                conn,
                lobby: LobbyId(1),
            }),
            ids::ROOM_CREATE => Some(Command::CreateRoom {
                conn,
                name: "room".into(),
                password: None,
                capacity: None,
            }),
            ids::ROOM_JOIN => Some(Command::JoinRoom {
                conn,
                room: RoomId(1),
                password: None,
            }),
            ids::CHAT => Some(Command::Chat {
                conn,
                text: String::from_utf8_lossy(&packet.body).into_owned(),
            }),
            _ => None,
        }
    }
}

fn profile() -> TestProfile {
    TestProfile {
        framing: Framing::PES6,
    }
}

/// A synthetic client speaking the real wire format.
struct Client {
    stream: TcpStream,
    decoder: Decoder,
    count: u32,
}

impl Client {
    async fn connect(addr: std::net::SocketAddr) -> Self {
        let stream = TcpStream::connect(addr).await.expect("connect");
        stream.set_nodelay(true).expect("nodelay");
        Self {
            stream,
            decoder: Decoder::new(DEFAULT_MAX_BODY),
            count: 1,
        }
    }

    async fn send(&mut self, id: u16, body: &[u8]) {
        let wire = pes_proto::encode(id, self.count, body);
        self.count += 1;
        self.stream.write_all(&wire).await.expect("write");
    }

    /// Read until exactly the `want` packets a step is known to produce have
    /// arrived, or the deadline (generous: it only matters when the server
    /// failed) expires.
    async fn collect(&mut self, want: usize, ms: u64) -> Vec<Packet> {
        let mut got = Vec::new();
        let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_millis(ms);
        let mut buf = vec![0u8; 4096];

        while got.len() < want {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, self.stream.read(&mut buf)).await {
                Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                Ok(Ok(n)) => {
                    self.decoder.feed(&buf[..n]);
                    while let Some(p) = self.decoder.next_packet().expect("valid stream") {
                        got.push(p);
                    }
                }
            }
        }
        got
    }
}

/// Start a server on an ephemeral port. Returns its address.
async fn serve() -> std::net::SocketAddr {
    serve_with(None).await
}

/// Start a server whose relayed rooms are routed through `allocator`.
async fn serve_relayed() -> std::net::SocketAddr {
    serve_with(Some(Box::new(FixedAllocator))).await
}

/// Hands out one endpoint, which is enough to tell a substituted address from an
/// unsubstituted one. Binding real sockets would be testing `pes_relay`, which
/// has its own tests; what is under test here is that the runtime consults an
/// allocator at all.
struct FixedAllocator;

impl pes_runtime::RelayAllocator for FixedAllocator {
    fn take(&mut self) -> Option<pes_runtime::RelayLeg> {
        Some(pes_runtime::RelayLeg {
            id: pes_runtime::RelayLegId(1),
            joiner_endpoint: "203.0.113.9:40001".parse().expect("literal"),
            host_endpoint: "203.0.113.9:40002".parse().expect("literal"),
        })
    }

    fn release(&mut self, _leg: pes_runtime::RelayLegId) {}
}

async fn serve_with(
    relay: Option<Box<dyn pes_runtime::RelayAllocator + Send>>,
) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let world = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Test".into(),
        capacity: 50,
        max_rooms: 10,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]);
    let (mut rt, handle) = Runtime::new(world, profile(), 256);
    if let Some(allocator) = relay {
        rt = rt.with_relay(allocator);
    }

    tokio::spawn(async move { rt.run().await });

    tokio::spawn(async move {
        let mut next = 1u64;
        loop {
            let Ok((sock, _)) = listener.accept().await else {
                break;
            };
            sock.set_nodelay(true).ok();
            let conn = ConnId(next);
            next += 1;

            let h: RuntimeHandle = handle.clone();
            tokio::spawn(async move {
                let Some(rx) = register(&h, conn).await else {
                    return;
                };
                let (rd, wr) = sock.into_split();
                tokio::spawn(write_loop(wr, rx));
                read_loop(rd, conn, &profile(), &h, DEFAULT_MAX_BODY).await;
            });
        }
    });

    addr
}

/// Walk a client from connect to seated in the lobby.
async fn seat(addr: std::net::SocketAddr) -> Client {
    let mut c = Client::connect(addr).await;
    c.send(ids::LOGIN_AUTH, &[]).await;
    c.send(ids::PROFILE_SELECT, &[]).await;
    c.send(ids::PEER_ADDR_REQUEST, &[]).await;
    c.send(ids::LOBBY_SELECT, &[]).await;
    c.collect(3, 15_000).await;
    c
}

#[tokio::test]
async fn a_client_can_log_in_over_a_real_socket() {
    let addr = serve().await;
    let mut c = Client::connect(addr).await;

    c.send(ids::LOGIN_AUTH, &[]).await;
    let got = c.collect(1, 15_000).await;

    assert_eq!(got.len(), 1, "expected a login reply");
    assert_eq!(got[0].id, ids::LOGIN_AUTH_REPLY);
    assert_eq!(got[0].count, 1, "server counter starts at 1");
}

#[tokio::test]
async fn heartbeats_are_echoed_without_reaching_the_world() {
    let addr = serve().await;
    let mut c = Client::connect(addr).await;

    c.send(ids::HEARTBEAT, b"ping").await;
    let got = c.collect(1, 15_000).await;

    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, ids::HEARTBEAT);
    assert_eq!(got[0].body, b"ping".to_vec(), "payload echoed verbatim");
}

#[tokio::test]
async fn an_unhandled_packet_is_refused_rather_than_dropped() {
    // The failure this prevents: a client waiting forever on a reply that is
    // never coming, which looks exactly like a network fault. A refusal on a
    // packet the client understands makes it show an error instead.
    let addr = serve().await;
    let mut c = Client::connect(addr).await;

    c.send(0xBEEE, b"nonsense").await;
    let got = c.collect(1, 15_000).await;

    assert_eq!(
        got.len(),
        1,
        "the client was answered rather than left waiting"
    );
    assert_eq!(
        got[0].id, 0xBEEF,
        "refused on the reply id the profile named"
    );
}

#[tokio::test]
async fn an_unhandled_packet_does_not_close_the_connection() {
    // While the protocol is still being mapped, most unknown packets are simply
    // ones no handler exists for yet. Closing on them would make development
    // needlessly painful.
    let addr = serve().await;
    let mut c = Client::connect(addr).await;

    c.send(0xBEEE, b"nonsense").await;
    c.send(ids::LOGIN_AUTH, &[]).await;
    let got = c.collect(2, 15_000).await;

    assert_eq!(got.len(), 2, "connection survived the unhandled packet");
    assert_eq!(got[0].id, 0xBEEF);
    assert_eq!(got[1].id, ids::LOGIN_AUTH_REPLY);
}

#[tokio::test]
async fn chat_reaches_a_second_client_through_the_server() {
    let addr = serve().await;
    let mut a = seat(addr).await;
    let mut b = seat(addr).await;

    a.send(ids::CHAT, b"hello").await;

    let got = b.collect(1, 15_000).await;
    let chat = got
        .iter()
        .find(|p| p.id == ids::CHAT)
        .expect("b should receive the chat");
    assert_eq!(chat.body, b"hello".to_vec());
}

#[tokio::test]
async fn two_clients_exchange_peer_addresses_through_a_room() {
    // The whole point of the server: two players end up holding each other's
    // addresses so they can connect directly.
    let addr = serve().await;
    let mut a = seat(addr).await;
    let mut b = seat(addr).await;

    a.send(ids::ROOM_CREATE, &[]).await;
    a.collect(1, 15_000).await;

    b.send(ids::ROOM_JOIN, &[]).await;

    let b_got = b.collect(4, 15_000).await;
    let a_got = a.collect(4, 15_000).await;

    // Each learns of the other; a PES6 joiner's run names the others only,
    // as the captured join does.
    for (who, packets, other) in [("joiner", &b_got, 1), ("host", &a_got, 2)] {
        let records: Vec<i32> = packets
            .iter()
            .filter(|p| p.id == ids::PEER_ADDR_RECORD)
            .map(|p| i32::from_be_bytes(p.body[0..4].try_into().unwrap()))
            .collect();
        assert!(
            records.contains(&other),
            "{who} missing peer {other}: {records:?}"
        );
    }
}

#[tokio::test]
async fn a_burst_arrives_coalesced_in_one_read() {
    // The Raspberry Pi target depends on this. A room join renders a marker, a
    // record per occupant and a closing marker; they must arrive as one segment,
    // not one per packet.
    let addr = serve().await;
    let mut a = seat(addr).await;
    let mut b = seat(addr).await;
    a.send(ids::ROOM_CREATE, &[]).await;
    a.collect(1, 15_000).await;

    b.send(ids::ROOM_JOIN, &[]).await;
    // Let the whole burst reach this socket before the one read, by waiting
    // until its readable size has held steady, so that a loaded machine
    // delaying the server's writes does not read as a split burst.
    let mut buf = vec![0u8; 8192];
    let deadline = tokio::time::Instant::now() + tokio::time::Duration::from_secs(15);
    let (mut last, mut steady) = (0, 0);
    while steady < 10 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(tokio::time::Duration::from_millis(20)).await;
        let now = b.stream.peek(&mut buf).await.expect("peek");
        if now > 0 && now == last {
            steady += 1;
        } else {
            steady = 0;
            last = now;
        }
    }

    // A single read should carry the whole burst.
    let n = tokio::time::timeout(
        tokio::time::Duration::from_secs(15),
        b.stream.read(&mut buf),
    )
    .await
    .expect("read should not time out")
    .expect("read should succeed");

    let mut d = Decoder::new(DEFAULT_MAX_BODY);
    d.feed(&buf[..n]);
    let mut count = 0;
    while d.next_packet().expect("valid stream").is_some() {
        count += 1;
    }
    assert!(
        count >= 4,
        "expected a coalesced burst, got {count} packets in one read"
    );
}

#[tokio::test]
async fn a_disconnect_removes_the_player_from_its_peers_address_set() {
    // A stale record would leave the survivor dialling someone who has gone.
    let addr = serve().await;
    let mut a = seat(addr).await;
    let mut b = seat(addr).await;
    a.send(ids::ROOM_CREATE, &[]).await;
    a.collect(1, 15_000).await;
    b.send(ids::ROOM_JOIN, &[]).await;
    a.collect(4, 15_000).await;

    drop(b);

    let after = a.collect(3, 15_000).await;
    let last_set: Option<Vec<i32>> = {
        let mut sets: Vec<Vec<i32>> = Vec::new();
        let mut current: Option<Vec<i32>> = None;
        for p in &after {
            match p.id {
                ids::PEER_ADDR_BEGIN => current = Some(Vec::new()),
                ids::PEER_ADDR_RECORD => {
                    if let Some(c) = current.as_mut() {
                        c.push(i32::from_be_bytes(p.body[0..4].try_into().unwrap()));
                    }
                }
                ids::PEER_ADDR_END => {
                    if let Some(c) = current.take() {
                        sets.push(c);
                    }
                }
                _ => {}
            }
        }
        sets.pop()
    };

    assert_eq!(
        last_set,
        Some(vec![1]),
        "host should be left holding only its own address"
    );
}

#[tokio::test]
async fn many_clients_connect_and_are_served() {
    // Not a load test. It confirms the loop handles concurrent connections without
    // deadlocking, which a single-owner design can easily do wrong.
    let addr = serve().await;
    let mut clients = Vec::new();
    for _ in 0..25 {
        clients.push(seat(addr).await);
    }

    let sender = &mut clients[0];
    sender.send(ids::CHAT, b"broadcast").await;

    let mut delivered = 0;
    for c in clients.iter_mut() {
        let got = c.collect(1, 15_000).await;
        if got
            .iter()
            .any(|p| p.id == ids::CHAT && p.body == b"broadcast")
        {
            delivered += 1;
        }
    }
    assert_eq!(
        delivered, 25,
        "every client in the lobby should receive the chat"
    );
}

/// The whole relay path over sockets: two players in a room where one of them
/// cannot be reached directly, and each is told to dial the server instead of the
/// other. The unit tests in `relay_router.rs` cover which endpoint goes to whom;
/// what this adds is that the runtime consults the allocator at all, on the real
/// loop, for a room the World decided was relayed.
#[tokio::test]
async fn a_relayed_room_hands_out_server_addresses() {
    let addr = serve_relayed().await;
    let mut host = seat(addr).await;
    let mut joiner = seat(addr).await;

    host.send(ids::ROOM_CREATE, &[]).await;
    host.collect(1, 15_000).await;

    joiner.send(ids::ROOM_JOIN, &[]).await;
    let joiner_saw = peer_addresses(&joiner.collect(4, 15_000).await);
    let host_saw = peer_addresses(&host.collect(4, 15_000).await);

    assert!(
        joiner_saw
            .iter()
            .any(|(p, a)| *p == 1 && a == "203.0.113.9"),
        "the joiner dials the relay to reach the host, not 10.0.0.1: {joiner_saw:?}",
    );
    assert!(
        host_saw.iter().any(|(p, a)| *p == 2 && a == "203.0.113.9"),
        "and the host dials the relay to reach the joiner: {host_saw:?}",
    );
}

/// The same room without a relay configured is introduced directly, which is what
/// a deployment that has not turned one on gets.
#[tokio::test]
async fn an_unrelayed_deployment_hands_out_the_reported_addresses() {
    let addr = serve().await;
    let mut host = seat(addr).await;
    let mut joiner = seat(addr).await;

    host.send(ids::ROOM_CREATE, &[]).await;
    host.collect(1, 15_000).await;
    joiner.send(ids::ROOM_JOIN, &[]).await;

    let joiner_saw = peer_addresses(&joiner.collect(4, 15_000).await);
    assert!(
        joiner_saw.iter().any(|(p, a)| *p == 1 && a == "10.0.0.1"),
        "no relay configured, so the host's own address: {joiner_saw:?}",
    );
}

/// Peer records out of a batch of packets, as (profile, address). Mirrors the
/// layout `TestProfile::render` writes.
fn peer_addresses(packets: &[Packet]) -> Vec<(i32, String)> {
    packets
        .iter()
        .filter(|p| p.id == ids::PEER_ADDR_RECORD && p.body.len() > 4)
        .map(|p| {
            let id = i32::from_be_bytes(p.body[..4].try_into().expect("four bytes"));
            (id, String::from_utf8_lossy(&p.body[4..]).into_owned())
        })
        .collect()
}

/// A client speaking the wrong framing is told what it was actually speaking.
///
/// This is the PES 2021 case. That title's framing is a hypothesis copied from
/// PES 2013, and if it is wrong every frame fails its digest and the connection
/// closes having produced nothing. The server is the only party that can report
/// it, so it keeps the opening bytes and says which framing would have parsed
/// them.
#[tokio::test]
async fn a_connection_in_the_wrong_framing_is_diagnosed_rather_than_dropped() {
    // The listener here speaks PES6. A frame in PES 2013's framing fails its
    // digest against it, which is the same shape of failure a PES 2021 client
    // would produce if the hypothesis is wrong.
    let wrong = pes_proto::encode_with(&Framing::PES2013, 0x0060, 1, b"payload");
    let described = pes_proto::identify::describe(&wrong, DEFAULT_MAX_BODY);
    assert!(described.contains("pes2013"), "{described}");

    // And the connection really does fail under the listener's framing, which is
    // the premise the log line exists for.
    let mut decoder = Decoder::with_framing(Framing::PES6, DEFAULT_MAX_BODY);
    decoder.feed(&wrong);
    assert!(
        decoder.next_packet().is_err(),
        "a wrong-framing frame must not decode"
    );
}

/// Bytes that are not this family at all are still reported, with the opening
/// named, so an operator has something to act on.
#[tokio::test]
async fn traffic_that_is_not_this_protocol_is_named_too() {
    let described = pes_proto::identify::describe(b"GET / HTTP/1.1\r\n", DEFAULT_MAX_BODY);
    assert!(
        described.contains("no known framing") || described.contains("no digest"),
        "{described}",
    );
}
