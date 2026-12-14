//! The Fox Engine's ESYS wrapper, read side. The layout is the one
//! `pes_service_gate::esys` writes (READ from the archives and from PES 2017's
//! own reader): bytes 3..8 are `WESYS`, bit 0 of byte 2 selects zlib, the u32
//! at +0x0c is the inflated length, the payload starts at +0x10.

use std::io::Read;

/// The largest inflated file accepted. CHOSEN: the newest `Player.bin`
/// inflates to under eight megabytes.
const MAX_INFLATED: usize = 64 << 20;

/// The payload of a wrapped blob, inflated; a blob that is not wrapped comes
/// back as it is.
pub fn unwrap(blob: &[u8]) -> Result<Vec<u8>, String> {
    if blob.len() < 16 || &blob[3..8] != b"WESYS" {
        return Ok(blob.to_vec());
    }
    if blob[2] & 1 == 0 {
        return Ok(blob[16..].to_vec());
    }
    let expect = u32::from_le_bytes(blob[12..16].try_into().expect("four bytes")) as usize;
    if expect > MAX_INFLATED {
        return Err(format!("ESYS header declares {expect} bytes inflated"));
    }
    let mut out = Vec::with_capacity(expect);
    flate2::read::ZlibDecoder::new(&blob[16..])
        .take(MAX_INFLATED as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("ESYS payload did not inflate: {e}"))?;
    if out.len() != expect {
        return Err(format!(
            "ESYS inflated to {} bytes, header said {expect}",
            out.len()
        ));
    }
    Ok(out)
}

/// Wrap `payload` the way `original` was wrapped: its version and flag bytes
/// verbatim, deflated when its flag says so. A blob that was not wrapped gives
/// the payload back as it is. pes-editing-studio's `ctn.js` `rewrap` keeps the
/// same bytes, for the same reason: they vary across real entries and nothing
/// here knows what they select. A semantic round trip, not a byte-exact one:
/// two zlib encoders need not agree.
pub fn rewrap_like(original: &[u8], payload: &[u8]) -> Vec<u8> {
    use std::io::Write;
    if original.len() < 16 || &original[3..8] != b"WESYS" {
        return payload.to_vec();
    }
    let body = if original[2] & 1 == 0 {
        payload.to_vec()
    } else {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(payload).expect("a Vec");
        z.finish().expect("a Vec")
    };
    let mut out = original[..3].to_vec();
    out.extend_from_slice(b"WESYS");
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// Wrap a payload, for tests.
pub fn wrap(payload: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(payload).expect("a Vec");
    let packed = z.finish().expect("a Vec");
    let mut out = vec![0x00, 0x00, 0x01];
    out.extend_from_slice(b"WESYS");
    out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&packed);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_plain_pass_through() {
        assert_eq!(unwrap(&wrap(b"player records")).unwrap(), b"player records");
        assert_eq!(unwrap(b"plain").unwrap(), b"plain");
        let rewrapped = rewrap_like(&wrap(b"old"), b"a new payload");
        assert_eq!(unwrap(&rewrapped).unwrap(), b"a new payload");
        assert_eq!(rewrap_like(b"plain", b"x"), b"x");
        let mut lying = wrap(b"abc");
        lying[12] = 9;
        assert!(
            unwrap(&lying).is_err(),
            "a length that disagrees is refused"
        );
    }
}
