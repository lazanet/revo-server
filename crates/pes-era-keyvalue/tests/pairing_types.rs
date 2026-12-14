//! Every field of `CMD_WATCH_MATCHING` must go out as the type the client
//! converts it with, checked against the command schema read out of the retail
//! binary rather than against a list copied into this test.
//!
//! This exists because the pairing message was built entirely with numbers,
//! including for sixteen fields the client passes to `strtol` and three it
//! unpacks as their own MessagePack documents. A number where a document is
//! expected is the shape that faults a retail client outright, and none of it
//! was visible from the server side, because nothing sends this message yet.

use pes_era_keyvalue::matchmaking::{Constraints, Pairing, Ticket};
use pes_era_keyvalue::pairing::WATCH_MATCHING;
use pes_proto::kv::{KvMessage, KvValue};
use std::collections::HashMap;

/// The `reads:` line for one command, as `field -> text|number|record`.
///
/// The schema's `sends:` line is the request encoder and says nothing about
/// what a reply may contain, so only `reads:` is consulted.
fn reply_types(command: &str) -> HashMap<String, String> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/pes2021/reference/command-schema.txt"
    );
    let text = std::fs::read_to_string(path).expect("the corpus file is tracked in git");
    let mut lines = text.lines().skip_while(|l| l.trim_end() != command);
    lines.next().expect("the schema names this command");
    let reads = lines
        .find(|l| l.trim_start().starts_with("reads:"))
        .expect("the command has a reads line");
    reads
        .trim_start()
        .trim_start_matches("reads:")
        .split(',')
        .filter_map(|field| field.trim().split_once(':'))
        .map(|(name, kind)| (name.to_string(), kind.to_string()))
        .collect()
}

fn pairing() -> Pairing {
    let ticket = |pid, nat_type| Ticket {
        pid,
        constraints: Constraints::default(),
        nat_type,
    };
    Pairing {
        home: ticket(11, Some(3)),
        away: ticket(22, None),
    }
}

/// Walk a message and its nested records, reporting the wire type of each key.
fn wire_types(message: &KvMessage, into: &mut Vec<(String, &'static str)>) {
    for (key, value) in message.iter() {
        let kind = match value {
            KvValue::Text(_) => "text",
            KvValue::Number(_) => "number",
            KvValue::Bool(_) => "bool",
            KvValue::Record(nested) => {
                into.push((key.to_string(), "nested"));
                wire_types(nested, into);
                continue;
            }
            KvValue::List(records) => {
                into.push((key.to_string(), "nested"));
                for record in records {
                    wire_types(record, into);
                }
                continue;
            }
            _ => "other",
        };
        into.push((key.to_string(), kind));
    }
}

#[test]
fn the_pairing_message_matches_the_types_the_client_converts() {
    let expected = reply_types(WATCH_MATCHING);
    let message = pairing().announce();
    let mut ours = Vec::new();
    wire_types(&message, &mut ours);

    let mut wrong = Vec::new();
    for (key, kind) in &ours {
        // A key the schema does not name is not checked here: the client only
        // touches keys it knows, so an extra one is inert. A key it does name
        // and we type differently is what faults it.
        if let Some(want) = expected.get(key) {
            // The schema calls every nested document `record`, so a list and a
            // single record are one type to it. See `nested_means_nested`.
            let want = if want == "record" {
                "nested"
            } else {
                want.as_str()
            };
            if want != *kind {
                wrong.push(format!("{key}: client reads {want}, we send {kind}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "pairing fields typed against the client:\n  {}",
        wrong.join("\n  ")
    );
}

/// A field the client unpacks as its own document cannot be sent as a scalar,
/// so any such field we cannot fill has to be left out entirely. Absent keeps
/// the client's own default; wrong gives its unpacker a value it cannot walk.
#[test]
fn no_record_field_is_sent_as_a_scalar() {
    let expected = reply_types(WATCH_MATCHING);
    let message = pairing().announce();
    let mut ours = Vec::new();
    wire_types(&message, &mut ours);

    for (key, kind) in &ours {
        if expected.get(key).map(String::as_str) == Some("record") {
            assert_eq!(
                kind, &"nested",
                "{key} is unpacked as a document by the client"
            );
        }
    }
}

/// The schema's `record` means "the client unpacks this value's bytes as their
/// own document", which is one helper in the binary and therefore one label for
/// both a list of records and a single record.
///
/// `svrlist` settles it: it is a list, verified byte for byte against a running
/// recorded session, and the schema still types it `record`. So a `record` in
/// the schema may be satisfied by either, and only a scalar is definitely wrong.
#[test]
fn nested_means_nested_and_says_nothing_about_list_versus_record() {
    let svrlist = reply_types("CMD_GET_SVRLIST");
    assert_eq!(svrlist.get("svrlist").map(String::as_str), Some("record"));
}
