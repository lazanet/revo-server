//! Per-profile packet handling for the fixed-binary era: `TitleProfile::parse`
//! and `TitleProfile::handle_directly` on PES6's and PES5's profiles, given an
//! arbitrary packet id, count and body - the shape a client on the wire can
//! actually produce once `fixedbinary_frame_decode` has accepted a frame, but
//! skipping that step so this fuzzes the handlers directly rather than only
//! the fraction of the input space a valid frame's digest happens to pass.
//!
//! Both profiles are built with no login gate and no access policy, so
//! neither call touches a lock, a database or the network - this is what lets
//! it run under libFuzzer at all.

#![no_main]
use libfuzzer_sys::fuzz_target;
use pes_era_fixedbinary::{profile_pes5::Pes5Profile, Pes6Profile};
use pes_runtime::{PacketBuf, TitleProfile};
use pes_world::ids::ConnId;

fuzz_target!(|data: &[u8]| {
    if data.len() < 6 {
        return;
    }
    let id = u16::from_be_bytes([data[0], data[1]]);
    let count = u32::from_be_bytes([data[2], data[3], data[4], data[5]]);
    let body = &data[6..];
    let packet = pes_proto::Packet::new(id, count, body.to_vec());
    let conn = ConnId(1);

    let pes6 = Pes6Profile::new();
    let _ = pes6.parse(conn, &packet);
    let mut out = PacketBuf::new();
    let _ = pes6.handle_directly(&packet, &mut out);

    let pes5 = Pes5Profile::for_title(pes_proto::Title::Pes5);
    let _ = pes5.parse(conn, &packet);
    let mut out = PacketBuf::new();
    let _ = pes5.handle_directly(&packet, &mut out);
});
