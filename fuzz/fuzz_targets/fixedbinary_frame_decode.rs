//! The fixed-binary era's frame decode: XOR-obfuscated header, MD5 digest,
//! then a body of whatever length the header declares. This is the first
//! thing untrusted bytes off the wire go through, before any title profile
//! ever sees them - see `pes_proto::codec::decode_with`.

#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = pes_proto::codec::decode_with(data, &pes_proto::Framing::PES6, pes_proto::DEFAULT_MAX_BODY);
    // A non-PES6 title uses a different key and digest; both paths share the
    // same decode logic, but a fuzz target only needs one framing to
    // exercise it - the key is XORed in, not branched on.
});
