//! A connection the runtime has closed is no longer read.
//!
//! The runtime closes a connection by dropping its writer. The read half is a
//! separate task, and it has to stop too, or a client the runtime gave up on
//! keeps having its frames decoded and its commands applied for as long as it
//! keeps the socket open.

use std::time::Duration;

use pes_proto::{encode_with, Framing, Packet, DEFAULT_MAX_BODY};
use pes_runtime::runtime::{read_loop, register, WRITER_QUEUE_DEPTH};
use pes_runtime::{PacketBuf, Parsed, RequestKey, Runtime, TitleProfile};
use pes_world::command::Message;
use pes_world::ids::{ConnId, LobbyId};
use pes_world::World;
use tokio::io::AsyncWriteExt;

const ECHO: u16 = 0x0005;

/// Echoes one id without the World, so every frame the client sends is a
/// buffer for its writer.
struct EchoProfile;

impl TitleProfile for EchoProfile {
    fn framing(&self) -> &Framing {
        &Framing::PES6
    }
    fn variant(&self) -> pes_proto::Title {
        pes_proto::Title::Pes6
    }
    fn render(&self, _: &Message, _: &mut PacketBuf) {}
    fn parse(&self, _: ConnId, packet: &Packet) -> Parsed {
        Parsed::Unhandled(RequestKey::Id(packet.id))
    }
    fn handle_directly(&self, packet: &Packet, out: &mut PacketBuf) -> bool {
        if packet.id == ECHO {
            out.push(ECHO, &packet.body);
            return true;
        }
        false
    }
}

fn world() -> World {
    World::new([pes_world::world::LobbyConfig {
        id: LobbyId(1),
        name: "Test".into(),
        capacity: 50,
        max_rooms: 10,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }])
}

/// The writer is never drained, so the runtime drops the connection as stalled
/// once its queue fills, while the client keeps its end open and keeps sending.
#[tokio::test]
async fn a_read_loop_stops_once_the_runtime_closes_its_connection() {
    let (mut rt, handle) = Runtime::new(world(), EchoProfile, 256);
    tokio::spawn(async move { rt.run().await });

    let conn = ConnId(1);
    let undrained = register(&handle, conn)
        .await
        .expect("the runtime is running");
    let (mut client, server) = tokio::io::duplex(1 << 20);
    let (rd, _wr) = tokio::io::split(server);
    let h = handle.clone();
    let reader = tokio::spawn(async move {
        read_loop(rd, conn, &EchoProfile, &h, DEFAULT_MAX_BODY).await;
    });

    let frame = encode_with(&Framing::PES6, ECHO, 1, &[1, 2, 3, 4]);
    // One frame per turn, so each is its own buffer for the writer's queue.
    for _ in 0..WRITER_QUEUE_DEPTH * 4 {
        if reader.is_finished() {
            break;
        }
        client.write_all(&frame).await.expect("the pipe has room");
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    tokio::time::timeout(Duration::from_secs(15), reader)
        .await
        .expect("the read loop ended although the client never closed its end")
        .expect("and did not panic");
    drop(undrained);
}

/// A connection the runtime has not closed is read until its peer closes, as
/// before.
#[tokio::test]
async fn a_read_loop_the_runtime_has_not_closed_reads_until_the_peer_closes() {
    let (mut rt, handle) = Runtime::new(world(), EchoProfile, 256);
    tokio::spawn(async move { rt.run().await });

    let conn = ConnId(1);
    let mut writer = register(&handle, conn)
        .await
        .expect("the runtime is running");
    let (mut client, server) = tokio::io::duplex(1 << 16);
    let (rd, _wr) = tokio::io::split(server);
    let h = handle.clone();
    let reader = tokio::spawn(async move {
        read_loop(rd, conn, &EchoProfile, &h, DEFAULT_MAX_BODY).await;
    });

    client
        .write_all(&encode_with(&Framing::PES6, ECHO, 1, &[9]))
        .await
        .unwrap();
    let echoed = tokio::time::timeout(Duration::from_secs(15), writer.recv())
        .await
        .expect("answered")
        .expect("the connection is open");
    assert!(!echoed.is_empty());
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !reader.is_finished(),
        "still reading while the peer is connected"
    );

    drop(client);
    tokio::time::timeout(Duration::from_secs(15), reader)
        .await
        .expect("ends when the peer closes")
        .unwrap();
}
