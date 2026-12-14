//! What waits for a writer is counted, and is no longer counted once it goes.
//!
//! The runtime stops taking new work while too many bytes wait for writers
//! (`QUEUED_BYTES_LIMIT`), so the count has to fall again however a buffer
//! leaves its queue: written, or dropped with a connection. One test in its
//! own process, because the count is process-wide.

use std::time::Duration;

use pes_proto::{encode_with, Framing, Packet, DEFAULT_MAX_BODY};
use pes_runtime::runtime::{queued_bytes, read_loop, register};
use pes_runtime::{PacketBuf, Parsed, RequestKey, Runtime, TitleProfile};
use pes_world::command::Message;
use pes_world::ids::{ConnId, LobbyId};
use pes_world::World;
use tokio::io::AsyncWriteExt;

const ECHO: u16 = 0x0005;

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

#[tokio::test]
async fn queued_bytes_rise_with_an_undrained_writer_and_fall_when_it_goes() {
    let world = World::new([pes_world::world::LobbyConfig {
        id: LobbyId(1),
        name: "Test".into(),
        capacity: 50,
        max_rooms: 10,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]);
    let (mut rt, handle) = Runtime::new(world, EchoProfile, 256);
    tokio::spawn(async move { rt.run().await });
    assert_eq!(queued_bytes(), 0);

    let conn = ConnId(1);
    let undrained = register(&handle, conn).await.expect("running");
    let (mut client, server) = tokio::io::duplex(1 << 16);
    let (rd, _wr) = tokio::io::split(server);
    let h = handle.clone();
    tokio::spawn(async move {
        read_loop(rd, conn, &EchoProfile, &h, DEFAULT_MAX_BODY).await;
    });
    let body = vec![7u8; 1000];
    client
        .write_all(&encode_with(&Framing::PES6, ECHO, 1, &body))
        .await
        .unwrap();

    let waited = tokio::time::timeout(Duration::from_secs(10), async {
        while queued_bytes() < body.len() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "the echo was never counted as queued");

    drop(undrained);
    let waited = tokio::time::timeout(Duration::from_secs(10), async {
        while queued_bytes() != 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(
        waited.is_ok(),
        "the count stayed up after the queue was dropped"
    );
}
