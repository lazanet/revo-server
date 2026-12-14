//! Turns a stored in-game avatar into pixels, for the web panel.
//!
//! A profile keeps its avatar as the three text fields `CMD_SET_AVATAR` sent:
//! `avatar_data_size`, `avatar_data` and `avatar_md5` (see
//! `crate::pes2013_settings` and `crate::pes2021_settings`).
//!
//! Layouts, both OBSERVED from retail uploads and checked by the image
//! rendering as the face shown in game (`corpus/pes2013/reference/avatar-format.txt`,
//! `corpus/pes2021/reference/avatar-format.txt`):
//!
//! - Pixels run row by row from the top, 3 bytes each. The 24 bits, most
//!   significant first, are four 6-bit fields.
//! - PES 2013: 64 x 64, `avatar_data` is hex text, fields are B, G, R, A.
//! - PES 2021: 128 x 128, `avatar_data` is base64 text, fields are R, G, B, X.
//!   X is 0 in the one avatar seen and the image is opaque either way.
//! - A 6-bit value scales to 8 bits as `x * 255 / 63`.
//!
//! PES 2017 shares the PES 2021 command. Sharing its pixel format is INFERRED,
//! so it is decoded only when the size is exactly the PES 2021 one (49152).

use base64::Engine;
use md5::{Digest, Md5};

/// A decoded avatar: `width * height` pixels, 4 bytes each (R, G, B, A).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Avatar {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Which client generation wrote the avatar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Generation {
    Pes2013,
    Pes2017,
    Pes2021,
}

const PES2013_BYTES: usize = 64 * 64 * 3;
const PES2021_BYTES: usize = 128 * 128 * 3;

/// Decode a stored avatar record (`avatar_data_size`, `avatar_data`,
/// `avatar_md5` as kept in the player settings store).
///
/// `None` when a field is missing, the data does not decode to the declared
/// and expected size, or a present `avatar_md5` does not match the bytes.
pub fn decode_record(generation: Generation, fields: &[(String, String)]) -> Option<Avatar> {
    let get = |k: &str| fields.iter().find(|(f, _)| f == k).map(|(_, v)| v.as_str());
    let size: usize = get("avatar_data_size")?.trim().parse().ok()?;
    decode(generation, size, get("avatar_data")?, get("avatar_md5"))
}

/// Decode `data` (hex for PES 2013, base64 otherwise) holding `size` bytes.
pub fn decode(
    generation: Generation,
    size: usize,
    data: &str,
    md5_hex: Option<&str>,
) -> Option<Avatar> {
    let (expected, dim) = match generation {
        Generation::Pes2013 => (PES2013_BYTES, 64),
        Generation::Pes2017 | Generation::Pes2021 => (PES2021_BYTES, 128),
    };
    if size != expected {
        return None;
    }
    let bytes = match generation {
        Generation::Pes2013 => from_hex(data.trim())?,
        _ => base64::engine::general_purpose::STANDARD
            .decode(data.trim())
            .ok()?,
    };
    if bytes.len() != expected {
        return None;
    }
    // An empty digest means the client sent none; a present one must match.
    if let Some(want) = md5_hex.map(str::trim).filter(|m| !m.is_empty()) {
        let got: String = Md5::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if !got.eq_ignore_ascii_case(want) {
            return None;
        }
    }
    let scale = |x: u32| (x * 255 / 63) as u8;
    let mut rgba = Vec::with_capacity(dim * dim * 4);
    for px in bytes.as_chunks::<3>().0 {
        let v = u32::from(px[0]) << 16 | u32::from(px[1]) << 8 | u32::from(px[2]);
        let (a, b, c, d) = (v >> 18 & 63, v >> 12 & 63, v >> 6 & 63, v & 63);
        match generation {
            Generation::Pes2013 => rgba.extend([scale(c), scale(b), scale(a), scale(d)]),
            _ => rgba.extend([scale(a), scale(b), scale(c), 255]),
        }
    }
    Some(Avatar {
        width: dim as u32,
        height: dim as u32,
        rgba,
    })
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    text.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| {
            let digit = |c: u8| (c as char).to_digit(16);
            Some((digit(p[0])? * 16 + digit(p[1])?) as u8)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(a: u32, b: u32, c: u32, d: u32) -> [u8; 3] {
        let v = a << 18 | b << 12 | c << 6 | d;
        [(v >> 16) as u8, (v >> 8) as u8, v as u8]
    }

    fn md5_hex(bytes: &[u8]) -> String {
        Md5::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn pes2013_orders_blue_green_red_alpha() {
        let mut raw = vec![0u8; PES2013_BYTES];
        raw[..3].copy_from_slice(&pack(63, 0, 0, 63)); // blue
        raw[3..6].copy_from_slice(&pack(0, 63, 0, 63)); // green
        raw[6..9].copy_from_slice(&pack(0, 0, 63, 63)); // red
        let fields = vec![
            ("avatar_data_size".to_string(), raw.len().to_string()),
            ("avatar_data".to_string(), hex(&raw)),
            ("avatar_md5".to_string(), md5_hex(&raw)),
        ];
        let a = decode_record(Generation::Pes2013, &fields).unwrap();
        assert_eq!((a.width, a.height), (64, 64));
        assert_eq!(
            &a.rgba[..12],
            &[0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255]
        );
    }

    #[test]
    fn pes2021_orders_red_green_blue_and_ignores_the_fourth_field() {
        let mut raw = vec![0u8; PES2021_BYTES];
        raw[..3].copy_from_slice(&pack(63, 0, 0, 0)); // red
        raw[3..6].copy_from_slice(&pack(0, 63, 0, 0)); // green
        raw[6..9].copy_from_slice(&pack(0, 0, 63, 5)); // blue
        let data = base64::engine::general_purpose::STANDARD.encode(&raw);
        let a = decode(Generation::Pes2021, raw.len(), &data, Some(&md5_hex(&raw))).unwrap();
        assert_eq!((a.width, a.height), (128, 128));
        assert_eq!(
            &a.rgba[..12],
            &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255]
        );
    }

    #[test]
    fn a_six_bit_value_scales_to_eight_bits() {
        let mut raw = vec![0u8; PES2021_BYTES];
        raw[..3].copy_from_slice(&pack(32, 1, 62, 0));
        let data = base64::engine::general_purpose::STANDARD.encode(&raw);
        let a = decode(Generation::Pes2017, raw.len(), &data, None).unwrap();
        assert_eq!(&a.rgba[..4], &[129, 4, 250, 255]);
    }

    #[test]
    fn a_wrong_size_digest_or_encoding_is_refused() {
        let raw = vec![0u8; PES2013_BYTES];
        let data = hex(&raw);
        assert!(decode(Generation::Pes2013, raw.len(), &data, None).is_some());
        assert!(decode(Generation::Pes2013, 12287, &data, None).is_none());
        assert!(decode(Generation::Pes2013, raw.len(), &data, Some("00")).is_none());
        assert!(decode(Generation::Pes2013, raw.len(), &data, Some("")).is_some());
        assert!(decode(Generation::Pes2013, raw.len(), "zz", None).is_none());
        // Not the PES 2021 size, so PES 2017 is not decoded either.
        assert!(decode(Generation::Pes2017, raw.len(), &data, None).is_none());
        assert!(decode_record(Generation::Pes2013, &[]).is_none());
    }
}
