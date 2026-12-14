//! `pes_proto::codec::Decoder`: the buffer a live connection actually reads
//! into, fed a few bytes at a time the way a TCP socket really delivers them
//! rather than one clean frame at a time. Splitting the input deterministically
//! (every 13 bytes) is what makes this different from
//! `fixedbinary_frame_decode` - a bug that only shows up when a frame's header
//! and body arrive in separate reads would never surface there.

#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut decoder = pes_proto::codec::Decoder::with_framing(pes_proto::Framing::PES6, pes_proto::DEFAULT_MAX_BODY);
    for chunk in data.chunks(13) {
        decoder.feed(chunk);
        // Drain every packet this feed completed. A decode error ends this
        // connection in the real server; here it just stops this call, since
        // the buffer only advances on success and would otherwise return the
        // same error forever.
        loop {
            match decoder.next_packet() {
                Ok(Some(_packet)) => continue,
                Ok(None) => break,
                Err(_) => return,
            }
        }
    }
});
