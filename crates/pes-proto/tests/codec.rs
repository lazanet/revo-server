//! Codec behaviour tests.
//!
//! The important one is `shared_body_matches_plain_encode`. The broadcast
//! optimization is only safe while it produces bytes indistinguishable from the
//! straightforward encoder, so that equivalence is asserted rather than assumed.

use pes_proto::codec::{
    decode, encode, encode_into, DecodeError, Decoder, FrozenPacket, Header, Packet, SharedBody,
    DEFAULT_MAX_BODY, PREFIX_LEN,
};

fn sample_body(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i.wrapping_mul(37).wrapping_add(11)) as u8)
        .collect()
}

#[test]
fn header_round_trips() {
    let h = Header {
        id: 0x4320,
        len: 512,
        count: 0xdead_beef,
    };
    assert_eq!(Header::from_bytes(&h.to_bytes()), h);
}

#[test]
fn header_is_big_endian() {
    let h = Header {
        id: 0x4320,
        len: 0x0102,
        count: 0x0304_0506,
    };
    assert_eq!(
        h.to_bytes(),
        [0x43, 0x20, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06]
    );
}

#[test]
fn encode_decode_round_trips_across_lengths() {
    for len in [0usize, 1, 3, 4, 7, 8, 23, 24, 25, 63, 64, 65, 200, 1500] {
        let body = sample_body(len);
        let wire = encode(0x4347, 42, &body);
        assert_eq!(wire.len(), PREFIX_LEN + len);

        let (pkt, consumed) = decode(&wire, DEFAULT_MAX_BODY)
            .expect("decode should succeed")
            .expect("packet should be complete");
        assert_eq!(consumed, wire.len());
        assert_eq!(pkt, Packet::new(0x4347, 42, body));
    }
}

#[test]
fn encoding_is_obfuscated_on_the_wire() {
    let body = sample_body(64);
    let wire = encode(0x4400, 1, &body);
    // The body must not appear verbatim, otherwise the XOR was skipped.
    assert!(!wire.windows(body.len()).any(|w| w == body.as_slice()));
}

#[test]
fn incomplete_input_yields_none() {
    let wire = encode(0x4320, 7, &sample_body(100));
    for cut in 0..wire.len() {
        let r = decode(&wire[..cut], DEFAULT_MAX_BODY).expect("partial input is not an error");
        assert!(
            r.is_none(),
            "should not decode from {cut} of {} bytes",
            wire.len()
        );
    }
    assert!(decode(&wire, DEFAULT_MAX_BODY).unwrap().is_some());
}

#[test]
fn corrupted_body_is_rejected() {
    let mut wire = encode(0x4400, 3, &sample_body(32));
    wire[PREFIX_LEN + 5] ^= 0xff;
    match decode(&wire, DEFAULT_MAX_BODY) {
        Err(DecodeError::Checksum { .. }) => {}
        other => panic!("expected a checksum error, got {other:?}"),
    }
}

#[test]
fn corrupted_count_is_rejected() {
    // `count` is inside the digest, so tampering with it must be caught.
    let mut wire = encode(0x4400, 3, &sample_body(32));
    wire[6] ^= 0xff;
    assert!(matches!(
        decode(&wire, DEFAULT_MAX_BODY),
        Err(DecodeError::Checksum { .. })
    ));
}

#[test]
fn oversized_length_is_rejected_before_allocation() {
    // Only a header is supplied. The length field alone must trigger rejection,
    // proving the decoder does not wait for a body it would have to allocate.
    let header = Header {
        id: 0x4400,
        len: u16::MAX,
        count: 1,
    }
    .to_bytes();
    let mut wire = header.to_vec();
    pes_proto::xor::xor_in_place(&mut wire);

    match decode(&wire, 4096) {
        Err(DecodeError::BodyTooLong { len, max }) => {
            assert_eq!(len, u16::MAX as usize);
            assert_eq!(max, 4096);
        }
        other => panic!("expected BodyTooLong, got {other:?}"),
    }
}

#[test]
fn shared_body_matches_plain_encode() {
    // The guarantee the broadcast path rests on.
    let body = sample_body(211);
    let shared = SharedBody::new(body.clone());

    for count in [0u32, 1, 2, 1000, u32::MAX] {
        let mut via_shared = Vec::new();
        shared.encode_into(&mut via_shared, 0x4347, count);

        let direct = encode(0x4347, count, &body);
        assert_eq!(via_shared, direct, "divergence at count {count}");
    }
}

#[test]
fn shared_body_matches_plain_encode_across_lengths() {
    for len in [0usize, 1, 3, 4, 55, 56, 57, 64, 200] {
        let body = sample_body(len);
        let shared = SharedBody::new(body.clone());
        let mut via_shared = Vec::new();
        shared.encode_into(&mut via_shared, 0x4330, 9);
        assert_eq!(
            via_shared,
            encode(0x4330, 9, &body),
            "divergence at len {len}"
        );
    }
}

#[test]
fn frozen_packet_matches_plain_encode() {
    let body = sample_body(120);
    let frozen = FrozenPacket::new(0x4347, 5, &body);
    let mut out = Vec::new();
    frozen.encode_into(&mut out);
    assert_eq!(out, encode(0x4347, 5, &body));
}

#[test]
fn coalesced_writes_decode_as_separate_packets() {
    // What the outbox does: several packets appended to one buffer, flushed once.
    let packets = [
        (0x4346u16, 0u32, sample_body(0)),
        (0x4347, 1, sample_body(43)),
        (0x4347, 2, sample_body(43)),
        (0x4348, 3, sample_body(0)),
    ];

    let mut wire = Vec::new();
    for (id, count, body) in &packets {
        encode_into(&mut wire, *id, *count, body);
    }

    let mut decoder = Decoder::default();
    decoder.feed(&wire);
    for (id, count, body) in &packets {
        let pkt = decoder
            .next_packet()
            .unwrap()
            .expect("packet should be present");
        assert_eq!(pkt, Packet::new(*id, *count, body.clone()));
    }
    assert!(decoder.next_packet().unwrap().is_none());
    assert_eq!(decoder.pending(), 0);
}

#[test]
fn decoder_reassembles_across_arbitrary_segment_boundaries() {
    let mut wire = Vec::new();
    for i in 0..8u32 {
        encode_into(&mut wire, 0x4400, i, &sample_body(30 + i as usize * 7));
    }

    // Feed one byte at a time, the worst case a TCP stream can present.
    let mut decoder = Decoder::default();
    let mut decoded = Vec::new();
    for byte in &wire {
        decoder.feed(&[*byte]);
        while let Some(pkt) = decoder.next_packet().unwrap() {
            decoded.push(pkt);
        }
    }

    assert_eq!(decoded.len(), 8);
    for (i, pkt) in decoded.iter().enumerate() {
        assert_eq!(pkt.count, i as u32);
        assert_eq!(pkt.body, sample_body(30 + i * 7));
    }
}

#[test]
fn decoder_reclaims_buffer_space_over_a_long_stream() {
    // A long-lived connection must not accumulate already-decoded bytes.
    let mut decoder = Decoder::default();
    for i in 0..2000u32 {
        let mut wire = Vec::new();
        encode_into(&mut wire, 0x4b00, i, &sample_body(64));
        decoder.feed(&wire);
        assert!(decoder.next_packet().unwrap().is_some());
    }
    assert_eq!(decoder.pending(), 0);
}

#[test]
fn empty_body_is_valid() {
    let wire = encode(0x4348, 0, &[]);
    assert_eq!(wire.len(), PREFIX_LEN);
    let (pkt, _) = decode(&wire, DEFAULT_MAX_BODY).unwrap().unwrap();
    assert_eq!(pkt.body.len(), 0);
    assert_eq!(pkt.id, 0x4348);
}

// --- Multi-title framing -------------------------------------------------
//
// These prove the codec is genuinely parametrized rather than PES6 with a knob
// bolted on. The NclMio preset is unverified against a real capture; what is
// asserted here is that the codec handles a digest-less, differently-keyed
// framing correctly, not that these are PES 2021's real parameters.

use pes_proto::codec::{decode_with, encode_with};
use pes_proto::Framing;

#[test]
fn pes2013_framing_round_trips() {
    for len in [0usize, 1, 4, 7, 8, 100, 1500] {
        let body = sample_body(len);
        let wire = encode_with(&Framing::PES2013, 0x0060, 7, &body);
        assert_eq!(wire.len(), 24 + len, "wrong wire length at len {len}");

        let (pkt, consumed) = decode_with(&wire, &Framing::PES2013, DEFAULT_MAX_BODY)
            .expect("decode should succeed")
            .expect("packet should be complete");
        assert_eq!(consumed, wire.len());
        assert_eq!(pkt, Packet::new(0x0060, 7, body));
    }
}

#[test]
fn framings_are_not_interchangeable() {
    // A packet written under one framing must not silently decode under another.
    // Distinct keys plus a differing prefix length make confusing the two a
    // decode failure rather than corrupt data.
    let body = sample_body(64);
    let wire = encode_with(&Framing::PES6, 0x4400, 1, &body);

    if let Ok(Some((pkt, _))) = decode_with(&wire, &Framing::PES2013, DEFAULT_MAX_BODY) {
        assert_ne!(pkt.body, body, "cross-framing decode produced the body")
    }
}

#[test]
fn pes2013_decoder_reassembles_a_stream() {
    let mut wire = Vec::new();
    for i in 0..5u32 {
        pes_proto::encode_into_with(
            &mut wire,
            &Framing::PES2013,
            0x1000 + i as u16,
            i,
            &sample_body(20 + i as usize),
        );
    }

    let mut decoder = Decoder::with_framing(Framing::PES2013, DEFAULT_MAX_BODY);
    let mut got = Vec::new();
    for byte in &wire {
        decoder.feed(&[*byte]);
        while let Some(p) = decoder.next_packet().unwrap() {
            got.push(p);
        }
    }

    assert_eq!(got.len(), 5);
    for (i, pkt) in got.iter().enumerate() {
        assert_eq!(pkt.id, 0x1000 + i as u16);
        assert_eq!(pkt.body, sample_body(20 + i));
    }
}

#[test]
fn oversized_length_is_rejected_under_every_framing() {
    // The attacker-controlled length field must be bounded regardless of title.
    for f in [Framing::PES6, Framing::PES2013] {
        let header = Header {
            id: 1,
            len: u16::MAX,
            count: 0,
        }
        .to_bytes();
        let mut wire = header.to_vec();
        pes_proto::xor::xor_in_place_with(&mut wire, f.key);
        assert!(
            matches!(
                decode_with(&wire, &f, 4096),
                Err(DecodeError::BodyTooLong { .. })
            ),
            "{} failed to bound the length field",
            f.name
        );
    }
}

#[test]
fn mgo2_keyed_digest_framing_round_trips() {
    // The MGO2 preset exercises the keyed-digest path. It is not a PES title; it
    // is here because it is the only *verified* second data point for this framing
    // family, so it is the best available check that the codec is general rather
    // than PES6 with the digest made optional.
    for len in [0usize, 1, 8, 64, 300] {
        let body = sample_body(len);
        let wire = encode_with(&Framing::MGO2, 0x4b81, 3, &body);
        assert_eq!(wire.len(), 24 + len, "wrong wire length at len {len}");

        let (pkt, consumed) = decode_with(&wire, &Framing::MGO2, DEFAULT_MAX_BODY)
            .expect("decode should succeed")
            .expect("packet should be complete");
        assert_eq!(consumed, wire.len());
        assert_eq!(pkt, Packet::new(0x4b81, 3, body));
    }
}

#[test]
fn mgo2_rejects_a_tampered_body() {
    let mut wire = encode_with(&Framing::MGO2, 0x4b81, 1, &sample_body(64));
    wire[24 + 10] ^= 0xff;
    assert!(matches!(
        decode_with(&wire, &Framing::MGO2, DEFAULT_MAX_BODY),
        Err(DecodeError::Checksum { .. })
    ));
}

#[test]
fn pes6_and_mgo2_digests_differ_for_identical_input() {
    // Same header and body under both framings must not produce the same digest,
    // which would mean the keyed path had silently fallen back to plain MD5.
    let body = sample_body(48);
    let a = encode_with(&Framing::PES6, 0x1234, 1, &body);
    let b = encode_with(&Framing::MGO2, 0x1234, 1, &body);
    assert_eq!(a.len(), b.len());
    assert_ne!(a[8..24], b[8..24], "digest fields should differ");
}

#[test]
fn shared_body_matches_plain_encode_under_every_framing() {
    // The broadcast optimization must hold for each framing, not just PES6.
    for f in [Framing::PES6, Framing::MGO2, Framing::PES2013] {
        let body = sample_body(96);
        let shared = pes_proto::SharedBody::with_key(body.clone(), f.key);
        for count in [0u32, 1, 4242] {
            let mut via_shared = Vec::new();
            shared.encode_into_with(&mut via_shared, &f, 0x4347, count);
            assert_eq!(
                via_shared,
                encode_with(&f, 0x4347, count, &body),
                "{} diverged at count {count}",
                f.name
            );
        }
    }
}

/// A real PES 2013 frame, from a capture published on a public forum.
///
/// **Corrected provenance.** This was described here as coming from a live Konami
/// server. The full capture, now at `corpus/pes2013/pes2013.pcap`, shows it is the
/// **client's** first packet to a privately re-hosted server in September 2021,
/// and that the server answered it with nothing at all. Genuine PES 2013 client
/// traffic either way, which is what matters for parsing, but not what it was
/// labelled.
///
/// Decoded end to end in `tests/pes2013_gate.rs`. It is worth more than any number
/// of self-generated round-trips: those only prove the encoder and decoder agree
/// with each other.
const PES2013_CAPTURED_FRAME: &str = concat!(
    "5bff2e045b9f2e658b553b5f6c64d72aad77f55968448998208cd07a44420787",
    "3c8131ebb26950d1c7777ba7b900331a0d4439dd8efa701d7b517351f29898cf",
    "941901394cebb435b6d5044cf0fe306f4b47ea7b0dbdb4f675888ecaf63701ee",
    "9b416acf6c03d7852a03d44497270b6ab6a27b0da1b7a8fe",
);

fn captured_frame() -> Vec<u8> {
    (0..PES2013_CAPTURED_FRAME.len() / 2)
        .map(|i| u8::from_str_radix(&PES2013_CAPTURED_FRAME[i * 2..i * 2 + 2], 16).unwrap())
        .collect()
}

#[test]
fn decodes_a_real_captured_pes2013_frame() {
    let wire = captured_frame();
    assert_eq!(wire.len(), 120);

    let (pkt, consumed) = decode_with(&wire, &Framing::PES2013, DEFAULT_MAX_BODY)
        .expect("a real frame must decode without error")
        .expect("the frame is complete");

    assert_eq!(consumed, 120);
    assert_eq!(pkt.id, 0x0060, "gate command id");
    assert_eq!(pkt.count, 1, "first packet of the connection");
    assert_eq!(pkt.body.len(), 96);
    // Reaching here means the digest validated; otherwise decode_with returns
    // Checksum. That is the real assertion: these framing parameters are correct
    // against traffic this project did not generate.
}

#[test]
fn a_real_frame_fails_under_the_wrong_framing() {
    // Confirms the check above has teeth. The same bytes under PES6's key must not
    // pass, or it would prove nothing about the key.
    let wire = captured_frame();
    match decode_with(&wire, &Framing::PES6, DEFAULT_MAX_BODY) {
        Err(_) | Ok(None) => {}
        Ok(Some((pkt, _))) => {
            assert_ne!(
                pkt.id, 0x0060,
                "wrong key should not yield the right command id"
            )
        }
    }
}

#[test]
fn re_encoding_a_real_frame_reproduces_it_byte_for_byte() {
    // The strongest available check on the encoder: round-tripping traffic produced
    // by Konami's own server rather than by us.
    let wire = captured_frame();
    let (pkt, _) = decode_with(&wire, &Framing::PES2013, DEFAULT_MAX_BODY)
        .unwrap()
        .unwrap();
    let re = encode_with(&Framing::PES2013, pkt.id, pkt.count, &pkt.body);
    assert_eq!(re, wire, "re-encode diverged from the captured bytes");
}

/// Turning off outbound signing keeps the frame layout and only empties the field.
///
/// The distinction that matters is against `Digest::None`, which removes the
/// sixteen bytes entirely. A client that expects its body at offset 24 would read
/// the first sixteen bytes of the body as a digest and everything after it as
/// garbage, so the wire length must not move.
#[test]
fn unsigned_framing_writes_a_zero_digest_at_full_width() {
    let body = sample_body(64);
    let signed = encode_with(&Framing::PES6, 0x4347, 7, &body);
    let unsigned = encode_with(&Framing::PES6.unsigned(), 0x4347, 7, &body);

    assert_eq!(signed.len(), unsigned.len(), "the field is still there");
    assert_eq!(signed[..8], unsigned[..8], "same header");
    assert_eq!(signed[24..], unsigned[24..], "same body");

    // The field carries zeros, which are still obfuscated on the way out, so the
    // key itself is what appears there.
    let mut field = [0u8; 16];
    field.copy_from_slice(&unsigned[8..24]);
    pes_proto::xor::xor_in_place_from_with(&mut field, Framing::PES6.key, 8);
    assert_eq!(field, [0u8; 16]);
    assert_ne!(
        signed[8..24],
        unsigned[8..24],
        "and the signed one does not"
    );
}

/// An unsigned server still rejects a packet that arrives with a bad digest.
///
/// This is the whole safety argument for the option. What we send is a
/// compatibility question, settled by a deployed server having sent zeros for years. What we
/// accept is the only integrity check the protocol has, and it is not on the
/// table.
#[test]
fn unsigned_framing_still_verifies_inbound() {
    let f = Framing::PES6.unsigned();
    let mut wire = encode_with(&Framing::PES6, 0x4347, 7, &sample_body(32));
    wire[24 + 5] ^= 0xff;
    assert!(matches!(
        decode_with(&wire, &f, DEFAULT_MAX_BODY),
        Err(DecodeError::Checksum { .. })
    ));

    // And a packet we ourselves sent unsigned does not pass our own decoder,
    // which is the expected asymmetry rather than a bug.
    let ours = encode_with(&f, 0x4347, 7, &sample_body(32));
    assert!(matches!(
        decode_with(&ours, &f, DEFAULT_MAX_BODY),
        Err(DecodeError::Checksum { .. })
    ));
}

/// The broadcast path honours the flag too, and agrees with the plain encoder.
#[test]
fn shared_body_matches_plain_encode_when_unsigned() {
    for f in [Framing::PES6.unsigned(), Framing::MGO2.unsigned()] {
        let body = sample_body(96);
        let shared = pes_proto::SharedBody::with_key(body.clone(), f.key);
        for count in [0u32, 1, 4242] {
            let mut via_shared = Vec::new();
            shared.encode_into_with(&mut via_shared, &f, 0x4347, count);
            assert_eq!(
                via_shared,
                encode_with(&f, 0x4347, count, &body),
                "{} diverged at count {count}",
                f.name
            );
        }
    }
}

/// Every preset signs unless asked not to.
#[test]
fn signing_is_on_by_default_for_every_preset() {
    for f in [
        Framing::PES6,
        Framing::MGO2,
        Framing::PES2013,
        Framing::PES2021,
    ] {
        assert!(f.sign_outbound, "{} ships unsigned", f.name);
        assert!(!f.unsigned().sign_outbound);
    }
}
