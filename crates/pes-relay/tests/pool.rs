//! The pool that lets a synchronous caller have an allocation.
//!
//! The domain layer decides a match needs relaying and does no I/O, while
//! binding sockets is I/O. These check the seam between the two: taking is
//! non-blocking, running dry is visible, and nothing handed out is second-hand.

use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

use pes_relay::{Expected, Relay, RelayPool};
use tokio::net::UdpSocket;

fn localhost() -> IpAddr {
    IpAddr::V4(Ipv4Addr::LOCALHOST)
}

/// Wait until the pool has filled, or give up.
async fn wait_for_ready(pool: &mut RelayPool) -> Option<pes_relay::Allocation> {
    for _ in 0..50 {
        if let Some(a) = pool.take() {
            return Some(a);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    None
}

/// The property the whole module exists for: a caller with no `await` available
/// can still get an allocation.
#[tokio::test]
async fn taking_an_allocation_does_not_block() {
    let mut pool = RelayPool::start(Relay::new(localhost(), localhost(), 43000..=43040), 4);
    let allocation = wait_for_ready(&mut pool).await.expect("the pool fills");

    // The two endpoints a joiner and a host are told about, ready to use.
    assert_ne!(allocation.joiner_endpoint, allocation.host_endpoint);
    assert_eq!(allocation.joiner_endpoint.ip(), localhost());
    assert_eq!(pool.stats().taken, 1);
}

/// Every allocation is freshly bound, because a reused pair still holds the
/// previous match's latched addresses.
#[tokio::test]
async fn no_two_takers_get_the_same_ports() {
    let mut pool = RelayPool::start(Relay::new(localhost(), localhost(), 43100..=43140), 4);
    let first = wait_for_ready(&mut pool).await.expect("fills");
    let second = wait_for_ready(&mut pool).await.expect("fills again");
    assert_ne!(first.id, second.id);
    for a in [first.joiner_endpoint, first.host_endpoint] {
        for b in [second.joiner_endpoint, second.host_endpoint] {
            assert_ne!(
                a, b,
                "a second-hand pair would carry the old match's latches"
            );
        }
    }
}

/// Running dry is a defined outcome, not an error, and it is counted so an
/// operator can see it happening.
#[tokio::test]
async fn running_dry_is_visible_rather_than_silent() {
    // A range with room for one pair, so the second take finds nothing.
    let mut pool = RelayPool::start(Relay::new(localhost(), localhost(), 43200..=43201), 4);
    let _first = wait_for_ready(&mut pool).await.expect("one fits");

    assert!(pool.take().is_none(), "the range holds one pair");
    assert!(pool.stats().exhausted >= 1, "and the caller can tell");
}

/// A pool asked before its background task has bound anything says so rather
/// than waiting, which is the same path as running dry later.
#[tokio::test]
async fn a_pool_asked_immediately_answers_immediately() {
    let mut pool = RelayPool::start(Relay::new(localhost(), localhost(), 43300..=43340), 4);
    // No await between start and take, so nothing can have been bound yet.
    assert!(pool.take().is_none());
    assert_eq!(pool.stats().exhausted, 1);
    assert_eq!(pool.stats().taken, 0);
}

/// Releasing frees the ports, and the background task binds fresh ones, so a
/// long-running deployment does not run out.
#[tokio::test]
async fn releasing_returns_capacity_to_the_pool() {
    // Two pairs' worth of ports, so exhaustion is reachable and recovery visible.
    let mut pool = RelayPool::start(Relay::new(localhost(), localhost(), 43400..=43403), 2);
    let first = wait_for_ready(&mut pool).await.expect("fills");
    let second = wait_for_ready(&mut pool).await.expect("fills");
    assert!(pool.take().is_none(), "both pairs are out");

    pool.release(first.id);
    pool.release(second.id);

    assert!(
        wait_for_ready(&mut pool).await.is_some(),
        "released ports come back as freshly bound allocations",
    );
}

/// Wait until the pool's background task has bound `n` pairs.
async fn wait_for_bound(pool: &RelayPool, n: usize) {
    for _ in 0..100 {
        if pool.relay().stats().allocations_live >= n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the pool never bound {n} pairs");
}

/// A waiting pair belongs to nobody yet. If the first datagram could latch
/// it, one datagram at every port in the range would claim every pair before
/// any player was told about them.
#[tokio::test]
async fn spraying_the_range_claims_nothing_in_the_pool() {
    let mut pool = RelayPool::start(Relay::new(localhost(), localhost(), 43500..=43507), 4);
    wait_for_bound(&pool, 4).await;

    let attacker = UdpSocket::bind((localhost(), 0)).await.unwrap();
    for port in 43500..=43507u16 {
        attacker
            .send_to(b"mine", (localhost(), port))
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(50)).await;

    let allocation = pool.take().expect("a pair is waiting");
    let stats = pool.relay().allocation_stats(allocation.id).unwrap();
    assert!(
        !stats.joiner_latched && !stats.host_latched,
        "the spray latched a waiting pair"
    );
    assert_eq!(
        stats.datagrams_rejected, 2,
        "one sprayed datagram at each of its ports"
    );
    assert!(stats.assigned);

    let joiner = UdpSocket::bind((localhost(), 0)).await.unwrap();
    joiner
        .send_to(b"hello", allocation.joiner_endpoint)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        pool.relay()
            .allocation_stats(allocation.id)
            .unwrap()
            .joiner_latched
    );
}

/// A waiting pair has had no traffic because nobody has it yet. Sweeping it
/// as idle would leave the pool handing out pairs whose ports are gone.
#[tokio::test]
async fn a_waiting_pair_outlives_the_idle_timeout() {
    let relay = Relay::new(localhost(), localhost(), 43600..=43640)
        .with_idle_timeout(Duration::from_millis(40));
    let mut pool = RelayPool::start(relay, 2);
    wait_for_bound(&pool, 2).await;

    tokio::time::sleep(Duration::from_millis(300)).await;

    assert_eq!(
        pool.relay().stats().allocations_live,
        2,
        "the sweep released a waiting pair"
    );
    let allocation = pool
        .take()
        .expect("the waiting pairs are still there to take");
    assert!(
        pool.relay().allocation_stats(allocation.id).is_some(),
        "and what was taken is live"
    );

    // Once taken, the idle clock runs.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(pool.relay().allocation_stats(allocation.id).is_none());
}

#[tokio::test]
async fn a_pair_taken_with_expected_addresses_rejects_anyone_else() {
    let mut pool = RelayPool::start(Relay::new(localhost(), localhost(), 43700..=43740), 2);
    wait_for_bound(&pool, 1).await;
    let expected = Expected {
        joiner: Some(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 3))),
        host: None,
    };
    let allocation = pool.take_expecting(expected).expect("a pair is waiting");

    let stranger = UdpSocket::bind((localhost(), 0)).await.unwrap();
    stranger
        .send_to(b"claim", allocation.joiner_endpoint)
        .await
        .unwrap();
    let joiner = UdpSocket::bind((Ipv4Addr::new(127, 0, 0, 3), 0))
        .await
        .unwrap();
    joiner
        .send_to(b"hello", allocation.joiner_endpoint)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;

    let stats = pool.relay().allocation_stats(allocation.id).unwrap();
    assert_eq!(
        stats.datagrams_rejected, 1,
        "the stranger, although it sent first"
    );
    assert!(stats.joiner_latched, "the expected joiner");
}
