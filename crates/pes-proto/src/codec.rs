//! Packet framing.
//!
//! Wire layout, all integers big-endian:
//!
//! ```text
//! offset  size  field
//!      0     2  id
//!      2     2  body length
//!      4     4  count        (per-connection counter, an MD5 input)
//!      8    16  md5(header || body)
//!     24     n  body
//! ```
//!
//! The whole packet is then XORed with the key in [`crate::xor`].
//!
//! `count` sits inside the digest, so a packet sent to several recipients has a
//! different MD5 for each. MD5 is Merkle-Damgard and `count` lands in the first
//! 64-byte block, so no chaining state can be reused across recipients either.
//! [`SharedBody`] captures what *can* be shared: the obfuscated body bytes.

use hmac::{Hmac, Mac};
use md5::{Digest as _, Md5};
use subtle::ConstantTimeEq;

type HmacMd5 = Hmac<Md5>;

use crate::framing::{Digest, Framing};
use crate::xor;

/// Size of the packet header.
pub const HEADER_LEN: usize = 8;
/// Size of the MD5 digest field.
pub const DIGEST_LEN: usize = 16;
/// Bytes preceding the body: header plus digest.
pub const PREFIX_LEN: usize = HEADER_LEN + DIGEST_LEN;

/// Default cap on body length.
///
/// The length field is an attacker-controlled `u16`, so a decoder must bound it
/// before allocating. Observed traffic stays far below this.
pub const DEFAULT_MAX_BODY: usize = 8 * 1024;

/// Packet header.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Header {
    pub id: u16,
    pub len: u16,
    pub count: u32,
}

impl Header {
    #[inline]
    pub fn to_bytes(self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[0..2].copy_from_slice(&self.id.to_be_bytes());
        out[2..4].copy_from_slice(&self.len.to_be_bytes());
        out[4..8].copy_from_slice(&self.count.to_be_bytes());
        out
    }

    #[inline]
    pub fn from_bytes(b: &[u8; HEADER_LEN]) -> Self {
        Self {
            id: u16::from_be_bytes([b[0], b[1]]),
            len: u16::from_be_bytes([b[2], b[3]]),
            count: u32::from_be_bytes([b[4], b[5], b[6], b[7]]),
        }
    }
}

/// A decoded packet.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Packet {
    pub id: u16,
    pub count: u32,
    pub body: Vec<u8>,
}

impl Packet {
    pub fn new(id: u16, count: u32, body: impl Into<Vec<u8>>) -> Self {
        Self {
            id,
            count,
            body: body.into(),
        }
    }

    /// Total wire size this packet will occupy.
    pub fn wire_len(&self) -> usize {
        PREFIX_LEN + self.body.len()
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DecodeError {
    #[error("body length {len} exceeds maximum {max}")]
    BodyTooLong { len: usize, max: usize },
    #[error("md5 mismatch: header declares {declared:02x?}, body hashes to {computed:02x?}")]
    Checksum {
        declared: [u8; DIGEST_LEN],
        computed: [u8; DIGEST_LEN],
    },
}

/// Compute the digest a packet with this header and body must carry.
///
/// Returns `None` for a framing that carries no digest.
#[inline]
fn compute_digest(d: &Digest, header: &[u8; HEADER_LEN], body: &[u8]) -> Option<[u8; DIGEST_LEN]> {
    match d {
        Digest::None => None,
        Digest::Md5 => {
            let mut h = Md5::new();
            h.update(header);
            h.update(body);
            Some(h.finalize().into())
        }
        Digest::HmacMd5 { key } => {
            let mut m =
                <HmacMd5 as Mac>::new_from_slice(key).expect("hmac accepts a key of any length");
            m.update(header);
            m.update(body);
            Some(m.finalize().into_bytes().into())
        }
    }
}

/// The digest to write on an outbound packet.
///
/// Differs from [`compute_digest`] in one case: when the framing carries a digest
/// field but [`Framing::sign_outbound`] is off, the field is written at its full
/// width filled with zeros instead of being computed. Removing the field would
/// change the frame layout and the client would not recognise it; filling it with
/// zeros has been done in production for years (inferred).
///
/// The decode path deliberately does not call this. Inbound packets are verified
/// under [`compute_digest`] whatever this server chooses to send.
#[inline]
fn outbound_digest(
    f: &Framing,
    header: &[u8; HEADER_LEN],
    body: &[u8],
) -> Option<[u8; DIGEST_LEN]> {
    if !f.sign_outbound {
        return match f.digest {
            Digest::None => None,
            _ => Some([0u8; DIGEST_LEN]),
        };
    }
    compute_digest(&f.digest, header, body)
}

/// Encode one packet and append it to `out`.
///
/// Appending rather than returning a buffer is deliberate: it is what lets a
/// connection accumulate several packets and flush them in one write. See
/// `docs/architecture-review.md` section 4.
///
/// # Panics
/// If `body` is longer than `u16::MAX`. Callers building packets from untrusted
/// input should check first; server-generated bodies are far below the limit.
pub fn encode_into(out: &mut Vec<u8>, id: u16, count: u32, body: &[u8]) {
    encode_into_with(out, &Framing::PES6, id, count, body)
}

/// Encode one packet under explicit framing parameters and append it to `out`.
pub fn encode_into_with(out: &mut Vec<u8>, f: &Framing, id: u16, count: u32, body: &[u8]) {
    let len = u16::try_from(body.len()).expect("packet body exceeds u16::MAX");
    let header = Header { id, len, count }.to_bytes();

    let start = out.len();
    out.reserve(f.prefix_len() + body.len());
    out.extend_from_slice(&header);
    if let Some(d) = outbound_digest(f, &header, body) {
        out.extend_from_slice(&d);
    }
    out.extend_from_slice(body);
    // The key restarts per packet, so obfuscate only the region just written.
    xor::xor_in_place_with(&mut out[start..], f.key);
}

/// Encode one packet into a fresh buffer.
pub fn encode(id: u16, count: u32, body: &[u8]) -> Vec<u8> {
    encode_with(&Framing::PES6, id, count, body)
}

/// Encode one packet under explicit framing parameters, into a fresh buffer.
pub fn encode_with(f: &Framing, id: u16, count: u32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(f.prefix_len() + body.len());
    encode_into_with(&mut out, f, id, count, body);
    out
}

/// Attempt to decode one packet from the front of `buf`.
///
/// `buf` holds raw obfuscated wire bytes. Returns `Ok(None)` when more bytes are
/// needed, or the packet together with the number of bytes it consumed.
pub fn decode(buf: &[u8], max_body: usize) -> Result<Option<(Packet, usize)>, DecodeError> {
    decode_with(buf, &Framing::PES6, max_body)
}

/// Attempt to decode one packet under explicit framing parameters.
pub fn decode_with(
    buf: &[u8],
    f: &Framing,
    max_body: usize,
) -> Result<Option<(Packet, usize)>, DecodeError> {
    if buf.len() < HEADER_LEN {
        return Ok(None);
    }

    // Deobfuscate just the header first, so an oversized length is rejected before
    // any allocation happens.
    let mut header_bytes = [0u8; HEADER_LEN];
    header_bytes.copy_from_slice(&buf[..HEADER_LEN]);
    xor::xor_in_place_with(&mut header_bytes, f.key);
    let header = Header::from_bytes(&header_bytes);

    let body_len = header.len as usize;
    if body_len > max_body {
        return Err(DecodeError::BodyTooLong {
            len: body_len,
            max: max_body,
        });
    }

    let prefix = f.prefix_len();
    let total = prefix + body_len;
    if buf.len() < total {
        return Ok(None);
    }

    let mut body = buf[prefix..total].to_vec();
    xor::xor_in_place_from_with(&mut body, f.key, prefix);

    if let Some(computed) = compute_digest(&f.digest, &header_bytes, &body) {
        let mut declared = [0u8; DIGEST_LEN];
        declared.copy_from_slice(&buf[HEADER_LEN..PREFIX_LEN]);
        xor::xor_in_place_from_with(&mut declared, f.key, HEADER_LEN);

        // Constant-time comparison: a digest check that leaks timing is an oracle.
        if !bool::from(computed.ct_eq(&declared)) {
            return Err(DecodeError::Checksum { declared, computed });
        }
    }

    Ok(Some((
        Packet {
            id: header.id,
            count: header.count,
            body,
        },
        total,
    )))
}

/// A body encoded once and reused across every recipient of a broadcast.
///
/// The body always begins at offset [`PREFIX_LEN`] (24), and `24 % 4 == 0`, so its
/// obfuscated form does not depend on the header in front of it. That makes the
/// obfuscated body shareable. The header and digest still have to be produced per
/// recipient because they depend on that recipient's `count`.
///
/// Per recipient this costs one MD5 over header plus body, and one memcpy of the
/// pre-obfuscated body.
#[derive(Clone, Debug)]
pub struct SharedBody {
    plain: Vec<u8>,
    obfuscated: Vec<u8>,
}

impl SharedBody {
    pub fn new(body: Vec<u8>) -> Self {
        Self::with_key(body, xor::XOR_KEY)
    }

    /// Pre-obfuscate under an explicit key, for a non-PES6 framing.
    pub fn with_key(body: Vec<u8>, key: [u8; 4]) -> Self {
        let mut obfuscated = body.clone();
        xor::xor_in_place_with(&mut obfuscated, key);
        Self {
            plain: body,
            obfuscated,
        }
    }

    pub fn len(&self) -> usize {
        self.plain.len()
    }

    pub fn is_empty(&self) -> bool {
        self.plain.is_empty()
    }

    /// Append this body to `out` as a packet addressed to one recipient.
    ///
    /// Produces bytes identical to [`encode_into`] with the same arguments; the
    /// `shared_body_matches_plain_encode` test enforces that.
    pub fn encode_into(&self, out: &mut Vec<u8>, id: u16, count: u32) {
        self.encode_into_with(out, &Framing::PES6, id, count)
    }

    /// Append this body as a packet under explicit framing parameters.
    ///
    /// The shared obfuscated body is only valid for a framing whose body offset is
    /// 4-byte aligned, which every attested preset satisfies.
    pub fn encode_into_with(&self, out: &mut Vec<u8>, f: &Framing, id: u16, count: u32) {
        debug_assert_eq!(f.prefix_len() % 4, 0, "{} body is not key-aligned", f.name);
        let len = u16::try_from(self.plain.len()).expect("packet body exceeds u16::MAX");
        let header = Header { id, len, count }.to_bytes();

        let mut header_obf = header;
        xor::xor_in_place_with(&mut header_obf, f.key);

        out.reserve(f.prefix_len() + self.obfuscated.len());
        out.extend_from_slice(&header_obf);
        if let Some(mut d) = outbound_digest(f, &header, &self.plain) {
            xor::xor_in_place_from_with(&mut d, f.key, HEADER_LEN);
            out.extend_from_slice(&d);
        }
        out.extend_from_slice(&self.obfuscated);
    }
}

/// A fully pre-encoded packet, reduced to a single memcpy per send.
///
/// This is only correct if the client ignores the `count` header field, since every
/// recipient receives the same counter value. Whether that holds is the phase 0.5
/// experiment in `docs/architecture-review.md` section 11. Until it is answered,
/// use [`SharedBody`].
#[derive(Clone, Debug)]
pub struct FrozenPacket {
    wire: Vec<u8>,
}

impl FrozenPacket {
    pub fn new(id: u16, count: u32, body: &[u8]) -> Self {
        Self {
            wire: encode(id, count, body),
        }
    }

    pub fn wire_len(&self) -> usize {
        self.wire.len()
    }

    #[inline]
    pub fn encode_into(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.wire);
    }
}

/// Incremental decoder over a byte stream.
///
/// Holds a read cursor rather than re-slicing from the front, so feeding a stream
/// costs linear time overall. The captured implementation re-slices on every
/// packet, which is quadratic in the number of packets buffered.
#[derive(Debug)]
pub struct Decoder {
    buf: Vec<u8>,
    /// Offset of the first undecoded byte in `buf`.
    read: usize,
    max_body: usize,
    framing: Framing,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_BODY)
    }
}

impl Decoder {
    /// A decoder for [`Framing::PES6`].
    ///
    /// Convenient and a trap: a decoder built this way rejects every frame of a
    /// title whose key differs, and rejecting a frame closes the connection
    /// without a reply. Anything serving more than one title wants
    /// [`Decoder::with_framing`] with the framing of the title it is serving.
    pub fn new(max_body: usize) -> Self {
        Self::with_framing(Framing::PES6, max_body)
    }

    pub fn with_framing(framing: Framing, max_body: usize) -> Self {
        Self {
            buf: Vec::new(),
            read: 0,
            max_body,
            framing,
        }
    }

    /// Bytes buffered but not yet decoded.
    pub fn pending(&self) -> usize {
        self.buf.len() - self.read
    }

    pub fn feed(&mut self, data: &[u8]) {
        // Reclaim consumed space before growing, so a long-lived connection does
        // not accumulate a buffer full of already-decoded bytes.
        if self.read > 0 && self.read == self.buf.len() {
            self.buf.clear();
            self.read = 0;
        } else if self.read >= 4096 {
            self.buf.drain(..self.read);
            self.read = 0;
        }
        self.buf.extend_from_slice(data);
    }

    /// Decode the next complete packet, if one is buffered.
    pub fn next_packet(&mut self) -> Result<Option<Packet>, DecodeError> {
        match decode_with(&self.buf[self.read..], &self.framing, self.max_body)? {
            Some((pkt, consumed)) => {
                self.read += consumed;
                Ok(Some(pkt))
            }
            None => Ok(None),
        }
    }
}
