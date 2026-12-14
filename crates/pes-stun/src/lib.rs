//! STUN, because every title in this family plays peer to peer.
//!
//! # Why this project runs one
//!
//! Match traffic in this family never touches the server. The server introduces
//! two players' addresses and they connect directly, which is confirmed for the
//! fixed-binary era by 0x4345 (peer addresses, inferred to be the STUN info
//! of the players in the room) and for the key-value era by the
//! decompiled post-join state machine.
//!
//! For that to work each client has to learn **its own** external address, and
//! it cannot learn that from the game server: the address it needs is the one a
//! NAT assigns to the UDP socket the match will run on, not the TCP socket it
//! is talking to us over. That is what STUN is for, and every title asks a
//! separate host for it:
//!
//! | Title | Host |
//! |---|---|
//! | PES 2013 | `pes13pcstun-e.winning-eleven.net` |
//! | PES 2021 | `pes21-x64-stun.cs.konami.net`, `pesam.stun.service.konami.net` |
//!
//! Those hosts are gone. A client redirected to a server that does not answer
//! them never learns its address and never connects, whatever else works. The
//! operator who produced `corpus/pes2013/` hit exactly this and worked around it
//! by pointing the STUN name at a **working public server** while redirecting
//! everything else at their own - which is the workaround this crate removes the
//! need for.
//!
//! It also settles a question phase J would otherwise have to: the DNS hook can
//! redirect every hostname a title uses, rather than carrying a per-hostname
//! exception list whose one entry is STUN.
//!
//! # Two protocol versions, and the dates say both are needed
//!
//! STUN was redefined in 2008. RFC 3489 has no magic cookie and answers with
//! `MAPPED-ADDRESS`; RFC 5389 adds the cookie and answers with
//! `XOR-MAPPED-ADDRESS`, which exists because some NATs rewrite anything that
//! looks like an address in a payload.
//!
//! **PES5 is 2005 and PES6 is 2006, so both predate RFC 5389 outright.** PES
//! 2013 could be either. So this answers with `MAPPED-ADDRESS` always, and adds
//! `XOR-MAPPED-ADDRESS` when the request carries the cookie. A client that
//! wants one finds it; a client that wants the other finds that; neither is
//! guessed at.

pub mod message;

pub use message::{
    binding_response, Attribute, BindingRequest, Class, Method, ParseError, TransactionId,
    MAGIC_COOKIE,
};

#[cfg(feature = "listener")]
mod limit;
#[cfg(feature = "listener")]
pub mod server;
#[cfg(feature = "listener")]
pub use server::serve;

#[cfg(all(test, feature = "listener"))]
mod load;
