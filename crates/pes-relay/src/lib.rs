//! A UDP relay datapath, for matches a NAT will not let connect peer to peer.
//!
//! # Why this exists
//!
//! Match traffic in this family is peer to peer by design: the server tells
//! each player where the other one is (see `pes-stun` for the half of that
//! plan where a client learns its own address) and gets out of the way.
//! Carrier-grade NAT breaks that. When a player's NAT will not accept an
//! unsolicited datagram from an address it has not sent to first, no amount
//! of hole-punching opens a direct path, and the match only connects if the
//! server forwards every packet itself, the way a TURN relay does.
//!
//! # Why two sockets, not one
//!
//! The match topology in this family is a star: one host, and every other
//! player connects to the host. So the unit of relaying is one directed pair -
//! a host and one joiner - and each pair gets two sockets, A and B:
//!
//! - The joiner is told the host is at socket A's address. It sends there.
//! - The host is told the joiner is at socket B's address. It sends there.
//! - A datagram arriving at A is from the joiner; it goes out of B to the
//!   host's real address.
//! - A datagram arriving at B is from the host; it goes out of A to the
//!   joiner's real address.
//!
//! A single shared socket cannot do this. Both directions would need to
//! demultiplex by source address off the same port, and there is no way to
//! tell a client "the other player is at this address" without also making
//! that address usable by anyone else who guesses it, which a per-pair
//! socket avoids by construction: each side only ever talks to the one
//! socket it was told about, and that socket only ever talks back to it.
//!
//! # Who a socket accepts
//!
//! The game's datagrams carry nothing the relay could authenticate, so the
//! source address is the only credential, and the rules are about who may
//! claim a side:
//!
//! - **Nobody, until the pair is handed to a match.** A pooled pair waiting
//!   to be taken drops everything, so spraying the port range in advance
//!   claims nothing.
//! - **Only the expected address, when the server knows it.** See
//!   [`Expected`]. This is what stops a stranger who guesses a port, and one
//!   who spoofs a victim's address to aim a pair at the victim.
//! - **Otherwise the first sender.** The first datagram to arrive at a socket
//!   is trusted to be the real player, and its source address is latched.
//!
//! Either way, every later datagram on that socket is checked against the
//! latched address and dropped if it does not match, except that a side with
//! an expected address relatches to a new source from it once the latched one
//! has gone quiet ([`DEFAULT_RELATCH_AFTER`]): a restarted game. Drops are counted, both
//! for a wrong source and for a socket that has not been latched at all yet.
//!
//! Ports are drawn from the range at random, so one allocation says nothing
//! about where the next is. Each direction of a pair is rate limited
//! ([`RateLimit`]), and a pair lives no longer than its maximum lifetime
//! however busy it is kept, which bounds what a pair that was claimed by the
//! wrong party anyway can be used for.
//!
//! # Pairing by code
//!
//! [`rendezvous`] is a small UDP service that pairs two players who name the
//! same code and hands each one end of a pair. It is what a title with no
//! server of its own (PES4) uses to find a relay at all.
//!
//! # What this deliberately does not do
//!
//! The payload is never parsed. Interpreting game traffic is what the rest
//! of the server does; this crate only knows two sockets and two addresses.

mod allocation;
#[cfg(target_os = "linux")]
pub mod batch;
mod error;
mod forward;
mod relay;

pub use allocation::{
    Allocation, AllocationId, AllocationStats, Expected, RateLimit, DEFAULT_RATE_LIMIT,
    DEFAULT_RELATCH_AFTER,
};
pub use error::RelayError;
pub use relay::{
    Relay, Stats, DEFAULT_FORWARD_BATCH, DEFAULT_IDLE_TIMEOUT, DEFAULT_MAX_ALLOCATIONS,
    DEFAULT_MAX_LIFETIME,
};

pub mod pool;
pub mod rendezvous;
pub use pool::{PoolStats, PoolWatcher, RelayPool, DEFAULT_READY};

#[cfg(test)]
mod load;
