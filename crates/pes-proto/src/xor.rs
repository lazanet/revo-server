//! Wire obfuscation.
//!
//! Every packet is XORed with a fixed repeating 4-byte key. The key index restarts
//! at 0 for each packet, so the transform is stateless and holds no per-connection
//! cipher offset. See `docs/architecture-review.md` section 2.
//!
//! The word-wise path exists for the ARMv6 target, which has no NEON unit. It uses
//! `from_le_bytes`/`to_le_bytes` so the result is identical on any host endianness.

/// The PES5 / PES6 / WE2007 obfuscation key.
pub const XOR_KEY: [u8; 4] = [0xa6, 0x77, 0x95, 0x7c];

/// XOR `buf` in place with the PES5/PES6 key, starting at key index 0.
#[inline]
pub fn xor_in_place(buf: &mut [u8]) {
    xor_in_place_with(buf, XOR_KEY)
}

/// XOR `buf` in place with `key`, starting at key index 0.
///
/// This is the whole-packet transform. Because the key restarts per packet, this is
/// the only variant the wire format needs; `xor_in_place_from_with` exists for
/// callers working on a region that does not begin on a key boundary.
///
/// The key is a parameter rather than a constant because every Konami title in this
/// family appears to use the same cyclic 4-byte scheme with a different key. See
/// `docs/pes-multi-version-architecture.md`.
#[inline]
pub fn xor_in_place_with(buf: &mut [u8], key: [u8; 4]) {
    let key_word = u32::from_le_bytes(key);
    let len = buf.len();
    let (words, tail) = buf.as_chunks_mut::<4>();
    for c in words {
        *c = (u32::from_le_bytes(*c) ^ key_word).to_le_bytes();
    }
    // Tail of at most three bytes, starting at the first offset the word loop did
    // not cover.
    let base = len - tail.len();
    for (i, b) in tail.iter_mut().enumerate() {
        *b ^= key[(base + i) % 4];
    }
}

/// XOR `buf` in place with the PES5/PES6 key, as if it began at `key_offset`.
#[inline]
pub fn xor_in_place_from(buf: &mut [u8], key_offset: usize) {
    xor_in_place_from_with(buf, XOR_KEY, key_offset)
}

/// XOR `buf` in place with `key`, as if it began at absolute key index `key_offset`.
///
/// When `key_offset % 4 == 0` this is equivalent to [`xor_in_place_with`], which is
/// why a send path at offset 0 and a receive path at offset 8 produce identical
/// bytes.
#[inline]
pub fn xor_in_place_from_with(buf: &mut [u8], key: [u8; 4], key_offset: usize) {
    if key_offset.is_multiple_of(4) {
        xor_in_place_with(buf, key);
        return;
    }
    for (i, b) in buf.iter_mut().enumerate() {
        *b ^= key[(key_offset + i) % 4];
    }
}

/// Allocating convenience wrapper around [`xor_in_place`].
pub fn xor_to_vec(src: &[u8]) -> Vec<u8> {
    let mut v = src.to_vec();
    xor_in_place(&mut v);
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference implementation: one byte at a time, no word tricks.
    fn xor_naive(buf: &mut [u8], key_offset: usize) {
        for (i, b) in buf.iter_mut().enumerate() {
            *b ^= XOR_KEY[(key_offset + i) % 4];
        }
    }

    #[test]
    fn word_path_matches_naive_at_every_length() {
        for len in 0..=260usize {
            let src: Vec<u8> = (0..len).map(|i| (i * 31 + 7) as u8).collect();
            let mut fast = src.clone();
            let mut slow = src.clone();
            xor_in_place(&mut fast);
            xor_naive(&mut slow, 0);
            assert_eq!(fast, slow, "mismatch at len {len}");
        }
    }

    #[test]
    fn offset_path_matches_naive_at_every_offset() {
        for offset in 0..8usize {
            for len in 0..=64usize {
                let src: Vec<u8> = (0..len).map(|i| (i * 17 + 3) as u8).collect();
                let mut fast = src.clone();
                let mut slow = src.clone();
                xor_in_place_from(&mut fast, offset);
                xor_naive(&mut slow, offset);
                assert_eq!(fast, slow, "mismatch at offset {offset} len {len}");
            }
        }
    }

    #[test]
    fn transform_is_its_own_inverse() {
        let src: Vec<u8> = (0..200).map(|i| (i * 13) as u8).collect();
        let mut v = src.clone();
        xor_in_place(&mut v);
        assert_ne!(v, src, "obfuscation should change the bytes");
        xor_in_place(&mut v);
        assert_eq!(v, src);
    }

    /// The property the broadcast optimization in `codec::SharedBody` depends on:
    /// a packet body always begins at offset 24, and 24 % 4 == 0, so the obfuscated
    /// body is independent of the header that precedes it.
    #[test]
    fn body_obfuscation_is_independent_of_offset_24() {
        let body: Vec<u8> = (0..100).map(|i| (i * 7) as u8).collect();
        let mut standalone = body.clone();
        xor_in_place(&mut standalone);
        let mut in_context = body.clone();
        xor_in_place_from(&mut in_context, crate::codec::PREFIX_LEN);
        assert_eq!(standalone, in_context);
    }
}
