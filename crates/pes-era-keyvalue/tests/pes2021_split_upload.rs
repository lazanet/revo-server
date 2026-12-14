//! A message a PES 2021 client splits across chunk frames is reassembled,
//! inflated and answered on its own `msgid` and `rqid`.
//!
//! The fixture is one captured read from a retail client
//! (`corpus/pes2021/raw/game-sequence-upload.jsonl`): the owner's
//! `CMD_SEND_GAME_SEQUENCE_DATA`, in a `0x0070` and a `0x0072` frame, deflated.
//! Reassembled as PES 2013 text it decoded to nothing, and the refusal that
//! followed carried no `msgid` or `rqid`, which the client cannot match to its
//! request.

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_proto::{LoginCipher, Packet, Title};
use pes_runtime::{PacketBuf, TitleProfile};

#[path = "support/mod.rs"]
mod support;

fn packets() -> Option<Vec<Packet>> {
    let text = support::capture("pes2021/raw/game-sequence-upload.jsonl")?;
    let line = text.lines().next().unwrap();
    let v: serde_json::Value = serde_json::from_str(line).unwrap();
    let hex = v["bytes"].as_str().unwrap();
    let bytes: Vec<u8> = (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
        .collect();
    let key = pes_proto::Framing::PES2021.key;
    let mut out = Vec::new();
    let mut off = 0;
    while off + 24 <= bytes.len() {
        let mut frame = bytes[off..].to_vec();
        pes_proto::xor::xor_in_place_with(&mut frame, key);
        let id = u16::from_be_bytes([frame[0], frame[1]]);
        let len = u16::from_be_bytes([frame[2], frame[3]]) as usize;
        out.push(Packet {
            id,
            count: 1,
            body: frame[24..24 + len].to_vec(),
        });
        off += 24 + len;
    }
    Some(out)
}

#[test]
fn a_split_upload_is_answered_on_its_own_request() {
    let p = profile(Title::Pes2021, &Pes2021Config::default());
    let Some(packets) = packets() else { return };
    assert_eq!(
        packets.iter().map(|p| p.id).collect::<Vec<_>>(),
        vec![0x0070, 0x0072]
    );
    let mut out = PacketBuf::default();
    for packet in &packets {
        assert!(p.handle_directly(packet, &mut out));
    }
    let replies: Vec<_> = out.iter().map(|(id, body)| (id, body.to_vec())).collect();
    assert_eq!(replies.len(), 1, "one reply, after the last piece");
    let cipher = LoginCipher::pes2013().unwrap();
    let reply =
        envelope::decode_body_for(envelope::BodyFormat::MessagePack, &cipher, &replies[0].1)
            .unwrap();
    assert_eq!(reply.command(), Some("CMD_SEND_GAME_SEQUENCE_DATA"));
    assert!(reply.num("rqid").is_some());
    assert_eq!(reply.text("result"), Some("NOERR"));
}
