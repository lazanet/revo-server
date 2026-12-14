//! The game relay for the client-server match mode (`game_sycom:"SC"`) of
//! `CMD_GET_GAMERELAY` (`config::GameRelayConfig`).
//!
//! Each match is given one UDP port. In [`Mode::Terminate`], the default, the
//! port is the server end of every client's link: [`hub`] answers the key
//! exchange, completes the clltcp handshake, gives out the msp member list
//! and relays msp data between the members ([`kps`] is the wire format, read
//! from the client, `docs/konami-game-relay.md`). [`Mode::Forward`] keeps the
//! first experiment: every datagram is sent on, unchanged, to every other
//! address that has sent to the port. That cannot work against retail clients
//! (both open the connection and each resets the other, OBSERVED), and stays
//! for capturing what two clients say to each other.
//!
//! The match key is the World's room id for the match, which is the same for
//! every player of a quick match and of both groups of a co-op match
//! (`pes_era_keyvalue::pes2021_world::match_of_player`). A PES 2017 Team Play
//! room is keyed by its lobby room id, kept apart from those
//! (`pes_era_keyvalue::pes2021_menu::TeamPlayRelay::match_key`); its clients
//! speak the same link under their own CS link key, which the hub tells
//! apart by which key a key exchange opens under ([`kps::LINK_KEYS`]). The relay does not
//! check that a sender is one of that match's players: the port is only
//! told to the match's players, and the first [`MAX_PEERS`] senders are the
//! ones forwarded between. Binding senders to the players' own addresses is
//! the seam for a deployment that faces the internet.

pub mod hub;
pub mod kps;

#[cfg(test)]
mod limits;
#[cfg(test)]
mod load;

use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What a match's port does with its datagrams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Terminate each client's link and relay msp data ([`hub::Hub`]).
    Terminate(hub::Settings),
    /// Pass every datagram verbatim to the port's other senders.
    Forward,
}

/// CHOSEN: how often a terminating port checks its timers (heartbeat,
/// retransmission, member-list grace). Half the heartbeat, so a link is never
/// silent much past it.
const TICK: Duration = Duration::from_millis(10);

/// CHOSEN: senders forwarded between on one port. A co-op match has up to six
/// players (three a side); two more leave room for a client that changes its
/// source port mid-match without letting the port fan one datagram out
/// without bound.
pub const MAX_PEERS: usize = 8;

/// CHOSEN: datagrams per sender logged in full hex at debug. The first few
/// seconds of each client's traffic are what the next step needs to read.
pub const HEX_DATAGRAMS: u32 = 32;

/// Largest datagram read; anything longer is truncated by the socket.
const BUFFER: usize = 65_536;

#[derive(Clone)]
pub struct GameRelay {
    inner: Arc<Inner>,
}

struct Inner {
    bind: IpAddr,
    first: u16,
    last: u16,
    idle: Duration,
    mode: Mode,
    runtime: tokio::runtime::Handle,
    live: Mutex<HashMap<i64, Slot>>,
    generation: AtomicU64,
    /// Links held by every terminating port now, for a leak check and the
    /// operator's gauge.
    sessions: std::sync::atomic::AtomicI64,
    /// Test aid, see `hub::Hub::set_phantoms`.
    phantoms: std::sync::atomic::AtomicUsize,
}

#[derive(Clone)]
struct Slot {
    port: u16,
    generation: u64,
    /// Players who have been given this port: how many members the hub
    /// waits for before handing out member lists.
    askers: Arc<Mutex<BTreeSet<i64>>>,
}

impl GameRelay {
    /// A relay that binds `bind` on ports `first..=last`. A range starting at
    /// 0 lets the system pick each port; the configuration refuses it, and
    /// tests use it so they never collide on a fixed port. Must be called
    /// inside a tokio runtime, which every match's task then runs on.
    pub fn new(bind: IpAddr, first: u16, last: u16, idle: Duration, mode: Mode) -> Self {
        Self {
            inner: Arc::new(Inner {
                bind,
                first,
                last,
                idle,
                mode,
                runtime: tokio::runtime::Handle::current(),
                live: Mutex::new(HashMap::new()),
                generation: AtomicU64::new(0),
                sessions: std::sync::atomic::AtomicI64::new(0),
                phantoms: std::sync::atomic::AtomicUsize::new(0),
            }),
        }
    }

    /// Test aid: every hub made from now on lists and announces `count`
    /// made-up members.
    pub fn set_phantoms(&self, count: usize) {
        self.inner.phantoms.store(count, Ordering::Relaxed);
    }

    /// The port given to `key`'s match, binding one if it has none.
    #[cfg(test)]
    pub fn endpoint(&self, key: i64) -> std::io::Result<u16> {
        self.endpoint_for(key, None)
    }

    /// [`Self::endpoint`] for the player `pid`, who is then counted among the
    /// members the match waits for.
    pub fn endpoint_for(&self, key: i64, pid: Option<i64>) -> std::io::Result<u16> {
        let mut live = self
            .inner
            .live
            .lock()
            .map_err(|_| std::io::Error::other("game relay lock poisoned"))?;
        if let Some(slot) = live.get(&key) {
            if let (Some(pid), Ok(mut askers)) = (pid, slot.askers.lock()) {
                askers.insert(pid);
            }
            return Ok(slot.port);
        }
        let socket = self.bind_free(&live)?;
        let port = socket.local_addr()?.port();
        let generation = self.inner.generation.fetch_add(1, Ordering::Relaxed);
        let socket = {
            let _entered = self.inner.runtime.enter();
            tokio::net::UdpSocket::from_std(socket)?
        };
        let askers = Arc::new(Mutex::new(pid.into_iter().collect::<BTreeSet<i64>>()));
        live.insert(
            key,
            Slot {
                port,
                generation,
                askers: askers.clone(),
            },
        );
        tracing::info!(target: "game_relay", key, port, mode = ?self.inner.mode, "match given a relay port");
        match self.inner.mode {
            Mode::Forward => {
                self.inner
                    .runtime
                    .spawn(forward(self.inner.clone(), key, generation, socket))
            }
            Mode::Terminate(settings) => self.inner.runtime.spawn(terminate(
                self.inner.clone(),
                key,
                generation,
                socket,
                settings,
                askers,
            )),
        };
        Ok(port)
    }

    /// Links held across every terminating port now.
    #[cfg(test)]
    pub fn sessions(&self) -> usize {
        self.inner.sessions.load(Ordering::Relaxed).max(0) as usize
    }

    /// Matches holding a port now.
    #[cfg(test)]
    pub fn live_count(&self) -> usize {
        self.inner.live.lock().map(|l| l.len()).unwrap_or(0)
    }

    /// The port `key`'s match holds now, without binding one.
    #[cfg(test)]
    pub fn port_of(&self, key: i64) -> Option<u16> {
        self.inner.live.lock().ok()?.get(&key).map(|s| s.port)
    }

    fn bind_free(&self, live: &HashMap<i64, Slot>) -> std::io::Result<std::net::UdpSocket> {
        let bind = |port: u16| -> std::io::Result<std::net::UdpSocket> {
            let socket = std::net::UdpSocket::bind(SocketAddr::new(self.inner.bind, port))?;
            socket.set_nonblocking(true)?;
            Ok(socket)
        };
        if self.inner.first == 0 {
            return bind(0);
        }
        for port in self.inner.first..=self.inner.last {
            if live.values().any(|s| s.port == port) {
                continue;
            }
            match bind(port) {
                Ok(socket) => return Ok(socket),
                // Something else on the machine holds it; try the next.
                Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => continue,
                Err(e) => return Err(e),
            }
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::AddrNotAvailable,
            format!(
                "every game relay port {}-{} is in use",
                self.inner.first, self.inner.last
            ),
        ))
    }
}

/// One sender on a match's port.
struct Peer {
    addr: SocketAddr,
    received: u64,
    forwarded: u64,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Give `key`'s port back unless a later binding replaced it.
fn release(inner: &Inner, key: i64, generation: u64) {
    if let Ok(mut live) = inner.live.lock() {
        if live.get(&key).is_some_and(|s| s.generation == generation) {
            live.remove(&key);
        }
    }
}

/// Terminate every link on one match's port until it has been idle for the
/// configured time, then give the port back.
async fn terminate(
    inner: Arc<Inner>,
    key: i64,
    generation: u64,
    socket: tokio::net::UdpSocket,
    settings: hub::Settings,
    askers: Arc<Mutex<BTreeSet<i64>>>,
) {
    let port = socket.local_addr().map(|a| a.port()).unwrap_or(0);
    let random: hub::Random = Box::new(|buf: &mut [u8]| {
        getrandom::fill(buf).expect("the operating system has a random source");
    });
    let mut hub = hub::Hub::new(settings, key, port, random);
    hub.set_phantoms(inner.phantoms.load(Ordering::Relaxed));
    let mut buf = vec![0u8; BUFFER];
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_heard = tokio::time::Instant::now();
    let (mut received, mut sent) = (0u64, 0u64);
    let mut counted = 0i64;
    loop {
        let out = tokio::select! {
            got = socket.recv_from(&mut buf) => match got {
                Ok((n, source)) => {
                    received += 1;
                    hub.set_expected(askers.lock().map(|a| a.len()).unwrap_or(1));
                    let before = hub.accepted();
                    let out = hub.receive(source, &buf[..n], std::time::Instant::now());
                    // Only a datagram a link accepted keeps the port: a
                    // flood of refused ones must not hold it open.
                    if hub.accepted() != before {
                        last_heard = tokio::time::Instant::now();
                    }
                    out
                }
                Err(e) => {
                    tracing::warn!(target: "game_relay", key, port, error = %e, "receive failed");
                    continue;
                }
            },
            _ = tick.tick() => {
                if last_heard.elapsed() >= inner.idle {
                    break;
                }
                hub.tick(std::time::Instant::now())
            }
        };
        sent += send_all(&socket, &out, key, port).await;
        let now_links = hub.links() as i64;
        if now_links != counted {
            inner
                .sessions
                .fetch_add(now_links - counted, Ordering::Relaxed);
            counted = now_links;
        }
    }
    inner.sessions.fetch_sub(counted, Ordering::Relaxed);
    release(&inner, key, generation);
    tracing::info!(
        target: "game_relay",
        key, port, received, sent, links = hub.links(), relayed = hub.relayed(), dropped = hub.dropped(),
        "match relay port released after idle",
    );
}

/// Most datagrams one `sendmmsg` call carries.
#[cfg(target_os = "linux")]
const SEND_BATCH: usize = 64;

/// Send `out` in order and return how many went. One datagram that fails is
/// logged and skipped, as when each was sent alone. On Linux the datagrams
/// of one event go in as few system calls as `sendmmsg` allows: the sends
/// are most of the relay's CPU when a room is large, because each command a
/// player sends goes to every member.
async fn send_all(
    socket: &tokio::net::UdpSocket,
    out: &[hub::Outgoing],
    key: i64,
    port: u16,
) -> u64 {
    let mut sent = 0;
    let mut rest = out;
    while let Some(first) = rest.first() {
        #[cfg(target_os = "linux")]
        if rest.len() > 1 {
            let batch = &rest[..rest.len().min(SEND_BATCH)];
            let result = socket
                .async_io(tokio::io::Interest::WRITABLE, || send_mmsg(socket, batch))
                .await;
            match result {
                Ok(n) if n > 0 => {
                    sent += n as u64;
                    rest = &rest[n..];
                    continue;
                }
                // Nothing went, or the first datagram's error: fall through
                // to send that one alone, which reports it.
                _ => {}
            }
        }
        match socket.send_to(&first.bytes, first.to).await {
            Ok(_) => sent += 1,
            Err(e) => {
                tracing::warn!(target: "game_relay", key, port, to = %first.to, error = %e, "send failed")
            }
        }
        rest = &rest[1..];
    }
    sent
}

/// One `sendmmsg` over `batch`; how many datagrams the kernel took.
#[cfg(target_os = "linux")]
fn send_mmsg(socket: &tokio::net::UdpSocket, batch: &[hub::Outgoing]) -> std::io::Result<usize> {
    use std::os::fd::AsRawFd;
    let addrs: Vec<socket2::SockAddr> = batch
        .iter()
        .map(|o| socket2::SockAddr::from(o.to))
        .collect();
    let mut iov: Vec<libc::iovec> = batch
        .iter()
        .map(|o| libc::iovec {
            iov_base: o.bytes.as_ptr() as *mut libc::c_void,
            iov_len: o.bytes.len(),
        })
        .collect();
    let mut msgs: Vec<libc::mmsghdr> = Vec::with_capacity(batch.len());
    for (i, addr) in addrs.iter().enumerate() {
        // SAFETY: an all-zero `mmsghdr` is a valid empty message header; the
        // fields set below point into `addrs` and `iov`, which outlive the call.
        let mut m: libc::mmsghdr = unsafe { std::mem::zeroed() };
        m.msg_hdr.msg_name = addr.as_ptr() as *mut libc::c_void;
        m.msg_hdr.msg_namelen = addr.len();
        m.msg_hdr.msg_iov = &mut iov[i];
        m.msg_hdr.msg_iovlen = 1;
        msgs.push(m);
    }
    // SAFETY: `msgs` holds `batch.len()` initialised headers whose buffers
    // and addresses stay alive for the call; the kernel only reads them.
    let n = unsafe {
        libc::sendmmsg(
            socket.as_raw_fd(),
            msgs.as_mut_ptr(),
            msgs.len() as libc::c_uint,
            libc::MSG_NOSIGNAL,
        )
    };
    if n < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(n as usize)
    }
}

/// Forward datagrams on one match's port until it has been idle for the
/// configured time, then give the port back.
async fn forward(inner: Arc<Inner>, key: i64, generation: u64, socket: tokio::net::UdpSocket) {
    let port = socket.local_addr().map(|a| a.port()).unwrap_or(0);
    let mut peers: Vec<Peer> = Vec::new();
    let mut refused: u64 = 0;
    let mut buf = vec![0u8; BUFFER];
    loop {
        let (n, source) = match tokio::time::timeout(inner.idle, socket.recv_from(&mut buf)).await {
            Err(_) => break,
            Ok(Ok(got)) => got,
            Ok(Err(e)) => {
                tracing::warn!(target: "game_relay", key, port, error = %e, "receive failed");
                continue;
            }
        };
        let datagram = &buf[..n];
        let at = match peers.iter().position(|p| p.addr == source) {
            Some(at) => at,
            None if peers.len() >= MAX_PEERS => {
                refused += 1;
                if refused == 1 {
                    tracing::warn!(target: "game_relay", key, port, %source, "sender past the peer limit, not forwarded");
                }
                continue;
            }
            None => {
                peers.push(Peer {
                    addr: source,
                    received: 0,
                    forwarded: 0,
                });
                let all: Vec<String> = peers.iter().map(|p| p.addr.to_string()).collect();
                tracing::info!(
                    target: "game_relay",
                    key, port, %source, len = n, first = %hex(&datagram[..n.min(64)]),
                    peers = %all.join(","),
                    "first datagram from a new sender",
                );
                peers.len() - 1
            }
        };
        peers[at].received += 1;
        let received = peers[at].received;
        if received <= u64::from(HEX_DATAGRAMS) {
            tracing::debug!(target: "game_relay", key, port, %source, seq = received, len = n, hex = %hex(datagram), "datagram");
        }
        let mut sent = 0;
        for other in peers.iter().filter(|p| p.addr != source) {
            match socket.send_to(datagram, other.addr).await {
                Ok(_) => sent += 1,
                Err(e) => {
                    tracing::warn!(target: "game_relay", key, port, to = %other.addr, error = %e, "forward failed")
                }
            }
        }
        peers[at].forwarded += sent;
        if [10, 100, 1_000, 10_000, 100_000].contains(&received) {
            tracing::info!(
                target: "game_relay",
                key, port, %source, received, forwarded = peers[at].forwarded, peers = peers.len(),
                "sender count",
            );
        }
    }
    for p in &peers {
        tracing::info!(
            target: "game_relay",
            key, port, source = %p.addr, received = p.received, forwarded = p.forwarded,
            "sender total at release",
        );
    }
    release(&inner, key, generation);
    tracing::info!(target: "game_relay", key, port, senders = peers.len(), refused, "match relay port released after idle");
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UdpSocket;

    const LOCAL: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

    async fn client() -> UdpSocket {
        UdpSocket::bind("127.0.0.1:0").await.unwrap()
    }

    async fn receive(socket: &UdpSocket) -> Option<(Vec<u8>, SocketAddr)> {
        let mut buf = [0u8; 2048];
        let got = tokio::time::timeout(Duration::from_millis(300), socket.recv_from(&mut buf))
            .await
            .ok()?
            .ok()?;
        Some((buf[..got.0].to_vec(), got.1))
    }

    #[tokio::test]
    async fn two_clients_on_one_match_port_reach_each_other() {
        let relay = GameRelay::new(LOCAL, 0, 0, Duration::from_secs(5), Mode::Forward);
        let port = relay.endpoint(11).unwrap();
        assert_eq!(relay.endpoint(11).unwrap(), port, "one port per match");
        let at = SocketAddr::new(LOCAL, port);
        let (a, b) = (client().await, client().await);

        // Alone on the port, the first sender's datagram goes nowhere.
        a.send_to(&[0xc1, 1, 2, 3, 4, 5, 6], at).await.unwrap();
        assert!(receive(&a).await.is_none(), "nothing is echoed");
        b.send_to(&[0xd2, 9, 9, 9, 9, 9, 9], at).await.unwrap();
        let (bytes, from) = receive(&a).await.expect("a hears b");
        assert_eq!(bytes, [0xd2, 9, 9, 9, 9, 9, 9], "verbatim");
        assert_eq!(from, at, "from the relay's port");
        a.send_to(&[0xe3, 7], at).await.unwrap();
        assert_eq!(receive(&b).await.expect("b hears a").0, [0xe3, 7]);
        assert!(receive(&a).await.is_none(), "not back to the sender");
    }

    #[tokio::test]
    async fn another_match_does_not_hear_it() {
        let relay = GameRelay::new(LOCAL, 0, 0, Duration::from_secs(5), Mode::Forward);
        let one = SocketAddr::new(LOCAL, relay.endpoint(1).unwrap());
        let two = SocketAddr::new(LOCAL, relay.endpoint(2).unwrap());
        assert_ne!(one, two);
        let (a, b, c) = (client().await, client().await, client().await);
        a.send_to(b"a1", one).await.unwrap();
        b.send_to(b"b1", one).await.unwrap();
        c.send_to(b"c2", two).await.unwrap();
        assert_eq!(receive(&a).await.unwrap().0, b"b1");
        a.send_to(b"a2", one).await.unwrap();
        assert_eq!(receive(&b).await.unwrap().0, b"a2");
        assert!(
            receive(&c).await.is_none(),
            "the other match's player hears nothing"
        );
    }

    #[tokio::test]
    async fn an_idle_match_gives_its_port_back() {
        let relay = GameRelay::new(LOCAL, 0, 0, Duration::from_millis(200), Mode::Forward);
        let port = relay.endpoint(5).unwrap();
        let a = client().await;
        a.send_to(b"x", SocketAddr::new(LOCAL, port)).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(relay.port_of(5), Some(port), "a datagram keeps it");
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(relay.port_of(5), None, "freed after the idle time");
        // The port is closed, so it can be bound again.
        std::net::UdpSocket::bind(SocketAddr::new(LOCAL, port)).expect("port released");
    }

    #[tokio::test]
    async fn a_fixed_range_hands_out_distinct_ports_and_runs_out() {
        let probe = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let first = probe.local_addr().unwrap().port();
        drop(probe);
        let relay = GameRelay::new(LOCAL, first, first, Duration::from_secs(5), Mode::Forward);
        assert_eq!(relay.endpoint(1).unwrap(), first);
        let full = relay.endpoint(2).unwrap_err();
        assert_eq!(full.kind(), std::io::ErrorKind::AddrNotAvailable);
    }

    /// Every datagram arriving within `wait`, into `sim`. A fixed window,
    /// since an established link hears a heartbeat every few milliseconds.
    async fn drain(sim: &mut hub::tests::Sim, socket: &UdpSocket, wait: Duration) {
        let mut buf = [0u8; 2048];
        let end = tokio::time::Instant::now() + wait;
        while let Ok(Ok((n, _))) = tokio::time::timeout_at(end, socket.recv_from(&mut buf)).await {
            sim.absorb_bytes(&buf[..n]);
        }
    }

    #[tokio::test]
    async fn a_terminating_port_connects_two_clients_and_relays_between_them() {
        use hub::tests::Sim;
        use kps::clltcp;
        let relay = GameRelay::new(
            LOCAL,
            0,
            0,
            Duration::from_secs(5),
            Mode::Terminate(hub::Settings::default()),
        );
        let port = relay.endpoint_for(3, Some(100)).unwrap();
        assert_eq!(relay.endpoint_for(3, Some(200)).unwrap(), port);
        let at = SocketAddr::new(LOCAL, port);
        let (sa, sb) = (client().await, client().await);
        let mut a = Sim::new(sa.local_addr().unwrap().port());
        let mut b = Sim::new(sb.local_addr().unwrap().port());
        let wait = Duration::from_millis(150);

        for (sim, socket, nonce) in [(&mut a, &sa, [1, 1, 1, 1]), (&mut b, &sb, [2, 2, 2, 2])] {
            socket.send_to(&sim.request(nonce), at).await.unwrap();
            let (answer, from) = receive(socket).await.expect("a key-exchange answer");
            assert_eq!(from, at);
            sim.take_answer(&answer);
            socket
                .send_to(&sim.send(&[(0, &[clltcp::SYN])]), at)
                .await
                .unwrap();
            drain(sim, socket, wait).await;
            assert_eq!(sim.take(), vec![(0, vec![clltcp::SYN | clltcp::ACK])]);
            socket
                .send_to(
                    &sim.send(&[
                        (0, &[clltcp::ACK]),
                        (kps::PORT_STREAM, &[0x80, kps::MSP_PORT]),
                    ]),
                    at,
                )
                .await
                .unwrap();
        }
        drain(&mut a, &sa, wait).await;
        drain(&mut b, &sb, wait).await;
        let s = kps::MSP_PORT;
        let port_open = (kps::PORT_STREAM, vec![0x90, s]);
        assert_eq!(
            a.take(),
            vec![port_open.clone(), (s, vec![0x00, 0xc1, 0x82])]
        );
        assert_eq!(b.take(), vec![port_open, (s, vec![0x00, 0xc2, 0x81])]);

        for (sim, socket) in [(&mut a, &sa), (&mut b, &sb)] {
            socket
                .send_to(&sim.send(&[(kps::PORT_STREAM, &[0x80, 15])]), at)
                .await
                .unwrap();
            drain(sim, socket, wait).await;
            assert_eq!(sim.take(), vec![(kps::PORT_STREAM, vec![0x90, 15])]);
        }
        let item = kps::tests::port15_item();
        let refs: Vec<&[u8]> = item.iter().map(|m| m.as_slice()).collect();
        b.items.clear();
        sa.send_to(&a.send_batched(15, &refs), at).await.unwrap();
        drain(&mut b, &sb, wait).await;
        assert_eq!(b.items, vec![(15, hub::tests::delivered(1, &item))]);
    }
}
