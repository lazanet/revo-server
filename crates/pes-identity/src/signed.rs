//! The signed login ticket, `NSID2`: an Ed25519 signature made on the
//! player's PC with a key the server has bound to their Steam id.
//!
//! Wire layout (CHOSEN, a fixed contract with the client hook):
//!
//! `NSID2:<steam id, decimal>:<unix seconds>:<nonce, 16 lowercase hex>:<signature, base64url>`
//!
//! The signature covers the ASCII text before the last colon, no trailing
//! newline. Keys and signatures are raw Ed25519 (RFC 8032) written as
//! base64url without padding: 32 bytes is 43 characters, 64 bytes is 86.
//!
//! It goes where the Steam ticket goes in `CMD_AUTH_STEAM`, in the same
//! encodings the older `NSID1` ticket accepts (text, hex, base64).
//!
//! `NSID2B` is the first-use form for an id already linked on the panel: the
//! public key rides in the ticket, inside the signed bytes, and the server
//! binds it when the account has no active key (see
//! [`SignedChecker::verify_first_use`]):
//!
//! `NSID2B:<id>:<unix seconds>:<nonce>:<signature, base64url>:<public key, base64url>`
//!
//! signed over `NSID2B:<id>:<unix seconds>:<nonce>:<public key>`.
//!
//! A plain ticket is accepted when all of these hold (CHOSEN):
//!
//! 1. its time is within [`WINDOW_SECS`] of the server's clock;
//! 2. its nonce has not been accepted for that Steam id in the last
//!    [`NONCE_TTL_SECS`];
//! 3. at least one non-revoked key bound to the id verifies the signature.
//!
//! A nonce is recorded only once the signature has verified, so a stranger
//! cannot use up another player's nonces.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use ring::signature::{Ed25519KeyPair, UnparsedPublicKey, ED25519};

/// The ticket's leading tag, which also versions its layout.
pub const TICKET_TAG: &str = "NSID2";

/// The first-use ticket's tag. See the module docs.
pub const FIRST_USE_TAG: &str = "NSID2B";

/// Whether decoded ticket text is the first-use form.
pub fn is_first_use(text: &str) -> bool {
    text.starts_with("NSID2B:")
}

/// How far the ticket's time may be from the server's, either way.
pub const WINDOW_SECS: u64 = 300;

/// How long an accepted nonce is remembered.
pub const NONCE_TTL_SECS: u64 = 900;

/// Entries the replay record holds before expired ones are dropped. CHOSEN:
/// a bound on what a flood of valid tickets can cost.
const MAX_NONCES: usize = 50_000;

/// A public key bound to a Steam id, as the account table holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundKey {
    /// The row id, so a successful login can note which key was used.
    pub id: i64,
    pub public: [u8; 32],
}

/// Why a signed ticket was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignedError {
    /// Not a ticket of this format.
    Malformed,
    /// Names a different id than the login does.
    WrongId,
    /// Outside the time window.
    Stale,
    /// No non-revoked key is bound to the id.
    NoKey,
    /// No bound key verifies the signature.
    BadSignature,
    /// The nonce was accepted for this id within [`NONCE_TTL_SECS`].
    Replayed,
}

/// The first-use ticket for one login: like [`build_ticket`] with the public
/// key inside the signed bytes and appended.
pub fn build_first_use_ticket(seed: &[u8; 32], id: u64, unix_secs: u64, nonce: &str) -> String {
    let public = b64url_encode(&public_key_of(seed));
    let signed = format!("{FIRST_USE_TAG}:{id}:{unix_secs}:{nonce}:{public}");
    let pair = Ed25519KeyPair::from_seed_unchecked(seed).expect("a 32-byte seed is a valid key");
    let sig = pair.sign(signed.as_bytes());
    format!(
        "{FIRST_USE_TAG}:{id}:{unix_secs}:{nonce}:{}:{public}",
        b64url_encode(sig.as_ref())
    )
}

/// The ticket text for one login, signed with `seed` (the 32-byte private
/// key). The reference for the client's own implementation.
pub fn build_ticket(seed: &[u8; 32], id: u64, unix_secs: u64, nonce: &str) -> String {
    let signed = format!("{TICKET_TAG}:{id}:{unix_secs}:{nonce}");
    let pair = Ed25519KeyPair::from_seed_unchecked(seed).expect("a 32-byte seed is a valid key");
    let sig = pair.sign(signed.as_bytes());
    format!("{signed}:{}", b64url_encode(sig.as_ref()))
}

/// The public key for a seed, raw.
pub fn public_key_of(seed: &[u8; 32]) -> [u8; 32] {
    use ring::signature::KeyPair;
    let pair = Ed25519KeyPair::from_seed_unchecked(seed).expect("a 32-byte seed is a valid key");
    pair.public_key()
        .as_ref()
        .try_into()
        .expect("an Ed25519 public key is 32 bytes")
}

/// base64url without padding.
pub fn b64url_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, b)| acc | u32::from(*b) << (16 - 8 * i));
        let chars = chunk.len() + 1;
        for i in 0..chars {
            out.push(ALPHABET[(n >> (18 - 6 * i)) as usize & 63] as char);
        }
    }
    out
}

/// Strict inverse of [`b64url_encode`]: the url-safe alphabet only, no
/// padding, and no stray trailing bits.
pub fn b64url_decode(text: &str) -> Option<Vec<u8>> {
    if text.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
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
    (acc == 0).then_some(out)
}

/// A public key from its 43-character text.
pub fn parse_public_key(text: &str) -> Option<[u8; 32]> {
    if text.len() != 43 {
        return None;
    }
    b64url_decode(text)?.try_into().ok()
}

/// The ticket text inside a `ticket` form field, whichever way the client
/// encoded it: the text itself, its hex, or its base64. `None` when the field
/// is none of those. The counterpart of
/// [`crate::nonsteam::decode_field`] for this format.
pub fn decode_field(field: &str) -> Option<String> {
    let field = crate::nonsteam::percent_decode(field.trim());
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
    let decoded = crate::nonsteam::base64_decode(field)?;
    String::from_utf8(decoded)
        .ok()
        .filter(|t| t.starts_with(TICKET_TAG))
}

/// `(id, nonce)` to the Unix time it was accepted.
pub(crate) type SeenNonces = HashMap<(u64, String), u64>;

/// The replay record. Clones share it.
#[derive(Clone, Default)]
pub struct SignedChecker {
    seen: Arc<Mutex<SeenNonces>>,
}

impl std::fmt::Debug for SignedChecker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignedChecker").finish_non_exhaustive()
    }
}

impl SignedChecker {
    /// Verify the `ticket` form field for a login naming `claimed_id`
    /// against the keys bound to it. Returns the id of the key that
    /// verified.
    pub fn verify(
        &self,
        field: &str,
        claimed_id: u64,
        keys: &[BoundKey],
        now: u64,
    ) -> Result<i64, SignedError> {
        let text = decode_field(field).ok_or(SignedError::Malformed)?;
        let parts: Vec<&str> = text.split(':').collect();
        let [tag, id, ts, nonce, sig] = parts[..] else {
            return Err(SignedError::Malformed);
        };
        if tag != TICKET_TAG || !valid_nonce(nonce) || sig.len() != 86 {
            return Err(SignedError::Malformed);
        }
        let id: u64 = id.parse().map_err(|_| SignedError::Malformed)?;
        let ts: u64 = ts.parse().map_err(|_| SignedError::Malformed)?;
        let sig = b64url_decode(sig).ok_or(SignedError::Malformed)?;
        if id != claimed_id {
            return Err(SignedError::WrongId);
        }
        if now.abs_diff(ts) > WINDOW_SECS {
            return Err(SignedError::Stale);
        }
        if keys.is_empty() {
            return Err(SignedError::NoKey);
        }
        let signed = format!("{TICKET_TAG}:{id}:{ts}:{nonce}");
        let key = keys
            .iter()
            .find(|k| {
                UnparsedPublicKey::new(&ED25519, &k.public)
                    .verify(signed.as_bytes(), &sig)
                    .is_ok()
            })
            .ok_or(SignedError::BadSignature)?;
        self.remember(id, nonce, now)?;
        Ok(key.id)
    }

    /// Verify a first-use ticket (`NSID2B`) for a login naming `claimed_id`:
    /// the layout, the time window, the signature under the public key the
    /// ticket carries, and the nonce. Returns that public key's text. Whether
    /// the id may be bound is the account table's decision, not this one's.
    pub fn verify_first_use(
        &self,
        field: &str,
        claimed_id: u64,
        now: u64,
    ) -> Result<String, SignedError> {
        let text = decode_field(field).ok_or(SignedError::Malformed)?;
        let parts: Vec<&str> = text.split(':').collect();
        let [tag, id, ts, nonce, sig, public] = parts[..] else {
            return Err(SignedError::Malformed);
        };
        if tag != FIRST_USE_TAG || !valid_nonce(nonce) || sig.len() != 86 {
            return Err(SignedError::Malformed);
        }
        let id: u64 = id.parse().map_err(|_| SignedError::Malformed)?;
        let ts: u64 = ts.parse().map_err(|_| SignedError::Malformed)?;
        let sig = b64url_decode(sig).ok_or(SignedError::Malformed)?;
        let key = parse_public_key(public).ok_or(SignedError::Malformed)?;
        if id != claimed_id {
            return Err(SignedError::WrongId);
        }
        if now.abs_diff(ts) > WINDOW_SECS {
            return Err(SignedError::Stale);
        }
        let signed = format!("{FIRST_USE_TAG}:{id}:{ts}:{nonce}:{public}");
        UnparsedPublicKey::new(&ED25519, &key)
            .verify(signed.as_bytes(), &sig)
            .map_err(|_| SignedError::BadSignature)?;
        self.remember(id, nonce, now)?;
        Ok(public.to_string())
    }

    fn remember(&self, id: u64, nonce: &str, now: u64) -> Result<(), SignedError> {
        let mut seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        if seen.len() >= MAX_NONCES {
            seen.retain(|_, at| now.abs_diff(*at) <= NONCE_TTL_SECS);
            if seen.len() >= MAX_NONCES {
                seen.clear();
            }
        }
        let record = (id, nonce.to_string());
        if seen
            .get(&record)
            .is_some_and(|at| now.abs_diff(*at) <= NONCE_TTL_SECS)
        {
            return Err(SignedError::Replayed);
        }
        seen.insert(record, now);
        Ok(())
    }
}

fn valid_nonce(nonce: &str) -> bool {
    nonce.len() == 16
        && nonce
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    const PUBLIC_HEX: &str = "03a107bff3ce10be1d70dd18e74bc09967e4d6309ba50d5f1ddc8664125531b8";
    const PUBLIC: &str = "A6EHv_POEL4dcN0Y50vAmWfk1jCbpQ1fHdyGZBJVMbg";
    const ID: u64 = 76561198000000042;
    const TIME: u64 = 1795000000;
    const NONCE: &str = "0123456789abcdef";
    const SIGNATURE_HEX: &str = "d5477327c061eea76135807463ba5cd16d9fd9726d3ee87dccbf7126fe42ad78\
                                 92e6b89ebbdbcfa899bf0bab2070c38a815581f531b73a732a98f52e37cb490c";
    const SIGNATURE: &str =
        "1UdzJ8Bh7qdhNYB0Y7pc0W2f2XJtPuh9zL9xJv5CrXiS5rieu9vPqJm_C6sgcMOKgVWB9TG3OnMqmPUuN8tJDA";
    const TICKET: &str = "NSID2:76561198000000042:1795000000:0123456789abcdef:\
                          1UdzJ8Bh7qdhNYB0Y7pc0W2f2XJtPuh9zL9xJv5CrXiS5rieu9vPqJm_C6sgcMOKgVWB9TG3OnMqmPUuN8tJDA";

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    fn seed() -> [u8; 32] {
        unhex(SEED).try_into().unwrap()
    }

    fn key() -> BoundKey {
        BoundKey {
            id: 7,
            public: unhex(PUBLIC_HEX).try_into().unwrap(),
        }
    }

    #[test]
    fn the_spec_vector_is_reproduced_byte_for_byte() {
        assert_eq!(public_key_of(&seed()).to_vec(), unhex(PUBLIC_HEX));
        assert_eq!(b64url_encode(&public_key_of(&seed())), PUBLIC);
        assert_eq!(parse_public_key(PUBLIC), Some(key().public));
        let ticket = build_ticket(&seed(), ID, TIME, NONCE);
        assert_eq!(ticket, TICKET);
        assert!(ticket.ends_with(SIGNATURE));
        assert_eq!(b64url_decode(SIGNATURE).unwrap(), unhex(SIGNATURE_HEX));
        assert_eq!(b64url_encode(&unhex(SIGNATURE_HEX)), SIGNATURE);
        assert_eq!(ticket.len(), 138);
    }

    #[test]
    fn the_spec_ticket_verifies_in_every_encoding() {
        let hex: String = TICKET.bytes().map(|b| format!("{b:02x}")).collect();
        for field in [TICKET.to_string(), hex] {
            let c = SignedChecker::default();
            assert_eq!(c.verify(&field, ID, &[key()], TIME), Ok(7));
        }
    }

    const FIRST_SIGNATURE: &str =
        "mDGHv4M6e7YB49CNBoANj1T1Djutu-XQM8aHzYfdwPQMhdcS_tryPNUghoKjAQpA68zusUDSYdKnFxPUc3bUDA";

    #[test]
    fn the_first_use_vector_is_reproduced_and_verifies() {
        let ticket = build_first_use_ticket(&seed(), ID, TIME, NONCE);
        assert_eq!(
            ticket,
            format!("NSID2B:{ID}:{TIME}:{NONCE}:{FIRST_SIGNATURE}:{PUBLIC}")
        );
        let c = SignedChecker::default();
        assert_eq!(
            c.verify_first_use(&ticket, ID, TIME),
            Ok(PUBLIC.to_string())
        );
        assert_eq!(
            c.verify_first_use(&ticket, ID, TIME),
            Err(SignedError::Replayed)
        );
        // It is not a plain ticket.
        assert_eq!(
            SignedChecker::default().verify(&ticket, ID, &[key()], TIME),
            Err(SignedError::Malformed)
        );
    }

    #[test]
    fn a_first_use_ticket_with_a_swapped_key_or_stale_time_is_refused() {
        let ticket = build_first_use_ticket(&seed(), ID, TIME, NONCE);
        let other = b64url_encode(&public_key_of(&[9; 32]));
        let swapped = ticket.replace(PUBLIC, &other);
        let c = SignedChecker::default();
        assert_eq!(
            c.verify_first_use(&swapped, ID, TIME),
            Err(SignedError::BadSignature)
        );
        assert_eq!(
            c.verify_first_use(&ticket, ID, TIME + 301),
            Err(SignedError::Stale)
        );
        assert_eq!(
            c.verify_first_use(&ticket, ID + 1, TIME),
            Err(SignedError::WrongId)
        );
    }

    #[test]
    fn a_wrong_signature_is_refused() {
        let bad = TICKET.replace(":1UdzJ8", ":2UdzJ8");
        let c = SignedChecker::default();
        assert_eq!(
            c.verify(&bad, ID, &[key()], TIME),
            Err(SignedError::BadSignature)
        );
        // Another key's signature over the same text.
        let other = build_ticket(&[9; 32], ID, TIME, NONCE);
        assert_eq!(
            c.verify(&other, ID, &[key()], TIME),
            Err(SignedError::BadSignature)
        );
        // A changed field breaks the signature.
        let moved = TICKET.replace("1795000000", "1795000001");
        assert_eq!(
            c.verify(&moved, ID, &[key()], TIME),
            Err(SignedError::BadSignature)
        );
    }

    #[test]
    fn a_replayed_nonce_is_refused_for_fifteen_minutes() {
        let c = SignedChecker::default();
        assert_eq!(c.verify(TICKET, ID, &[key()], TIME), Ok(7));
        assert_eq!(
            c.verify(TICKET, ID, &[key()], TIME + 1),
            Err(SignedError::Replayed)
        );
        // Out of the time window the ticket is stale before the nonce is looked at.
        assert_eq!(
            c.verify(TICKET, ID, &[key()], TIME + 901),
            Err(SignedError::Stale)
        );
        // A fresh nonce passes.
        let next = build_ticket(&seed(), ID, TIME, "fedcba9876543210");
        assert_eq!(c.verify(&next, ID, &[key()], TIME), Ok(7));
    }

    #[test]
    fn a_failed_check_does_not_use_up_the_nonce() {
        let c = SignedChecker::default();
        assert_eq!(c.verify(TICKET, ID, &[], TIME), Err(SignedError::NoKey));
        assert_eq!(c.verify(TICKET, ID, &[key()], TIME), Ok(7));
    }

    #[test]
    fn the_time_window_is_three_hundred_seconds_either_way() {
        for (now, ok) in [
            (TIME + 300, true),
            (TIME - 300, true),
            (TIME + 301, false),
            (TIME - 301, false),
        ] {
            let c = SignedChecker::default();
            let got = c.verify(TICKET, ID, &[key()], now);
            if ok {
                assert_eq!(got, Ok(7), "now={now}");
            } else {
                assert_eq!(got, Err(SignedError::Stale), "now={now}");
            }
        }
    }

    #[test]
    fn no_bound_key_and_another_id_are_refused() {
        let c = SignedChecker::default();
        assert_eq!(c.verify(TICKET, ID, &[], TIME), Err(SignedError::NoKey));
        assert_eq!(
            c.verify(TICKET, ID + 1, &[key()], TIME),
            Err(SignedError::WrongId)
        );
    }

    #[test]
    fn any_bound_key_may_verify() {
        let other = BoundKey {
            id: 3,
            public: public_key_of(&[5; 32]),
        };
        let c = SignedChecker::default();
        assert_eq!(c.verify(TICKET, ID, &[other, key()], TIME), Ok(7));
    }

    #[test]
    fn malformed_tickets_are_refused() {
        let c = SignedChecker::default();
        for field in [
            "",
            "NSID2",
            "NSID2:1:2:3:4",
            &TICKET[..137],
            &TICKET.replace("0123456789abcdef", "0123456789ABCDEF"),
            &TICKET.replace("NSID2", "NSID1"),
        ] {
            assert_eq!(
                c.verify(field, ID, &[key()], TIME),
                Err(SignedError::Malformed),
                "{field}"
            );
        }
    }

    #[test]
    fn base64url_round_trips_and_rejects_the_wrong_alphabet() {
        for n in 0..40u8 {
            let bytes: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37)).collect();
            assert_eq!(b64url_decode(&b64url_encode(&bytes)), Some(bytes));
        }
        assert_eq!(b64url_decode("ab+/"), None);
        assert_eq!(b64url_decode("abcd="), None);
        assert_eq!(b64url_decode("a"), None);
    }
}
