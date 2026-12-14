//! The JSON dialect PES 2017 reads its HTTP command replies in.

use pes_proto::kv::KvMessage;
use pes_proto::kv_json::encode;

fn text(message: &KvMessage) -> String {
    String::from_utf8(encode(message)).expect("utf-8")
}

#[test]
fn a_reply_is_a_json_object_with_its_values_typed() {
    let mut reply = KvMessage::new();
    reply
        .set_text("msgid", "CMD_GET_DLC_FILELIST")
        .set_num("rqid", 0)
        .set_text("result", "NOERR")
        .set_bool("no_update", true);

    let json = text(&reply);
    assert!(json.starts_with('{') && json.ends_with('}'), "{json}");
    assert!(json.contains(r#""msgid":"CMD_GET_DLC_FILELIST""#), "{json}");
    assert!(json.contains(r#""rqid":0"#), "numbers are bare: {json}");
    assert!(
        json.contains(r#""no_update":true"#),
        "booleans are their own type: {json}"
    );
}

#[test]
fn nested_structures_are_ordinary_json() {
    // Unlike the MessagePack dialect, which carries a record as a binary blob
    // holding its own document. The HTTP decoders look their fields up in a
    // parsed tree, so nesting is nesting.
    let mut entry = KvMessage::new();
    entry
        .set_text("name", "dt80_100E_win.cpk")
        .set_num("size", 12);
    let mut reply = KvMessage::new();
    reply
        .set_num("dlcfile_list_count", 1)
        .set_list("dlcfile_list", vec![entry]);

    let json = text(&reply);
    assert!(
        json.contains(r#""dlcfile_list":[{"#),
        "a list is an array of objects: {json}"
    );
    assert!(json.contains(r#""name":"dt80_100E_win.cpk""#), "{json}");
}

#[test]
fn a_string_that_would_break_the_document_is_escaped() {
    // A parser that rejects the document leaves the client with no reply, which
    // it reports as the command failing rather than the server being wrong.
    let mut reply = KvMessage::new();
    reply.set_text("intro", "he said \"hi\"\nthen left\\");

    let json = text(&reply);
    assert!(json.contains(r#"\"hi\""#), "{json}");
    assert!(json.contains(r"\n"), "{json}");
    assert!(json.contains(r"\\"), "{json}");
}
