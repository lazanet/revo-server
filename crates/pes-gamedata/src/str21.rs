//! The Fox Engine string table PES 2021 ships as `<lang>/string/all.str`,
//! inside the ESYS wrapper. A port of pes-editing-studio's `str21.js`, whose
//! notes it shares: READ from a real PES 2021 `all.str` and checked there by
//! rebuilding every block byte for byte.
//!
//! ```text
//! +0x00  u32  block count
//! +0x04  u32  offset of the block table (always 8)
//! +0x08       per block, 12 bytes: u32 block offset, u32 block size,
//!             u32 name offset (into the name pool)
//! then        the name pool, NUL-terminated block names (`TermpesC`, ...)
//! then        the blocks, each 16-byte aligned
//!
//! A block:
//! +0x00  u32  record count
//! +0x04  u32  a second count, not understood, carried through
//! +0x08       per record, 12 bytes: u32 id, u16 byte length with the NUL,
//!             u16 character length, u32 string offset from the block start
//! then        the strings, NUL-terminated UTF-8, in record order
//! ```
//!
//! A string is addressed by its block's name and its id within the block.

const HEADER: usize = 8;
const ROW: usize = 12;
const REC: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub name: String,
    pub unknown: u32,
    pub entries: Vec<(u32, String)>,
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|s| u32::from_le_bytes(s.try_into().expect("four")))
        .ok_or_else(|| "string table is truncated".to_string())
}

pub fn parse(payload: &[u8]) -> Result<Vec<Block>, String> {
    let n = u32_at(payload, 0)? as usize;
    if u32_at(payload, 4)? != 8 || n == 0 || HEADER + n * ROW > payload.len() {
        return Err("not a Fox Engine string table".into());
    }
    let mut blocks = Vec::with_capacity(n);
    for b in 0..n {
        let row = HEADER + b * ROW;
        let off = u32_at(payload, row)? as usize;
        let name_off = u32_at(payload, row + 8)? as usize;
        let rest = payload.get(name_off..).ok_or("block name past the end")?;
        let end = rest
            .iter()
            .position(|c| *c == 0)
            .ok_or("unterminated block name")?;
        let name = String::from_utf8_lossy(&rest[..end]).into_owned();
        let count = u32_at(payload, off)? as usize;
        let unknown = u32_at(payload, off + 4)?;
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let r = off + 8 + i * REC;
            let id = u32_at(payload, r)?;
            let bytes = payload
                .get(r + 4..r + 6)
                .map(|s| u16::from_le_bytes([s[0], s[1]]) as usize)
                .ok_or("record is truncated")?;
            let at = off + u32_at(payload, r + 8)? as usize;
            let text = payload
                .get(at..at + bytes.saturating_sub(1))
                .ok_or("string past the end")?;
            entries.push((id, String::from_utf8_lossy(text).into_owned()));
        }
        blocks.push(Block {
            name,
            unknown,
            entries,
        });
    }
    Ok(blocks)
}

pub fn build(blocks: &[Block]) -> Vec<u8> {
    let n = blocks.len();
    let mut names = Vec::new();
    let mut name_offsets = Vec::with_capacity(n);
    for b in blocks {
        name_offsets.push(HEADER + n * ROW + names.len());
        names.extend_from_slice(b.name.as_bytes());
        names.push(0);
    }
    let bodies: Vec<Vec<u8>> = blocks
        .iter()
        .map(|b| {
            let strings_at = 8 + b.entries.len() * REC;
            let mut out = vec![0u8; strings_at];
            out[0..4].copy_from_slice(&(b.entries.len() as u32).to_le_bytes());
            out[4..8].copy_from_slice(&b.unknown.to_le_bytes());
            for (i, (id, text)) in b.entries.iter().enumerate() {
                let r = 8 + i * REC;
                let so = out.len();
                out[r..r + 4].copy_from_slice(&id.to_le_bytes());
                out[r + 4..r + 6].copy_from_slice(&((text.len() + 1) as u16).to_le_bytes());
                out[r + 6..r + 8].copy_from_slice(&(text.chars().count() as u16).to_le_bytes());
                out[r + 8..r + 12].copy_from_slice(&(so as u32).to_le_bytes());
                out.extend_from_slice(text.as_bytes());
                out.push(0);
            }
            out
        })
        .collect();
    let mut pos = (HEADER + n * ROW + names.len() + 15) & !15;
    let offsets: Vec<usize> = bodies
        .iter()
        .map(|body| {
            let o = pos;
            pos = (pos + body.len() + 15) & !15;
            o
        })
        .collect();
    let mut out = vec![0u8; pos];
    out[0..4].copy_from_slice(&(n as u32).to_le_bytes());
    out[4..8].copy_from_slice(&8u32.to_le_bytes());
    for (b, body) in bodies.iter().enumerate() {
        let row = HEADER + b * ROW;
        out[row..row + 4].copy_from_slice(&(offsets[b] as u32).to_le_bytes());
        out[row + 4..row + 8].copy_from_slice(&(body.len() as u32).to_le_bytes());
        out[row + 8..row + 12].copy_from_slice(&(name_offsets[b] as u32).to_le_bytes());
        out[offsets[b]..offsets[b] + body.len()].copy_from_slice(body);
    }
    let names_at = HEADER + n * ROW;
    out[names_at..names_at + names.len()].copy_from_slice(&names);
    out
}

/// Set the text of `block#id`. False when the table has no such string.
pub fn set(blocks: &mut [Block], block: &str, id: u32, text: &str) -> bool {
    for b in blocks.iter_mut().filter(|b| b.name == block) {
        if let Some(e) = b.entries.iter_mut().find(|e| e.0 == id) {
            e.1 = text.to_string();
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Block> {
        vec![
            Block {
                name: "All1C".into(),
                unknown: 3,
                entries: vec![(2, "COM".into()), (3, "Ünïcode".into())],
            },
            Block {
                name: "TermpesC".into(),
                unknown: 0,
                entries: vec![(309, "Audio Controls".into())],
            },
        ]
    }

    #[test]
    fn a_built_table_parses_back_and_rebuilds_byte_for_byte() {
        let bytes = build(&sample());
        let parsed = parse(&bytes).unwrap();
        assert_eq!(parsed, sample());
        assert_eq!(build(&parsed), bytes);
    }

    #[test]
    fn set_changes_one_string_by_block_and_id() {
        let mut t = sample();
        assert!(set(&mut t, "TermpesC", 309, "eFootball"));
        assert!(!set(&mut t, "TermpesC", 310, "x"));
        let back = parse(&build(&t)).unwrap();
        assert_eq!(back[1].entries[0].1, "eFootball");
        assert_eq!(back[0], sample()[0]);
    }
}
