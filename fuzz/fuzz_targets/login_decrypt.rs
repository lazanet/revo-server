//! `pes_proto::LoginCipher`: Blowfish-ECB over a `0x3003` login body (PES6)
//! and over the key-value era's frame bodies (PES 2013). Untrusted length and
//! content both arrive straight off the wire before anything about the body's
//! shape is known, so both directions are worth fuzzing independently of
//! whatever decodes the plaintext afterward.

#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let pes6 = pes_proto::LoginCipher::pes6().expect("a fixed, valid key");
    let pes2013 = pes_proto::LoginCipher::pes2013().expect("a fixed, valid key");
    let mut buf = data.to_vec();
    let _ = pes6.decrypt(&mut buf);
    let mut buf = data.to_vec();
    let _ = pes2013.decrypt(&mut buf);
});
