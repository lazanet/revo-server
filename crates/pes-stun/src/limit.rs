//! How many responses one source address may be sent.
//!
//! A binding request is twenty bytes over UDP, so its source address is
//! whatever the sender writes there. Without a limit, anyone can point this
//! server at a third party: every forged request earns the victim a response
//! several times its size. Counting responses per source address caps what any
//! one address can be sent, however many requests name it.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// Responses one source address may be sent per second, when nothing else is
/// configured.
///
/// Chosen, and generous on purpose. A NAT-behaviour probe is five tests, each
/// retransmitted a handful of times if unanswered, and a carrier-grade NAT puts
/// many players behind one public address. A hundred a second leaves room for
/// dozens of those at once and still holds a forged flood aimed at one address
/// to a few kilobytes a second.
pub const DEFAULT_RESPONSES_PER_SEC: u32 = 100;

/// Addresses tracked at once before new ones are refused.
///
/// Chosen. Entries last one window, so reaching this takes that many distinct
/// sources inside a single second. Refusing a new address at that point, and
/// not forgetting an old one, keeps the bound strict: forgetting would let a
/// sender reset a victim's count by filling the table.
const MAX_TRACKED: usize = 65_536;

const WINDOW: Duration = Duration::from_secs(1);

/// Fixed one-second windows, one count per source address.
pub(crate) struct Limiter {
    per_window: u32,
    seen: HashMap<IpAddr, (Instant, u32)>,
}

impl Limiter {
    pub(crate) fn new(per_second: u32) -> Self {
        Self {
            per_window: per_second,
            seen: HashMap::new(),
        }
    }

    /// Whether a response to `ip` may be sent at `now`. Counts it when it may.
    ///
    /// Returns the verdict and whether this is the first refusal in the
    /// address's current window, so a caller can log a flood once rather than
    /// per datagram.
    pub(crate) fn admit(&mut self, ip: IpAddr, now: Instant) -> Verdict {
        let ip = ip.to_canonical();
        if !self.seen.contains_key(&ip) && self.seen.len() >= MAX_TRACKED {
            self.seen
                .retain(|_, (start, _)| now.duration_since(*start) < WINDOW);
            if self.seen.len() >= MAX_TRACKED {
                return Verdict::Refused { first: false };
            }
        }
        let entry = self.seen.entry(ip).or_insert((now, 0));
        if now.duration_since(entry.0) >= WINDOW {
            *entry = (now, 0);
        }
        if entry.1 >= self.per_window {
            let first = entry.1 == self.per_window;
            entry.1 = entry.1.saturating_add(1);
            return Verdict::Refused { first };
        }
        entry.1 += 1;
        Verdict::Admitted
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Admitted,
    Refused { first: bool },
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    fn ip(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, last))
    }

    #[test]
    fn an_address_is_held_to_its_allowance_within_a_window() {
        let mut limiter = Limiter::new(3);
        let now = Instant::now();
        for _ in 0..3 {
            assert_eq!(limiter.admit(ip(1), now), Verdict::Admitted);
        }
        assert_eq!(limiter.admit(ip(1), now), Verdict::Refused { first: true });
        assert_eq!(limiter.admit(ip(1), now), Verdict::Refused { first: false });
    }

    #[test]
    fn addresses_are_counted_apart() {
        let mut limiter = Limiter::new(1);
        let now = Instant::now();
        assert_eq!(limiter.admit(ip(1), now), Verdict::Admitted);
        assert_eq!(limiter.admit(ip(2), now), Verdict::Admitted);
        assert!(matches!(limiter.admit(ip(1), now), Verdict::Refused { .. }));
    }

    #[test]
    fn the_allowance_comes_back_in_the_next_window() {
        let mut limiter = Limiter::new(1);
        let now = Instant::now();
        assert_eq!(limiter.admit(ip(1), now), Verdict::Admitted);
        assert!(matches!(limiter.admit(ip(1), now), Verdict::Refused { .. }));
        assert_eq!(limiter.admit(ip(1), now + WINDOW), Verdict::Admitted);
    }

    #[test]
    fn a_mapped_ipv6_address_counts_as_its_ipv4_address() {
        let mut limiter = Limiter::new(1);
        let now = Instant::now();
        let v4 = Ipv4Addr::new(192, 0, 2, 1);
        assert_eq!(limiter.admit(IpAddr::V4(v4), now), Verdict::Admitted);
        assert!(matches!(
            limiter.admit(IpAddr::V6(v4.to_ipv6_mapped()), now),
            Verdict::Refused { .. }
        ));
    }

    #[test]
    fn a_full_table_forgets_only_expired_addresses() {
        let mut limiter = Limiter::new(1);
        let start = Instant::now();
        for n in 0..MAX_TRACKED as u32 {
            let ip = IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n));
            assert_eq!(limiter.admit(ip, start), Verdict::Admitted);
        }
        assert_eq!(
            limiter.admit(ip(1), start),
            Verdict::Refused { first: false },
            "full inside the window"
        );
        assert_eq!(
            limiter.admit(ip(1), start + WINDOW),
            Verdict::Admitted,
            "room once the window has passed"
        );
    }
}
