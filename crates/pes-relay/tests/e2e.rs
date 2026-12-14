//! Real tokio UDP sockets acting as a joiner and a host, driving a real
//! `Relay`.
//!
//! Each test uses its own slice of the port range so tests running in
//! parallel never contend over which one owns a given port.

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use pes_relay::{Expected, RateLimit, Relay, RelayError};
use tokio::net::UdpSocket;
use tokio::time::{sleep, timeout};

fn localhost() -> IpAddr {
    IpAddr::V4(Ipv4Addr::LOCALHOST)
}

async fn client() -> UdpSocket {
    UdpSocket::bind((localhost(), 0)).await.unwrap()
}

/// A generous but bounded wait, longer than anything a healthy forwarding
/// task should ever take on localhost.
const RECV_TIMEOUT: Duration = Duration::from_secs(10);

/// Wait until the relay has latched the joiner's address, which it does when
/// its forwarding task has read the first datagram. A fixed sleep here let
/// the next send race the latch on a loaded machine, and a datagram that
/// arrives before the other side is latched is dropped.
async fn joiner_latched(relay: &Relay, id: pes_relay::AllocationId) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let Some(stats) = relay.allocation_stats(id) else {
            panic!("the allocation was released before the joiner latched");
        };
        if stats.joiner_latched {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the joiner was never latched"
        );
        sleep(Duration::from_millis(5)).await;
    }
}

async fn recv(socket: &UdpSocket, buf: &mut [u8]) -> usize {
    timeout(RECV_TIMEOUT, socket.recv(buf))
        .await
        .expect("a datagram should have been forwarded")
        .unwrap()
}

#[tokio::test]
async fn each_side_latches_independently_to_the_first_address_it_sends_from() {
    let relay = Relay::new(localhost(), localhost(), 41500..=41510);
    let allocation = relay.allocate().await.unwrap();

    let before = relay.allocation_stats(allocation.id).unwrap();
    assert!(
        !before.joiner_latched,
        "nothing has been sent to the joiner socket yet"
    );
    assert!(
        !before.host_latched,
        "nothing has been sent to the host socket yet"
    );

    let joiner = client().await;
    joiner
        .send_to(b"x", allocation.joiner_endpoint)
        .await
        .unwrap();
    joiner_latched(&relay, allocation.id).await;
    let after_joiner = relay.allocation_stats(allocation.id).unwrap();
    assert!(
        after_joiner.joiner_latched,
        "the joiner's first datagram should latch its address"
    );
    assert!(
        !after_joiner.host_latched,
        "the host has still sent nothing"
    );

    let host = client().await;
    host.send_to(b"y", allocation.host_endpoint).await.unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !relay
        .allocation_stats(allocation.id)
        .is_some_and(|s| s.host_latched)
        && tokio::time::Instant::now() < deadline
    {
        sleep(Duration::from_millis(5)).await;
    }
    let after_host = relay.allocation_stats(allocation.id).unwrap();
    assert!(
        after_host.host_latched,
        "the host's first datagram should latch its address too"
    );
}

#[tokio::test]
async fn a_datagram_from_an_unlatched_source_is_dropped() {
    let relay = Relay::new(localhost(), localhost(), 41520..=41530);
    let allocation = relay.allocate().await.unwrap();

    let joiner = client().await;
    let host = client().await;
    let attacker = client().await;

    // The joiner's own first datagram arrives before the host has latched, so
    // there is nowhere to forward it. That is ordinary and is counted
    // separately, which is what lets the rejection count below mean one thing.
    joiner
        .send_to(b"joiner hello", allocation.joiner_endpoint)
        .await
        .unwrap();
    joiner_latched(&relay, allocation.id).await;

    // The host's first datagram latches the host side and is forwarded,
    // because the joiner is already latched.
    host.send_to(b"host hello", allocation.host_endpoint)
        .await
        .unwrap();
    let mut buf = [0u8; 64];
    let n = recv(&joiner, &mut buf).await;
    assert_eq!(&buf[..n], b"host hello");

    // Now both sides are latched, so this one is genuinely forwarded.
    joiner
        .send_to(b"joiner again", allocation.joiner_endpoint)
        .await
        .unwrap();
    let n = recv(&host, &mut buf).await;
    assert_eq!(&buf[..n], b"joiner again");

    // A different socket sending to the joiner's address is not the joiner.
    attacker
        .send_to(b"forged", allocation.joiner_endpoint)
        .await
        .unwrap();
    let got = timeout(Duration::from_millis(300), host.recv(&mut buf)).await;
    assert!(got.is_err(), "a forged datagram must never reach the host");

    let stats = relay.allocation_stats(allocation.id).unwrap();
    assert_eq!(
        stats.datagrams_rejected, 1,
        "exactly the forged datagram, and nothing a healthy match produces",
    );
    assert_eq!(
        stats.datagrams_unroutable, 1,
        "the joiner's own first datagram, which had nowhere to go yet",
    );
}

/// The counter an operator watches has to stay at zero when nothing is wrong,
/// or it says nothing when something is.
#[tokio::test]
async fn a_healthy_match_never_rejects_a_datagram() {
    let relay = Relay::new(localhost(), localhost(), 41600..=41610);
    let allocation = relay.allocate().await.unwrap();
    let joiner = client().await;
    let host = client().await;
    let mut buf = [0u8; 64];

    joiner
        .send_to(b"hello", allocation.joiner_endpoint)
        .await
        .unwrap();
    joiner_latched(&relay, allocation.id).await;
    host.send_to(b"hello back", allocation.host_endpoint)
        .await
        .unwrap();
    recv(&joiner, &mut buf).await;
    for _ in 0..5 {
        joiner
            .send_to(b"tick", allocation.joiner_endpoint)
            .await
            .unwrap();
        recv(&host, &mut buf).await;
        host.send_to(b"tock", allocation.host_endpoint)
            .await
            .unwrap();
        recv(&joiner, &mut buf).await;
    }

    let stats = relay.allocation_stats(allocation.id).unwrap();
    assert_eq!(
        stats.datagrams_rejected, 0,
        "nothing here is a hijack attempt"
    );
    assert!(
        stats.datagrams_unroutable <= 1,
        "only the opening datagram, if that"
    );
}

#[tokio::test]
async fn bytes_forwarded_in_both_directions_arrive_intact() {
    let relay = Relay::new(localhost(), localhost(), 41540..=41560);
    let allocation = relay.allocate().await.unwrap();

    let joiner = client().await;
    let host = client().await;
    let mut buf = [0u8; DATAGRAM_BUF];

    // Latch both sides. The joiner's first datagram is dropped (the host has
    // not latched yet); the host's first datagram is forwarded once it does.
    joiner
        .send_to(b"hi", allocation.joiner_endpoint)
        .await
        .unwrap();
    joiner_latched(&relay, allocation.id).await;
    host.send_to(b"hi", allocation.host_endpoint).await.unwrap();
    let n = recv(&joiner, &mut buf).await;
    assert_eq!(&buf[..n], b"hi");

    let joiner_to_host = vec![0x7Au8; 900];
    let host_to_joiner = vec![0x3Bu8; 1200];

    joiner
        .send_to(&joiner_to_host, allocation.joiner_endpoint)
        .await
        .unwrap();
    let n = recv(&host, &mut buf).await;
    assert_eq!(
        &buf[..n],
        &joiner_to_host[..],
        "the host must receive exactly what the joiner sent"
    );

    host.send_to(&host_to_joiner, allocation.host_endpoint)
        .await
        .unwrap();
    let n = recv(&joiner, &mut buf).await;
    assert_eq!(
        &buf[..n],
        &host_to_joiner[..],
        "the joiner must receive exactly what the host sent"
    );

    let stats = relay.allocation_stats(allocation.id).unwrap();
    assert_eq!(stats.bytes_joiner_to_host, 900);
    assert_eq!(
        stats.bytes_host_to_joiner,
        2 + 1200,
        "the latching \"hi\" counts as forwarded too"
    );
    assert_eq!(
        stats.datagrams_unroutable, 1,
        "only the joiner's pre-latch first datagram"
    );
    assert_eq!(
        stats.datagrams_rejected, 0,
        "nothing here came from a wrong source"
    );
}

const DATAGRAM_BUF: usize = 2048;

#[tokio::test]
async fn port_exhaustion_is_a_named_error() {
    // Exactly two ports: precisely enough for one allocation's pair.
    let relay = Relay::new(localhost(), localhost(), 41570..=41571);
    assert!(
        relay.allocate().await.is_ok(),
        "the only allocation this range supports should succeed"
    );

    let second = relay.allocate().await;
    assert!(
        matches!(second, Err(RelayError::PortsExhausted)),
        "no ports remain, so this must fail, not panic: got {second:?}",
    );
}

#[tokio::test]
async fn a_released_allocations_ports_become_reusable() {
    let relay = Relay::new(localhost(), localhost(), 41580..=41581);
    let first = relay.allocate().await.unwrap();
    assert!(matches!(
        relay.allocate().await,
        Err(RelayError::PortsExhausted)
    ));

    relay.release(first.id).await;

    let second = relay.allocate().await;
    assert!(
        second.is_ok(),
        "the released allocation's two ports should be free again"
    );
    assert!(
        relay.allocation_stats(first.id).is_none(),
        "the old id must not resolve to the new allocation or anything else",
    );
}

#[tokio::test]
async fn allocating_beyond_the_configured_cap_is_a_named_error() {
    let relay = Relay::new(localhost(), localhost(), 41590..=41650).with_max_allocations(1);
    assert!(relay.allocate().await.is_ok());

    let second = relay.allocate().await;
    assert!(
        matches!(second, Err(RelayError::AllocationsFull(1))),
        "got {second:?}"
    );
}

#[tokio::test]
async fn an_idle_allocation_is_released_automatically() {
    let relay = Relay::new(localhost(), localhost(), 41660..=41670)
        .with_idle_timeout(Duration::from_millis(120));
    let allocation = relay.allocate().await.unwrap();
    assert!(relay.allocation_stats(allocation.id).is_some());

    sleep(Duration::from_millis(500)).await;

    assert!(
        relay.allocation_stats(allocation.id).is_none(),
        "an allocation with no traffic for longer than the idle timeout should be released",
    );
}

#[tokio::test]
async fn a_match_with_traffic_is_not_released_as_idle() {
    // An idle window long enough that a stall of the test task on a loaded
    // machine cannot by itself outlast it.
    let relay = Relay::new(localhost(), localhost(), 41700..=41710)
        .with_idle_timeout(Duration::from_secs(3));
    let allocation = relay.allocate().await.unwrap();
    let joiner = client().await;
    let host = client().await;
    let mut buf = [0u8; 64];

    joiner
        .send_to(b"hello", allocation.joiner_endpoint)
        .await
        .unwrap();
    joiner_latched(&relay, allocation.id).await;

    // Keep exchanging well inside the idle window, for longer than the window
    // itself, so a release here would prove the window is not being reset.
    for _ in 0..20 {
        host.send_to(b"tock", allocation.host_endpoint)
            .await
            .unwrap();
        recv(&joiner, &mut buf).await;
        joiner
            .send_to(b"tick", allocation.joiner_endpoint)
            .await
            .unwrap();
        recv(&host, &mut buf).await;
        sleep(Duration::from_millis(200)).await;
    }

    assert!(
        relay.allocation_stats(allocation.id).is_some(),
        "steady traffic should keep resetting the idle clock",
    );
}

/// Traffic that goes nowhere is traffic anyone can send, so it must not be
/// what keeps a pair's ports open.
#[tokio::test]
async fn one_sided_traffic_does_not_keep_a_pair_alive() {
    let relay = Relay::new(localhost(), localhost(), 41720..=41730)
        .with_idle_timeout(Duration::from_millis(150));
    let allocation = relay.allocate().await.unwrap();
    let joiner = client().await;

    for _ in 0..10 {
        joiner
            .send_to(b"keepalive", allocation.joiner_endpoint)
            .await
            .unwrap();
        sleep(Duration::from_millis(50)).await;
    }

    assert!(
        relay.allocation_stats(allocation.id).is_none(),
        "a side with nobody to forward to should not reset the idle clock",
    );
}

#[tokio::test]
async fn a_busy_pair_is_released_at_its_maximum_lifetime() {
    // Long enough that the first exchange is over before it ends, even when
    // the test task stalls; at 200 ms a loaded machine released the
    // allocation before the joiner's first datagram was read.
    let lifetime = Duration::from_secs(2);
    let relay = Relay::new(localhost(), localhost(), 41740..=41750).with_max_lifetime(lifetime);
    let started = tokio::time::Instant::now();
    let allocation = relay.allocate().await.unwrap();
    let joiner = client().await;
    let host = client().await;
    let mut buf = [0u8; 64];

    joiner
        .send_to(b"hello", allocation.joiner_endpoint)
        .await
        .unwrap();
    joiner_latched(&relay, allocation.id).await;
    host.send_to(b"hello", allocation.host_endpoint)
        .await
        .unwrap();
    recv(&joiner, &mut buf).await;

    // Busy until it is released, which must be at its lifetime and not
    // before; traffic keeps resetting the idle clock throughout.
    let deadline = started + lifetime + Duration::from_secs(10);
    while relay.allocation_stats(allocation.id).is_some() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "forwarded traffic resets the idle clock, and the lifetime is what it cannot reset",
        );
        let _ = joiner.send_to(b"tick", allocation.joiner_endpoint).await;
        let _ = host.send_to(b"tock", allocation.host_endpoint).await;
        sleep(Duration::from_millis(40)).await;
    }
    assert!(
        started.elapsed() >= lifetime,
        "released before its maximum lifetime",
    );
}

#[tokio::test]
async fn a_side_with_an_expected_address_accepts_nobody_else() {
    let relay = Relay::new(localhost(), localhost(), 41760..=41770);
    let allocation = relay
        .allocate_expecting(Expected {
            joiner: Some(localhost()),
            host: Some(localhost()),
        })
        .await
        .unwrap();

    // The whole of 127.0.0.0/8 is loopback on Linux, so this is a different
    // source address on the same machine.
    let stranger = UdpSocket::bind((Ipv4Addr::new(127, 0, 0, 2), 0))
        .await
        .unwrap();
    stranger
        .send_to(b"claim", allocation.joiner_endpoint)
        .await
        .unwrap();
    stranger
        .send_to(b"claim", allocation.host_endpoint)
        .await
        .unwrap();
    sleep(Duration::from_millis(50)).await;

    let stats = relay.allocation_stats(allocation.id).unwrap();
    assert!(
        !stats.joiner_latched && !stats.host_latched,
        "the stranger's datagrams arrived first"
    );
    assert_eq!(stats.datagrams_rejected, 2);

    let joiner = client().await;
    let host = client().await;
    let mut buf = [0u8; 64];
    joiner
        .send_to(b"hello", allocation.joiner_endpoint)
        .await
        .unwrap();
    joiner_latched(&relay, allocation.id).await;
    host.send_to(b"hello back", allocation.host_endpoint)
        .await
        .unwrap();
    let n = recv(&joiner, &mut buf).await;
    assert_eq!(
        &buf[..n],
        b"hello back",
        "the expected players still latch after the stranger"
    );
}

#[tokio::test]
async fn a_direction_over_its_rate_limit_is_dropped_and_counted() {
    let relay = Relay::new(localhost(), localhost(), 41780..=41790).with_rate_limit(RateLimit {
        packets_per_sec: 5,
        bytes_per_sec: 1_000_000,
    });
    let allocation = relay.allocate().await.unwrap();
    let joiner = client().await;
    let host = client().await;
    let mut buf = [0u8; 64];

    joiner
        .send_to(b"hello", allocation.joiner_endpoint)
        .await
        .unwrap();
    joiner_latched(&relay, allocation.id).await;
    host.send_to(b"hello", allocation.host_endpoint)
        .await
        .unwrap();
    recv(&joiner, &mut buf).await;

    for _ in 0..40 {
        joiner
            .send_to(b"flood", allocation.joiner_endpoint)
            .await
            .unwrap();
    }
    let mut delivered = 0;
    while timeout(Duration::from_millis(200), host.recv(&mut buf))
        .await
        .is_ok()
    {
        delivered += 1;
    }

    assert!(
        delivered <= 7,
        "a burst of one second's allowance and a little refill, got {delivered}"
    );
    assert!(delivered >= 1, "the allowance still carries something");
    let stats = relay.allocation_stats(allocation.id).unwrap();
    assert_eq!(stats.datagrams_limited, 40 - delivered);
    assert_eq!(
        stats.datagrams_rejected, 0,
        "a player over the limit is not a stranger"
    );
}

/// A stutter on the sender's side (a stalled frame, a Wi-Fi hiccup) delivers a
/// second or two of backed-up datagrams at once. The default limit allows a
/// burst of one second's allowance (300 packets), which is several times what
/// a game of this era sends in two seconds, so none of such a burst is dropped.
/// The figures are CHOSEN, not measured; there is no capture of match traffic.
#[tokio::test]
async fn a_stutter_burst_under_the_default_limit_loses_nothing() {
    let relay = Relay::new(localhost(), localhost(), 41830..=41840);
    let allocation = relay.allocate().await.unwrap();
    let joiner = client().await;
    let host = client().await;
    let mut buf = [0u8; 64];

    joiner
        .send_to(b"hello", allocation.joiner_endpoint)
        .await
        .unwrap();
    joiner_latched(&relay, allocation.id).await;
    host.send_to(b"hello", allocation.host_endpoint)
        .await
        .unwrap();
    recv(&joiner, &mut buf).await;

    // Two seconds of a 60-per-second sender, arriving together.
    for _ in 0..120 {
        joiner
            .send_to(b"tick", allocation.joiner_endpoint)
            .await
            .unwrap();
    }
    let mut delivered = 0;
    while timeout(Duration::from_millis(300), host.recv(&mut buf))
        .await
        .is_ok()
    {
        delivered += 1;
    }
    assert!(delivered >= 119, "delivered {delivered} of 120");
    let stats = relay.allocation_stats(allocation.id).unwrap();
    assert_eq!(stats.datagrams_limited, 0);
}

/// Sequential ports would tell anyone who saw one allocation where the next
/// one is.
#[tokio::test]
async fn ports_are_not_handed_out_in_order() {
    let relay = Relay::new(localhost(), localhost(), 42000..=42999);
    let mut ports = Vec::new();
    for _ in 0..5 {
        let allocation = relay.allocate().await.unwrap();
        ports.push(allocation.joiner_endpoint.port());
        ports.push(allocation.host_endpoint.port());
    }
    assert!(
        ports.windows(2).any(|w| w[1] != w[0].wrapping_add(1)),
        "ten ports drawn from a thousand came out consecutive: {ports:?}",
    );
}

#[tokio::test]
async fn allocated_endpoints_use_the_advertise_address_not_the_bind_address() {
    let bind_ip = localhost();
    let advertise_ip = IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2));
    let relay = Relay::new(bind_ip, advertise_ip, 41680..=41690);

    let allocation = relay.allocate().await.unwrap();
    assert_eq!(allocation.joiner_endpoint.ip(), advertise_ip);
    assert_eq!(allocation.host_endpoint.ip(), advertise_ip);
}

async fn got(socket: &UdpSocket) -> Vec<u8> {
    let mut buf = [0u8; 64];
    let n = recv(socket, &mut buf).await;
    buf[..n].to_vec()
}

/// A player whose game restarts comes back from the same address on a new
/// socket. Once the latched socket has been quiet long enough, a side with an
/// expected address takes the new one; before that, and on a side without an
/// expected address, the new socket is dropped as any stranger would be.
#[tokio::test]
async fn an_expected_side_relatches_to_a_new_socket_once_the_old_one_goes_quiet() {
    let quiet = Duration::from_millis(300);
    let relay = Relay::new(localhost(), localhost(), 41800..=41810).with_relatch_after(quiet);
    let expected = Expected {
        joiner: Some(localhost()),
        host: Some(localhost()),
    };
    let allocation = relay.allocate_expecting(expected).await.unwrap();

    let host = client().await;
    let first_joiner = client().await;
    first_joiner
        .send_to(b"j1", allocation.joiner_endpoint)
        .await
        .unwrap();
    host.send_to(b"h1", allocation.host_endpoint).await.unwrap();
    assert_eq!(got(&first_joiner).await, b"h1");
    first_joiner
        .send_to(b"j2", allocation.joiner_endpoint)
        .await
        .unwrap();
    assert_eq!(got(&host).await, b"j2");
    drop(first_joiner);

    // The restarted game, straight away: the old socket was heard too recently.
    let restarted = client().await;
    restarted
        .send_to(b"early", allocation.joiner_endpoint)
        .await
        .unwrap();
    sleep(Duration::from_millis(50)).await;
    assert_eq!(
        relay
            .allocation_stats(allocation.id)
            .unwrap()
            .datagrams_rejected,
        1
    );

    sleep(quiet).await;
    restarted
        .send_to(b"back", allocation.joiner_endpoint)
        .await
        .unwrap();
    assert_eq!(
        got(&host).await,
        b"back",
        "the new socket took the joiner's side"
    );
    host.send_to(b"h2", allocation.host_endpoint).await.unwrap();
    assert_eq!(
        got(&restarted).await,
        b"h2",
        "and the host's datagrams reach it"
    );
    assert_eq!(
        relay
            .allocation_stats(allocation.id)
            .unwrap()
            .datagrams_rejected,
        1
    );
}

#[tokio::test]
async fn a_side_with_no_expected_address_never_relatches() {
    let quiet = Duration::from_millis(100);
    let relay = Relay::new(localhost(), localhost(), 41820..=41830).with_relatch_after(quiet);
    let allocation = relay.allocate().await.unwrap();

    let host = client().await;
    let joiner = client().await;
    joiner
        .send_to(b"j1", allocation.joiner_endpoint)
        .await
        .unwrap();
    host.send_to(b"h1", allocation.host_endpoint).await.unwrap();
    assert_eq!(got(&joiner).await, b"h1");

    sleep(quiet * 3).await;
    let other = client().await;
    other
        .send_to(b"takeover", allocation.joiner_endpoint)
        .await
        .unwrap();
    sleep(Duration::from_millis(50)).await;
    assert_eq!(
        relay
            .allocation_stats(allocation.id)
            .unwrap()
            .datagrams_rejected,
        1
    );
    host.send_to(b"h2", allocation.host_endpoint).await.unwrap();
    assert_eq!(got(&joiner).await, b"h2", "the first joiner keeps its side");
}

/// Drive one pair through the same traffic and return what each end received
/// and the pair's counters, so batched and one-at-a-time forwarding can be
/// compared.
async fn scripted(
    batch: usize,
    ports: std::ops::RangeInclusive<u16>,
) -> (Vec<u32>, Vec<u32>, pes_relay::AllocationStats) {
    let relay = Relay::new(localhost(), localhost(), ports).with_batch(batch);
    let allocation = relay.allocate().await.unwrap();
    let (joiner, host, stranger) = (client().await, client().await, client().await);

    // The joiner speaks first, so its first datagram has nowhere to go.
    joiner
        .send_to(&0u32.to_be_bytes(), allocation.joiner_endpoint)
        .await
        .unwrap();
    host.send_to(&0u32.to_be_bytes(), allocation.host_endpoint)
        .await
        .unwrap();
    sleep(Duration::from_millis(100)).await;

    // A burst far larger than one batch, sent without yielding between sends.
    for n in 1..=200u32 {
        joiner
            .send_to(&n.to_be_bytes(), allocation.joiner_endpoint)
            .await
            .unwrap();
    }
    for n in 1..=50u32 {
        host.send_to(&n.to_be_bytes(), allocation.host_endpoint)
            .await
            .unwrap();
    }
    for n in 0..5u32 {
        stranger
            .send_to(&n.to_be_bytes(), allocation.joiner_endpoint)
            .await
            .unwrap();
    }

    let mut at_host = Vec::new();
    let mut at_joiner = Vec::new();
    let mut buf = [0u8; 16];
    while at_host.len() < 200 {
        let n = recv(&host, &mut buf).await;
        at_host.push(u32::from_be_bytes(buf[..n].try_into().unwrap()));
    }
    while at_joiner.len() < 51 {
        let n = recv(&joiner, &mut buf).await;
        at_joiner.push(u32::from_be_bytes(buf[..n].try_into().unwrap()));
    }
    sleep(Duration::from_millis(100)).await;
    let stats = relay.allocation_stats(allocation.id).unwrap();
    (at_host, at_joiner, stats)
}

#[tokio::test]
async fn batched_forwarding_delivers_the_same_datagrams_in_order_with_the_same_counters() {
    let (host_one, joiner_one, one) = scripted(1, 41700..=41705).await;
    let (host_many, joiner_many, many) = scripted(16, 41710..=41715).await;

    let expect_host: Vec<u32> = (1..=200).collect();
    // The host's opening datagram reaches the joiner too.
    let expect_joiner: Vec<u32> = (0..=50).collect();
    assert_eq!(host_one, expect_host);
    assert_eq!(joiner_one, expect_joiner);
    assert_eq!(host_many, expect_host, "in order, none lost");
    assert_eq!(joiner_many, expect_joiner);
    assert_eq!(many, one, "bytes, rejected, unroutable and limited agree");
    assert_eq!(many.datagrams_rejected, 5, "the stranger's five");
    assert_eq!(many.datagrams_unroutable, 1, "the joiner's first");
}
