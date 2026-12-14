//! `pes_era_keyvalue::envelope::chunk_slice`: pulling one frame's slice out of
//! a split (multi-frame) key-value message. Its own doc names the bug this
//! guards against directly - reading `this` from the wrong offset in a FIRST
//! frame produced a 24,727-byte read out of a 1024-byte buffer against a real
//! client capture. Fuzzed here on both frame kinds since a `FIRST` frame's
//! thirteen-byte header and a `MORE`/`LAST` frame's four-byte one are two
//! different length checks over the same buffer.

#![no_main]
use libfuzzer_sys::fuzz_target;
use pes_era_keyvalue::envelope::Chunk;

fuzz_target!(|data: &[u8]| {
    let _ = pes_era_keyvalue::envelope::chunk_slice(Chunk::First, data);
    let _ = pes_era_keyvalue::envelope::chunk_slice(Chunk::More, data);
    let _ = pes_era_keyvalue::envelope::chunk_slice(Chunk::Last, data);
});
