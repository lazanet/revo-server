//! Joining the relay datapath to the runtime that decides who needs it.
//!
//! Two crates that do not know about each other meet here. `pes_relay` binds
//! sockets and forwards datagrams and knows nothing about rooms; `pes_runtime`
//! knows which player has to be relayed and cannot bind anything, because the
//! World turn it runs on does no I/O. This adapter is the whole join: a
//! [`RelayPool`] of pairs bound in advance, presented as the synchronous
//! [`RelayAllocator`] the runtime asks for.
//!
//! It lives in the binary rather than in either library on purpose. Neither one
//! should acquire a dependency on the other for a feature a deployment can leave
//! off, and the binary is already the place where every other service is
//! assembled.

use pes_relay::{AllocationId, RelayPool};
use pes_runtime::relay::{RelayAllocator, RelayLeg, RelayLegId};

/// Presents a [`RelayPool`] as the runtime's allocator.
pub struct PoolAllocator {
    pool: RelayPool,
}

impl PoolAllocator {
    pub fn new(pool: RelayPool) -> Self {
        Self { pool }
    }
}

impl RelayAllocator for PoolAllocator {
    fn take(&mut self) -> Option<RelayLeg> {
        // Non-blocking by contract. `None` means the pool has not refilled yet,
        // and the runtime introduces the players directly and counts it.
        let allocation = self.pool.take()?;
        Some(RelayLeg {
            id: RelayLegId(allocation.id.value()),
            joiner_endpoint: allocation.joiner_endpoint,
            host_endpoint: allocation.host_endpoint,
        })
    }

    fn is_live(&self, leg: RelayLegId) -> bool {
        // The relay drops a pair that sat idle or outlived its lifetime
        // without telling the router; a pair it no longer lists has no ports.
        self.pool
            .relay()
            .allocation_stats(AllocationId::from_value(leg.0))
            .is_some()
    }

    fn release(&mut self, leg: RelayLegId) {
        // Released rather than returned to the buffer: a used pair still holds
        // the latched addresses of the match that just ended. The pool binds a
        // fresh one in its place.
        self.pool.release(AllocationId::from_value(leg.0));
    }
}
