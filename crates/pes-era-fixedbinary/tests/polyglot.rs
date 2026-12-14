//! One process, two titles, over real sockets.
//!
//! The claim in `docs/pes-multi-version-architecture.md` is that a single server
//! serves several titles at once, and until now nothing tested it: every test
//! bound one profile. This binds two, runs a PES5 session and a PES6 session
//! concurrently against one `World`, and checks the two never see each other.
//!
//! Serving every title from one process means title-scoping
//! has to be real everywhere, and this is where that gets checked.

use pes_world::model::RelayPolicy;
use std::time::Duration;

use pes_era_fixedbinary::profile_pes5::Pes5Profile;
use pes_era_fixedbinary::{ids, Pes6Profile};
use pes_proto::{Decoder, Framing, Packet, Title, DEFAULT_MAX_BODY};
use pes_runtime::runtime::{read_loop, register_as, write_loop, Runtime, RuntimeHandle};
use pes_runtime::TitleProfile;
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile};
use pes_world::{Command, LobbyConfig, World};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};

/// Two lobbies, one per title. A lobby belongs to exactly one title, which is
/// the property this whole file is about.
fn lobbies() -> Vec<LobbyConfig> {
    vec![
        LobbyConfig {
            id: LobbyId(1),
            name: "PES5 England".into(),
            capacity: 100,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::Pes5,
        },
        LobbyConfig {
            id: LobbyId(2),
            name: "PES6 England".into(),
            capacity: 100,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::Pes6,
        },
    ]
}

/// Everything the test needs from one connection: send a packet, collect replies.
struct Client {
    stream: TcpStream,
    decoder: Decoder,
    count: u32,
}

impl Client {
    async fn connect(port: u16) -> Self {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        stream.set_nodelay(true).ok();
        Self {
            stream,
            decoder: Decoder::with_framing(Framing::PES6, DEFAULT_MAX_BODY),
            count: 1,
        }
    }

    async fn send(&mut self, id: u16, body: &[u8]) {
        let wire = pes_proto::encode(id, self.count, body);
        self.count += 1;
        self.stream.write_all(&wire).await.expect("write");
    }

    /// Read until `want` packets have arrived or the wait expires.
    async fn collect(&mut self, want: usize) -> Vec<Packet> {
        use tokio::io::AsyncReadExt;
        let mut out = Vec::new();
        let mut buf = vec![0u8; 8192];
        let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        while out.len() < want {
            let read = tokio::time::timeout_at(deadline, self.stream.read(&mut buf)).await;
            let Ok(Ok(n)) = read else { break };
            if n == 0 {
                break;
            }
            self.decoder.feed(&buf[..n]);
            while let Ok(Some(packet)) = self.decoder.next_packet() {
                out.push(packet);
            }
        }
        out
    }
}

/// Seat a connection in the World directly.
///
/// The socket path exercises the codec; the domain setup goes straight in,
/// because a full login is a different test's subject.
fn seat(world: &mut World, conn: ConnId, n: u32, title: Title, lobby: LobbyId) {
    world.apply(Command::Connected { conn, title });
    world.apply(Command::Authenticated {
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
    world.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    world.apply(Command::JoinLobby { conn, lobby });
}

#[test]
fn a_lobby_belongs_to_one_title_and_the_other_cannot_see_it() {
    // The property that makes one process serving several titles safe. Without
    // it a PES5 player could walk into a PES6 room, and the match would
    // desynchronise however correct the wire traffic looked.
    let mut world = World::new(lobbies());
    let five = ConnId(1);
    let six = ConnId(2);
    seat(&mut world, five, 1, Title::Pes5, LobbyId(1));
    seat(&mut world, six, 2, Title::Pes6, LobbyId(2));

    let listed = |world: &mut World, conn: ConnId| -> Vec<String> {
        world
            .apply(Command::ListLobbies { conn })
            .effects
            .iter()
            .find_map(|e| match e {
                pes_world::command::Effect::Send {
                    message: pes_world::command::Message::LobbyList(l),
                    ..
                } => Some(l.iter().map(|s| s.name.clone()).collect()),
                _ => None,
            })
            .expect("a lobby list")
    };

    assert_eq!(listed(&mut world, five), vec!["PES5 England"]);
    assert_eq!(listed(&mut world, six), vec!["PES6 England"]);
}

#[test]
fn neither_title_sees_the_others_rooms() {
    let mut world = World::new(lobbies());
    let five = ConnId(1);
    let six = ConnId(2);
    seat(&mut world, five, 1, Title::Pes5, LobbyId(1));
    seat(&mut world, six, 2, Title::Pes6, LobbyId(2));

    world.apply(Command::CreateRoom {
        conn: five,
        name: "FiveRoom".into(),
        password: None,
        capacity: None,
    });
    world.apply(Command::CreateRoom {
        conn: six,
        name: "SixRoom".into(),
        password: None,
        capacity: None,
    });

    let rooms = |world: &mut World, conn: ConnId| -> Vec<String> {
        world
            .apply(Command::ListRooms { conn })
            .effects
            .iter()
            .find_map(|e| match e {
                pes_world::command::Effect::Send {
                    message: pes_world::command::Message::RoomList(r),
                    ..
                } => Some(r.iter().map(|x| x.name.clone()).collect()),
                _ => None,
            })
            .expect("a room list")
    };

    assert_eq!(rooms(&mut world, five), vec!["FiveRoom"]);
    assert_eq!(rooms(&mut world, six), vec!["SixRoom"]);
}

// A multi-threaded runtime, so the World task runs on its own thread instead of
// only when this test happens to await. On a current-thread runtime the first
// collect could time out before the World had been polled at all.
#[tokio::test(flavor = "multi_thread")]
async fn two_titles_run_concurrently_on_one_runtime_over_real_sockets() {
    // The end-to-end version. One World, two listeners with different profiles,
    // two clients talking at once. Both get answered, and each gets its own
    // dialect's answer.
    let (mut runtime, handle) = Runtime::new(World::new(lobbies()), Pes6Profile::new(), 64);
    // Every title a listener is bound for needs a profile here, or its
    // connections render through the one the runtime was built with.
    runtime.add_profile(Pes5Profile::new());
    tokio::spawn(async move { runtime.run().await });

    let five_port = bind(handle.clone(), Pes5Profile::new).await;
    let six_port = bind(handle.clone(), Pes6Profile::new).await;

    let mut five = Client::connect(five_port).await;
    let mut six = Client::connect(six_port).await;

    // A heartbeat is answered on both, by the shared direct path.
    five.send(ids::HEARTBEAT, &[]).await;
    six.send(ids::HEARTBEAT, &[]).await;
    let five_beat = five.collect(1).await;
    let six_beat = six.collect(1).await;
    // Identical, because both dialects echo heartbeats the same way. This is what found the PES5 profile missing them.
    assert_eq!(five_beat.len(), 1, "PES5 listener answered");
    assert_eq!(six_beat.len(), 1, "PES6 listener answered");
    assert_eq!(five_beat[0].id, ids::HEARTBEAT);
    assert_eq!(six_beat[0].id, ids::HEARTBEAT);

    // An id both dialects have a handler for, answered by each in its own way.
    // `0x4320` is a challenge on one and a join on the other, and neither
    // connection has selected a profile, so both refuse. The refusals differ.
    let mut body = vec![0u8; 24];
    body[0..4].copy_from_slice(&1i32.to_be_bytes());
    five.send(0x4320, &body).await;
    six.send(0x4320, &body).await;
    let five_reply = five.collect(1).await;
    let six_reply = six.collect(1).await;
    assert_eq!(five_reply.len(), 1);
    assert_eq!(six_reply.len(), 1);
    assert_eq!(five_reply[0].id, six_reply[0].id, "both answer on 0x4321");
    assert_ne!(
        five_reply[0].body, six_reply[0].body,
        "and the two dialects say different things: {:02x?} against {:02x?}",
        five_reply[0].body, six_reply[0].body
    );
}

/// Bind one listener for a profile against a shared runtime.
async fn bind<P, F>(handle: RuntimeHandle, make: F) -> u16
where
    P: TitleProfile + Send + Sync + 'static,
    F: Fn() -> P + Send + Copy + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    tokio::spawn(async move {
        let mut next = 1u64;
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                return;
            };
            // Distinct id space per listener, so two titles' connections cannot
            // collide in the World.
            let conn = ConnId(next * 1000 + port as u64);
            next += 1;
            let handle = handle.clone();
            tokio::spawn(async move {
                socket.set_nodelay(true).ok();
                let (rd, wr) = socket.into_split();
                let profile = make();
                // The listener stamps its title, which is what makes the
                // dispatcher render this connection through the right profile.
                let Some(rx) = register_as(&handle, conn, profile.variant()).await else {
                    return;
                };
                tokio::spawn(write_loop(wr, rx));
                read_loop(rd, conn, &profile, &handle, DEFAULT_MAX_BODY).await;
            });
        }
    });
    port
}
