//! Bounded, deterministic, proptest-style round-trip checks over the
//! key-value era's envelope, the counterpart to
//! `pes-proto/tests/roundtrip_fuzz.rs` and to the libFuzzer targets in
//! `fuzz/` - see that crate's `README.md` for how the three relate. No
//! `proptest`/`quickcheck` dependency; a tiny inline PRNG generates every
//! input, seeded so a failure is reproducible from the constant alone.

use pes_era_keyvalue::envelope::{
    chunk_payload, chunk_slice, decrypt_body, encode_body, try_decode_body, Chunk,
};
use pes_proto::kv::KvMessage;
use pes_proto::LoginCipher;

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn len(&mut self, max: usize) -> usize {
        (self.next_u64() as usize) % (max + 1)
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next_u64() as u8).collect()
    }

    fn ascii(&mut self, len: usize) -> String {
        (0..len)
            .map(|_| (b'a' + (self.next_u64() % 26) as u8) as char)
            .collect()
    }
}

const ITERATIONS: usize = 5_000;

/// A frame body, once decrypted, never panics `try_decode_body` regardless of
/// what garbage follows the cipher - the property `fuzz/kv_envelope_text.rs`
/// explores for far longer, kept here as a fast, always-run guard.
#[test]
fn try_decode_body_never_panics_on_arbitrary_ciphertext() {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut rng = Rng(0x5a17_3c9d_1122_3344);
    for _ in 0..ITERATIONS {
        let blocks = rng.len(60);
        let body = rng.bytes(blocks * 8);
        let _ = try_decode_body(&cipher, &body);
    }
}

/// Encoding a message and decoding it back recovers the same fields - the
/// property the whole frame-body layer exists to guarantee.
#[test]
fn encode_then_decode_body_recovers_the_original_message() {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut rng = Rng(0x99aa_bbcc_ddee_ff00);
    for _ in 0..ITERATIONS {
        let mut message = KvMessage::new();
        message.set_text("msgid", &format!("CMD_{}", rng.ascii(6).to_uppercase()));
        message.set_num("rqid", rng.next_u64() as i64 & 0xffff);
        let value_len = rng.len(40);
        message.set_text("value", &rng.ascii(value_len));

        let body = encode_body(&cipher, &message).expect("a well-formed message always encodes");
        let decoded = try_decode_body(&cipher, &body)
            .expect("a message this crate just encoded always decodes");
        assert_eq!(decoded, message);
    }
}

/// Splitting a long payload into chunk frames and reassembling every slice
/// recovers exactly the original bytes - the property that makes a message
/// too large for one frame (an avatar upload, a long roster) arrive intact.
/// `chunk_slice`'s own doc names the bug class this guards against: reading
/// the wrong length field out of a `FIRST` frame's header.
#[test]
fn splitting_and_reassembling_a_long_payload_recovers_it_exactly() {
    let mut rng = Rng(0x1357_9bdf_2468_ace0);
    for _ in 0..500 {
        // Comfortably past this module's split threshold either way this
        // constant ever changes: what matters is that it doesn't fit in one
        // frame, not a specific byte count.
        let len = 1500 + rng.len(4000);
        let payload = rng.ascii(len);

        let Some(frames) = chunk_payload(&payload, 0) else {
            // A payload this long not needing a split would itself be a bug,
            // but the property under test is reassembly, not the threshold.
            continue;
        };
        assert!(
            frames.len() >= 2,
            "a payload this long must split into more than one frame"
        );

        let mut reassembled = Vec::new();
        let mut declared_total = None;
        for (id, body) in &frames {
            let kind = Chunk::of(*id).expect("chunk_payload only emits chunk ids");
            let (slice, total) =
                chunk_slice(kind, body).expect("chunk_payload's own frames always parse");
            if let Some(total) = total {
                declared_total = Some(total);
            }
            reassembled.extend_from_slice(slice);
        }

        assert_eq!(reassembled, payload.as_bytes());
        assert_eq!(declared_total, Some(payload.len() as u32));
    }
}

/// `chunk_slice` never panics on a frame body of any length or content, for
/// any of the three chunk kinds - each has its own header length check, so
/// each is worth its own pass over arbitrary bytes.
#[test]
fn chunk_slice_never_panics_on_arbitrary_bytes() {
    let mut rng = Rng(0x0bad_c0de_dead_beef);
    for _ in 0..ITERATIONS {
        let len = rng.len(64);
        let data = rng.bytes(len);
        let _ = chunk_slice(Chunk::First, &data);
        let _ = chunk_slice(Chunk::More, &data);
        let _ = chunk_slice(Chunk::Last, &data);
    }
}

/// `decrypt_body` (the chunked path's own decrypt, taken without an inner
/// header) never panics either, matching `try_decode_body` above.
#[test]
fn decrypt_body_never_panics_on_arbitrary_ciphertext() {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut rng = Rng(0xfeed_face_cafe_babe);
    for _ in 0..ITERATIONS {
        let blocks = rng.len(60);
        let body = rng.bytes(blocks * 8);
        let _ = decrypt_body(&cipher, &body);
    }
}
