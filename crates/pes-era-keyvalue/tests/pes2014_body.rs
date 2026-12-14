//! PES 2014's gate body: JSON behind the 2021 generation's inner header.
//!
//! OBSERVED, 2026-10-22: the first frame a retail PES 2014 client sent to its
//! gate (TCP 9010), the whole packet as read off the socket. Its outer frame is
//! PES 2013's (XOR key, MD5, Blowfish key), and its body inflates to a JSON
//! object naming the command in `msgid`.

use pes_era_keyvalue::envelope::{self, BodyFormat};
use pes_proto::{codec, framing::Framing, KvMessage, LoginCipher, Title};

const FIRST_FRAME: &str = "5bff2e1c5b9f2e652629a64b6fc01ab4b34a09650a09ae713760236c0312938dab01a50fa1dc4a04dbd22a87ef28c1f00c6c96ceed1bdc13c22dd656527c52348729c26444cf38b3944cd57fe3ef1b20c85b131f0b3d43f5b32641b7754d6f5d0b5b2e9ea51318488aaf57b9ecd5aaf700465cfeb2c3e774434e33019e57a44a0be688e2356e399c73f99aaabba57d7b";

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn the_first_gate_frame_of_a_retail_client_decodes() {
    assert_eq!(BodyFormat::of(Title::Pes2014), BodyFormat::Json);
    let mut packet = unhex(FIRST_FRAME);
    pes_proto::xor::xor_in_place_with(&mut packet, Framing::PES2013.key);
    let header = codec::Header::from_bytes(&packet[..codec::HEADER_LEN].try_into().unwrap());
    assert_eq!(header.id, 0x0060);
    let body = &packet[codec::PREFIX_LEN..codec::PREFIX_LEN + header.len as usize];
    let cipher = LoginCipher::pes2013().unwrap();
    let message = envelope::decode_body_for(BodyFormat::Json, &cipher, body).unwrap();
    assert_eq!(message.text("msg"), Some("CMD_GET_URLLIST"));
    assert_eq!(message.text("svrtype"), Some("GATE"));
    assert_eq!(message.text("region"), Some("REGION_NA"));
    assert_eq!(message.num("rqid"), Some(2));
}

#[test]
fn a_reply_round_trips_through_the_json_body() {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut reply = KvMessage::new();
    reply.set_text("msg", "CMD_GET_URLLIST");
    reply.set_num("rqid", 2);
    reply.set_text("result", "NOERR");
    let body = envelope::encode_body_for(BodyFormat::Json, &cipher, &reply).unwrap();
    let back = envelope::decode_body_for(BodyFormat::Json, &cipher, &body).unwrap();
    assert_eq!(back.text("msg"), Some("CMD_GET_URLLIST"));
    assert_eq!(back.num("rqid"), Some(2));
    assert_eq!(back.text("result"), Some("NOERR"));
}
