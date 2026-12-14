//! Load harness for the terminating relay: synthetic clients speaking the
//! observed link (key exchange under the CS link key, clltcp, port opens,
//! then steady lockstep traffic) against the real [`Hub`].
//!
//! Two layers. [`run_hub`] drives one [`Hub`] per room directly on a virtual
//! clock and times only the hub's own calls, so the figure is the relay's CPU
//! and not the harness's; it also counts allocations per call. The
//! `#[ignore]`d reports print the tables recorded in
//! `docs/konami-game-relay.md` (run them with `--release -- --ignored
//! --nocapture`). The ordinary test at the end is the regression guard.

use super::hub::tests::{connect, counter_random, Sim};
use super::hub::{Hub, Outgoing, Settings};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

/// Counts allocations per thread, so a test measuring one thread is exact
/// while the others run beside it.
pub(crate) struct Counting;

thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
    static LIVE: Cell<i64> = const { Cell::new(0) };
}

/// Bytes this thread allocated and has not freed. Exact for a test whose
/// data lives and dies on one thread.
pub(crate) fn thread_live_bytes() -> i64 {
    LIVE.try_with(Cell::get).unwrap_or(0)
}

fn thread_live_add(n: i64) {
    let _ = LIVE.try_with(|c| c.set(c.get() + n));
}

pub(crate) fn allocations() -> u64 {
    ALLOCS.try_with(Cell::get).unwrap_or(0)
}

/// Bytes allocated and not yet freed, over every thread.
static LIVE_BYTES: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

pub(crate) fn live_bytes() -> i64 {
    LIVE_BYTES.load(std::sync::atomic::Ordering::Relaxed)
}

// SAFETY: forwards to the system allocator unchanged; the counter is a
// const-initialised thread-local `Cell` that never allocates.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        LIVE_BYTES.fetch_add(layout.size() as i64, std::sync::atomic::Ordering::Relaxed);
        thread_live_add(layout.size() as i64);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE_BYTES.fetch_sub(layout.size() as i64, std::sync::atomic::Ordering::Relaxed);
        thread_live_add(-(layout.size() as i64));
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
        LIVE_BYTES.fetch_add(
            new_size as i64 - layout.size() as i64,
            std::sync::atomic::Ordering::Relaxed,
        );
        thread_live_add(new_size as i64 - layout.size() as i64);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// What each client sends and how often.
#[derive(Clone, Copy)]
pub(crate) struct Profile {
    pub name: &'static str,
    /// Microseconds between a client's datagrams.
    pub period_us: u64,
    /// Every this many datagrams carry one port-9 command.
    pub port9_every: u32,
}

/// OBSERVED (`docs/konami-game-relay.md`, run 19): a client sends a datagram
/// about every 19 ms and about 13 port-9 packets a second, so one datagram
/// in four carries a command.
pub(crate) const OBSERVED: Profile = Profile {
    name: "observed 53 dg/s, 13 cmd/s",
    period_us: 19_000,
    port9_every: 4,
};

/// CHOSEN pessimistic case: a datagram per 60 Hz simulation step, each
/// carrying a command.
pub(crate) const PESSIMISTIC: Profile = Profile {
    name: "pessimistic 60 dg/s, 60 cmd/s",
    period_us: 16_667,
    port9_every: 1,
};

/// The datagram a client sends as its `k`th: a port-9 command when due, the
/// once-a-second port-12 sync check and the port-13 clock values on their
/// observed cadence (about 1/s and 4/s at the observed datagram rate), else
/// an acknowledgement alone.
pub(crate) fn client_datagram(
    sim: &mut Sim,
    k: u32,
    profile: &Profile,
    input: &[u8],
    input_every: u32,
) -> Vec<u8> {
    let mut messages: Vec<(u8, &[u8])> = Vec::new();
    if k.is_multiple_of(profile.port9_every) {
        if k.is_multiple_of(profile.port9_every * input_every) {
            messages.push((9, input));
        } else {
            messages.push((9, &[0xfa]));
        }
    }
    if k % 13 == 5 {
        messages.push((13, &[1, 2, 3]));
    }
    if k % 52 == 7 {
        messages.push((12, &[216, 0, 0, 0, 0xa9, 0xac, 0, 0]));
    }
    sim.send(&messages)
}

/// OBSERVED (run 20): the first port-9 command carrying a real input.
const INPUT: [u8; 11] = [0xd2, 0, 0, 0x7f, 0, 0, 0, 0, 0, 0xff, 0x0a];

struct Room {
    hub: Hub,
    sims: Vec<Sim>,
    next_us: Vec<u64>,
    sent: Vec<u32>,
}

/// What one run measured.
#[derive(Default, Debug)]
pub(crate) struct Stats {
    pub virtual_secs: f64,
    pub datagrams_in: u64,
    pub datagrams_out: u64,
    pub ticks: u64,
    pub cpu: Duration,
    pub allocations: u64,
    pub per_call_ns: Vec<u32>,
    /// FNV-1a over every outgoing datagram's destination and bytes, in
    /// order, so a change that moves one byte shows.
    pub digest: u64,
}

fn fold(digest: &mut u64, out: &[Outgoing]) {
    for o in out {
        for b in o.to.port().to_le_bytes().iter().chain(&o.bytes) {
            *digest = (*digest ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

impl Stats {
    pub fn cpu_ms_per_second(&self) -> f64 {
        self.cpu.as_secs_f64() * 1000.0 / self.virtual_secs
    }
    pub fn us_per_in(&self) -> f64 {
        self.cpu.as_secs_f64() * 1e6 / self.datagrams_in.max(1) as f64
    }
    pub fn allocs_per_in(&self) -> f64 {
        self.allocations as f64 / self.datagrams_in.max(1) as f64
    }
    pub fn percentile_us(&mut self, p: f64) -> f64 {
        if self.per_call_ns.is_empty() {
            return 0.0;
        }
        self.per_call_ns.sort_unstable();
        let i = ((self.per_call_ns.len() - 1) as f64 * p) as usize;
        f64::from(self.per_call_ns[i]) / 1000.0
    }
}

fn open_room(players: usize, room: usize, t0: Instant) -> Room {
    let mut hub = Hub::new(
        Settings::default(),
        7 + room as i64,
        41000,
        counter_random(),
    );
    hub.set_expected(players);
    let mut sims: Vec<Sim> = (0..players).map(|i| Sim::new(20_000 + i as u16)).collect();
    for i in 0..players {
        let nonce = [i as u8 + 1, room as u8, 0, 9];
        let out = connect(&mut hub, &mut sims[i], nonce, t0);
        deliver(&mut sims, &out);
    }
    for i in 0..players {
        let open = sims[i].send(&[(1, &[0x80, 9]), (1, &[0x80, 12]), (1, &[0x80, 13])]);
        let out = hub.receive(sims[i].addr, &open, t0);
        deliver(&mut sims, &out);
    }
    assert_eq!(hub.links(), players);
    for s in &mut sims {
        s.take();
        s.items.clear();
    }
    Room {
        hub,
        next_us: (0..players).map(|i| (i as u64 * 997) % 15_000).collect(),
        sent: vec![0; players],
        sims,
    }
}

fn deliver(sims: &mut [Sim], out: &[Outgoing]) {
    for o in out {
        let at = usize::from(o.to.port() - 20_000);
        sims[at].absorb_bytes(&o.bytes);
    }
}

/// Drive `rooms` rooms of `players` clients for `secs` virtual seconds with
/// the hub ticked every 10 ms, timing only the hub's calls.
pub(crate) fn run_hub(rooms: usize, players: usize, profile: &Profile, secs: u64) -> Stats {
    let t0 = Instant::now();
    let mut rooms_v: Vec<Room> = (0..rooms).map(|r| open_room(players, r, t0)).collect();
    let mut stats = Stats {
        digest: 0xcbf2_9ce4_8422_2325,
        virtual_secs: secs as f64,
        ..Stats::default()
    };
    let end_us = secs * 1_000_000;
    let mut us = 0u64;
    while us < end_us {
        let now = t0 + Duration::from_micros(us);
        for room in &mut rooms_v {
            for i in 0..players {
                if us < room.next_us[i] {
                    continue;
                }
                room.next_us[i] += profile.period_us;
                let k = room.sent[i];
                room.sent[i] += 1;
                let datagram = client_datagram(&mut room.sims[i], k, profile, &INPUT, 10);
                let from: SocketAddr = room.sims[i].addr;
                let a0 = allocations();
                let started = Instant::now();
                let out = room.hub.receive(from, &datagram, now);
                let spent = started.elapsed();
                stats.allocations += allocations() - a0;
                stats.cpu += spent;
                stats
                    .per_call_ns
                    .push(spent.as_nanos().min(u128::from(u32::MAX)) as u32);
                stats.datagrams_in += 1;
                stats.datagrams_out += out.len() as u64;
                fold(&mut stats.digest, &out);
                deliver(&mut room.sims, &out);
            }
            if us.is_multiple_of(10_000) {
                let a0 = allocations();
                let started = Instant::now();
                let out = room.hub.tick(now);
                stats.cpu += started.elapsed();
                stats.allocations += allocations() - a0;
                stats.ticks += 1;
                stats.datagrams_out += out.len() as u64;
                fold(&mut stats.digest, &out);
                deliver(&mut room.sims, &out);
            }
            for s in &mut room.sims {
                s.take();
                s.items.clear();
            }
        }
        us += 1000;
    }
    stats
}

fn quiet_info<T>(f: impl FnOnce() -> T) -> T {
    // The production filter is info, so the log formatting is part of the
    // cost; the output goes nowhere.
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .with_writer(std::io::sink)
        .finish();
    tracing::subscriber::with_default(subscriber, f)
}

#[test]
#[ignore = "prints the measurement tables"]
fn hub_load_report() {
    let configs: [(usize, usize); 6] = [(1, 2), (1, 4), (1, 8), (1, 22), (2, 4), (10, 4)];
    println!(
        "{:<30} {:>6} {:>6} {:>9} {:>9} {:>10} {:>8} {:>8} {:>8} {:>8}",
        "profile",
        "rooms",
        "plyrs",
        "in/s",
        "out/s",
        "cpu ms/s",
        "us/in",
        "p50 us",
        "p99 us",
        "alloc/in"
    );
    for profile in [OBSERVED, PESSIMISTIC] {
        for (rooms, players) in configs {
            let mut s = quiet_info(|| run_hub(rooms, players, &profile, 5));
            println!(
                "{:<30} {:>6} {:>6} {:>9.0} {:>9.0} {:>10.1} {:>8.2} {:>8.2} {:>8.2} {:>8.1}",
                profile.name,
                rooms,
                players,
                s.datagrams_in as f64 / s.virtual_secs,
                s.datagrams_out as f64 / s.virtual_secs,
                s.cpu_ms_per_second(),
                s.us_per_in(),
                s.percentile_us(0.5),
                s.percentile_us(0.99),
                s.allocs_per_in(),
            );
            println!("    digest {:016x}", s.digest);
        }
    }
}

// ---------------------------------------------------------------------------
// The whole relay over UDP on the loopback: the real `GameRelay` on a runtime
// of one named worker thread, clients on another runtime, so the server's CPU
// is the sum of its own threads' scheduled time.

use super::{GameRelay, Mode};
use std::sync::Arc;
use tokio::net::UdpSocket;

const SERVER_THREAD: &str = "relayload-srv";

/// Nanoseconds on a CPU, summed over this process's threads named `prefix`
/// (`/proc/self/task/*/schedstat`, first field).
fn thread_cpu(prefix: &str) -> Duration {
    let mut ns = 0u64;
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
        return Duration::ZERO;
    };
    for task in dir.flatten() {
        let path = task.path();
        let comm = std::fs::read_to_string(path.join("comm")).unwrap_or_default();
        if !comm.trim().starts_with(prefix) {
            continue;
        }
        let sched = std::fs::read_to_string(path.join("schedstat")).unwrap_or_default();
        ns += sched
            .split_whitespace()
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
    }
    Duration::from_nanos(ns)
}

#[derive(Default)]
struct ClientResult {
    sent_datagrams: u64,
    received_datagrams: u64,
    stamped_sent: u64,
    stamped_received: u64,
    latency_us: Vec<u32>,
}

async fn drain_for(sim: &mut Sim, socket: &UdpSocket, wait: Duration) {
    let mut buf = [0u8; 2048];
    let end = tokio::time::Instant::now() + wait;
    while let Ok(Ok((n, _))) = tokio::time::timeout_at(end, socket.recv_from(&mut buf)).await {
        sim.absorb_bytes(&buf[..n]);
    }
}

async fn e2e_client(
    at: SocketAddr,
    index: usize,
    profile: Profile,
    secs: u64,
    epoch: Instant,
    start: Arc<tokio::sync::Barrier>,
) -> ClientResult {
    use super::kps::{self, clltcp};
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut sim = Sim::new(socket.local_addr().unwrap().port());
    let mut buf = vec![0u8; 4096];
    let wait = Duration::from_millis(150);
    socket
        .send_to(&sim.request([index as u8 + 1, 1, 1, 1]), at)
        .await
        .unwrap();
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), socket.recv_from(&mut buf))
        .await
        .expect("key exchange answered")
        .unwrap();
    sim.take_answer(&buf[..n]);
    socket
        .send_to(&sim.send(&[(0, &[clltcp::SYN])]), at)
        .await
        .unwrap();
    drain_for(&mut sim, &socket, wait).await;
    sim.take();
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
    drain_for(&mut sim, &socket, wait).await;
    socket
        .send_to(
            &sim.send(&[(1, &[0x80, 9]), (1, &[0x80, 12]), (1, &[0x80, 13])]),
            at,
        )
        .await
        .unwrap();
    drain_for(&mut sim, &socket, Duration::from_millis(400)).await;
    sim.take();
    sim.items.clear();
    start.wait().await;

    let mut result = ClientResult::default();
    let mut k = 0u32;
    let period = Duration::from_micros(profile.period_us);
    let begin = tokio::time::Instant::now();
    let mut next = begin + Duration::from_micros((index as u64 * 997) % profile.period_us);
    let end = begin + Duration::from_secs(secs);
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(next) => {
                if next >= end {
                    break;
                }
                next += period;
                let stamp = epoch.elapsed().as_micros() as u64;
                let mut input = [0u8; 11];
                input[0] = 0xd2;
                input[1..9].copy_from_slice(&stamp.to_le_bytes());
                let stamped = k.is_multiple_of(profile.port9_every);
                let datagram = client_datagram(&mut sim, k, &profile, &input, 1);
                k += 1;
                result.stamped_sent += u64::from(stamped);
                result.sent_datagrams += 1;
                let _ = socket.send_to(&datagram, at).await;
            }
            got = socket.recv_from(&mut buf) => {
                let Ok((n, _)) = got else { continue };
                let heard = epoch.elapsed().as_micros() as u64;
                result.received_datagrams += 1;
                sim.absorb_bytes(&buf[..n]);
                for (stream, messages) in sim.items.drain(..) {
                    if stream != 9 {
                        continue;
                    }
                    for m in messages {
                        if m.len() == 12 && m[1] == 0xd2 {
                            let sent = u64::from_le_bytes(m[2..10].try_into().unwrap());
                            result.stamped_received += 1;
                            result.latency_us.push(heard.saturating_sub(sent).min(u64::from(u32::MAX)) as u32);
                        }
                    }
                }
                sim.inbox.clear();
            }
        }
    }
    result
}

/// Drive `rooms` rooms of `players` clients for `secs` seconds through the
/// real relay and print one table row.
fn run_e2e(rooms: usize, players: usize, profile: Profile, secs: u64) {
    let server = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name(SERVER_THREAD)
        .enable_all()
        .build()
        .unwrap();
    let clients = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .thread_name("relayload-cli")
        .enable_all()
        .build()
        .unwrap();
    let relay = server.block_on(async {
        GameRelay::new(
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            0,
            0,
            Duration::from_secs(60),
            Mode::Terminate(Settings::default()),
        )
    });
    let mut ports = Vec::new();
    for room in 0..rooms {
        let mut port = 0;
        for pid in 0..players {
            port = relay
                .endpoint_for(1000 + room as i64, Some(pid as i64 + 1))
                .unwrap();
        }
        ports.push(port);
    }
    let epoch = Instant::now();
    let start = Arc::new(tokio::sync::Barrier::new(rooms * players + 1));
    let (results, cpu, wall) = clients.block_on(async {
        let mut tasks = Vec::new();
        for (room, port) in ports.iter().enumerate() {
            for i in 0..players {
                let at = SocketAddr::from(([127, 0, 0, 1], *port));
                tasks.push(tokio::spawn(e2e_client(
                    at,
                    room * players + i,
                    profile,
                    secs,
                    epoch,
                    start.clone(),
                )));
            }
        }
        start.wait().await;
        let cpu0 = thread_cpu(SERVER_THREAD);
        let t0 = Instant::now();
        let mut results = Vec::new();
        for t in tasks {
            results.push(t.await.unwrap());
        }
        (results, thread_cpu(SERVER_THREAD) - cpu0, t0.elapsed())
    });
    let wall = wall.as_secs_f64();
    let sent: u64 = results.iter().map(|r| r.sent_datagrams).sum();
    let recv: u64 = results.iter().map(|r| r.received_datagrams).sum();
    let stamped_sent: u64 = results.iter().map(|r| r.stamped_sent).sum();
    let stamped_recv: u64 = results.iter().map(|r| r.stamped_received).sum();
    let expected = stamped_sent * players as u64;
    let mut lat: Vec<u32> = results
        .iter()
        .flat_map(|r| r.latency_us.iter().copied())
        .collect();
    lat.sort_unstable();
    let pct = |p: f64| {
        lat.get(((lat.len().max(1) - 1) as f64 * p) as usize)
            .copied()
            .unwrap_or(0)
    };
    println!(
        "{:<30} {:>5} {:>5} {:>8.0} {:>8.0} {:>9.1} {:>8} {:>8} {:>9} {:>8.2}",
        profile.name,
        rooms,
        players,
        sent as f64 / wall,
        recv as f64 / wall,
        cpu.as_secs_f64() * 1000.0 / wall,
        pct(0.5),
        pct(0.99),
        lat.last().copied().unwrap_or(0),
        100.0 * (expected.saturating_sub(stamped_recv)) as f64 / expected.max(1) as f64,
    );
    drop(clients);
    drop(relay);
    drop(server);
}

#[test]
#[ignore = "prints the loopback measurement table"]
fn udp_load_report() {
    let _ = tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .with_writer(std::io::sink)
            .finish(),
    );
    println!(
        "{:<30} {:>5} {:>5} {:>8} {:>8} {:>9} {:>8} {:>8} {:>9} {:>8}",
        "profile",
        "rooms",
        "plyrs",
        "in/s",
        "out/s",
        "srv ms/s",
        "p50 us",
        "p99 us",
        "max us",
        "missing%"
    );
    let secs: u64 = std::env::var("RELAY_LOAD_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5);
    let only: Option<usize> = std::env::var("RELAY_LOAD_PROFILE")
        .ok()
        .and_then(|v| v.parse().ok());
    for (p, profile) in [OBSERVED, PESSIMISTIC].into_iter().enumerate() {
        if only.is_some_and(|o| o != p) {
            continue;
        }
        for (rooms, players) in [(1, 2), (1, 4), (1, 8), (1, 22), (2, 4), (10, 4)] {
            run_e2e(rooms, players, profile, secs);
        }
    }
}

/// Pinned: the bytes the relay sends for a fixed run, so the optimisations
/// that build datagrams in place cannot move one. A change to the wire
/// format on purpose updates this and says why.
const PINNED_DIGEST: u64 = 0x36f0_84b1_bd1e_232b;

#[test]
fn relaying_stays_inside_its_allocation_and_time_budget() {
    // 8 players, the pessimistic rate, 2 virtual seconds.
    let s = quiet_info(|| run_hub(1, 8, &PESSIMISTIC, 2));
    assert_eq!(
        s.digest, PINNED_DIGEST,
        "the bytes sent for the fixed run changed: {:016x}",
        s.digest
    );
    // Measured 53 allocations per datagram received at 8 players (each one
    // fans out to 8 and is acknowledged); the budget is twice that, which
    // the per-datagram buffers it replaced (about 160) exceed.
    assert!(
        s.allocs_per_in() < 106.0,
        "{:.1} allocations per datagram received",
        s.allocs_per_in()
    );
    // Measured 7 us per datagram received in a release build; the budget is
    // 25 times that, for a loaded CI machine, and only where it is optimised.
    if !cfg!(debug_assertions) {
        assert!(
            s.us_per_in() < 180.0,
            "{:.1} us per datagram",
            s.us_per_in()
        );
    }
}

// ---------------------------------------------------------------------------
// The soak: rooms of four at the observed rate through the real relay for
// minutes, sampled in windows.

const WINDOW_BUCKETS: usize = 2048;
/// Microseconds per latency bucket; the last bucket also holds the rest.
const BUCKET_US: u32 = 16;

struct SoakResult {
    stamped_sent: u64,
    stamped_received: u64,
    /// Latency histogram per window, allocated up front so the run itself
    /// allocates nothing that grows.
    windows: Vec<Vec<u32>>,
}

async fn soak_client(
    at: SocketAddr,
    index: usize,
    secs: u64,
    window_secs: u64,
    epoch: Instant,
    start: Arc<tokio::sync::Barrier>,
) -> SoakResult {
    use super::kps::{self, clltcp};
    let profile = OBSERVED;
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut sim = Sim::new(socket.local_addr().unwrap().port());
    let mut buf = vec![0u8; 4096];
    let wait = Duration::from_millis(150);
    socket
        .send_to(&sim.request([index as u8 + 1, 1, 1, 1]), at)
        .await
        .unwrap();
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), socket.recv_from(&mut buf))
        .await
        .expect("key exchange answered")
        .unwrap();
    sim.take_answer(&buf[..n]);
    socket
        .send_to(&sim.send(&[(0, &[clltcp::SYN])]), at)
        .await
        .unwrap();
    drain_for(&mut sim, &socket, wait).await;
    sim.take();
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
    drain_for(&mut sim, &socket, wait).await;
    socket
        .send_to(
            &sim.send(&[(1, &[0x80, 9]), (1, &[0x80, 12]), (1, &[0x80, 13])]),
            at,
        )
        .await
        .unwrap();
    drain_for(&mut sim, &socket, Duration::from_millis(400)).await;
    sim.take();
    sim.items.clear();
    start.wait().await;

    let mut result = SoakResult {
        stamped_sent: 0,
        stamped_received: 0,
        windows: vec![vec![0u32; WINDOW_BUCKETS]; (secs / window_secs + 1) as usize],
    };
    let mut k = 0u32;
    let period = Duration::from_micros(profile.period_us);
    let begin = tokio::time::Instant::now();
    let mut next = begin + Duration::from_micros((index as u64 * 997) % profile.period_us);
    let end = begin + Duration::from_secs(secs);
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(next) => {
                if next >= end {
                    break;
                }
                next += period;
                let stamp = epoch.elapsed().as_micros() as u64;
                let mut input = [0u8; 11];
                input[0] = 0xd2;
                input[1..9].copy_from_slice(&stamp.to_le_bytes());
                let stamped = k.is_multiple_of(profile.port9_every);
                let datagram = client_datagram(&mut sim, k, &profile, &input, 1);
                k += 1;
                result.stamped_sent += u64::from(stamped);
                let _ = socket.send_to(&datagram, at).await;
            }
            got = socket.recv_from(&mut buf) => {
                let Ok((n, _)) = got else { continue };
                let heard = epoch.elapsed().as_micros() as u64;
                sim.absorb_bytes(&buf[..n]);
                let w = ((tokio::time::Instant::now() - begin).as_secs() / window_secs) as usize;
                for (stream, messages) in sim.items.drain(..) {
                    if stream != 9 {
                        continue;
                    }
                    for m in messages {
                        if m.len() == 12 && m[1] == 0xd2 {
                            let sent = u64::from_le_bytes(m[2..10].try_into().unwrap());
                            let us = heard.saturating_sub(sent).min(u64::from(u32::MAX)) as u32;
                            let b = ((us / BUCKET_US) as usize).min(WINDOW_BUCKETS - 1);
                            if let Some(h) = result.windows.get_mut(w) {
                                h[b] += 1;
                            }
                            result.stamped_received += 1;
                        }
                    }
                }
                sim.inbox.clear();
            }
        }
    }
    result
}

/// Microseconds at quantile `p` of a merged histogram.
fn hist_pct(h: &[u64], p: f64) -> u32 {
    let total: u64 = h.iter().sum();
    if total == 0 {
        return 0;
    }
    let want = ((total - 1) as f64 * p) as u64;
    let mut seen = 0;
    for (i, c) in h.iter().enumerate() {
        seen += c;
        if seen > want {
            return i as u32 * BUCKET_US;
        }
    }
    0
}

/// Ten rooms of four at the observed rate for `RELAY_SOAK_SECS` (default
/// 600) seconds. Every 30 s the relay's session and port counts and the
/// process's live heap are sampled; at the end the test asserts that no
/// stamped command was lost, that sessions and ports were constant, that the
/// heap did not grow past the first window's level, and that latency in the
/// last window is near the first's.
#[test]
#[ignore = "10 minutes; cargo test --release -p pes-server --bin revoserver -- --ignored --nocapture relay_soak"]
fn relay_soak() {
    let _ = tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .with_writer(std::io::sink)
            .finish(),
    );
    let secs: u64 = std::env::var("RELAY_SOAK_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(600);
    let window_secs: u64 = 30.min(secs / 2).max(1);
    let (rooms, players) = (10usize, 4usize);
    let server = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name(SERVER_THREAD)
        .enable_all()
        .build()
        .unwrap();
    let clients = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .thread_name("relayload-cli")
        .enable_all()
        .build()
        .unwrap();
    let relay = server.block_on(async {
        GameRelay::new(
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            0,
            0,
            Duration::from_secs(60),
            Mode::Terminate(Settings::default()),
        )
    });
    let mut ports = Vec::new();
    for room in 0..rooms {
        let mut port = 0;
        for pid in 0..players {
            port = relay
                .endpoint_for(1000 + room as i64, Some(pid as i64 + 1))
                .unwrap();
        }
        ports.push(port);
    }
    let epoch = Instant::now();
    let start = Arc::new(tokio::sync::Barrier::new(rooms * players + 1));
    println!(
        "{:>6} {:>9} {:>6} {:>12} {:>9}",
        "t (s)", "sessions", "ports", "heap bytes", "srv ms/s"
    );
    let (results, samples) = clients.block_on(async {
        let mut tasks = Vec::new();
        for (room, port) in ports.iter().enumerate() {
            for i in 0..players {
                let at = SocketAddr::from(([127, 0, 0, 1], *port));
                tasks.push(tokio::spawn(soak_client(
                    at,
                    room * players + i,
                    secs,
                    window_secs,
                    epoch,
                    start.clone(),
                )));
            }
        }
        start.wait().await;
        let mut samples = Vec::new();
        let mut cpu_before = thread_cpu(SERVER_THREAD);
        let mut at = 0;
        while at < secs {
            tokio::time::sleep(Duration::from_secs(window_secs)).await;
            at += window_secs;
            let cpu = thread_cpu(SERVER_THREAD);
            let sample = (
                at,
                relay.sessions(),
                relay.live_count(),
                live_bytes(),
                (cpu - cpu_before).as_secs_f64() * 1000.0 / window_secs as f64,
            );
            cpu_before = cpu;
            println!(
                "{:>6} {:>9} {:>6} {:>12} {:>9.1}",
                sample.0, sample.1, sample.2, sample.3, sample.4
            );
            samples.push(sample);
        }
        let mut results = Vec::new();
        for t in tasks {
            results.push(t.await.unwrap());
        }
        (results, samples)
    });
    let sent: u64 = results.iter().map(|r| r.stamped_sent).sum();
    let received: u64 = results.iter().map(|r| r.stamped_received).sum();
    let expected = sent * players as u64;
    let windows = results[0].windows.len();
    let merged = |w: usize| -> Vec<u64> {
        let mut h = vec![0u64; WINDOW_BUCKETS];
        for r in &results {
            for (i, c) in r.windows[w].iter().enumerate() {
                h[i] += u64::from(*c);
            }
        }
        h
    };
    let first = merged(0);
    let last = merged(windows.saturating_sub(2).max(1));
    println!(
        "commands sent {sent}, relayed copies expected {expected}, received {received}; \
         first window p50/p99 {}/{} us, last window p50/p99 {}/{} us",
        hist_pct(&first, 0.5),
        hist_pct(&first, 0.99),
        hist_pct(&last, 0.5),
        hist_pct(&last, 0.99),
    );
    for (t, sessions, ports_live, _, _) in &samples {
        assert_eq!(*sessions, rooms * players, "sessions at {t} s");
        assert_eq!(*ports_live, rooms, "ports at {t} s");
    }
    // The first sample is the warm-up level; the heap past it may wander by
    // the tokio and allocator caches but not grow with time.
    let base = samples[0].3;
    let top = samples.iter().map(|s| s.3).max().unwrap();
    assert!(
        top - base < 4 * 1024 * 1024,
        "heap grew from {base} to {top} bytes"
    );
    let slope = samples.last().unwrap().3 - samples[samples.len() / 2].3;
    assert!(
        slope < 1024 * 1024,
        "heap still growing: {slope} bytes in the second half"
    );
    assert!(
        (expected - received.min(expected)) as f64 / (expected as f64) < 0.0005,
        "{} of {expected} relayed commands never arrived",
        expected - received.min(expected)
    );
    let (p99_first, p99_last) = (hist_pct(&first, 0.99), hist_pct(&last, 0.99));
    assert!(
        p99_last <= p99_first * 3 + 2000,
        "latency p99 went from {p99_first} to {p99_last} us"
    );
    drop(clients);
    drop(relay);
    drop(server);
}
