//! `pes_era_keyvalue::envelope::try_decode_body`: the 2010-2013 generation's
//! frame body, decrypted under the key every copy of those clients ships with
//! and then parsed as `key=value` text. Every request from a real client and
//! every probe from anything else goes through exactly this before a single
//! field is read.

#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let cipher = pes_proto::LoginCipher::pes2013().expect("a fixed, valid key");
    let _ = pes_era_keyvalue::envelope::try_decode_body(&cipher, data);
});
