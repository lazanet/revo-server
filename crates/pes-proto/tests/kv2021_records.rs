//! A nested record goes out as a binary blob, not as an inline map.
//!
//! MessagePack can carry a nested map two ways: inline, as a `map` value, or
//! serialized on its own and carried as a `bin` value. Both decode to the same
//! thing, which is why this went unnoticed for so long - every test that
//! encoded a record and read it back passed either way.
//!
//! The second form is what the service sends. From a PES 2021 `CMD_GET_PLAYER_DATA`
//! reply, captured through this project's own proxy:
//!
//! ```text
//! a5 70 6e 61 6d 65 c5 01 61 87 a4 6e 61 6d 65 ...
//!  "  p  n  a  m  e  |bin16,353| |map7| "name"
//! ```
//!
//! and one level further in, `psn_user_id` is `c4 cb` - `bin8`, 203 bytes.
//!
//! This project sent `a5 70 6e 61 6d 65 87 ...`: the same fields, the same
//! order of magnitude of bytes, the map inline. A retail client given that
//! faulted while parsing the reply, reading through a length it took from the
//! wrong place, and exited. The reply that worked and the reply that crashed
//! it differed in nothing else.

use pes_proto::kv::KvMessage;
use pes_proto::kv2021;

/// MessagePack type bytes for the three `bin` widths.
const BIN8: u8 = 0xc4;
const BIN16: u8 = 0xc5;
const BIN32: u8 = 0xc6;

fn player_data_reply() -> KvMessage {
    let mut inner = KvMessage::default();
    inner.set_num("account_id", 76561198101724527);
    inner.set_text("online_id", "pestest");

    let mut record = KvMessage::default();
    record.set_text("name", "pestest");
    record.set_record("psn_user_id", inner);

    let mut reply = KvMessage::default();
    reply.set_text("msgid", "CMD_GET_PLAYER_DATA");
    reply.set_text("has_data", "YES");
    reply.set_record("pname", record);
    reply
}

/// The load-bearing assertion: the byte after a record's key is a `bin` type,
/// not a `map` type. Everything else about the reply can be right and a client
/// still will not survive this one being wrong.
#[test]
fn a_record_is_carried_as_a_binary_value() {
    let encoded = kv2021::encode_body(&player_data_reply());
    let at = find(&encoded, b"pname").expect("the key is in the payload");
    let type_byte = encoded[at + "pname".len()];
    assert!(
        matches!(type_byte, BIN8 | BIN16 | BIN32),
        "pname must be followed by a bin type, got {type_byte:#04x}",
    );
}

/// The same, one level deeper, because the recorded session nests them and a fix that
/// only wrapped the outer record would look right in a decoded dump.
#[test]
fn a_record_inside_a_record_is_carried_the_same_way() {
    let encoded = kv2021::encode_body(&player_data_reply());
    let at = find(&encoded, b"psn_user_id").expect("the nested key is in the payload");
    let type_byte = encoded[at + "psn_user_id".len()];
    assert!(
        matches!(type_byte, BIN8 | BIN16 | BIN32),
        "psn_user_id must be followed by a bin type, got {type_byte:#04x}",
    );
}

/// Wrapping must not change what comes back out, or every reader of a record
/// breaks to fix a writer.
#[test]
fn a_wrapped_record_reads_back_unchanged() {
    let encoded = kv2021::encode_body(&player_data_reply());
    let decoded = kv2021::decode(&encoded).expect("our own encoding decodes");

    let pname = decoded
        .record("pname")
        .expect("pname survives the round trip");
    assert_eq!(pname.text("name"), Some("pestest"));

    let psn = pname
        .record("psn_user_id")
        .expect("the nested record survives too");
    assert_eq!(psn.num("account_id"), Some(76561198101724527));
    assert_eq!(psn.text("online_id"), Some("pestest"));
}

/// A record and a list of records are the same shape on the wire, which is
/// worth pinning: lists were already written as binary and records were not,
/// and that inconsistency is what the bug was.
#[test]
fn a_list_entry_is_carried_the_same_way_as_a_record() {
    let mut entry = KvMessage::default();
    entry.set_text("svrtype", "GATE");

    let mut reply = KvMessage::default();
    reply.set_text("msgid", "CMD_GET_SVRLIST");
    reply.set_list("svrlist", vec![entry]);

    let encoded = kv2021::encode_body(&reply);
    let at = find(&encoded, b"svrlist").expect("the key is in the payload");
    // One array header byte sits between the key and its first entry.
    let type_byte = encoded[at + "svrlist".len() + 1];
    assert!(
        matches!(type_byte, BIN8 | BIN16 | BIN32),
        "a list entry must be a bin type, got {type_byte:#04x}",
    );
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// A retail PES 2021's `CMD_SEND_IPANDPORT_NTL`, the decrypted inner body as
/// captured (deflated, flag 1). Its three addresses are MessagePack maps
/// serialized into `str` values, not `bin`, and were dropped until the
/// decoder read them; the server then paired two clients with no address for
/// each other.
const IPANDPORT_NTL: &str = "000000c70000013301789ceb5a9a5b9c9e99b2cdd9d7253ed8d5cf25de33c0d1cf25c03f2824de2fc46749516166ca5946e1e5c56545259505a94b7c5dfd429725e764a6e695acf4730d71f6f174f50b5999915f5c129f989252748b41af691d88915a5c1c9f96989b9953c9b8bc38313e25b124718b5150a0a3a3af73bea357a82314d8ae2b4a4dcb49adc82c4b254fff9aa2d49cc4cad4145cba19e0ba1d3181ed9abc929cf8bcc4927890dfce09183018ae4bcbcc498dcf482cce88cfc92c2e99b009951f9f579acb0000a3d574ed";

#[test]
fn records_serialized_into_strings_are_read() {
    let bytes: Vec<u8> = (0..IPANDPORT_NTL.len() / 2)
        .map(|i| u8::from_str_radix(&IPANDPORT_NTL[i * 2..i * 2 + 2], 16).unwrap())
        .collect();
    let message = pes_proto::kv2021::decode(&bytes).expect("decodes");
    assert_eq!(message.text("msgid"), Some("CMD_SEND_IPANDPORT_NTL"));
    let host = message.record("host_addr").expect("host_addr is a record");
    assert_eq!(host.num("address_family"), Some(1));
    assert_eq!(host.text("sa_data"), Some("2RQAAMCoAJUAAAAAAAA="));
    let relayed = message
        .record("relayed_addr")
        .expect("relayed_addr is a record");
    assert_eq!(relayed.num("address_family"), Some(0));
}
