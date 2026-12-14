//! The PES 2021 generation's inner body: MessagePack, optionally deflated.
//!
//! The commands and their field names are the key-value era's, unchanged from
//! PES 2013 - `CMD_GET_SVRLIST`, `rqid`, `svrtype`, `svrlist`. What changed is
//! how they are written down. [`crate::kv`] carries the older form, an ASCII
//! payload of `key=value` pairs; this carries the newer one.
//!
//! **Observed**, from a real client's session against a recorded session, recorded in
//! `corpus/pes2021/raw/gate-session-2026-09-14.jsonl`:
//!
//! ```text
//! offset  size  field
//!      0     4  stored payload length, big-endian
//!      4     4  uncompressed payload length, big-endian
//!      8     1  flag: 0 stored, 1 deflate
//!      9     n  MessagePack map, deflated when the flag says so
//! ```
//!
//! The two lengths are the one structural difference from PES 2013, where they
//! are always equal and [`crate::kv::KvMessage::unwrap_body`] rejects a body
//! where they differ. Here they differ exactly when the payload is compressed,
//! which is what a real client does for anything beyond a few hundred bytes.

use std::io::Read;

use rmpv::Value;

use crate::kv::{KvMessage, KvValue, BLOCK_LEN, INNER_HEADER_LEN};

/// Payload is stored as-is.
pub const FLAG_STORED: u8 = 0;
/// Payload is deflated.
pub const FLAG_DEFLATE: u8 = 1;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Kv2021Error {
    #[error("inner body is {0} bytes, shorter than the {INNER_HEADER_LEN}-byte header")]
    TooShort(usize),
    #[error("declared payload length {declared} exceeds the {available} bytes available")]
    LengthOverrun { declared: usize, available: usize },
    #[error("unknown compression flag {0}")]
    UnknownFlag(u8),
    #[error("deflate stream did not decompress: {0}")]
    Inflate(String),
    #[error("decompressed to {got} bytes, header declared {want}")]
    LengthDisagrees { want: usize, got: usize },
    #[error("header declares {declared} bytes once inflated, above the {max}-byte limit")]
    InflatedTooLarge { declared: usize, max: usize },
    #[error("deflate stream inflates past the {want} bytes the header declared")]
    InflatesPastDeclared { want: usize },
    #[error("messagepack did not decode: {0}")]
    BadMessagePack(String),
    #[error("json did not parse: {0}")]
    BadJson(String),
    #[error("top level of the payload is a {0}, not a map")]
    NotAMap(&'static str),
    #[error("maps and arrays nest deeper than {MAX_NESTING} levels")]
    TooDeep,
}

/// How deeply maps and arrays may nest, counting a record embedded in a `bin`
/// or `str` as a level like an inline one.
///
/// **Chosen**, with wide headroom over the few levels real messages use, such
/// as a list of records whose fields hold records of their own. An embedded
/// record is decoded by a fresh MessagePack read, so without a count carried
/// across those reads each one would start again at zero, and a frame of
/// nested blobs would recurse until the stack ran out.
pub const MAX_NESTING: usize = 32;

/// The most a deflated payload may declare, and inflate to.
///
/// **Chosen.** The largest inflated body observed from a real client is
/// 118,255 bytes, a `CMD_SEND_GAME_SEQUENCE_DATA` upload that arrived as 7,662
/// deflated bytes. The declared size is client-supplied, and deflate expands by
/// up to about a thousand to one, so without a limit one frame could make the
/// server allocate gigabytes. One MiB is some nine times the largest observed.
/// The limit also bounds what decoding costs past the inflated bytes, which is
/// more than the bytes themselves: a payload that is one long array of
/// single-byte integers decodes to tens of bytes of values per byte, so a
/// larger limit here multiplies into a much larger transient allocation.
pub const MAX_INFLATED: usize = 1 << 20;

/// Split an inner body into its MessagePack payload.
///
/// Returns the payload and the flag it arrived under, so a reply can be written
/// back the way the peer writes them if that ever turns out to matter.
pub fn unwrap_body(body: &[u8]) -> Result<(Vec<u8>, u8), Kv2021Error> {
    if body.len() < INNER_HEADER_LEN {
        return Err(Kv2021Error::TooShort(body.len()));
    }
    let stored = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize;
    let full = u32::from_be_bytes([body[4], body[5], body[6], body[7]]) as usize;
    let flag = body[8];

    let available = body.len() - INNER_HEADER_LEN;
    if stored > available {
        return Err(Kv2021Error::LengthOverrun {
            declared: stored,
            available,
        });
    }
    let payload = &body[INNER_HEADER_LEN..INNER_HEADER_LEN + stored];

    match flag {
        FLAG_STORED => Ok((payload.to_vec(), flag)),
        FLAG_DEFLATE => {
            if full > MAX_INFLATED {
                return Err(Kv2021Error::InflatedTooLarge {
                    declared: full,
                    max: MAX_INFLATED,
                });
            }
            // One byte past the declared size is enough to tell a stream that
            // overruns its header from one that matches it, and it is where
            // inflation stops however much more the stream would produce.
            let mut out = Vec::with_capacity(full);
            flate2::read::ZlibDecoder::new(payload)
                .take(full as u64 + 1)
                .read_to_end(&mut out)
                .map_err(|e| Kv2021Error::Inflate(e.to_string()))?;
            if out.len() > full {
                return Err(Kv2021Error::InflatesPastDeclared { want: full });
            }
            if out.len() != full {
                return Err(Kv2021Error::LengthDisagrees {
                    want: full,
                    got: out.len(),
                });
            }
            Ok((out, flag))
        }
        other => Err(Kv2021Error::UnknownFlag(other)),
    }
}

/// Decode an inner body into the message inside it.
pub fn decode(body: &[u8]) -> Result<KvMessage, Kv2021Error> {
    let (payload, _flag) = unwrap_body(body)?;
    let value = read_nested(&payload, 0)?;
    to_message(&value, 0)
}

/// Decode an inner body whose payload is a JSON object, the form PES 2014
/// writes on the gate (READ: its first request, `CMD_GET_URLLIST`, inflates to
/// `{"client":"NETCLIENT",...,"msgid":"CMD_GET_URLLIST",...}`).
///
/// The inner header, the stored and inflated lengths and the flag, is the same
/// as the MessagePack form's; only the payload differs.
pub fn decode_json(body: &[u8]) -> Result<KvMessage, Kv2021Error> {
    let (payload, _flag) = unwrap_body(body)?;
    let json: serde_json::Value =
        serde_json::from_slice(&payload).map_err(|e| Kv2021Error::BadJson(e.to_string()))?;
    to_message(&json_to_value(&json), 0)
}

fn json_to_value(json: &serde_json::Value) -> Value {
    use serde_json::Value as J;
    match json {
        J::Null => Value::Nil,
        J::Bool(b) => Value::Boolean(*b),
        J::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => Value::from(i),
            (None, Some(u), _) => Value::from(u),
            (None, None, Some(f)) => Value::F64(f),
            _ => Value::Nil,
        },
        J::String(t) => Value::from(t.as_str()),
        J::Array(items) => Value::Array(items.iter().map(json_to_value).collect()),
        J::Object(map) => Value::Map(
            map.iter()
                .map(|(k, v)| (Value::from(k.as_str()), json_to_value(v)))
                .collect(),
        ),
    }
}

/// Encode a message as an inner body with a JSON payload, stored or deflated by
/// size as [`encode_body`] does.
pub fn encode_body_json(message: &KvMessage) -> Vec<u8> {
    encode_payload(&crate::kv_json::encode(message))
}

/// Read one MessagePack value whose outermost container sits at `depth`.
///
/// rmpv spends two levels of its own budget on each map or array (the value,
/// then its contents) and up to three on a leaf (a `str` is a value, a string
/// and a byte run), so this is the budget that admits exactly the containers
/// still allowed below `depth`. [`to_message`] and [`to_value`] enforce the
/// same limit on what comes back; this one keeps rmpv's own recursion inside
/// it while reading.
fn read_nested(bytes: &[u8], depth: usize) -> Result<Value, Kv2021Error> {
    let budget = 2 * MAX_NESTING.saturating_sub(depth) + 3;
    rmpv::decode::read_value_with_max_depth(&mut &bytes[..], budget).map_err(|e| match e {
        rmpv::decode::Error::DepthLimitExceeded => Kv2021Error::TooDeep,
        e => Kv2021Error::BadMessagePack(e.to_string()),
    })
}

/// Above this many bytes a reply is deflated rather than stored.
///
/// **Chosen, and bounded by two observations.** A recorded session stored a 327-byte
/// payload and deflated a 546-byte one, so the real threshold is somewhere
/// between; 512 sits inside that range. Nothing establishes whether the client
/// requires compression above some size or merely accepts it, which is why
/// this is a constant with its reasoning attached rather than a bare number.
pub const DEFLATE_ABOVE: usize = 512;

/// Encode a message as an inner body.
///
/// Small payloads are stored and large ones deflated, matching what a live
/// server was observed doing. The flag says which was used, so a peer reading
/// this does not have to guess.
pub fn encode_body(message: &KvMessage) -> Vec<u8> {
    encode_payload(&encode_messagepack(message))
}

/// Encode a message as bare MessagePack, without the inner header.
///
/// The header in [`encode_body`] belongs to the TCP framing. The HTTP side of
/// the same protocol carries the map on its own: a recorded session answers the
/// Steam authentication endpoint with 41 bytes that are exactly a three-entry
/// map, under `application/octet-stream` (observed).
pub fn encode_messagepack(message: &KvMessage) -> Vec<u8> {
    let mut payload = Vec::new();
    rmpv::encode::write_value(&mut payload, &from_message(message, Nesting::Binary))
        .expect("writing to a Vec cannot fail");
    payload
}

/// Encode a message as bare MessagePack with nested records written inline,
/// as maps.
///
/// This is the form PES 2021's HTTP replies need. Their decoders (READ, the
/// TURN server list's `0x141e571b0`) take a list element's map count and pair
/// pointer straight out of the unpacked object without checking its type. A
/// binary value has the same layout, a length and a pointer to raw bytes, so a
/// record carried as binary is read as garbage pairs, no key matches, and the
/// element comes out empty: the client kept no TURN server from such a list
/// (observed with a debugger, list size 0 after the reply was stored).
pub fn encode_messagepack_inline(message: &KvMessage) -> Vec<u8> {
    let mut payload = Vec::new();
    rmpv::encode::write_value(&mut payload, &from_message(message, Nesting::Inline))
        .expect("writing to a Vec cannot fail");
    payload
}

/// How a nested record is written.
#[derive(Clone, Copy)]
enum Nesting {
    /// Serialized on its own and carried as a binary value (the TCP channel).
    Binary,
    /// Written in place as a map (the HTTP replies).
    Inline,
}

/// Encode an already-serialized payload, choosing stored or deflate by size.
fn encode_payload(payload: &[u8]) -> Vec<u8> {
    let full = payload.len();
    if full > DEFLATE_ABOVE {
        use std::io::Write;
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        if encoder.write_all(payload).is_ok() {
            if let Ok(deflated) = encoder.finish() {
                // Only worth it if it actually came out smaller; a payload that
                // grows under deflate is stored, which the flag still describes.
                if deflated.len() < full {
                    return frame_payload(&deflated, full, FLAG_DEFLATE);
                }
            }
        }
    }
    frame_payload(payload, full, FLAG_STORED)
}

/// Write the inner header and pad to the cipher's block size.
fn frame_payload(stored: &[u8], full: usize, flag: u8) -> Vec<u8> {
    let payload = stored;
    let len = payload.len();
    let unpadded = INNER_HEADER_LEN + len;
    let padding = (BLOCK_LEN - unpadded % BLOCK_LEN) % BLOCK_LEN;

    let mut out = Vec::with_capacity(unpadded + padding);
    out.extend_from_slice(&(len as u32).to_be_bytes());
    out.extend_from_slice(&(full as u32).to_be_bytes());
    out.push(flag);
    out.extend_from_slice(payload);
    out.resize(unpadded + padding, 0);
    out
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Nil => "nil",
        Value::Boolean(_) => "boolean",
        Value::Integer(_) => "integer",
        Value::F32(_) | Value::F64(_) => "float",
        Value::String(_) => "string",
        Value::Binary(_) => "binary",
        Value::Array(_) => "array",
        Value::Map(_) => "map",
        Value::Ext(..) => "ext",
    }
}

/// `depth` is how many containers enclose this map.
fn to_message(value: &Value, depth: usize) -> Result<KvMessage, Kv2021Error> {
    let Value::Map(pairs) = value else {
        return Err(Kv2021Error::NotAMap(type_name(value)));
    };
    if depth >= MAX_NESTING {
        return Err(Kv2021Error::TooDeep);
    }
    let mut message = KvMessage::new();
    for (key, val) in pairs {
        let Some(key) = key.as_str() else { continue };
        match to_value(val, depth + 1)? {
            Some(KvValue::Number(n)) => {
                message.set_num(key, n);
            }
            Some(KvValue::Bool(b)) => {
                message.set_bool(key, b);
            }
            Some(KvValue::Text(t)) => {
                message.set_text(key, &t);
            }
            Some(KvValue::List(records)) => {
                message.set_list(key, records);
            }
            Some(KvValue::Record(record)) => {
                message.set_record(key, record);
            }
            Some(KvValue::Array(values)) => {
                message.set_array(key, values);
            }
            // A field this grammar has no shape for is dropped rather than
            // guessed at. The alternative is inventing a rendering for it and
            // sending that to a client, which is how a wrong field silently
            // becomes a protocol claim.
            None => {}
        }
    }
    Ok(message)
}

/// Read a record that was serialized separately and embedded as a binary value.
///
/// This is how the 2021 generation writes the entries of a list: `svrlist` is an
/// array of `bin` blobs, each holding a complete MessagePack map of its own
/// rather than a map written inline (observed, in the recorded session-list
/// reply). A blob that does not hold a map is left alone. One that nests too
/// deeply is an error, the same as an inline map would be.
fn embedded_record(bytes: &[u8], depth: usize) -> Result<Option<KvMessage>, Kv2021Error> {
    let value = match read_nested(bytes, depth) {
        Ok(value) => value,
        Err(Kv2021Error::TooDeep) => return Err(Kv2021Error::TooDeep),
        Err(_) => return Ok(None),
    };
    match value {
        Value::Map(_) => to_message(&value, depth).map(Some),
        _ => Ok(None),
    }
}

/// `depth` is where a container in `value` would sit. `Ok(None)` is a field
/// this grammar has no shape for; an error refuses the whole message.
fn to_value(value: &Value, depth: usize) -> Result<Option<KvValue>, Kv2021Error> {
    Ok(match value {
        Value::Integer(n) => n.as_i64().map(KvValue::Number),
        // Its own type, not a number. Folding the two together is what kept
        // this codec from ever showing that a recorded session answers `maintenance`
        // with a boolean, and a client given an integer there refuses to go
        // online.
        Value::Boolean(b) => Some(KvValue::Bool(*b)),
        // A record can also arrive serialized into a `str` rather than a
        // `bin`: PES 2021 writes the addresses of `CMD_SEND_IPANDPORT_NTL` that
        // way (observed). Such a string starts with a map marker, which is
        // never valid UTF-8, so it cannot be mistaken for text.
        Value::String(s) => match s.as_str() {
            Some(text) => Some(KvValue::Text(text.to_string())),
            None => embedded_record(s.as_bytes(), depth)?.map(KvValue::Record),
        },
        Value::Map(_) => Some(KvValue::Record(to_message(value, depth)?)),
        Value::Binary(bytes) => embedded_record(bytes, depth)?.map(KvValue::Record),
        Value::Array(_) if depth >= MAX_NESTING => return Err(Kv2021Error::TooDeep),
        Value::Array(items) if !items.is_empty() => {
            // Every element is converted once. Only a map, or a map serialized
            // into a `bin` or a `str` (as a PES 2021 client writes its
            // `envlist` entries), converts to a record, so an array whose
            // elements all came back as records is a list of them. Converting
            // each element twice, once as a candidate record and again as a
            // scalar, doubled the work at every level of nesting.
            let values = items
                .iter()
                .map(|i| to_value(i, depth + 1))
                .collect::<Result<Vec<_>, _>>()?;
            if values.iter().all(|v| matches!(v, Some(KvValue::Record(_)))) {
                Some(KvValue::List(
                    values
                        .into_iter()
                        .filter_map(|v| match v {
                            Some(KvValue::Record(r)) => Some(r),
                            _ => None,
                        })
                        .collect(),
                ))
            } else {
                Some(KvValue::Array(values.into_iter().flatten().collect()))
            }
        }
        Value::Array(_) => Some(KvValue::Array(Vec::new())),
        Value::Nil | Value::F32(_) | Value::F64(_) | Value::Ext(..) => None,
    })
}

fn from_message(message: &KvMessage, nesting: Nesting) -> Value {
    let pairs = message
        .iter()
        // An empty list is left out rather than written as an empty array.
        //
        // **Observed, on a retail PES 2017.** Its generated decoders unpack a
        // list field's value into a fresh object and walk the result. Handed an
        // empty array they get an uninitialised object back - its data pointer
        // was a code address - and read records out of it. The first string
        // length that comes back is around two gigabytes, the allocation fails,
        // and the `std::bad_alloc` is unhandled: `RtlExitUserProcess` with code
        // 3, which is `abort`. The client dies with no dialog and no fault.
        //
        // Absent is safe where empty is not, because those decoders only touch
        // keys the reply actually carries, so a missing key leaves the field at
        // its default - the empty list the server meant. The count field beside
        // it still says zero, which is what a client reads before looping.
        //
        // This is the MessagePack generation only. PES 2013's recorded session
        // sends the empty list and that is checked byte for byte against it in
        // `pes-era-keyvalue`'s wire-reply scoring test.
        .filter(|(_, v)| !matches!(v, KvValue::List(records) if records.is_empty()))
        .map(|(k, v)| (Value::from(k), from_value(v, nesting)))
        .collect();
    Value::Map(pairs)
}

fn from_value(value: &KvValue, nesting: Nesting) -> Value {
    match value {
        KvValue::Number(n) => Value::from(*n),
        KvValue::Bool(b) => Value::from(*b),
        KvValue::Text(t) => Value::from(t.as_str()),
        // Written back the way they arrive: each entry serialized on its own
        // and carried as a binary value, not inline.
        KvValue::List(records) => {
            Value::Array(records.iter().map(|r| nested(r, nesting)).collect())
        }
        // A record goes out the way a recorded session sends one: serialized on
        // its own and carried as a binary value, not as an inline map. The
        // two decode to the same thing, so this was invisible until a client
        // was given the inline form and faulted reading it - the reply that
        // crashed it and the reply that worked differed only here.
        KvValue::Record(record) => nested(record, nesting),
        KvValue::Array(values) => {
            Value::Array(values.iter().map(|v| from_value(v, nesting)).collect())
        }
    }
}

fn nested(record: &KvMessage, nesting: Nesting) -> Value {
    match nesting {
        Nesting::Inline => from_message(record, nesting),
        Nesting::Binary => {
            let mut buf = Vec::new();
            rmpv::encode::write_value(&mut buf, &from_message(record, nesting))
                .expect("writing to a Vec cannot fail");
            Value::Binary(buf)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deflated_body(plain: &[u8], declared: u32) -> Vec<u8> {
        use std::io::Write;
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        encoder.write_all(plain).unwrap();
        let deflated = encoder.finish().unwrap();
        frame_payload(&deflated, declared as usize, FLAG_DEFLATE)
    }

    #[test]
    fn a_declared_size_above_the_limit_is_refused_before_inflating() {
        let body = deflated_body(b"\x80", u32::MAX);
        assert_eq!(
            unwrap_body(&body),
            Err(Kv2021Error::InflatedTooLarge {
                declared: u32::MAX as usize,
                max: MAX_INFLATED
            }),
        );
    }

    /// A few kilobytes of zlib that would inflate to far more than the frame
    /// admits. Declared small, so only the bound on inflation stops it.
    #[test]
    fn a_stream_that_inflates_past_its_declared_size_is_refused() {
        let bomb = vec![0u8; 8 << 20];
        let body = deflated_body(&bomb, 16);
        assert!(body.len() < 128 << 10, "the test input itself stays small");
        assert_eq!(
            unwrap_body(&body),
            Err(Kv2021Error::InflatesPastDeclared { want: 16 })
        );
    }

    #[test]
    fn a_stream_that_inflates_past_the_limit_is_refused_even_when_declared_at_it() {
        let bomb = vec![0u8; MAX_INFLATED + 1024];
        let body = deflated_body(&bomb, MAX_INFLATED as u32);
        assert_eq!(
            unwrap_body(&body),
            Err(Kv2021Error::InflatesPastDeclared { want: MAX_INFLATED })
        );
    }

    /// `{"r": bin({"r": bin(...{"a": 1}...)})}`, `levels` maps in all.
    fn nested_in_bins(levels: usize) -> Vec<u8> {
        let mut inner = vec![0x81, 0xa1, b'a', 0x01];
        for _ in 1..levels {
            let mut outer = Vec::with_capacity(inner.len() + 8);
            outer.extend_from_slice(&[0x81, 0xa1, b'r', 0xc6]);
            outer.extend_from_slice(&(inner.len() as u32).to_be_bytes());
            outer.extend_from_slice(&inner);
            inner = outer;
        }
        inner
    }

    /// `{"a": [[...[1]...]]}` with `arrays` arrays.
    fn nested_inline(arrays: usize) -> Vec<u8> {
        let mut payload = vec![0x81, 0xa1, b'a'];
        payload.extend(std::iter::repeat_n(0x91, arrays));
        payload.push(0x01);
        payload
    }

    fn stored(payload: &[u8]) -> Vec<u8> {
        frame_payload(payload, payload.len(), FLAG_STORED)
    }

    #[test]
    fn records_nested_in_blobs_up_to_the_limit_decode() {
        let mut message = decode(&stored(&nested_in_bins(MAX_NESTING))).expect("at the limit");
        for _ in 1..MAX_NESTING {
            message = message.record("r").expect("one level down").clone();
        }
        assert_eq!(message.num("a"), Some(1));
    }

    #[test]
    fn records_nested_in_blobs_past_the_limit_are_refused() {
        assert_eq!(
            decode(&stored(&nested_in_bins(MAX_NESTING + 1))),
            Err(Kv2021Error::TooDeep)
        );
    }

    /// Each blob starts a fresh MessagePack read, so this is the shape that
    /// recursed without bound when only rmpv's own depth limit applied.
    #[test]
    fn thousands_of_nested_blobs_are_refused_without_exhausting_the_stack() {
        assert_eq!(
            decode(&stored(&nested_in_bins(5_000))),
            Err(Kv2021Error::TooDeep)
        );
    }

    #[test]
    fn inline_nesting_is_held_to_the_same_limit() {
        // The map is one level and the arrays inside it are the rest.
        assert!(decode(&stored(&nested_inline(MAX_NESTING - 1))).is_ok());
        assert_eq!(
            decode(&stored(&nested_inline(MAX_NESTING))),
            Err(Kv2021Error::TooDeep)
        );
        assert_eq!(
            decode(&stored(&nested_inline(100_000))),
            Err(Kv2021Error::TooDeep)
        );
    }

    /// An array that mixes a record with a scalar is kept as an array of both,
    /// and one holding only records is a list.
    #[test]
    fn an_array_is_a_list_only_when_every_element_is_a_record() {
        let record = rmpv::Value::Map(vec![(Value::from("k"), Value::from(7))]);
        let mut blob = Vec::new();
        rmpv::encode::write_value(&mut blob, &record).unwrap();
        let top = Value::Map(vec![
            (
                Value::from("mixed"),
                Value::Array(vec![Value::Binary(blob.clone()), Value::from(1)]),
            ),
            (
                Value::from("records"),
                Value::Array(vec![Value::Binary(blob), record]),
            ),
        ]);
        let mut payload = Vec::new();
        rmpv::encode::write_value(&mut payload, &top).unwrap();
        let message = decode(&stored(&payload)).unwrap();

        let mut inner = KvMessage::new();
        inner.set_num("k", 7);
        assert_eq!(
            message.get("mixed"),
            Some(&KvValue::Array(vec![
                KvValue::Record(inner.clone()),
                KvValue::Number(1)
            ])),
        );
        assert_eq!(
            message.get("records"),
            Some(&KvValue::List(vec![inner.clone(), inner]))
        );
    }

    #[test]
    fn a_large_payload_at_its_declared_size_still_inflates() {
        let mut message = KvMessage::new();
        message
            .set_text("msgid", "CMD_SEND_GAME_SEQUENCE_DATA")
            .set_text("data", &"A".repeat(200_000));
        let body = encode_body(&message);
        assert_eq!(body[8], FLAG_DEFLATE);
        assert_eq!(decode(&body).unwrap(), message);
    }

    #[test]
    fn http_replies_write_nested_records_inline_and_the_tcp_channel_as_binary() {
        let mut entry = KvMessage::new();
        entry.set_text("address", "192.0.2.9");
        let mut message = KvMessage::new();
        message.set_list("turn_server_list", vec![entry]);

        let inline = encode_messagepack_inline(&message);
        let Value::Map(pairs) = rmpv::decode::read_value(&mut inline.as_slice()).unwrap() else {
            panic!("a map")
        };
        let Value::Array(elements) = &pairs[0].1 else {
            panic!("an array")
        };
        assert!(
            matches!(elements[0], Value::Map(_)),
            "inline: {:?}",
            elements[0]
        );

        let binary = encode_messagepack(&message);
        let Value::Map(pairs) = rmpv::decode::read_value(&mut binary.as_slice()).unwrap() else {
            panic!("a map")
        };
        let Value::Array(elements) = &pairs[0].1 else {
            panic!("an array")
        };
        assert!(
            matches!(elements[0], Value::Binary(_)),
            "binary: {:?}",
            elements[0]
        );
    }
}
