//! State shared by the two forwarding tasks of one allocation.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tokio::task::JoinHandle;

/// Which socket a forwarding task reads from.
///
/// `Joiner` reads the socket the joiner was told about and writes to the
/// host's socket; `Host` is the mirror image. Named after the party, since
/// that is what the two tasks actually differ on - everything else about
/// them is identical.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Joiner,
    Host,
}

/// Identifies one relayed pair to [`Relay::release`](crate::Relay::release) and
/// [`Relay::allocation_stats`](crate::Relay::allocation_stats).
///
/// Only [`Relay::allocate`](crate::Relay::allocate) constructs one, so the
/// inner value is not exposed. It is an ever-increasing counter, not a
/// capability token - there is nothing secret about the id itself. What
/// protects a pair is its ports being drawn at random, its sides accepting
/// only the addresses in its [`Expected`], and latching; none of that depends
/// on this id being hard to guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AllocationId(pub(crate) u64);

impl AllocationId {
    /// The counter behind the id.
    ///
    /// Exposed so a caller that has to carry the id through a type of its own -
    /// a runtime that holds relay legs without depending on this crate, say -
    /// can put it back together. Safe to expose for the reason in the type's
    /// own docs: it is a counter, not a capability, and knowing it gives no
    /// access to anything.
    pub fn value(self) -> u64 {
        self.0
    }

    /// Rebuild an id from [`value`](Self::value).
    ///
    /// An id that never came from [`Relay::allocate`](crate::Relay::allocate)
    /// names no allocation, and [`Relay::release`](crate::Relay::release)
    /// ignores one it does not know.
    pub fn from_value(value: u64) -> Self {
        Self(value)
    }
}

impl std::fmt::Display for AllocationId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// What [`Relay::allocate`](crate::Relay::allocate) hands back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocation {
    /// Address to give the joiner. A datagram sent here reaches the host.
    pub joiner_endpoint: SocketAddr,
    /// Address to give the host. A datagram sent here reaches the joiner.
    pub host_endpoint: SocketAddr,
    pub id: AllocationId,
}

/// The public addresses a pair's two players are expected to send from.
///
/// The relay cannot tell a player from anyone else who found the port: the
/// game's datagrams carry nothing it could check, so the only credential is
/// the source address. When the server knows a player's public address, from
/// the lobby connection or from what the player reported learning over STUN,
/// naming it here means that side accepts datagrams from that address only.
/// A stranger spraying the port range is then dropped, and so is one spoofing
/// a victim's address to turn the pair into a forwarder aimed at the victim.
/// `None` accepts the first sender, which is all the protection a side has
/// when the address is not known.
///
/// An address and not a socket address, because the port a player's NAT
/// assigns to its match socket is not known until the first datagram. That
/// assumes the NAT maps a player's match traffic to the same public address
/// as its lobby traffic. RFC 4787 requires that ("paired" address pooling);
/// that the NATs these players sit behind do it is inferred, not observed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Expected {
    pub joiner: Option<IpAddr>,
    pub host: Option<IpAddr>,
}

/// How much one direction of a pair may carry.
///
/// A burst of up to one second's worth is allowed, and anything over it is
/// dropped and counted in [`AllocationStats::datagrams_limited`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimit {
    pub packets_per_sec: u32,
    pub bytes_per_sec: u32,
}

/// Applied when nothing else is configured.
///
/// Chosen. Nobody has captured PES match traffic, so this is not sized from
/// an observed rate. A peer-to-peer game of this era sends at most a few
/// dozen datagrams a second of a few hundred bytes each; this allows several
/// times that, and still keeps a pair an attacker got hold of from carrying a
/// flood.
///
/// The burst allowance is what absorbs a small stutter: a sender that stalls
/// for a second or two delivers its backlog at once, and one second's
/// allowance (300 packets) holds two seconds of a 60-per-second sender.
/// There is no tunable for stutter as such beyond this limit and
/// `DEFAULT_RELATCH_AFTER`; there is no jitter buffer, since the relay
/// forwards each datagram as it arrives.
pub const DEFAULT_RATE_LIMIT: RateLimit = RateLimit {
    packets_per_sec: 300,
    bytes_per_sec: 256 * 1024,
};

/// A snapshot of one allocation's counters, for a status page or a bug
/// report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllocationStats {
    pub bytes_joiner_to_host: u64,
    pub bytes_host_to_joiner: u64,
    /// Datagrams from an address that is not the one this side latched or
    /// expected, or that arrived before the pair was handed to a match.
    ///
    /// **The hijack signal.** Only the player a side belongs to can send on
    /// it, so anything counted here is somebody who found the port and is not
    /// that player. On a healthy allocation this stays at zero for its whole
    /// life, which is what makes a non-zero value worth acting on.
    ///
    /// Kept apart from [`Self::datagrams_unroutable`] for that reason. Sharing
    /// one counter would put a number here on every normal match, since one side
    /// always sends before the other has latched, and a signal that is always on
    /// is not a signal.
    pub datagrams_rejected: u64,
    /// Datagrams that arrived before the other side had latched, so there was
    /// nowhere to forward them.
    ///
    /// Ordinary at the start of a match: whichever player sends first has
    /// nowhere to send to yet. Worth counting because a number that keeps rising
    /// means one side never arrived, but it is not a sign of anything wrong on
    /// its own.
    pub datagrams_unroutable: u64,
    /// Datagrams dropped for going over the pair's [`RateLimit`].
    pub datagrams_limited: u64,
    pub joiner_latched: bool,
    pub host_latched: bool,
    /// Whether the pair has been handed to a match. A pooled pair waiting to
    /// be taken latches nothing and forwards nothing.
    pub assigned: bool,
}

/// One direction's allowance, refilled continuously.
struct Bucket {
    packets: f64,
    bytes: f64,
    last: Instant,
}

impl Bucket {
    fn full(limit: RateLimit) -> Self {
        Self {
            packets: f64::from(limit.packets_per_sec),
            bytes: f64::from(limit.bytes_per_sec),
            last: Instant::now(),
        }
    }

    fn admit(&mut self, limit: RateLimit, len: usize, now: Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        let (pps, bps) = (
            f64::from(limit.packets_per_sec),
            f64::from(limit.bytes_per_sec),
        );
        self.packets = (self.packets + elapsed * pps).min(pps);
        self.bytes = (self.bytes + elapsed * bps).min(bps);
        let len = len as f64;
        if self.packets < 1.0 || self.bytes < len {
            return false;
        }
        self.packets -= 1.0;
        self.bytes -= len;
        true
    }
}

/// How long a side's latched address must have sent nothing before a new
/// source from that side's expected address takes the latch over.
///
/// A player whose game is restarted comes back from the same public address
/// but a new socket, so a new source port: PES4's joiner sends from an
/// ephemeral port (READ, `docs/pes4-network.md`), and the relay used to drop
/// it for not being the latched one until the pair was reclaimed for being
/// idle, which the other side's keepalives never let happen (observed
/// 2026-10-07: a restarted joiner counted only `rejected`). Only a side with
/// an [`Expected`] address relatches, so a stranger on another address still
/// cannot take a side over. CHOSEN: three times the 5 s keepalive PES4 sends
/// while a match runs (READ), so a live socket never looks gone, and shorter
/// than the game's own wait before "Disconnected from opponent." (observed
/// 30 to 40 s), so a rejoin is not held up by it.
pub const DEFAULT_RELATCH_AFTER: Duration = Duration::from_secs(15);

/// When a pair was handed to a match, and whom it expects.
#[derive(Clone, Copy)]
struct Assignment {
    at: Instant,
    expected: Expected,
}

/// One side's latched source and when it last had a datagram accepted, under
/// one lock so a datagram's check takes it once.
struct Latch {
    addr: Option<SocketAddr>,
    heard: Instant,
}

/// Everything the two forwarding tasks of one allocation share.
pub(crate) struct AllocationState {
    pub(crate) joiner_port: u16,
    pub(crate) host_port: u16,
    joiner_latch: Mutex<Latch>,
    host_latch: Mutex<Latch>,
    relatch_after: Duration,
    bytes_joiner_to_host: AtomicU64,
    bytes_host_to_joiner: AtomicU64,
    rejected: AtomicU64,
    unroutable: AtomicU64,
    limited: AtomicU64,
    /// Nanoseconds after `created` of the last forwarded datagram. An atomic
    /// because every forwarded datagram writes it.
    last_activity: AtomicU64,
    created: Instant,
    /// Set once, when the pair is handed to a match; read on every datagram.
    assignment: OnceLock<Assignment>,
    limit: RateLimit,
    joiner_bucket: Mutex<Bucket>,
    host_bucket: Mutex<Bucket>,
    tasks: Mutex<Option<(JoinHandle<()>, JoinHandle<()>)>>,
}

impl AllocationState {
    pub(crate) fn new(
        joiner_port: u16,
        host_port: u16,
        limit: RateLimit,
        relatch_after: Duration,
    ) -> Self {
        Self {
            joiner_port,
            host_port,
            joiner_latch: Mutex::new(Latch {
                addr: None,
                heard: Instant::now(),
            }),
            host_latch: Mutex::new(Latch {
                addr: None,
                heard: Instant::now(),
            }),
            relatch_after,
            bytes_joiner_to_host: AtomicU64::new(0),
            bytes_host_to_joiner: AtomicU64::new(0),
            rejected: AtomicU64::new(0),
            unroutable: AtomicU64::new(0),
            limited: AtomicU64::new(0),
            last_activity: AtomicU64::new(0),
            created: Instant::now(),
            assignment: OnceLock::new(),
            limit,
            joiner_bucket: Mutex::new(Bucket::full(limit)),
            host_bucket: Mutex::new(Bucket::full(limit)),
            tasks: Mutex::new(None),
        }
    }

    pub(crate) fn set_tasks(&self, joiner: JoinHandle<()>, host: JoinHandle<()>) {
        *self.tasks.lock().expect("not poisoned") = Some((joiner, host));
    }

    /// Hand the pair to a match. From here it latches, forwards, and counts
    /// towards its idle timeout and lifetime.
    ///
    /// Returns `false` if it was already assigned, so one pair cannot be given
    /// to two matches.
    pub(crate) fn assign(&self, expected: Expected) -> bool {
        let now = Instant::now();
        if self
            .assignment
            .set(Assignment { at: now, expected })
            .is_err()
        {
            return false;
        }
        self.touch(now);
        true
    }

    /// How long ago the pair was handed to a match, or `None` while pooled.
    pub(crate) fn assigned_for(&self) -> Option<Duration> {
        self.assignment.get().map(|a| a.at.elapsed())
    }

    fn own_latch(&self, side: Side) -> &Mutex<Latch> {
        match side {
            Side::Joiner => &self.joiner_latch,
            Side::Host => &self.host_latch,
        }
    }

    fn peer_latch(&self, side: Side) -> &Mutex<Latch> {
        match side {
            Side::Joiner => &self.host_latch,
            Side::Host => &self.joiner_latch,
        }
    }

    /// Latch `from` as this side's real address if nothing is latched yet,
    /// otherwise check `from` against what is already latched.
    ///
    /// Returns whether the datagram should proceed to forwarding. A pair not
    /// yet handed to a match accepts nothing, so datagrams sprayed at the port
    /// range cannot claim the pairs waiting in the pool. A side with an
    /// expected address accepts only that address. Otherwise the first
    /// datagram is trusted, the same trust-on-first-use a NAT's own mapping
    /// makes about the player; the check on every datagram after that keeps a
    /// second, unrelated sender from riding along once it exists. The one
    /// exception is a side with an expected address whose latched source has
    /// been quiet for [`DEFAULT_RELATCH_AFTER`] (or the relay's own setting):
    /// a new source from that address takes the latch, which is how a player
    /// whose game was restarted gets back into the pair.
    pub(crate) fn latch(&self, side: Side, from: SocketAddr, now: Instant) -> bool {
        let Some(assignment) = self.assignment.get() else {
            return false;
        };
        let expected = match side {
            Side::Joiner => assignment.expected.joiner,
            Side::Host => assignment.expected.host,
        };
        if expected.is_some_and(|ip| ip.to_canonical() != from.ip().to_canonical()) {
            return false;
        }
        let mut guard = self.own_latch(side).lock().expect("not poisoned");
        match guard.addr {
            Some(latched) if latched == from => {
                guard.heard = now;
                true
            }
            Some(latched)
                if expected.is_some() && now.duration_since(guard.heard) >= self.relatch_after =>
            {
                tracing::info!(
                    joiner_port = self.joiner_port,
                    host_port = self.host_port,
                    side = ?side,
                    %latched,
                    %from,
                    "relay side relatched: the latched source went quiet and the expected address sent from a new one",
                );
                guard.addr = Some(from);
                guard.heard = now;
                true
            }
            Some(_) => false,
            None => {
                guard.addr = Some(from);
                guard.heard = now;
                true
            }
        }
    }

    pub(crate) fn peer_latch_addr(&self, side: Side) -> Option<SocketAddr> {
        self.peer_latch(side).lock().expect("not poisoned").addr
    }

    pub(crate) fn record_forward(&self, side: Side, bytes: u64) {
        let counter = match side {
            Side::Joiner => &self.bytes_joiner_to_host,
            Side::Host => &self.bytes_host_to_joiner,
        };
        counter.fetch_add(bytes, Ordering::Relaxed);
    }

    /// A datagram from an address this side did not latch. See
    /// [`AllocationStats::datagrams_rejected`].
    pub(crate) fn record_rejected(&self) {
        self.rejected.fetch_add(1, Ordering::Relaxed);
    }

    /// A datagram with nowhere to go yet. See
    /// [`AllocationStats::datagrams_unroutable`].
    pub(crate) fn record_unroutable(&self) {
        self.unroutable.fetch_add(1, Ordering::Relaxed);
    }

    /// Whether a datagram of `len` bytes read on `side` fits that direction's
    /// allowance. Counts it when it does not.
    pub(crate) fn admit(&self, side: Side, len: usize, now: Instant) -> bool {
        let bucket = match side {
            Side::Joiner => &self.joiner_bucket,
            Side::Host => &self.host_bucket,
        };
        let admitted = bucket
            .lock()
            .expect("not poisoned")
            .admit(self.limit, len, now);
        if !admitted {
            self.limited.fetch_add(1, Ordering::Relaxed);
        }
        admitted
    }

    /// Mark the allocation as having seen traffic just now.
    ///
    /// Called only for a datagram that was forwarded, so with both sides
    /// latched. A dropped datagram is exactly the kind of traffic an attacker
    /// controls for free, and so is a stream sent to one side while the other
    /// never arrives; counting either toward "the match is still alive" would
    /// let somebody who cannot use a pair keep its ports open forever anyway,
    /// defeating the idle timeout.
    pub(crate) fn touch(&self, now: Instant) {
        let nanos = now.saturating_duration_since(self.created).as_nanos() as u64;
        self.last_activity.store(nanos, Ordering::Relaxed);
    }

    pub(crate) fn idle_for(&self) -> Duration {
        self.created.elapsed().saturating_sub(Duration::from_nanos(
            self.last_activity.load(Ordering::Relaxed),
        ))
    }

    pub(crate) fn stats(&self) -> AllocationStats {
        AllocationStats {
            bytes_joiner_to_host: self.bytes_joiner_to_host.load(Ordering::Relaxed),
            bytes_host_to_joiner: self.bytes_host_to_joiner.load(Ordering::Relaxed),
            datagrams_rejected: self.rejected.load(Ordering::Relaxed),
            datagrams_unroutable: self.unroutable.load(Ordering::Relaxed),
            datagrams_limited: self.limited.load(Ordering::Relaxed),
            joiner_latched: self
                .joiner_latch
                .lock()
                .expect("not poisoned")
                .addr
                .is_some(),
            host_latched: self.host_latch.lock().expect("not poisoned").addr.is_some(),
            assigned: self.assigned_for().is_some(),
        }
    }

    /// Stop both forwarding tasks and wait for them to actually exit.
    ///
    /// This waits for the tasks, instead of returning right after requesting
    /// their abort, because the ports this allocation used are not free for
    /// reuse until the sockets that hold them are dropped, and the sockets
    /// live inside these tasks. A caller of
    /// [`Relay::release`](crate::Relay::release) is entitled to allocate
    /// again immediately and get those same ports back; that only holds if
    /// this has actually finished tearing the tasks down first.
    pub(crate) async fn shutdown(&self) {
        let tasks = self.tasks.lock().expect("not poisoned").take();
        if let Some((joiner, host)) = tasks {
            joiner.abort();
            host.abort();
            let _ = joiner.await;
            let _ = host.await;
        }
    }
}
