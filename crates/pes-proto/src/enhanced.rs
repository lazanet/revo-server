//! The "enhanced" AES frame of the PES 2018 generation.
//!
//! PES 2018 keeps PES 2017's plain frame (see [`crate::codec`]) and adds a second
//! one for four packet ids. Everything here is READ from the client's own code
//! (`docs/pes2018-aes.md` has the addresses); nothing is guessed except what is
//! marked CHOSEN.
//!
//! ```text
//! offset  size
//!   0      2   id, big-endian: 0x1060, 0x1070, 0x1071 or 0x1072     (clear)
//!   2      2   len, big-endian: padded payload length, 1..=0x410    (clear)
//!   4     16   IV for AES-256-CBC                                   (clear)
//!  20      4   counter, big-endian                                  \
//!  24     32   SHA-256 over bytes 0..24 followed by the padded payload > AES-256-CBC
//!  56    len   payload, padded                                      /
//! ```
//!
//! Bytes 20 to the end are one CBC message under the session key, with the IV
//! from bytes 4..20 and no cipher-level padding, so `len + 36` is a multiple of
//! 16. The payload is padded PKCS#7 style to make that so. Unlike the plain frame
//! there is no 4-byte XOR, no MD5 and no Blowfish.
//!
//! The ids are the plain ids with bit 0x1000 set: 0x60 is the command envelope
//! and 0x70/0x71/0x72 are the first, middle and last part of a split message.

use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes256;
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq;

/// Bytes before the payload.
pub const HEADER_LEN: usize = 0x38;
/// Bytes of the header that are neither encrypted nor the digest: id, len, IV.
pub const CLEAR_LEN: usize = 20;
/// Header bytes the digest covers ahead of the payload.
pub const DIGEST_COVERS: usize = 24;
pub const IV_LEN: usize = 16;
pub const DIGEST_LEN: usize = 32;
pub const BLOCK: usize = 16;
/// Session key length. The client builds the AES cipher only when the key it was
/// given is exactly this long.
pub const KEY_LEN: usize = 32;
/// Largest padded payload one frame carries (the receiver rejects more).
pub const MAX_PAYLOAD: usize = 0x410;

pub const ID_COMMAND: u16 = 0x1060;
pub const ID_FIRST: u16 = 0x1070;
pub const ID_MORE: u16 = 0x1071;
pub const ID_LAST: u16 = 0x1072;

/// The plain ids the client accepts, after undoing the XOR on its first two
/// bytes (the client's classifier lists exactly these eight).
pub const PLAIN_IDS: [u16; 8] = [0x10, 0x20, 0x21, 0x22, 0x60, 0x70, 0x71, 0x72];

/// The first two wire bytes of the plain frame are XORed with this prefix of the
/// frame key; the enhanced frame is not XORed.
pub const PLAIN_ID_XOR: [u8; 2] = [0x5b, 0x9f];

pub const fn is_enhanced_id(id: u16) -> bool {
    matches!(id, ID_COMMAND | ID_FIRST | ID_MORE | ID_LAST)
}

/// Which frame a packet starting with these two bytes is, the way the client
/// decides (plain ids first, then the four enhanced ones), or `None` when the
/// client would close the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    Plain(u16),
    Enhanced(u16),
}

pub fn classify(first_two: [u8; 2]) -> Option<FrameKind> {
    let plain = u16::from_be_bytes([
        first_two[0] ^ PLAIN_ID_XOR[0],
        first_two[1] ^ PLAIN_ID_XOR[1],
    ]);
    if PLAIN_IDS.contains(&plain) {
        return Some(FrameKind::Plain(plain));
    }
    let raw = u16::from_be_bytes(first_two);
    is_enhanced_id(raw).then_some(FrameKind::Enhanced(raw))
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EnhancedError {
    #[error("id {0:#06x} is not an enhanced id")]
    BadId(u16),
    #[error("payload length {0} is zero or over the {MAX_PAYLOAD:#x} limit")]
    BadLength(usize),
    #[error("length {0} plus 36 is not a multiple of 16")]
    Misaligned(usize),
    #[error("digest mismatch")]
    Digest,
    #[error("session key must be {KEY_LEN} bytes, got {0}")]
    KeyLength(usize),
    #[error("key is not valid base64")]
    KeyEncoding,
}

/// The 256-bit key a server hands the client in `CMD_SET_CURRENTPLAYER`'s reply.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionKey([u8; KEY_LEN]);

impl std::fmt::Debug for SessionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionKey(..)")
    }
}

impl SessionKey {
    pub fn new(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    pub fn from_slice(b: &[u8]) -> Result<Self, EnhancedError> {
        <[u8; KEY_LEN]>::try_from(b)
            .map(Self)
            .map_err(|_| EnhancedError::KeyLength(b.len()))
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    /// The text for the reply's `key` field: standard base64 with padding. The
    /// client's decoder (0x1415dc6e0) reads that alphabet, skips CR and LF and
    /// stops on `=`.
    pub fn to_field(&self) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(self.0)
    }

    /// The `key_size` field to send with [`Self::to_field`]: the decoded length.
    pub const fn field_size() -> u32 {
        KEY_LEN as u32
    }

    pub fn from_field(text: &str) -> Result<Self, EnhancedError> {
        use base64::Engine as _;
        let clean: String = text.chars().filter(|c| *c != '\r' && *c != '\n').collect();
        let raw = base64::engine::general_purpose::STANDARD
            .decode(clean.as_bytes())
            .map_err(|_| EnhancedError::KeyEncoding)?;
        Self::from_slice(&raw)
    }
}

/// One decoded enhanced frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub id: u16,
    pub counter: u32,
    pub iv: [u8; IV_LEN],
    /// The payload with its padding removed.
    pub payload: Vec<u8>,
}

/// Pad so that `len + 36` is a multiple of 16, PKCS#7 style (CHOSEN: always at
/// least one byte, a full block when already aligned, so the receiver's strip
/// rule is never ambiguous; the client strips whichever it finds).
pub fn pad(payload: &[u8]) -> Vec<u8> {
    let n = BLOCK - ((payload.len() + 36) % BLOCK);
    let mut v = Vec::with_capacity(payload.len() + n);
    v.extend_from_slice(payload);
    v.resize(payload.len() + n, n as u8);
    v
}

/// The client's strip rule (0x1415dad50): if the last byte `b` is at most 16 and
/// the last `b` bytes all equal `b`, drop them; otherwise keep everything.
pub fn unpad(padded: &[u8]) -> &[u8] {
    let Some(&b) = padded.last() else {
        return padded;
    };
    let n = b as usize;
    if n <= BLOCK && n <= padded.len() && padded[padded.len() - n..].iter().all(|&x| x == b) {
        &padded[..padded.len() - n]
    } else {
        padded
    }
}

fn cbc_encrypt(key: &SessionKey, iv: &[u8; IV_LEN], data: &mut [u8]) {
    let c = Aes256::new(GenericArray::from_slice(&key.0));
    let mut prev = *iv;
    for blk in data.as_chunks_mut::<BLOCK>().0 {
        for (b, p) in blk.iter_mut().zip(prev.iter()) {
            *b ^= p;
        }
        c.encrypt_block(GenericArray::from_mut_slice(&mut blk[..]));
        prev.copy_from_slice(&blk[..]);
    }
}

fn cbc_decrypt(key: &SessionKey, iv: &[u8; IV_LEN], data: &mut [u8]) {
    let c = Aes256::new(GenericArray::from_slice(&key.0));
    let mut prev = *iv;
    for blk in data.as_chunks_mut::<BLOCK>().0 {
        let mut cur = [0u8; BLOCK];
        cur.copy_from_slice(&blk[..]);
        c.decrypt_block(GenericArray::from_mut_slice(&mut blk[..]));
        for (b, p) in blk.iter_mut().zip(prev.iter()) {
            *b ^= p;
        }
        prev = cur;
    }
}

fn digest(header24: &[u8], padded: &[u8]) -> [u8; DIGEST_LEN] {
    let mut h = Sha256::new();
    h.update(header24);
    h.update(padded);
    h.finalize().into()
}

/// Build an enhanced frame. `iv` is the client's per-message random value
/// (CHOSEN for a server: any 16 bytes, a fresh random one per frame).
pub fn encode(
    key: &SessionKey,
    id: u16,
    counter: u32,
    iv: [u8; IV_LEN],
    payload: &[u8],
) -> Result<Vec<u8>, EnhancedError> {
    if !is_enhanced_id(id) {
        return Err(EnhancedError::BadId(id));
    }
    let padded = pad(payload);
    if payload.is_empty() || padded.len() > MAX_PAYLOAD {
        return Err(EnhancedError::BadLength(payload.len()));
    }
    let mut out = Vec::with_capacity(HEADER_LEN + padded.len());
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&(padded.len() as u16).to_be_bytes());
    out.extend_from_slice(&iv);
    out.extend_from_slice(&counter.to_be_bytes());
    let d = digest(&out[..DIGEST_COVERS], &padded);
    out.extend_from_slice(&d);
    out.extend_from_slice(&padded);
    cbc_encrypt(key, &iv, &mut out[CLEAR_LEN..]);
    Ok(out)
}

/// Total bytes of the enhanced frame at the start of `buf`, once its first four
/// bytes are in.
pub fn frame_len(buf: &[u8]) -> Option<usize> {
    (buf.len() >= 4).then(|| HEADER_LEN + u16::from_be_bytes([buf[2], buf[3]]) as usize)
}

/// Decode one enhanced frame from the start of `buf`. `Ok(None)` means more
/// bytes are needed; on success the second value is the bytes consumed.
pub fn decode(key: &SessionKey, buf: &[u8]) -> Result<Option<(Frame, usize)>, EnhancedError> {
    if buf.len() < 4 {
        return Ok(None);
    }
    let id = u16::from_be_bytes([buf[0], buf[1]]);
    if !is_enhanced_id(id) {
        return Err(EnhancedError::BadId(id));
    }
    let len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
    if len == 0 || len > MAX_PAYLOAD {
        return Err(EnhancedError::BadLength(len));
    }
    if !(len + 36).is_multiple_of(BLOCK) {
        return Err(EnhancedError::Misaligned(len));
    }
    let total = HEADER_LEN + len;
    if buf.len() < total {
        return Ok(None);
    }
    let mut iv = [0u8; IV_LEN];
    iv.copy_from_slice(&buf[4..CLEAR_LEN]);
    let mut body = buf[CLEAR_LEN..total].to_vec();
    cbc_decrypt(key, &iv, &mut body);
    // body: counter(4) | digest(32) | padded payload(len)
    let counter = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
    let mut header24 = [0u8; DIGEST_COVERS];
    header24[..CLEAR_LEN].copy_from_slice(&buf[..CLEAR_LEN]);
    header24[CLEAR_LEN..].copy_from_slice(&body[..4]);
    let padded = &body[4 + DIGEST_LEN..];
    let want = digest(&header24, padded);
    if !bool::from(want.ct_eq(&body[4..4 + DIGEST_LEN])) {
        return Err(EnhancedError::Digest);
    }
    Ok(Some((
        Frame {
            id,
            counter,
            iv,
            payload: unpad(padded).to_vec(),
        },
        total,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    fn test_key() -> SessionKey {
        SessionKey::from_slice(&hex(
            "603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4",
        ))
        .unwrap()
    }

    /// NIST SP 800-38A F.2.5: the cipher mode the client selects is CBC
    /// (`ChainingModeCBC` at 0x1424cdf68) over AES (`AES` at 0x1424ce0a0).
    #[test]
    fn cbc_matches_the_published_aes256_vector() {
        let iv: [u8; 16] = hex("000102030405060708090a0b0c0d0e0f").try_into().unwrap();
        let mut data = hex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
        cbc_encrypt(&test_key(), &iv, &mut data);
        assert_eq!(
            data,
            hex("f58c4c04d6e5f1ba779eabfb5f7bfbd69cfc4e967edb808d679f777bc6702c7d")
        );
        cbc_decrypt(&test_key(), &iv, &mut data);
        assert_eq!(
            data,
            hex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51")
        );
    }

    /// The client's digest routine initialises with 0x6a09e667, 0xbb67ae85, ...
    /// (0x1411ef1f0) and returns 0x20 bytes: plain SHA-256.
    #[test]
    fn digest_is_plain_sha256() {
        let d: [u8; 32] = Sha256::digest(b"abc").into();
        assert_eq!(
            d.to_vec(),
            hex("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
    }

    #[test]
    fn classify_follows_the_clients_order() {
        // Plain 0x0060 on the wire is 0x0060 XOR 5b 9f.
        assert_eq!(classify([0x5b, 0xff]), Some(FrameKind::Plain(0x60)));
        assert_eq!(classify([0x5b, 0x8f]), Some(FrameKind::Plain(0x10)));
        assert_eq!(classify([0x10, 0x60]), Some(FrameKind::Enhanced(0x1060)));
        assert_eq!(classify([0x10, 0x72]), Some(FrameKind::Enhanced(0x1072)));
        assert_eq!(classify([0x10, 0x73]), None);
        assert_eq!(classify([0x00, 0x60]), None);
    }

    #[test]
    fn padding_aligns_len_plus_36_and_strips() {
        for n in 0..70usize {
            let p: Vec<u8> = (0..n as u8).collect();
            let padded = pad(&p);
            assert_eq!((padded.len() + 36) % 16, 0);
            assert!(padded.len() > p.len() && padded.len() - p.len() <= 16);
            assert_eq!(unpad(&padded), &p[..]);
        }
    }

    #[test]
    fn strip_rule_keeps_data_that_is_not_padding() {
        assert_eq!(unpad(&[1, 2, 3, 4]), &[1, 2, 3, 4]);
        assert_eq!(unpad(&[1, 2, 3, 3]), &[1, 2, 3, 3]);
        assert_eq!(unpad(&[1, 3, 3, 3]), &[1]);
        assert_eq!(unpad(&[9, 0x11]), &[9, 0x11]);
        assert_eq!(unpad(&[]), &[] as &[u8]);
    }

    #[test]
    fn frame_layout_and_roundtrip() {
        let key = test_key();
        let iv: [u8; 16] = hex("101112131415161718191a1b1c1d1e1f").try_into().unwrap();
        let payload = b"\x88\xa5msgid\xb0CMD_GET_SVRLIST".to_vec();
        let wire = encode(&key, ID_COMMAND, 0x01020304, iv, &payload).unwrap();
        // Clear part: id, padded length, IV.
        assert_eq!(&wire[..2], &[0x10, 0x60]);
        let len = u16::from_be_bytes([wire[2], wire[3]]) as usize;
        assert_eq!((len + 36) % 16, 0);
        assert_eq!(&wire[4..20], &iv);
        assert_eq!(wire.len(), HEADER_LEN + len);
        assert_eq!(frame_len(&wire), Some(wire.len()));
        // The counter is not in the clear.
        assert_ne!(&wire[20..24], &0x01020304u32.to_be_bytes());
        let (f, used) = decode(&key, &wire).unwrap().unwrap();
        assert_eq!(used, wire.len());
        assert_eq!(f.id, ID_COMMAND);
        assert_eq!(f.counter, 0x01020304);
        assert_eq!(f.iv, iv);
        assert_eq!(f.payload, payload);
    }

    #[test]
    fn partial_frames_wait_and_trailing_bytes_are_left() {
        let key = test_key();
        let wire = encode(&key, ID_FIRST, 1, [7; 16], b"hello").unwrap();
        assert_eq!(decode(&key, &wire[..3]).unwrap(), None);
        assert_eq!(decode(&key, &wire[..wire.len() - 1]).unwrap(), None);
        let mut two = wire.clone();
        two.extend_from_slice(&wire);
        let (_, used) = decode(&key, &two).unwrap().unwrap();
        assert_eq!(used, wire.len());
    }

    #[test]
    fn tampering_and_wrong_keys_fail_the_digest() {
        let key = test_key();
        let wire = encode(&key, ID_COMMAND, 9, [3; 16], b"payload bytes").unwrap();
        let mut bad = wire.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(decode(&key, &bad), Err(EnhancedError::Digest));
        let mut bad_iv = wire.clone();
        bad_iv[5] ^= 1;
        assert_eq!(decode(&key, &bad_iv), Err(EnhancedError::Digest));
        let other = SessionKey::new([9; 32]);
        assert_eq!(decode(&other, &wire), Err(EnhancedError::Digest));
    }

    #[test]
    fn length_rules_match_the_receiver() {
        let key = test_key();
        assert!(matches!(
            encode(&key, 0x60, 0, [0; 16], b"x"),
            Err(EnhancedError::BadId(0x60))
        ));
        assert!(matches!(
            encode(&key, ID_COMMAND, 0, [0; 16], b""),
            Err(EnhancedError::BadLength(0))
        ));
        assert!(encode(&key, ID_COMMAND, 0, [0; 16], &vec![1; MAX_PAYLOAD]).is_err());
        let mut w = encode(&key, ID_COMMAND, 0, [0; 16], b"abc").unwrap();
        w[3] = w[3].wrapping_add(1);
        assert!(matches!(
            decode(&key, &w),
            Err(EnhancedError::Misaligned(_))
        ));
        w[2] = 0x08;
        assert!(matches!(decode(&key, &w), Err(EnhancedError::BadLength(_))));
    }

    #[test]
    fn key_field_is_base64_of_32_bytes() {
        let k = test_key();
        let text = k.to_field();
        assert_eq!(text.len(), 44);
        assert_eq!(SessionKey::from_field(&text).unwrap(), k);
        // The client skips line breaks.
        let split = format!("{}\r\n{}", &text[..20], &text[20..]);
        assert_eq!(SessionKey::from_field(&split).unwrap(), k);
        assert_eq!(SessionKey::field_size(), 32);
        assert!(matches!(
            SessionKey::from_field("AAAA"),
            Err(EnhancedError::KeyLength(3))
        ));
    }
}
