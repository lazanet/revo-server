//! A load generator that can outrun the server.
//!
//! A Python harness measures latency well and cannot
//! saturate a server written in a compiled language. Two cores of it left ours
//! at 0.91 of a core, which said nothing about whether the server could use
//! more. This exists to answer that.
//!
//! It speaks the real wire format through `pes_proto`, so it is exercising the
//! same codec the server runs rather than a separate encoder that might agree
//! with a bug.
//!
//! # Measuring the server, not this
//!
//! Reads the server's CPU time out of `/proc` and reports cores used alongside
//! throughput. A generator that has itself become the bottleneck shows up as
//! rising throughput with flat server CPU, which is the shape the Python
//! harness produced and the reason this exists.

mod lobby;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::Parser;
use md5::{Digest as _, Md5};
use pes_proto::Framing;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Parser)]
#[command(about = "Drive a PES server at whatever rate it will accept")]
struct Args {
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    #[arg(long)]
    port: u16,
    /// Which era's outer framing to speak. `pes6` is the fixed-binary
    /// header this generator was built for; `pes2013` is the key-value
    /// era's, which is Blowfish-enciphered underneath the same MD5+XOR
    /// outer frame (`pes_proto::framing::Framing::PES2013`). PES 2017 and
    /// 2021 share the outer frame but not the login cipher key, so they are
    /// not offered here; see `docs/load-testing.md` for what that leaves
    /// open.
    #[arg(long, default_value = "pes6", value_parser = ["pes6", "pes2013"])]
    framing: String,
    /// Request to send, hex. Ignored when `--framing pes2013`, which builds
    /// its own request body from `--kv-command`.
    #[arg(long, default_value = "2005")]
    packet: String,
    /// The key-value command to send every request, under `--framing
    /// pes2013`. `CMD_GET_SVRLIST` is the gate's first command and needs no
    /// session, which is what makes it comparable to `--packet 2005` on the
    /// fixed-binary side: both are the cheapest read a lobby serves.
    #[arg(long, default_value = "CMD_GET_SVRLIST")]
    kv_command: String,
    /// Reply packets to wait for before sending the next request.
    #[arg(long, default_value_t = 3)]
    expect: usize,
    /// Refuse replies whose digest does not validate, instead of counting them.
    ///
    /// Off by default because not every implementation computes one. Sixteen
    /// zero bytes where the digest belongs is accepted by real clients, so a
    /// generator that insists on a valid digest cannot measure it at all.
    /// The count is reported either way.
    #[arg(long)]
    strict: bool,
    #[arg(long, default_value_t = 64)]
    connections: usize,
    #[arg(long, default_value_t = 6.0)]
    seconds: f64,
    /// Warm-up before measuring. A JIT needs it; nothing else is harmed by it.
    #[arg(long, default_value_t = 2.0)]
    warmup: f64,
    #[arg(long, default_value = "")]
    label: String,
    /// `request` repeats one stateless request per connection (the default).
    /// `lobby` logs `--connections` players in, seats them in one lobby and has
    /// each send a chat line every `--chat-interval-ms`, so every line fans out
    /// to the whole lobby. Needs `--framing pes6` or `pes2013`; `--port` is the
    /// port that serves the lobby (PES6's main service, PES 2013's menu).
    #[arg(long, default_value = "request", value_parser = ["request", "lobby", "match"])]
    workload: String,
    /// Under `--workload lobby`: how often each player chats.
    #[arg(long, default_value_t = 10_000)]
    chat_interval_ms: u64,
    /// Under `--workload lobby`: players started per second. Logins are the
    /// expensive step, and a burst of them measures the restart storm, not the
    /// steady state.
    #[arg(long, default_value_t = 50.0)]
    ramp_per_s: f64,
    /// Under `--workload lobby --framing pes2013`: the lobby's id in the World.
    /// Ids count lobbies across every configured title in order, so it is 1
    /// when the server serves only this title.
    #[arg(long, default_value_t = 1)]
    lobby_id: u32,
    /// Under `--workload match` (PES6 only): seconds one match lasts. Players
    /// are paired, `--connections` of them, so half as many matches.
    #[arg(long, default_value_t = 30.0)]
    match_secs: f64,
    /// Pid to read CPU and RSS from, when the server runs where `ss` cannot
    /// name it (a container).
    #[arg(long)]
    server_pid: Option<u32>,
}

/// One connection, sending as fast as the server answers.
///
/// Latencies are recorded into a coarse histogram rather than a vector: at these
/// rates a vector would allocate gigabytes over a six-second run and the
/// allocator would become part of what is measured.
struct Histogram {
    /// Buckets of 1 microsecond up to 1 ms, then 100 microseconds to 100 ms.
    fine: Vec<AtomicU64>,
    coarse: Vec<AtomicU64>,
    over: AtomicU64,
}

const FINE_BUCKETS: usize = 1000;
const COARSE_BUCKETS: usize = 1000;

impl Histogram {
    fn new() -> Self {
        Self {
            fine: (0..FINE_BUCKETS).map(|_| AtomicU64::new(0)).collect(),
            coarse: (0..COARSE_BUCKETS).map(|_| AtomicU64::new(0)).collect(),
            over: AtomicU64::new(0),
        }
    }

    fn record(&self, nanos: u64) {
        let micros = nanos / 1_000;
        if micros < FINE_BUCKETS as u64 {
            self.fine[micros as usize].fetch_add(1, Ordering::Relaxed);
        } else {
            let bucket = (micros / 100) as usize;
            if bucket < COARSE_BUCKETS {
                self.coarse[bucket].fetch_add(1, Ordering::Relaxed);
            } else {
                self.over.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    fn total(&self) -> u64 {
        self.fine
            .iter()
            .map(|b| b.load(Ordering::Relaxed))
            .sum::<u64>()
            + self
                .coarse
                .iter()
                .map(|b| b.load(Ordering::Relaxed))
                .sum::<u64>()
            + self.over.load(Ordering::Relaxed)
    }

    /// Millisecond value at `q`, interpolating nothing: the bucket's own bound.
    fn quantile(&self, q: f64) -> f64 {
        let target = (self.total() as f64 * q) as u64;
        let mut seen = 0u64;
        for (i, b) in self.fine.iter().enumerate() {
            seen += b.load(Ordering::Relaxed);
            if seen >= target {
                return i as f64 / 1000.0;
            }
        }
        for (i, b) in self.coarse.iter().enumerate() {
            seen += b.load(Ordering::Relaxed);
            if seen >= target {
                return (i * 100) as f64 / 1000.0;
            }
        }
        f64::INFINITY
    }
}

/// User plus system time for a process, in seconds.
///
/// The sum is what matters: a server using four cores for one wall-clock second
/// shows four seconds here, which is exactly the signal being looked for.
fn cpu_seconds(pid: u32) -> Option<f64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after_comm = stat.rsplit_once(") ")?.1;
    let fields: Vec<&str> = after_comm.split_whitespace().collect();
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    // 100 ticks per second on every platform this runs on; reading it from
    // sysconf would need libc for one constant.
    Some((utime + stime) as f64 / 100.0)
}

/// The command line of the process being measured.
///
/// Reported in every result because the pid alone does not say whether the right
/// server answered. A stale listener from an earlier run holds the port, the
/// server under test aborts on `AddrInUse`, and the generator measures the old
/// process at a plausible rate. That happened while measuring the unsigned option
/// and was caught only by an RSS figure that looked wrong. The
/// cmdline puts it in the output.
fn cmdline(pid: u32) -> Option<String> {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    Some(
        String::from_utf8_lossy(&raw)
            .split('\0')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn rss_kb(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status
        .lines()
        .find(|l| l.starts_with("VmRSS:"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse().ok())
}

/// Whoever is listening on `port`.
///
/// Resolved from the port rather than passed in, because a recorded pid is wrong
/// in several ordinary ways and every one of them produces a plausible wrong
/// number rather than an error.
fn pid_on_port(port: u16) -> Option<u32> {
    let out = std::process::Command::new("ss")
        .arg("-ltnp")
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 4 || !fields[3].ends_with(&format!(":{port}")) {
            continue;
        }
        let at = line.find("pid=")?;
        let rest = &line[at + 4..];
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        return rest[..end].parse().ok();
    }
    None
}

/// Count whole packets in `buf`, and how many carry a digest that does not
/// validate.
///
/// Framing is walked here rather than through `pes_proto::Decoder` because the
/// decoder rejects a bad digest, and this has to be able to drive an
/// implementation that does not compute one. Reporting the count is better than
/// either accepting silently or refusing to run.
fn scan(buf: &[u8], framing: &Framing) -> (usize, usize, usize) {
    let (mut packets, mut bad, mut at) = (0, 0, 0);
    while at + 24 <= buf.len() {
        let mut header = [0u8; 8];
        header.copy_from_slice(&buf[at..at + 8]);
        pes_proto::xor::xor_in_place_with(&mut header, framing.key);
        let len = u16::from_be_bytes([header[2], header[3]]) as usize;
        if at + 24 + len > buf.len() {
            break;
        }
        let mut rest = buf[at + 8..at + 24 + len].to_vec();
        pes_proto::xor::xor_in_place_with(&mut rest, framing.key);
        let (digest, body) = rest.split_at(16);
        // PES6 framing is MD5 over the header and body. Computed here rather
        // than through the codec because the codec refuses a bad one, and this
        // has to keep going and count instead.
        let mut hasher = Md5::new();
        hasher.update(header);
        hasher.update(body);
        if hasher.finalize().as_slice() != digest {
            bad += 1;
        }
        packets += 1;
        at += 24 + len;
    }
    (packets, bad, at)
}

/// What one connection sends on every iteration, and under which outer
/// framing. `Pes2013` re-encrypts a fresh `rqid` each time, matching a real
/// client, which never repeats one on the same connection.
enum RequestKind {
    Pes6 {
        packet: u16,
    },
    Pes2013 {
        command: String,
        cipher: pes_proto::crypt::LoginCipher,
    },
}

impl RequestKind {
    fn framing(&self) -> Framing {
        match self {
            RequestKind::Pes6 { .. } => Framing::PES6,
            RequestKind::Pes2013 { .. } => Framing::PES2013,
        }
    }

    fn build(&self, count: u32) -> Vec<u8> {
        match self {
            RequestKind::Pes6 { packet } => pes_proto::encode(*packet, count, &[]),
            RequestKind::Pes2013 { command, cipher } => {
                let mut kv = pes_proto::kv::KvMessage::new();
                kv.set_num("rqid", count as i64);
                kv.set_text("svrtype", "GATE");
                kv.set_text("lang", "EN");
                kv.set_text("msg", command);
                let mut inner = kv.to_inner_body(0);
                cipher
                    .encrypt(&mut inner)
                    .expect("padded to a block boundary");
                // Command 0x0060: the key-value era's one inner-body packet
                // id, observed in `crates/pes-proto/tests/pes2013_gate.rs`.
                pes_proto::encode_with(&Framing::PES2013, 0x0060, count, &inner)
            }
        }
    }
}

#[allow(clippy::too_many_arguments)] // one argument per load-generator setting
async fn drive(
    addr: String,
    request_kind: Arc<RequestKind>,
    expect: usize,
    strict: bool,
    stop: Arc<AtomicBool>,
    counting: Arc<AtomicBool>,
    completed: Arc<AtomicU64>,
    bad_digests: Arc<AtomicU64>,
    hist: Arc<Histogram>,
) {
    let Ok(stream) = TcpStream::connect(&addr).await else {
        return;
    };
    stream.set_nodelay(true).ok();
    let (mut rd, mut wr) = stream.into_split();

    let framing = request_kind.framing();
    let mut buf = vec![0u8; 16 * 1024];
    let mut pending: Vec<u8> = Vec::with_capacity(16 * 1024);
    let mut count = 1u32;

    while !stop.load(Ordering::Relaxed) {
        let request = request_kind.build(count);
        count = count.wrapping_add(1);
        let start = Instant::now();
        if wr.write_all(&request).await.is_err() {
            return;
        }
        let mut seen = 0usize;
        while seen < expect {
            let Ok(n) = rd.read(&mut buf).await else {
                return;
            };
            if n == 0 {
                return;
            }
            pending.extend_from_slice(&buf[..n]);
            let (packets, bad, consumed) = scan(&pending, &framing);
            if bad > 0 {
                bad_digests.fetch_add(bad as u64, Ordering::Relaxed);
                if strict {
                    return;
                }
            }
            seen += packets;
            pending.drain(..consumed);
        }
        if counting.load(Ordering::Relaxed) {
            hist.record(start.elapsed().as_nanos() as u64);
            completed.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// The lobby workload: ramp players in, hold them, chat, report.
async fn run_lobby(args: Args) {
    use lobby::{Kind, Shared};
    let addr = format!("{}:{}", args.host, args.port);
    let kind = if args.framing == "pes2013" {
        Kind::Pes2013
    } else {
        Kind::Pes6
    };
    let mut shared = Shared::new(args.lobby_id);
    if args.workload == "match" {
        shared = shared.for_matches(args.match_secs);
    }
    let shared = Arc::new(shared);
    let stop = Arc::new(AtomicBool::new(false));
    let every = Duration::from_millis(args.chat_interval_ms);

    let spawner = {
        let (shared, stop, addr) = (shared.clone(), stop.clone(), addr.clone());
        let (n, ramp) = (args.connections, args.ramp_per_s.max(0.1));
        tokio::spawn(async move {
            let mut players = Vec::with_capacity(n);
            for player in 0..n {
                let (shared, stop, addr) = (shared.clone(), stop.clone(), addr.clone());
                players.push(tokio::spawn(async move {
                    match kind {
                        Kind::Pes6 => lobby::pes6_player(addr, player, every, shared, stop).await,
                        Kind::Pes2013 => {
                            lobby::pes2013_player(addr, player, every, shared, stop).await
                        }
                    }
                }));
                tokio::time::sleep(Duration::from_secs_f64(1.0 / ramp)).await;
            }
            players
        })
    };

    // Everyone is in once the ramp is done and the slowest login has finished;
    // measure after that plus the warm-up.
    let ramp_time = args.connections as f64 / args.ramp_per_s.max(0.1);
    tokio::time::sleep(Duration::from_secs_f64(ramp_time + args.warmup)).await;
    let held_at_start = shared.held.load(Ordering::Relaxed);

    let server = args.server_pid.or_else(|| pid_on_port(args.port));
    let cpu_before = server.and_then(cpu_seconds);
    let rss_before = server.and_then(rss_kb);
    shared.window_start.store(
        shared.started.elapsed().as_micros() as u64,
        Ordering::Relaxed,
    );
    shared.counting.store(true, Ordering::Relaxed);
    let wall = Instant::now();
    tokio::time::sleep(Duration::from_secs_f64(args.seconds)).await;
    let elapsed = wall.elapsed().as_secs_f64();
    shared.counting.store(false, Ordering::Relaxed);
    let cpu_after = server.and_then(cpu_seconds);
    let rss_after = server.and_then(rss_kb);
    let held_at_end = shared.held.load(Ordering::Relaxed);

    stop.store(true, Ordering::Relaxed);
    let _ = spawner.await;
    let cpu = match (cpu_before, cpu_after) {
        (Some(a), Some(b)) => Some(b - a),
        _ => None,
    };
    let deliveries = shared.deliveries.load(Ordering::Relaxed);
    let report = serde_json::json!({
        "label": args.label,
        "workload": args.workload,
        "matches_started": shared.matches_started.load(Ordering::Relaxed),
        "matches_finished": shared.matches_finished.load(Ordering::Relaxed),
        "reports_sent": shared.reports_sent.load(Ordering::Relaxed),
        "framing": args.framing,
        "port": args.port,
        "players_asked": args.connections,
        "held_at_window_start": held_at_start,
        "held_at_window_end": held_at_end,
        "failed_to_enter": shared.failed.load(Ordering::Relaxed),
        "dropped_while_held": shared.dropped.load(Ordering::Relaxed),
        "chat_interval_ms": args.chat_interval_ms,
        "seconds": (elapsed * 100.0).round() / 100.0,
        "chats_sent": shared.chats_sent.load(Ordering::Relaxed),
        "deliveries": deliveries,
        "deliveries_per_s": (deliveries as f64 / elapsed).round(),
        "chat_p50_ms": shared.chat.quantile(0.50),
        "chat_p99_ms": shared.chat.quantile(0.99),
        "entered": shared.entry.total(),
        "entry_p50_ms": shared.entry.quantile(0.50),
        "entry_p99_ms": shared.entry.quantile(0.99),
        "server_cpu_s": cpu.map(|c| (c * 100.0).round() / 100.0),
        "cores_used": cpu.map(|c| (c / elapsed * 100.0).round() / 100.0),
        "rss_kb_before": rss_before,
        "rss_kb_after": rss_after,
        "server_pid": server,
    });
    println!("{report}");
}

#[tokio::main]
async fn main() {
    let args = Args::parse();
    if args.workload == "lobby" || args.workload == "match" {
        return run_lobby(args).await;
    }
    let addr = format!("{}:{}", args.host, args.port);
    let request_kind = Arc::new(match args.framing.as_str() {
        "pes2013" => RequestKind::Pes2013 {
            command: args.kv_command.clone(),
            cipher: pes_proto::crypt::LoginCipher::pes2013()
                .expect("the fixed PES 2013 key is valid"),
        },
        _ => {
            let packet = u16::from_str_radix(args.packet.trim_start_matches("0x"), 16)
                .expect("packet must be hex");
            RequestKind::Pes6 { packet }
        }
    });

    let stop = Arc::new(AtomicBool::new(false));
    let counting = Arc::new(AtomicBool::new(false));
    let completed = Arc::new(AtomicU64::new(0));
    let bad_digests = Arc::new(AtomicU64::new(0));
    let hist = Arc::new(Histogram::new());

    let tasks: Vec<_> = (0..args.connections)
        .map(|_| {
            tokio::spawn(drive(
                addr.clone(),
                request_kind.clone(),
                args.expect,
                args.strict,
                stop.clone(),
                counting.clone(),
                completed.clone(),
                bad_digests.clone(),
                hist.clone(),
            ))
        })
        .collect();

    tokio::time::sleep(Duration::from_secs_f64(args.warmup)).await;

    let server = args.server_pid.or_else(|| pid_on_port(args.port));
    let cpu_before = server.and_then(cpu_seconds);
    let rss_before = server.and_then(rss_kb);
    counting.store(true, Ordering::Relaxed);
    let wall = Instant::now();

    tokio::time::sleep(Duration::from_secs_f64(args.seconds)).await;

    let elapsed = wall.elapsed().as_secs_f64();
    counting.store(false, Ordering::Relaxed);
    let cpu_after = server.and_then(cpu_seconds);
    let rss_after = server.and_then(rss_kb);
    stop.store(true, Ordering::Relaxed);
    for t in tasks {
        let _ = t.await;
    }

    let done = completed.load(Ordering::Relaxed);
    let cpu = match (cpu_before, cpu_after) {
        (Some(a), Some(b)) => Some(b - a),
        _ => None,
    };

    let report = serde_json::json!({
        "label": args.label,
        "port": args.port,
        "connections": args.connections,
        "seconds": (elapsed * 100.0).round() / 100.0,
        "completed": done,
        "bad_digests": bad_digests.load(Ordering::Relaxed),
        "rate_per_s": (done as f64 / elapsed).round(),
        "p50_ms": hist.quantile(0.50),
        "p99_ms": hist.quantile(0.99),
        "server_cpu_s": cpu.map(|c| (c * 100.0).round() / 100.0),
        "cores_used": cpu.map(|c| (c / elapsed * 100.0).round() / 100.0),
        "rss_kb_before": rss_before,
        "rss_kb_after": rss_after,
        "server_pid": server,
        "server_cmdline": server.and_then(cmdline),
    });
    println!("{report}");
}
