//! The envelope every command of this era travels in.
//!
//! Four things are constant across the whole generation, and knowing them is
//! most of what it takes to answer a command whose fields nobody has mapped:
//!
//! - the packet id, [`ENVELOPE_ID`], the same in both directions
//! - `msg`, naming the command
//! - `rqid`, which a client uses to match a reply to its request
//! - `result`, which every reply carries
//!
//! A reply that gets those four right is well-formed even when its payload is
//! empty, which is what the unhandled-command seam relies on.

use pes_proto::{kv2021, KvMessage, KvValue, LoginCipher, Title};

/// The packet id every command and every reply travels on.
///
/// Verified: `corpus/pes2013/pes2013.pcap` carries a real client's
/// `CMD_GET_SVRLIST` on this id, and the recorded replies use the
/// same one. So unlike the fixed-binary era there is no reply id to derive, and
/// the packet id says nothing about which
/// command a frame carries.
pub const ENVELOPE_ID: u16 = 0x0060;

/// The three ids a message too large for one frame is split across.
///
/// **Observed**, from a retail PES 2013 uploading its avatar: `CMD_SET_AVATAR`
/// carries 12,288 bytes as hex text, and the message that results is 24,727
/// bytes, far past what one frame holds. The client sends it as twenty-five
/// frames on these ids instead of [`ENVELOPE_ID`] - one `FIRST`, twenty-three
/// `MORE`, one `LAST`.
///
/// **This is not a second framing.** The outer frame is the same in every
/// respect: the same 8-byte header, the same MD5, the same Blowfish-ECB body
/// under the same key, and the same continuous XOR over the stream. The packet
/// counter continues from the key-value conversation on the same connection, so
/// these interleave with ordinary commands rather than replacing them. Only the
/// id and the inner header differ.
///
/// A server that does not know them answers nothing - there is no command name
/// to refuse - and the client waits for an acknowledgement that never comes and
/// reports the timeout as "Unable to connect." (observed). That is why an
/// unknown id here is worse than an unknown command.
/// The most a single frame of this family carries, body included.
///
/// **OBSERVED.** A PES 2013 client splits anything longer across
/// [`CHUNK_FIRST_ID`], [`CHUNK_MORE_ID`] and [`CHUNK_LAST_ID`], and its own
/// chunks are exactly 1024 bytes of inner body. Across every capture in this
/// repository the largest reply it ever accepted was 664 bytes, and the only
/// replies this server ever sent above 1024 were `CMD_GET_PLAYERINFO` - which
/// is the one the client closed the connection on, every session, reported as
/// "Unable to connect.".
///
/// PES 2021 shares this framing, down to the obfuscation key, and the limit
/// holds there too: a 1,317-byte deflated `CMD_GET_MYCLUB_MAIN_SQUAD` reply in
/// one frame never reached the command's decoder (traced on a retail client,
/// 2026-10-04), so [`encode_frames_for`] splits both eras' replies past it.
pub const MAX_FRAME_BODY: usize = 1024;

/// The size a reply is split above.
///
/// [`MAX_FRAME_BODY`] by default, which is what the client's own chunks are.
/// `PES13_SPLIT_ABOVE` overrides it, because what a client will *accept* in one
/// frame is not settled: the largest single reply one has been seen to accept
/// here is 664 bytes, and a 720-byte `CMD_GET_PLAYERINFO` that it acknowledges
/// on the wire still times out inside the client. Lowering this is how that is
/// tested without guessing a new constant into the code.
fn split_above() -> usize {
    static CACHED: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CACHED.get_or_init(|| {
        std::env::var("PES13_SPLIT_ABOVE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(MAX_FRAME_BODY)
    })
}

pub const CHUNK_FIRST_ID: u16 = 0x0070;
pub const CHUNK_MORE_ID: u16 = 0x0071;
pub const CHUNK_LAST_ID: u16 = 0x0072;

/// Which part of a split message a frame carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chunk {
    First,
    More,
    Last,
}

impl Chunk {
    /// The part this packet id carries, or `None` for an id that is not one.
    pub fn of(id: u16) -> Option<Self> {
        match id {
            CHUNK_FIRST_ID => Some(Chunk::First),
            CHUNK_MORE_ID => Some(Chunk::More),
            CHUNK_LAST_ID => Some(Chunk::Last),
            _ => None,
        }
    }
}

/// Split a payload across chunk frames, or `None` if it fits in one.
///
/// The inverse of [`chunk_slice`], and the layout is documented there: a FIRST
/// frame carries `total`, `this`, `total` and the stored flag before its slice,
/// thirteen bytes; MORE and LAST carry their own `this` and nothing else, four
/// bytes. Every frame's inner body is padded to the cipher's block, and the
/// whole message is the slices end to end with no separator.
///
/// Sized so each inner body lands on [`MAX_FRAME_BODY`], which is what the
/// client does with its own: 1011 bytes of payload behind the long header and
/// 1020 behind the short one.
///
/// # What the client does with these, read from its own receive path
///
/// OBSERVED (static), from `FUN_010fd340` (FIRST) and `FUN_010fd580` (LAST) in
/// a dump of the running client. Both matter to what this function may emit:
///
/// - A FIRST frame allocates `total + 1` bytes for the transfer and `total + 1`
///   again for the finished message, and **memsets both to zero**. The two
///   lengths are the first and third `u32`; nothing else sizes either buffer.
/// - A slice is dropped, silently, if it exceeds 1016 bytes in a FIRST frame or
///   1020 in a MORE or LAST one. [`MAX_FRAME_BODY`] minus each header is inside
///   both.
/// - LAST finishes with `strcpy` from the transfer buffer into the message
///   buffer and then writes a NUL at `total`. So the two `u32` lengths must be
///   **equal**: a transfer shorter than the message leaves the copy reading
///   past what was received, and a transfer longer overruns a message buffer
///   sized from the other number.
/// - No terminator travels in the slices. The client's own 24,728-byte upload
///   carries none, and the zeroed buffer is what stops the copy.
/// - The FIRST frame's flag byte selects the payload's storage: zero is stored,
///   and a non-zero byte sends the reassembled bytes through zlib `uncompress`
///   instead. This era stores, so it is zero (see [`INNER_FLAG`]).
pub fn chunk_payload(payload: &str, flag: u8) -> Option<Vec<(u16, Vec<u8>)>> {
    chunk_bytes(payload.as_bytes(), payload.len() as u32, flag)
}

/// [`chunk_payload`] over raw bytes, with the size they inflate to.
///
/// The FIRST frame's third `u32` is that size: a PES 2021 client splitting its
/// own deflated `CMD_SEND_GAME_SEQUENCE_DATA` writes the deflated total, this
/// slice, the inflated size and flag 1 (OBSERVED on the wire,
/// `docs/pes2021-matching-sequence.md`). For stored text it equals the total.
pub fn chunk_bytes(bytes: &[u8], uncompressed: u32, flag: u8) -> Option<Vec<(u16, Vec<u8>)>> {
    let total = bytes.len() as u32;
    if pes_proto::kv::INNER_HEADER_LEN + bytes.len() <= split_above() {
        return None;
    }

    const FIRST_HEADER: usize = 13;
    const MORE_HEADER: usize = 4;
    // The budget is the same size a message is split above, not the constant.
    // Taking it from the constant while splitting on a smaller threshold emits
    // ONE frame carrying CHUNK_FIRST_ID and no CHUNK_LAST_ID, and the client
    // waits for the rest of a message that never comes - which is exactly what
    // it did, hanging at the gate on the first reply.
    let budget = split_above();
    let first_room = budget - FIRST_HEADER;
    let more_room = budget - MORE_HEADER;

    let mut out: Vec<(u16, Vec<u8>)> = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let first = at == 0;
        let room = if first { first_room } else { more_room };
        let take = room.min(bytes.len() - at);
        let slice = &bytes[at..at + take];
        at += take;
        let last = at >= bytes.len();

        let mut body = Vec::with_capacity(MAX_FRAME_BODY);
        if first {
            body.extend_from_slice(&total.to_be_bytes());
            body.extend_from_slice(&(take as u32).to_be_bytes());
            body.extend_from_slice(&uncompressed.to_be_bytes());
            body.push(flag);
        } else {
            body.extend_from_slice(&(take as u32).to_be_bytes());
        }
        body.extend_from_slice(slice);
        // The cipher works in blocks, same as a single-frame body.
        let pad = (pes_proto::kv::BLOCK_LEN - body.len() % pes_proto::kv::BLOCK_LEN)
            % pes_proto::kv::BLOCK_LEN;
        body.resize(body.len() + pad, 0);

        let id = if first {
            CHUNK_FIRST_ID
        } else if last {
            CHUNK_LAST_ID
        } else {
            CHUNK_MORE_ID
        };
        out.push((id, body));
    }
    Some(out)
}

/// One chunk's slice of the message, taken out of a frame body.
///
/// # The inner header, and why the first frame's is longer
///
/// A `FIRST` frame carries thirteen bytes before its slice:
///
/// ```text
/// u32  total       bytes in the whole message
/// u32  this        bytes in this frame's slice
/// u32  total       again
/// u8   flag        0 stored, as everywhere else in this era
/// ```
///
/// The last nine of those are the ordinary inner header every [`ENVELOPE_ID`]
/// frame has - `this`, `total`, `flag` - which is why a single-frame message
/// shows the same number twice: there, this slice *is* the whole message. The
/// `u32` in front is the split transfer's own, and it says how much is coming.
///
/// `MORE` and `LAST` carry four bytes, their own `this`, and nothing else. The
/// total is not repeated and the flag is not restated.
///
/// Verified against a capture: 1011 + 23x1020 + 256 = 24,727, the declared
/// total, and the reassembled text's `avatar_md5` matches an MD5 taken over the
/// bytes it decodes to.
pub fn chunk_slice(kind: Chunk, plain: &[u8]) -> Option<(&[u8], Option<u32>)> {
    let header = if kind == Chunk::First { 13 } else { 4 };
    if plain.len() < header {
        return None;
    }
    let read =
        |at: usize| u32::from_be_bytes([plain[at], plain[at + 1], plain[at + 2], plain[at + 3]]);
    let (this, total) = match kind {
        // `this` is the second field, not the first: the first is the transfer's
        // total. Reading it as the slice length is the mistake that produces a
        // 24,727-byte read out of a 1024-byte frame.
        Chunk::First => (read(4) as usize, Some(read(0))),
        _ => (read(0) as usize, None),
    };
    // Blowfish pads to eight bytes, so the frame is normally longer than the
    // slice it declares. Shorter means the frame is truncated or misread.
    let end = header.checked_add(this)?;
    if end > plain.len() {
        return None;
    }
    Some((&plain[header..end], total))
}

/// Field naming the command.
pub const MSG: &str = "msg";
/// Field a client matches a reply to its request by.
pub const RQID: &str = "rqid";
/// Field naming which service the command is addressed to.
pub const SVRTYPE: &str = "svrtype";
/// Field every reply carries.
pub const RESULT: &str = "result";

/// The flag byte in the inner body header.
///
/// It selects how the payload is stored: zero for stored, one for deflate. That
/// is established for the 2021 generation, which compresses its larger bodies
/// (see [`pes_proto::kv2021`]), and the byte is in the same place in both eras
/// because the inner header is shared.
///
/// This era never deflates - the payload is the ASCII key-value text - so the
/// only correct value here is zero, and the real client agrees: the captured
/// frame in `corpus/pes2013/` sends zero, as does a retail PES 2013 on the wire.
///
/// It was one, described as "what it means is not established", and a retail
/// client showed what that costs. A reply announcing deflate over text that is
/// not deflated is discarded before it is parsed, so the client sat on
/// "Establishing communications" holding an open socket and waiting for an
/// answer it had already thrown away. Nothing logged anything: to this server
/// the reply was sent, and to the client it never arrived.
pub const INNER_FLAG: u8 = 0;

/// A reply's outcome.
///
/// The client compares `result` against string literals, so these are names and
/// not numbers. `NOERR` is success; the reverse engineering counted 116 named
/// failures following `ERR_<AREA>_<REASON>` or `ERR_<REASON>`.
///
/// Only the ones this crate can actually produce are listed. Adding a variant
/// means having a reason to send it, because a code the client does not expect
/// on a given command is no better than a wrong one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultCode {
    /// Success.
    NoErr,
    /// The request was refused. The most general failure the client knows.
    Refused,
    /// The server does not implement this command.
    ///
    /// **Chosen from the published list, not observed.** No capture shows a
    /// server answering an unimplemented command, because no server ever
    /// answered this client at all. `ERR_REFUSED` is the most general failure in
    /// the list and the one least likely to send a client down a path meant for
    /// a specific failure, which is why the seam sends it.
    Unimplemented,
    /// `CMD_CHECK_CHEAT`'s own mismatch refusal. Named as one of that
    /// command's own refusals in `corpus/pes2013/reference/command-errors.txt`
    /// (`ERR_DATABASE`, `ERR_PARAMCHECK_FAILED`), so this is a code the
    /// client already has a path for on this exact command rather than a
    /// general one repurposed. See `crate::cheat`.
    ParamCheckFailed,
}

impl ResultCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            ResultCode::NoErr => "NOERR",
            ResultCode::Refused => "ERR_REFUSED",
            // Deliberately the same string. Two names for one code because the
            // two mean different things to us and the same thing to the client,
            // and collapsing them here would lose the distinction in our logs.
            ResultCode::Unimplemented => "ERR_REFUSED",
            ResultCode::ParamCheckFailed => "ERR_PARAMCHECK_FAILED",
        }
    }

    pub fn is_ok(self) -> bool {
        matches!(self, ResultCode::NoErr)
    }
}

/// Build a reply carrying the conventions a client needs to accept one.
///
/// Echoes `rqid` and `msg` from the request, because a client matches on the
/// first and dispatches on the second. A reply that omits either is one the
/// client cannot place, whatever else it contains.
pub fn reply_to(request: &KvMessage, result: ResultCode) -> KvMessage {
    let mut out = KvMessage::new();
    if let Some(rqid) = request.num(RQID) {
        out.set_num(RQID, rqid);
    }
    if let Some(msg) = request.command() {
        out.set_text(MSG, msg);
    }
    out.set_text(RESULT, result.as_str());
    out
}

/// Why a frame body could not be read.
///
/// Kept as three cases rather than one because they mean different things to an
/// operator. The outer frame has already passed its MD5 by the time this runs,
/// so **the sender is holding the right obfuscation key**: whatever failed here
/// failed inside a frame that is genuinely ours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BodyError {
    /// Blowfish refused it, which for ECB means it was not block-aligned.
    NotBlockAligned(usize),
    /// It decrypted, and the inner header did not read.
    ///
    /// The interesting one. A frame that passes the outer MD5 and fails here is
    /// a client, or a test harness, that has the framing right and the inner
    /// layout wrong.
    BadInnerHeader(String),
}

impl std::fmt::Display for BodyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BodyError::NotBlockAligned(n) => {
                write!(
                    f,
                    "body of {n} bytes is not a multiple of the 8-byte block size"
                )
            }
            BodyError::BadInnerHeader(e) => write!(f, "inner header: {e}"),
        }
    }
}

/// How one title writes the payload inside a frame body.
///
/// The generation kept its command vocabulary and changed its serialization, so
/// this is the whole of the difference between PES 2013 and PES 2021 above the
/// frame. Deriving it from the title rather than configuring it is deliberate: a
/// client will not agree to a different answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyFormat {
    /// An ASCII `key=value` payload, naming its command in `msg`.
    Text,
    /// A MessagePack map, naming its command in `msgid`.
    MessagePack,
    /// A JSON object behind the same inner header, naming its command in
    /// `msgid`. PES 2014's gate (READ, and the first request of a retail client
    /// decoded: deflated JSON).
    Json,
}

impl BodyFormat {
    pub fn of(title: Title) -> Self {
        match title {
            // One generation, one body format. PES 2017 and PES 2021 differ
            // in their HTTP replies and not on this connection.
            Title::Pes2021 | Title::Pes2020 | Title::Pes2017 | Title::Pes2018 | Title::Pes2019 => {
                BodyFormat::MessagePack
            }
            Title::Pes2014 => BodyFormat::Json,
            // OBSERVED: a retail PES 2015 and PES 2016 send PES 2014's frame
            // with a MessagePack body (`docs/pes2015-2016-bringup.md`).
            Title::Pes2015 | Title::Pes2016 => BodyFormat::MessagePack,
            _ => BodyFormat::Text,
        }
    }

    /// The field this format names its command in.
    pub fn command_key(self) -> &'static str {
        match self {
            BodyFormat::Text => MSG,
            BodyFormat::MessagePack | BodyFormat::Json => MSGID,
        }
    }
}

/// What the 2021 generation calls the field [`MSG`] holds elsewhere.
pub const MSGID: &str = "msgid";

/// Copy a message with one key renamed, leaving every value untouched.
///
/// Used to present both generations to a handler under one name. The
/// alternative is teaching every dispatcher and every test about two spellings
/// of the same field, for a difference that exists only on the wire.
pub(crate) fn rename(message: &KvMessage, from: &str, to: &str) -> KvMessage {
    let mut out = KvMessage::new();
    for (key, value) in message.iter() {
        let key = if key == from { to } else { key };
        match value {
            KvValue::Number(n) => out.set_num(key, *n),
            KvValue::Bool(b) => out.set_bool(key, *b),
            KvValue::Text(t) => out.set_text(key, t),
            KvValue::List(l) => out.set_list(key, l.clone()),
            KvValue::Record(r) => out.set_record(key, r.clone()),
            KvValue::Array(a) => out.set_array(key, a.clone()),
        };
    }
    out
}

/// Copy a message without one of its keys.
pub fn without(message: &KvMessage, key: &str) -> KvMessage {
    let mut out = KvMessage::new();
    for (k, value) in message.iter().filter(|(k, _)| *k != key) {
        match value {
            KvValue::Number(n) => out.set_num(k, *n),
            KvValue::Bool(b) => out.set_bool(k, *b),
            KvValue::Text(t) => out.set_text(k, t),
            KvValue::List(l) => out.set_list(k, l.clone()),
            KvValue::Record(r) => out.set_record(k, r.clone()),
            KvValue::Array(a) => out.set_array(k, a.clone()),
        };
    }
    out
}

/// Decode a frame body written in `format`.
///
/// The command always arrives as [`MSG`], whichever spelling the wire used.
pub fn decode_body_for(
    format: BodyFormat,
    cipher: &LoginCipher,
    body: &[u8],
) -> Result<KvMessage, BodyError> {
    match format {
        BodyFormat::Text => try_decode_body(cipher, body),
        BodyFormat::MessagePack => {
            let mut plain = body.to_vec();
            cipher
                .decrypt(&mut plain)
                .map_err(|_| BodyError::NotBlockAligned(body.len()))?;
            let message =
                kv2021::decode(&plain).map_err(|e| BodyError::BadInnerHeader(e.to_string()))?;
            Ok(rename(&message, MSGID, MSG))
        }
        BodyFormat::Json => {
            let mut plain = body.to_vec();
            cipher
                .decrypt(&mut plain)
                .map_err(|_| BodyError::NotBlockAligned(body.len()))?;
            let message = kv2021::decode_json(&plain)
                .map_err(|e| BodyError::BadInnerHeader(e.to_string()))?;
            Ok(rename(&message, MSGID, MSG))
        }
    }
}

/// Encode a message into a frame body written in `format`.
pub fn encode_body_for(
    format: BodyFormat,
    cipher: &LoginCipher,
    message: &KvMessage,
) -> Option<Vec<u8>> {
    match format {
        BodyFormat::Text => encode_body(cipher, message),
        BodyFormat::MessagePack => {
            let mut body = kv2021::encode_body(&rename(message, MSG, MSGID));
            cipher.encrypt(&mut body).ok()?;
            Some(body)
        }
        BodyFormat::Json => {
            let mut body = kv2021::encode_body_json(&rename(message, MSG, MSGID));
            cipher.encrypt(&mut body).ok()?;
            Some(body)
        }
    }
}

/// Every frame a reply needs, split when it is too long for one.
///
/// Returns the ordinary envelope id and one body for a reply that fits, and the
/// three chunk ids with a body each for one that does not. Callers send them in
/// order on the same connection.
pub fn encode_frames_for(
    format: BodyFormat,
    cipher: &LoginCipher,
    message: &KvMessage,
) -> Vec<(u16, Vec<u8>)> {
    encode_frames_with(format, cipher, message, &mut |_, body| {
        cipher.encrypt(body).is_ok()
    })
}

/// [`encode_frames_for`] with the encryption of each split frame supplied by the
/// caller, which is told the frame's position in the reply. A single-frame
/// reply is encrypted with `cipher` directly.
pub fn encode_frames_with(
    format: BodyFormat,
    cipher: &LoginCipher,
    message: &KvMessage,
    encrypt_frame: &mut dyn FnMut(usize, &mut Vec<u8>) -> bool,
) -> Vec<(u16, Vec<u8>)> {
    let chunks = match format {
        BodyFormat::Text => chunk_payload(&message.to_payload(), 0),
        // The MessagePack body's own inner header names the stored length, the
        // inflated length and the flag; split the stored bytes the way the
        // client splits its own. A single frame past 1024 bytes of body is
        // dropped by the client with nothing logged: a 1,317-byte
        // `CMD_GET_MYCLUB_MAIN_SQUAD` reply never reached the command's decoder
        // (traced, 2026-10-04) and the client timed out (`C_WNJJ_0002`).
        BodyFormat::MessagePack | BodyFormat::Json => {
            let renamed = rename(message, MSG, MSGID);
            let body = if format == BodyFormat::Json {
                kv2021::encode_body_json(&renamed)
            } else {
                kv2021::encode_body(&renamed)
            };
            let read = |at: usize| {
                u32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]])
            };
            let stored = read(0) as usize;
            chunk_bytes(&body[9..9 + stored], read(4), body[8])
        }
    };
    if let Some(chunks) = chunks {
        return chunks
            .into_iter()
            .enumerate()
            .filter_map(|(at, (id, mut body))| encrypt_frame(at, &mut body).then_some((id, body)))
            .collect();
    }
    encode_body_for(format, cipher, message)
        .map(|body| vec![(ENVELOPE_ID, body)])
        .unwrap_or_default()
}

/// Decrypt a frame body without reading an inner header.
///
/// For a split message, where the header differs per chunk and the payload is
/// only a slice of the message rather than the whole of it. See [`Chunk`].
pub fn decrypt_body(cipher: &LoginCipher, body: &[u8]) -> Result<Vec<u8>, BodyError> {
    let mut plain = body.to_vec();
    cipher
        .decrypt(&mut plain)
        .map_err(|_| BodyError::NotBlockAligned(body.len()))?;
    Ok(plain)
}

/// Decode a frame body into the message inside it.
///
/// Three layers: Blowfish-ECB under the key that ships in the client, then the
/// inner header, then the key-value payload.
pub fn decode_body(cipher: &LoginCipher, body: &[u8]) -> Option<KvMessage> {
    try_decode_body(cipher, body).ok()
}

/// [`decode_body`], keeping the reason it failed.
///
/// The reason matters. An inner body that will not parse inside a frame whose
/// MD5 validated is not noise on the port: it is a sender with the right key and
/// the wrong layout, and that is worth an operator's attention rather than
/// silence. Silence is the one failure this protocol family cannot diagnose, and
/// the first thing it cost was half an hour of this project's own time chasing a
/// probe that declared its payload length one byte too long.
pub fn try_decode_body(cipher: &LoginCipher, body: &[u8]) -> Result<KvMessage, BodyError> {
    let mut plain = body.to_vec();
    cipher
        .decrypt(&mut plain)
        .map_err(|_| BodyError::NotBlockAligned(body.len()))?;
    let (payload, _flag) =
        KvMessage::unwrap_body(&plain).map_err(|e| BodyError::BadInnerHeader(e.to_string()))?;
    Ok(KvMessage::parse_payload(payload))
}

/// Encode a message into a frame body.
pub fn encode_body(cipher: &LoginCipher, message: &KvMessage) -> Option<Vec<u8>> {
    let mut body = message.to_inner_body(INNER_FLAG);
    cipher.encrypt(&mut body).ok()?;
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> KvMessage {
        KvMessage::parse_payload(
            r#"rqid=7,timeout=20,svrtype="GATE",lang="EN",msg="CMD_GET_SVRLIST""#,
        )
    }

    #[test]
    fn a_reply_carries_what_a_client_matches_and_dispatches_on() {
        let reply = reply_to(&request(), ResultCode::NoErr);
        assert_eq!(reply.num(RQID), Some(7), "matched by the client");
        assert_eq!(reply.command(), Some("CMD_GET_SVRLIST"), "dispatched on");
        assert_eq!(reply.text(RESULT), Some("NOERR"));
    }

    #[test]
    fn a_request_with_no_rqid_produces_a_reply_with_none() {
        // Rather than inventing one. A client that did not send an id is not
        // waiting on one, and a fabricated id could match a request it did send.
        let mut r = KvMessage::new();
        r.set_text(MSG, "CMD_GET_SVRTIME");
        let reply = reply_to(&r, ResultCode::NoErr);
        assert_eq!(reply.num(RQID), None);
        assert_eq!(reply.command(), Some("CMD_GET_SVRTIME"));
    }

    #[test]
    fn success_and_failure_are_the_strings_the_client_compares_against() {
        assert_eq!(ResultCode::NoErr.as_str(), "NOERR");
        assert!(ResultCode::NoErr.is_ok());
        assert!(ResultCode::Refused.as_str().starts_with("ERR_"));
        assert!(!ResultCode::Refused.is_ok());
    }

    /// A guard, not a restatement of the constant. The client reads this byte
    /// before it reads anything else, and a one here tells it to inflate text
    /// that was never deflated. It discards the reply and waits, which looks
    /// from both ends like the reply was never sent.
    #[test]
    fn a_reply_announces_its_payload_as_stored_rather_than_deflated() {
        let cipher = LoginCipher::pes2013().expect("key");
        let mut plain = encode_body(&cipher, &request()).expect("encodes");
        cipher.decrypt(&mut plain).expect("block aligned");
        assert_eq!(
            plain[8], 0,
            "the payload is ASCII text, stored, not deflated"
        );
    }

    #[test]
    fn a_body_round_trips_through_all_three_layers() {
        let cipher = LoginCipher::pes2013().expect("key");
        let body = encode_body(&cipher, &request()).expect("encodes");
        let back = decode_body(&cipher, &body).expect("decodes");
        assert_eq!(back.command(), Some("CMD_GET_SVRLIST"));
        assert_eq!(back.num(RQID), Some(7));
        assert_eq!(back.text("svrtype"), Some("GATE"));
    }

    /// The two failures are told apart, because they mean different things.
    #[test]
    fn a_body_that_will_not_read_says_why() {
        let cipher = LoginCipher::pes2013().expect("key");
        assert_eq!(
            try_decode_body(&cipher, &[1, 2, 3]),
            Err(BodyError::NotBlockAligned(3)),
        );
        // Block-aligned noise decrypts and then fails the inner header, which is
        // the case a real misframed client hits.
        assert!(matches!(
            try_decode_body(&cipher, &[0xab; 32]),
            Err(BodyError::BadInnerHeader(_)),
        ));
    }

    /// The exact mistake that cost this project time: a sender declaring its
    /// payload one byte longer than it is. Padding hides it unless the body
    /// lands exactly on a block boundary, and then it fails.
    #[test]
    fn a_payload_length_one_too_long_is_reported_rather_than_swallowed() {
        let cipher = LoginCipher::pes2013().expect("key");
        // 47 bytes of payload, so the inner body is exactly 56 with no padding.
        let payload = r#"msg="CMD_SET_LANGUAGE",rqid=4,svrtype="ACCOUNT""#;
        assert_eq!(payload.len(), 47);
        let mut inner = KvMessage::wrap(payload, INNER_FLAG);
        assert_eq!(inner.len(), 56, "no padding, which is what exposes the bug");
        // Overstate the length by one, in both copies, as a wrong encoder would.
        inner[..4].copy_from_slice(&48u32.to_be_bytes());
        inner[4..8].copy_from_slice(&48u32.to_be_bytes());
        cipher.encrypt(&mut inner).unwrap();

        match try_decode_body(&cipher, &inner) {
            Err(BodyError::BadInnerHeader(e)) => {
                assert!(
                    e.contains("48"),
                    "the reason names the declared length: {e}"
                );
            }
            other => panic!("expected a named failure, got {other:?}"),
        }
    }

    #[test]
    fn a_body_that_is_not_ours_decodes_to_nothing_rather_than_panicking() {
        let cipher = LoginCipher::pes2013().expect("key");
        // Not a multiple of the block size, so the cipher refuses it outright.
        assert!(decode_body(&cipher, &[1, 2, 3]).is_none());
        // Block-aligned but random, so it decrypts to noise the inner header
        // cannot be read from.
        assert!(decode_body(&cipher, &[0xab; 32]).is_none());
    }
}
