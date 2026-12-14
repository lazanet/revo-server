//! The per-socket receive loop: latch, then relay.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;

use crate::allocation::{AllocationState, Side};

/// Largest datagram this will read.
///
/// This game's traffic is ordinary MTU-sized UDP, nowhere near this. The
/// buffer is sized to make truncation a non-issue rather than to match any
/// observed maximum payload.
pub(crate) const DATAGRAM_BUFFER: usize = 2048;

/// The checks one datagram passes before it is forwarded: whose it is, where
/// it goes, and whether the pair may carry it. `None` drops it, with the
/// matching counter already bumped.
fn route(
    state: &AllocationState,
    side: Side,
    from: std::net::SocketAddr,
    len: usize,
    now: Instant,
) -> Option<std::net::SocketAddr> {
    if !state.latch(side, from, now) {
        // Somebody who is not the player this side belongs to, or a pair
        // nobody has been given yet. The one counter worth alerting on;
        // see `AllocationStats`.
        state.record_rejected();
        return None;
    }

    let Some(dest) = state.peer_latch_addr(side) else {
        // The other side has not sent anything yet, so there is nowhere to
        // put this. Ordinary at the start of a match, since one player
        // always sends first, which is why it is counted separately from a
        // wrong source.
        state.record_unroutable();
        return None;
    };

    state.admit(side, len, now).then_some(dest)
}

/// Read from `recv` until the task is aborted, latching its source and
/// forwarding accepted datagrams out of `send` to whatever address the other
/// socket of the pair has latched.
///
/// `batch` above 1 reads and writes up to that many datagrams per system call
/// where the platform has `recvmmsg` (Linux); the counters and the order of
/// checks are the same either way, which a test compares.
///
/// Ends only through [`AllocationState::shutdown`]. A receive error does not
/// end it: see [`receive_failed`].
///
/// The payload is never inspected beyond its length - see the crate docs for
/// why that is deliberate.
pub(crate) async fn run(
    recv: Arc<UdpSocket>,
    send: Arc<UdpSocket>,
    side: Side,
    state: Arc<AllocationState>,
    batch: usize,
) {
    #[cfg(target_os = "linux")]
    if batch > 1 {
        // Returns only when the kernel has no `recvmmsg` for this process (a
        // seccomp filter, for one), which leaves the per-datagram loop.
        run_batched(&recv, &send, side, &state, batch).await;
    }
    #[cfg(not(target_os = "linux"))]
    let _ = batch;
    run_single(&recv, &send, side, &state).await;
}

async fn run_single(recv: &UdpSocket, send: &UdpSocket, side: Side, state: &AllocationState) {
    let mut buf = [0u8; DATAGRAM_BUFFER];
    let mut failures = 0u32;
    loop {
        let (n, from) = match recv.recv_from(&mut buf).await {
            Ok(v) => v,
            Err(error) => {
                failures = failures.saturating_add(1);
                receive_failed(&error, failures, state.joiner_port, state.host_port).await;
                continue;
            }
        };
        failures = 0;

        let now = Instant::now();
        let Some(dest) = route(state, side, from, n, now) else {
            continue;
        };

        match send.send_to(&buf[..n], dest).await {
            Ok(_) => {
                state.record_forward(side, n as u64);
                state.touch(now);
            }
            // A send failure on a connectionless socket says nothing about
            // the next datagram, so it is not fatal. Same reasoning as
            // pes-stun's listener.
            Err(error) => tracing::debug!(%dest, %error, "relay forward failed"),
        }
    }
}

#[cfg(target_os = "linux")]
async fn run_batched(
    recv: &UdpSocket,
    send: &UdpSocket,
    side: Side,
    state: &AllocationState,
    batch: usize,
) {
    use crate::batch::{RecvBatch, SendBatch};

    let mut rx = RecvBatch::new(batch, DATAGRAM_BUFFER);
    let mut tx = SendBatch::new(batch, DATAGRAM_BUFFER);
    let mut sizes: Vec<usize> = Vec::with_capacity(batch);
    let mut failures = 0u32;
    loop {
        let got = match rx.recv(recv).await {
            Ok(n) => n,
            Err(error) if error.raw_os_error() == Some(libc::ENOSYS) => {
                tracing::warn!("recvmmsg is not available; forwarding one datagram at a time");
                return;
            }
            Err(error) => {
                failures = failures.saturating_add(1);
                receive_failed(&error, failures, state.joiner_port, state.host_port).await;
                continue;
            }
        };
        failures = 0;

        // One clock reading for the batch: its datagrams arrived together.
        let now = Instant::now();
        tx.clear();
        sizes.clear();
        for i in 0..got {
            let (data, from) = rx.datagram(i);
            let Some(from) = from else {
                state.record_rejected();
                continue;
            };
            if let Some(dest) = route(state, side, from, data.len(), now) {
                if tx.push(data, dest) {
                    sizes.push(data.len());
                }
            }
        }
        if tx.is_empty() {
            continue;
        }

        match tx.flush(send).await {
            Ok(results) => {
                for (result, n) in results.iter().zip(&sizes) {
                    match result {
                        Ok(()) => {
                            state.record_forward(side, *n as u64);
                            state.touch(now);
                        }
                        // As in the single path: one refused datagram says
                        // nothing about the next.
                        Err(error) => tracing::debug!(%error, "relay forward failed"),
                    }
                }
            }
            Err(error) => tracing::debug!(%error, "relay forward failed"),
        }
    }
}

/// Report a failed receive and wait before the next one.
///
/// A UDP socket's receive error almost never means the socket is finished.
/// The common one is an ICMP unreachable from an earlier send, reported on the
/// next receive (Windows always does this; Linux does for a connected socket).
/// It says only that one peer went away, and ending the loop on it would stop
/// the whole pair with nobody told. So the loop carries on after every error.
async fn receive_failed(error: &std::io::Error, failures: u32, joiner_port: u16, host_port: u16) {
    let delay = retry_delay(error.kind(), failures);
    if delay.is_zero() {
        tracing::debug!(joiner_port, host_port, %error, "relay receive interrupted");
    } else {
        // Every doubling, so a socket failing every call is visible in the log
        // without filling it.
        if failures.is_power_of_two() {
            tracing::warn!(joiner_port, host_port, %error, failures, "relay receive failed");
        }
        tokio::time::sleep(delay).await;
    }
}

/// How long to wait after the `failures`th receive error in a row.
///
/// None for the kinds that report something about an earlier datagram, since
/// the next receive is unaffected. Any other kind might recur on every call, so
/// it is backed off, doubling from 20ms to a ceiling of 640ms: short enough
/// that a transient fault costs a match little, long enough not to spin.
pub(crate) fn retry_delay(kind: std::io::ErrorKind, failures: u32) -> Duration {
    use std::io::ErrorKind;
    match kind {
        ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused | ErrorKind::Interrupted => {
            Duration::ZERO
        }
        _ => Duration::from_millis(10u64 << failures.clamp(1, 6)),
    }
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;
    use std::time::Duration;

    use super::retry_delay;

    #[test]
    fn a_peer_going_away_does_not_slow_the_next_receive() {
        for kind in [
            ErrorKind::ConnectionReset,
            ErrorKind::ConnectionRefused,
            ErrorKind::Interrupted,
        ] {
            assert_eq!(retry_delay(kind, 1), Duration::ZERO, "{kind:?}");
            assert_eq!(retry_delay(kind, 50), Duration::ZERO, "{kind:?}");
        }
    }

    #[test]
    fn a_repeating_error_backs_off_to_a_ceiling() {
        let delays: Vec<Duration> = (1..=10).map(|n| retry_delay(ErrorKind::Other, n)).collect();
        assert!(
            delays[0] > Duration::ZERO,
            "a failure that may recur must not spin"
        );
        assert!(delays.windows(2).all(|w| w[0] <= w[1]));
        assert_eq!(*delays.last().unwrap(), Duration::from_millis(640));
        assert_eq!(
            retry_delay(ErrorKind::Other, u32::MAX),
            Duration::from_millis(640)
        );
    }
}
