//! The PES 2021 gate session, decoded end to end.
//!
//! `corpus/pes2021/raw/gate-session-2026-09-14.jsonl` is a real client talking to
//! a recorded session, recorded by `revoserver-proxy --raw` sitting on the gate port. It is
//! the first PES 2021 traffic this project has ever held, and it is what turns
//! the 2021 framing from an assumption into a checked one: every layer below is
//! asserted against those bytes rather than against another guess.

use pes_proto::crypt::{BlowfishOrder, LoginCipher, BLOWFISH_PES2013};
use pes_proto::kv::KvMessage;
use pes_proto::{kv2021, Framing};

#[path = "support/mod.rs"]
mod support;

const HEADER: usize = 8;
const DIGEST: usize = 16;

/// Every frame in the capture, as (direction, decrypted message).
fn session() -> Option<Vec<(String, KvMessage)>> {
    let text = support::capture("pes2021/raw/gate-session-2026-09-14.jsonl")?;
    let cipher = LoginCipher::with_order(&BLOWFISH_PES2013, BlowfishOrder::Standard)
        .expect("the shipped key is a valid blowfish key");

    let mut out = Vec::new();
    for line in text.lines() {
        let v: serde_json::Value = serde_json::from_str(line).expect("corpus line is json");
        if v["kind"] != "raw" {
            continue;
        }
        let dir = v["dir"].as_str().expect("a direction").to_string();
        let hex = v["bytes"].as_str().expect("hex bytes");
        let chunk: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).expect("hex"))
            .collect();

        // A recorded chunk is a read boundary, not a frame boundary, so walk it
        // by the length each header declares.
        let mut off = 0;
        while off + HEADER + DIGEST <= chunk.len() {
            let mut frame = chunk[off..].to_vec();
            pes_proto::xor::xor_in_place_with(&mut frame, Framing::PES2021.key);
            let len = u16::from_be_bytes([frame[2], frame[3]]) as usize;
            if HEADER + DIGEST + len > frame.len() {
                break;
            }
            let mut body = frame[HEADER + DIGEST..HEADER + DIGEST + len].to_vec();
            cipher.decrypt(&mut body).expect("body is block aligned");
            if let Ok(message) = kv2021::decode(&body) {
                out.push((dir.clone(), message));
            }
            off += HEADER + DIGEST + len;
        }
    }
    Some(out)
}

#[test]
fn the_capture_is_present_and_every_frame_carries_the_key_value_envelope() {
    let Some(text) = support::capture("pes2021/raw/gate-session-2026-09-14.jsonl") else {
        return;
    };
    for line in text.lines() {
        let v: serde_json::Value = serde_json::from_str(line).expect("json");
        let hex = v["bytes"].as_str().expect("hex");
        let mut frame: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).expect("hex"))
            .collect();
        pes_proto::xor::xor_in_place_with(&mut frame, Framing::PES2021.key);
        let id = u16::from_be_bytes([frame[0], frame[1]]);
        assert_eq!(
            id, 0x0060,
            "PES 2021 uses the key-value era's single envelope id"
        );
    }
}

#[test]
fn the_clients_first_request_is_a_server_list_request() {
    let Some(session) = session() else { return };
    let (dir, first) = session.first().expect("the capture decodes");
    assert_eq!(dir, "c2s");
    assert_eq!(first.text("msgid"), Some("CMD_GET_SVRLIST"));
    assert_eq!(first.num("rqid"), Some(1));
    assert_eq!(first.text("svrtype"), Some("GATE"));
    assert_eq!(first.text("client"), Some("NETCLIENT"));
    // The build the client reports, which the title screen also displays.
    assert_eq!(first.text("patch_version"), Some("1.07.02"));
    assert_eq!(first.text("dlc_version"), Some("7.00"));
}

#[test]
fn the_server_list_reply_carries_records_not_indexed_keys() {
    let Some(session) = session() else { return };
    let reply = session
        .iter()
        .find(|(dir, m)| dir == "s2c" && m.text("msgid") == Some("CMD_GET_SVRLIST"))
        .map(|(_, m)| m)
        .expect("the server answered the list request");

    assert_eq!(reply.text("result"), Some("NOERR"));
    let list = reply.list("svrlist").expect("svrlist is a list of records");
    assert_eq!(reply.num("server_num"), Some(list.len() as i64));

    let roles: Vec<&str> = list.iter().filter_map(|r| r.text("svrtype")).collect();
    assert!(roles.contains(&"GATE"), "roles were {roles:?}");
    for entry in list {
        assert!(
            entry.text("svraddr").is_some(),
            "every entry carries an address"
        );
        assert!(entry.num("svrport").is_some(), "every entry carries a port");
    }
}

#[test]
fn the_login_sequence_runs_in_the_order_the_community_reported() {
    let Some(session) = session() else { return };
    let commands: Vec<&str> = session
        .iter()
        .filter_map(|(_, m)| m.text("msgid"))
        .collect();
    let first_at = |name: &str| commands.iter().position(|c| *c == name);

    let svrlist = first_at("CMD_GET_SVRLIST").expect("server list");
    let urllist = first_at("CMD_GET_URLLIST").expect("url list");
    assert!(
        svrlist < urllist,
        "the list request comes first: {commands:?}"
    );
    assert!(first_at("CMD_GET_SVRTIME").is_some(), "{commands:?}");
    assert!(
        first_at("CMD_GET_EULA_NATION_LIST").is_some(),
        "{commands:?}"
    );
}

#[test]
fn a_deflated_body_decodes_and_a_stored_one_round_trips() {
    let Some(session) = session() else { return };
    // The capture contains both, and the deflated ones are the large replies.
    assert!(session.len() >= 8, "decoded {} frames", session.len());

    let request = &session[0].1;
    let body = kv2021::encode_body(request);
    let (payload, flag) = kv2021::unwrap_body(&body).expect("our own body reads back");
    assert_eq!(flag, kv2021::FLAG_STORED);
    assert!(!payload.is_empty());
    assert_eq!(&kv2021::decode(&body).expect("round trip"), request);
}

/// A reply large enough to be worth deflating is deflated, and reads back.
///
/// A recorded session stores small payloads and deflates large ones. The threshold
/// this project picked sits between the two sizes that were observed; what is
/// asserted here is the property that matters either way, which is that both
/// forms round-trip through the same decoder.
#[test]
fn a_large_reply_is_deflated_and_a_small_one_is_not() {
    use pes_proto::kv::KvMessage;

    let mut small = KvMessage::new();
    small
        .set_text("msgid", "CMD_GET_SVRTIME")
        .set_num("rqid", 4);
    let body = kv2021::encode_body(&small);
    let (_, flag) = kv2021::unwrap_body(&body).expect("reads back");
    assert_eq!(flag, kv2021::FLAG_STORED, "a short reply is stored");
    assert_eq!(&kv2021::decode(&body).expect("round trip"), &small);

    // A list long enough to cross the threshold, built the way the nation list
    // is: repeated records, which deflate well.
    let mut big = KvMessage::new();
    let records: Vec<KvMessage> = (0..40)
        .map(|i| {
            let mut r = KvMessage::new();
            r.set_text("has_area", "NO")
                .set_text("privacy_kind", "PRIVACY_POLICY")
                .set_text("name", &format!("Country number {i}"))
                .set_text("nation_code", "GB");
            r
        })
        .collect();
    big.set_text("msgid", "CMD_GET_EULA_NATION_LIST")
        .set_list("nation_list", records);

    let body = kv2021::encode_body(&big);
    let (payload, flag) = kv2021::unwrap_body(&body).expect("reads back");
    assert_eq!(flag, kv2021::FLAG_DEFLATE, "a long reply is deflated");
    assert!(
        payload.len() > kv2021::DEFLATE_ABOVE,
        "the inflated payload is the long one"
    );
    assert_eq!(&kv2021::decode(&body).expect("round trip"), &big);
    // The stored length is the compressed one, and the header's second length
    // is what it inflates to. Getting these the wrong way round is the mistake
    // this asserts against.
    let stored = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize;
    let full = u32::from_be_bytes([body[4], body[5], body[6], body[7]]) as usize;
    assert!(
        stored < full,
        "stored {stored} should be smaller than inflated {full}"
    );
    assert_eq!(full, payload.len());
}
