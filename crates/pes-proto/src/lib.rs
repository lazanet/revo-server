//! Wire codec for the PES5 / PES6 / WE2007 lobby protocol.
//!
//! The framing described here is shared by every game in the family, which is why
//! this crate carries no game-specific logic beyond the packet id table. Handler
//! semantics differ between PES5 and PES6 and belong in the world layer.
//!
//! # Layout
//!
//! ```text
//! [ u16 id | u16 len | u32 count ]   8 bytes, big-endian
//! [ md5(header || body)          ]  16 bytes
//! [ body                         ]  len bytes
//! ```
//!
//! The whole packet is XORed with a fixed 4-byte key that restarts at index 0 for
//! each packet, so the transport holds no per-connection cipher state.
//!
//! # Broadcast cost
//!
//! `count` is a per-connection counter and it is an MD5 input, so the digest
//! differs for every recipient of a broadcast. The body does not: it starts at
//! offset 24 and `24 % 4 == 0`, so its obfuscated form is recipient-independent.
//! [`codec::SharedBody`] exploits exactly that. [`codec::FrozenPacket`] goes
//! further and caches the entire packet, but is only valid if the client ignores
//! `count`, which is an open question.

pub mod codec;
pub mod crypt;
pub mod enhanced;
pub mod framing;
pub mod identify;
pub mod kv;
pub mod kv2021;
pub mod kv_json;
pub mod title;
pub mod xor;

pub use codec::{
    decode, decode_with, encode, encode_into, encode_into_with, encode_with, DecodeError, Decoder,
    FrozenPacket, Header, Packet, SharedBody, DEFAULT_MAX_BODY, DIGEST_LEN, HEADER_LEN, PREFIX_LEN,
};
pub use crypt::{CryptError, LoginCipher};
pub use framing::{Digest, Framing};
pub use identify::{describe, identify, Candidate};
pub use kv::{KvError, KvMessage, KvValue};
pub use title::{Era, ServiceRole, Support, Title, TitleSpec};
pub use xor::{xor_in_place, xor_to_vec, XOR_KEY};

/// TCP ports the recorded session listens on. The game binaries hardcode these.
pub mod ports {
    /// PES6 gate. The client resolves `pes6gate-ec.winning-eleven.net` and
    /// connects here first. Recorded from a community MITM proxy; see
    /// `tools/capture/proxy.py`.
    pub const GATE_PES6: u16 = 8190;
    /// Second PES6 service reached through the gate.
    pub const GATE_PES6_ALT: u16 = 8191;
    pub const GAME_PES6: u16 = 10881;
    pub const MAIN_SERVICE: u16 = 20200;
    pub const NETWORK_MENU: u16 = 20201;
    pub const LOGIN_PES6: u16 = 20202;
    pub const LOGIN_WE2007: u16 = 20203;

    /// PES 2013 gate, from a 2021 capture. The PES 2010 generation used 28010;
    /// this generation moved it.
    pub const GATE_PES2013: u16 = 15010;

    /// PES 2009's four game-server ports. Observed: a recorded session
    /// listens on exactly these and answers every packet on each. Which role
    /// each plays is inferred from the server-list codes it advertises; see
    /// `docs/coverage.md`.
    pub const GATE_PES2009: u16 = 20010;
    pub const LOGIN_PES2009: u16 = 20020;
    pub const MAIN_PES2009: u16 = 20030;
    pub const NETWORK_MENU_PES2009: u16 = 20085;

    /// PES 2008's gate. READ: `PES2008.exe` pushes 11881 with
    /// `pes7pcgate-e.winning-eleven.net` (0xb1939d). The other three are told
    /// to the client by the server list and are CHOSEN.
    pub const GATE_PES2008: u16 = 11881;
    pub const LOGIN_PES2008: u16 = 11882;
    pub const MAIN_PES2008: u16 = 11883;
    pub const NETWORK_MENU_PES2008: u16 = 11884;

    /// Every port a proxy or server should listen on by default.
    pub const ALL: &[u16] = &[
        GATE_PES6,
        GATE_PES6_ALT,
        GAME_PES6,
        MAIN_SERVICE,
        NETWORK_MENU,
        LOGIN_PES6,
        LOGIN_WE2007,
    ];

    /// Human-readable service name for a port, for logs and corpus records.
    pub fn service_name(port: u16) -> &'static str {
        match port {
            GATE_PES6 => "gate",
            GATE_PES6_ALT => "gate-alt",
            GATE_PES2013 => "gate-pes2013",
            GAME_PES6 => "game",
            MAIN_SERVICE => "main",
            NETWORK_MENU => "menu",
            LOGIN_PES6 => "login-pes6",
            LOGIN_WE2007 => "login-we2007",
            GATE_PES2008 => "gate-pes2008",
            LOGIN_PES2008 => "login-pes2008",
            MAIN_PES2008 => "main-pes2008",
            NETWORK_MENU_PES2008 => "menu-pes2008",
            GATE_PES2009 => "gate-pes2009",
            LOGIN_PES2009 => "login-pes2009",
            MAIN_PES2009 => "main-pes2009",
            NETWORK_MENU_PES2009 => "menu-pes2009",
            _ => "unknown",
        }
    }
}
