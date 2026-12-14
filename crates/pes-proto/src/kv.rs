//! The key-value message layer used by the PES 2010-2013 generation.
//!
//! Inside the verified 24-byte outer frame, packet `0x0060` carries a
//! Blowfish-encrypted body. Decrypted, that body is:
//!
//! ```text
//! [4] payload length, big-endian
//! [4] payload length, big-endian (repeated)
//! [1] flag
//! [N] ASCII payload
//! [P] NUL padding, so that 9 + N + P is a multiple of the 8-byte Blowfish block
//! ```
//!
//! The recorded length is the payload length **before** padding.
//!
//! The payload itself is comma-separated `key=value` text, with string values in
//! double quotes and numeric values bare:
//!
//! ```text
//! rqid=1,timeout=20,svrtype="GATE",lang="MX",msg="CMD_GET_SVRLIST"
//! ```
//!
//! This is a different shape from the fixed-offset binary bodies PES5 and PES6 use,
//! which is why it lives beside the codec rather than inside it: the outer framing is
//! shared across the family, the body encoding is not.

use std::collections::BTreeMap;

/// Bytes of header preceding the payload in an inner body.
pub const INNER_HEADER_LEN: usize = 9;
/// Blowfish block size, which the inner body is padded up to.
pub const BLOCK_LEN: usize = 8;

/// How many records deep a payload may nest, a list's records counting as one
/// level below the field that holds the list.
///
/// **Chosen**, with wide headroom over the shallow nesting real payloads use
/// (a list of records such as `svrlist`, a record such as `game_env`) and far
/// short of what exhausts a thread's stack.
pub const MAX_NESTING: usize = 32;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum KvError {
    #[error("inner body is {0} bytes, shorter than the {INNER_HEADER_LEN}-byte header")]
    TooShort(usize),
    #[error("declared payload length {declared} exceeds the {available} bytes available")]
    LengthOverrun { declared: usize, available: usize },
    #[error("the two length fields disagree: {first} and {second}")]
    LengthMismatch { first: u32, second: u32 },
    #[error("payload is not valid ASCII at byte {0}")]
    NotAscii(usize),
}

/// A parsed key-value message.
///
/// Ordering is not significant in observed traffic, so a sorted map is used: it makes
/// rendering deterministic, which matters for comparing against a recorded corpus.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KvMessage {
    fields: BTreeMap<String, KvValue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KvValue {
    /// A bare value, rendered without quotes.
    Number(i64),
    /// A MessagePack boolean, which is its own type on the wire.
    ///
    /// Distinct from a number because the client reads it as one. A live
    /// server's live-data flow answers `ok`, `no_update`, `update_required` and
    /// `maintenance` with `0xc2`/`0xc3`, and a client told an integer where it
    /// expects `maintenance` shows "the server may be undergoing maintenance"
    /// and refuses to go online (observed).
    ///
    /// This decoder used to fold booleans into [`KvValue::Number`] on the way
    /// in, which is why a capture never showed the difference.
    Bool(bool),
    /// A quoted string.
    Text(String),
    /// A list of records: `name=[{k=v,k=v},{k=v,k=v}]`.
    ///
    /// **Verified against the recorded session**, which is how this got
    /// into the grammar at all. It was first inferred as an indexed key,
    /// `svrlist[0].svrtype=...`, from reverse engineering that described the
    /// per-entry keys as built at runtime. Probing a captured PES 2013 server
    /// showed the real form is a nested literal, so all three spellings this
    /// project had guessed at were wrong.
    ///
    /// Every list observed so far holds records rather than scalars: `svrlist`,
    /// `bklist`, `ilist` and `ulist` all take this shape.
    List(Vec<KvMessage>),
    /// A single nested record: `name={k=v,k=v}`.
    ///
    /// Seen in a captured PES 2013 session, in `game_env`: a braced
    /// record with no surrounding brackets, distinct from [`KvValue::List`],
    /// which always wraps its records in brackets even when it holds only one.
    Record(KvMessage),
    /// An array of bare scalars: `name=["a","b"]` or `name=[1,-1]`.
    ///
    /// Seen in the same captured PES 2013 session as [`KvValue::List`],
    /// in `desiredPosition`, `pid` and `video`: brackets around scalars rather
    /// than records. Nothing observed mixes text and number elements in one
    /// array, but nothing in the grammar rules it out either, so this holds
    /// whatever elements were parsed.
    Array(Vec<KvValue>),
}

impl KvValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            KvValue::Text(s) => Some(s),
            KvValue::Number(_)
            | KvValue::Bool(_)
            | KvValue::List(_)
            | KvValue::Record(_)
            | KvValue::Array(_) => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            KvValue::Number(n) => Some(*n),
            KvValue::Text(_)
            | KvValue::Bool(_)
            | KvValue::List(_)
            | KvValue::Record(_)
            | KvValue::Array(_) => None,
        }
    }
}

/// Decimal text of `n`, the same bytes `format!("{n}")` gives.
fn push_i64(out: &mut String, n: i64) {
    let mut digits = [0u8; 20];
    let mut at = digits.len();
    let mut rest = n.unsigned_abs();
    loop {
        at -= 1;
        digits[at] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    if n < 0 {
        out.push('-');
    }
    // Only ASCII digits were written.
    out.push_str(std::str::from_utf8(&digits[at..]).unwrap_or("0"));
}

impl KvMessage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Set a boolean, which is not the same as setting zero or one.
    pub fn set_bool(&mut self, key: &str, value: bool) -> &mut Self {
        self.fields.insert(key.to_string(), KvValue::Bool(value));
        self
    }

    /// Read a boolean. A number is not accepted as one.
    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.get(key) {
            Some(KvValue::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    pub fn set_num(&mut self, key: &str, value: i64) -> &mut Self {
        self.fields.insert(key.to_string(), KvValue::Number(value));
        self
    }

    pub fn set_text(&mut self, key: &str, value: &str) -> &mut Self {
        self.fields
            .insert(key.to_string(), KvValue::Text(value.to_string()));
        self
    }

    pub fn get(&self, key: &str) -> Option<&KvValue> {
        self.fields.get(key)
    }

    /// Set a list of records. See [`KvValue::List`].
    pub fn set_list(&mut self, key: &str, records: Vec<KvMessage>) -> &mut Self {
        self.fields.insert(key.to_string(), KvValue::List(records));
        self
    }

    pub fn list(&self, key: &str) -> Option<&[KvMessage]> {
        match self.fields.get(key) {
            Some(KvValue::List(records)) => Some(records),
            _ => None,
        }
    }

    /// Set a single nested record. See [`KvValue::Record`].
    pub fn set_record(&mut self, key: &str, record: KvMessage) -> &mut Self {
        self.fields.insert(key.to_string(), KvValue::Record(record));
        self
    }

    pub fn record(&self, key: &str) -> Option<&KvMessage> {
        match self.fields.get(key) {
            Some(KvValue::Record(record)) => Some(record),
            _ => None,
        }
    }

    /// Set an array of bare scalars. See [`KvValue::Array`].
    pub fn set_array(&mut self, key: &str, values: Vec<KvValue>) -> &mut Self {
        self.fields.insert(key.to_string(), KvValue::Array(values));
        self
    }

    pub fn array(&self, key: &str) -> Option<&[KvValue]> {
        match self.fields.get(key) {
            Some(KvValue::Array(values)) => Some(values),
            _ => None,
        }
    }

    /// Set an array of quoted strings. Every array observed so far is
    /// homogeneous, which is what this and [`KvMessage::set_num_array`] assume.
    pub fn set_text_array(&mut self, key: &str, values: &[&str]) -> &mut Self {
        let values = values
            .iter()
            .map(|s| KvValue::Text(s.to_string()))
            .collect();
        self.set_array(key, values)
    }

    /// Set an array of bare numbers. See [`KvMessage::set_text_array`].
    pub fn set_num_array(&mut self, key: &str, values: &[i64]) -> &mut Self {
        let values = values.iter().map(|n| KvValue::Number(*n)).collect();
        self.set_array(key, values)
    }

    pub fn text(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_str()
    }

    pub fn num(&self, key: &str) -> Option<i64> {
        self.get(key)?.as_i64()
    }

    /// The command this message carries, if any.
    ///
    /// Every observed message names its command in `msg`, which is what a dispatcher
    /// keys on.
    pub fn command(&self) -> Option<&str> {
        self.text("msg")
    }

    pub fn len(&self) -> usize {
        self.fields.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &KvValue)> {
        self.fields.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// Render to the comma-separated payload text.
    pub fn to_payload(&self) -> String {
        let mut out = String::new();
        self.write_payload(&mut out);
        out
    }

    /// Append the payload text to `out`. Records nest into the same buffer and
    /// numbers are written by hand: a lobby list is rendered once per occupant
    /// per arrival, and a `String` and a `fmt` call per field was the largest
    /// single cost of a PES 2013 lobby entry (OBSERVED, sampled worker thread).
    fn write_payload(&self, out: &mut String) {
        for (i, (k, v)) in self.fields.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(k);
            out.push('=');
            match v {
                KvValue::Number(n) => push_i64(out, *n),
                // Rendered as a word so a decoded capture shows which fields
                // are booleans; folding them into 0 and 1 is what hid the
                // distinction that mattered.
                KvValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                KvValue::Text(s) => {
                    out.push('"');
                    out.push_str(s);
                    out.push('"');
                }
                KvValue::List(records) => {
                    out.push('[');
                    for (j, record) in records.iter().enumerate() {
                        if j > 0 {
                            out.push(',');
                        }
                        out.push('{');
                        record.write_payload(out);
                        out.push('}');
                    }
                    out.push(']');
                }
                KvValue::Record(record) => {
                    out.push('{');
                    record.write_payload(out);
                    out.push('}');
                }
                KvValue::Array(values) => {
                    out.push('[');
                    // Every observed array holds bare scalars, same as the
                    // top-level Number/Text cases above. A nested List, Record or
                    // Array is not a shape the recorded session sends here, so it
                    // is dropped rather than given a spelling nothing verifies.
                    //
                    // Dropped before the separator is written, not after.
                    // Skipping mid-loop would leave the comma that preceded the
                    // skipped element behind and emit `[1,,2]`, which is a
                    // payload no parser reads and nothing here would have
                    // caught.
                    let mut first = true;
                    for value in values {
                        if matches!(
                            value,
                            KvValue::List(_) | KvValue::Record(_) | KvValue::Array(_)
                        ) {
                            continue;
                        }
                        if !first {
                            out.push(',');
                        }
                        first = false;
                        match value {
                            KvValue::Number(n) => push_i64(out, *n),
                            KvValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                            KvValue::Text(s) => {
                                out.push('"');
                                out.push_str(s);
                                out.push('"');
                            }
                            _ => {}
                        }
                    }
                    out.push(']');
                }
            }
        }
    }

    /// Parse payload text.
    ///
    /// Deliberately lenient: unparsable fields are skipped rather than failing the
    /// whole message. A single unrecognised field in a login response should not
    /// discard the fields around it while the protocol is still being mapped.
    pub fn parse_payload(text: &str) -> Self {
        Self::parse_nested(text, 0)
    }

    /// [`Self::parse_payload`] for a record `level` records down.
    ///
    /// A record nested past [`MAX_NESTING`] is dropped with its field, the way
    /// any other field this parser cannot read is, and nothing inside it is
    /// parsed. Each level of braces is a call, so without the limit a payload
    /// of nothing but `a={` recursed once per three bytes.
    fn parse_nested(text: &str, level: usize) -> Self {
        let mut msg = Self::new();
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            // Key runs to '='.
            let key_start = i;
            while i < bytes.len() && bytes[i] != b'=' {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let key = text[key_start..i].trim().to_string();
            i += 1; // skip '='

            let value = if i < bytes.len() && bytes[i] == b'"' {
                // Quoted: read to the closing quote. Commas inside quotes are data,
                // which is why this is a scanner rather than a split on ','.
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += 1;
                }
                let s = text[start..i.min(bytes.len())].to_string();
                if i < bytes.len() {
                    i += 1; // skip closing quote
                }
                Some(KvValue::Text(s))
            } else if i < bytes.len() && bytes[i] == b'[' {
                // Either a list of records, `[{k=v},{k=v}]`, or an array of
                // bare scalars, `["a","b"]` or `[1,-1]`. Which one it is
                // depends on the first non-space character after the bracket:
                // a brace means records, anything else means scalars. An
                // empty `[]` is ambiguous on its own - the corpus has
                // `player_data=[]` for an empty list of records, so an empty
                // bracket is kept as an empty List, matching behaviour from
                // before arrays existed.
                let mut peek = i + 1;
                while peek < bytes.len() && bytes[peek] == b' ' {
                    peek += 1;
                }
                let is_list = peek >= bytes.len() || bytes[peek] == b'{' || bytes[peek] == b']';

                // Scanned by bracket depth rather than split on commas,
                // because a record is full of them. Quoted spans are skipped
                // whole for the same reason the scalar case does it: a comma
                // or a brace inside quotes is data.
                let start = i;
                let mut depth = 0i32;
                let mut in_quotes = false;
                while i < bytes.len() {
                    match bytes[i] {
                        b'"' => in_quotes = !in_quotes,
                        b'[' | b'{' if !in_quotes => depth += 1,
                        b']' | b'}' if !in_quotes => {
                            depth -= 1;
                            if depth == 0 {
                                i += 1;
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                let end = i.min(bytes.len());
                if is_list {
                    (level < MAX_NESTING)
                        .then(|| KvValue::List(parse_records(&text[start..end], level + 1)))
                } else {
                    // Strip the surrounding brackets before splitting on
                    // scalars. Depth 0 here means the closing ']' was found,
                    // so it is the last byte of the slice; an unclosed
                    // bracket leaves nothing to strip on that end.
                    let inner = if depth == 0 {
                        &text[start + 1..end - 1]
                    } else {
                        &text[start + 1..end]
                    };
                    Some(KvValue::Array(parse_array_elements(inner)))
                }
            } else if i < bytes.len() && bytes[i] == b'{' {
                // A single nested record, no surrounding brackets. Same depth
                // and quote tracking as the list case, just for '{'/'}' instead
                // of '['/']'.
                i += 1;
                let start = i;
                let mut depth = 1i32;
                let mut in_quotes = false;
                while i < bytes.len() && depth > 0 {
                    match bytes[i] {
                        b'"' => in_quotes = !in_quotes,
                        b'{' if !in_quotes => depth += 1,
                        b'}' if !in_quotes => depth -= 1,
                        _ => {}
                    }
                    i += 1;
                }
                let end = if depth == 0 { i - 1 } else { i };
                (level < MAX_NESTING)
                    .then(|| KvValue::Record(Self::parse_nested(&text[start..end], level + 1)))
            } else {
                let start = i;
                while i < bytes.len() && bytes[i] != b',' {
                    i += 1;
                }
                text[start..i]
                    .trim()
                    .parse::<i64>()
                    .ok()
                    .map(KvValue::Number)
            };

            if let Some(v) = value {
                if !key.is_empty() {
                    msg.fields.insert(key, v);
                }
            }
            // Skip the separator.
            while i < bytes.len() && bytes[i] == b',' {
                i += 1;
            }
        }
        msg
    }

    /// Wrap payload text into an inner body, padded ready for Blowfish.
    ///
    /// See [`KvMessage::to_payload`] for the grammar.
    pub fn wrap(payload: &str, flag: u8) -> Vec<u8> {
        let bytes = payload.as_bytes();
        let len = bytes.len();
        let unpadded = INNER_HEADER_LEN + len;
        let padding = (BLOCK_LEN - unpadded % BLOCK_LEN) % BLOCK_LEN;

        let mut out = Vec::with_capacity(unpadded + padding);
        // The length appears twice. Both carry the unpadded payload length.
        out.extend_from_slice(&(len as u32).to_be_bytes());
        out.extend_from_slice(&(len as u32).to_be_bytes());
        out.push(flag);
        out.extend_from_slice(bytes);
        out.resize(unpadded + padding, 0);
        out
    }

    /// Encode this message as a padded inner body.
    pub fn to_inner_body(&self, flag: u8) -> Vec<u8> {
        Self::wrap(&self.to_payload(), flag)
    }

    /// Extract payload text from a decrypted inner body.
    pub fn unwrap_body(body: &[u8]) -> Result<(&str, u8), KvError> {
        if body.len() < INNER_HEADER_LEN {
            return Err(KvError::TooShort(body.len()));
        }
        let first = u32::from_be_bytes([body[0], body[1], body[2], body[3]]);
        let second = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
        if first != second {
            return Err(KvError::LengthMismatch { first, second });
        }
        let flag = body[8];

        let declared = first as usize;
        let available = body.len() - INNER_HEADER_LEN;
        if declared > available {
            return Err(KvError::LengthOverrun {
                declared,
                available,
            });
        }

        let payload = &body[INNER_HEADER_LEN..INNER_HEADER_LEN + declared];
        if let Some(pos) = payload.iter().position(|b| !b.is_ascii()) {
            return Err(KvError::NotAscii(pos));
        }
        // Checked ASCII above, so this cannot fail.
        Ok((core::str::from_utf8(payload).expect("ascii is utf8"), flag))
    }

    /// Parse a decrypted inner body into a message.
    pub fn from_inner_body(body: &[u8]) -> Result<Self, KvError> {
        let (payload, _flag) = Self::unwrap_body(body)?;
        Ok(Self::parse_payload(payload))
    }
}

/// Split `[{...},{...}]` into its records.
///
/// Depth-scanned and quote-aware, for the same reason the value scanner is:
/// braces and commas inside a quoted string are data.
fn parse_records(text: &str, level: usize) -> Vec<KvMessage> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut in_quotes = false;
    let mut depth = 0i32;
    let mut start = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => in_quotes = !in_quotes,
            b'{' if !in_quotes => {
                if depth == 0 {
                    start = i + 1;
                }
                depth += 1;
            }
            b'}' if !in_quotes => {
                depth -= 1;
                if depth == 0 {
                    out.push(KvMessage::parse_nested(&text[start..i], level));
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Split the interior of `["a","b"]` or `[1,-1]` into its scalar elements.
///
/// Simpler than [`parse_records`]: elements are bare scalars rather than
/// nested structures, so a quoted span just needs to skip to its own closing
/// quote and a bare span just needs to run to the next comma, the same rules
/// the top-level scalar cases in `parse_payload` already use.
fn parse_array_elements(text: &str) -> Vec<KvValue> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b',' || bytes[i] == b' ') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'"' {
            i += 1;
            let start = i;
            while i < bytes.len() && bytes[i] != b'"' {
                i += 1;
            }
            out.push(KvValue::Text(text[start..i.min(bytes.len())].to_string()));
            if i < bytes.len() {
                i += 1; // skip closing quote
            }
        } else {
            let start = i;
            while i < bytes.len() && bytes[i] != b',' {
                i += 1;
            }
            if let Ok(n) = text[start..i].trim().parse::<i64>() {
                out.push(KvValue::Number(n));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_text_spells_every_value_kind() {
        let mut inner = KvMessage::new();
        inner.set_num("a", -7);
        let mut m = KvMessage::new();
        m.set_num("big", i64::MAX);
        m.set_num("low", i64::MIN);
        m.set_num("zero", 0);
        m.set_bool("flag", false);
        m.set_bool("on", true);
        m.set_text("t", "x y");
        m.set_list("l", vec![inner.clone(), inner.clone()]);
        m.set_record("r", inner.clone());
        m.set_array(
            "arr",
            vec![
                KvValue::Number(12),
                KvValue::Record(inner),
                KvValue::Text("q".into()),
                KvValue::Bool(true),
            ],
        );
        assert_eq!(
            m.to_payload(),
            "arr=[12,\"q\",true],big=9223372036854775807,flag=false,l=[{a=-7},{a=-7}],\
             low=-9223372036854775808,on=true,r={a=-7},t=\"x y\",zero=0"
        );
    }

    /// The first decrypted gate message reported by PES 2013 research. Used as a
    /// shape check: whatever else is unknown, this must parse.
    const OBSERVED_GATE_REQUEST: &str =
        r#"rqid=1,timeout=20,svrtype="GATE",lang="MX",client="NETCLIENT",msg="CMD_GET_SVRLIST""#;

    #[test]
    fn parses_an_observed_gate_request() {
        let m = KvMessage::parse_payload(OBSERVED_GATE_REQUEST);
        assert_eq!(m.num("rqid"), Some(1));
        assert_eq!(m.num("timeout"), Some(20));
        assert_eq!(m.text("svrtype"), Some("GATE"));
        assert_eq!(m.text("lang"), Some("MX"));
        assert_eq!(m.text("client"), Some("NETCLIENT"));
        assert_eq!(m.command(), Some("CMD_GET_SVRLIST"));
        assert_eq!(m.len(), 6);
    }

    #[test]
    fn payload_round_trips() {
        let m = KvMessage::parse_payload(OBSERVED_GATE_REQUEST);
        assert_eq!(KvMessage::parse_payload(&m.to_payload()), m);
    }

    #[test]
    fn commas_inside_quotes_are_data_not_separators() {
        // A naive split on ',' loses this, and room names and chat text are exactly
        // where a comma will show up.
        let m = KvMessage::parse_payload(r#"name="Real, Madrid",id=7"#);
        assert_eq!(m.text("name"), Some("Real, Madrid"));
        assert_eq!(m.num("id"), Some(7));
    }

    #[test]
    fn an_unparsable_field_does_not_discard_its_neighbours() {
        let m = KvMessage::parse_payload(r#"a=1,b=notanumber,c=3"#);
        assert_eq!(m.num("a"), Some(1));
        assert_eq!(m.num("c"), Some(3));
        assert_eq!(m.get("b"), None);
    }

    #[test]
    fn inner_body_pads_to_a_blowfish_block() {
        for len in 0..40usize {
            let payload = "x".repeat(len);
            let body = KvMessage::wrap(&payload, 0);
            assert_eq!(body.len() % BLOCK_LEN, 0, "not block-aligned at len {len}");
            assert!(body.len() >= INNER_HEADER_LEN + len);
            assert!(body.len() < INNER_HEADER_LEN + len + BLOCK_LEN);
        }
    }

    #[test]
    fn inner_body_records_the_unpadded_length() {
        let body = KvMessage::wrap("abc", 0);
        assert_eq!(u32::from_be_bytes([body[0], body[1], body[2], body[3]]), 3);
        assert_eq!(u32::from_be_bytes([body[4], body[5], body[6], body[7]]), 3);
        let (payload, _) = KvMessage::unwrap_body(&body).unwrap();
        assert_eq!(payload, "abc", "padding must not leak into the payload");
    }

    #[test]
    fn inner_body_round_trips_a_message() {
        let mut m = KvMessage::new();
        m.set_num("rqid", 42)
            .set_text("msg", "CMD_LOGIN")
            .set_text("name", "tester");
        let body = m.to_inner_body(0);
        assert_eq!(KvMessage::from_inner_body(&body).unwrap(), m);
    }

    #[test]
    fn flag_survives_the_round_trip() {
        let body = KvMessage::wrap("a=1", 0x7f);
        assert_eq!(KvMessage::unwrap_body(&body).unwrap().1, 0x7f);
    }

    #[test]
    fn a_truncated_body_is_rejected() {
        assert_eq!(KvMessage::unwrap_body(&[0u8; 4]), Err(KvError::TooShort(4)));
    }

    #[test]
    fn a_lying_length_field_is_rejected_rather_than_read_past() {
        let mut body = KvMessage::wrap("abc", 0);
        body[3] = 0xff;
        body[7] = 0xff;
        assert!(matches!(
            KvMessage::unwrap_body(&body),
            Err(KvError::LengthOverrun { .. })
        ));
    }

    /// `a={a={...a={n=1}...}}`, `levels` records below the message.
    fn nested_records(levels: usize) -> String {
        format!(
            "{}n=1{},msg=\"CMD_X\"",
            "a={".repeat(levels),
            "}".repeat(levels)
        )
    }

    /// `a=[{a=[{...}]}]`, `levels` lists below the message.
    fn nested_lists(levels: usize) -> String {
        format!(
            "{}n=1{},msg=\"CMD_X\"",
            "a=[{".repeat(levels),
            "}]".repeat(levels)
        )
    }

    /// How many records down the chain of `a` fields runs, and what is there.
    fn innermost(mut m: &KvMessage) -> (usize, &KvMessage) {
        let mut depth = 0;
        loop {
            match m.get("a") {
                Some(KvValue::Record(r)) => m = r,
                Some(KvValue::List(l)) if l.len() == 1 => m = &l[0],
                _ => return (depth, m),
            }
            depth += 1;
        }
    }

    #[test]
    fn nesting_up_to_the_limit_is_parsed() {
        for text in [nested_records(MAX_NESTING), nested_lists(MAX_NESTING)] {
            let m = KvMessage::parse_payload(&text);
            let (depth, deepest) = innermost(&m);
            assert_eq!(depth, MAX_NESTING);
            assert_eq!(deepest.num("n"), Some(1));
        }
    }

    #[test]
    fn nesting_past_the_limit_is_dropped_and_its_neighbours_kept() {
        for text in [
            nested_records(MAX_NESTING + 1),
            nested_lists(MAX_NESTING + 1),
        ] {
            let m = KvMessage::parse_payload(&text);
            let (depth, deepest) = innermost(&m);
            assert_eq!(depth, MAX_NESTING);
            assert!(
                deepest.is_empty(),
                "the record past the limit is dropped with its field"
            );
            assert_eq!(m.command(), Some("CMD_X"));
        }
    }

    /// About what a reassembled split message can carry. Parsed one call per
    /// level, this exhausted the stack.
    #[test]
    fn a_megabyte_of_nesting_does_not_exhaust_the_stack() {
        for text in [nested_records(170_000), nested_lists(170_000)] {
            let m = KvMessage::parse_payload(&text);
            assert_eq!(innermost(&m).0, MAX_NESTING);
            assert_eq!(m.command(), Some("CMD_X"));
        }
    }

    #[test]
    fn disagreeing_length_fields_are_rejected() {
        let mut body = KvMessage::wrap("abc", 0);
        body[7] = 9;
        assert!(matches!(
            KvMessage::unwrap_body(&body),
            Err(KvError::LengthMismatch {
                first: 3,
                second: 9
            })
        ));
    }
}
