//! A TURN server for PES 2021's peer links.
//!
//! The client's NTL layer carries a TURN client (`ntl::TurnClient`: Allocate,
//! CreatePermission, ChannelBind, Refresh, with the RFC 5766 error codes) that
//! the P2P session strategies `...WithTurn` and `...TurnOnly` use when
//! `CMD_GET_TURN_SERVER_LIST` returns servers. Co-op members arrive with no
//! peer addresses at all (`docs/konami-game-relay.md`), so relaying through a
//! TURN allocation is the one path in that client that needs none. The client
//! allocates over TLS on TCP, then again over DTLS on UDP at the server the
//! first reply names (OBSERVED); plain UDP is served as well. See
//! `docs/konami-turn.md` for what is read from the client and what is not.

pub mod server;
pub mod stream;
pub mod stun;
pub mod tls;

pub use server::{credentials, now_secs, Config, Credentials, TlsListen, TurnServer};

#[cfg(test)]
mod load;
