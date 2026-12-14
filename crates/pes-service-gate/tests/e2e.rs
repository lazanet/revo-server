//! The news service over a real socket.
//!
//! `verified.rs` proves the bodies are right. This proves they reach a client
//! through the shared runtime: framed, obfuscated, digested, and coalesced into
//! one write per turn.

use pes_era_fixedbinary::ids;
use pes_proto::{Decoder, Packet, Title, DEFAULT_MAX_BODY};
use pes_runtime::runtime::{read_loop, register, write_loop, Runtime, RuntimeHandle};
use pes_service_gate::{FixedClock, NewsConfig, NewsItem, NewsProfile};
use pes_world::{ConnId, World};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const T: u32 = 1_632_733_000;

fn profile() -> NewsProfile<FixedClock> {
    let config = NewsConfig::single_host(Title::Pes6, "192.0.2.10", "Test", 20200, 20201, 20202)
        .with_news(vec![NewsItem::new("Welcome", "Have fun")]);
    NewsProfile::new(Title::Pes6, config, FixedClock(T))
}

/// Start the service on an ephemeral port.
///
/// The World is empty and stays empty: every handler answers from configuration.
/// What the runtime provides here is the codec, the outbox and write coalescing.
async fn serve() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let (mut rt, handle) = Runtime::new(World::new([]), profile(), 256);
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

    async fn send(&mut self, id: u16) {
        let wire = pes_proto::encode(id, self.count, &[]);
        self.count += 1;
        self.stream.write_all(&wire).await.expect("write");
    }

    /// Read once, then drain whatever that read contained.
    ///
    /// Returning the read count is the point: a three-packet reply arriving in
    /// one read is what coalescing is for.
    async fn read_burst(&mut self) -> (usize, Vec<Packet>) {
        let mut buf = vec![0u8; 8192];
        let n = tokio::time::timeout(
            tokio::time::Duration::from_millis(1000),
            self.stream.read(&mut buf),
        )
        .await
        .expect("no reply within a second")
        .expect("read");
        self.decoder.feed(&buf[..n]);
        let mut got = Vec::new();
        while let Some(p) = self.decoder.next_packet().expect("valid stream") {
            got.push(p);
        }
        (n, got)
    }
}

#[tokio::test]
async fn a_client_gets_the_server_list_over_a_socket() {
    let addr = serve().await;
    let mut c = Client::connect(addr).await;
    c.send(ids::SERVER_LIST_GET).await;

    let (_, got) = c.read_burst().await;
    let ids: Vec<u16> = got.iter().map(|p| p.id).collect();
    assert_eq!(ids, vec![0x2002, 0x2003, 0x2004]);
    assert_eq!(got[1].body.len(), 183, "three 61-byte records");
}

#[tokio::test]
async fn a_three_packet_reply_arrives_in_one_read() {
    // The coalescing claim, checked rather than asserted. Three packets appended
    // during one turn must leave as one write, or the syscall budget in
    // `docs/architecture-review.md` is fiction.
    let addr = serve().await;
    let mut c = Client::connect(addr).await;
    c.send(ids::SERVER_LIST_GET).await;

    let (bytes_in_first_read, got) = c.read_burst().await;
    assert_eq!(got.len(), 3);
    let total: usize = got.iter().map(|p| 24 + p.body.len()).sum();
    assert_eq!(
        bytes_in_first_read, total,
        "all three packets in a single read"
    );
}

#[tokio::test]
async fn packet_counters_increment_across_a_reply() {
    let addr = serve().await;
    let mut c = Client::connect(addr).await;
    c.send(ids::NEWS_GET).await;

    let (_, got) = c.read_burst().await;
    let counts: Vec<u32> = got.iter().map(|p| p.count).collect();
    assert_eq!(
        counts,
        vec![1, 2, 3],
        "the counter advances per packet, not per reply"
    );
}

#[tokio::test]
async fn several_requests_on_one_connection_are_each_answered() {
    let addr = serve().await;
    let mut c = Client::connect(addr).await;

    for (request, expected) in [
        (ids::SERVER_LIST_GET, vec![0x2002u16, 0x2003, 0x2004]),
        (ids::TIME_GET, vec![0x2007]),
        (ids::NEWS_GET, vec![0x2009, 0x200a, 0x200b]),
        (ids::WEB_SERVER_LIST_GET, vec![0x2201, 0x2203]),
    ] {
        c.send(request).await;
        let (_, got) = c.read_burst().await;
        let ids: Vec<u16> = got.iter().map(|p| p.id).collect();
        assert_eq!(ids, expected, "reply to {request:#06x}");
    }
}

#[tokio::test]
async fn a_heartbeat_is_echoed_on_this_service_too() {
    // Heartbeats arrive on every service, so this one has to answer them even
    // though it holds no session state.
    let addr = serve().await;
    let mut c = Client::connect(addr).await;
    c.send(ids::HEARTBEAT).await;

    let (_, got) = c.read_burst().await;
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, ids::HEARTBEAT);
}

#[tokio::test]
async fn a_packet_for_another_service_does_not_close_the_connection() {
    // A client pointed at the wrong port should show up in the coverage report
    // rather than being disconnected, so the misconfiguration is diagnosable.
    let addr = serve().await;
    let mut c = Client::connect(addr).await;
    c.send(ids::ROOM_LIST_GET).await;
    c.send(ids::TIME_GET).await;

    let (_, got) = c.read_burst().await;
    assert_eq!(got.len(), 1, "the room list is recorded, not answered");
    assert_eq!(
        got[0].id, 0x2007,
        "and the connection still serves the next request"
    );
}

#[test]
fn the_clients_goodbye_is_named_on_both_news_dialects() {
    // READ from pes5.exe: `0x845ea0` sends `0x0003` with an empty body and
    // closes the socket, every time the client leaves the news service.
    // `stateless_loop` stays quiet about a packet only when it parses to
    // `Disconnected`; anything else is logged as a frame it cannot name.
    use pes_runtime::{Parsed, TitleProfile};
    use pes_world::Command;
    for title in [Title::Pes5, Title::Pes6] {
        let config = NewsConfig::single_host(title, "192.0.2.10", "Test", 20200, 20201, 20202);
        let news = NewsProfile::new(title, config, FixedClock(T));
        let goodbye = Packet {
            id: ids::DISCONNECT,
            count: 1,
            body: Vec::new(),
        };
        let mut out = pes_runtime::PacketBuf::new();
        assert!(
            !news.handle_directly(&goodbye, &mut out),
            "{title:?}: nothing is answered"
        );
        assert!(
            matches!(
                news.parse(ConnId(1), &goodbye),
                Parsed::Command(Command::Disconnected { .. })
            ),
            "{title:?}: 0x0003 is the goodbye"
        );
    }
}
