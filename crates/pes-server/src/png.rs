//! A minimal PNG writer: 8-bit RGBA, no interlacing, one zlib stream. Only the
//! web panel's avatar images use it, so it takes no filtering and no options.

use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::{Compression, Crc};

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    out.extend(kind);
    out.extend(data);
    let mut crc = Crc::new();
    crc.update(kind);
    crc.update(data);
    out.extend(crc.sum().to_be_bytes());
}

/// Encode `rgba` (`width * height * 4` bytes, row by row from the top).
/// `None` when the buffer is not that length.
pub fn encode_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    if rgba.len() as u64 != u64::from(width) * u64::from(height) * 4 {
        return None;
    }
    // Each scanline starts with its filter type; 0 is "none".
    let mut raw = Vec::with_capacity(rgba.len() + height as usize);
    for row in rgba.chunks_exact(width as usize * 4) {
        raw.push(0);
        raw.extend(row);
    }
    let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
    z.write_all(&raw).ok()?;
    let packed = z.finish().ok()?;

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::with_capacity(13);
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    // 8 bits a sample, colour type 6 (RGBA), deflate, adaptive filtering, no interlace.
    header.extend([8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &packed);
    chunk(&mut out, b"IEND", &[]);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::ZlibDecoder;
    use std::io::Read;

    #[test]
    fn the_png_has_the_signature_a_header_and_pixels_that_inflate_back() {
        let rgba = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 1, 2, 3, 4];
        let png = encode_rgba(2, 2, &rgba).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[12..16], b"IHDR");
        assert_eq!(&png[16..24], &[0, 0, 0, 2, 0, 0, 0, 2]);
        assert_eq!(&png[24..29], &[8, 6, 0, 0, 0]);
        assert_eq!(&png[png.len() - 8..png.len() - 4], b"IEND");
        let idat = png.windows(4).position(|w| w == b"IDAT").unwrap();
        let len = u32::from_be_bytes(png[idat - 4..idat].try_into().unwrap()) as usize;
        let mut inflated = Vec::new();
        ZlibDecoder::new(&png[idat + 4..idat + 4 + len])
            .read_to_end(&mut inflated)
            .unwrap();
        assert_eq!(inflated.len(), 2 * (1 + 8));
        assert_eq!(&inflated[1..9], &rgba[..8]);
        assert_eq!(&inflated[10..18], &rgba[8..]);
    }

    #[test]
    fn a_buffer_of_the_wrong_length_is_refused() {
        assert!(encode_rgba(2, 2, &[0; 15]).is_none());
    }
}
