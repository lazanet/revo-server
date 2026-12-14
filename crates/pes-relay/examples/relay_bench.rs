//! Forwarding throughput of one relayed pair, per-datagram against batched.
//!
//!     relay_bench serve --batch 1 --seconds 20 [--bind 127.0.0.1] [--port 47000]
//!     relay_bench blast --joiner 127.0.0.1:47000 --host 127.0.0.1:47001 --seconds 10
//!
//! `serve` runs the relay (put it under `docker run --cpus=0.125` to model a
//! small VM) and prints the endpoints, then after `--seconds` the datagrams it
//! forwarded and the CPU it spent. `blast` is the traffic generator: a joiner
//! sending 100-byte datagrams as fast as it can, and a host that counts what
//! arrives. Run it unconstrained, in its own container or process, so the relay
//! under test is the only thing short of CPU.
//!
//! The rate limit is lifted: the default 300 packets a second would measure
//! the limiter and not the datapath.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pes_relay::{RateLimit, Relay};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// utime + stime of this process in seconds, from /proc.
fn cpu_seconds() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = stat.rsplit(')').next().unwrap_or("");
    let f: Vec<&str> = after.split_whitespace().collect();
    let ticks = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
    // Fields 14 and 15 of the line, which are 11 and 12 after the `)`.
    (ticks(11) + ticks(12)) / 100.0
}

#[tokio::main]
async fn serve(args: Vec<String>) {
    let batch: usize = arg(&args, "--batch")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    let seconds: u64 = arg(&args, "--seconds")
        .and_then(|v| v.parse().ok())
        .unwrap_or(20);
    let bind: IpAddr = arg(&args, "--bind")
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| "127.0.0.1".parse().unwrap());
    let port: u16 = arg(&args, "--port")
        .and_then(|v| v.parse().ok())
        .unwrap_or(47000);
    let relay = Relay::new(bind, bind, port..=port + 9)
        .with_rate_limit(RateLimit {
            packets_per_sec: u32::MAX,
            bytes_per_sec: u32::MAX,
        })
        .with_batch(batch);
    let allocation = relay.allocate().await.expect("a pair");
    println!(
        "batch={batch} joiner={} host={}",
        allocation.joiner_endpoint, allocation.host_endpoint
    );
    // The window starts when the first datagram is forwarded, so waiting for
    // the generator to start does not count.
    let started = Instant::now();
    let mut window: Option<(Instant, f64)> = None;
    while started.elapsed() < Duration::from_secs(seconds + 600) {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let s = relay.allocation_stats(allocation.id).expect("live");
        if window.is_none() && s.bytes_joiner_to_host > 0 {
            window = Some((Instant::now(), cpu_seconds()));
        }
        if let Some((t0, _)) = window {
            if t0.elapsed() >= Duration::from_secs(seconds) {
                break;
            }
        }
    }
    let (t0, cpu0) = window.expect("traffic arrived");
    let s = relay.allocation_stats(allocation.id).expect("live");
    let elapsed = t0.elapsed().as_secs_f64();
    let cpu = cpu_seconds() - cpu0;
    // Whole-run counters; the window is the last `seconds` of them to within
    // the 200 ms poll.
    let forwarded = s.bytes_joiner_to_host / 100;
    println!(
        "batch={batch} forwarded={forwarded} seconds={elapsed:.1} pps={:.0} cpu_seconds={cpu:.2} packets_per_cpu_second={:.0}",
        forwarded as f64 / elapsed,
        forwarded as f64 / cpu.max(0.001),
    );
}

fn blast(args: Vec<String>) {
    let joiner: SocketAddr = arg(&args, "--joiner").expect("--joiner").parse().unwrap();
    let host: SocketAddr = arg(&args, "--host").expect("--host").parse().unwrap();
    let seconds: u64 = arg(&args, "--seconds")
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    let from_host = UdpSocket::bind("127.0.0.1:0").unwrap();
    let from_joiner = UdpSocket::bind("127.0.0.1:0").unwrap();
    // The host latches first so the joiner's datagrams have somewhere to go.
    from_host.send_to(b"hello", host).unwrap();
    from_joiner.send_to(b"hello", joiner).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    let received = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    from_host
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let (r, st) = (received.clone(), stop.clone());
    let counter = std::thread::spawn(move || {
        let mut buf = [0u8; 2048];
        while !st.load(Ordering::Relaxed) {
            if from_host.recv(&mut buf).is_ok() {
                r.fetch_add(1, Ordering::Relaxed);
            }
        }
    });
    let payload = [7u8; 100];
    let t0 = Instant::now();
    let mut sent = 0u64;
    while t0.elapsed() < Duration::from_secs(seconds) {
        for _ in 0..64 {
            if from_joiner.send_to(&payload, joiner).is_ok() {
                sent += 1;
            }
        }
    }
    std::thread::sleep(Duration::from_millis(500));
    stop.store(true, Ordering::Relaxed);
    counter.join().unwrap();
    println!(
        "sent={sent} received_at_host={} seconds={seconds}",
        received.load(Ordering::Relaxed)
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => serve(args),
        Some("blast") => blast(args),
        _ => eprintln!("usage: relay_bench serve|blast ..."),
    }
}
