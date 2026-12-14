//! A PES5 session over real sockets, from login to chat, through the runtime's
//! own dispatch.
//!
//! Every request here is built as the bytes a PES5 client sends, and every
//! answer is read back off the socket. That is the only level at which the
//! PES5 table can be shown to reach the World: `polyglot.rs` seats its PES5
//! players with World commands, so a lobby select or a room creation that
//! never parsed would pass it.
//!
//! The request bodies follow the PES5 session the recorded session accepted
//! (not kept in this repository), with the room
//! creation cut to the inferred PES5 layout.

use std::time::Duration;

use pes_era_fixedbinary::profile_pes5::{Pes5Profile, ROOM_CREATE_REPLY};
use pes_era_fixedbinary::{ids, pes5};
use pes_proto::{Decoder, Framing, Packet, Title, DEFAULT_MAX_BODY};
use pes_runtime::runtime::{read_loop, register_as, write_loop, Runtime, RuntimeHandle};
use pes_runtime::{PacketBuf, TitleProfile};
use pes_world::ids::{ConnId, LobbyId};
use pes_world::{Command, LobbyConfig, World};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A PES6 lobby first, so the PES5 lobbies do not start at id 1 and the
/// offset from a lobby's position to its id is exercised.
fn lobbies() -> Vec<LobbyConfig> {
    let lobby = |id: u16, name: &str, title: Title| LobbyConfig {
        id: LobbyId(id),
        name: name.into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title,
    };
    vec![
        lobby(1, "PES6 England", Title::Pes6),
        lobby(2, "PES5 England", Title::Pes5),
        lobby(3, "PES5 Italy", Title::Pes5),
    ]
}

/// The id of the first PES5 lobby, less one.
const PES5_LOBBY_OFFSET: u16 = 1;

struct Client {
    stream: TcpStream,
    decoder: Decoder,
    count: u32,
    /// Packets read past the one a caller waited for, kept for the next wait.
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

    /// Read until a packet with `id` arrives, returning everything up to and
    /// including it.
    async fn until(&mut self, id: u16) -> Vec<Packet> {
        let mut out = Vec::new();
        let mut pending = std::mem::take(&mut self.backlog);
        let mut buf = vec![0u8; 16384];
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(at) = pending.iter().position(|p| p.id == id) {
                let rest = pending.split_off(at + 1);
                out.extend(pending);
                self.backlog = rest;
                return out;
            }
            out.append(&mut pending);
            let read = tokio::time::timeout_at(deadline, self.stream.read(&mut buf)).await;
            let Ok(Ok(n)) = read else {
                panic!(
                    "no {id:#06x} arrived; got {:?}",
                    out.iter().map(|p| p.id).collect::<Vec<_>>()
                )
            };
            assert!(n > 0, "connection closed waiting for {id:#06x}");
            self.decoder.feed(&buf[..n]);
            while let Ok(Some(packet)) = self.decoder.next_packet() {
                pending.push(packet);
            }
        }
    }
}

async fn bind(handle: RuntimeHandle) -> u16 {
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
                let profile = Pes5Profile::new().with_lobby_offset(PES5_LOBBY_OFFSET);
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

/// `0x3003`: 64 bytes with the sixteen-byte credential at 32.
fn login_body(token: u8) -> Vec<u8> {
    let mut body = vec![0u8; 64];
    for (i, b) in body[32..48].iter_mut().enumerate() {
        *b = token.wrapping_add(i as u8);
    }
    body
}

/// `0x3020`: a slot byte, then the name.
fn create_profile_body(name: &str) -> Vec<u8> {
    let mut body = vec![0u8; 17];
    body[1..1 + name.len()].copy_from_slice(name.as_bytes());
    body
}

/// `0x4202` as the captured PES5 session sends it: the lobby's position, two
/// address and port pairs, and two trailing bytes.
fn lobby_select_body(position: u8, addr: &str, port: u16) -> Vec<u8> {
    let mut body = vec![0u8; 39];
    body[0] = position;
    body[1..1 + addr.len()].copy_from_slice(addr.as_bytes());
    body[17..19].copy_from_slice(&port.to_be_bytes());
    body[19..19 + addr.len()].copy_from_slice(addr.as_bytes());
    body[35..37].copy_from_slice(&(port + 1).to_be_bytes());
    body
}

/// `0x4310` in PES5's layout: a 32-byte name, a skipped byte, the
/// password flag, then the password.
fn create_room_body(name: &str) -> Vec<u8> {
    let mut body = vec![0u8; 50];
    body[..name.len()].copy_from_slice(name.as_bytes());
    body
}

/// `0x4400`: scope, four opaque bytes, a target profile, the text.
fn chat_body(scope: u16, target: i32, text: &str) -> Vec<u8> {
    let mut body = scope.to_be_bytes().to_vec();
    body.extend_from_slice(&[0, 0, 0, 0]);
    body.extend_from_slice(&target.to_be_bytes());
    body.extend_from_slice(text.as_bytes());
    body.push(0);
    body
}

/// The text of a PES5 `0x4402`, and who it names as its sender.
fn chat_line(packet: &Packet) -> (i32, String, String) {
    let b = &packet.body;
    let from = i32::from_be_bytes([b[5], b[6], b[7], b[8]]);
    let name = String::from_utf8_lossy(b[9..25].split(|x| *x == 0).next().unwrap()).into_owned();
    let text = String::from_utf8_lossy(
        b[pes5::CHAT_HEADER_LEN..]
            .split(|x| *x == 0)
            .next()
            .unwrap(),
    )
    .into_owned();
    (from, name, text)
}

async fn log_in(client: &mut Client, token: u8, name: &str) {
    client.send(ids::LOGIN_AUTH, &login_body(token)).await;
    let got = client.until(ids::LOGIN_AUTH_REPLY).await;
    assert_eq!(got.last().unwrap().body, vec![0, 0, 0, 0], "login accepted");
    client
        .send(ids::PROFILE_CREATE, &create_profile_body(name))
        .await;
    let got = client.until(0x3022).await;
    assert_eq!(
        got.last().unwrap().body,
        vec![0, 0, 0, 0],
        "profile created"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pes5_client_selects_a_lobby_creates_a_room_and_chats_over_the_wire() {
    let (mut runtime, handle) = Runtime::new(World::new(lobbies()), Pes5Profile::new(), 64);
    tokio::spawn(async move { runtime.run().await });
    let port = bind(handle).await;

    let mut a = Client::connect(port).await;
    let mut b = Client::connect(port).await;
    // Created in this order, so the World numbers them 1 and 2.
    log_in(&mut a, 0x10, "Alpha").await;
    log_in(&mut b, 0x20, "Bravo").await;

    // Exactly one `0x3004`: the reply is written directly, and the World's
    // own login message is not rendered a second time.
    assert!(a
        .drain()
        .await
        .iter()
        .all(|p| p.id != ids::LOGIN_AUTH_REPLY));

    for (client, id) in [(&mut a, 1i32), (&mut b, 2)] {
        client.send(ids::PROFILE_SELECT, &id.to_be_bytes()).await;
        let got = client.until(0x3042).await;
        assert_eq!(
            got.last().unwrap().body.len(),
            398,
            "PES5's profile-selected reply"
        );
    }

    // --- Lobby select ---
    //
    // Position 0 is the first lobby in the PES5 list, which is World lobby 2.
    a.send(ids::LOBBY_LIST_GET, &[0]).await;
    let list = a.until(0x4201).await.pop().unwrap();
    assert_eq!(
        &list.body[..2],
        &[0, 2],
        "two PES5 lobbies, the PES6 one withheld"
    );
    assert_eq!(&list.body[3..15], b"PES5 England");

    a.send(
        ids::LOBBY_SELECT,
        &lobby_select_body(0, "203.0.113.10", 5739),
    )
    .await;
    let joined = a.until(0x4203).await.pop().unwrap();
    assert_eq!(joined.body, vec![0, 0, 0, 0]);
    // Then its own player record, as the captured PES5 session shows it.
    let own = a.until(0x4220).await.pop().unwrap();
    assert_eq!(own.body, pes5::player_record(1, "Alpha", None));

    b.send(
        ids::LOBBY_SELECT,
        &lobby_select_body(0, "203.0.113.20", 5739),
    )
    .await;
    assert_eq!(b.until(0x4203).await.pop().unwrap().body, vec![0, 0, 0, 0]);
    // A is told B arrived, in PES5's 31-byte player record.
    let arrived = a.until(0x4220).await.pop().unwrap();
    assert_eq!(arrived.body, pes5::player_record(2, "Bravo", None));

    // Both are in the same lobby: the user list names both.
    b.send(ids::LOBBY_USER_LIST_GET, &[]).await;
    let users = b.until(0x4213).await;
    let rows: Vec<&Packet> = users.iter().filter(|p| p.id == 0x4212).collect();
    assert_eq!(rows.len(), 2, "{users:?}");
    assert!(rows.iter().all(|p| p.body.len() == pes5::PLAYER_RECORD_LEN));

    // --- Lobby chat ---
    a.send(
        ids::CHAT,
        &chat_body(pes5::CHAT_SCOPE_LOBBY, 0, "hello lobby"),
    )
    .await;
    for client in [&mut a, &mut b] {
        let line = client.until(ids::CHAT_REPLY).await.pop().unwrap();
        assert_eq!(line.body[0], 0, "a lobby line goes out with scope 0");
        assert_eq!(chat_line(&line), (1, "Alpha".into(), "hello lobby".into()));
    }

    // --- Room creation ---
    a.send(ids::ROOM_CREATE, &create_room_body("TestRoom"))
        .await;
    let created = a.until(ROOM_CREATE_REPLY).await.pop().unwrap();
    assert_eq!(created.body, vec![0, 0, 0, 0]);
    // The rest of the lobby is told about the room without asking.
    let announced = b.until(0x4306).await.pop().unwrap();
    let room = pes5::read_room_state(&announced.body).expect("a PES5 room record");
    assert_eq!(room.name, "TestRoom");
    assert!(!room.locked);
    assert_eq!(room.slots.len(), 1);
    assert_eq!(room.slots[0].profile, 1);

    // And it is in the room list.
    b.send(ids::ROOM_LIST_GET, &[]).await;
    let rooms = b.until(0x4303).await;
    let entries: Vec<&Packet> = rooms.iter().filter(|p| p.id == 0x4302).collect();
    assert_eq!(entries.len(), 1, "{rooms:?}");
    assert_eq!(&entries[0].body[6..14], b"TestRoom");

    // --- Room chat reaches the room and not the lobby ---
    a.send(ids::CHAT, &chat_body(pes5::CHAT_SCOPE_ROOM, 0, "in here"))
        .await;
    let line = a.until(ids::CHAT_REPLY).await.pop().unwrap();
    assert_eq!(chat_line(&line).2, "in here");
    assert!(
        b.drain().await.iter().all(|p| p.id != ids::CHAT_REPLY),
        "a room line leaked to the lobby",
    );

    // --- A private line reaches its target and its sender ---
    b.send(ids::CHAT, &chat_body(pes5::CHAT_SCOPE_PRIVATE, 1, "psst"))
        .await;
    for client in [&mut a, &mut b] {
        let line = client.until(ids::CHAT_REPLY).await.pop().unwrap();
        assert_eq!(chat_line(&line), (2, "Bravo".into(), "psst".into()));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pes5_room_name_taken_from_a_pes6_shaped_body_is_cut_at_thirty_two_bytes() {
    // Thirty-two bytes of name (inferred); a PES6-shaped request with
    // a longer name must not produce a room PES5's own record cannot hold.
    let (mut runtime, handle) = Runtime::new(World::new(lobbies()), Pes5Profile::new(), 64);
    tokio::spawn(async move { runtime.run().await });
    let port = bind(handle).await;
    let mut a = Client::connect(port).await;
    log_in(&mut a, 0x30, "Charlie").await;
    a.send(ids::PROFILE_SELECT, &1i32.to_be_bytes()).await;
    a.until(0x3042).await;
    a.send(
        ids::LOBBY_SELECT,
        &lobby_select_body(1, "203.0.113.30", 5739),
    )
    .await;
    a.until(0x4203).await;

    let mut body = vec![b'n'; 40];
    body.extend_from_slice(&[0; 25]);
    a.send(ids::ROOM_CREATE, &body).await;
    a.until(ROOM_CREATE_REPLY).await;
    a.send(ids::ROOM_LIST_GET, &[]).await;
    let rooms = a.until(0x4303).await;
    let entry = rooms
        .iter()
        .find(|p| p.id == 0x4302)
        .expect("the room is listed");
    let room = pes5::read_room_state(&{
        let mut b = entry.body.clone();
        b.resize(pes5::ROOM_STATE_LEN, 0);
        b
    })
    .unwrap();
    assert_eq!(room.name, "n".repeat(pes5::CREATE_ROOM_NAME_LEN));
}

#[test]
fn the_second_pes5_lobby_is_the_worlds_next_id() {
    // Position 1 in the list is the second lobby of this title.
    let profile = Pes5Profile::new().with_lobby_offset(PES5_LOBBY_OFFSET);
    let parsed = profile.parse(
        ConnId(1),
        &Packet::new(ids::LOBBY_SELECT, 1, lobby_select_body(1, "10.0.0.1", 1)),
    );
    match parsed {
        pes_runtime::Parsed::Command(Command::JoinLobbyReportingAddresses { lobby, .. }) => {
            assert_eq!(lobby, LobbyId(3))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn every_id_the_pes5_table_now_reads_is_answered_through_render() {
    // The requests wired here all reach a message PES5 renders. A render that
    // stayed silent would pass the parse tests and hang a client.
    use pes_world::command::Message;
    let p = Pes5Profile::new();
    for message in [
        Message::QuickMatchLegacyEmpty,
        Message::FriendList(vec![]),
        Message::InboxList(vec![]),
        Message::PlayerSearchResults(vec![]),
        Message::FavouritePlayerSet,
        Message::Settings {
            profile: pes_world::ids::ProfileId(1),
            blobs: vec![],
        },
        Message::RoomSettings(vec![1, 2, 3]),
        Message::PeerLocation { peer: None },
    ] {
        let mut out = PacketBuf::new();
        p.render(&message, &mut out);
        assert!(!out.is_empty(), "{message:?}");
    }
}
