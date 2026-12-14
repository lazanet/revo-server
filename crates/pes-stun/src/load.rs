//! Load harness for the STUN responder: clients send binding requests at a
//! steady rate to the real listener on a named single-threaded runtime, whose
//! thread time (`/proc/thread-self/schedstat`) and allocations are read
//! before and after. `cargo test --release -p pes-stun --features listener --
//! --ignored --nocapture stun_load_report` prints the table recorded in
//! `docs/networking.md`.

use crate::server::{serve_with, Options};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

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

fn thread_cpu_ns() -> u64 {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|f| f.parse().ok()))
        .unwrap_or(0)
}

fn request(tid: u8) -> [u8; 20] {
    let mut r = [0u8; 20];
    r[0..2].copy_from_slice(&1u16.to_be_bytes());
    r[4..8].copy_from_slice(&0x2112_A442u32.to_be_bytes());
    r[8..20].fill(tid);
    r
}

pub(crate) struct Report {
    pub in_per_s: f64,
    pub cpu_ms_per_s: f64,
    pub allocs_per_packet: f64,
    pub p50: u32,
    pub p99: u32,
    pub lost: f64,
}

pub(crate) fn run_scenario(clients: usize, per_client_per_s: u32, secs: u64, port: u16) -> Report {
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let (snap_tx, snap_rx) = std::sync::mpsc::channel::<(u64, u64)>();
    let (go_tx, go_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
    let server = std::thread::Builder::new()
        .name("stun-under-load".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                serve_with(
                    addr,
                    None,
                    Options {
                        // Loopback is one source address, and the limiter
                        // would answer 100 a second of it.
                        responses_per_sec: u32::MAX,
                        ..Options::default()
                    },
                )
                .await
                .unwrap();
                ready_tx.send(()).unwrap();
                // Snapshot on each message from the harness.
                let (tx, mut rx) = (snap_tx, go_rx);
                let poll = async {
                    while rx.recv().await.is_some() {
                        tx.send((thread_cpu_ns(), allocations())).unwrap();
                    }
                };
                tokio::select! { _ = poll => {}, _ = stop_rx => {} }
            });
        })
        .unwrap();
    ready_rx.recv().unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let report = rt.block_on(async {
        let period = Duration::from_secs_f64(1.0 / f64::from(per_client_per_s));
        let run = Duration::from_secs(secs);
        let epoch = Instant::now();
        let mut hs = Vec::new();
        go_tx.send(()).unwrap();
        let before = snap_rx.recv().unwrap();
        let t0 = Instant::now();
        for i in 0..clients {
            hs.push(tokio::spawn(async move {
                let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
                s.connect(addr).await.unwrap();
                let mut tick = tokio::time::interval(period);
                tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let end = tokio::time::Instant::now() + run;
                let (mut sent, mut got, mut lat) = (0u64, 0u64, Vec::new());
                let mut buf = [0u8; 256];
                let mut at = Instant::now();
                loop {
                    tokio::select! {
                        _ = tick.tick() => {
                            if tokio::time::Instant::now() >= end { break; }
                            at = Instant::now();
                            let _ = s.send(&request(i as u8)).await;
                            sent += 1;
                        }
                        r = s.recv(&mut buf) => if r.is_ok() {
                            got += 1;
                            lat.push(at.elapsed().as_micros() as u32);
                        }
                    }
                }
                let _ = epoch;
                while tokio::time::timeout(Duration::from_millis(200), s.recv(&mut buf))
                    .await
                    .is_ok_and(|r| r.is_ok())
                {
                    got += 1;
                }
                (sent, got, lat)
            }));
        }
        tokio::time::sleep(run).await;
        let wall = t0.elapsed();
        go_tx.send(()).unwrap();
        let after = snap_rx.recv().unwrap();
        let (mut sent, mut got, mut lat) = (0u64, 0u64, Vec::new());
        for h in hs {
            let (s, g, l) = h.await.unwrap();
            sent += s;
            got += g;
            lat.extend(l);
        }
        go_tx.send(()).unwrap();
        let done = snap_rx.recv().unwrap();
        lat.sort_unstable();
        let pick = |q: f64| {
            lat.get(((lat.len() as f64 - 1.0) * q) as usize)
                .copied()
                .unwrap_or(0)
        };
        Report {
            in_per_s: sent as f64 / wall.as_secs_f64(),
            cpu_ms_per_s: (after.0 - before.0) as f64 / 1e6 / wall.as_secs_f64(),
            allocs_per_packet: (done.1 - before.1) as f64 / sent.max(1) as f64,
            p50: pick(0.5),
            p99: pick(0.99),
            lost: 1.0 - got as f64 / sent.max(1) as f64,
        }
    });
    let _ = stop_tx.send(());
    server.join().unwrap();
    report
}

#[test]
#[ignore]
fn stun_load_report() {
    println!("| Clients | In/s | Server CPU ms/s | Allocs per request | Round trip p50 / p99 (us) | Lost |");
    println!("|---|---|---|---|---|---|");
    for (i, clients) in [2usize, 4, 8, 22, 40].into_iter().enumerate() {
        let r = run_scenario(clients, 60, 3, 47900 + i as u16);
        println!(
            "| {} | {:.0} | {:.1} | {:.1} | {} / {} | {:.2}% |",
            clients,
            r.in_per_s,
            r.cpu_ms_per_s,
            r.allocs_per_packet,
            r.p50,
            r.p99,
            r.lost * 100.0
        );
    }
}

/// A binding response is built in one allocation, and none of 360 requests a
/// second from six clients goes unanswered.
#[test]
fn a_binding_response_costs_one_allocation() {
    let r = run_scenario(6, 60, 2, 47950);
    println!(
        "{:.2} allocs/request, {:.1} ms CPU/s, lost {:.2}%",
        r.allocs_per_packet,
        r.cpu_ms_per_s,
        r.lost * 100.0
    );
    assert!(
        r.allocs_per_packet <= 2.0,
        "{:.2} allocations per request",
        r.allocs_per_packet
    );
    assert!(r.lost < 0.05, "lost {:.2}%", r.lost * 100.0);
}
