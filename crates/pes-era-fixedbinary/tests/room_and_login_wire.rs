//! PES6 and PES 2009 over real sockets: the login reply, room creation and
//! joining, as a client sees them.
//!
//! Each reply here is decided by the runtime's dispatch, not by a profile's
//! `render` alone: `0x3004` is written directly and the World's own login
//! message renders afterwards, and whether a room reply answers a creation or
//! a join is known only from what the connection asked. A test that renders a
//! message in isolation cannot see either.

use std::time::Duration;

use pes_era_fixedbinary::profile_pes2009::Pes2009Profile;
use pes_era_fixedbinary::{ids, Pes6Profile};
use pes_proto::{Decoder, Framing, Packet, Title, DEFAULT_MAX_BODY};
use pes_runtime::runtime::{read_loop, register_as, write_loop, Runtime, RuntimeHandle};
use pes_runtime::TitleProfile;
use pes_world::ids::{ConnId, LobbyId};
use pes_world::{LobbyConfig, World};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn lobbies(title: Title) -> Vec<LobbyConfig> {
    vec![LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title,
    }]
}

struct Client {
    stream: TcpStream,
    decoder: Decoder,
    count: u32,
    backlog: Vec<Packet>,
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
            backlog: Vec::new(),
        }
    }

    async fn send(&mut self, id: u16, body: &[u8]) {
        let wire = pes_proto::encode(id, self.count, body);
        self.count += 1;
        self.stream.write_all(&wire).await.expect("write");
    }

    /// Everything that arrives within a short window.
    async fn drain(&mut self) -> Vec<Packet> {
        let mut out = std::mem::take(&mut self.backlog);
        let mut buf = vec![0u8; 16384];
        let deadline = tokio::time::Instant::now() + Duration::from_millis(300);
        loop {
            let Ok(Ok(n)) = tokio::time::timeout_at(deadline, self.stream.read(&mut buf)).await
            else {
                break;
            };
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
            let conn = ConnId(next);
            next += 1;
            let handle = handle.clone();
            tokio::spawn(async move {
                socket.set_nodelay(true).ok();
                let (rd, wr) = socket.into_split();
                let profile = make();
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

fn login_body(token: u8) -> Vec<u8> {
    let mut body = vec![0u8; 64];
    body[32..48].fill(token);
    body
}

/// Log in, create a profile and select it, and enter the one lobby, which
/// the lobby byte names by its position counting from zero.
async fn seat(client: &mut Client, token: u8, profile: i32, lobby_byte: u8) {
    client.send(ids::LOGIN_AUTH, &login_body(token)).await;
    let mut create = vec![0u8; 17];
    create[1..6].copy_from_slice(b"Seat_");
    create[5] = b'0' + token % 10;
    client.send(ids::PROFILE_CREATE, &create).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    client
        .send(ids::PROFILE_SELECT, &profile.to_be_bytes())
        .await;
    let mut select = vec![0u8; 39];
    select[0] = lobby_byte;
    select[1..10].copy_from_slice(b"127.0.0.1");
    select[19..28].copy_from_slice(b"127.0.0.1");
    client.send(ids::LOBBY_SELECT, &select).await;
}

fn ids_of(packets: &[Packet]) -> Vec<u16> {
    packets.iter().map(|p| p.id).collect()
}

async fn login_is_answered_once<P, F>(title: Title, make: F)
where
    P: TitleProfile + Send + Sync + 'static,
    F: Fn() -> P + Send + Copy + 'static,
{
    let (mut runtime, handle) = Runtime::new(World::new(lobbies(title)), make(), 64);
    tokio::spawn(async move { runtime.run().await });
    let port = bind(handle, make).await;
    let mut client = Client::connect(port).await;
    client.send(ids::LOGIN_AUTH, &login_body(9)).await;
    let got = client.drain().await;
    let replies = got.iter().filter(|p| p.id == ids::LOGIN_AUTH_REPLY).count();
    assert_eq!(
        replies,
        1,
        "{title:?} answered 0x3003 with {:?}",
        ids_of(&got)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn pes6_answers_a_login_once() {
    login_is_answered_once(Title::Pes6, Pes6Profile::new).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pes2009_answers_a_login_once() {
    login_is_answered_once(Title::Pes2009, Pes2009Profile::new).await;
}

/// Create a room as one player and join it as another, with a third watching
/// from the lobby.
async fn create_and_join<P, F>(title: Title, make: F, lobby_byte: u8) -> [Vec<Packet>; 4]
where
    P: TitleProfile + Send + Sync + 'static,
    F: Fn() -> P + Send + Copy + 'static,
{
    let (mut runtime, handle) = Runtime::new(World::new(lobbies(title)), make(), 64);
    tokio::spawn(async move { runtime.run().await });
    let port = bind(handle, make).await;
    let mut host = Client::connect(port).await;
    let mut guest = Client::connect(port).await;
    let mut watcher = Client::connect(port).await;
    seat(&mut host, 1, 1, lobby_byte).await;
    host.drain().await;
    seat(&mut guest, 2, 2, lobby_byte).await;
    guest.drain().await;
    seat(&mut watcher, 3, 3, lobby_byte).await;
    watcher.drain().await;
    host.drain().await;
    guest.drain().await;

    // Long enough for PES 2009's 150-byte layout (a 128-byte name, a password
    // and six option bytes); PES5 and PES6 read the first 65.
    let mut create = vec![0u8; 150];
    create[..4].copy_from_slice(b"Room");
    host.send(ids::ROOM_CREATE, &create).await;
    let created = host.drain().await;
    let seen_create = watcher.drain().await;
    guest.drain().await;

    guest.send(ids::ROOM_JOIN, &1i32.to_be_bytes()).await;
    let joined = guest.drain().await;
    let seen_join = watcher.drain().await;
    [created, seen_create, joined, seen_join]
}

async fn rooms_answer_creation_and_join_on_their_own_ids<P, F>(
    title: Title,
    make: F,
    lobby_byte: u8,
) where
    P: TitleProfile + Send + Sync + 'static,
    F: Fn() -> P + Send + Copy + 'static,
{
    let [created, seen_create, joined, seen_join] = create_and_join(title, make, lobby_byte).await;
    assert!(
        ids_of(&created).contains(&0x4311),
        "{title:?} create: {:?}",
        ids_of(&created)
    );
    assert!(
        !ids_of(&created).contains(&ids::ROOM_JOIN_REPLY),
        "{title:?} create: {:?}",
        ids_of(&created)
    );
    assert!(
        ids_of(&joined).contains(&ids::ROOM_JOIN_REPLY),
        "{title:?} join: {:?}",
        ids_of(&joined)
    );
    assert!(
        !ids_of(&joined).contains(&0x4311),
        "{title:?} join: {:?}",
        ids_of(&joined)
    );
    // The lobby is told the room exists, and again when it fills.
    assert!(
        ids_of(&seen_create).contains(&0x4306),
        "{title:?} watcher: {:?}",
        ids_of(&seen_create)
    );
    assert!(
        ids_of(&seen_join).contains(&0x4306),
        "{title:?} watcher: {:?}",
        ids_of(&seen_join)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn pes6_answers_a_creation_on_4311_and_a_join_on_4321() {
    rooms_answer_creation_and_join_on_their_own_ids(Title::Pes6, Pes6Profile::new, 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pes2009_answers_a_creation_on_4311_and_a_join_on_4321() {
    rooms_answer_creation_and_join_on_their_own_ids(Title::Pes2009, Pes2009Profile::new, 0).await;
}
