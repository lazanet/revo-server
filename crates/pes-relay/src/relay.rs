//! The allocator: hands out relayed pairs and reclaims them.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::task::JoinHandle;

use crate::allocation::{
    Allocation, AllocationId, AllocationState, AllocationStats, Expected, RateLimit, Side,
    DEFAULT_RATE_LIMIT, DEFAULT_RELATCH_AFTER,
};
use crate::error::RelayError;
use crate::forward;

/// Datagrams per `recvmmsg`/`sendmmsg` call on Linux.
///
/// CHOSEN. See `batch::DEFAULT_BATCH`.
pub const DEFAULT_FORWARD_BATCH: usize = 16;

/// Idle timeout applied when nothing else is configured.
///
/// Long enough that an ordinary pause in a match - a menu, a half-time break,
/// a brief reconnect - does not trip it. This is a guess with nothing behind
/// it beyond "clearly longer than any pause a live match has"; it is not a
/// value measured from an observed title.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Longest a pair lives after it is handed to a match, busy or not.
///
/// Chosen. A match with default settings lasts well under an hour including
/// its menus, so three hours leaves a long margin for a room that keeps its
/// occupants through several matches. What it bounds is a pair somebody is
/// keeping busy on purpose: every datagram forwarded resets the idle clock,
/// and this is the limit that does not reset.
pub const DEFAULT_MAX_LIFETIME: Duration = Duration::from_secs(3 * 60 * 60);

/// Concurrent allocation cap applied when nothing else is configured.
///
/// Also a guess, sized well above any concurrent match count this deployment
/// has actually seen, not a measured figure.
pub const DEFAULT_MAX_ALLOCATIONS: usize = 1024;

/// Aggregate counters across every currently live allocation.
///
/// A snapshot of what is live right now: a released allocation's counters are
/// gone with it, so this is not a lifetime total.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stats {
    pub allocations_live: usize,
    pub bytes_joiner_to_host: u64,
    pub bytes_host_to_joiner: u64,
    pub datagrams_rejected: u64,
    pub datagrams_unroutable: u64,
    pub datagrams_limited: u64,
}

/// Free ports available to hand out, drawn from the configured range.
///
/// Drawn at random, not in order. A relay that hands out 30000, 30001, 30002
/// tells anyone watching one allocation where the next one will be, and a
/// stranger who can predict a pair's ports can be waiting on them before the
/// players are. Random order does not make the range secret, since it is small
/// enough to spray, but it means spraying is the only way in.
struct PortPool {
    free: Vec<u16>,
    range_len: usize,
}

impl PortPool {
    fn new(range: RangeInclusive<u16>) -> Self {
        let free: Vec<u16> = range.collect();
        let range_len = free.len();
        Self { free, range_len }
    }

    fn take(&mut self) -> Option<u16> {
        if self.free.is_empty() {
            return None;
        }
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes).expect("the operating system has a random source");
        let index = (u64::from_le_bytes(bytes) % self.free.len() as u64) as usize;
        Some(self.free.swap_remove(index))
    }

    fn give_back(&mut self, port: u16) {
        self.free.push(port);
    }
}

struct Inner {
    port_pool: Mutex<PortPool>,
    allocations: Mutex<HashMap<AllocationId, Arc<AllocationState>>>,
    next_id: AtomicU64,
    live_count: AtomicUsize,
}

/// Owns the bind address and every relayed pair currently open.
///
/// Cheap to share: wrap it in an `Arc` if more than one task needs to call
/// [`allocate`](Relay::allocate) or [`release`](Relay::release). Its own
/// bookkeeping locks are ordinary `std::sync::Mutex`es held only for the
/// length of a map lookup or a vector push, never across an `.await`.
pub struct Relay {
    bind_ip: IpAddr,
    advertise_ip: IpAddr,
    max_allocations: usize,
    idle_timeout: Duration,
    max_lifetime: Duration,
    rate_limit: RateLimit,
    relatch_after: Duration,
    batch: usize,
    inner: Arc<Inner>,
    /// The idle-sweep background task, started on first use. See
    /// [`ensure_reaper`](Relay::ensure_reaper) for why it is not started in
    /// [`new`](Relay::new).
    reaper: Mutex<Option<JoinHandle<()>>>,
}

impl Relay {
    /// `advertise_ip` is kept separate from `bind_ip` because a server behind
    /// its own NAT or a container port mapping binds one address but has to
    /// hand clients a different, externally reachable one. When there is no
    /// such split, pass the same address for both.
    pub fn new(bind_ip: IpAddr, advertise_ip: IpAddr, port_range: RangeInclusive<u16>) -> Self {
        Self {
            bind_ip,
            advertise_ip,
            max_allocations: DEFAULT_MAX_ALLOCATIONS,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            max_lifetime: DEFAULT_MAX_LIFETIME,
            rate_limit: DEFAULT_RATE_LIMIT,
            relatch_after: DEFAULT_RELATCH_AFTER,
            batch: DEFAULT_FORWARD_BATCH,
            inner: Arc::new(Inner {
                port_pool: Mutex::new(PortPool::new(port_range)),
                allocations: Mutex::new(HashMap::new()),
                next_id: AtomicU64::new(0),
                live_count: AtomicUsize::new(0),
            }),
            reaper: Mutex::new(None),
        }
    }

    /// Override [`DEFAULT_IDLE_TIMEOUT`].
    ///
    /// Takes effect for the sweep task that starts on the first
    /// [`allocate`](Self::allocate) call, so set this before the first
    /// allocation.
    pub fn with_idle_timeout(mut self, idle_timeout: Duration) -> Self {
        self.idle_timeout = idle_timeout;
        self
    }

    /// Override [`DEFAULT_MAX_LIFETIME`]. Set before the first allocation, for
    /// the same reason as [`with_idle_timeout`](Self::with_idle_timeout).
    pub fn with_max_lifetime(mut self, max_lifetime: Duration) -> Self {
        self.max_lifetime = max_lifetime;
        self
    }

    /// Override [`DEFAULT_RATE_LIMIT`](crate::DEFAULT_RATE_LIMIT), for pairs
    /// allocated after this.
    pub fn with_rate_limit(mut self, rate_limit: RateLimit) -> Self {
        self.rate_limit = rate_limit;
        self
    }

    /// Override [`DEFAULT_RELATCH_AFTER`](crate::DEFAULT_RELATCH_AFTER), for
    /// pairs allocated after this.
    pub fn with_relatch_after(mut self, relatch_after: Duration) -> Self {
        self.relatch_after = relatch_after;
        self
    }

    /// Datagrams read and written per system call by pairs allocated after
    /// this; 1 forwards one at a time. Ignored off Linux, which has no
    /// `recvmmsg`. See [`DEFAULT_FORWARD_BATCH`].
    pub fn with_batch(mut self, batch: usize) -> Self {
        self.batch = batch.max(1);
        self
    }

    /// Override [`DEFAULT_MAX_ALLOCATIONS`].
    pub fn with_max_allocations(mut self, max_allocations: usize) -> Self {
        self.max_allocations = max_allocations;
        self
    }

    /// Allocate one relayed pair, ready to use, that latches whoever sends
    /// first on each side.
    ///
    /// Returns the two addresses to hand to the joiner and the host,
    /// already using `advertise_ip`. Fails with [`RelayError::AllocationsFull`]
    /// if the configured cap is already reached, or
    /// [`RelayError::PortsExhausted`] if no port pair is free.
    pub async fn allocate(&self) -> Result<Allocation, RelayError> {
        self.allocate_expecting(Expected::default()).await
    }

    /// Allocate one relayed pair that accepts each side only from the address
    /// `expected` names. See [`Expected`].
    pub async fn allocate_expecting(&self, expected: Expected) -> Result<Allocation, RelayError> {
        let allocation = self.allocate_unassigned().await?;
        self.assign(allocation.id, expected);
        Ok(allocation)
    }

    /// Allocate a pair that accepts nothing until [`assign`](Self::assign)
    /// hands it to a match. What a pool keeps ready.
    pub(crate) async fn allocate_unassigned(&self) -> Result<Allocation, RelayError> {
        self.ensure_reaper();

        loop {
            let current = self.inner.live_count.load(Ordering::Acquire);
            if current >= self.max_allocations {
                return Err(RelayError::AllocationsFull(self.max_allocations));
            }
            if self
                .inner
                .live_count
                .compare_exchange(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                break;
            }
        }

        match self.try_allocate().await {
            Ok(allocation) => Ok(allocation),
            Err(error) => {
                self.inner.live_count.fetch_sub(1, Ordering::AcqRel);
                Err(error)
            }
        }
    }

    /// Hand a pooled pair to a match. `false` when `id` is not live, or was
    /// already handed out, so the caller does not use it.
    pub(crate) fn assign(&self, id: AllocationId, expected: Expected) -> bool {
        let state = self
            .inner
            .allocations
            .lock()
            .expect("not poisoned")
            .get(&id)
            .cloned();
        state.is_some_and(|state| state.assign(expected))
    }

    async fn try_allocate(&self) -> Result<Allocation, RelayError> {
        let (joiner_port, socket_a) = self.take_port().await?;
        let (host_port, socket_b) = match self.take_port().await {
            Ok(v) => v,
            Err(error) => {
                self.inner
                    .port_pool
                    .lock()
                    .expect("not poisoned")
                    .give_back(joiner_port);
                drop(socket_a);
                return Err(error);
            }
        };

        let id = AllocationId(self.inner.next_id.fetch_add(1, Ordering::Relaxed));
        let state = Arc::new(AllocationState::new(
            joiner_port,
            host_port,
            self.rate_limit,
            self.relatch_after,
        ));

        let socket_a = Arc::new(socket_a);
        let socket_b = Arc::new(socket_b);

        // Each task reads its own socket and writes the other one, which is
        // the whole mechanism described in the crate docs.
        let task_a = tokio::spawn(forward::run(
            socket_a.clone(),
            socket_b.clone(),
            Side::Joiner,
            state.clone(),
            self.batch,
        ));
        let task_b = tokio::spawn(forward::run(
            socket_b,
            socket_a,
            Side::Host,
            state.clone(),
            self.batch,
        ));
        state.set_tasks(task_a, task_b);

        self.inner
            .allocations
            .lock()
            .expect("not poisoned")
            .insert(id, state);

        Ok(Allocation {
            joiner_endpoint: SocketAddr::new(self.advertise_ip, joiner_port),
            host_endpoint: SocketAddr::new(self.advertise_ip, host_port),
            id,
        })
    }

    /// Take one port from the pool and bind it.
    ///
    /// Bounded to one pass over the range: a port can fail to bind because
    /// something outside this pool's own bookkeeping holds it, and that port
    /// goes back to the pool rather than being lost, so an unbounded retry
    /// loop could spin forever if the whole range were externally held. One
    /// pass either finds a usable port or proves there is not one right now.
    async fn take_port(&self) -> Result<(u16, UdpSocket), RelayError> {
        let attempts = self
            .inner
            .port_pool
            .lock()
            .expect("not poisoned")
            .range_len
            .max(1);
        for _ in 0..attempts {
            let Some(port) = self.inner.port_pool.lock().expect("not poisoned").take() else {
                return Err(RelayError::PortsExhausted);
            };
            match UdpSocket::bind((self.bind_ip, port)).await {
                Ok(socket) => return Ok((port, socket)),
                Err(error) => {
                    tracing::debug!(port, %error, "relay port unavailable, will try another");
                    self.inner
                        .port_pool
                        .lock()
                        .expect("not poisoned")
                        .give_back(port);
                }
            }
        }
        Err(RelayError::PortsExhausted)
    }

    /// Release an allocation early.
    ///
    /// Waits for both forwarding tasks to actually stop before returning, so
    /// by the time this resolves the ports are already back in the pool.
    /// Releasing an id that is not currently live - already released, or
    /// never allocated - is a no-op: the caller wants the allocation gone,
    /// and it already is.
    pub async fn release(&self, id: AllocationId) {
        release_by_id(&self.inner, id).await;
    }

    /// Per-allocation counters and latch state, for a status page or a bug
    /// report. `None` if `id` is not currently live.
    pub fn allocation_stats(&self, id: AllocationId) -> Option<AllocationStats> {
        self.inner
            .allocations
            .lock()
            .expect("not poisoned")
            .get(&id)
            .map(|state| state.stats())
    }

    /// Aggregate counters across every currently live allocation.
    pub fn stats(&self) -> Stats {
        let allocations = self.inner.allocations.lock().expect("not poisoned");
        let mut out = Stats {
            allocations_live: allocations.len(),
            ..Default::default()
        };
        for state in allocations.values() {
            let s = state.stats();
            out.bytes_joiner_to_host += s.bytes_joiner_to_host;
            out.bytes_host_to_joiner += s.bytes_host_to_joiner;
            out.datagrams_rejected += s.datagrams_rejected;
            out.datagrams_unroutable += s.datagrams_unroutable;
            out.datagrams_limited += s.datagrams_limited;
        }
        out
    }

    /// Start the idle-sweep task, if it is not already running.
    ///
    /// Not started in [`new`](Self::new), because `new` is synchronous with
    /// no guarantee a tokio runtime is running yet at that point. By the time
    /// an `async fn` like this one is actually polled, one always is.
    fn ensure_reaper(&self) {
        let mut guard = self.reaper.lock().expect("not poisoned");
        if guard.is_some() {
            return;
        }
        let inner = self.inner.clone();
        let (idle_timeout, max_lifetime) = (self.idle_timeout, self.max_lifetime);
        *guard = Some(tokio::spawn(idle_sweep(inner, idle_timeout, max_lifetime)));
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        // Only the sweep task is torn down here. Live allocations' own
        // forwarding tasks are independent of this `Relay` once spawned -
        // they are expected to end through `release`, through the idle
        // sweep, or by the process shutting down. A `Relay` is meant to live
        // for the process, so draining every open allocation on drop was not
        // built; see the crate docs' scope note.
        if let Ok(mut guard) = self.reaper.lock() {
            if let Some(handle) = guard.take() {
                handle.abort();
            }
        }
    }
}

/// Periodically release whatever allocation has gone quiet for longer than
/// its configured timeout, or outlived its maximum lifetime.
///
/// A pair still waiting in a pool is left alone. It has had no traffic because
/// nobody has been given it yet, and releasing it would leave the pool holding
/// a pair whose ports are gone.
///
/// The sweep interval is a quarter of the shorter limit, floored at 10ms so a
/// short limit in a test still sweeps promptly. The interval only affects how
/// late a release can be relative to the deadline, not correctness.
async fn idle_sweep(inner: Arc<Inner>, idle_timeout: Duration, max_lifetime: Duration) {
    let tick = (idle_timeout.min(max_lifetime) / 4).max(Duration::from_millis(10));
    let mut interval = tokio::time::interval(tick);
    loop {
        interval.tick().await;
        let due: Vec<AllocationId> = {
            let allocations = inner.allocations.lock().expect("not poisoned");
            allocations
                .iter()
                .filter(|(_, state)| {
                    state
                        .assigned_for()
                        .is_some_and(|age| age >= max_lifetime || state.idle_for() >= idle_timeout)
                })
                .map(|(id, _)| *id)
                .collect()
        };
        for id in due {
            release_by_id(&inner, id).await;
        }
    }
}

/// Shared by [`Relay::release`] and the idle sweep, so both go through the
/// same teardown order: remove from the map, stop the tasks, then and only
/// then give the ports back.
async fn release_by_id(inner: &Arc<Inner>, id: AllocationId) {
    let Some(state) = inner.allocations.lock().expect("not poisoned").remove(&id) else {
        return;
    };
    state.shutdown().await;
    let mut pool = inner.port_pool.lock().expect("not poisoned");
    pool.give_back(state.joiner_port);
    pool.give_back(state.host_port);
    drop(pool);
    inner.live_count.fetch_sub(1, Ordering::AcqRel);
}
