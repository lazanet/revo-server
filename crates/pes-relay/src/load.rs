//! Load harness for the UDP relay: a host and its joiners exchange datagrams
//! through real relayed pairs.
//!
//! The relay runs on a named single-threaded runtime, so that thread's
//! scheduled time (`/proc/thread-self/schedstat`, kernel work included) and
//! allocation count are the relay's own while the clients run elsewhere. The
//! `#[ignore]`d `relay_load_report` prints the tables recorded in
//! `docs/networking.md` (`cargo test --release -p pes-relay -- --ignored
//! --nocapture relay_load_report`); the ordinary test is the budget guard.

use crate::{Expected, Relay};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};

struct Counting;

thread_local! {
    static ALLOCS: Cell<u64> = const { Cell::new(0) };
}

fn allocations() -> u64 {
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

#[derive(Clone, Copy)]
struct Snap {
    cpu_ns: u64,
    user_ms: f64,
    sys_ms: f64,
    vcsw: u64,
    allocs: u64,
}

/// Pairs allocated for the scenario, handed back to the harness.
struct Running {
    pairs: Vec<(SocketAddr, SocketAddr)>,
    ctl: mpsc::UnboundedSender<oneshot::Sender<Snap>>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Running {
    fn start(pairs: usize, batch: usize, first_port: u16) -> Self {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let (ctl_tx, mut ctl_rx) = mpsc::unbounded_channel::<oneshot::Sender<Snap>>();
        let (stop_tx, stop_rx) = oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("relay-under-load".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                rt.block_on(async move {
                    let ip = "127.0.0.1".parse().unwrap();
                    let relay = Relay::new(ip, ip, first_port..=first_port + 1999)
                        .with_batch(batch)
                        .with_max_allocations(pairs + 8);
                    let mut out = Vec::new();
                    for _ in 0..pairs {
                        let a = relay
                            .allocate_expecting(Expected {
                                joiner: Some(ip),
                                host: Some(ip),
                            })
                            .await
                            .unwrap();
                        out.push((a.joiner_endpoint, a.host_endpoint));
                    }
                    ready_tx.send(out).unwrap();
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
                    let _ = stop_rx.await;
                    drop(relay);
                });
            })
            .unwrap();
        Self {
            pairs: ready_rx.recv().unwrap(),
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

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// CHOSEN: 100-byte datagrams, 60 a second in each direction of a pair.
const PAYLOAD: usize = 100;
const PERIOD: Duration = Duration::from_micros(16_667);

#[derive(Default)]
struct Outcome {
    sent: u64,
    received: u64,
    lat: Vec<u32>,
}

/// One end of a pair: send to `to` every period, count what comes back.
async fn end(sock: Arc<UdpSocket>, to: SocketAddr, epoch: Instant, run: Duration) -> Outcome {
    let mut out = Outcome::default();
    let mut tick = tokio::time::interval(PERIOD);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let stop = tokio::time::Instant::now() + run;
    let mut buf = [0u8; 2048];
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if tokio::time::Instant::now() >= stop { break; }
                let mut d = [0xa5u8; PAYLOAD];
                d[..8].copy_from_slice(&(epoch.elapsed().as_micros() as u64).to_be_bytes());
                let _ = sock.send_to(&d, to).await;
                out.sent += 1;
            }
            got = sock.recv_from(&mut buf) => note(&mut out, got, &buf, epoch),
        }
    }
    let grace = tokio::time::Instant::now() + Duration::from_millis(300);
    while let Ok(got) = tokio::time::timeout_at(grace, sock.recv_from(&mut buf)).await {
        note(&mut out, got, &buf, epoch);
    }
    out
}

fn note(out: &mut Outcome, got: std::io::Result<(usize, SocketAddr)>, buf: &[u8], epoch: Instant) {
    if let Ok((n, _)) = got {
        if n >= 8 {
            let stamp = u64::from_be_bytes(buf[..8].try_into().unwrap());
            out.lat
                .push((epoch.elapsed().as_micros() as u64).saturating_sub(stamp) as u32);
            out.received += 1;
        }
    }
}

pub(crate) struct Report {
    pub pairs: usize,
    pub in_per_s: f64,
    pub cpu_ms_per_s: f64,
    pub user_ms_per_s: f64,
    pub sys_ms_per_s: f64,
    pub wakeups_per_packet: f64,
    pub allocs_per_packet: f64,
    pub p50: u32,
    pub p99: u32,
    pub max: u32,
    pub lost: f64,
}

/// `pairs` host-joiner pairs, 60 datagrams a second each way.
pub(crate) async fn run_scenario(pairs: usize, batch: usize, secs: u64) -> Report {
    let relay = Running::start(pairs, batch, 47000);
    let epoch = Instant::now();
    let mut socks = Vec::new();
    for (joiner_ep, host_ep) in relay.pairs.clone() {
        let j = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let h = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        // The host speaks first so both sides latch before traffic counts.
        h.send_to(b"hello", host_ep).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
        j.send_to(b"hello", joiner_ep).await.unwrap();
        socks.push((j, joiner_ep, h, host_ep));
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    // Drain the greetings.
    for (j, _, h, _) in &socks {
        let mut b = [0u8; 64];
        let _ = tokio::time::timeout(Duration::from_millis(50), j.recv_from(&mut b)).await;
        let _ = tokio::time::timeout(Duration::from_millis(50), h.recv_from(&mut b)).await;
    }
    let run = Duration::from_secs(secs);
    let before = relay.snap().await;
    let t0 = Instant::now();
    let mut handles = Vec::new();
    for (j, jep, h, hep) in socks {
        handles.push(tokio::spawn(end(j, jep, epoch, run)));
        handles.push(tokio::spawn(end(h, hep, epoch, run)));
    }
    tokio::time::sleep(run).await;
    let wall = t0.elapsed();
    let after = relay.snap().await;
    let (mut sent, mut recv, mut lat) = (0u64, 0u64, Vec::new());
    for h in handles {
        let o = h.await.unwrap();
        sent += o.sent;
        recv += o.received;
        lat.extend(o.lat);
    }
    let done = relay.snap().await;
    lat.sort_unstable();
    let pick = |q: f64| {
        lat.get(((lat.len() as f64 - 1.0) * q) as usize)
            .copied()
            .unwrap_or(0)
    };
    Report {
        pairs,
        in_per_s: sent as f64 / wall.as_secs_f64(),
        cpu_ms_per_s: (after.cpu_ns - before.cpu_ns) as f64 / 1e6 / wall.as_secs_f64(),
        user_ms_per_s: (after.user_ms - before.user_ms) / wall.as_secs_f64(),
        sys_ms_per_s: (after.sys_ms - before.sys_ms) / wall.as_secs_f64(),
        wakeups_per_packet: (after.vcsw - before.vcsw) as f64 / sent.max(1) as f64,
        allocs_per_packet: (done.allocs - before.allocs) as f64 / sent.max(1) as f64,
        p50: pick(0.5),
        p99: pick(0.99),
        max: lat.last().copied().unwrap_or(0),
        lost: 1.0 - recv as f64 / sent.max(1) as f64,
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap()
}

#[test]
#[ignore]
fn relay_load_report() {
    println!("| Pairs | In/s | Relay CPU ms/s | of which user / system | Wakeups per packet | Allocs per packet | Latency p50 / p99 / max (us) | Lost |");
    println!("|---|---|---|---|---|---|---|---|");
    let rt = runtime();
    let batch: usize = std::env::var("RELAY_BATCH")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(crate::DEFAULT_FORWARD_BATCH);
    // 2 clients = 1 pair; 4 = 3; 8 = 7; 22 = 21; 10 rooms of 4 = 30.
    for pairs in [1usize, 3, 7, 21, 30] {
        let r = rt.block_on(run_scenario(pairs, batch, 4));
        println!(
            "| {} | {:.0} | {:.1} | {:.0} / {:.0} | {:.2} | {:.2} | {} / {} / {} | {:.2}% |",
            r.pairs,
            r.in_per_s,
            r.cpu_ms_per_s,
            r.user_ms_per_s,
            r.sys_ms_per_s,
            r.wakeups_per_packet,
            r.allocs_per_packet,
            r.p50,
            r.p99,
            r.max,
            r.lost * 100.0
        );
    }
}

/// Forwarding allocates next to nothing per datagram, and a pair carries 60
/// datagrams a second each way without loss. CPU is not asserted: it is
/// syscall time, and a shared CI host is too noisy for a figure.
#[test]
fn forwarding_stays_within_its_allocation_budget() {
    let rt = runtime();
    let r = rt.block_on(run_scenario(3, crate::DEFAULT_FORWARD_BATCH, 2));
    println!(
        "{:.3} allocs/packet, {:.1} ms CPU/s, lost {:.2}%",
        r.allocs_per_packet,
        r.cpu_ms_per_s,
        r.lost * 100.0
    );
    assert!(
        r.allocs_per_packet <= 0.25,
        "{:.3} allocations per datagram",
        r.allocs_per_packet
    );
    assert!(r.lost < 0.05, "lost {:.2}%", r.lost * 100.0);
}
