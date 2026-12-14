//! Errors this crate returns.
//!
//! Both variants are ordinary outcomes of running out of a finite resource,
//! not exceptional failures, which is why [`Relay::allocate`](crate::Relay::allocate)
//! returns a `Result` instead of panicking when the server is simply full.

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RelayError {
    /// A full pass over the configured port range found nothing usable: every
    /// port is either already handed out, or persistently refused the bind
    /// (something outside this crate's own bookkeeping holds it).
    #[error("no port available in the configured range")]
    PortsExhausted,
    /// The configured concurrent-allocation cap is already reached. Carries
    /// the cap so a caller logging this does not also need the configuration
    /// on hand to make sense of it.
    #[error("{0} concurrent allocations already open, the configured limit")]
    AllocationsFull(usize),
}
