//! The connection runtime: sockets in, domain commands out, packets back.
//!
//! Era-neutral by construction. It knows about framing, connections, write
//! coalescing and the unhandled-request seam, and nothing about any title's
//! packet ids or command names: those reach it through [`TitleProfile`]. The one
//! place the two eras meet is [`RequestKey`], because a fixed-binary title names
//! commands with a `u16` and a key-value title names them with a string, and
//! both have to reach the coverage report.
//!
//! Named `pes-runtime` rather than `pes-server` because the thing an operator
//! runs is the `pes-server` binary; this is the machinery it is built from.
//!
//! It sits between [`pes_world`], which knows nothing about packets, and
//! [`pes_proto`], which knows nothing about the domain.

pub mod coverage;
pub mod dispatch;
pub mod outbox;
pub mod packetbuf;
pub mod parked;
pub mod profile;
pub mod relay;
pub mod runtime;
pub mod warn_budget;

pub use coverage::{Coverage, Gap};
pub use dispatch::Dispatcher;
pub use outbox::Outbox;
pub use packetbuf::PacketBuf;
pub use parked::{Correlation, Park, Parked, UNCORRELATED};
pub use profile::{BoxedProfile, Parsed, RequestKey, TitleProfile, UnhandledReply};
pub use relay::{RelayAllocator, RelayLeg, RelayLegId, RelayRouter, RouterStats};
pub use runtime::{Runtime, RuntimeHandle, RuntimeMsg};
pub use warn_budget::WarnBudget;
