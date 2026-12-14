//! Message boundaries on a stream transport (RFC 5766 section 11.5).
//!
//! A stream carries STUN messages and ChannelData back to back with nothing
//! between them. The first two bits tell them apart: `00` is STUN, whose
//! header length gives its size, and `01` is ChannelData, whose length field
//! gives its payload and which is padded to a multiple of four on a stream.
//! Anything else means the stream has lost its framing and cannot recover.

use crate::stun::HEADER_LEN;

#[derive(Debug, PartialEq, Eq)]
pub struct FramingError;

/// Accumulates what a stream delivers and hands back whole messages.
#[derive(Default)]
pub struct Framer {
    buf: Vec<u8>,
    /// Bytes at the front of `buf` already handed out; dropped on the next
    /// push, so a read carrying many messages moves its tail once and not
    /// once per message.
    start: usize,
}

impl Framer {
    pub fn push(&mut self, data: &[u8]) {
        if self.start > 0 {
            self.buf.drain(..self.start);
            self.start = 0;
        }
        self.buf.extend_from_slice(data);
    }

    /// The next whole message, borrowed from the buffer, `None` until one has
    /// arrived, or an error for a stream that is not TURN. A ChannelData
    /// message comes back without its padding. No copy is made.
    pub fn next_frame_ref(&mut self) -> Result<Option<&[u8]>, FramingError> {
        let rest = &self.buf[self.start..];
        if rest.len() < 4 {
            return Ok(None);
        }
        let len = u16::from_be_bytes([rest[2], rest[3]]) as usize;
        let (frame, consumed) = match rest[0] >> 6 {
            0 => (HEADER_LEN + len, HEADER_LEN + len),
            1 => (4 + len, (4 + len).div_ceil(4) * 4),
            _ => return Err(FramingError),
        };
        if rest.len() < consumed {
            return Ok(None);
        }
        let from = self.start;
        self.start += consumed;
        Ok(Some(&self.buf[from..from + frame]))
    }

    /// As [`next_frame_ref`](Self::next_frame_ref), owned.
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, FramingError> {
        Ok(self.next_frame_ref()?.map(<[u8]>::to_vec))
    }
}

/// Pad a ChannelData message for a stream.
pub fn pad(frame: &mut Vec<u8>) {
    while !frame.len().is_multiple_of(4) {
        frame.push(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stun::{self, Builder, Class, Message};

    fn binding(tid: u8) -> Vec<u8> {
        Builder::new(stun::BINDING, Class::Request, [tid; 12])
            .text(stun::ATTR_USERNAME, "abc")
            .finish()
    }

    #[test]
    fn two_messages_in_one_read_come_out_separately() {
        let mut f = Framer::default();
        let mut both = binding(1);
        both.extend_from_slice(&binding(2));
        f.push(&both);
        assert_eq!(
            Message::parse(&f.next_frame().unwrap().unwrap())
                .unwrap()
                .tid,
            [1; 12]
        );
        assert_eq!(
            Message::parse(&f.next_frame().unwrap().unwrap())
                .unwrap()
                .tid,
            [2; 12]
        );
        assert_eq!(f.next_frame(), Ok(None));
    }

    #[test]
    fn a_message_split_across_reads_waits_for_its_last_byte() {
        let mut f = Framer::default();
        let m = binding(3);
        for chunk in [&m[..2], &m[2..19], &m[19..m.len() - 1]] {
            f.push(chunk);
            assert_eq!(f.next_frame(), Ok(None));
        }
        f.push(&m[m.len() - 1..]);
        assert_eq!(f.next_frame(), Ok(Some(m)));
    }

    #[test]
    fn channel_data_is_read_past_its_padding() {
        let mut f = Framer::default();
        let mut cd = vec![0x40, 0x01, 0x00, 0x05];
        cd.extend_from_slice(b"hello");
        let mut padded = cd.clone();
        pad(&mut padded);
        assert_eq!(padded.len(), 12);
        padded.extend_from_slice(&binding(4));
        // The padding is still in flight: the frame is whole but not yet ended.
        f.push(&padded[..10]);
        assert_eq!(f.next_frame(), Ok(None));
        f.push(&padded[10..]);
        assert_eq!(f.next_frame(), Ok(Some(cd)));
        assert_eq!(
            Message::parse(&f.next_frame().unwrap().unwrap())
                .unwrap()
                .tid,
            [4; 12]
        );
    }

    #[test]
    fn a_stream_that_is_not_turn_is_refused() {
        for first in [0x80, 0xC0] {
            let mut f = Framer::default();
            f.push(&[first, 0, 0, 0]);
            assert_eq!(f.next_frame(), Err(FramingError));
        }
    }
}
