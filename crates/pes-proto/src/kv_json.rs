//! The JSON dialect PES 2017 reads its HTTP command replies in.
//!
//! **Observed.** Two decoder families share one command vocabulary in that
//! generation. A command answered over the gate's TCP connection is decoded
//! from MessagePack objects walked directly - see [`crate::kv2021`]. A command
//! answered over HTTP is decoded from a variant tree the codec parses first:
//! `NclHttpCodec` passes a format selector of zero to the routine at
//! `0x3b84c1a`, and the zero case NUL-terminates the body, calls `strlen` and
//! hands it to the parser at `0x2b8414c`, which carries the string "A valid JSON
//! document must be either an array or an object value."
//!
//! So an HTTP reply is JSON, and nested structures are ordinary JSON: the
//! generated decoders look their fields up in the parsed tree rather than
//! unpacking a field's bytes. `CmdGetDlcFilelistResult::decode` at `0x40414af`
//! reads `dlcfile_list` straight out of the tree at `this+0xb0`, with no nested
//! unpack anywhere in it, which is the difference from the TCP decoders.
//!
//! A hand-written serializer rather than a dependency, because this crate has
//! none and the value model is six cases wide.

use crate::kv::{KvMessage, KvValue};

/// Serialize a reply as the JSON object this generation's HTTP codec parses.
pub fn encode(message: &KvMessage) -> Vec<u8> {
    let mut out = String::new();
    write_object(&mut out, message);
    out.into_bytes()
}

fn write_object(out: &mut String, message: &KvMessage) {
    out.push('{');
    for (i, (key, value)) in message.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_string(out, key);
        out.push(':');
        write_value(out, value);
    }
    out.push('}');
}

fn write_value(out: &mut String, value: &KvValue) {
    match value {
        KvValue::Number(n) => out.push_str(&n.to_string()),
        KvValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        KvValue::Text(t) => write_string(out, t),
        KvValue::Record(record) => write_object(out, record),
        KvValue::List(records) => {
            out.push('[');
            for (i, record) in records.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_object(out, record);
            }
            out.push(']');
        }
        KvValue::Array(values) => {
            out.push('[');
            for (i, value) in values.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(out, value);
            }
            out.push(']');
        }
    }
}

/// A JSON string, escaped the way the grammar requires and no further.
///
/// Control characters below 0x20 have to be escaped or the document is invalid,
/// and a parser that rejects the document leaves the client with no reply at
/// all, which it reports as a failure of the command rather than of the server.
fn write_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}
