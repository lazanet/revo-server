//! Blowfish-ECB, used for the login payload.
//!
//! The 0x3003 credential packet carries a Blowfish-ECB encrypted payload under a
//! key fixed in the game binary. Two fields matter, and they are read from
//! different forms of the same payload:
//!
//! - **User hash**: bytes `[32..48]` of the **ciphertext**, hex-encoded to 32
//!   characters. Registration stores that same ciphertext, so authentication is an
//!   equality comparison against a stored bearer token. No password is verified
//!   server-side. This is the constraint that shapes any external-identity
//!   integration; see `docs/pes-identity-pes5-and-scaling.md`.
//! - **Roster hash**: bytes `[48..64]` of the **plaintext**, used to check that the
//!   client's data files match the server's expectation.
//!
//! The key ships in every copy of the game, so it is a constant here
//! ([`BLOWFISH_PES6`]); [`LoginCipher::new`] still takes any key for a build
//! that uses another.

use blowfish::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use blowfish::{Blowfish, BlowfishLE};

/// Offset of the user hash within the login payload ciphertext.
pub const USER_HASH_RANGE: core::ops::Range<usize> = 32..48;
/// Offset of the roster hash within the login payload plaintext.
pub const ROSTER_HASH_RANGE: core::ops::Range<usize> = 48..64;

pub const BLOCK_LEN: usize = 8;

/// Blowfish key for the PES 2010-2013 generation, 56 bytes.
///
/// Not a secret. It ships inside every copy of the game, and all four titles of
/// that generation use the same one. Recorded here because it is what turns a
/// captured `0x0060` gate packet into readable text; see the end-to-end test in
/// `tests/pes2013_gate.rs`.
///
/// The key is hardcoded in the executable, not negotiated. That matters mainly
/// for what it says about the next generation, where a negotiated key is
/// suspected; see [`crate::Framing::PES2021`].
pub const BLOWFISH_PES2013: [u8; 56] = [
    0xd8, 0x89, 0x0a, 0xf0, 0x66, 0xc9, 0x6b, 0x40, 0xd7, 0x01, 0xae, 0xfc, 0x43, 0x6f, 0xf9, 0xfe,
    0xc9, 0x89, 0x98, 0x16, 0x7a, 0x74, 0x48, 0x3d, 0x39, 0x14, 0x73, 0x0c, 0x5c, 0x01, 0xc0, 0x3c,
    0xe2, 0x8e, 0x86, 0xe5, 0x89, 0xc4, 0xa1, 0x85, 0xf8, 0x54, 0x06, 0x51, 0xd2, 0xec, 0xa3, 0x6b,
    0x5c, 0x1a, 0x40, 0xee, 0xc5, 0xe9, 0xda, 0xae,
];

/// Blowfish key for the PES5/PES6 generation's `0x3003` login payload, 56
/// bytes.
///
/// Not a secret: the client encrypts its login with it. Observed: a real PES6
/// client's `0x3003` (2026-09-29) decrypts under this key to its own CD key,
/// the MD5 of that key and the typed password, and the version string "1.00".
/// The value comes from the recorded session's configuration.
pub const BLOWFISH_PES6: [u8; 56] = [
    0x27, 0x50, 0x1f, 0xd0, 0x4e, 0x6b, 0x82, 0xc8, 0x31, 0x02, 0x4d, 0xac, 0x5c, 0x63, 0x05, 0x22,
    0x19, 0x74, 0xde, 0xb9, 0x38, 0x8a, 0x21, 0x90, 0x1d, 0x57, 0x6c, 0xbb, 0xe2, 0xf3, 0x77, 0xef,
    0x23, 0xd7, 0x54, 0x86, 0x01, 0x0f, 0x37, 0x81, 0x9a, 0xfe, 0x6c, 0x32, 0x1a, 0x01, 0x46, 0xd2,
    0x15, 0x44, 0xec, 0x36, 0x5b, 0xf7, 0x28, 0x9a,
];

#[derive(Debug, thiserror::Error)]
pub enum CryptError {
    #[error("invalid blowfish key length: {0} bytes")]
    KeyLength(usize),
    #[error("payload length {0} is not a multiple of the 8-byte block size")]
    NotBlockAligned(usize),
}

/// Byte order within a Blowfish block.
///
/// Both exist in the wild and they are not interchangeable. Standard Blowfish
/// treats each half of a block as a big-endian `u32`; the little-endian variant
/// does not, and decrypting under the wrong one produces plausible-looking bytes
/// rather than an error.
///
/// The captured PES 2013 gate packet decrypts under [`BlowfishOrder::Standard`],
/// which is what settled this. Until that capture arrived this code used the
/// little-endian variant everywhere and nothing had noticed, because the PES6
/// login path never decrypts: it compares ciphertext bytes 32..48 directly. A
/// cipher no code path exercises can stay wrong indefinitely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlowfishOrder {
    /// Big-endian halves. Standard Blowfish, and what PES 2010-2013 uses.
    Standard,
    /// Little-endian halves.
    Little,
}

#[derive(Clone)]
enum Engine {
    Standard(Box<Blowfish>),
    Little(Box<BlowfishLE>),
}

/// Blowfish-ECB codec for login and body payloads.
#[derive(Clone)]
pub struct LoginCipher {
    inner: Engine,
}

impl LoginCipher {
    /// The cipher the PES 2010-2013 generation uses.
    ///
    /// One key for all four titles, shipped inside every copy of the game, so it
    /// is a constant rather than deployment configuration. Standard big-endian
    /// Blowfish; an earlier version of this project used the little-endian
    /// variant and nothing caught it, because the PES6 login path never
    /// decrypts.
    pub fn pes2013() -> Result<Self, CryptError> {
        Self::new(&BLOWFISH_PES2013)
    }

    /// The cipher PES5 and PES6 encrypt their `0x3003` login with.
    pub fn pes6() -> Result<Self, CryptError> {
        Self::new(&BLOWFISH_PES6)
    }

    /// The PES 2010-2013 cipher, built once for the process.
    ///
    /// A Blowfish key schedule is 521 block encryptions. A lobby join renders
    /// one notice per occupant, and building the cipher for each of them made
    /// entry cost grow with the square of the lobby (OBSERVED: the key expansion
    /// was the top frame of a sampled worker thread during a PES 2013 ramp). The
    /// schedule is read-only after construction, so one copy serves every
    /// connection and the bytes are the same as a fresh cipher's.
    pub fn pes2013_shared() -> &'static LoginCipher {
        static SHARED: std::sync::OnceLock<LoginCipher> = std::sync::OnceLock::new();
        SHARED.get_or_init(|| {
            LoginCipher::pes2013().expect("the shipped key is a valid blowfish key")
        })
    }

    /// Build a standard big-endian cipher from raw key bytes.
    ///
    /// The key comes from deployment configuration. Blowfish accepts 4 to 56 bytes.
    pub fn new(key: &[u8]) -> Result<Self, CryptError> {
        Self::with_order(key, BlowfishOrder::Standard)
    }

    /// Build a cipher with an explicit byte order.
    pub fn with_order(key: &[u8], order: BlowfishOrder) -> Result<Self, CryptError> {
        if key.is_empty() || key.len() > 56 {
            return Err(CryptError::KeyLength(key.len()));
        }
        let inner = match order {
            BlowfishOrder::Standard => Engine::Standard(Box::new(
                Blowfish::new_from_slice(key).map_err(|_| CryptError::KeyLength(key.len()))?,
            )),
            BlowfishOrder::Little => Engine::Little(Box::new(
                BlowfishLE::new_from_slice(key).map_err(|_| CryptError::KeyLength(key.len()))?,
            )),
        };
        Ok(Self { inner })
    }

    /// Decrypt in place. ECB, so every 8-byte block is independent.
    pub fn decrypt(&self, buf: &mut [u8]) -> Result<(), CryptError> {
        if !buf.len().is_multiple_of(BLOCK_LEN) {
            return Err(CryptError::NotBlockAligned(buf.len()));
        }
        for block in buf.as_chunks_mut::<BLOCK_LEN>().0 {
            match &self.inner {
                Engine::Standard(c) => c.decrypt_block(block.into()),
                Engine::Little(c) => c.decrypt_block(block.into()),
            }
        }
        Ok(())
    }

    /// Encrypt in place.
    pub fn encrypt(&self, buf: &mut [u8]) -> Result<(), CryptError> {
        if !buf.len().is_multiple_of(BLOCK_LEN) {
            return Err(CryptError::NotBlockAligned(buf.len()));
        }
        for block in buf.as_chunks_mut::<BLOCK_LEN>().0 {
            match &self.inner {
                Engine::Standard(c) => c.encrypt_block(block.into()),
                Engine::Little(c) => c.encrypt_block(block.into()),
            }
        }
        Ok(())
    }
}

/// The last buffer a caller encrypted and what it became, so the next buffer
/// of the same length can reuse every block that did not change.
///
/// Blowfish here is ECB, so a block's ciphertext depends on that block alone
/// and a reused block is byte-for-byte what encrypting it again would give.
/// A lobby notice is rendered once per occupant and the bodies differ only in
/// the request number stamped into each, so almost every block repeats.
#[derive(Debug, Default, Clone)]
pub struct BlockMemo {
    plain: Vec<u8>,
    cipher: Vec<u8>,
}

impl LoginCipher {
    /// [`LoginCipher::encrypt`], skipping blocks equal to the same block of the
    /// previous call on this memo. The result is identical to `encrypt`.
    pub fn encrypt_memo(&self, buf: &mut [u8], memo: &mut BlockMemo) -> Result<(), CryptError> {
        if !buf.len().is_multiple_of(BLOCK_LEN) {
            return Err(CryptError::NotBlockAligned(buf.len()));
        }
        let reuse = memo.plain.len() == buf.len();
        let (plain_prev, cipher_prev) = (&memo.plain, &memo.cipher);
        let mut fresh = Vec::with_capacity(buf.len());
        fresh.extend_from_slice(buf);
        if reuse {
            let mut run_start: Option<usize> = None;
            let blocks = buf.len() / BLOCK_LEN;
            for i in 0..=blocks {
                let at = i * BLOCK_LEN;
                let same =
                    i < blocks && fresh[at..at + BLOCK_LEN] == plain_prev[at..at + BLOCK_LEN];
                if same {
                    if let Some(start) = run_start.take() {
                        self.encrypt(&mut buf[start..at])?;
                    }
                    buf[at..at + BLOCK_LEN].copy_from_slice(&cipher_prev[at..at + BLOCK_LEN]);
                } else if i < blocks {
                    run_start.get_or_insert(at);
                } else if let Some(start) = run_start.take() {
                    self.encrypt(&mut buf[start..at])?;
                }
            }
        } else {
            self.encrypt(buf)?;
        }
        memo.plain = fresh;
        memo.cipher.clear();
        memo.cipher.extend_from_slice(buf);
        Ok(())
    }
}

/// Extract the user hash from a login payload, as lowercase hex.
///
/// Takes the ciphertext, not the plaintext. Returns `None` if the payload is too
/// short to contain the field.
pub fn user_hash_hex(ciphertext: &[u8]) -> Option<String> {
    let raw = ciphertext.get(USER_HASH_RANGE)?;
    Some(raw.iter().map(|b| format!("{b:02x}")).collect())
}

/// Extract the roster hash from a decrypted login payload.
pub fn roster_hash(plaintext: &[u8]) -> Option<&[u8]> {
    plaintext.get(ROSTER_HASH_RANGE)
}

/// Heuristic used by the recorded session to decide whether a roster hash is real.
///
/// A run of four zero bytes is taken to mean the client did not supply a genuine
/// MD5, so the value is treated as absent rather than as a mismatch.
pub fn roster_hash_looks_present(hash: &[u8]) -> bool {
    !hash.windows(4).any(|w| w == [0, 0, 0, 0])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher() -> LoginCipher {
        LoginCipher::new(b"test-key-material").unwrap()
    }

    #[test]
    fn encrypt_decrypt_round_trips() {
        let c = cipher();
        let original: Vec<u8> = (0..64u16).map(|i| i as u8).collect();
        let mut buf = original.clone();
        c.encrypt(&mut buf).unwrap();
        assert_ne!(buf, original);
        c.decrypt(&mut buf).unwrap();
        assert_eq!(buf, original);
    }

    #[test]
    fn memoized_encryption_equals_plain_encryption() {
        let c = cipher();
        let mut memo = BlockMemo::default();
        let base: Vec<u8> = (0..200u16).map(|i| (i * 7) as u8).collect();
        let mut variants = vec![base.clone(), base.clone()];
        for at in [0usize, 8, 100, 192, 199] {
            let mut v = base.clone();
            v[at] ^= 0x55;
            variants.push(v);
        }
        variants.push(vec![9u8; 64]);
        variants.push(vec![9u8; 64]);
        variants.push(base.clone());
        for v in variants {
            let mut want = v.clone();
            let mut got = v.clone();
            if want.len() % 8 != 0 {
                want.truncate(want.len() / 8 * 8);
                got.truncate(got.len() / 8 * 8);
            }
            c.encrypt(&mut want).unwrap();
            c.encrypt_memo(&mut got, &mut memo).unwrap();
            assert_eq!(got, want);
        }
    }

    #[test]
    fn rejects_unaligned_payload() {
        let c = cipher();
        let mut buf = vec![0u8; 63];
        assert!(matches!(
            c.decrypt(&mut buf),
            Err(CryptError::NotBlockAligned(63))
        ));
    }

    #[test]
    fn user_hash_is_thirty_two_hex_chars() {
        let payload: Vec<u8> = (0..64u16).map(|i| i as u8).collect();
        let hex = user_hash_hex(&payload).unwrap();
        assert_eq!(hex.len(), 32);
        assert!(hex
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    #[test]
    fn short_payload_yields_no_fields() {
        assert!(user_hash_hex(&[0u8; 8]).is_none());
        assert!(roster_hash(&[0u8; 8]).is_none());
    }

    #[test]
    fn zero_run_marks_roster_hash_absent() {
        assert!(!roster_hash_looks_present(&[1, 2, 0, 0, 0, 0, 7, 8]));
        assert!(roster_hash_looks_present(&[1, 2, 3, 0, 0, 0, 7, 8]));
    }
}
