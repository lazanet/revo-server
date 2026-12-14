//! Non-Steam identities for the Steam titles (PES 2017 to PES 2021).
//!
//! A copy of the game that does not run under Steam reports whatever Steam id
//! its replacement `steam_api` was built with, often one shared by every copy,
//! and a self-chosen id is spoofable. This module is the server side of the
//! alternative: the panel issues an account an id of its own and a secret, the
//! client's hook (`tools/dnshook`) reports that id as its Steam id and puts a
//! ticket in the place of the Steam session ticket, and the gate accepts the
//! login only if the ticket was made with the secret.
//!
//! # The id range (CHOSEN)
//!
//! A SteamID64 is `universe(8) | type(4) | instance(20) | account(32)`. Every
//! id a player holds has universe 1 (public); the other universes Steam
//! defines are 2 (beta), 3 (internal) and 4 (dev), and no player id carries
//! them. Issued ids use universe 7, type 1 (individual), instance 1 (desktop):
//! the top 32 bits are [`PREFIX`], `0x0710_0001`, so they can never equal a real
//! player's id. Universe 7 keeps the top bit clear, so the id still fits a
//! signed 64-bit integer. The account part is at least [`ACCOUNT_FLOOR`]
//! (`0xC000_0000`): the games derive their player id from the low 32 bits
//! (`pes_era_keyvalue::account::title_pid`), and Steam account numbers are
//! far below 2^31, so an issued id's player id cannot collide with a Steam
//! player's.
//!
//! # The ticket (CHOSEN)
//!
//! ASCII text, so it survives whatever encoding the client puts a ticket in
//! (raw, hex or base64 in the `ticket` form field; [`decode_field`] tries
//! each):
//!
//! `NSID1:<id>:<unix seconds>:<nonce, 16 hex>:<HMAC-SHA256 hex>`
//!
//! The MAC covers everything before it, keyed by the secret's ASCII bytes, so
//! the id, the time and the nonce cannot be changed without the secret.
//!
//! # Replay resistance
//!
//! The Steam login step carries nothing fresh from the server: the HTTP request
//! is sent before the challenge code is asked for. The ticket therefore carries
//! the client's clock and a nonce, and the server holds each to two rules: the
//! time must be within [`TicketChecker::window_secs`] of the server's, and a
//! nonce seen from one address is refused from any other. A ticket copied off
//! the wire is useless from a different address within the window, and useless
//! after it. It is still usable from the same address inside the window, and by
//! an attacker who relays it before the player's own request arrives, because
//! a client that retries an authentication must be allowed to present the same
//! ticket twice. The TCP `CMD_LOGIN` that follows carries no ticket and is
//! bound to this step by id and time only.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use hmac::{Hmac, Mac};
use sha2::Sha256;

/// The top 32 bits of every issued id. See the module docs.
pub const PREFIX: u64 = 0x0710_0001;

/// The lowest account number issued. See the module docs.
pub const ACCOUNT_FLOOR: u32 = 0xC000_0000;

/// The ticket's leading tag, which also versions its layout.
pub const TICKET_TAG: &str = "NSID1";

/// Default for [`TicketChecker::window_secs`]. CHOSEN: wide enough for a
/// player's clock being a few minutes off, narrow enough that a captured
/// ticket expires before it is of use.
pub const DEFAULT_WINDOW_SECS: u64 = 600;

/// Whether `id` lies in the range the panel issues from.
pub fn is_nonsteam_id(id: u64) -> bool {
    id >> 32 == PREFIX && (id & 0xffff_ffff) as u32 >= ACCOUNT_FLOOR
}

/// [`is_nonsteam_id`] for a decimal id as the gate sees it.
pub fn is_nonsteam_decimal(id: &str) -> bool {
    id.parse::<u64>().is_ok_and(is_nonsteam_id)
}

/// A new id: [`PREFIX`] and a random account number at or above
/// [`ACCOUNT_FLOOR`]. The caller checks it is unused.
pub fn generate_id() -> u64 {
    let mut raw = [0u8; 4];
    getrandom::fill(&mut raw).expect("the operating system has a random source");
    let span = u64::from(u32::MAX - ACCOUNT_FLOOR) + 1;
    let account = u64::from(ACCOUNT_FLOOR) + u64::from(u32::from_le_bytes(raw)) % span;
    (PREFIX << 32) | account
}

/// A new secret: 32 random bytes as lowercase hex.
pub fn generate_secret() -> String {
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).expect("the operating system has a random source");
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

fn mac(secret: &str, signed: &str) -> Hmac<Sha256> {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(secret.as_bytes())
        .expect("HMAC accepts a key of any length");
    mac.update(signed.as_bytes());
    mac
}

/// The ticket text for one login. Used by tests, and the reference for the
/// client hook's own implementation (its tests carry the same vector).
pub fn build_ticket(id: u64, secret: &str, unix_secs: u64, nonce: &str) -> String {
    let signed = format!("{TICKET_TAG}:{id}:{unix_secs}:{nonce}");
    let tag = mac(secret, &signed).finalize().into_bytes();
    let hex: String = tag.iter().map(|b| format!("{b:02x}")).collect();
    format!("{signed}:{hex}")
}

/// Why a ticket was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicketError {
    /// Not a ticket of this format.
    Malformed,
    /// Names a different id than the login does.
    WrongId,
    /// No secret is issued for that id.
    UnknownId,
    /// The MAC does not verify.
    BadMac,
    /// Outside the time window.
    Stale,
    /// The nonce was used from another address.
    Replayed,
}

/// The ticket text inside a `ticket` form field, whichever way the client
/// encoded it: the text itself, its hex, or its base64. `None` when the field
/// is none of those.
pub fn decode_field(field: &str) -> Option<String> {
    let field = percent_decode(field.trim());
    let field = field.as_str();
    if field.starts_with(TICKET_TAG) {
        return Some(field.to_string());
    }
    if field.len().is_multiple_of(2) && field.bytes().all(|b| b.is_ascii_hexdigit()) {
        let bytes: Option<Vec<u8>> = (0..field.len() / 2)
            .map(|i| u8::from_str_radix(&field[2 * i..2 * i + 2], 16).ok())
            .collect();
        if let Some(text) = bytes.and_then(|b| String::from_utf8(b).ok()) {
            if text.starts_with(TICKET_TAG) {
                return Some(text);
            }
        }
    }
    let decoded = base64_decode(field)?;
    String::from_utf8(decoded)
        .ok()
        .filter(|t| t.starts_with(TICKET_TAG))
}

/// `%XX` escapes undone. A `+` is left alone: a base64 ticket may carry one,
/// and nothing else in the field is a space.
pub(crate) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if let Some(v) = text
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' | b' ' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Records kept by the replay cache. CHOSEN: a bound on what a flood of
/// tickets can cost.
const MAX_NONCES: usize = 50_000;

/// `(id, nonce)` to the ticket's time and the address that first used it.
type SeenNonces = HashMap<(u64, String), (u64, Option<IpAddr>)>;

/// Checks tickets against the issued secrets and remembers their nonces.
/// Clones share the nonce record.
#[derive(Clone)]
pub struct TicketChecker {
    window_secs: u64,
    seen: Arc<Mutex<SeenNonces>>,
    signed: crate::signed::SignedChecker,
}

impl Default for TicketChecker {
    fn default() -> Self {
        Self::new(DEFAULT_WINDOW_SECS)
    }
}

impl std::fmt::Debug for TicketChecker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TicketChecker")
            .field("window_secs", &self.window_secs)
            .finish_non_exhaustive()
    }
}

impl TicketChecker {
    pub fn new(window_secs: u64) -> Self {
        Self {
            window_secs,
            seen: Arc::default(),
            signed: Default::default(),
        }
    }

    /// The checker for the Ed25519 `NSID2` ticket. It shares this checker's
    /// lifetime so one value held by every listener covers both formats.
    pub fn signed(&self) -> &crate::signed::SignedChecker {
        &self.signed
    }

    pub fn window_secs(&self) -> u64 {
        self.window_secs
    }

    /// Verify the `ticket` form field for a login naming `claimed_id`.
    /// `secret` is what the account table holds for that id (`None` when
    /// nothing is issued), `now` the server's Unix seconds, `peer` the
    /// connection's address.
    pub fn verify(
        &self,
        field: &str,
        claimed_id: u64,
        secret: Option<&str>,
        now: u64,
        peer: Option<IpAddr>,
    ) -> Result<(), TicketError> {
        let text = decode_field(field).ok_or(TicketError::Malformed)?;
        let parts: Vec<&str> = text.split(':').collect();
        let [tag, id, ts, nonce, tag_hex] = parts[..] else {
            return Err(TicketError::Malformed);
        };
        if tag != TICKET_TAG || nonce.len() != 16 || !nonce.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(TicketError::Malformed);
        }
        let id: u64 = id.parse().map_err(|_| TicketError::Malformed)?;
        let ts: u64 = ts.parse().map_err(|_| TicketError::Malformed)?;
        if id != claimed_id {
            return Err(TicketError::WrongId);
        }
        let secret = secret.ok_or(TicketError::UnknownId)?;
        let given: Vec<u8> = (0..tag_hex.len() / 2)
            .map_while(|i| u8::from_str_radix(tag_hex.get(2 * i..2 * i + 2)?, 16).ok())
            .collect();
        if tag_hex.len() != 64 || given.len() != 32 {
            return Err(TicketError::Malformed);
        }
        let signed = format!("{TICKET_TAG}:{id}:{ts}:{nonce}");
        // `verify_slice` compares in constant time.
        if mac(secret, &signed).verify_slice(&given).is_err() {
            return Err(TicketError::BadMac);
        }
        if now.abs_diff(ts) > self.window_secs {
            return Err(TicketError::Stale);
        }
        let mut seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        if seen.len() >= MAX_NONCES {
            let window = self.window_secs;
            seen.retain(|_, (at, _)| now.abs_diff(*at) <= window);
            if seen.len() >= MAX_NONCES {
                seen.clear();
            }
        }
        let key = (id, nonce.to_ascii_lowercase());
        match seen.get(&key) {
            Some((_, first)) if first.is_some() && peer.is_some() && *first != peer => {
                Err(TicketError::Replayed)
            }
            Some(_) => Ok(()),
            None => {
                seen.insert(key, (ts, peer));
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    const NONCE: &str = "0123456789abcdef";

    fn id() -> u64 {
        (PREFIX << 32) | 0xC000_1234
    }

    /// The same vector `tools/dnshook/src/nonsteam.rs` asserts, so the two
    /// implementations cannot drift apart.
    #[test]
    fn the_reference_ticket_is_stable() {
        assert_eq!(
            build_ticket(id(), SECRET, 1_700_000_000, NONCE),
            "NSID1:508906765409063476:1700000000:0123456789abcdef:\
             8fcf1735eaaa6b7a07c707577f9cb0faef97ae9530890523f691568ee84bc154"
        );
    }

    #[test]
    fn issued_ids_are_in_range_and_real_ones_are_not() {
        for _ in 0..200 {
            assert!(is_nonsteam_id(generate_id()));
        }
        assert!(!is_nonsteam_id(0x0110_0001_0000_0000 | 141_458_799));
        assert!(!is_nonsteam_id(0x0110_0001_0000_0000 | 0xC000_0000));
        assert!(!is_nonsteam_id(292_733_975_847_239_680));
        assert!(!is_nonsteam_id((PREFIX << 32) | 5));
        assert!(generate_id() < 1 << 63);
    }

    #[test]
    fn a_good_ticket_verifies_in_every_encoding() {
        let now = 1_700_000_000;
        let ticket = build_ticket(id(), SECRET, now, NONCE);
        let hex: String = ticket.bytes().map(|b| format!("{b:02x}")).collect();
        for field in [ticket.clone(), hex] {
            let c = TicketChecker::default();
            assert_eq!(c.verify(&field, id(), Some(SECRET), now, None), Ok(()));
        }
        let c = TicketChecker::default();
        assert_eq!(
            c.verify(
                &base64_encode(ticket.as_bytes()),
                id(),
                Some(SECRET),
                now,
                None
            ),
            Ok(())
        );
    }

    fn base64_encode(bytes: &[u8]) -> String {
        const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
            for i in 0..4 {
                if i <= chunk.len() {
                    out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    #[test]
    fn a_percent_encoded_field_verifies() {
        let now = 1_700_000_000;
        let ticket = build_ticket(id(), SECRET, now, NONCE).replace(':', "%3A");
        let c = TicketChecker::default();
        assert_eq!(c.verify(&ticket, id(), Some(SECRET), now, None), Ok(()));
    }

    #[test]
    fn a_wrong_secret_is_refused() {
        let now = 1_700_000_000;
        let ticket = build_ticket(id(), "not the secret", now, NONCE);
        let c = TicketChecker::default();
        assert_eq!(
            c.verify(&ticket, id(), Some(SECRET), now, None),
            Err(TicketError::BadMac)
        );
    }

    #[test]
    fn an_altered_ticket_is_refused() {
        let now = 1_700_000_000;
        let ticket = build_ticket(id(), SECRET, now, NONCE).replace(":17000", ":17001");
        let c = TicketChecker::default();
        assert_eq!(
            c.verify(&ticket, id(), Some(SECRET), now, None),
            Err(TicketError::BadMac)
        );
    }

    #[test]
    fn a_ticket_for_another_id_is_refused() {
        let now = 1_700_000_000;
        let ticket = build_ticket(id(), SECRET, now, NONCE);
        let c = TicketChecker::default();
        assert_eq!(
            c.verify(&ticket, id() + 1, Some(SECRET), now, None),
            Err(TicketError::WrongId)
        );
        assert_eq!(
            c.verify(&ticket, id(), None, now, None),
            Err(TicketError::UnknownId)
        );
    }

    #[test]
    fn a_ticket_outside_the_window_is_refused() {
        let now = 1_700_000_000;
        let ticket = build_ticket(id(), SECRET, now, NONCE);
        let c = TicketChecker::new(60);
        assert_eq!(
            c.verify(&ticket, id(), Some(SECRET), now + 61, None),
            Err(TicketError::Stale)
        );
        assert_eq!(
            c.verify(&ticket, id(), Some(SECRET), now - 61, None),
            Err(TicketError::Stale)
        );
        assert_eq!(
            c.verify(&ticket, id(), Some(SECRET), now + 60, None),
            Ok(())
        );
    }

    #[test]
    fn a_ticket_is_refused_from_another_address_but_not_the_same_one() {
        let now = 1_700_000_000;
        let ticket = build_ticket(id(), SECRET, now, NONCE);
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        let b: IpAddr = "192.0.2.2".parse().unwrap();
        let c = TicketChecker::default();
        assert_eq!(c.verify(&ticket, id(), Some(SECRET), now, Some(a)), Ok(()));
        assert_eq!(c.verify(&ticket, id(), Some(SECRET), now, Some(a)), Ok(()));
        assert_eq!(
            c.verify(&ticket, id(), Some(SECRET), now, Some(b)),
            Err(TicketError::Replayed)
        );
    }

    #[test]
    fn rubbish_is_malformed() {
        let c = TicketChecker::default();
        for field in ["", "aabbcc", "NSID1:1:2:3", "NSID1:x:2:0123456789abcdef:00"] {
            assert_eq!(
                c.verify(field, id(), Some(SECRET), 1, None),
                Err(TicketError::Malformed),
                "{field}"
            );
        }
    }
}
