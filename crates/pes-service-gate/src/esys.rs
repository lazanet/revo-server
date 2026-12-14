//! The Fox Engine's compressed asset container.
//!
//! Two bytes of version, a flag byte whose bit 0 selects zlib, the literal
//! `WESYS`, then the compressed and decompressed sizes as little-endian `u32`,
//! then the payload. Sixteen bytes of header in all.
//!
//! **Observed.** The layout was read out of real CPK archives across PES 2013,
//! 2017 and 2021 while extracting them (see `tools/cpk-list.py`, which had to
//! learn that only bytes 3..8 are fixed), and PES 2017's own reader agrees:
//! `0x38506a4` rejects anything shorter than sixteen bytes or without the magic
//! at offset 3, `0x3850754` reads the zlib flag as bit 0 of the byte at offset
//! 2, and `0x3850734` puts the payload at offset 0x10.
//!
//! **The terms endpoints do not serve this.** They did, briefly, on the reading
//! that a retail client's 1.79 GiB allocation came from offset 0x0c of a
//! container it expected. Disassembling the task that fetches them showed
//! otherwise: it reads the body as a C string, so a container's leading NUL
//! byte reads as no document at all. See `docs/pes2017-terms.md`. This encoder
//! is kept because the format is real and the asset endpoints that carry
//! packed data still need it.

use flate2::write::ZlibEncoder;
use flate2::Compression;
use std::io::Write as _;

/// Bytes before the payload.
pub const HEADER_LEN: usize = 16;

/// Bit 0 of the flag byte: the payload is zlib.
const FLAG_ZLIB: u8 = 0x01;

/// Wrap a payload in a zlib ESYS container.
///
/// The decompressed size is what the client allocates from, so it is written
/// from the payload this function was handed rather than from anything the
/// caller claims separately. There is no way for the two to disagree.
pub fn wrap(payload: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::best());
    encoder
        .write_all(payload)
        .expect("writing to a Vec cannot fail");
    let compressed = encoder.finish().expect("writing to a Vec cannot fail");

    let mut out = Vec::with_capacity(HEADER_LEN + compressed.len());
    out.extend_from_slice(&[0x00, 0x00, FLAG_ZLIB]);
    out.extend_from_slice(b"WESYS");
    out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&compressed);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The four things a reader checks, in the order `tools/cpk-list.py` learned
    /// to check them.
    #[test]
    fn the_header_is_the_shape_a_reader_looks_for() {
        let blob = wrap(b"terms");
        assert_eq!(&blob[3..8], b"WESYS", "only these five bytes are fixed");
        assert_eq!(blob[2] & FLAG_ZLIB, FLAG_ZLIB, "bit 0 says zlib");
        let compressed = u32::from_le_bytes(blob[8..12].try_into().unwrap()) as usize;
        let decompressed = u32::from_le_bytes(blob[12..16].try_into().unwrap()) as usize;
        assert_eq!(decompressed, 5, "offset 0x0c is what the client allocates");
        assert_eq!(compressed, blob.len() - HEADER_LEN);
    }

    /// The field that crashed a retail client is the one worth pinning: it has
    /// to be the payload's length and nothing else.
    #[test]
    fn the_decompressed_size_is_the_payload_length() {
        for len in [0usize, 1, 200, 4096] {
            let payload = vec![b'x'; len];
            let blob = wrap(&payload);
            let declared = u32::from_le_bytes(blob[12..16].try_into().unwrap()) as usize;
            assert_eq!(declared, len, "offset 0x0c for a {len}-byte payload");
        }
    }

    #[test]
    fn the_payload_inflates_back() {
        use flate2::read::ZlibDecoder;
        use std::io::Read as _;
        let text = b"This server offers no terms on anyone else's behalf.";
        let blob = wrap(text);
        let mut out = Vec::new();
        ZlibDecoder::new(&blob[HEADER_LEN..])
            .read_to_end(&mut out)
            .expect("inflates");
        assert_eq!(out, text);
    }
}
