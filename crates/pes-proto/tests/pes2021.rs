//! What this project assumes about PES 2021, and what a capture settled.
//!
//! This was for a long time the only title whose framing was a hypothesis. It is
//! not any more: `corpus/pes2021/raw/gate-session-2026-09-14.jsonl` is a real
//! client's gate session, and `tests/pes2021_capture.rs` decodes every frame in
//! it through the constants asserted here. The assumption that PES 2021 is
//! framed exactly as PES 2013 turned out to be right, down to the obfuscation
//! key and the 16-byte digest at offset 8, and the competing published
//! description of an 8-byte header with no digest turned out to be wrong.
//!
//! What the capture did *not* endorse is the body. PES 2013 carries an ASCII
//! `key=value` payload; PES 2021 carries MessagePack, optionally deflated, with
//! the same command names and field names inside it. See [`pes_proto::kv2021`].
//!
//! These tests pin the framing constants so a change to one is deliberate, and
//! they check the property that made the guess cheap to be wrong about: a client
//! speaking a different shape is identified rather than dropped in silence.

use pes_proto::identify::{describe, identify, NO_DIGEST_PES2013};
use pes_proto::{encode_with, Framing, Support, Title};

const MAX: usize = 8192;

/// The assumption, in one place: PES 2021 is served as PES 2013.
///
/// Not "similar to" and not "derived from". The constants are equal, so any
/// frame one accepts the other accepts. If a capture ever shows 2021 differing,
/// this test is what fails, and the difference has to be written down rather
/// than absorbed.
#[test]
fn the_2021_framing_is_exactly_the_2013_framing() {
    let a = Framing::PES2021;
    let b = Framing::PES2013;
    assert_eq!(a.key, b.key, "obfuscation key");
    assert_eq!(a.prefix_len(), b.prefix_len(), "header plus digest");
    assert_eq!(a.digest.len(), b.digest.len(), "digest width");
    assert_eq!(a.prefix_len(), 24, "the layout this family shares");
}

/// Every applicable column of the compatibility table is tested on retail
/// clients, so the title is Verified. A title short of that keeps a caveat.
#[test]
fn the_title_is_verified_and_a_partial_level_still_has_a_caveat() {
    let spec = Title::Pes2021.spec();
    assert!(matches!(spec.support, Support::Verified));
    assert!(spec.support.is_confirmed());
    assert!(
        Support::Implemented.caveat().is_some(),
        "an unconfirmed level has a caveat"
    );
}

/// The gate port is observed rather than invented.
///
/// It was deliberately left unset while nobody had watched a client dial one,
/// because a plausible number produces a server that binds a port no client
/// reaches, which looks like a working deployment and is not. A real client has
/// now been watched dialing 10000.
#[test]
fn every_gate_port_is_one_somebody_observed() {
    assert_eq!(Title::Pes2021.spec().gate_port, Some(10000));
    for confirmed in [Title::Pes2010, Title::Pes2013, Title::Pes6, Title::Pes5] {
        assert!(
            confirmed.spec().gate_port.is_some(),
            "{confirmed} has an observed port"
        );
    }
}

/// The cost of being wrong, bounded.
///
/// If the other published description is right, a real client's frames have no
/// digest and every one fails against what this project expects. That is the
/// silent failure this protocol family cannot diagnose from the client side, so
/// the server identifies what it actually received.
#[test]
fn a_client_speaking_the_other_shape_is_identified_rather_than_dropped() {
    let their_shape = encode_with(&NO_DIGEST_PES2013, 0x0060, 1, b"payload");

    // The premise: it does not decode under what a PES 2021 listener expects.
    assert!(
        pes_proto::codec::decode_with(&their_shape, &Framing::PES2021, MAX).is_err()
            || pes_proto::codec::decode_with(&their_shape, &Framing::PES2021, MAX)
                .is_ok_and(|p| p.is_none()),
        "an 8-byte-header frame must not pass as a 24-byte one",
    );

    // And the server can say what it was.
    let found = identify(&their_shape, MAX);
    assert!(
        found.iter().any(|c| c.framing == NO_DIGEST_PES2013.name),
        "{}",
        describe(&their_shape, MAX),
    );
}

/// A frame in the assumed shape is identified as PES 2013's, which is the same
/// thing. Stated so the pair of tests reads as "either way, we know".
#[test]
fn a_client_speaking_the_assumed_shape_is_identified_too() {
    let ours = encode_with(&Framing::PES2021, 0x0060, 1, b"payload");
    let found = identify(&ours, MAX);
    assert_eq!(found[0].framing, "pes2013");
    assert_eq!(
        found[0].digest_verified,
        Some(true),
        "and its digest checks out"
    );
}

/// Every service PES 2021 asks for has a role this project already serves for
/// the generation it is assumed to share. Nothing here says the assumption is
/// right; it says that if it is, no new plumbing is needed.
#[test]
fn it_asks_for_the_same_services_as_the_generation_it_is_assumed_to_share() {
    assert_eq!(Title::Pes2021.spec().roles, Title::Pes2013.spec().roles);
    assert_eq!(Title::Pes2021.spec().era, Title::Pes2013.spec().era);
}
