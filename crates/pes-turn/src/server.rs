//! The TURN server: Allocate, Refresh, CreatePermission, ChannelBind, Send
//! and Data indications, ChannelData, and Binding.
//!
//! # Transports
//!
//! Requests arrive over UDP, over TLS on TCP (RFC 5766 section 2.1), or over
//! DTLS on the UDP socket (RFC 7350); the relayed side is UDP in every case. A
//! PES 2021 client given a list entry with a non-zero `tls_port` connects to
//! that port over TCP and speaks TLS 1.2 (OBSERVED). Once allocated there, it
//! reads the server named in the reply's SOFTWARE and allocates again on it
//! over UDP with DTLS (OBSERVED: a DTLS ClientHello to the named port), so
//! both listeners carry its allocations. All three share one allocation
//! table and one message handler. An allocation belongs to its 5-tuple,
//! which on TLS is the connection and on DTLS the session, and is freed when
//! that closes.
//!
//! On the UDP socket the first byte separates the three (RFC 7983): 0-3 is
//! STUN, 20-63 DTLS, 64-79 ChannelData; everything outside 20-63 goes to
//! the plain handler as it always has. A DTLS record from an address with
//! no session starts one when it is a handshake; each session's application
//! data is a datagram to the handler, one TURN message per record, and
//! everything sent back goes out as application data on the same session.
//!
//! # Credentials
//!
//! Long-term (RFC 5389 section 10.2) and stateless. A player's user name is
//! `<expiry>:<pid>` and its password is derived from that name and the
//! deployment's secret, so the server stores nothing per player and the gate
//! can hand the same pair to the client in `CMD_GET_TURN_SERVER_LIST` from
//! another task. The nonce is a timestamp and a MAC of it; one older than an
//! hour is stale (438).
//!
//! # Relayed addresses
//!
//! Every allocation's relayed address is `advertise_ip:<port from the range>`.
//! A datagram for another allocation of this server is handed to it inside
//! the process, without a trip through the host's sockets (which a container
//! or a NAT'd host would not route anyway); it arrives attributed to the
//! sender's advertised address, so a permission or channel made for the
//! address a peer was *told* matches what arrives. Datagrams that reach a
//! relay socket from outside are attributed the same way when they come from
//! one of this host's own addresses.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

use crate::stream::{self, Framer};
use crate::stun::{self, Builder, Class, Message};

type DatagramIn = (
    mpsc::Sender<(SocketAddr, Vec<u8>)>,
    mpsc::Receiver<(SocketAddr, Vec<u8>)>,
);

/// Seconds a permission lives (RFC 5766 section 8).
const PERMISSION_SECS: u64 = 300;

/// When a permission made at `now` lapses on an allocation that lapses at
/// `allocation_expires`: after [`PERMISSION_SECS`], or with the allocation if
/// that is later.
///
/// CHOSEN, against RFC 5766 section 8: OBSERVED with two PES 2020 clients
/// carrying a room match through this server, both ended the match with
/// `DISCONN_P2P` 315 s after their allocations, just past the 300 s a
/// permission lived. The clients sent no `CreatePermission` or `ChannelBind`
/// again in that time (their `Refresh` of the allocation is what they keep
/// up), so a permission is held as long as the allocation it belongs to.
fn permission_until(now: Instant, allocation_expires: Instant) -> Instant {
    (now + Duration::from_secs(PERMISSION_SECS)).max(allocation_expires)
}
/// Seconds a nonce stays fresh.
const NONCE_SECS: u64 = 3600;
const DEFAULT_LIFETIME: u32 = 600;
/// The middle field of SOFTWARE; see `Shared::allocate_reply`. CHOSEN.
const SOFTWARE_NAME: &str = "pes-turn";
/// Seconds a TLS handshake may take before the connection is dropped (CHOSEN).
const HANDSHAKE_SECS: u64 = 10;
/// Frames queued for one stream before more are dropped (CHOSEN). Relayed
/// game traffic is datagrams, so dropping is what UDP would have done.
const STREAM_QUEUE: usize = 256;
/// Capacity of a relayed frame's buffer: a ChannelData header, a datagram of
/// the sizes games send, and the byte a PES 2021 DTLS record adds. A longer
/// datagram grows it.
const FRAME_CAPACITY: usize = 1536;
/// Most a stream writer gathers into one write (CHOSEN): one TLS record
/// holds 16 KiB.
const WRITE_COALESCE: usize = 16 * 1024;
/// Most allocations, stream connections and DTLS sessions one source address
/// may hold at once (CHOSEN). A whole room can sit behind one carrier-grade
/// NAT address, and each of its players holds a TLS connection, a DTLS session
/// and up to two allocations, so this leaves a room of 22 its room and no more.
const MAX_PER_IP: usize = 128;
/// Requests (anything that earns a reply) one source address may send per
/// second (CHOSEN). Setting up a room of 22 on one address is about a thousand
/// CreatePermission and ChannelBind requests; steady play sends none. Above
/// this a request is dropped before it is parsed or its integrity checked.
const CONTROL_PER_SEC: u32 = 2000;
/// Source addresses the request counter tracks before it refuses new ones
/// (CHOSEN, as `pes-stun`'s).
const MAX_TRACKED_SOURCES: usize = 8192;
/// Distinct peer addresses an allocation may hold permissions for (CHOSEN).
const MAX_PERMISSIONS: usize = 256;
/// Channels an allocation may bind (CHOSEN).
const MAX_CHANNELS: usize = 256;
/// Datagrams an allocation may send per second (CHOSEN). A room of 22 at
/// 60 Hz sends 1260; four times that leaves a faster title its room and still
/// holds a client to a few megabytes a second.
const DATA_PER_SEC: u32 = 6000;
const SECOND: Duration = Duration::from_secs(1);
/// How long a DTLS session outlives the last datagram from its client, past
/// the longest allocation lifetime granted (CHOSEN). A client that holds an
/// allocation refreshes it within its lifetime, so only a client that has
/// gone away stays silent this long.
const DTLS_IDLE_MARGIN_SECS: u64 = 60;

#[derive(Debug, Clone)]
pub struct Config {
    /// The control socket.
    pub bind: SocketAddr,
    /// The host named in every relayed address, and in the server list.
    pub advertise_ip: IpAddr,
    /// Inclusive UDP port range for relay sockets.
    pub relay_ports: (u16, u16),
    pub realm: String,
    /// Keys the credentials and nonces. Anyone holding it can mint a login.
    pub secret: Vec<u8>,
    /// Longest allocation lifetime granted, seconds.
    pub max_lifetime: u32,
    pub max_allocations: usize,
    /// The TLS-over-TCP listener, when there is one.
    pub tls: Option<TlsListen>,
    /// The certificate for DTLS on the control socket; `None` leaves DTLS
    /// unanswered.
    pub dtls: Option<dimpl::DtlsCertificate>,
}

#[derive(Debug, Clone)]
pub struct TlsListen {
    pub bind: SocketAddr,
    pub config: Arc<rustls::ServerConfig>,
}

/// Where a client's datagram goes: an address it names, or a channel it bound.
#[derive(Clone, Copy)]
enum Target {
    Peer(SocketAddr),
    Channel(u16),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Transport {
    Udp,
    Tls,
    Dtls,
}

/// A client's 5-tuple, as far as this server can tell one from another: on
/// UDP its address, on TLS its connection and on DTLS its session, which its
/// address names uniquely.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Client {
    transport: Transport,
    addr: SocketAddr,
}

impl std::fmt::Display for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let t = match self.transport {
            Transport::Udp => "udp",
            Transport::Tls => "tls",
            Transport::Dtls => "dtls",
        };
        write!(f, "{t}/{}", self.addr)
    }
}

/// What a player is told to log in with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credentials {
    pub id: String,
    pub pw: String,
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn password_for(secret: &[u8], username: &str) -> String {
    stun::hex(&stun::hmac_sha1(secret, username.as_bytes())[..16])
}

/// The pair for player `pid`, valid until `now + ttl_secs`.
pub fn credentials(secret: &[u8], pid: i64, now: u64, ttl_secs: u64) -> Credentials {
    let id = format!("{}:{}", now + ttl_secs, pid);
    let pw = password_for(secret, &id);
    Credentials { id, pw }
}

/// The password for a user name this server minted, or `None` for one that is
/// malformed or past its expiry.
pub fn password_if_valid(secret: &[u8], username: &str, now: u64) -> Option<String> {
    let (expiry, pid) = username.split_once(':')?;
    pid.parse::<i64>().ok()?;
    if expiry.parse::<u64>().ok()? <= now {
        return None;
    }
    Some(password_for(secret, username))
}

pub fn make_nonce(secret: &[u8], now: u64) -> String {
    let stamp = format!("{now:x}");
    let mac = stun::hex(&stun::hmac_sha1(secret, stamp.as_bytes()));
    format!("{stamp}{}", &mac[..16])
}

#[derive(Debug, PartialEq, Eq)]
pub enum NonceState {
    Fresh,
    Stale,
    Invalid,
}

pub fn check_nonce(secret: &[u8], nonce: &str, now: u64) -> NonceState {
    if nonce.len() < 17 || !nonce.is_ascii() {
        return NonceState::Invalid;
    }
    let (stamp, mac) = nonce.split_at(nonce.len() - 16);
    let Ok(at) = u64::from_str_radix(stamp, 16) else {
        return NonceState::Invalid;
    };
    let want = stun::hex(&stun::hmac_sha1(secret, stamp.as_bytes()));
    if mac != &want[..16] {
        return NonceState::Invalid;
    }
    if now.saturating_sub(at) > NONCE_SECS {
        NonceState::Stale
    } else {
        NonceState::Fresh
    }
}

struct Alloc {
    tid: [u8; 12],
    relay: Arc<UdpSocket>,
    port: u16,
    expires: Instant,
    perms: HashMap<IpAddr, Instant>,
    chan_to_peer: HashMap<u16, SocketAddr>,
    peer_to_chan: HashMap<SocketAddr, u16>,
    task: JoinHandle<()>,
    /// Start of the current one-second window and the datagrams sent in it.
    window_start: Instant,
    window_count: u32,
}

#[derive(Default)]
struct State {
    /// Requests seen from each source address in its current window.
    control: HashMap<IpAddr, (Instant, u32)>,
    allocs: HashMap<Client, Alloc>,
    /// Relay port to the client that owns it.
    ports: HashMap<u16, Client>,
    /// Each open TLS connection's and DTLS session's outgoing queue.
    streams: HashMap<Client, mpsc::Sender<Vec<u8>>>,
    /// Each DTLS session's incoming datagrams, by remote address.
    /// DTLS sessions by the addresses their records arrive from; a session
    /// can have more than one (see `dtls_datagram`).
    dtls: HashMap<SocketAddr, mpsc::Sender<(SocketAddr, Vec<u8>)>>,
}

pub(crate) struct Shared {
    cfg: Config,
    socket: Arc<UdpSocket>,
    state: Mutex<State>,
    dtls: Option<Arc<dimpl::Config>>,
    /// The UDP and TLS ports as bound, which differ from the configured ones
    /// when those are 0.
    udp_port: u16,
    tls_port: u16,
    /// Datagrams and requests dropped for going over a limit.
    pub(crate) limited: AtomicU64,
    /// Datagrams read from relay sockets, that is, from outside this process.
    /// Traffic between two allocations here does not count: it never leaves
    /// the process.
    pub(crate) relay_reads: AtomicU64,
}

pub struct TurnServer {
    shared: Arc<Shared>,
    tls: Option<(TcpListener, TlsAcceptor)>,
}

impl TurnServer {
    pub async fn bind(cfg: Config) -> io::Result<Self> {
        let socket = Arc::new(UdpSocket::bind(cfg.bind).await?);
        let tls = match &cfg.tls {
            Some(t) => Some((
                TcpListener::bind(t.bind).await?,
                TlsAcceptor::from(t.config.clone()),
            )),
            None => None,
        };
        let dtls = match &cfg.dtls {
            Some(_) => Some(Arc::new(dtls_config()?)),
            None => None,
        };
        let udp_port = socket.local_addr()?.port();
        let tls_port = match &tls {
            Some((l, _)) => l.local_addr()?.port(),
            None => udp_port,
        };
        let shared = Shared {
            cfg,
            socket,
            state: Mutex::new(State::default()),
            dtls,
            udp_port,
            tls_port,
            limited: AtomicU64::new(0),
            relay_reads: AtomicU64::new(0),
        };
        Ok(Self {
            shared: Arc::new(shared),
            tls,
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.shared.socket.local_addr()
    }

    #[cfg(test)]
    pub(crate) fn shared(&self) -> Arc<Shared> {
        self.shared.clone()
    }

    /// The TLS listener's address, when there is one.
    pub fn tls_local_addr(&self) -> Option<io::Result<SocketAddr>> {
        self.tls.as_ref().map(|(l, _)| l.local_addr())
    }

    /// Serve until the task is dropped.
    pub async fn run(self) {
        let shared = self.shared;
        let sweeper = shared.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(10));
            loop {
                tick.tick().await;
                sweeper.sweep();
            }
        });
        if let Some((listener, acceptor)) = self.tls {
            tokio::spawn(shared.clone().accept_loop(listener, acceptor));
        }
        let mut buf = vec![0u8; 4096];
        loop {
            let (n, from) = match shared.socket.recv_from(&mut buf).await {
                Ok(got) => got,
                Err(e) => {
                    tracing::warn!(error = %e, "turn receive failed");
                    continue;
                }
            };
            match buf[..n].first() {
                Some(20..=63) => shared.dtls_datagram(from, &buf[..n]),
                _ => {
                    shared
                        .handle(
                            Client {
                                transport: Transport::Udp,
                                addr: from,
                            },
                            &buf[..n],
                        )
                        .await
                }
            }
        }
    }
}

/// The DTLS engine's settings. No client certificate: the client's TLS
/// handshake sent none, and its credentials are TURN's own. The cookie
/// exchange (HelloVerifyRequest) is left on, as the library has it; it costs
/// the client one round trip and keeps a spoofed source from getting more
/// than one small datagram back. The handshake gets as long as a TLS one.
fn dtls_config() -> io::Result<dimpl::Config> {
    dimpl::Config::builder()
        .require_client_certificate(false)
        .handshake_timeout(Duration::from_secs(HANDSHAKE_SECS))
        .build()
        .map_err(|e| io::Error::other(format!("dtls config: {e}")))
}

/// `data` from `peer` laid out for a client: ChannelData when the client
/// bound a channel to `peer` (padded on TLS), otherwise a Data indication.
fn build_frame(
    frame: &mut Vec<u8>,
    transport: Transport,
    chan: Option<u16>,
    peer: SocketAddr,
    data: &[u8],
) {
    frame.clear();
    match chan {
        Some(chan) => {
            frame.extend_from_slice(&chan.to_be_bytes());
            frame.extend_from_slice(&(data.len() as u16).to_be_bytes());
            frame.extend_from_slice(data);
            if transport == Transport::Tls {
                stream::pad(frame);
            }
        }
        None => {
            let mut tid = [0u8; 12];
            let _ = getrandom::fill(&mut tid);
            *frame = Builder::new(stun::DATA, Class::Indication, tid)
                .xor_address(stun::ATTR_XOR_PEER_ADDRESS, peer)
                .raw(stun::ATTR_DATA, data)
                .finish();
        }
    }
}

thread_local! {
    /// A frame buffer for deliveries made on behalf of a sender, which has no
    /// buffer of its own to build in.
    static SCRATCH: std::cell::Cell<Vec<u8>> = const { std::cell::Cell::new(Vec::new()) };
}

fn take_scratch() -> Vec<u8> {
    SCRATCH.with(std::cell::Cell::take)
}

fn give_scratch(mut frame: Vec<u8>) {
    // A buffer that grew for one large datagram is not kept.
    if frame.capacity() <= 4 * FRAME_CAPACITY {
        frame.clear();
        SCRATCH.with(|c| c.set(frame));
    }
}

/// Whether `d` has the header of a STUN request (class bits 00), which is
/// what earns a reply. Read without parsing, so a flood is counted before it
/// costs anything.
fn is_request(d: &[u8]) -> bool {
    d.len() >= 2 && d[0] & 0xC0 == 0 && d[0] & 0x01 == 0 && d[1] & 0x10 == 0
}

/// A record's content type is handshake (22), epoch 0, and the message is a
/// ClientHello (1): a client starting a session.
fn is_client_hello(d: &[u8]) -> bool {
    d.len() > 13 && d[0] == 22 && d[3] == 0 && d[4] == 0 && d[13] == 1
}

/// The application record PES 2021 sends, with the two bytes it puts after
/// the GCM tag removed and its length field reduced to match.
///
/// OBSERVED on a retail client, decrypted offline with the session's key
/// log: a 91-byte record whose last two bytes are not part of the AEAD
/// output; without them it authenticates, and its plaintext is the 64-byte
/// TURN message plus one NUL. OpenSSL's DTLS server rejects the record as
/// sent, as the library here does. `None` for anything but one application
/// record.
fn without_trailer(d: &[u8]) -> Option<Vec<u8>> {
    const HEADER: usize = 13;
    if d.len() < HEADER || d[0] != 23 {
        return None;
    }
    let len = u16::from_be_bytes([d[11], d[12]]) as usize;
    if d.len() != HEADER + len || len < 2 {
        return None;
    }
    let mut out = d[..d.len() - 2].to_vec();
    out[11..13].copy_from_slice(&((len - 2) as u16).to_be_bytes());
    Some(out)
}

/// Application data taken out of the DTLS engine, back to back in one buffer
/// so that a datagram costs no allocation of its own.
#[derive(Default)]
struct Delivered {
    data: Vec<u8>,
    ends: Vec<usize>,
}

impl Delivered {
    fn push(&mut self, d: &[u8]) {
        self.data.extend_from_slice(d);
        self.ends.push(self.data.len());
    }

    fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    fn clear(&mut self) {
        self.data.clear();
        self.ends.clear();
    }

    fn iter(&self) -> impl Iterator<Item = &[u8]> {
        let mut start = 0;
        self.ends.iter().map(move |&end| {
            let d = &self.data[start..end];
            start = end;
            d
        })
    }
}

/// Poll `dtls` until it next wants a timer: packets go to `peer`, and
/// application data is collected into `got`. True when the peer closed.
async fn drain(
    dtls: &mut dimpl::Dtls,
    buf: &mut Vec<u8>,
    socket: &UdpSocket,
    peer: SocketAddr,
    got: &mut Delivered,
) -> bool {
    let mut closed = false;
    loop {
        match dtls.poll_output(buf) {
            dimpl::Output::Packet(p) => {
                let _ = socket.send_to(p, peer).await;
            }
            dimpl::Output::BufferTooSmall { needed } => buf.resize(needed, 0),
            dimpl::Output::Timeout(_) => return closed,
            dimpl::Output::ApplicationData(d) => got.push(d),
            dimpl::Output::CloseNotify => closed = true,
            _ => {}
        }
    }
}

impl Shared {
    fn sweep(&self) {
        let now = Instant::now();
        let mut st = self.state.lock().unwrap();
        let dead: Vec<Client> = st
            .allocs
            .iter()
            .filter(|(_, a)| a.expires <= now)
            .map(|(c, _)| *c)
            .collect();
        for client in dead {
            Self::remove(&mut st, client);
        }
        for a in st.allocs.values_mut() {
            a.perms.retain(|_, until| *until > now);
        }
        st.control
            .retain(|_, (start, _)| now.duration_since(*start) < SECOND);
    }

    /// Whether a request from `ip` is within its per-second allowance.
    fn admit_request(&self, ip: IpAddr) -> bool {
        let now = Instant::now();
        let ip = ip.to_canonical();
        let mut st = self.state.lock().unwrap();
        if !st.control.contains_key(&ip) && st.control.len() >= MAX_TRACKED_SOURCES {
            st.control
                .retain(|_, (start, _)| now.duration_since(*start) < SECOND);
            if st.control.len() >= MAX_TRACKED_SOURCES {
                drop(st);
                self.limited.fetch_add(1, Ordering::Relaxed);
                return false;
            }
        }
        let entry = st.control.entry(ip).or_insert((now, 0));
        if now.duration_since(entry.0) >= SECOND {
            *entry = (now, 0);
        }
        if entry.1 >= CONTROL_PER_SEC {
            drop(st);
            self.limited.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        entry.1 += 1;
        true
    }

    fn remove(st: &mut State, client: Client) {
        if let Some(a) = st.allocs.remove(&client) {
            a.task.abort();
            st.ports.remove(&a.port);
        }
    }

    /// The address a datagram from `src` is attributed to.
    fn attribute(&self, st: &State, src: SocketAddr) -> SocketAddr {
        if st.ports.contains_key(&src.port())
            && (src.ip().is_loopback()
                || src.ip() == self.cfg.bind.ip()
                || src.ip() == self.cfg.advertise_ip)
        {
            return SocketAddr::new(self.cfg.advertise_ip, src.port());
        }
        src
    }

    /// As [`send`](Self::send) for a caller that keeps its buffer: a UDP
    /// client is sent from it in place, and a stream client's queue takes it
    /// and the caller gets an empty one back.
    async fn send_reusing(&self, to: Client, frame: &mut Vec<u8>) {
        if to.transport == Transport::Udp {
            tracing::debug!(client = %to, bytes = %stun::hex(frame), "turn sent");
            let _ = self.socket.send_to(frame, to.addr).await;
            return;
        }
        let bytes = std::mem::replace(frame, Vec::with_capacity(FRAME_CAPACITY));
        self.send(to, bytes).await;
    }

    async fn send(&self, to: Client, bytes: Vec<u8>) {
        tracing::debug!(client = %to, bytes = %stun::hex(&bytes), "turn sent");
        match to.transport {
            Transport::Udp => {
                let _ = self.socket.send_to(&bytes, to.addr).await;
            }
            Transport::Tls | Transport::Dtls => {
                let queue = self.state.lock().unwrap().streams.get(&to).cloned();
                if let Some(queue) = queue {
                    let _ = queue.try_send(bytes);
                }
            }
        }
    }

    /// A response, with a FINGERPRINT when the request carried one.
    async fn respond(&self, to: Client, req: &Message, mut bytes: Vec<u8>) {
        if req.attr(stun::ATTR_FINGERPRINT).is_some() {
            stun::append_fingerprint(&mut bytes);
        }
        self.send(to, bytes).await;
    }

    async fn accept_loop(self: Arc<Self>, listener: TcpListener, acceptor: TlsAcceptor) {
        loop {
            let (tcp, peer) = match listener.accept().await {
                Ok(got) => got,
                Err(e) => {
                    tracing::warn!(error = %e, "turn accept failed");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            // A connection holds at most one allocation; twice the allocation
            // cap leaves room for clients reconnecting (CHOSEN).
            if self.state.lock().unwrap().streams.len()
                >= self.cfg.max_allocations.saturating_mul(2)
            {
                continue;
            }
            if self
                .state
                .lock()
                .unwrap()
                .streams
                .keys()
                .filter(|c| c.addr.ip() == peer.ip())
                .count()
                >= MAX_PER_IP
            {
                self.limited.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            let _ = tcp.set_nodelay(true);
            tokio::spawn(self.clone().serve_stream(acceptor.clone(), tcp, peer));
        }
    }

    /// One TLS connection: its requests in, its replies and relayed data out,
    /// and its allocation freed when it closes.
    async fn serve_stream(
        self: Arc<Self>,
        acceptor: TlsAcceptor,
        tcp: TcpStream,
        peer: SocketAddr,
    ) {
        let tls =
            match tokio::time::timeout(Duration::from_secs(HANDSHAKE_SECS), acceptor.accept(tcp))
                .await
            {
                Ok(Ok(tls)) => tls,
                Ok(Err(e)) => {
                    tracing::info!(%peer, error = %e, "turn tls handshake failed");
                    return;
                }
                Err(_) => {
                    tracing::info!(%peer, "turn tls handshake timed out");
                    return;
                }
            };
        tracing::info!(%peer, "turn tls connection");
        let client = Client {
            transport: Transport::Tls,
            addr: peer,
        };
        let (mut rd, mut wr) = tokio::io::split(tls);
        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(STREAM_QUEUE);
        self.state.lock().unwrap().streams.insert(client, tx);
        let writer = tokio::spawn(async move {
            // Frames queued behind the first go out in the same write, so a
            // busy connection costs one TLS record and one send for a burst
            // and not one for each datagram. The bytes on the stream are the
            // same either way.
            let mut out: Vec<u8> = Vec::with_capacity(WRITE_COALESCE);
            while let Some(bytes) = rx.recv().await {
                out.clear();
                out.extend_from_slice(&bytes);
                while out.len() < WRITE_COALESCE {
                    match rx.try_recv() {
                        Ok(more) => out.extend_from_slice(&more),
                        Err(_) => break,
                    }
                }
                if wr.write_all(&out).await.is_err() {
                    return;
                }
            }
            let _ = wr.shutdown().await;
        });
        let mut framer = Framer::default();
        let mut buf = vec![0u8; 4096];
        'read: loop {
            let n = match rd.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            framer.push(&buf[..n]);
            loop {
                match framer.next_frame_ref() {
                    Ok(Some(frame)) => self.handle(client, frame).await,
                    Ok(None) => break,
                    Err(_) => {
                        tracing::info!(%peer, "turn stream lost its framing");
                        break 'read;
                    }
                }
            }
        }
        {
            let mut st = self.state.lock().unwrap();
            st.streams.remove(&client);
            Self::remove(&mut st, client);
        }
        // Dropping the queue's sender ends the writer once it has flushed; a
        // peer that has stopped reading does not get to hold it open.
        let abort = writer.abort_handle();
        if tokio::time::timeout(Duration::from_secs(5), writer)
            .await
            .is_err()
        {
            abort.abort();
        }
        tracing::info!(%peer, "turn tls connection closed");
    }

    /// A DTLS datagram from `peer`: to its session, or the start of one.
    /// Never waits, so one slow session cannot hold up the socket.
    fn dtls_datagram(self: &Arc<Self>, peer: SocketAddr, d: &[u8]) {
        let Some(config) = &self.dtls else { return };
        let Some(cert) = &self.cfg.dtls else { return };
        let mut st = self.state.lock().unwrap();
        if let Some(inbox) = st.dtls.get(&peer) {
            match inbox.try_send((peer, d.to_vec())) {
                // A full queue drops the datagram, as a full socket buffer would.
                Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => return,
                // The session ended; this datagram may start the next one.
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    st.dtls.remove(&peer);
                }
            }
        }
        // PES 2021 sends its peer traffic in the session it allocated with,
        // but from another of its UDP ports (OBSERVED: the same epoch and a
        // continuing sequence from a new source port). So an application
        // record from an unknown port goes to every session of that host;
        // the one it authenticates in takes the port as its own.
        if d[0] == 23 {
            let mut offered: Vec<mpsc::Sender<(SocketAddr, Vec<u8>)>> = Vec::new();
            for (addr, tx) in &st.dtls {
                if addr.ip() == peer.ip() && !offered.iter().any(|o| o.same_channel(tx)) {
                    offered.push(tx.clone());
                }
            }
            for tx in offered {
                let _ = tx.try_send((peer, d.to_vec()));
            }
            return;
        }
        // Only a handshake starts a session, and no more of them than TLS
        // connections are allowed (CHOSEN, as there).
        if d[0] != 22 || st.dtls.len() >= self.cfg.max_allocations.saturating_mul(2) {
            return;
        }
        if st.dtls.keys().filter(|a| a.ip() == peer.ip()).count() >= MAX_PER_IP {
            self.limited.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let client = Client {
            transport: Transport::Dtls,
            addr: peer,
        };
        let (in_tx, in_rx) = mpsc::channel::<(SocketAddr, Vec<u8>)>(STREAM_QUEUE);
        let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>(STREAM_QUEUE);
        let _ = in_tx.try_send((peer, d.to_vec()));
        st.dtls.insert(peer, in_tx.clone());
        st.streams.insert(client, out_tx.clone());
        let dtls = dimpl::Dtls::new_12(config.clone(), cert.clone(), Instant::now());
        tokio::spawn(
            self.clone()
                .serve_dtls(client, dtls, (in_tx, in_rx), (out_tx, out_rx)),
        );
    }

    /// One DTLS session: its datagrams in, its TURN messages to the handler,
    /// their replies and relayed data out as application data, and its
    /// allocation freed when it ends.
    async fn serve_dtls(
        self: Arc<Self>,
        client: Client,
        mut dtls: dimpl::Dtls,
        (in_tx, mut inbox): DatagramIn,
        (out_tx, mut outbox): (mpsc::Sender<Vec<u8>>, mpsc::Receiver<Vec<u8>>),
    ) {
        let peer = client.addr;
        // Where records go: the client's latest port that sent an
        // authenticated record.
        let mut reply_to = peer;
        let idle = Duration::from_secs(u64::from(self.cfg.max_lifetime) + DTLS_IDLE_MARGIN_SECS);
        let mut heard = Instant::now();
        let mut connected = false;
        // Set once the client's records turn out to be PES 2021's
        // (`without_trailer`); replies then end in a NUL, as its own messages
        // do. INFERRED: with standard records it read neither a reply without
        // the NUL nor one laid out with its trailer.
        let mut pes2021_records = false;
        let mut buf = vec![0u8; 4096];
        let mut delivered = Delivered::default();
        let mut taken = Delivered::default();
        // The two timers are armed once and moved only when their deadline
        // does, because a new timer per loop turn is a timer-wheel insertion
        // and removal for every datagram.
        let timer = tokio::time::sleep_until(tokio::time::Instant::now());
        tokio::pin!(timer);
        let mut timer_at: Option<Instant> = None;
        let idle_timer = tokio::time::sleep_until(tokio::time::Instant::from_std(heard + idle));
        tokio::pin!(idle_timer);
        let why = match dtls.handle_timeout(Instant::now()) {
            Err(e) => format!("dtls: {e}"),
            Ok(()) => 'session: loop {
                // Drain the engine to its next timer before waiting again.
                delivered.clear();
                let next = loop {
                    match dtls.poll_output(&mut buf) {
                        dimpl::Output::Packet(p) => {
                            let _ = self.socket.send_to(p, reply_to).await;
                        }
                        dimpl::Output::BufferTooSmall { needed } => buf.resize(needed, 0),
                        dimpl::Output::Timeout(at) => break at,
                        dimpl::Output::Connected => {
                            connected = true;
                            tracing::info!(%peer, "turn dtls session");
                        }
                        dimpl::Output::ApplicationData(d) => delivered.push(d),
                        dimpl::Output::CloseNotify => {
                            break 'session "closed by the client".to_string()
                        }
                        _ => {}
                    }
                };
                for d in delivered.iter() {
                    self.handle(client, d).await;
                }
                if timer_at != Some(next) {
                    timer.as_mut().reset(tokio::time::Instant::from_std(next));
                    timer_at = Some(next);
                }
                tokio::select! {
                    got = inbox.recv() => {
                        let Some((from, d)) = got else { break "closed".to_string() };
                        // A client that restarted on the same address: end
                        // this session so its retransmitted hello starts the
                        // next one.
                        if connected && is_client_hello(&d) && from == peer {
                            break "the client started a new handshake".to_string();
                        }
                        // Only a session's own records count as hearing from
                        // it; one offered from another port may be anyone's.
                        if from == reply_to || from == peer {
                            heard = Instant::now();
                        }
                        if let Err(e) = dtls.handle_packet(&d) {
                            break format!("dtls: {e}");
                        }
                        // PES 2021 counts two stray bytes after the tag in
                        // its application records, so a standard decrypt of
                        // them fails; without those bytes they decrypt (see
                        // `without_trailer`). Tried only when the record as
                        // sent gave nothing, so a standard peer is untouched.
                        if connected {
                            taken.clear();
                            let mut closed = drain(&mut dtls, &mut buf, &self.socket, reply_to, &mut taken).await;
                            if taken.is_empty() && !closed {
                                if let Some(trimmed) = without_trailer(&d) {
                                    if let Err(e) = dtls.handle_packet(&trimmed) {
                                        break format!("dtls: {e}");
                                    }
                                    closed = drain(&mut dtls, &mut buf, &self.socket, reply_to, &mut taken).await;
                                    if !taken.is_empty() && !pes2021_records {
                                        pes2021_records = true;
                                        tracing::debug!(%peer, "turn dtls session uses PES 2021 records");
                                    }
                                }
                            }
                            if !taken.is_empty() && from != reply_to {
                                heard = Instant::now();
                                reply_to = from;
                                self.state.lock().unwrap().dtls.insert(from, in_tx.clone());
                                tracing::debug!(%peer, now = %from, "turn dtls session moved to another port");
                            }
                            for d in taken.iter() {
                                self.handle(client, d).await;
                            }
                            if closed {
                                break "closed by the client".to_string();
                            }
                        }
                    }
                    Some(mut bytes) = outbox.recv() => {
                        if pes2021_records {
                            bytes.push(0);
                        }
                        if let Err(e) = dtls.send_application_data(&bytes) {
                            break format!("dtls: {e}");
                        }
                    }
                    _ = &mut timer => {
                        timer_at = None;
                        if let Err(e) = dtls.handle_timeout(Instant::now()) {
                            break format!("dtls: {e}");
                        }
                    }
                    _ = &mut idle_timer => {
                        // `heard` moves on every datagram and the timer does
                        // not, so it fires at the old deadline and is moved
                        // to the new one unless the session really is idle.
                        let due = heard + idle;
                        if due <= Instant::now() {
                            break "idle".to_string();
                        }
                        idle_timer.as_mut().reset(tokio::time::Instant::from_std(due));
                    }
                }
            },
        };
        {
            let mut st = self.state.lock().unwrap();
            st.dtls.retain(|_, tx| !tx.same_channel(&in_tx));
            if st
                .streams
                .get(&client)
                .is_some_and(|tx| tx.same_channel(&out_tx))
            {
                st.streams.remove(&client);
                Self::remove(&mut st, client);
            }
        }
        if connected {
            tracing::info!(%peer, why = %why, "turn dtls session closed");
        } else {
            tracing::info!(%peer, why = %why, "turn dtls handshake failed");
        }
    }

    async fn handle(self: &Arc<Self>, from: Client, d: &[u8]) {
        tracing::debug!(client = %from, bytes = %stun::hex(d), "turn received");
        if d.first().is_some_and(|b| (0x40..0x80).contains(b)) {
            self.channel_data(from, d).await;
            return;
        }
        if is_request(d) && !self.admit_request(from.addr.ip()) {
            return;
        }
        let Some(msg) = Message::parse(d) else { return };
        match (msg.method(), msg.class()) {
            (stun::BINDING, Class::Request) => {
                let r = Builder::new(stun::BINDING, Class::Success, msg.tid)
                    .xor_address(stun::ATTR_XOR_MAPPED_ADDRESS, from.addr)
                    .finish();
                self.respond(from, &msg, r).await;
            }
            (stun::SEND, Class::Indication) => self.send_indication(from, &msg).await,
            (
                stun::ALLOCATE | stun::REFRESH | stun::CREATE_PERMISSION | stun::CHANNEL_BIND,
                Class::Request,
            ) => {
                let now = now_secs();
                let key = match self.authenticate(&msg, d, now) {
                    Ok(key) => key,
                    Err(reply) => {
                        self.respond(from, &msg, reply).await;
                        return;
                    }
                };
                let reply = match msg.method() {
                    stun::ALLOCATE => self.allocate(from, &msg, &key).await,
                    stun::REFRESH => self.refresh(from, &msg, &key),
                    stun::CREATE_PERMISSION => self.create_permission(from, &msg, &key),
                    _ => self.channel_bind(from, &msg, &key),
                };
                self.respond(from, &msg, reply).await;
            }
            _ => {}
        }
    }

    fn challenge(&self, req: &Message, code: u16, reason: &str, now: u64) -> Vec<u8> {
        Builder::new(req.method(), Class::Error, req.tid)
            .error(code, reason)
            .text(stun::ATTR_REALM, &self.cfg.realm)
            .text(stun::ATTR_NONCE, &make_nonce(&self.cfg.secret, now))
            .finish()
    }

    fn fail(&self, req: &Message, code: u16, reason: &str, key: &[u8]) -> Vec<u8> {
        Builder::new(req.method(), Class::Error, req.tid)
            .error(code, reason)
            .finish_with_integrity(key)
    }

    /// The integrity key for an authenticated request, or the error reply.
    fn authenticate(&self, msg: &Message, raw: &[u8], now: u64) -> Result<[u8; 16], Vec<u8>> {
        let Some(at) = msg.integrity_at else {
            return Err(self.challenge(msg, 401, "Unauthorized", now));
        };
        let (Some(user), Some(nonce)) = (msg.text(stun::ATTR_USERNAME), msg.text(stun::ATTR_NONCE))
        else {
            return Err(self.challenge(msg, 401, "Unauthorized", now));
        };
        match check_nonce(&self.cfg.secret, &nonce, now) {
            NonceState::Fresh => {}
            NonceState::Stale => return Err(self.challenge(msg, 438, "Stale Nonce", now)),
            NonceState::Invalid => return Err(self.challenge(msg, 401, "Unauthorized", now)),
        }
        let Some(password) = password_if_valid(&self.cfg.secret, &user, now) else {
            return Err(self.challenge(msg, 401, "Unauthorized", now));
        };
        let key = stun::long_term_key(&user, &self.cfg.realm, &password);
        if !stun::integrity_ok(raw, at, &key) {
            return Err(self.challenge(msg, 401, "Unauthorized", now));
        }
        Ok(key)
    }

    async fn bind_relay(&self) -> Option<(Arc<UdpSocket>, u16)> {
        let (first, last) = self.cfg.relay_ports;
        if first > last {
            return None;
        }
        let span = u32::from(last - first) + 1;
        let mut r = [0u8; 4];
        getrandom::fill(&mut r).ok()?;
        let start = u32::from_le_bytes(r) % span;
        for i in 0..span.min(256) {
            let port = first + ((start + i) % span) as u16;
            if self.state.lock().unwrap().ports.contains_key(&port) {
                continue;
            }
            if let Ok(s) = UdpSocket::bind(SocketAddr::new(self.cfg.bind.ip(), port)).await {
                return Some((Arc::new(s), port));
            }
        }
        None
    }

    /// RFC 5766 section 6.2 and 7.2: a request below the default gets the
    /// default, one above it gets at most the configured maximum, and 0 (a
    /// Refresh's delete) stays 0. PES 2021 asks for 60 seconds and renews its
    /// allocation a fixed margin before expiry; granted 60 it renewed on every
    /// tick and never kept one (observed, retail client under a debugger).
    fn lifetime_of(&self, msg: &Message) -> u32 {
        let asked = msg
            .attr(stun::ATTR_LIFETIME)
            .and_then(|v| v.get(..4))
            .map(|v| u32::from_be_bytes([v[0], v[1], v[2], v[3]]))
            .unwrap_or(DEFAULT_LIFETIME);
        match asked {
            0 => 0,
            a if a <= DEFAULT_LIFETIME => DEFAULT_LIFETIME.min(self.cfg.max_lifetime),
            a => a.min(self.cfg.max_lifetime),
        }
    }

    /// SOFTWARE is required, not decoration: PES 2021's TURN client reads it
    /// as `<host>:<port>,<text>,<state>` and keeps an allocation only when
    /// that parses with state 0 (READ: wire 0x8022 is its attribute 0, fed to
    /// the allocation's state at `0x14206e290` and split on `,` by
    /// `0x1411f2440`, the first field through a host and port parser and the
    /// last as an integer below 4; `0x1411f8ae0` drops anything but 0, and
    /// `0x1411f7d20` allocates again on the named server). Without it, or
    /// with plain text, the client dropped every allocation (observed under
    /// a debugger). The server names itself, on the port the client used.
    /// The middle field is not read on this path; CHOSEN.
    ///
    /// Given this reply over TLS, the client allocated again on the named
    /// host and port over UDP with DTLS (OBSERVED), so with TLS the named
    /// port is the TLS port and DTLS is served on the UDP port of the same
    /// number only when `port` and `tls_port` are equal.
    fn allocate_reply(
        &self,
        from: Client,
        msg: &Message,
        port: u16,
        lifetime: u32,
        key: &[u8],
    ) -> Vec<u8> {
        let own_port = match from.transport {
            Transport::Udp | Transport::Dtls => self.udp_port,
            Transport::Tls => self.tls_port,
        };
        let software = format!("{}:{own_port},{SOFTWARE_NAME},0", self.cfg.advertise_ip);
        Builder::new(stun::ALLOCATE, Class::Success, msg.tid)
            .xor_address(
                stun::ATTR_XOR_RELAYED_ADDRESS,
                SocketAddr::new(self.cfg.advertise_ip, port),
            )
            .u32(stun::ATTR_LIFETIME, lifetime)
            .xor_address(stun::ATTR_XOR_MAPPED_ADDRESS, from.addr)
            .text(stun::ATTR_SOFTWARE, &software)
            .finish_with_integrity(key)
    }

    async fn allocate(self: &Arc<Self>, from: Client, msg: &Message, key: &[u8]) -> Vec<u8> {
        if let Some(t) = msg.attr(stun::ATTR_REQUESTED_TRANSPORT) {
            if t.first() != Some(&17) {
                return self.fail(msg, 442, "Unsupported Transport Protocol", key);
            }
        }
        {
            let st = self.state.lock().unwrap();
            if let Some(a) = st.allocs.get(&from) {
                // A retransmitted request gets its answer again; a new one is a
                // second allocation on the same 5-tuple.
                if a.tid == msg.tid {
                    let left = a
                        .expires
                        .saturating_duration_since(Instant::now())
                        .as_secs() as u32;
                    return self.allocate_reply(from, msg, a.port, left, key);
                }
                return self.fail(msg, 437, "Allocation Mismatch", key);
            }
            if st.allocs.len() >= self.cfg.max_allocations
                || st
                    .allocs
                    .keys()
                    .filter(|c| c.addr.ip() == from.addr.ip())
                    .count()
                    >= MAX_PER_IP
            {
                return self.fail(msg, 508, "Insufficient Capacity", key);
            }
        }
        let Some((relay, port)) = self.bind_relay().await else {
            return self.fail(msg, 508, "Insufficient Capacity", key);
        };
        let lifetime = self.lifetime_of(msg).max(1);
        let task = tokio::spawn(self.clone().relay_loop(relay.clone(), from, port));
        let alloc = Alloc {
            tid: msg.tid,
            relay,
            port,
            expires: Instant::now() + Duration::from_secs(u64::from(lifetime)),
            perms: HashMap::new(),
            chan_to_peer: HashMap::new(),
            peer_to_chan: HashMap::new(),
            task,
            window_start: Instant::now(),
            window_count: 0,
        };
        {
            let mut st = self.state.lock().unwrap();
            // A connection or session that closed while its relay socket was
            // being bound has nobody to answer to.
            if from.transport != Transport::Udp && !st.streams.contains_key(&from) {
                alloc.task.abort();
                return self.fail(msg, 437, "Allocation Mismatch", key);
            }
            st.ports.insert(port, from);
            st.allocs.insert(from, alloc);
        }
        tracing::info!(client = %from, port, lifetime, "turn allocation");
        self.allocate_reply(from, msg, port, lifetime, key)
    }

    fn refresh(&self, from: Client, msg: &Message, key: &[u8]) -> Vec<u8> {
        let mut st = self.state.lock().unwrap();
        if !st.allocs.contains_key(&from) {
            return self.fail(msg, 437, "Allocation Mismatch", key);
        }
        let lifetime = self.lifetime_of(msg);
        if lifetime == 0 {
            Self::remove(&mut st, from);
        } else if let Some(a) = st.allocs.get_mut(&from) {
            a.expires = Instant::now() + Duration::from_secs(u64::from(lifetime));
            let expires = a.expires;
            for until in a.perms.values_mut() {
                *until = (*until).max(expires);
            }
        }
        Builder::new(stun::REFRESH, Class::Success, msg.tid)
            .u32(stun::ATTR_LIFETIME, lifetime)
            .finish_with_integrity(key)
    }

    fn create_permission(&self, from: Client, msg: &Message, key: &[u8]) -> Vec<u8> {
        let peers: Vec<SocketAddr> = msg
            .attrs
            .iter()
            .filter(|(k, _)| *k == stun::ATTR_XOR_PEER_ADDRESS)
            .filter_map(|(_, v)| stun::decode_xor_address(v, &msg.tid))
            .collect();
        let mut st = self.state.lock().unwrap();
        let Some(a) = st.allocs.get_mut(&from) else {
            return self.fail(msg, 437, "Allocation Mismatch", key);
        };
        if peers.is_empty() {
            return self.fail(msg, 400, "Bad Request", key);
        }
        let added = peers
            .iter()
            .filter(|p| !a.perms.contains_key(&p.ip()))
            .count();
        if a.perms.len() + added > MAX_PERMISSIONS {
            return self.fail(msg, 508, "Insufficient Capacity", key);
        }
        let until = permission_until(Instant::now(), a.expires);
        for p in peers {
            a.perms.insert(p.ip(), until);
        }
        Builder::new(stun::CREATE_PERMISSION, Class::Success, msg.tid).finish_with_integrity(key)
    }

    fn channel_bind(&self, from: Client, msg: &Message, key: &[u8]) -> Vec<u8> {
        let chan = msg
            .attr(stun::ATTR_CHANNEL_NUMBER)
            .and_then(|v| v.get(..2))
            .map(|v| u16::from_be_bytes([v[0], v[1]]));
        let peer = msg.xor_address(stun::ATTR_XOR_PEER_ADDRESS);
        let mut st = self.state.lock().unwrap();
        let Some(a) = st.allocs.get_mut(&from) else {
            return self.fail(msg, 437, "Allocation Mismatch", key);
        };
        let (Some(chan), Some(peer)) = (chan, peer) else {
            return self.fail(msg, 400, "Bad Request", key);
        };
        if !(0x4000..=0x7FFE).contains(&chan) {
            return self.fail(msg, 400, "Bad Request", key);
        }
        if !a.chan_to_peer.contains_key(&chan) && a.chan_to_peer.len() >= MAX_CHANNELS {
            return self.fail(msg, 508, "Insufficient Capacity", key);
        }
        // A channel stays with its peer and a peer with its channel (RFC 5766
        // section 11.2); rebinding the same pair only refreshes it.
        if a.chan_to_peer.get(&chan).is_some_and(|p| *p != peer)
            || a.peer_to_chan.get(&peer).is_some_and(|c| *c != chan)
        {
            return self.fail(msg, 400, "Bad Request", key);
        }
        a.chan_to_peer.insert(chan, peer);
        a.peer_to_chan.insert(peer, chan);
        a.perms
            .insert(peer.ip(), permission_until(Instant::now(), a.expires));
        Builder::new(stun::CHANNEL_BIND, Class::Success, msg.tid).finish_with_integrity(key)
    }

    async fn send_indication(&self, from: Client, msg: &Message) {
        let (Some(peer), Some(data)) = (
            msg.xor_address(stun::ATTR_XOR_PEER_ADDRESS),
            msg.attr(stun::ATTR_DATA),
        ) else {
            return;
        };
        self.forward(from, Target::Peer(peer), data).await;
    }

    async fn channel_data(&self, from: Client, d: &[u8]) {
        if d.len() < 4 {
            return;
        }
        let chan = u16::from_be_bytes([d[0], d[1]]);
        let len = u16::from_be_bytes([d[2], d[3]]) as usize;
        if d.len() < 4 + len {
            return;
        }
        self.forward(from, Target::Channel(chan), &d[4..4 + len])
            .await;
    }

    /// Relay a client's datagram to its peer, if the allocation holds a
    /// permission for the peer's address and is within its sending allowance.
    /// One lock covers the channel lookup, the permission check, the count
    /// and the destination.
    ///
    /// A peer that is another allocation of this server is not sent through
    /// the kernel: its datagram would leave one relay socket, arrive at
    /// another and be read by that allocation's task, which then does what
    /// is done here for it. That is two system calls, a readiness wakeup and
    /// a task switch per datagram that only reach a table in this process, so
    /// the destination's permission, channel and queue are taken directly.
    /// What its client receives is the same.
    async fn forward(&self, client: Client, to: Target, data: &[u8]) {
        enum Next {
            Socket(Arc<UdpSocket>, SocketAddr),
            Local {
                dest: Client,
                chan: Option<u16>,
                from: SocketAddr,
            },
        }
        let next = {
            let mut st = self.state.lock().unwrap();
            let now = Instant::now();
            let (port, peer) = {
                let Some(a) = st.allocs.get_mut(&client) else {
                    return;
                };
                let peer = match to {
                    Target::Peer(peer) => peer,
                    Target::Channel(chan) => match a.chan_to_peer.get(&chan) {
                        Some(peer) => *peer,
                        None => return,
                    },
                };
                if !a.perms.get(&peer.ip()).is_some_and(|until| *until > now) {
                    return;
                }
                if now.duration_since(a.window_start) >= SECOND {
                    a.window_start = now;
                    a.window_count = 0;
                }
                if a.window_count >= DATA_PER_SEC {
                    self.limited.fetch_add(1, Ordering::Relaxed);
                    return;
                }
                a.window_count += 1;
                (a.port, peer)
            };
            let local = (peer.ip() == self.cfg.advertise_ip)
                .then(|| st.ports.get(&peer.port()).copied())
                .flatten();
            match local {
                Some(dest) => {
                    // As `relay_loop` would see it: from the sender's
                    // advertised address, kept only under a permission.
                    let from = SocketAddr::new(self.cfg.advertise_ip, port);
                    let Some(b) = st.allocs.get(&dest) else {
                        return;
                    };
                    if !b.perms.get(&from.ip()).is_some_and(|until| *until > now) {
                        return;
                    }
                    Next::Local {
                        dest,
                        chan: b.peer_to_chan.get(&from).copied(),
                        from,
                    }
                }
                None => match st.allocs.get(&client) {
                    Some(a) => Next::Socket(a.relay.clone(), peer),
                    None => return,
                },
            }
        };
        match next {
            Next::Socket(relay, target) => {
                let _ = relay.send_to(data, target).await;
            }
            Next::Local { dest, chan, from } => {
                let mut frame = take_scratch();
                build_frame(&mut frame, dest.transport, chan, from, data);
                self.send_reusing(dest, &mut frame).await;
                give_scratch(frame);
            }
        }
    }

    /// Datagrams arriving at one allocation's relay socket, on their way to
    /// the client as ChannelData or a Data indication.
    async fn relay_loop(self: Arc<Self>, relay: Arc<UdpSocket>, client: Client, port: u16) {
        let mut buf = vec![0u8; 4096];
        // One frame buffer for the allocation's life: UDP clients are sent
        // from it directly, and stream clients get it moved into their queue.
        let mut frame: Vec<u8> = Vec::with_capacity(FRAME_CAPACITY);
        loop {
            let Ok((n, src)) = relay.recv_from(&mut buf).await else {
                return;
            };
            self.relay_reads.fetch_add(1, Ordering::Relaxed);
            let (peer, chan) = {
                let st = self.state.lock().unwrap();
                if st.ports.get(&port) != Some(&client) {
                    return;
                }
                let Some(a) = st.allocs.get(&client) else {
                    return;
                };
                let peer = self.attribute(&st, src);
                if !a
                    .perms
                    .get(&peer.ip())
                    .is_some_and(|until| *until > Instant::now())
                {
                    continue;
                }
                (peer, a.peer_to_chan.get(&peer).copied())
            };
            build_frame(&mut frame, client.transport, chan, peer, &buf[..n]);
            self.send_reusing(client, &mut frame).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    const SECRET: &[u8] = b"test secret";

    #[test]
    fn credentials_check_out_until_they_expire() {
        let c = credentials(SECRET, 42, 1_000, 600);
        assert_eq!(c.id, "1600:42");
        assert_eq!(
            password_if_valid(SECRET, &c.id, 1_599).as_deref(),
            Some(c.pw.as_str())
        );
        assert_eq!(password_if_valid(SECRET, &c.id, 1_600), None);
        assert_eq!(password_if_valid(SECRET, "nonsense", 0), None);
        assert_eq!(password_if_valid(SECRET, "9999:notapid", 0), None);
        // Another deployment's secret derives another password.
        assert_ne!(
            password_if_valid(b"other", &c.id, 0),
            password_if_valid(SECRET, &c.id, 0)
        );
    }

    #[test]
    fn nonces_go_stale_and_cannot_be_forged() {
        let n = make_nonce(SECRET, 5_000);
        assert_eq!(check_nonce(SECRET, &n, 5_100), NonceState::Fresh);
        assert_eq!(
            check_nonce(SECRET, &n, 5_000 + NONCE_SECS + 1),
            NonceState::Stale
        );
        assert_eq!(check_nonce(b"other", &n, 5_100), NonceState::Invalid);
        assert_eq!(check_nonce(SECRET, "short", 0), NonceState::Invalid);
    }

    /// A TURN client on a real socket, speaking the RFC's long-term flow.
    struct Client {
        socket: UdpSocket,
        server: SocketAddr,
        user: String,
        key: Option<[u8; 16]>,
        realm: String,
        nonce: String,
        relayed: Option<SocketAddr>,
    }

    impl Client {
        async fn new(server: SocketAddr, pid: i64) -> Self {
            let c = credentials(SECRET, pid, now_secs(), 600);
            let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let key = Some(stun::long_term_key(&c.id, "pes", &c.pw));
            Self {
                socket,
                server,
                user: c.id,
                key,
                realm: "pes".into(),
                nonce: String::new(),
                relayed: None,
            }
        }

        async fn roundtrip(&self, bytes: &[u8]) -> Message {
            self.socket.send_to(bytes, self.server).await.unwrap();
            let mut buf = vec![0u8; 2048];
            let (n, _) =
                tokio::time::timeout(Duration::from_secs(2), self.socket.recv_from(&mut buf))
                    .await
                    .unwrap()
                    .unwrap();
            Message::parse(&buf[..n]).expect("a STUN reply")
        }

        fn request(&self, method: u16, tid: u8) -> Builder {
            Builder::new(method, Class::Request, [tid; 12])
        }

        fn signed(&self, b: Builder) -> Vec<u8> {
            b.text(stun::ATTR_USERNAME, &self.user)
                .text(stun::ATTR_REALM, &self.realm)
                .text(stun::ATTR_NONCE, &self.nonce)
                .finish_with_integrity(&self.key.unwrap())
        }

        async fn allocate(&mut self) -> Message {
            let first = self
                .roundtrip(
                    &self
                        .request(stun::ALLOCATE, 1)
                        .raw(stun::ATTR_REQUESTED_TRANSPORT, &[17, 0, 0, 0])
                        .finish(),
                )
                .await;
            assert_eq!(
                first.typ, 0x0113,
                "the unauthenticated request is challenged"
            );
            self.nonce = first.text(stun::ATTR_NONCE).expect("nonce");
            self.realm = first.text(stun::ATTR_REALM).expect("realm");
            let req = self.signed(
                self.request(stun::ALLOCATE, 2)
                    .raw(stun::ATTR_REQUESTED_TRANSPORT, &[17, 0, 0, 0]),
            );
            let ok = self.roundtrip(&req).await;
            if ok.typ == 0x0103 {
                self.relayed = ok.xor_address(stun::ATTR_XOR_RELAYED_ADDRESS);
            }
            ok
        }
    }

    async fn server() -> SocketAddr {
        let cfg = Config {
            bind: "127.0.0.1:0".parse().unwrap(),
            advertise_ip: "127.0.0.1".parse().unwrap(),
            relay_ports: (40000, 40199),
            realm: "pes".into(),
            secret: SECRET.to_vec(),
            max_lifetime: 600,
            max_allocations: 16,
            tls: None,
            dtls: None,
        };
        let s = TurnServer::bind(cfg).await.unwrap();
        let addr = s.local_addr().unwrap();
        tokio::spawn(s.run());
        addr
    }

    #[tokio::test]
    async fn an_allocation_is_challenged_then_granted_with_a_signed_reply() {
        let addr = server().await;
        let mut a = Client::new(addr, 1).await;
        let ok = a.allocate().await;
        assert_eq!(ok.typ, 0x0103);
        assert!(ok.integrity_at.is_some(), "success replies are signed");
        assert!((40000..=40199).contains(&a.relayed.unwrap().port()));
        assert_eq!(
            ok.attr(stun::ATTR_LIFETIME),
            Some(&600u32.to_be_bytes()[..])
        );
    }

    #[tokio::test]
    async fn wrong_credentials_are_refused() {
        let addr = server().await;
        let mut a = Client::new(addr, 1).await;
        a.key = Some(stun::long_term_key(&a.user, "pes", "wrong"));
        let r = a.allocate().await;
        assert_eq!(r.typ, 0x0113);
        assert_eq!(
            r.attr(stun::ATTR_ERROR_CODE).map(|v| (v[2], v[3])),
            Some((4, 1))
        );
    }

    #[tokio::test]
    async fn two_players_exchange_datagrams_through_their_allocations() {
        let addr = server().await;
        let mut a = Client::new(addr, 1).await;
        let mut b = Client::new(addr, 2).await;
        assert_eq!(a.allocate().await.typ, 0x0103);
        assert_eq!(b.allocate().await.typ, 0x0103);
        let (ra, rb) = (a.relayed.unwrap(), b.relayed.unwrap());

        // Each side permits the other's relayed address; A also binds a channel.
        let perm = |c: &Client, peer: SocketAddr| {
            c.signed(
                c.request(stun::CREATE_PERMISSION, 3)
                    .xor_address(stun::ATTR_XOR_PEER_ADDRESS, peer),
            )
        };
        assert_eq!(b.roundtrip(&perm(&b, ra)).await.typ, 0x0108);
        let bind = a.signed(
            a.request(stun::CHANNEL_BIND, 4)
                .raw(stun::ATTR_CHANNEL_NUMBER, &[0x40, 0x01, 0, 0])
                .xor_address(stun::ATTR_XOR_PEER_ADDRESS, rb),
        );
        assert_eq!(a.roundtrip(&bind).await.typ, 0x0109);

        // A to B over the channel; B has no channel, so it gets a Data indication.
        let mut frame = vec![0x40, 0x01, 0x00, 0x05];
        frame.extend_from_slice(b"hello");
        a.socket.send_to(&frame, addr).await.unwrap();
        let mut buf = vec![0u8; 2048];
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), b.socket.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        let data = Message::parse(&buf[..n]).expect("Data indication");
        assert_eq!(data.typ, 0x0017);
        assert_eq!(data.attr(stun::ATTR_DATA), Some(&b"hello"[..]));
        assert_eq!(
            data.xor_address(stun::ATTR_XOR_PEER_ADDRESS),
            Some(ra),
            "attributed to A's advertised relayed address"
        );

        // B back to A with a Send indication; A has the channel, so ChannelData.
        let send = Builder::new(stun::SEND, Class::Indication, [9; 12])
            .xor_address(stun::ATTR_XOR_PEER_ADDRESS, ra)
            .raw(stun::ATTR_DATA, b"world")
            .finish();
        b.socket.send_to(&send, addr).await.unwrap();
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), a.socket.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        // A has a permission for B via its channel bind.
        assert_eq!(&buf[..4], &[0x40, 0x01, 0x00, 0x05]);
        assert_eq!(&buf[4..n], b"world");
    }

    #[tokio::test]
    async fn a_datagram_without_a_permission_is_dropped() {
        let addr = server().await;
        let mut a = Client::new(addr, 1).await;
        let mut b = Client::new(addr, 2).await;
        a.allocate().await;
        b.allocate().await;
        let send = Builder::new(stun::SEND, Class::Indication, [9; 12])
            .xor_address(stun::ATTR_XOR_PEER_ADDRESS, b.relayed.unwrap())
            .raw(stun::ATTR_DATA, b"nope")
            .finish();
        a.socket.send_to(&send, addr).await.unwrap();
        let mut buf = vec![0u8; 64];
        assert!(
            tokio::time::timeout(Duration::from_millis(300), b.socket.recv_from(&mut buf))
                .await
                .is_err()
        );
    }

    #[test]
    fn a_permission_lasts_as_long_as_its_allocation() {
        let now = Instant::now();
        let soon = now + Duration::from_secs(60);
        let late = now + Duration::from_secs(600);
        assert_eq!(permission_until(now, soon), now + Duration::from_secs(300));
        assert_eq!(permission_until(now, late), late);
    }

    #[tokio::test]
    async fn refresh_with_zero_lifetime_frees_the_allocation() {
        let addr = server().await;
        let mut a = Client::new(addr, 1).await;
        a.allocate().await;
        let r = a
            .roundtrip(&a.signed(a.request(stun::REFRESH, 5).u32(stun::ATTR_LIFETIME, 0)))
            .await;
        assert_eq!(r.typ, 0x0104);
        let again = a
            .roundtrip(&a.signed(a.request(stun::REFRESH, 6).u32(stun::ATTR_LIFETIME, 60)))
            .await;
        assert_eq!(again.typ, 0x0114, "the allocation is gone");
    }

    #[tokio::test]
    async fn binding_answers_with_the_senders_address() {
        let addr = server().await;
        let a = Client::new(addr, 1).await;
        let r = a
            .roundtrip(&Builder::new(stun::BINDING, Class::Request, [3; 12]).finish())
            .await;
        assert_eq!(r.typ, 0x0101);
        assert_eq!(
            r.xor_address(stun::ATTR_XOR_MAPPED_ADDRESS),
            Some(a.socket.local_addr().unwrap())
        );
    }

    #[tokio::test]
    async fn a_local_peer_without_a_permission_for_the_sender_gets_nothing() {
        let (addr, _) = limited_server(16, 42100).await;
        let mut a = Client::new(addr, 1).await;
        let mut b = Client::new(addr, 2).await;
        assert_eq!(a.allocate().await.typ, 0x0103);
        assert_eq!(b.allocate().await.typ, 0x0103);
        let (ra, rb) = (a.relayed.unwrap(), b.relayed.unwrap());
        let perm = a.signed(
            a.request(stun::CREATE_PERMISSION, 3)
                .xor_address(stun::ATTR_XOR_PEER_ADDRESS, rb),
        );
        assert_eq!(a.roundtrip(&perm).await.typ, 0x0108);
        let send = Builder::new(stun::SEND, Class::Indication, [9; 12])
            .xor_address(stun::ATTR_XOR_PEER_ADDRESS, rb)
            .raw(stun::ATTR_DATA, b"one")
            .finish();
        a.socket.send_to(&send, addr).await.unwrap();
        let mut buf = vec![0u8; 2048];
        assert!(
            tokio::time::timeout(Duration::from_millis(200), b.socket.recv_from(&mut buf))
                .await
                .is_err(),
            "B holds no permission for A's address"
        );
        let perm = b.signed(
            b.request(stun::CREATE_PERMISSION, 3)
                .xor_address(stun::ATTR_XOR_PEER_ADDRESS, ra),
        );
        assert_eq!(b.roundtrip(&perm).await.typ, 0x0108);
        a.socket.send_to(&send, addr).await.unwrap();
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), b.socket.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        let data = Message::parse(&buf[..n]).expect("Data indication");
        assert_eq!(data.attr(stun::ATTR_DATA), Some(&b"one"[..]));
        assert_eq!(data.xor_address(stun::ATTR_XOR_PEER_ADDRESS), Some(ra));
    }

    async fn limited_server(max_allocations: usize, first_port: u16) -> (SocketAddr, Arc<Shared>) {
        let cfg = Config {
            bind: "127.0.0.1:0".parse().unwrap(),
            advertise_ip: "127.0.0.1".parse().unwrap(),
            relay_ports: (first_port, first_port + 399),
            realm: "pes".into(),
            secret: SECRET.to_vec(),
            max_lifetime: 600,
            max_allocations,
            tls: None,
            dtls: None,
        };
        let s = TurnServer::bind(cfg).await.unwrap();
        let addr = s.local_addr().unwrap();
        let shared = s.shared.clone();
        tokio::spawn(s.run());
        (addr, shared)
    }

    #[tokio::test]
    async fn requests_over_the_per_second_allowance_are_dropped_unanswered() {
        let (addr, shared) = limited_server(16, 40500).await;
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let binding = Builder::new(stun::BINDING, Class::Request, [3; 12]).finish();
        // Sent in one burst, well inside one window. The replies that fit the
        // socket buffer are counted; the rest are lost to it, which only
        // lowers the count.
        for i in 0..(CONTROL_PER_SEC + 500) {
            socket.send_to(&binding, addr).await.unwrap();
            if i % 20 == 19 {
                tokio::task::yield_now().await;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut answered = 0u32;
        let mut buf = vec![0u8; 2048];
        while let Ok(Ok(_)) =
            tokio::time::timeout(Duration::from_millis(20), socket.recv_from(&mut buf)).await
        {
            answered += 1;
        }
        assert!(answered <= CONTROL_PER_SEC, "answered {answered}");
        assert!(
            shared.limited.load(Ordering::Relaxed) >= 1,
            "nothing was limited"
        );
    }

    #[tokio::test]
    async fn permissions_and_channels_are_capped_per_allocation() {
        let (addr, _) = limited_server(16, 40900).await;
        let mut a = Client::new(addr, 1).await;
        assert_eq!(a.allocate().await.typ, 0x0103);
        let mut req = a.request(stun::CREATE_PERMISSION, 5);
        for i in 0..=MAX_PERMISSIONS {
            let peer = SocketAddr::new(
                IpAddr::V4(Ipv4Addr::new(10, 1, (i / 250) as u8, (i % 250) as u8 + 1)),
                9,
            );
            req = req.xor_address(stun::ATTR_XOR_PEER_ADDRESS, peer);
        }
        let refused = a.roundtrip(&a.signed(req)).await;
        assert_eq!(refused.typ, 0x0118, "over the permission cap");
        let peer: SocketAddr = "10.2.0.1:9".parse().unwrap();
        for i in 0..=MAX_CHANNELS {
            let chan = 0x4000 + i as u16;
            let peer = SocketAddr::new(peer.ip(), 1000 + i as u16);
            let bind = a.signed(
                a.request(stun::CHANNEL_BIND, 6)
                    .raw(
                        stun::ATTR_CHANNEL_NUMBER,
                        &[(chan >> 8) as u8, chan as u8, 0, 0],
                    )
                    .xor_address(stun::ATTR_XOR_PEER_ADDRESS, peer),
            );
            let r = a.roundtrip(&bind).await;
            if i < MAX_CHANNELS {
                assert_eq!(r.typ, 0x0109, "channel {i}");
            } else {
                assert_eq!(r.typ, 0x0119, "over the channel cap");
            }
        }
    }

    #[tokio::test]
    async fn an_allocation_sending_over_its_allowance_is_cut_off() {
        let (addr, shared) = limited_server(16, 41300).await;
        let mut a = Client::new(addr, 1).await;
        let mut b = Client::new(addr, 2).await;
        assert_eq!(a.allocate().await.typ, 0x0103);
        assert_eq!(b.allocate().await.typ, 0x0103);
        let perm = a.signed(
            a.request(stun::CREATE_PERMISSION, 3)
                .xor_address(stun::ATTR_XOR_PEER_ADDRESS, b.relayed.unwrap()),
        );
        assert_eq!(a.roundtrip(&perm).await.typ, 0x0108);
        let bind = a.signed(
            a.request(stun::CHANNEL_BIND, 4)
                .raw(stun::ATTR_CHANNEL_NUMBER, &[0x40, 0x01, 0, 0])
                .xor_address(stun::ATTR_XOR_PEER_ADDRESS, b.relayed.unwrap()),
        );
        assert_eq!(a.roundtrip(&bind).await.typ, 0x0109);
        let mut frame = vec![0x40, 0x01, 0x00, 0x04];
        frame.extend_from_slice(b"abcd");
        let total = DATA_PER_SEC as usize + 1000;
        for i in 0..total {
            a.socket.send_to(&frame, addr).await.unwrap();
            if i % 20 == 19 {
                tokio::task::yield_now().await;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let limited = shared.limited.load(Ordering::Relaxed);
        assert!(
            (500..=1000).contains(&limited),
            "{limited} of {total} datagrams limited"
        );
    }

    #[tokio::test]
    async fn one_address_cannot_hold_more_than_its_share_of_allocations() {
        let (addr, _) = limited_server(300, 41700).await;
        let mut held = Vec::new();
        for i in 0..MAX_PER_IP {
            let mut c = Client::new(addr, i as i64 + 1).await;
            assert_eq!(c.allocate().await.typ, 0x0103, "allocation {i}");
            held.push(c);
        }
        let mut one_more = Client::new(addr, 999).await;
        assert_eq!(
            one_more.allocate().await.typ,
            0x0113,
            "over the per-address cap"
        );
    }
}

#[cfg(test)]
pub(crate) mod tls_tests {
    use super::*;
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{DigitallySignedStruct, SignatureScheme};
    use tokio_rustls::client::TlsStream;
    use tokio_rustls::TlsConnector;

    const SECRET: &[u8] = b"tls test secret";

    /// What the PES 2021 client does with an empty `server_certificate`: take
    /// whatever certificate the server presents (OBSERVED).
    #[derive(Debug)]
    struct AcceptAnyCertificate(Arc<rustls::crypto::CryptoProvider>);

    impl ServerCertVerifier for AcceptAnyCertificate {
        fn verify_server_cert(
            &self,
            _: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            Ok(ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(
                message,
                cert,
                dss,
                &self.0.signature_verification_algorithms,
            )
        }
        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(
                message,
                cert,
                dss,
                &self.0.signature_verification_algorithms,
            )
        }
        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.0.signature_verification_algorithms.supported_schemes()
        }
    }

    pub(crate) fn connector() -> TlsConnector {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        // TLS 1.2 only, as the client negotiated.
        let cfg = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS12])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAnyCertificate(provider)))
            .with_no_client_auth();
        TlsConnector::from(Arc::new(cfg))
    }

    /// A server with TLS and DTLS, and its TLS and UDP addresses.
    async fn tls_server() -> (SocketAddr, SocketAddr, Arc<Shared>) {
        let localhost: IpAddr = "127.0.0.1".parse().unwrap();
        let id = crate::tls::identity(None, localhost).unwrap();
        let cfg = Config {
            bind: "127.0.0.1:0".parse().unwrap(),
            advertise_ip: localhost,
            relay_ports: (40200, 40399),
            realm: "pes".into(),
            secret: SECRET.to_vec(),
            max_lifetime: 600,
            max_allocations: 16,
            tls: Some(TlsListen {
                bind: "127.0.0.1:0".parse().unwrap(),
                config: crate::tls::tls_config(&id).unwrap(),
            }),
            dtls: Some(crate::tls::dtls_certificate(&id, localhost).unwrap().0),
        };
        let s = TurnServer::bind(cfg).await.unwrap();
        let addr = s.tls_local_addr().unwrap().unwrap();
        let udp = s.local_addr().unwrap();
        let shared = s.shared.clone();
        tokio::spawn(s.run());
        (addr, udp, shared)
    }

    struct TlsClient {
        tls: TlsStream<TcpStream>,
        local: SocketAddr,
        framer: Framer,
        user: String,
        key: [u8; 16],
        realm: String,
        nonce: String,
        relayed: Option<SocketAddr>,
    }

    impl TlsClient {
        async fn connect(server: SocketAddr, pid: i64) -> Self {
            let tcp = TcpStream::connect(server).await.unwrap();
            let local = tcp.local_addr().unwrap();
            let name = ServerName::try_from("127.0.0.1").unwrap();
            let tls = connector().connect(name, tcp).await.expect("tls handshake");
            let c = credentials(SECRET, pid, now_secs(), 600);
            let key = stun::long_term_key(&c.id, "pes", &c.pw);
            Self {
                tls,
                local,
                framer: Framer::default(),
                user: c.id,
                key,
                realm: String::new(),
                nonce: String::new(),
                relayed: None,
            }
        }

        async fn write(&mut self, bytes: &[u8]) {
            self.tls.write_all(bytes).await.unwrap();
            self.tls.flush().await.unwrap();
        }

        async fn read_frame(&mut self) -> Vec<u8> {
            let mut buf = vec![0u8; 4096];
            loop {
                if let Some(f) = self.framer.next_frame().expect("framed") {
                    return f;
                }
                let n = tokio::time::timeout(Duration::from_secs(2), self.tls.read(&mut buf))
                    .await
                    .expect("in time")
                    .unwrap();
                assert!(n > 0, "the server closed the stream");
                self.framer.push(&buf[..n]);
            }
        }

        async fn roundtrip(&mut self, bytes: &[u8]) -> (Message, Vec<u8>) {
            self.write(bytes).await;
            let raw = self.read_frame().await;
            (Message::parse(&raw).expect("a STUN reply"), raw)
        }

        /// Signed and fingerprinted, as the client's own requests are.
        fn signed(&self, b: Builder) -> Vec<u8> {
            let mut m = b
                .text(stun::ATTR_USERNAME, &self.user)
                .text(stun::ATTR_REALM, &self.realm)
                .text(stun::ATTR_NONCE, &self.nonce)
                .finish_with_integrity(&self.key);
            stun::append_fingerprint(&mut m);
            m
        }

        /// The client's own first Allocate, then the signed retry.
        async fn allocate(&mut self) -> Message {
            let (first, raw) = self.roundtrip(&stun::tests::PES2021_ALLOCATE).await;
            assert_eq!(
                first.typ, 0x0113,
                "the unauthenticated request is challenged"
            );
            assert_eq!(
                first.tid,
                Message::parse(&stun::tests::PES2021_ALLOCATE).unwrap().tid
            );
            let mut refingerprinted = raw[..raw.len() - 8].to_vec();
            stun::append_fingerprint(&mut refingerprinted);
            assert_eq!(
                refingerprinted, raw,
                "the challenge ends in a valid FINGERPRINT"
            );
            self.nonce = first.text(stun::ATTR_NONCE).expect("nonce");
            self.realm = first.text(stun::ATTR_REALM).expect("realm");
            let req = self.signed(
                Builder::new(stun::ALLOCATE, Class::Request, [2; 12])
                    .u32(stun::ATTR_LIFETIME, 60)
                    .raw(stun::ATTR_REQUESTED_TRANSPORT, &[17, 0, 0, 0]),
            );
            let (ok, raw) = self.roundtrip(&req).await;
            assert_eq!(ok.typ, 0x0103);
            let at = ok.integrity_at.expect("signed");
            assert!(stun::integrity_ok(&raw, at, &self.key));
            assert!(ok.attr(stun::ATTR_FINGERPRINT).is_some());
            let software = ok
                .text(stun::ATTR_SOFTWARE)
                .expect("the client drops an allocation without it");
            assert_eq!(
                software,
                format!(
                    "127.0.0.1:{},pes-turn,0",
                    self.tls.get_ref().0.peer_addr().unwrap().port()
                ),
                "the TLS listener names itself"
            );
            // The client's 60 is below the default, so it gets the default.
            assert_eq!(
                ok.attr(stun::ATTR_LIFETIME),
                Some(&600u32.to_be_bytes()[..])
            );
            assert_eq!(
                ok.xor_address(stun::ATTR_XOR_MAPPED_ADDRESS),
                Some(self.local),
                "the connection's own address"
            );
            self.relayed = ok.xor_address(stun::ATTR_XOR_RELAYED_ADDRESS);
            ok
        }

        async fn permit(&mut self, peer: SocketAddr) {
            let req = self.signed(
                Builder::new(stun::CREATE_PERMISSION, Class::Request, [3; 12])
                    .xor_address(stun::ATTR_XOR_PEER_ADDRESS, peer),
            );
            assert_eq!(self.roundtrip(&req).await.0.typ, 0x0108);
        }

        async fn bind_channel(&mut self, chan: u16, peer: SocketAddr) {
            let mut number = chan.to_be_bytes().to_vec();
            number.extend_from_slice(&[0, 0]);
            let req = self.signed(
                Builder::new(stun::CHANNEL_BIND, Class::Request, [4; 12])
                    .raw(stun::ATTR_CHANNEL_NUMBER, &number)
                    .xor_address(stun::ATTR_XOR_PEER_ADDRESS, peer),
            );
            assert_eq!(self.roundtrip(&req).await.0.typ, 0x0109);
        }

        async fn send_to(&mut self, peer: SocketAddr, data: &[u8]) {
            let send = Builder::new(stun::SEND, Class::Indication, [9; 12])
                .xor_address(stun::ATTR_XOR_PEER_ADDRESS, peer)
                .raw(stun::ATTR_DATA, data)
                .finish();
            self.write(&send).await;
        }
    }

    #[tokio::test]
    async fn two_tls_clients_reach_each_other_through_their_relayed_addresses() {
        let (addr, _, shared) = tls_server().await;
        let mut a = TlsClient::connect(addr, 1).await;
        let mut b = TlsClient::connect(addr, 2).await;
        a.allocate().await;
        b.allocate().await;
        let (ra, rb) = (a.relayed.unwrap(), b.relayed.unwrap());
        assert_ne!(ra, rb);
        a.permit(rb).await;
        b.permit(ra).await;

        // A's Send indication arrives at B as a Data indication from A's
        // relayed address.
        a.send_to(rb, b"hello").await;
        let data = Message::parse(&b.read_frame().await).expect("Data indication");
        assert_eq!(data.typ, 0x0017);
        assert_eq!(data.attr(stun::ATTR_DATA), Some(&b"hello"[..]));
        assert_eq!(data.xor_address(stun::ATTR_XOR_PEER_ADDRESS), Some(ra));

        // With a channel, B gets ChannelData. Two in a row only frame
        // correctly if the first was padded on the stream.
        b.bind_channel(0x4001, ra).await;
        a.send_to(rb, b"world").await;
        a.send_to(rb, b"again!").await;
        let mut first = vec![0x40, 0x01, 0x00, 0x05];
        first.extend_from_slice(b"world");
        assert_eq!(b.read_frame().await, first);
        let mut second = vec![0x40, 0x01, 0x00, 0x06];
        second.extend_from_slice(b"again!");
        assert_eq!(b.read_frame().await, second);

        // A's padded ChannelData and a request in the same write are both read.
        a.bind_channel(0x4002, rb).await;
        let mut both = vec![0x40, 0x02, 0x00, 0x01, b'x', 0, 0, 0];
        both.extend_from_slice(&a.signed(
            Builder::new(stun::REFRESH, Class::Request, [5; 12]).u32(stun::ATTR_LIFETIME, 60),
        ));
        a.write(&both).await;
        assert_eq!(b.read_frame().await, vec![0x40, 0x01, 0x00, 0x01, b'x']);
        assert_eq!(Message::parse(&a.read_frame().await).unwrap().typ, 0x0104);

        // Closing A's connection frees its allocation and its relay port.
        drop(a);
        let freed = async {
            loop {
                {
                    let st = shared.state.lock().unwrap();
                    if st.allocs.len() == 1
                        && !st.ports.contains_key(&ra.port())
                        && st.streams.len() == 1
                    {
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(2), freed)
            .await
            .expect("allocation freed on close");
    }

    #[tokio::test]
    async fn a_second_allocate_on_one_connection_is_a_mismatch() {
        let (addr, _, _) = tls_server().await;
        let mut a = TlsClient::connect(addr, 1).await;
        a.allocate().await;
        let again = a.signed(
            Builder::new(stun::ALLOCATE, Class::Request, [7; 12])
                .raw(stun::ATTR_REQUESTED_TRANSPORT, &[17, 0, 0, 0]),
        );
        let (r, _) = a.roundtrip(&again).await;
        assert_eq!(r.typ, 0x0113);
        assert_eq!(
            r.attr(stun::ATTR_ERROR_CODE).map(|v| (v[2], v[3])),
            Some((4, 37))
        );
    }

    #[test]
    fn pem_files_are_loaded_when_named() {
        let dir = std::env::temp_dir().join(format!("pes-turn-tls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let generated = rcgen::generate_simple_self_signed(vec!["192.0.2.1".to_string()]).unwrap();
        let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
        std::fs::write(&cert, generated.cert.pem()).unwrap();
        std::fs::write(&key, generated.key_pair.serialize_pem()).unwrap();
        assert!(
            crate::tls::server_config(Some((&cert, &key)), "192.0.2.1".parse().unwrap()).is_ok()
        );
        assert!(
            crate::tls::server_config(Some((&key, &key)), "192.0.2.1".parse().unwrap()).is_err(),
            "a key is not a certificate"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    pub(crate) fn dtls_engine(client: bool) -> dimpl::Dtls {
        let localhost = "127.0.0.1".parse().unwrap();
        let config = Arc::new(dimpl::Config::builder().build().unwrap());
        let id = crate::tls::identity(None, localhost).unwrap();
        let (cert, _) = crate::tls::dtls_certificate(&id, localhost).unwrap();
        let mut dtls = dimpl::Dtls::new_12(config, cert, Instant::now());
        dtls.set_active(client);
        dtls.handle_timeout(Instant::now()).unwrap();
        dtls
    }

    /// A TURN client over DTLS on a real UDP socket, driving the same DTLS
    /// library in the client role. It takes whatever certificate the server
    /// presents, as the PES 2021 client did over TLS.
    struct DtlsClient {
        socket: UdpSocket,
        server: SocketAddr,
        dtls: dimpl::Dtls,
        connected: bool,
        received: std::collections::VecDeque<Vec<u8>>,
        user: String,
        key: [u8; 16],
        realm: String,
        nonce: String,
        relayed: Option<SocketAddr>,
    }

    impl DtlsClient {
        async fn connect(server: SocketAddr, pid: i64) -> Self {
            let c = credentials(SECRET, pid, now_secs(), 600);
            let key = stun::long_term_key(&c.id, "pes", &c.pw);
            let mut client = Self {
                socket: UdpSocket::bind("127.0.0.1:0").await.unwrap(),
                server,
                dtls: dtls_engine(true),
                connected: false,
                received: Default::default(),
                user: c.id,
                key,
                realm: String::new(),
                nonce: String::new(),
                relayed: None,
            };
            client.pump(|c| c.connected).await;
            client
        }

        fn local(&self) -> SocketAddr {
            self.socket.local_addr().unwrap()
        }

        /// Run the engine until `done` holds, sending what it emits and
        /// feeding it what arrives.
        async fn pump(&mut self, done: impl Fn(&Self) -> bool) {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            let mut buf = vec![0u8; 4096];
            loop {
                let mut packets = Vec::new();
                let next = loop {
                    match self.dtls.poll_output(&mut buf) {
                        dimpl::Output::Packet(p) => packets.push(p.to_vec()),
                        dimpl::Output::Timeout(at) => break at,
                        dimpl::Output::Connected => self.connected = true,
                        dimpl::Output::ApplicationData(d) => self.received.push_back(d.to_vec()),
                        _ => {}
                    }
                };
                for p in packets {
                    self.socket.send_to(&p, self.server).await.unwrap();
                }
                if done(self) {
                    return;
                }
                let mut datagram = vec![0u8; 4096];
                tokio::select! {
                    got = self.socket.recv_from(&mut datagram) => {
                        let (n, _) = got.unwrap();
                        self.dtls.handle_packet(&datagram[..n]).unwrap();
                    }
                    _ = tokio::time::sleep_until(tokio::time::Instant::from_std(next)) => {
                        self.dtls.handle_timeout(Instant::now()).unwrap();
                    }
                    _ = tokio::time::sleep_until(deadline) => panic!("the DTLS exchange stalled"),
                }
            }
        }

        async fn write(&mut self, bytes: &[u8]) {
            self.dtls.send_application_data(bytes).unwrap();
            self.pump(|_| true).await;
        }

        /// Send `bytes` the way PES 2021 does: a NUL after the message, and
        /// two stray bytes after the record's tag, counted in its length.
        async fn write_like_pes2021(&mut self, bytes: &[u8]) {
            let mut plain = bytes.to_vec();
            plain.push(0);
            self.dtls.send_application_data(&plain).unwrap();
            let mut buf = vec![0u8; 4096];
            loop {
                match self.dtls.poll_output(&mut buf) {
                    dimpl::Output::Packet(p) => {
                        let mut record = p.to_vec();
                        if record[0] == 23 {
                            let len = u16::from_be_bytes([record[11], record[12]]) + 2;
                            record[11..13].copy_from_slice(&len.to_be_bytes());
                            record.extend_from_slice(&[0xac, 0xcc]);
                        }
                        self.socket.send_to(&record, self.server).await.unwrap();
                    }
                    dimpl::Output::Timeout(_) => break,
                    _ => {}
                }
            }
        }

        async fn read_message(&mut self) -> Vec<u8> {
            self.pump(|c| !c.received.is_empty()).await;
            self.received.pop_front().unwrap()
        }

        async fn roundtrip(&mut self, bytes: &[u8]) -> (Message, Vec<u8>) {
            self.write(bytes).await;
            let raw = self.read_message().await;
            (Message::parse(&raw).expect("a STUN reply"), raw)
        }

        fn signed(&self, b: Builder) -> Vec<u8> {
            let mut m = b
                .text(stun::ATTR_USERNAME, &self.user)
                .text(stun::ATTR_REALM, &self.realm)
                .text(stun::ATTR_NONCE, &self.nonce)
                .finish_with_integrity(&self.key);
            stun::append_fingerprint(&mut m);
            m
        }

        /// The client's own first Allocate, then the signed retry.
        async fn allocate(&mut self, udp_port: u16) {
            let (first, _) = self.roundtrip(&stun::tests::PES2021_ALLOCATE).await;
            assert_eq!(
                first.typ, 0x0113,
                "the unauthenticated request is challenged"
            );
            self.nonce = first.text(stun::ATTR_NONCE).expect("nonce");
            self.realm = first.text(stun::ATTR_REALM).expect("realm");
            let req = self.signed(
                Builder::new(stun::ALLOCATE, Class::Request, [2; 12])
                    .u32(stun::ATTR_LIFETIME, 60)
                    .raw(stun::ATTR_REQUESTED_TRANSPORT, &[17, 0, 0, 0]),
            );
            let (ok, raw) = self.roundtrip(&req).await;
            assert_eq!(ok.typ, 0x0103);
            assert!(stun::integrity_ok(
                &raw,
                ok.integrity_at.expect("signed"),
                &self.key
            ));
            assert!(ok.attr(stun::ATTR_FINGERPRINT).is_some());
            // Over DTLS the server names the UDP port the session is on.
            assert_eq!(
                ok.text(stun::ATTR_SOFTWARE),
                Some(format!("127.0.0.1:{udp_port},pes-turn,0"))
            );
            assert_eq!(
                ok.attr(stun::ATTR_LIFETIME),
                Some(&600u32.to_be_bytes()[..])
            );
            assert_eq!(
                ok.xor_address(stun::ATTR_XOR_MAPPED_ADDRESS),
                Some(self.local())
            );
            self.relayed = ok.xor_address(stun::ATTR_XOR_RELAYED_ADDRESS);
        }

        async fn permit(&mut self, peer: SocketAddr) {
            let req = self.signed(
                Builder::new(stun::CREATE_PERMISSION, Class::Request, [3; 12])
                    .xor_address(stun::ATTR_XOR_PEER_ADDRESS, peer),
            );
            assert_eq!(self.roundtrip(&req).await.0.typ, 0x0108);
        }

        async fn send_to(&mut self, peer: SocketAddr, data: &[u8]) {
            let send = Builder::new(stun::SEND, Class::Indication, [9; 12])
                .xor_address(stun::ATTR_XOR_PEER_ADDRESS, peer)
                .raw(stun::ATTR_DATA, data)
                .finish();
            self.write(&send).await;
        }
    }

    #[tokio::test]
    async fn a_dtls_client_and_a_tls_client_reach_each_other() {
        let (tls_addr, udp_addr, shared) = tls_server().await;
        let mut d = DtlsClient::connect(udp_addr, 1).await;
        let mut t = TlsClient::connect(tls_addr, 2).await;
        d.allocate(udp_addr.port()).await;
        t.allocate().await;
        let (rd, rt) = (d.relayed.unwrap(), t.relayed.unwrap());
        assert_ne!(rd, rt);
        d.permit(rt).await;
        t.permit(rd).await;

        // DTLS to TLS: a Send indication arrives as a Data indication.
        d.send_to(rt, b"hello").await;
        let data = Message::parse(&t.read_frame().await).expect("Data indication");
        assert_eq!(data.typ, 0x0017);
        assert_eq!(data.attr(stun::ATTR_DATA), Some(&b"hello"[..]));
        assert_eq!(data.xor_address(stun::ATTR_XOR_PEER_ADDRESS), Some(rd));

        // TLS to DTLS, the same way.
        t.send_to(rd, b"world").await;
        let data = Message::parse(&d.read_message().await).expect("Data indication");
        assert_eq!(data.typ, 0x0017);
        assert_eq!(data.attr(stun::ATTR_DATA), Some(&b"world"[..]));
        assert_eq!(data.xor_address(stun::ATTR_XOR_PEER_ADDRESS), Some(rt));

        // With a channel the DTLS client gets ChannelData unpadded, since a
        // record carries its own length; its own ChannelData is relayed.
        let bind = d.signed(
            Builder::new(stun::CHANNEL_BIND, Class::Request, [4; 12])
                .raw(stun::ATTR_CHANNEL_NUMBER, &[0x40, 0x01, 0, 0])
                .xor_address(stun::ATTR_XOR_PEER_ADDRESS, rt),
        );
        assert_eq!(d.roundtrip(&bind).await.0.typ, 0x0109);
        t.send_to(rd, b"again").await;
        assert_eq!(
            d.read_message().await,
            [&[0x40, 0x01, 0x00, 0x05][..], b"again"].concat()
        );
        d.write(&[&[0x40, 0x01, 0x00, 0x03][..], b"bye"].concat())
            .await;
        let data = Message::parse(&t.read_frame().await).expect("Data indication");
        assert_eq!(data.attr(stun::ATTR_DATA), Some(&b"bye"[..]));

        // The client closing its session frees its allocation.
        d.dtls.close().unwrap();
        d.pump(|_| true).await;
        let freed = async {
            loop {
                {
                    let st = shared.state.lock().unwrap();
                    if st.allocs.len() == 1
                        && !st.ports.contains_key(&rd.port())
                        && st.dtls.is_empty()
                        && st.streams.len() == 1
                    {
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(2), freed)
            .await
            .expect("allocation freed on close");
    }

    /// The first bytes of the PES 2021 client's DTLS datagram (OBSERVED):
    /// record version DTLS 1.0, a ClientHello for DTLS 1.2, no cookie yet.
    #[test]
    fn the_clients_hello_is_recognised() {
        let observed = [
            0x16, 0xfe, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xb0, 0x01,
            0x00, 0x00, 0xa4, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xa4, 0xfe, 0xfd,
        ];
        assert!((20..=63).contains(&observed[0]), "routed to DTLS");
        assert!(is_client_hello(&observed));
        assert!(Message::parse(&observed).is_none());
    }

    async fn plain_binding(socket: &UdpSocket, server: SocketAddr, tid: u8) {
        let b = Builder::new(stun::BINDING, Class::Request, [tid; 12]).finish();
        socket.send_to(&b, server).await.unwrap();
        let mut buf = vec![0u8; 2048];
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), socket.recv_from(&mut buf))
            .await
            .unwrap()
            .unwrap();
        let r = Message::parse(&buf[..n]).expect("a plain STUN reply");
        assert_eq!((r.typ, r.tid), (0x0101, [tid; 12]));
        assert_eq!(
            r.xor_address(stun::ATTR_XOR_MAPPED_ADDRESS),
            Some(socket.local_addr().unwrap())
        );
    }

    /// Plain STUN and DTLS from different peers share the UDP socket, before,
    /// during and after a handshake.
    #[tokio::test]
    async fn plain_udp_and_dtls_share_the_socket() {
        let (_, udp_addr, _) = tls_server().await;
        let plain = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        plain_binding(&plain, udp_addr, 1).await;

        // A ClientHello from another peer gets the cookie exchange's
        // HelloVerifyRequest, and the plain client is still answered.
        let raw = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let mut hello = dtls_engine(true);
        let mut buf = vec![0u8; 4096];
        let dimpl::Output::Packet(p) = hello.poll_output(&mut buf) else {
            panic!("a ClientHello")
        };
        assert!(is_client_hello(p));
        raw.send_to(p, udp_addr).await.unwrap();
        plain_binding(&plain, udp_addr, 2).await;
        let mut back = vec![0u8; 4096];
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), raw.recv_from(&mut back))
            .await
            .unwrap()
            .unwrap();
        assert!(
            n > 13 && back[0] == 22 && back[13] == 3,
            "a HelloVerifyRequest"
        );

        // A whole session and its allocation alongside.
        let mut d = DtlsClient::connect(udp_addr, 3).await;
        plain_binding(&plain, udp_addr, 3).await;
        d.allocate(udp_addr.port()).await;
        plain_binding(&plain, udp_addr, 4).await;
    }
    /// OBSERVED: PES 2021's application records carry two stray bytes after
    /// the tag and a NUL after the message; the server still reads them.
    #[tokio::test]
    async fn a_pes2021_style_application_record_is_read() {
        let (_tls_addr, udp_addr, _shared) = tls_server().await;
        let mut d = DtlsClient::connect(udp_addr, 7).await;
        d.write_like_pes2021(&stun::tests::PES2021_ALLOCATE).await;
        // The reply is a standard record with a NUL after the message.
        let mut datagram = vec![0u8; 4096];
        let (n, _) =
            tokio::time::timeout(Duration::from_secs(2), d.socket.recv_from(&mut datagram))
                .await
                .unwrap()
                .unwrap();
        d.dtls.handle_packet(&datagram[..n]).unwrap();
        let mut buf = vec![0u8; 4096];
        let raw = loop {
            match d.dtls.poll_output(&mut buf) {
                dimpl::Output::ApplicationData(a) => break a.to_vec(),
                dimpl::Output::Timeout(_) => panic!("no application data"),
                _ => {}
            }
        };
        assert_eq!(raw.last(), Some(&0), "a NUL after the message");
        assert_eq!(
            Message::parse(&raw).expect("a STUN reply").typ,
            0x0113,
            "challenged, so it was read"
        );
    }

    /// OBSERVED: PES 2021 sends records of its DTLS session from another of
    /// its ports once allocated; the session follows it there.
    #[tokio::test]
    async fn a_dtls_session_follows_its_client_to_another_port() {
        let (_tls_addr, udp_addr, _shared) = tls_server().await;
        let mut d = DtlsClient::connect(udp_addr, 8).await;
        let other = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let binding = Builder::new(stun::BINDING, Class::Request, [4; 12]).finish();
        d.dtls.send_application_data(&binding).unwrap();
        let mut buf = vec![0u8; 4096];
        loop {
            match d.dtls.poll_output(&mut buf) {
                dimpl::Output::Packet(p) => {
                    other.send_to(p, udp_addr).await.unwrap();
                }
                dimpl::Output::Timeout(_) => break,
                _ => {}
            }
        }
        let mut datagram = vec![0u8; 4096];
        let (n, _) = tokio::time::timeout(Duration::from_secs(2), other.recv_from(&mut datagram))
            .await
            .unwrap()
            .unwrap();
        d.dtls.handle_packet(&datagram[..n]).unwrap();
        let raw = loop {
            match d.dtls.poll_output(&mut buf) {
                dimpl::Output::ApplicationData(a) => break a.to_vec(),
                dimpl::Output::Timeout(_) => panic!("no application data"),
                _ => {}
            }
        };
        assert_eq!(
            Message::parse(&raw).expect("a STUN reply").typ,
            0x0101,
            "answered on the new port"
        );
    }

    #[tokio::test]
    async fn a_forged_application_record_does_not_end_a_session() {
        let (_tls_addr, udp_addr, shared) = tls_server().await;
        let mut d = DtlsClient::connect(udp_addr, 9).await;
        // An application record (type 23, DTLS 1.2, epoch 1) whose body
        // authenticates as nothing, from the session's own address and from
        // a port the session has never used.
        let mut forged = vec![23, 0xfe, 0xfd, 0, 1, 0, 0, 0, 0, 0, 0x7f, 0, 24];
        forged.extend_from_slice(&[0x5a; 24]);
        d.socket.send_to(&forged, udp_addr).await.unwrap();
        let other = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        other.send_to(&forged, udp_addr).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let binding = Builder::new(stun::BINDING, Class::Request, [6; 12]).finish();
        let (reply, _) = d.roundtrip(&binding).await;
        assert_eq!(reply.typ, 0x0101, "the session still answers");
        assert!(!shared.state.lock().unwrap().dtls.is_empty());
    }
}
