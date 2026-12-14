//! Bounded, deterministic, proptest-style round-trip checks over the same
//! decoders `fuzz/` explores with libFuzzer, so a regression here shows up in
//! plain `cargo test --workspace` without anyone needing a nightly toolchain
//! or `cargo-fuzz` installed. These generate many pseudo-random inputs from a
//! fixed seed - deterministic, so a failure reproduces without a saved
//! corpus - and check properties, not just "does not panic": that encoding
//! then decoding recovers the original, and that arbitrary garbage is
//! refused rather than mishandled.
//!
//! No `proptest`/`quickcheck` dependency: a tiny inline PRNG is the entire
//! generator this needs, in keeping with this project's own reasons for not
//! reaching for a crate to do a few dozen lines of work (see `web.rs`'s and
//! `mail.rs`'s module docs for the same argument made about other
//! dependencies).

use pes_proto::codec::{decode_with, Decoder, Packet};
use pes_proto::{Framing, LoginCipher};

/// xorshift64*, seeded once per test so a failure is reproducible from the
/// constant alone. Not cryptographic; a fuzz generator has no reason to be.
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

    fn next_byte(&mut self) -> u8 {
        self.next_u64() as u8
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next_byte()).collect()
    }

    fn len(&mut self, max: usize) -> usize {
        (self.next_u64() as usize) % (max + 1)
    }
}

const ITERATIONS: usize = 20_000;

/// The fixed-binary frame decoder never panics on any input, of any length,
/// and never reports success past the bytes it was actually given.
#[test]
fn frame_decode_never_panics_on_arbitrary_bytes() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..ITERATIONS {
        let len = rng.len(300);
        let data = rng.bytes(len);
        if let Ok(Some((_, consumed))) = decode_with(&data, &Framing::PES6, 4096) {
            assert!(
                consumed <= data.len(),
                "decode reported consuming more than it was given"
            );
        }
    }
}

/// Encoding a packet and decoding it back recovers the same id, count and
/// body - the property the whole framing exists to guarantee, checked over
/// many random shapes rather than the handful of fixed cases in `codec.rs`'s
/// own tests.
#[test]
fn encode_then_decode_recovers_the_original_packet() {
    let mut rng = Rng(0xd1b5_4a32_d192_ed03);
    for _ in 0..ITERATIONS {
        let id = rng.next_u64() as u16;
        let count = rng.next_u64() as u32;
        let body_len = rng.len(500);
        let body = rng.bytes(body_len);
        let framing = Framing::PES6;
        let wire = pes_proto::codec::encode_with(&framing, id, count, &body);
        let (packet, consumed) = decode_with(&wire, &framing, 4096)
            .expect("a freshly encoded frame always decodes")
            .expect("complete");
        assert_eq!(consumed, wire.len());
        assert_eq!(packet, Packet::new(id, count, body));
    }
}

/// The streaming decoder (`Decoder::feed`/`next_packet`) recovers the same
/// sequence of packets whether the bytes arrive in one write or are split
/// arbitrarily across many, the way a real TCP socket delivers them.
#[test]
fn the_streaming_decoder_is_indifferent_to_how_its_input_is_chopped_up() {
    let mut rng = Rng(0x27d4_eb2f_1656_67c5);
    for _ in 0..2_000 {
        let framing = Framing::PES6;
        let packet_count = 1 + rng.len(5);
        let mut wire = Vec::new();
        let mut expected = Vec::new();
        for _ in 0..packet_count {
            let id = rng.next_u64() as u16;
            let count = rng.next_u64() as u32;
            let body_len = rng.len(200);
            let body = rng.bytes(body_len);
            wire.extend(pes_proto::codec::encode_with(&framing, id, count, &body));
            expected.push(Packet::new(id, count, body));
        }

        let mut decoder = Decoder::with_framing(framing, 4096);
        let mut got = Vec::new();
        let mut at = 0;
        while at < wire.len() {
            let remaining = wire.len() - at;
            let take = (1 + rng.len(11)).min(remaining);
            decoder.feed(&wire[at..at + take]);
            at += take;
            while let Ok(Some(p)) = decoder.next_packet() {
                got.push(p);
            }
        }
        assert_eq!(got, expected);
    }
}

/// Blowfish-ECB never panics regardless of input length or content; only
/// block alignment is checked before it runs.
#[test]
fn login_cipher_decrypt_never_panics() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let pes6 = LoginCipher::pes6().unwrap();
    let pes2013 = LoginCipher::pes2013().unwrap();
    for _ in 0..ITERATIONS {
        let len = rng.len(400);
        let mut buf = rng.bytes(len);
        let _ = pes6.decrypt(&mut buf);
        let _ = pes2013.decrypt(&mut buf);
    }
}

/// Encrypting then decrypting under the same key recovers the plaintext -
/// the property that makes the login handshake and every key-value frame
/// body legible at all.
#[test]
fn login_cipher_round_trips_on_block_aligned_data() {
    let mut rng = Rng(0xabcd_ef01_2345_6789);
    let cipher = LoginCipher::pes6().unwrap();
    for _ in 0..ITERATIONS {
        let blocks = rng.len(50);
        let buf_len = blocks * 8;
        let mut buf = rng.bytes(buf_len);
        let plain = buf.clone();
        cipher.encrypt(&mut buf).unwrap();
        cipher.decrypt(&mut buf).unwrap();
        assert_eq!(buf, plain);
    }
}

/// The PES 2021 MessagePack inner body never panics, whatever bytes it is
/// asked to decode - the same property `fuzz/kv_envelope_messagepack.rs`
/// explores for far longer, kept here as a fast, always-run guard.
#[test]
fn kv2021_decode_never_panics_on_arbitrary_bytes() {
    let mut rng = Rng(0x0ff1_ce00_dead_beef);
    for _ in 0..ITERATIONS {
        let len = rng.len(300);
        let data = rng.bytes(len);
        let _ = pes_proto::kv2021::decode(&data);
    }
}
