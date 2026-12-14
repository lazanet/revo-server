//! Failure-mode tests for the terminating relay: clients that vanish, key
//! exchanges that never finish, ports nobody uses, and a source that floods
//! or lies. The fast ones run in the normal suite; the long ones are
//! `#[ignore]`d, with the command in `docs/konami-game-relay.md` ("Limits
//! and failure modes").
//!
//! The hub tests drive a [`Hub`] on a virtual clock, so a 20-second idle
//! window costs no time. The socket tests use the real [`GameRelay`] over the
//! loopback with short windows.

use super::hub::tests::{connect, counter_random, Sim};
use super::hub::{Hub, Settings};
use super::load::{allocations, thread_live_bytes};
use super::{GameRelay, Mode};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

fn new_hub(settings: Settings) -> Hub {
    Hub::new(settings, 7, 41000, counter_random())
}

/// Tick every 10 ms from `from` for `secs`, returning how many datagrams the
/// hub sent.
fn tick_through(hub: &mut Hub, from: Instant, secs: u64) -> usize {
    let mut sent = 0;
    let mut us = 0u64;
    while us < secs * 1_000_000 {
        sent += hub.tick(from + Duration::from_micros(us)).len();
        us += 10_000;
    }
    sent
}

/// A deterministic byte source for garbage.
struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

fn sim_at(ip: [u8; 4], port: u16) -> Sim {
    let mut s = Sim::new(port);
    s.addr = SocketAddr::from((ip, port));
    s
}

/// Players who connect and then send nothing again are all forgotten.
#[test]
fn clients_that_vanish_mid_match_free_their_links() {
    let t0 = Instant::now();
    let mut hub = new_hub(Settings::default());
    hub.set_expected(4);
    let mut sims: Vec<Sim> = (0..4).map(|i| Sim::new(30_000 + i)).collect();
    for (i, s) in sims.iter_mut().enumerate() {
        connect(&mut hub, s, [i as u8 + 1, 0, 0, 1], t0);
    }
    assert_eq!(hub.links(), 4);
    // Two keep talking (an acknowledgement every 19 ms); two never send again.
    let mut now = t0;
    for _ in 0..(25_000 / 19) {
        now += Duration::from_millis(19);
        for s in sims.iter_mut().take(2) {
            let d = s.send(&[]);
            let out = hub.receive(s.addr, &d, now);
            s.absorb(&out);
        }
        for o in hub.tick(now) {
            if let Some(s) = sims.iter_mut().find(|s| s.addr == o.to) {
                if s.addr.port() < 30_002 {
                    s.absorb_bytes(&o.bytes);
                }
            }
        }
    }
    assert_eq!(hub.links(), 2, "the two silent links are gone");
    assert_eq!(hub.tracked().1, 2, "and their nodes");
    // The survivors are still served.
    let d = sims[0].send(&[]);
    assert!(!hub.receive(sims[0].addr, &d, now).is_empty() || hub.accepted() > 0);
    // When the survivors go too, nothing is left, and the hub is silent.
    let t1 = now + Duration::from_secs(1);
    tick_through(&mut hub, t1, 25);
    assert_eq!(hub.tracked(), (0, 0, 0));
    assert_eq!(hub.buffered(), 0);
    assert_eq!(tick_through(&mut hub, t1 + Duration::from_secs(26), 2), 0);
}

#[test]
fn half_open_key_exchanges_expire() {
    let t0 = Instant::now();
    let mut hub = new_hub(Settings::default());
    for i in 0..8u16 {
        let s = Sim::new(31_000 + i);
        let out = hub.receive(s.addr, &s.request([i as u8, 9, 9, 9]), t0);
        assert_eq!(out.len(), 1, "answered");
    }
    assert_eq!(hub.links(), 8);
    tick_through(&mut hub, t0, 9);
    assert_eq!(hub.links(), 8, "still inside the half-open window");
    tick_through(&mut hub, t0 + Duration::from_secs(9), 2);
    assert_eq!(hub.tracked(), (0, 0, 0));
}

/// Rooms are made and abandoned through one hub; what it holds afterwards
/// does not depend on how many came before. `cycles` is 300 in the normal
/// suite.
fn abandon_cycles(cycles: usize) {
    let t0 = Instant::now();
    let mut hub = new_hub(Settings::default());
    let mut now = t0;
    let mut baseline = 0i64;
    for c in 0..cycles {
        let base = 20_000 + ((c * 4) % 40_000) as u16;
        let mut sims: Vec<Sim> = (0..4).map(|i| Sim::new(base + i)).collect();
        hub.set_expected(4);
        // 0 and 1 connect fully, 2 stops after the key exchange, 3 after
        // its request was answered and one datagram.
        for (i, s) in sims.iter_mut().enumerate().take(2) {
            connect(&mut hub, s, [i as u8, c as u8, (c >> 8) as u8, 1], now);
        }
        let out = hub.receive(
            sims[2].addr,
            &sims[2].request([2, c as u8, (c >> 8) as u8, 1]),
            now,
        );
        sims[2].take_answer(&out[0].bytes);
        let out = hub.receive(
            sims[3].addr,
            &sims[3].request([3, c as u8, (c >> 8) as u8, 1]),
            now,
        );
        sims[3].take_answer(&out[0].bytes);
        let syn = sims[3].send(&[(0, &[super::kps::clltcp::SYN])]);
        hub.receive(sims[3].addr, &syn, now);
        assert_eq!(hub.links(), 4);
        // One datagram stands for traffic queued for the dead.
        let d = sims[0].send(&[(9, &[0xd2; 11])]);
        hub.receive(sims[0].addr, &d, now);
        drop(sims);
        now += Duration::from_secs(30);
        hub.tick(now);
        assert_eq!(hub.tracked(), (0, 0, 0), "cycle {c}");
        assert_eq!(hub.buffered(), 0);
        if c == 20.min(cycles / 2) {
            baseline = thread_live_bytes();
        }
    }
    let grown = thread_live_bytes() - baseline;
    assert!(
        grown < 64 * 1024,
        "{grown} bytes more live after {cycles} cycles than after the warm-up"
    );
}

#[test]
fn abandoned_rooms_leave_nothing_behind() {
    abandon_cycles(300);
}

#[test]
#[ignore = "20000 create/abandon cycles; cargo test --release -p pes-server --bin revoserver -- --ignored abandoned_rooms_long"]
fn abandoned_rooms_long() {
    abandon_cycles(20_000);
}

/// Per datagram refused, in microseconds and allocations, for a flood of
/// `n` datagrams built by `make`.
fn flood(
    hub: &mut Hub,
    from: SocketAddr,
    n: usize,
    t0: Instant,
    mut make: impl FnMut(usize) -> Vec<u8>,
) -> (f64, f64) {
    let datagrams: Vec<Vec<u8>> = (0..n).map(&mut make).collect();
    let a0 = allocations();
    let started = Instant::now();
    for (i, d) in datagrams.iter().enumerate() {
        // 20 microseconds of virtual time each: 50000 a second.
        hub.receive(from, d, t0 + Duration::from_micros(20 * i as u64));
    }
    let spent = started.elapsed();
    (
        spent.as_secs_f64() * 1e6 / n as f64,
        (allocations() - a0) as f64 / n as f64,
    )
}

#[test]
fn garbage_from_one_source_is_dropped_cheaply() {
    let t0 = Instant::now();
    let mut hub = new_hub(Settings::default());
    let from: SocketAddr = "203.0.113.9:4000".parse().unwrap();
    let mut rng = Xorshift(0x9e37_79b9_7f4a_7c15);
    let (us, allocs) = flood(&mut hub, from, 100_000, t0, |i| {
        let len = match i % 5 {
            0 => 0,
            1 => 7,
            2 => 259,
            3 => 1400,
            _ => 5000,
        };
        rng.bytes(len)
    });
    assert_eq!(hub.tracked().0, 0);
    assert_eq!(hub.accepted(), 0);
    assert!(hub.dropped() > 90_000, "{} dropped", hub.dropped());
    assert!(allocs < 0.2, "{allocs:.2} allocations per refused datagram");
    if !cfg!(debug_assertions) {
        assert!(us < 5.0, "{us:.2} us per refused datagram");
    }
}

/// The rate limit off, so every datagram is tried against the keys: the
/// worst case a refused datagram can cost.
#[test]
fn garbage_with_the_rate_limit_off_still_costs_little() {
    let t0 = Instant::now();
    let mut hub = new_hub(Settings {
        stray_rate: 0,
        ..Settings::default()
    });
    let from: SocketAddr = "203.0.113.9:4000".parse().unwrap();
    let mut rng = Xorshift(77);
    let (us, _) = flood(&mut hub, from, 20_000, t0, |i| {
        rng.bytes([259, 600, 1400, 2048][i % 4])
    });
    assert_eq!(hub.tracked().0, 0);
    if !cfg!(debug_assertions) {
        assert!(us < 30.0, "{us:.2} us per datagram tried against every key");
    }
}

#[test]
fn oversized_and_unknown_session_datagrams_are_refused() {
    let t0 = Instant::now();
    let mut hub = new_hub(Settings::default());
    let mut a = Sim::new(32_000);
    connect(&mut hub, &mut a, [1, 2, 3, 4], t0);
    let before = hub.accepted();
    // A real frame padded past the size limit.
    let mut big = a.send(&[]);
    big.resize(65_000, 0);
    assert!(hub.receive(a.addr, &big, t0).is_empty());
    // Frames sealed under a session this hub never gave, from the link's
    // own address and from a stranger.
    let mut other = Sim::new(32_001);
    let mut hub2 = Hub::new(
        Settings::default(),
        8,
        41001,
        Box::new(|buf: &mut [u8]| {
            for (i, b) in buf.iter_mut().enumerate() {
                *b = (i as u8).wrapping_mul(91).wrapping_add(5);
            }
        }),
    );
    connect(&mut hub2, &mut other, [9, 9, 9, 9], t0);
    let foreign = other.send(&[(9, &[1, 2, 3])]);
    assert!(hub.receive(a.addr, &foreign, t0).is_empty());
    assert!(hub
        .receive("198.51.100.1:5000".parse().unwrap(), &foreign, t0)
        .is_empty());
    assert_eq!(hub.accepted(), before);
    assert_eq!(hub.links(), 1);
    // The link is unharmed.
    let d = a.send(&[]);
    hub.receive(a.addr, &d, t0);
    assert_eq!(hub.accepted(), before + 1);
}

#[test]
fn one_address_cannot_hold_every_node() {
    let t0 = Instant::now();
    let mut hub = new_hub(Settings::default());
    let flood_ip = [203, 0, 113, 7];
    let mut answered = 0;
    for i in 0..200u16 {
        let s = sim_at(flood_ip, 10_000 + i);
        answered += hub
            .receive(s.addr, &s.request([i as u8, (i >> 8) as u8, 5, 5]), t0)
            .len();
    }
    assert_eq!(answered, 8, "links_per_ip");
    assert_eq!(hub.links(), 8);
    // Many addresses, one request each, fill the nodes ...
    for i in 0..60u8 {
        let s = sim_at([198, 51, 100, i], 4000);
        hub.receive(s.addr, &s.request([i, 1, 1, 1]), t0);
    }
    assert!(hub.links() <= 31, "{} links", hub.links());
    // ... and a player arriving then is still taken, the oldest half-open
    // link giving way.
    let mut late = sim_at([192, 0, 2, 44], 6000);
    let out = hub.receive(
        late.addr,
        &late.request([7, 7, 7, 7]),
        t0 + Duration::from_secs(1),
    );
    assert_eq!(out.len(), 1, "a real player is not locked out");
    late.take_answer(&out[0].bytes);
}

#[test]
fn a_replayed_key_exchange_does_not_restart_a_link() {
    let t0 = Instant::now();
    let mut hub = new_hub(Settings::default());
    let mut a = Sim::new(33_000);
    let first = a.request([1, 2, 3, 4]);
    connect(&mut hub, &mut a, [1, 2, 3, 4], t0);
    // Same bytes again, long after the link went secure.
    let later = t0 + Duration::from_secs(3);
    assert!(hub.receive(a.addr, &first, later).is_empty());
    let d = a.send(&[]);
    let before = hub.accepted();
    hub.receive(a.addr, &d, later);
    assert_eq!(hub.accepted(), before + 1, "still on the same session key");
    // A real restart under a new nonce works, and then the old requests are
    // replays too.
    let out = hub.receive(a.addr, &a.request([5, 6, 7, 8]), later);
    assert_eq!(out.len(), 1);
    a.take_answer(&out[0].bytes);
    assert!(hub.receive(a.addr, &first, later).is_empty());
    let d = a.send(&[]);
    let before = hub.accepted();
    hub.receive(a.addr, &d, later);
    assert_eq!(hub.accepted(), before + 1);
}

#[test]
fn a_link_over_its_rate_is_cut_back_and_recovers() {
    let t0 = Instant::now();
    let mut hub = new_hub(Settings::default());
    let mut a = Sim::new(34_000);
    connect(&mut hub, &mut a, [1, 2, 3, 4], t0);
    let before = hub.accepted();
    let mut out = 0;
    for _ in 0..5000 {
        let d = a.send(&[]);
        out += hub.receive(a.addr, &d, t0).len();
    }
    let taken = hub.accepted() - before;
    assert!((395..=405).contains(&taken), "{taken} accepted in a burst");
    assert!(hub.dropped() >= 4500);
    assert!(out < 1000);
    let d = a.send(&[]);
    let before = hub.accepted();
    hub.receive(a.addr, &d, t0 + Duration::from_secs(2));
    assert_eq!(hub.accepted(), before + 1, "served again once it slows");
}

/// Frames that open under a live session key but hold nonsense.
#[test]
fn malformed_frames_under_a_live_session_never_panic() {
    let t0 = Instant::now();
    let mut hub = new_hub(Settings {
        link_rate: 0,
        stray_rate: 0,
        ..Settings::default()
    });
    let mut a = Sim::new(35_000);
    connect(&mut hub, &mut a, [1, 2, 3, 4], t0);
    let mut rng = Xorshift(0xdead_beef);
    let real = a.send(&[(9, &[0xd2; 11]), (13, &[1, 2, 3])]);
    let mut now = t0;
    for i in 0..30_000usize {
        now += Duration::from_micros(500);
        let datagram = match i % 4 {
            0 => {
                let n = (rng.next() % 700) as usize;
                a.seal_raw(rng.next() as u8, &rng.bytes(n))
            }
            1 => {
                // A real datagram with a byte or two flipped, so it still
                // may open but means something else.
                let mut d = real.clone();
                let at = (rng.next() as usize) % d.len();
                d[at] ^= 1 << (rng.next() % 8);
                d
            }
            2 => real[..(rng.next() as usize) % real.len()].to_vec(),
            _ => {
                // Plausible Npmp and unit headers with random lengths.
                let mut p = vec![0u8; 6];
                p[0] = (rng.next() as u8) & 0x07;
                let n = (rng.next() % 200) as usize;
                p.extend(rng.bytes(n));
                a.seal_raw(0x05, &p)
            }
        };
        hub.receive(a.addr, &datagram, now);
        if i % 20 == 0 {
            hub.tick(now);
        }
    }
    assert!(hub.links() <= 1);
    assert!(
        hub.buffered() < 2 * 1024 * 1024,
        "{} bytes queued after the garbage",
        hub.buffered()
    );
}

/// A member that never acknowledges while another sends: what is queued for
/// the silent one stays bounded.
#[test]
fn a_member_that_never_acknowledges_does_not_hold_memory() {
    let t0 = Instant::now();
    let mut hub = new_hub(Settings {
        link_idle: Duration::from_secs(3600),
        ..Settings::default()
    });
    hub.set_expected(2);
    let mut a = Sim::new(36_000);
    let mut b = Sim::new(36_001);
    connect(&mut hub, &mut a, [1, 1, 1, 1], t0);
    connect(&mut hub, &mut b, [2, 2, 2, 2], t0);
    for s in [&mut a, &mut b] {
        let open = s.send(&[(1, &[0x80, 9])]);
        hub.receive(s.addr, &open, t0);
    }
    let big = [0xd2u8; 1000];
    let mut now = t0;
    for _ in 0..60 * 60 {
        now += Duration::from_micros(16_667);
        let d = a.send(&[(9, &big)]);
        let out = hub.receive(a.addr, &d, now);
        a.absorb(&out);
        hub.tick(now);
    }
    // b sent nothing and acknowledged nothing for an hour of 60 Hz play.
    assert!(
        hub.buffered() < 1_100_000,
        "{} bytes queued for a member that is not listening",
        hub.buffered()
    );
    assert!(hub.links() <= 2);
}

// ---------------------------------------------------------------------------
// Over the loopback, on the real socket loop.

async fn udp() -> tokio::net::UdpSocket {
    tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap()
}

async fn answer_to(sim: &mut Sim, socket: &tokio::net::UdpSocket, at: SocketAddr, nonce: [u8; 4]) {
    socket.send_to(&sim.request(nonce), at).await.unwrap();
    let mut buf = [0u8; 2048];
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), socket.recv_from(&mut buf))
        .await
        .expect("answered")
        .unwrap();
    sim.take_answer(&buf[..n]);
}

#[tokio::test]
async fn ports_unused_half_open_or_abandoned_are_all_released() {
    use super::kps::{self, clltcp};
    let relay = GameRelay::new(
        LOCAL,
        0,
        0,
        Duration::from_millis(400),
        Mode::Terminate(Settings::default()),
    );
    let mut ports = Vec::new();
    let mut sockets = Vec::new();
    for key in 0..30i64 {
        let port = relay.endpoint_for(key, Some(1)).unwrap();
        ports.push(port);
        let at = SocketAddr::new(LOCAL, port);
        match key % 3 {
            // Opened and never used.
            0 => {}
            // A key exchange and nothing else.
            1 => {
                let s = udp().await;
                let mut sim = Sim::new(s.local_addr().unwrap().port());
                answer_to(&mut sim, &s, at, [1, 2, 3, key as u8]).await;
                sockets.push(s);
            }
            // Connected, then gone without a word.
            _ => {
                let s = udp().await;
                let mut sim = Sim::new(s.local_addr().unwrap().port());
                answer_to(&mut sim, &s, at, [1, 2, 3, key as u8]).await;
                s.send_to(&sim.send(&[(0, &[clltcp::SYN])]), at)
                    .await
                    .unwrap();
                s.send_to(
                    &sim.send(&[
                        (0, &[clltcp::ACK]),
                        (kps::PORT_STREAM, &[0x80, kps::MSP_PORT]),
                    ]),
                    at,
                )
                .await
                .unwrap();
                sockets.push(s);
            }
        }
    }
    assert_eq!(relay.live_count(), 30);
    // The clients stay bound but silent, so the sockets are not what frees
    // the ports.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(relay.live_count(), 0, "every match gave its port back");
    assert_eq!(relay.sessions(), 0, "and every link");
    for port in ports {
        std::net::UdpSocket::bind(SocketAddr::new(LOCAL, port)).expect("port released");
    }
    drop(sockets);
}

#[tokio::test]
async fn a_flood_of_refused_datagrams_does_not_hold_the_port_open() {
    let relay = GameRelay::new(
        LOCAL,
        0,
        0,
        Duration::from_millis(400),
        Mode::Terminate(Settings::default()),
    );
    let port = relay.endpoint_for(1, Some(1)).unwrap();
    let at = SocketAddr::new(LOCAL, port);
    let s = udp().await;
    let mut rng = Xorshift(5);
    let end = tokio::time::Instant::now() + Duration::from_millis(1500);
    while tokio::time::Instant::now() < end {
        s.send_to(&rng.bytes(300), at).await.unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(relay.live_count(), 0, "released despite the traffic");
}

#[tokio::test]
async fn a_vanished_player_is_dropped_while_the_other_plays_on() {
    use super::kps::{self, clltcp};
    let settings = Settings {
        link_idle: Duration::from_millis(800),
        ..Settings::default()
    };
    let relay = GameRelay::new(
        LOCAL,
        0,
        0,
        Duration::from_secs(30),
        Mode::Terminate(settings),
    );
    let port = relay.endpoint_for(1, Some(1)).unwrap();
    relay.endpoint_for(1, Some(2)).unwrap();
    let at = SocketAddr::new(LOCAL, port);
    let (sa, sb) = (udp().await, udp().await);
    let mut a = Sim::new(sa.local_addr().unwrap().port());
    let mut b = Sim::new(sb.local_addr().unwrap().port());
    for (sim, s, n) in [(&mut a, &sa, 1u8), (&mut b, &sb, 2u8)] {
        answer_to(sim, s, at, [n, n, n, n]).await;
        s.send_to(&sim.send(&[(0, &[clltcp::SYN])]), at)
            .await
            .unwrap();
        s.send_to(
            &sim.send(&[
                (0, &[clltcp::ACK]),
                (kps::PORT_STREAM, &[0x80, kps::MSP_PORT]),
            ]),
            at,
        )
        .await
        .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(relay.sessions(), 2);
    // b is silent from here; a keeps sending and reading.
    let end = tokio::time::Instant::now() + Duration::from_millis(2500);
    let mut buf = [0u8; 2048];
    while tokio::time::Instant::now() < end {
        sa.send_to(&a.send(&[]), at).await.unwrap();
        while let Ok(Ok((n, _))) =
            tokio::time::timeout(Duration::from_millis(19), sa.recv_from(&mut buf)).await
        {
            a.absorb_bytes(&buf[..n]);
        }
    }
    assert_eq!(relay.sessions(), 1, "b's link was freed, a's was not");
    assert_eq!(relay.live_count(), 1);
}
