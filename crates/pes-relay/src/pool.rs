//! Ready-made allocations, so a synchronous caller can have one.
//!
//! [`Relay::allocate`](crate::Relay::allocate) binds two sockets, which is I/O,
//! which is async. The code that needs an allocation is the domain layer
//! deciding that a match has to be relayed, and that layer does no I/O at all:
//! it is a plain synchronous state machine with no locking, which is what makes
//! it cheap. Neither end of that can move.
//!
//! So the binding happens in advance. A background task keeps a buffer of
//! allocations bound and ready, and taking one is a non-blocking read from a
//! channel. The domain layer never waits, never blocks, and never touches a
//! socket.
//!
//! # Why not allocate on demand and reuse
//!
//! Because a reused pair still holds the previous match's latched addresses, and
//! latching is what stops a stranger who guesses a port from injecting into
//! somebody's match. Handing out a used pair would either need a reset - one more
//! thing to get wrong - or would leave the old peers able to keep sending. Every
//! allocation this hands out is freshly bound.
//!
//! # What a waiting pair does
//!
//! Nothing. A pair in the buffer is bound but not yet handed to a match, and
//! it latches and forwards nothing until [`RelayPool::take`] hands it out.
//! Otherwise anyone who sprayed one datagram at every port in the range would
//! own every waiting pair before a player was told about it. It is also not
//! subject to the idle sweep, which would release it for having no traffic
//! while the buffer still held it.
//!
//! # What running dry means
//!
//! [`RelayPool::take`] returns `None` when the buffer is empty, which happens
//! when matches start faster than the pool refills or when the relay's own limits
//! are reached. **That is not an error to hide**: the caller falls back to
//! introducing the players directly, which is what would have happened without a
//! relay at all, and says so. A player who needed the relay then fails to connect,
//! which is the outcome they had before this existed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use tokio::sync::mpsc;

use crate::allocation::{Allocation, AllocationId, Expected};
use crate::relay::Relay;

/// Allocations kept bound and ready.
pub const DEFAULT_READY: usize = 16;

/// Counters for a status page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PoolStats {
    /// Allocations handed out since start-up.
    pub taken: u64,
    /// Times a caller asked and the buffer was empty.
    ///
    /// The number an operator watches: a rising count means the pool is too
    /// small for the rate matches are starting at, and players are silently
    /// falling back to direct connections.
    pub exhausted: u64,
}

/// A read-only view of a [`RelayPool`]'s figures, for a status page.
#[derive(Clone)]
pub struct PoolWatcher {
    relay: Arc<Relay>,
    taken: Arc<AtomicU64>,
    exhausted: Arc<AtomicU64>,
}

impl PoolWatcher {
    pub fn stats(&self) -> PoolStats {
        PoolStats {
            taken: self.taken.load(Ordering::Relaxed),
            exhausted: self.exhausted.load(Ordering::Relaxed),
        }
    }

    /// Counters of the allocations live right now.
    pub fn live(&self) -> crate::relay::Stats {
        self.relay.stats()
    }
}

/// A buffer of ready allocations, filled in the background.
pub struct RelayPool {
    ready: mpsc::Receiver<Allocation>,
    relay: Arc<Relay>,
    taken: Arc<AtomicU64>,
    exhausted: Arc<AtomicU64>,
}

impl RelayPool {
    /// Start filling a pool of `ready` allocations.
    ///
    /// Returns immediately; the first allocations are bound on the background
    /// task. A caller that asks before any are ready gets `None` and falls back,
    /// which is the same path as running dry later.
    pub fn start(relay: Relay, ready: usize) -> Self {
        let relay = Arc::new(relay);
        let (tx, rx) = mpsc::channel(ready.max(1));
        let filler = Arc::clone(&relay);
        tokio::spawn(async move {
            loop {
                // `reserve` waits for room, so the buffer is refilled only as it
                // is drained and the loop is not a spin.
                let Ok(permit) = tx.reserve().await else {
                    return;
                };
                match filler.allocate_unassigned().await {
                    Ok(allocation) => permit.send(allocation),
                    Err(error) => {
                        // Ports exhausted or the cap reached. Not fatal: releases
                        // free capacity, so this backs off and tries again rather
                        // than ending the task and leaving the pool dead.
                        tracing::debug!(%error, "relay pool could not refill");
                        drop(permit);
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                }
            }
        });
        Self {
            ready: rx,
            relay,
            taken: Arc::new(AtomicU64::new(0)),
            exhausted: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Take a ready allocation, without blocking.
    ///
    /// `None` means the buffer is empty. The caller falls back to introducing the
    /// players directly and should say so; see the module docs.
    ///
    /// Each side latches whoever sends to it first. A caller that knows the
    /// players' public addresses should use [`take_expecting`](Self::take_expecting).
    pub fn take(&mut self) -> Option<Allocation> {
        self.take_expecting(Expected::default())
    }

    /// Take a ready allocation that accepts each side only from the address
    /// `expected` names. See [`Expected`].
    pub fn take_expecting(&mut self, expected: Expected) -> Option<Allocation> {
        loop {
            let Ok(allocation) = self.ready.try_recv() else {
                self.exhausted.fetch_add(1, Ordering::Relaxed);
                return None;
            };
            // A buffered pair that is no longer live has lost its ports, and
            // handing it out would send players to nothing. Dropping it makes
            // room, and the background task binds a replacement.
            if self.relay.assign(allocation.id, expected) {
                self.taken.fetch_add(1, Ordering::Relaxed);
                return Some(allocation);
            }
        }
    }

    /// Give an allocation back when its match ends.
    ///
    /// Released rather than returned to the buffer, for the reason in the module
    /// docs: a used pair still holds its latched addresses. Releasing frees the
    /// ports, and the background task binds fresh ones.
    pub fn release(&self, id: AllocationId) {
        let relay = Arc::clone(&self.relay);
        tokio::spawn(async move { relay.release(id).await });
    }

    pub fn stats(&self) -> PoolStats {
        PoolStats {
            taken: self.taken.load(Ordering::Relaxed),
            exhausted: self.exhausted.load(Ordering::Relaxed),
        }
    }

    /// A handle that reads this pool's counters after the pool itself has
    /// moved into whatever draws from it.
    pub fn watcher(&self) -> PoolWatcher {
        PoolWatcher {
            relay: Arc::clone(&self.relay),
            taken: Arc::clone(&self.taken),
            exhausted: Arc::clone(&self.exhausted),
        }
    }

    /// The relay behind this pool, for its own counters.
    pub fn relay(&self) -> &Relay {
        &self.relay
    }
}
