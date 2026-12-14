//! `pes_proto::kv2021::decode`: the PES 2021 generation's inner body -
//! declared and inflated lengths, an optional zlib deflate, then a
//! MessagePack map. `unwrap_body`'s doc already names one bug class this
//! guards against (a declared length that disagrees with what deflate
//! actually produces); fuzzing is what catches the next one, and whatever
//! rmpv itself might do with a hostile map depth or key count on top.

#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = pes_proto::kv2021::decode(data);
});
