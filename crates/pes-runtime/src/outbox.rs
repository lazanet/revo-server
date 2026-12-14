//! Per-connection write buffer.
//!
//! Handlers never write to a socket. They append here, and the runtime flushes every
//! dirty outbox once per event-loop turn with a single `write`. That is the write
//! coalescing the Raspberry Pi target depends on: a room join emits a start marker,
//! one record per occupant and an end marker, and those must leave as one syscall and
//! ideally one TCP segment rather than twenty-odd.
//!
//! See `docs/architecture-review.md` section 4.

use pes_proto::{Framing, SharedBody};

/// Default cap on buffered outbound bytes.
///
/// Overflow means a peer is not reading, whether stalled or hostile. With thousands
/// of sockets an unbounded buffer is the one failure that takes the process down, so
/// the connection is dropped instead.
pub const DEFAULT_CAPACITY: usize = 64 * 1024;

/// The most capacity an emptied outbox keeps (CHOSEN): enough for the usual
/// small reply, far below a lobby-sized push.
const RETAINED_CAPACITY: usize = 4 * 1024;

#[derive(Debug)]
pub struct Outbox {
    buf: Vec<u8>,
    /// Per-connection packet counter. Starts at 1, matching the recorded session.
    count: u32,
    capacity: usize,
    overflowed: bool,
}

impl Default for Outbox {
    fn default() -> Self {
        Self::with_capacity(DEFAULT_CAPACITY)
    }
}

impl Outbox {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            buf: Vec::new(),
            count: 1,
            capacity,
            overflowed: false,
        }
    }

    /// Bytes waiting to be written.
    pub fn pending(&self) -> usize {
        self.buf.len()
    }

    pub fn is_dirty(&self) -> bool {
        !self.buf.is_empty()
    }

    /// The cap this outbox was built with.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Whether this connection exceeded its buffer and must be dropped.
    pub fn overflowed(&self) -> bool {
        self.overflowed
    }

    /// The counter the next packet will carry.
    pub fn next_count(&self) -> u32 {
        self.count
    }

    /// Append one packet.
    ///
    /// Silently drops once overflowed: the connection is already condemned, and
    /// continuing to buffer for it would defeat the cap.
    pub fn push(&mut self, framing: &Framing, id: u16, body: &[u8]) {
        if self.overflowed {
            return;
        }
        if self.buf.len() + framing.prefix_len() + body.len() > self.capacity {
            self.overflowed = true;
            self.buf.clear();
            return;
        }
        tracing::trace!(
            target: "pes_wire",
            id = %format_args!("{id:#06x}"),
            len = body.len(),
            head = %hex_head(body),
            "out"
        );
        pes_proto::encode_into_with(&mut self.buf, framing, id, self.count, body);
        self.count = self.count.wrapping_add(1);
    }

    /// Append one packet from a body already obfuscated for sharing.
    ///
    /// This is the broadcast path. The body is shared across every recipient; only
    /// the header and digest are recomputed here, because the counter differs per
    /// connection and is an input to the digest.
    pub fn push_shared(&mut self, framing: &Framing, id: u16, body: &SharedBody) {
        if self.overflowed {
            return;
        }
        if self.buf.len() + framing.prefix_len() + body.len() > self.capacity {
            self.overflowed = true;
            self.buf.clear();
            return;
        }
        tracing::trace!(target: "pes_wire", id = %format_args!("{id:#06x}"), len = body.len(), "out shared");
        body.encode_into_with(&mut self.buf, framing, id, self.count);
        self.count = self.count.wrapping_add(1);
    }

    /// The bytes to write, or `None` if there is nothing pending.
    pub fn ready(&self) -> Option<&[u8]> {
        (!self.buf.is_empty()).then_some(&self.buf[..])
    }

    /// Move the pending bytes out, leaving the outbox empty and holding no
    /// allocation.
    ///
    /// The runtime hands these straight to the connection's writer, so the bytes
    /// are not copied and the outbox does not keep the capacity of its largest
    /// burst. A lobby push is as large as the lobby, and a retained buffer of
    /// that size on every connection is memory that grows with the square of
    /// the lobby (OBSERVED, `docs/load-testing.md`).
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.buf)
    }

    /// Discard `n` written bytes.
    ///
    /// Takes a count rather than clearing outright because a socket may accept only
    /// part of the buffer, and dropping the remainder would corrupt the stream.
    pub fn consume(&mut self, n: usize) {
        if n >= self.buf.len() {
            self.buf.clear();
            // A burst's capacity is not kept: see `take`.
            if self.buf.capacity() > RETAINED_CAPACITY {
                self.buf = Vec::new();
            }
        } else {
            self.buf.drain(..n);
        }
    }
}

/// The first bytes of a body in hex, for the `pes_wire` trace: enough to read
/// a status word or a request's leading fields without logging whole records.
/// `PES_WIRE_HEAD` sets how many (96 by default), for reading a new title's
/// requests whole.
pub(crate) fn hex_head(body: &[u8]) -> String {
    static SHOWN: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let shown = *SHOWN.get_or_init(|| {
        std::env::var("PES_WIRE_HEAD")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(96)
    });
    let mut out: String = body
        .iter()
        .take(shown)
        .map(|b| format!("{b:02x}"))
        .collect();
    if body.len() > shown {
        out.push_str("..");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_proto::{Decoder, DEFAULT_MAX_BODY};

    fn decode_all(bytes: &[u8]) -> Vec<(u16, u32, Vec<u8>)> {
        let mut d = Decoder::new(DEFAULT_MAX_BODY);
        d.feed(bytes);
        let mut out = Vec::new();
        while let Some(p) = d.next_packet().expect("valid stream") {
            out.push((p.id, p.count, p.body));
        }
        out
    }

    #[test]
    fn appends_coalesce_into_one_buffer() {
        let f = Framing::PES6;
        let mut o = Outbox::default();
        o.push(&f, 0x4346, &[]);
        o.push(&f, 0x4347, &[1, 2, 3]);
        o.push(&f, 0x4348, &[]);

        let packets = decode_all(o.ready().expect("dirty"));
        assert_eq!(packets.len(), 3);
        assert_eq!(packets[0].0, 0x4346);
        assert_eq!(packets[1].2, vec![1, 2, 3]);
        assert_eq!(packets[2].0, 0x4348);
    }

    #[test]
    fn counter_starts_at_one_and_increments() {
        let f = Framing::PES6;
        let mut o = Outbox::default();
        for _ in 0..4 {
            o.push(&f, 0x4b00, &[]);
        }
        let counts: Vec<u32> = decode_all(o.ready().unwrap())
            .into_iter()
            .map(|p| p.1)
            .collect();
        assert_eq!(counts, vec![1, 2, 3, 4]);
    }

    #[test]
    fn overflow_condemns_the_connection_and_frees_the_buffer() {
        let f = Framing::PES6;
        let mut o = Outbox::with_capacity(256);
        o.push(&f, 1, &[0u8; 100]);
        assert!(!o.overflowed());

        o.push(&f, 2, &[0u8; 1000]);
        assert!(
            o.overflowed(),
            "oversized append should condemn the connection"
        );
        assert_eq!(o.pending(), 0, "a condemned outbox should not hold bytes");

        // Further appends are dropped rather than accumulating.
        o.push(&f, 3, &[0u8; 10]);
        assert_eq!(o.pending(), 0);
    }

    #[test]
    fn partial_writes_keep_the_remainder() {
        let f = Framing::PES6;
        let mut o = Outbox::default();
        o.push(&f, 0x4347, &[7u8; 40]);
        let total = o.pending();

        o.consume(10);
        assert_eq!(o.pending(), total - 10);
        o.consume(o.pending());
        assert!(!o.is_dirty());
    }

    #[test]
    fn consuming_more_than_pending_is_safe() {
        let mut o = Outbox::default();
        o.push(&Framing::PES6, 1, &[0u8; 8]);
        o.consume(usize::MAX);
        assert!(!o.is_dirty());
    }

    #[test]
    fn shared_body_produces_the_same_bytes_as_a_direct_push() {
        // The broadcast optimization must be invisible on the wire. If these ever
        // diverge, some recipients get different bytes from others.
        let f = Framing::PES6;
        let body = vec![0xABu8; 43];

        let mut direct = Outbox::default();
        direct.push(&f, 0x4347, &body);

        let shared = SharedBody::with_key(body, f.key);
        let mut via_shared = Outbox::default();
        via_shared.push_shared(&f, 0x4347, &shared);

        assert_eq!(direct.ready(), via_shared.ready());
    }

    #[test]
    fn a_large_burst_leaves_no_capacity_behind() {
        let big = vec![7u8; 40 * 1024];

        let mut taken = Outbox::default();
        taken.push(&Framing::PES6, 1, &big);
        let expected = taken.ready().unwrap().to_vec();
        let bytes = taken.take();
        assert_eq!(bytes, expected);
        assert!(!taken.is_dirty());
        assert_eq!(taken.buf.capacity(), 0);

        let mut consumed = Outbox::default();
        consumed.push(&Framing::PES6, 1, &big);
        consumed.consume(usize::MAX);
        assert!(consumed.buf.capacity() <= RETAINED_CAPACITY);

        // The counter carries on across a take.
        taken.push(&Framing::PES6, 1, &[0u8; 8]);
        assert!(taken.is_dirty());
        assert_eq!(taken.next_count(), 3);
    }
}
