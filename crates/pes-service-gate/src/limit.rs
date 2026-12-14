//! Bounds on what one client can make this server do.
//!
//! Everything here is in memory and bounded itself: a limiter whose own table
//! grows with every distinct address it sees is one more thing a flood can
//! exhaust. Each map has a ceiling, and past it the entry that carries the
//! least information is dropped first.
//!
//! Nothing here needs an async runtime, so both the HTTP services in this crate
//! and the web panel in `pes-server` share one implementation.

use std::collections::HashMap;
use std::hash::Hash;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic elsewhere while holding one of these leaves counters, not
    // invariants worth refusing every later client over.
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Caps on open connections, for the whole process and per remote address.
///
/// Shared by every TCP listener, so the global cap is one number an operator
/// can hold against the process's file descriptor limit. Zero turns a cap off.
#[derive(Debug)]
pub struct ConnectionLimits {
    max_total: usize,
    max_per_ip: usize,
    state: Mutex<ConnectionCounts>,
}

#[derive(Debug, Default)]
struct ConnectionCounts {
    total: usize,
    per_ip: HashMap<IpAddr, usize>,
}

/// Why a connection was not admitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The process already holds its configured total.
    Total,
    /// This address already holds its configured share.
    PerAddress,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refusal::Total => "the server is at its connection limit",
            Refusal::PerAddress => "this address is at its connection limit",
        })
    }
}

impl ConnectionLimits {
    pub fn new(max_total: usize, max_per_ip: usize) -> Arc<Self> {
        Arc::new(Self {
            max_total,
            max_per_ip,
            state: Mutex::new(ConnectionCounts::default()),
        })
    }

    /// No caps at all, for a test or a tool that has no reason to want them.
    pub fn unlimited() -> Arc<Self> {
        Self::new(0, 0)
    }

    /// Count a connection from `ip`, or refuse it. The count is released when
    /// the returned permit is dropped, so holding the permit for the life of
    /// the connection task is all a caller has to do.
    pub fn try_admit(self: &Arc<Self>, ip: IpAddr) -> Result<ConnectionPermit, Refusal> {
        let mut state = lock(&self.state);
        if self.max_total != 0 && state.total >= self.max_total {
            return Err(Refusal::Total);
        }
        let held = state.per_ip.get(&ip).copied().unwrap_or(0);
        if self.max_per_ip != 0 && held >= self.max_per_ip {
            return Err(Refusal::PerAddress);
        }
        state.total += 1;
        state.per_ip.insert(ip, held + 1);
        Ok(ConnectionPermit {
            limits: Arc::clone(self),
            ip,
        })
    }

    /// Connections currently held, for a test or a status line.
    pub fn open(&self) -> usize {
        lock(&self.state).total
    }
}

/// One admitted connection. See [`ConnectionLimits::try_admit`].
#[derive(Debug)]
pub struct ConnectionPermit {
    limits: Arc<ConnectionLimits>,
    ip: IpAddr,
}

impl ConnectionPermit {
    pub fn ip(&self) -> IpAddr {
        self.ip
    }
}

impl Drop for ConnectionPermit {
    fn drop(&mut self) {
        let mut state = lock(&self.limits.state);
        state.total = state.total.saturating_sub(1);
        if let Some(n) = state.per_ip.get_mut(&self.ip) {
            *n -= 1;
            // Removed at zero, so the map holds only addresses with a live
            // connection and is bounded by the total cap.
            if *n == 0 {
                state.per_ip.remove(&self.ip);
            }
        }
    }
}

/// A token bucket per key: `burst` requests at once, refilled at `per_second`.
///
/// Cloning shares the buckets. At most `max_keys` are tracked; past that,
/// buckets that have refilled completely are forgotten first (they hold no
/// information), then the least recently used.
#[derive(Clone, Debug)]
pub struct RateLimiter<K> {
    inner: Arc<Mutex<Buckets<K>>>,
}

#[derive(Debug)]
struct Buckets<K> {
    burst: f64,
    per_second: f64,
    max_keys: usize,
    buckets: HashMap<K, Bucket>,
}

#[derive(Debug, Clone, Copy)]
struct Bucket {
    tokens: f64,
    at: Instant,
}

impl Bucket {
    fn refilled(&self, now: Instant, burst: f64, per_second: f64) -> f64 {
        (self.tokens + now.duration_since(self.at).as_secs_f64() * per_second).min(burst)
    }
}

/// Distinct keys a limiter tracks before it starts forgetting. **Chosen**:
/// large enough that a real player base never reaches it, small enough that a
/// full table is a few hundred kilobytes.
pub const DEFAULT_MAX_KEYS: usize = 10_000;

impl<K: Hash + Eq + Clone> RateLimiter<K> {
    /// `burst` requests at once, then one every `1 / per_second` seconds.
    pub fn new(burst: u32, per_second: f64) -> Self {
        Self::with_max_keys(burst, per_second, DEFAULT_MAX_KEYS)
    }

    /// `per_hour` requests an hour, all of which may arrive at once.
    pub fn per_hour(per_hour: u32) -> Self {
        Self::new(per_hour, f64::from(per_hour) / 3600.0)
    }

    pub fn with_max_keys(burst: u32, per_second: f64, max_keys: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Buckets {
                burst: f64::from(burst.max(1)),
                per_second,
                max_keys: max_keys.max(1),
                buckets: HashMap::new(),
            })),
        }
    }

    /// Take one token for `key`. `false` means refuse the request.
    pub fn check(&self, key: &K) -> bool {
        self.check_at(key, Instant::now())
    }

    fn check_at(&self, key: &K, now: Instant) -> bool {
        let mut b = lock(&self.inner);
        let (burst, per_second) = (b.burst, b.per_second);
        if !b.buckets.contains_key(key) && b.buckets.len() >= b.max_keys {
            b.buckets
                .retain(|_, bucket| bucket.refilled(now, burst, per_second) < burst);
            if b.buckets.len() >= b.max_keys {
                if let Some(oldest) = b
                    .buckets
                    .iter()
                    .min_by_key(|(_, bucket)| bucket.at)
                    .map(|(k, _)| k.clone())
                {
                    b.buckets.remove(&oldest);
                }
            }
        }
        let bucket = b.buckets.entry(key.clone()).or_insert(Bucket {
            tokens: burst,
            at: now,
        });
        let tokens = bucket.refilled(now, burst, per_second);
        if tokens < 1.0 {
            bucket.tokens = tokens;
            bucket.at = now;
            return false;
        }
        bucket.tokens = tokens - 1.0;
        bucket.at = now;
        true
    }

    #[cfg(test)]
    fn tracked(&self) -> usize {
        lock(&self.inner).buckets.len()
    }
}

/// Failed logins per username, answered with an exponentially growing delay.
///
/// A per-address limit does nothing against a guesser with many addresses; this
/// is the limit that follows the account being guessed at. The first
/// [`LoginLockout::FREE_FAILURES`] failures cost nothing, so a player who
/// mistypes is never delayed, and each one after that doubles the wait up to
/// [`LoginLockout::MAX_DELAY`].
///
/// The price is that anyone can delay a named account's logins by failing them
/// on purpose. The cap keeps that to minutes, and a success clears it.
#[derive(Clone, Debug)]
pub struct LoginLockout {
    inner: Arc<Mutex<HashMap<String, Failures>>>,
    max_names: usize,
}

#[derive(Debug, Clone, Copy)]
struct Failures {
    count: u32,
    until: Instant,
    last: Instant,
}

impl Default for LoginLockout {
    fn default() -> Self {
        Self::with_max_names(DEFAULT_MAX_KEYS)
    }
}

impl LoginLockout {
    /// **Chosen.** Enough for a player to mistype twice and then some.
    pub const FREE_FAILURES: u32 = 5;
    /// **Chosen.** The delay after the first failure past the free ones.
    pub const BASE_DELAY: Duration = Duration::from_secs(1);
    /// **Chosen.** Long enough that guessing is hopeless, short enough that a
    /// player locked out by someone else is back within a coffee.
    pub const MAX_DELAY: Duration = Duration::from_secs(15 * 60);
    /// How long a record of failures is kept after the last one.
    const FORGET_AFTER: Duration = Duration::from_secs(60 * 60);

    pub fn with_max_names(max_names: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
            max_names: max_names.max(1),
        }
    }

    fn key(username: &str) -> String {
        // Usernames match case-insensitively in the account table, so the
        // lockout has to as well or it is sidestepped by changing case.
        username.to_ascii_lowercase()
    }

    /// `Err` with the time left when this name may not be tried yet.
    pub fn check(&self, username: &str) -> Result<(), Duration> {
        let now = Instant::now();
        match lock(&self.inner).get(&Self::key(username)) {
            Some(f) if f.until > now => Err(f.until - now),
            _ => Ok(()),
        }
    }

    pub fn record_failure(&self, username: &str) {
        let now = Instant::now();
        let mut map = lock(&self.inner);
        let key = Self::key(username);
        if !map.contains_key(&key) && map.len() >= self.max_names {
            map.retain(|_, f| now.duration_since(f.last) < Self::FORGET_AFTER || f.until > now);
            if map.len() >= self.max_names {
                if let Some(oldest) = map
                    .iter()
                    .min_by_key(|(_, f)| f.last)
                    .map(|(k, _)| k.clone())
                {
                    map.remove(&oldest);
                }
            }
        }
        let entry = map.entry(key).or_insert(Failures {
            count: 0,
            until: now,
            last: now,
        });
        if now.duration_since(entry.last) >= Self::FORGET_AFTER {
            entry.count = 0;
        }
        entry.count = entry.count.saturating_add(1);
        entry.last = now;
        if entry.count > Self::FREE_FAILURES {
            let doublings = (entry.count - Self::FREE_FAILURES - 1).min(20);
            let delay = Self::BASE_DELAY
                .saturating_mul(1 << doublings)
                .min(Self::MAX_DELAY);
            entry.until = now + delay;
        }
    }

    pub fn record_success(&self, username: &str) {
        lock(&self.inner).remove(&Self::key(username));
    }
}

/// Where accounts are created, and how fast.
///
/// One instance is shared by every path that creates an account, the web
/// panel's registration and PES 2013's auto-registering login alike, so the
/// hourly cap an operator sets is one number for the whole server.
#[derive(Clone, Debug)]
pub struct AccountCreation {
    per_ip: RateLimiter<IpAddr>,
    global: Option<RateLimiter<()>>,
}

impl AccountCreation {
    /// **Chosen.** A household creating a handful of accounts in an hour is
    /// plausible; a script creating hundreds is not.
    pub const PER_IP_PER_HOUR: u32 = 5;

    /// `per_hour` caps the whole server; zero means no global cap.
    pub fn new(per_hour: u32) -> Self {
        Self {
            per_ip: RateLimiter::per_hour(Self::PER_IP_PER_HOUR),
            global: (per_hour != 0).then(|| RateLimiter::per_hour(per_hour)),
        }
    }

    /// Whether one more account may be created for a request from `ip`.
    /// Without an address only the global cap applies.
    pub fn allow(&self, ip: Option<IpAddr>) -> bool {
        if let Some(ip) = ip {
            if !self.per_ip.check(&ip) {
                return false;
            }
        }
        self.global.as_ref().is_none_or(|g| g.check(&()))
    }
}

impl Default for AccountCreation {
    fn default() -> Self {
        Self::new(0)
    }
}

/// At most one log line per interval, counting what it held back.
///
/// A refusal logged once per refused connection is a second flood, into the
/// log this time.
#[derive(Debug)]
pub struct LogThrottle {
    interval: Duration,
    state: Mutex<(Option<Instant>, u64)>,
}

impl LogThrottle {
    pub const fn new(interval: Duration) -> Self {
        Self {
            interval,
            state: Mutex::new((None, 0)),
        }
    }

    /// `Some(n)` when a line may be written now, `n` being how many were held
    /// back since the last one.
    pub fn ready(&self) -> Option<u64> {
        let now = Instant::now();
        let mut state = lock(&self.state);
        match state.0 {
            Some(last) if now.duration_since(last) < self.interval => {
                state.1 += 1;
                None
            }
            _ => {
                let held = state.1;
                *state = (Some(now), 0);
                Some(held)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(last: u8) -> IpAddr {
        IpAddr::from([192, 0, 2, last])
    }

    #[test]
    fn a_connection_cap_refuses_and_a_dropped_permit_frees_its_slot() {
        let limits = ConnectionLimits::new(3, 2);
        let a = limits.try_admit(ip(1)).unwrap();
        let _b = limits.try_admit(ip(1)).unwrap();
        assert_eq!(limits.try_admit(ip(1)).unwrap_err(), Refusal::PerAddress);
        let _c = limits.try_admit(ip(2)).unwrap();
        assert_eq!(limits.try_admit(ip(3)).unwrap_err(), Refusal::Total);
        drop(a);
        assert!(limits.try_admit(ip(1)).is_ok());
    }

    #[test]
    fn zero_means_no_cap() {
        let limits = ConnectionLimits::unlimited();
        let held: Vec<_> = (0..100).map(|_| limits.try_admit(ip(1)).unwrap()).collect();
        assert_eq!(limits.open(), 100);
        drop(held);
        assert_eq!(limits.open(), 0);
    }

    #[test]
    fn the_rate_limiter_refuses_past_its_burst_and_refills() {
        let limiter = RateLimiter::new(3, 1.0);
        let now = Instant::now();
        assert!((0..3).all(|_| limiter.check_at(&ip(1), now)));
        assert!(
            !limiter.check_at(&ip(1), now),
            "the fourth at once is refused"
        );
        assert!(
            limiter.check_at(&ip(2), now),
            "another key has its own bucket"
        );
        assert!(
            limiter.check_at(&ip(1), now + Duration::from_millis(1100)),
            "one token back after a second"
        );
        assert!(!limiter.check_at(&ip(1), now + Duration::from_millis(1100)));
    }

    #[test]
    fn the_rate_limiter_table_is_bounded() {
        let limiter = RateLimiter::with_max_keys(1, 0.0, 10);
        let now = Instant::now();
        for i in 0..50u8 {
            limiter.check_at(&ip(i), now);
        }
        assert!(limiter.tracked() <= 10, "{}", limiter.tracked());
    }

    #[test]
    fn a_lockout_starts_after_the_free_failures_and_a_success_clears_it() {
        let lockout = LoginLockout::default();
        for _ in 0..LoginLockout::FREE_FAILURES {
            lockout.record_failure("Alice");
        }
        assert!(
            lockout.check("alice").is_ok(),
            "mistakes up to the free count cost nothing"
        );
        lockout.record_failure("ALICE");
        let wait = lockout.check("alice").expect_err("locked after one more");
        assert!(wait <= LoginLockout::BASE_DELAY);
        lockout.record_failure("alice");
        assert!(
            lockout.check("alice").expect_err("still locked") > LoginLockout::BASE_DELAY,
            "doubles"
        );
        assert!(lockout.check("bob").is_ok());
        lockout.record_success("alice");
        assert!(lockout.check("alice").is_ok());
    }

    #[test]
    fn a_lockout_never_waits_longer_than_its_cap() {
        let lockout = LoginLockout::default();
        for _ in 0..100 {
            lockout.record_failure("target");
        }
        assert!(lockout.check("target").unwrap_err() <= LoginLockout::MAX_DELAY);
    }

    #[test]
    fn the_lockout_table_is_bounded() {
        let lockout = LoginLockout::with_max_names(8);
        for i in 0..100 {
            lockout.record_failure(&format!("name{i}"));
        }
        assert!(lock(&lockout.inner).len() <= 8);
    }

    #[test]
    fn account_creation_is_capped_per_address_and_globally() {
        let creation = AccountCreation::new(7);
        assert!((0..AccountCreation::PER_IP_PER_HOUR).all(|_| creation.allow(Some(ip(1)))));
        assert!(!creation.allow(Some(ip(1))), "the address is out");
        assert!(creation.allow(Some(ip(2))));
        assert!(creation.allow(None));
        assert!(!creation.allow(Some(ip(3))), "seven in the hour, globally");
    }

    #[test]
    fn a_throttled_log_counts_what_it_held_back() {
        let throttle = LogThrottle::new(Duration::from_secs(3600));
        assert_eq!(throttle.ready(), Some(0));
        assert_eq!(throttle.ready(), None);
        assert_eq!(throttle.ready(), None);
        let mut state = lock(&throttle.state);
        state.0 = Some(Instant::now() - Duration::from_secs(7200));
        drop(state);
        assert_eq!(throttle.ready(), Some(2));
    }
}
