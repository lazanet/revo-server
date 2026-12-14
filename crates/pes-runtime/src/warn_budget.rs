//! A limit on how often one connection can make the server warn.
//!
//! Some warnings fire once per frame: a frame that passed its digest and did
//! not decode, a command nothing serves on a stateless listener. Each is worth
//! saying, because a client left without a reply cannot tell the operator what
//! went wrong. Said for every frame, they let one connection write a log line
//! per few dozen bytes it sends for as long as it stays connected, and a
//! misbehaving client in a retry loop fills the disk the same way a hostile one
//! does. The first few say everything the rest would.

use std::sync::atomic::{AtomicU32, Ordering};

/// How many per-frame warnings one connection may produce before the rest are
/// suppressed.
///
/// **Chosen.** Enough to show a pattern across several frames, few enough that
/// a connection's share of the log is a handful of lines.
pub const PER_CONNECTION: u32 = 8;

/// The per-frame warnings one connection has left.
///
/// Atomic so it can live in a profile, which answers through `&self`.
#[derive(Debug, Default)]
pub struct WarnBudget {
    spent: AtomicU32,
}

impl WarnBudget {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether this occurrence should be logged.
    ///
    /// True for the first [`PER_CONNECTION`]. The first one refused logs, once,
    /// that the rest are being suppressed, so a quiet log after it is not read
    /// as the problem having stopped.
    pub fn take(&self) -> bool {
        let spent = self.spent.fetch_add(1, Ordering::Relaxed);
        if spent == PER_CONNECTION {
            tracing::warn!(
                limit = PER_CONNECTION,
                "further per-frame warnings on this connection are suppressed",
            );
        }
        if spent > PER_CONNECTION {
            // Held here rather than left to climb, so a connection that lives
            // long enough cannot wrap the counter back to logging.
            self.spent.store(PER_CONNECTION + 1, Ordering::Relaxed);
        }
        spent < PER_CONNECTION
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_the_first_few_and_then_nothing() {
        let budget = WarnBudget::new();
        let logged = (0..100_000).filter(|_| budget.take()).count();
        assert_eq!(logged, PER_CONNECTION as usize);
    }

    #[test]
    fn the_counter_does_not_wrap_back_to_logging() {
        let budget = WarnBudget::new();
        budget.spent.store(u32::MAX, Ordering::Relaxed);
        assert!(!budget.take());
        assert!(!budget.take());
    }
}
