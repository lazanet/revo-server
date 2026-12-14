//! Scratch buffer for rendered packets.
//!
//! A title profile renders one domain message into zero or more packets. Doing that
//! with a `Vec<Vec<u8>>` would allocate per packet on every message, which is the
//! kind of steady-state allocation the design is trying to avoid.
//!
//! Instead all bodies are appended to one buffer and sliced by end offset. After
//! warm-up the whole thing is allocation-free, and the caller reuses one instance.

/// Packets produced for a single message.
#[derive(Debug, Default)]
pub struct PacketBuf {
    ids: Vec<u16>,
    bodies: Vec<u8>,
    /// End offset of each body within `bodies`.
    ends: Vec<usize>,
}

impl PacketBuf {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drop all packets, keeping the allocated capacity.
    pub fn clear(&mut self) {
        self.ids.clear();
        self.bodies.clear();
        self.ends.clear();
    }

    pub fn push(&mut self, id: u16, body: &[u8]) {
        self.ids.push(id);
        self.bodies.extend_from_slice(body);
        self.ends.push(self.bodies.len());
    }

    /// Append a packet whose body is written directly into the buffer.
    ///
    /// Avoids staging the body elsewhere first, which matters for the larger list
    /// packets where the intermediate copy would be the dominant cost.
    pub fn push_with(&mut self, id: u16, write: impl FnOnce(&mut Vec<u8>)) {
        self.ids.push(id);
        write(&mut self.bodies);
        self.ends.push(self.bodies.len());
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn get(&self, i: usize) -> Option<(u16, &[u8])> {
        let id = *self.ids.get(i)?;
        let end = self.ends[i];
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        Some((id, &self.bodies[start..end]))
    }

    pub fn iter(&self) -> impl Iterator<Item = (u16, &[u8])> + '_ {
        (0..self.len()).map(move |i| self.get(i).expect("index is in range"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slices_bodies_by_offset() {
        let mut b = PacketBuf::new();
        b.push(0x4346, &[]);
        b.push(0x4347, &[1, 2, 3]);
        b.push(0x4347, &[4, 5]);
        b.push(0x4348, &[]);

        let got: Vec<_> = b.iter().map(|(id, body)| (id, body.to_vec())).collect();
        assert_eq!(
            got,
            vec![
                (0x4346, vec![]),
                (0x4347, vec![1, 2, 3]),
                (0x4347, vec![4, 5]),
                (0x4348, vec![]),
            ]
        );
    }

    #[test]
    fn clear_keeps_capacity() {
        let mut b = PacketBuf::new();
        b.push(1, &[0u8; 512]);
        let cap = b.bodies.capacity();
        b.clear();
        assert!(b.is_empty());
        assert_eq!(
            b.bodies.capacity(),
            cap,
            "clear should not release capacity"
        );
    }

    #[test]
    fn push_with_writes_in_place() {
        let mut b = PacketBuf::new();
        b.push_with(0x4300, |out| out.extend_from_slice(&[9, 9, 9]));
        assert_eq!(b.get(0), Some((0x4300, &[9u8, 9, 9][..])));
    }
}
