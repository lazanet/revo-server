//! Load harness for the TURN server: synthetic clients speaking the real
//! protocol (Allocate with the long-term challenge, CreatePermission,
//! ChannelBind, then ChannelData in a full mesh) against the real
//! [`TurnServer`], over UDP, TLS and DTLS.
//!
//! The server runs on its own single-threaded runtime on a named thread, so
//! that thread's scheduled time (`/proc/thread-self/schedstat`, which on the
//! loopback includes the kernel's work for the sockets it touches) and its
//! allocation count are exactly the server's, whatever the clients cost on
//! their own threads. The `#[ignore]`d `turn_load_report` prints the tables
//! recorded in `docs/konami-turn.md` (run it with `--release -- --ignored
//! --nocapture`). The ordinary tests are the regression guards: a budget on
//! allocations and CPU per relayed packet, and a digest of the data-plane
//! bytes a legitimate client receives.

use crate::server::tls_tests::{connector, dtls_engine};
use crate::server::{credentials, now_secs, Config, Shared, TlsListen, TurnServer};
use crate::stream::Framer;
use crate::stun::{self, Builder, Class, Message};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{mpsc, oneshot};

/// Counts allocations per thread, so the server thread's figure is exact
/// while the clients allocate on theirs.
struct Counting;

thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
}

pub(crate) fn allocations() -> u64 {
    ALLOCS.try_with(Cell::get).unwrap_or(0)
}

// SAFETY: forwards to the system allocator unchanged; the counter is a
// const-initialised thread-local `Cell` that never allocates.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

const SECRET: &[u8] = b"load secret";

/// Scheduled time of the calling thread.
/// User and system time (ms) and voluntary context switches of the calling
/// thread, from `/proc/thread-self`. Ticks are 10 ms.
fn thread_split() -> (f64, f64, u64) {
    let stat = std::fs::read_to_string("/proc/thread-self/stat").unwrap_or_default();
    let after = stat.rsplit_once(')').map(|(_, r)| r).unwrap_or("");
    let f: Vec<&str> = after.split_whitespace().collect();
    let tick = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) * 10.0;
    let status = std::fs::read_to_string("/proc/thread-self/status").unwrap_or_default();
    let vcsw = status
        .lines()
        .find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    (tick(11), tick(12), vcsw)
}

fn thread_cpu_ns() -> u64 {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|f| f.parse().ok()))
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug)]
struct Snap {
    cpu_ns: u64,
    user_ms: f64,
    sys_ms: f64,
    vcsw: u64,
    allocs: u64,
}

struct Server {
    udp: SocketAddr,
    tls: SocketAddr,
    shared: Arc<Shared>,
    ctl: mpsc::UnboundedSender<oneshot::Sender<Snap>>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    fn start(max_allocations: usize, relay_first: u16) -> Self {
        let (addr_tx, addr_rx) = std::sync::mpsc::channel();
        let (ctl_tx, mut ctl_rx) = mpsc::unbounded_channel::<oneshot::Sender<Snap>>();
        let (stop_tx, stop_rx) = oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("turn-under-load".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                rt.block_on(async move {
                    let localhost = "127.0.0.1".parse().unwrap();
                    let id = crate::tls::identity(None, localhost).unwrap();
                    let cfg = Config {
                        bind: "127.0.0.1:0".parse().unwrap(),
                        advertise_ip: localhost,
                        relay_ports: (relay_first, relay_first + 499),
                        realm: "pes".into(),
                        secret: SECRET.to_vec(),
                        max_lifetime: 600,
                        max_allocations,
                        tls: Some(TlsListen {
                            bind: "127.0.0.1:0".parse().unwrap(),
                            config: crate::tls::tls_config(&id).unwrap(),
                        }),
                        dtls: Some(crate::tls::dtls_certificate(&id, localhost).unwrap().0),
                    };
                    let server = TurnServer::bind(cfg).await.unwrap();
                    addr_tx
                        .send((
                            server.local_addr().unwrap(),
                            server.tls_local_addr().unwrap().unwrap(),
                            server.shared(),
                        ))
                        .unwrap();
                    tokio::spawn(async move {
                        while let Some(reply) = ctl_rx.recv().await {
                            let _ = reply.send({
                                let (user_ms, sys_ms, vcsw) = thread_split();
                                Snap {
                                    cpu_ns: thread_cpu_ns(),
                                    user_ms,
                                    sys_ms,
                                    vcsw,
                                    allocs: allocations(),
                                }
                            });
                        }
                    });
                    tokio::select! {
                        _ = server.run() => {}
                        _ = stop_rx => {}
                    }
                });
            })
            .unwrap();
        let (udp, tls, shared) = addr_rx.recv().unwrap();
        Self {
            udp,
            tls,
            shared,
            ctl: ctl_tx,
            stop: Some(stop_tx),
            thread: Some(thread),
        }
    }

    async fn snap(&self) -> Snap {
        let (tx, rx) = oneshot::channel();
        self.ctl.send(tx).unwrap();
        rx.await.unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Udp,
    Tls,
    Dtls,
}

/// One client's transport to the server.
struct Link {
    kind: Kind,
    server: SocketAddr,
    udp: Option<UdpSocket>,
    tls: Option<tokio_rustls::client::TlsStream<TcpStream>>,
    framer: Framer,
    dtls: Option<dimpl::Dtls>,
    connected: bool,
    queue: VecDeque<Vec<u8>>,
}

impl Link {
    async fn connect(kind: Kind, srv: &Server) -> Self {
        let mut link = Self {
            kind,
            server: srv.udp,
            udp: None,
            tls: None,
            framer: Framer::default(),
            dtls: None,
            connected: false,
            queue: VecDeque::new(),
        };
        match kind {
            Kind::Udp => link.udp = Some(UdpSocket::bind("127.0.0.1:0").await.unwrap()),
            Kind::Tls => {
                let tcp = TcpStream::connect(srv.tls).await.unwrap();
                tcp.set_nodelay(true).unwrap();
                let name = rustls::pki_types::ServerName::try_from("127.0.0.1").unwrap();
                link.tls = Some(connector().connect(name, tcp).await.expect("tls"));
            }
            Kind::Dtls => {
                link.udp = Some(UdpSocket::bind("127.0.0.1:0").await.unwrap());
                link.dtls = Some(dtls_engine(true));
                let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
                let mut buf = vec![0u8; 4096];
                while !link.connected {
                    let next = link.drain().await;
                    if link.connected {
                        break;
                    }
                    tokio::select! {
                        got = link.udp.as_ref().unwrap().recv_from(&mut buf) => {
                            let (n, _) = got.unwrap();
                            link.dtls.as_mut().unwrap().handle_packet(&buf[..n]).unwrap();
                        }
                        _ = tokio::time::sleep_until(tokio::time::Instant::from_std(next)) => {
                            link.dtls.as_mut().unwrap().handle_timeout(Instant::now()).unwrap();
                        }
                        _ = tokio::time::sleep_until(deadline) => panic!("dtls handshake stalled"),
                    }
                }
            }
        }
        link
    }

    /// Run the DTLS engine to its next timer: packets out, data queued.
    async fn drain(&mut self) -> Instant {
        let mut buf = vec![0u8; 4096];
        let mut packets = Vec::new();
        let next = loop {
            match self.dtls.as_mut().unwrap().poll_output(&mut buf) {
                dimpl::Output::Packet(p) => packets.push(p.to_vec()),
                dimpl::Output::Timeout(at) => break at,
                dimpl::Output::Connected => self.connected = true,
                dimpl::Output::ApplicationData(d) => self.queue.push_back(d.to_vec()),
                _ => {}
            }
        };
        for p in packets {
            self.udp
                .as_ref()
                .unwrap()
                .send_to(&p, self.server)
                .await
                .unwrap();
        }
        next
    }

    async fn send(&mut self, bytes: &[u8]) {
        match self.kind {
            Kind::Udp => {
                self.udp
                    .as_ref()
                    .unwrap()
                    .send_to(bytes, self.server)
                    .await
                    .unwrap();
            }
            Kind::Tls => {
                let tls = self.tls.as_mut().unwrap();
                tls.write_all(bytes).await.unwrap();
                tls.flush().await.unwrap();
            }
            Kind::Dtls => {
                self.dtls
                    .as_mut()
                    .unwrap()
                    .send_application_data(bytes)
                    .unwrap();
                self.drain().await;
            }
        }
    }

    /// The next message the server sent. Cancel-safe: state lives in `self`
    /// and the only await that can be dropped is a socket read.
    async fn recv(&mut self) -> Vec<u8> {
        let mut buf = [0u8; 4096];
        loop {
            if let Some(m) = self.queue.pop_front() {
                return m;
            }
            match self.kind {
                Kind::Udp => {
                    let (n, _) = self
                        .udp
                        .as_ref()
                        .unwrap()
                        .recv_from(&mut buf)
                        .await
                        .unwrap();
                    return buf[..n].to_vec();
                }
                Kind::Tls => {
                    if let Some(f) = self.framer.next_frame().expect("framed") {
                        return f;
                    }
                    let n = self.tls.as_mut().unwrap().read(&mut buf).await.unwrap();
                    assert!(n > 0, "the server closed the stream");
                    self.framer.push(&buf[..n]);
                }
                Kind::Dtls => {
                    let (n, _) = self
                        .udp
                        .as_ref()
                        .unwrap()
                        .recv_from(&mut buf)
                        .await
                        .unwrap();
                    self.dtls
                        .as_mut()
                        .unwrap()
                        .handle_packet(&buf[..n])
                        .unwrap();
                    self.drain().await;
                }
            }
        }
    }

    async fn roundtrip(&mut self, bytes: &[u8]) -> Message {
        self.send(bytes).await;
        let raw = tokio::time::timeout(Duration::from_secs(10), self.recv())
            .await
            .expect("a reply in time");
        Message::parse(&raw).expect("a STUN reply")
    }
}

struct Peer {
    link: Link,
    user: String,
    key: [u8; 16],
    realm: String,
    nonce: String,
    relayed: SocketAddr,
}

impl Peer {
    fn signed(&self, b: Builder) -> Vec<u8> {
        let mut m = b
            .text(stun::ATTR_USERNAME, &self.user)
            .text(stun::ATTR_REALM, &self.realm)
            .text(stun::ATTR_NONCE, &self.nonce)
            .finish_with_integrity(&self.key);
        stun::append_fingerprint(&mut m);
        m
    }

    async fn allocate(kind: Kind, srv: &Server, pid: i64) -> Self {
        let mut link = Link::connect(kind, srv).await;
        let c = credentials(SECRET, pid, now_secs(), 3600);
        let key = stun::long_term_key(&c.id, "pes", &c.pw);
        let first = link.roundtrip(&stun::tests::PES2021_ALLOCATE).await;
        assert_eq!(first.typ, 0x0113);
        let mut peer = Self {
            link,
            user: c.id,
            key,
            realm: first.text(stun::ATTR_REALM).unwrap(),
            nonce: first.text(stun::ATTR_NONCE).unwrap(),
            relayed: "0.0.0.0:0".parse().unwrap(),
        };
        let req = peer.signed(
            Builder::new(stun::ALLOCATE, Class::Request, [2; 12])
                .u32(stun::ATTR_LIFETIME, 600)
                .raw(stun::ATTR_REQUESTED_TRANSPORT, &[17, 0, 0, 0]),
        );
        let ok = peer.link.roundtrip(&req).await;
        assert_eq!(ok.typ, 0x0103, "allocation granted");
        peer.relayed = ok.xor_address(stun::ATTR_XOR_RELAYED_ADDRESS).unwrap();
        peer
    }

    /// Permit and bind a channel to each of `others`, channel `0x4000 + i`
    /// for the peer at room index `i`.
    async fn connect_mesh(&mut self, others: &[(usize, SocketAddr)]) {
        for (i, addr) in others {
            let req = self.signed(
                Builder::new(stun::CREATE_PERMISSION, Class::Request, [3; 12])
                    .xor_address(stun::ATTR_XOR_PEER_ADDRESS, *addr),
            );
            assert_eq!(self.link.roundtrip(&req).await.typ, 0x0108);
            let mut number = (0x4000 + *i as u16).to_be_bytes().to_vec();
            number.extend_from_slice(&[0, 0]);
            let req = self.signed(
                Builder::new(stun::CHANNEL_BIND, Class::Request, [4; 12])
                    .raw(stun::ATTR_CHANNEL_NUMBER, &number)
                    .xor_address(stun::ATTR_XOR_PEER_ADDRESS, *addr),
            );
            assert_eq!(self.link.roundtrip(&req).await.typ, 0x0109);
        }
    }
}

/// CHOSEN: a game datagram of 100 bytes, and 60 of them a second to each
/// other member of the room (a 60 Hz simulation step in a full mesh).
const PAYLOAD: usize = 100;
const PERIOD: Duration = Duration::from_micros(16_667);

#[derive(Default)]
struct Outcome {
    sent: u64,
    received: u64,
    latencies_us: Vec<u32>,
}

/// Send the mesh traffic for `run`, then listen a little longer for what is
/// still in flight.
async fn drive(mut peer: Peer, chans: Vec<u16>, epoch: Instant, run: Duration) -> Outcome {
    let mut out = Outcome::default();
    // Clients do not step in lockstep; a shared phase would burst a whole
    // room's datagrams into the socket buffer at once.
    let mut r = [0u8; 4];
    getrandom::fill(&mut r).unwrap();
    let phase = PERIOD.mul_f64(f64::from(u32::from_le_bytes(r)) / f64::from(u32::MAX));
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + phase, PERIOD);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let end = tokio::time::Instant::now() + run;
    let mut seq = 0u32;
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if tokio::time::Instant::now() >= end {
                    break;
                }
                let stamp = epoch.elapsed().as_micros() as u64;
                for chan in &chans {
                    let mut frame = Vec::with_capacity(4 + PAYLOAD);
                    frame.extend_from_slice(&chan.to_be_bytes());
                    frame.extend_from_slice(&(PAYLOAD as u16).to_be_bytes());
                    frame.extend_from_slice(&stamp.to_be_bytes());
                    frame.extend_from_slice(&seq.to_be_bytes());
                    frame.resize(4 + PAYLOAD, 0xa5);
                    if peer.link.kind == Kind::Tls {
                        crate::stream::pad(&mut frame);
                    }
                    peer.link.send(&frame).await;
                    out.sent += 1;
                }
                seq += 1;
            }
            m = peer.link.recv() => note(&mut out, &m, epoch),
        }
    }
    let grace = tokio::time::Instant::now() + Duration::from_millis(400);
    while let Ok(m) = tokio::time::timeout_at(grace, peer.link.recv()).await {
        note(&mut out, &m, epoch);
    }
    out
}

fn note(out: &mut Outcome, m: &[u8], epoch: Instant) {
    if m.len() >= 4 + 8 && (0x40..0x80).contains(&m[0]) {
        let stamp = u64::from_be_bytes(m[4..12].try_into().unwrap());
        let now = epoch.elapsed().as_micros() as u64;
        out.latencies_us.push(now.saturating_sub(stamp) as u32);
        out.received += 1;
    }
}

pub(crate) struct Report {
    kind: Kind,
    rooms: usize,
    size: usize,
    wall: Duration,
    sent: u64,
    received: u64,
    cpu_ms_per_s: f64,
    relay_reads: u64,
    user_ms_per_s: f64,
    sys_ms_per_s: f64,
    wakeups_per_packet: f64,
    allocs_per_packet: f64,
    p50: u32,
    p99: u32,
    max: u32,
}

impl Report {
    fn in_per_s(&self) -> f64 {
        self.sent as f64 / self.wall.as_secs_f64()
    }
    fn loss(&self) -> f64 {
        1.0 - self.received as f64 / self.sent.max(1) as f64
    }
}

pub(crate) async fn run_scenario(kind: Kind, rooms: usize, size: usize, secs: u64) -> Report {
    let total = rooms * size;
    let srv = Arc::new(Server::start(total + 8, 46000));
    let mut setup = Vec::new();
    for i in 0..total {
        let srv = srv.clone();
        setup.push(tokio::spawn(async move {
            Peer::allocate(kind, &srv, i as i64 + 1).await
        }));
    }
    let mut peers = Vec::new();
    for h in setup {
        peers.push(h.await.unwrap());
    }
    let relayed: Vec<SocketAddr> = peers.iter().map(|p| p.relayed).collect();
    let mut meshed = Vec::new();
    for (i, mut peer) in peers.into_iter().enumerate() {
        let room = i / size;
        let others: Vec<(usize, SocketAddr)> = (0..size)
            .map(|j| room * size + j)
            .filter(|g| *g != i)
            .map(|g| (g % size, relayed[g]))
            .collect();
        meshed.push(tokio::spawn(async move {
            peer.connect_mesh(&others).await;
            let chans: Vec<u16> = others.iter().map(|(j, _)| 0x4000 + *j as u16).collect();
            (peer, chans)
        }));
    }
    let mut ready = Vec::new();
    for h in meshed {
        ready.push(h.await.unwrap());
    }
    let epoch = Instant::now();
    let before = srv.snap().await;
    let reads_before = srv
        .shared
        .relay_reads
        .load(std::sync::atomic::Ordering::Relaxed);
    let t0 = Instant::now();
    let run = Duration::from_secs(secs);
    let handles: Vec<_> = ready
        .into_iter()
        .map(|(peer, chans)| tokio::spawn(drive(peer, chans, epoch, run)))
        .collect();
    let mut sent = 0;
    let mut received = 0;
    let mut lat: Vec<u32> = Vec::new();
    // The window ends when the senders stop, before the grace period.
    tokio::time::sleep(run).await;
    let wall = t0.elapsed();
    let after = srv.snap().await;
    for h in handles {
        let o = h.await.unwrap();
        sent += o.sent;
        received += o.received;
        lat.extend(o.latencies_us);
    }
    let done = srv.snap().await;
    let relay_reads = srv
        .shared
        .relay_reads
        .load(std::sync::atomic::Ordering::Relaxed)
        - reads_before;
    lat.sort_unstable();
    let pick = |q: f64| {
        lat.get(((lat.len() as f64 - 1.0) * q) as usize)
            .copied()
            .unwrap_or(0)
    };
    Report {
        kind,
        rooms,
        size,
        wall,
        sent,
        received,
        cpu_ms_per_s: (after.cpu_ns - before.cpu_ns) as f64 / 1e6 / wall.as_secs_f64(),
        relay_reads,
        user_ms_per_s: (after.user_ms - before.user_ms) / wall.as_secs_f64(),
        sys_ms_per_s: (after.sys_ms - before.sys_ms) / wall.as_secs_f64(),
        wakeups_per_packet: (after.vcsw - before.vcsw) as f64 / (sent.max(1) as f64),
        allocs_per_packet: (done.allocs - before.allocs) as f64 / (sent.max(1) as f64),
        p50: pick(0.50),
        p99: pick(0.99),
        max: lat.last().copied().unwrap_or(0),
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(8)
        .enable_all()
        .build()
        .unwrap()
}

/// `cargo test --release -p pes-turn -- --ignored --nocapture turn_load_report`
#[test]
#[ignore]
fn turn_load_report() {
    println!(
        "| Transport | Rooms x players | In/s | Server CPU ms/s | of which user / system | Wakeups per packet | Allocs per packet | Latency p50 / p99 / max (us) | Lost |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    let rt = runtime();
    let only = std::env::var("TURN_LOAD_KINDS").unwrap_or_else(|_| "udp,tls,dtls".into());
    for kind in [Kind::Udp, Kind::Tls, Kind::Dtls] {
        let name = format!("{kind:?}").to_lowercase();
        if !only.contains(&name) {
            continue;
        }
        let secs = std::env::var("TURN_LOAD_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(4);
        let only_scen = std::env::var("TURN_LOAD_SCEN").ok();
        for (rooms, size) in [(1, 2), (1, 4), (1, 8), (1, 22), (10, 4)] {
            if only_scen
                .as_ref()
                .is_some_and(|s| *s != format!("{rooms}x{size}"))
            {
                continue;
            }
            let r = rt.block_on(run_scenario(kind, rooms, size, secs));
            println!(
                "| {} | {} x {} | {:.0} | {:.1} | {:.0} / {:.0} | {:.2} | {:.1} | {} / {} / {} | {:.2}% |",
                name,
                r.rooms,
                r.size,
                r.in_per_s(),
                r.cpu_ms_per_s,
                r.user_ms_per_s,
                r.sys_ms_per_s,
                r.wakeups_per_packet,
                r.allocs_per_packet,
                r.p50,
                r.p99,
                r.max,
                r.loss() * 100.0
            );
            let _ = r.kind;
        }
    }
}

/// The data-plane bytes a legitimate client receives: ChannelData frames as
/// sent, and Data indications reduced to what carries meaning (type, peer
/// address without its random port, payload), since their transaction id is
/// random. Digested per client in arrival order. The same on every
/// transport, because ChannelData comes out of the stream framer unpadded.
async fn data_plane_digest(kind: Kind, relay_first: u16) -> String {
    let srv = Server::start(8, relay_first);
    let mut a = Peer::allocate(kind, &srv, 1).await;
    let mut b = Peer::allocate(kind, &srv, 2).await;
    let mut c = Peer::allocate(kind, &srv, 3).await;
    a.connect_mesh(&[(1, b.relayed), (2, c.relayed)]).await;
    b.connect_mesh(&[(0, a.relayed)]).await;
    // C may receive from A but has no channel for it: Data indications.
    let perm = c.signed(
        Builder::new(stun::CREATE_PERMISSION, Class::Request, [3; 12])
            .xor_address(stun::ATTR_XOR_PEER_ADDRESS, a.relayed),
    );
    assert_eq!(c.link.roundtrip(&perm).await.typ, 0x0108);

    let sizes = [1usize, 3, 4, 5, 64, 100, 101, 1000];
    let mut seen: [Vec<u8>; 3] = Default::default();
    for (n, size) in sizes.iter().enumerate() {
        let payload: Vec<u8> = (0..*size).map(|i| (i * 7 + n) as u8).collect();
        for chan in [0x4001u16, 0x4002] {
            let mut f = chan.to_be_bytes().to_vec();
            f.extend_from_slice(&(payload.len() as u16).to_be_bytes());
            f.extend_from_slice(&payload);
            if a.link.kind == Kind::Tls {
                crate::stream::pad(&mut f);
            }
            a.link.send(&f).await;
            let who = if chan == 0x4001 { &mut b } else { &mut c };
            let got = tokio::time::timeout(Duration::from_secs(5), who.link.recv())
                .await
                .expect("relayed");
            let idx = if chan == 0x4001 { 1 } else { 2 };
            if got[0] & 0xc0 == 0x40 {
                seen[idx].extend_from_slice(&got);
            } else {
                let m = Message::parse(&got).expect("a Data indication");
                seen[idx].extend_from_slice(&m.typ.to_be_bytes());
                seen[idx].extend_from_slice(m.attr(stun::ATTR_DATA).expect("data"));
                seen[idx].extend_from_slice(
                    m.xor_address(stun::ATTR_XOR_PEER_ADDRESS)
                        .unwrap()
                        .ip()
                        .to_string()
                        .as_bytes(),
                );
            }
        }
        // And B back to A over its channel.
        let send = Builder::new(stun::SEND, Class::Indication, [9; 12])
            .xor_address(stun::ATTR_XOR_PEER_ADDRESS, a.relayed)
            .raw(stun::ATTR_DATA, &payload)
            .finish();
        b.link.send(&send).await;
        let got = tokio::time::timeout(Duration::from_secs(5), a.link.recv())
            .await
            .expect("relayed back");
        seen[0].extend_from_slice(&got);
    }
    let mut all = Vec::new();
    for s in &seen {
        all.extend_from_slice(&(s.len() as u32).to_be_bytes());
        all.extend_from_slice(s);
    }
    stun::hex(&stun::sha1(&all))
}

/// Digest of the data-plane bytes above; a change that alters a byte a
/// legitimate client receives fails here.
const DATA_PLANE_DIGEST: &str = "d3c27024a5a1a4349bb625830ebeeeb50e987f07";

#[test]
fn legitimate_data_plane_bytes_are_unchanged_on_every_transport() {
    let rt = runtime();
    let mut digests = Vec::new();
    for (i, kind) in [Kind::Udp, Kind::Tls, Kind::Dtls].into_iter().enumerate() {
        digests.push(rt.block_on(data_plane_digest(kind, 46600 + 100 * i as u16)));
    }
    println!("data plane digests {digests:?}");
    assert!(
        digests.iter().all(|d| *d == digests[0]),
        "transports disagree: {digests:?}"
    );
    assert_eq!(digests[0], DATA_PLANE_DIGEST);
}

/// Allocations and CPU per relayed packet stay within the budget set after
/// the per-packet work was trimmed, and a mesh of allocations on this server
/// costs no relay-socket read at all (their traffic stays in the process).
/// The CPU figure is a gross guard, about three times what a quiet host
/// measures: a shared CI host is too noisy for a tighter one, and the other
/// two figures are exact.
#[test]
fn per_packet_cost_stays_within_budget() {
    let rt = runtime();
    for kind in [Kind::Udp, Kind::Tls, Kind::Dtls] {
        // A debug build is many times slower, so the room is smaller and the
        // CPU figure, which only means something optimized, is not asserted.
        let size = if cfg!(debug_assertions) { 4 } else { 8 };
        let r = rt.block_on(run_scenario(kind, 1, size, 2));
        let cpu_us_per_packet = r.cpu_ms_per_s * 1000.0 / r.in_per_s();
        println!(
            "{kind:?}: {:.2} allocs/packet, {:.1} us CPU/packet, {} relay-socket reads, lost {:.2}%",
            r.allocs_per_packet,
            cpu_us_per_packet,
            r.relay_reads,
            r.loss() * 100.0
        );
        let (alloc_budget, cpu_budget) = budget(kind);
        assert!(
            r.allocs_per_packet <= alloc_budget,
            "{kind:?} allocations per packet {:.2} over {alloc_budget}",
            r.allocs_per_packet
        );
        assert!(
            cfg!(debug_assertions) || cpu_us_per_packet <= cpu_budget,
            "{kind:?} CPU per packet {cpu_us_per_packet:.1} us over {cpu_budget}"
        );
        assert_eq!(r.relay_reads, 0, "{kind:?} went through the kernel");
        assert!(r.loss() < 0.05, "{kind:?} lost {:.2}%", r.loss() * 100.0);
    }
}

/// (allocations per packet, CPU microseconds per packet) per transport.
/// Measured on a quiet host: UDP 0.0 and 4.6, TLS 2.7 and 8.0, DTLS 6.0 and
/// 9.9.
fn budget(kind: Kind) -> (f64, f64) {
    match kind {
        Kind::Udp => (0.5, 14.0),
        Kind::Tls => (3.5, 24.0),
        Kind::Dtls => (6.5, 30.0),
    }
}
