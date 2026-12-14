//! Repacking a CRI CPK archive with some entries replaced.
//!
//! A port of pes-editing-studio's `cpk.js` `writeContainer`, which is checked
//! there by repacking real archives byte for byte. The layout rules are its
//! own:
//!
//! - Entries keep the archive's physical order, which is not always the order
//!   of the table of contents (READ there: `dt00_x64.cpk`'s rows are not sorted
//!   by offset).
//! - Each entry's block is its data rounded up to the header's `Align`, except
//!   the physically last, which ends the content exactly.
//! - An unchanged entry is copied through with its own trailing padding. A
//!   replaced one is written stored, with zero padding.
//! - A table of contents that sits after the content (FL27's packs) moves with
//!   everything behind it to the first aligned offset after the new content,
//!   and the header's `TocOffset` and `EtocOffset` move with it.
//! - The header's `ContentSize`, `EnabledPackedSize` and `EnabledDataSize` are
//!   rewritten from the new sizes, by the same expressions.
//!
//! Only numeric cells are written, in place: no table changes its length,
//! schema or string pool.

use crate::cpk::unmask;

const SECTION_HEADER: usize = 16;

/// Repack `bytes`, replacing each named entry's stored bytes. A name the
/// archive does not have is an error, so a typo cannot pass as a repack.
pub fn repack(bytes: &[u8], replacements: &[(&str, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let header = Section::at(bytes, 0, b"CPK ")?;
    let content_offset = header.number(0, "ContentOffset")? as usize;
    let toc_offset = header.number(0, "TocOffset")? as usize;
    let align = header.number(0, "Align").unwrap_or(1).max(1) as usize;
    let etoc_offset = header.number(0, "EtocOffset").unwrap_or(0) as usize;
    let base = toc_offset.min(content_offset);

    let mut toc = Section::at(bytes, toc_offset, b"TOC ")?;
    let mut header = header;

    struct Payload<'a> {
        offset: usize,
        size: usize,
        extract: u64,
        data: &'a [u8],
        replaced: bool,
    }
    let mut wanted: Vec<(&str, &[u8])> = replacements
        .iter()
        .map(|(p, d)| (*p, d.as_slice()))
        .collect();
    let mut payloads = Vec::with_capacity(toc.rows);
    for row in 0..toc.rows {
        let dir = toc.text(row, "DirName").unwrap_or_default();
        let name = toc.text(row, "FileName").unwrap_or_default();
        let path = if dir.is_empty() {
            name
        } else {
            format!("{dir}/{name}")
        };
        let offset = base + toc.number(row, "FileOffset")? as usize;
        let size = toc.number(row, "FileSize")? as usize;
        let extract = toc.number(row, "ExtractSize")?;
        let stored = bytes
            .get(offset..offset + size)
            .ok_or_else(|| format!("{path} lies outside the archive"))?;
        let mut p = Payload {
            offset,
            size,
            extract,
            data: stored,
            replaced: false,
        };
        if let Some(i) = wanted.iter().position(|(w, _)| *w == path) {
            let (_, data) = wanted.swap_remove(i);
            // A replacement equal to what is stored is not a replacement: it
            // keeps the original padding, as `writeContainer` does.
            if data != stored {
                p = Payload {
                    offset,
                    size: data.len(),
                    extract: data.len() as u64,
                    data,
                    replaced: true,
                };
            }
        }
        payloads.push(p);
    }
    if !wanted.is_empty() {
        let names: Vec<&str> = wanted.iter().map(|(p, _)| *p).collect();
        return Err(format!(
            "no entry named {} in this archive",
            names.join(", ")
        ));
    }

    let mut order: Vec<usize> = (0..payloads.len()).collect();
    order.sort_by_key(|&i| payloads[i].offset);

    let mut at = content_offset;
    let (mut sum_file, mut sum_extract) = (0u64, 0u64);
    // (index, new offset, block bytes)
    let mut blocks: Vec<(usize, usize, &[u8])> = Vec::with_capacity(order.len());
    for (k, &i) in order.iter().enumerate() {
        let p = &payloads[i];
        let last = k + 1 == order.len();
        let block_len = if last {
            p.size
        } else {
            align_up(p.size, align)
        };
        toc.set(i, "FileSize", p.size as u64)?;
        toc.set(i, "ExtractSize", p.extract)?;
        toc.set(i, "FileOffset", (at - base) as u64)?;
        let block = if p.replaced {
            p.data
        } else {
            &bytes[p.offset..(p.offset + block_len).min(bytes.len())]
        };
        blocks.push((i, at, block));
        sum_file += p.size as u64;
        sum_extract += p.extract;
        at += block_len;
    }
    let last_end = order
        .last()
        .map(|&i| blocks.iter().find(|b| b.0 == i).map(|b| b.1).unwrap_or(0) + payloads[i].size)
        .unwrap_or(content_offset);

    header.set(
        0,
        "ContentSize",
        align_up(last_end - content_offset, align) as u64,
    )?;
    header.set(0, "EnabledPackedSize", 2 * sum_extract)?;
    header.set(0, "EnabledDataSize", sum_file + sum_extract)?;

    let toc_after_content = toc_offset >= content_offset;
    let mut tail = None;
    if toc_after_content {
        let new_toc = content_offset + align_up(last_end - content_offset, align);
        if new_toc < last_end {
            return Err("the table of contents would overlap the content".into());
        }
        if new_toc != toc_offset {
            header.set(0, "TocOffset", new_toc as u64)?;
            if etoc_offset > 0 {
                header.set(0, "EtocOffset", (etoc_offset + new_toc - toc_offset) as u64)?;
            }
        }
        tail = Some((toc_offset, new_toc));
    }

    let total = match tail {
        Some((from, to)) => to + (bytes.len() - from),
        None => last_end,
    };
    let mut out = vec![0u8; total];
    let prefix = content_offset.min(bytes.len());
    out[..prefix].copy_from_slice(&bytes[..prefix]);
    header.write_into(&mut out, 0);
    for (_, offset, block) in &blocks {
        let n = block.len().min(out.len().saturating_sub(*offset));
        out[*offset..*offset + n].copy_from_slice(&block[..n]);
    }
    match tail {
        Some((from, to)) => {
            out[to..].copy_from_slice(&bytes[from..]);
            toc.write_into(&mut out, to);
        }
        None => toc.write_into(&mut out, toc_offset),
    }
    Ok(out)
}

fn align_up(n: usize, align: usize) -> usize {
    n.div_ceil(align) * align
}

/// One section's @UTF table, unmasked, with every per-row cell's position.
struct Section {
    /// The table bytes, unmasked.
    table: Vec<u8>,
    masked: bool,
    rows: usize,
    /// Per row: (column name, type, position in `table`) for per-row cells.
    cells: Vec<Vec<(String, u8, usize)>>,
    /// Constant cells: (column name, type, position in `table`).
    constants: Vec<(String, u8, usize)>,
    strings_at: usize,
}

impl Section {
    fn at(bytes: &[u8], offset: usize, tag: &[u8; 4]) -> Result<Self, String> {
        if bytes.get(offset..offset + 4) != Some(tag) {
            return Err(format!(
                "no {} section at {offset}",
                String::from_utf8_lossy(tag)
            ));
        }
        let len = u64::from_le_bytes(
            bytes
                .get(offset + 8..offset + 16)
                .ok_or("section header is truncated")?
                .try_into()
                .expect("eight bytes"),
        ) as usize;
        let start = offset + SECTION_HEADER;
        let mut table = bytes
            .get(start..start + len)
            .ok_or("section table does not fit the file")?
            .to_vec();
        let masked = table.get(..4) != Some(b"@UTF");
        if masked {
            unmask(&mut table);
        }
        if table.get(..4) != Some(b"@UTF") {
            return Err("not an @UTF table, masked or otherwise".into());
        }
        let body = 8;
        let be32 = |t: &[u8], at: usize| -> Result<usize, String> {
            t.get(at..at + 4)
                .map(|s| u32::from_be_bytes(s.try_into().expect("four")) as usize)
                .ok_or_else(|| "table is truncated".to_string())
        };
        let be16 = |t: &[u8], at: usize| -> Result<usize, String> {
            t.get(at..at + 2)
                .map(|s| u16::from_be_bytes(s.try_into().expect("two")) as usize)
                .ok_or_else(|| "table is truncated".to_string())
        };
        let rows_off = body + be32(&table, body)?;
        let strings_at = body + be32(&table, body + 4)?;
        let columns = be16(&table, body + 16)?;
        let row_len = be16(&table, body + 18)?;
        let rows = be32(&table, body + 20)?;
        let name_at = |t: &[u8], off: usize| -> Result<String, String> {
            let s = t
                .get(strings_at + off..)
                .ok_or("string offset past the table")?;
            let e = s
                .iter()
                .position(|b| *b == 0)
                .ok_or("unterminated string")?;
            Ok(String::from_utf8_lossy(&s[..e]).into_owned())
        };
        let width = |kind: u8| -> Result<usize, String> {
            Ok(match kind {
                0 | 1 => 1,
                2 | 3 => 2,
                4 | 5 | 8 | 0xA => 4,
                6 | 7 | 9 | 0xB => 8,
                other => return Err(format!("unknown column type {other:#x}")),
            })
        };
        let mut layout = Vec::with_capacity(columns);
        let mut constants = Vec::new();
        let mut at = body + 24;
        for _ in 0..columns {
            let flags = *table.get(at).ok_or("column list is truncated")?;
            let name = name_at(&table, be32(&table, at + 1)?)?;
            at += 5;
            let (storage, kind) = (flags & 0xF0, flags & 0x0F);
            if storage == 0x30 {
                constants.push((name.clone(), kind, at));
                at += width(kind)?;
            }
            layout.push((name, storage, kind));
        }
        let mut cells = Vec::with_capacity(rows);
        for r in 0..rows {
            let mut at = rows_off + r * row_len;
            let mut row = Vec::new();
            for (name, storage, kind) in &layout {
                if *storage == 0x50 {
                    row.push((name.clone(), *kind, at));
                    at += width(*kind)?;
                }
            }
            cells.push(row);
        }
        Ok(Self {
            table,
            masked,
            rows,
            cells,
            constants,
            strings_at,
        })
    }

    fn cell(&self, row: usize, name: &str) -> Option<(u8, usize)> {
        self.cells
            .get(row)?
            .iter()
            .chain(self.constants.iter())
            .find(|(n, _, _)| n == name)
            .map(|(_, k, at)| (*k, *at))
    }

    fn number(&self, row: usize, name: &str) -> Result<u64, String> {
        let (kind, at) = self
            .cell(row, name)
            .ok_or_else(|| format!("no column {name}"))?;
        let t = &self.table;
        Ok(match kind {
            0 | 1 => u64::from(t[at]),
            2 | 3 => u64::from(u16::from_be_bytes([t[at], t[at + 1]])),
            4 | 5 => u64::from(u32::from_be_bytes(t[at..at + 4].try_into().expect("four"))),
            6 | 7 => u64::from_be_bytes(t[at..at + 8].try_into().expect("eight")),
            _ => return Err(format!("column {name} is not an integer")),
        })
    }

    fn text(&self, row: usize, name: &str) -> Option<String> {
        let (kind, at) = self.cell(row, name)?;
        if kind != 0xA {
            return None;
        }
        let off = u32::from_be_bytes(self.table[at..at + 4].try_into().ok()?) as usize;
        let s = self.table.get(self.strings_at + off..)?;
        let e = s.iter().position(|b| *b == 0)?;
        Some(String::from_utf8_lossy(&s[..e]).into_owned())
    }

    /// Write an integer into a per-row cell. A constant column cannot hold a
    /// per-row value, so writing one is an error unless the value is unchanged.
    fn set(&mut self, row: usize, name: &str, value: u64) -> Result<(), String> {
        if self.number(row, name).ok() == Some(value) {
            return Ok(());
        }
        let (kind, at) = self
            .cells
            .get(row)
            .and_then(|r| r.iter().find(|(n, _, _)| n == name))
            .map(|(_, k, at)| (*k, *at))
            .ok_or_else(|| format!("column {name} is not stored per row"))?;
        let t = &mut self.table;
        match kind {
            0 | 1 => {
                t[at] = u8::try_from(value).map_err(|_| format!("{name} = {value} overflows"))?
            }
            2 | 3 => t[at..at + 2].copy_from_slice(
                &u16::try_from(value)
                    .map_err(|_| format!("{name} = {value} overflows"))?
                    .to_be_bytes(),
            ),
            4 | 5 => t[at..at + 4].copy_from_slice(
                &u32::try_from(value)
                    .map_err(|_| format!("{name} = {value} overflows"))?
                    .to_be_bytes(),
            ),
            6 | 7 => t[at..at + 8].copy_from_slice(&value.to_be_bytes()),
            _ => return Err(format!("column {name} is not an integer")),
        }
        Ok(())
    }

    /// Put the table back, masked again if it was, over the section that
    /// starts at `offset` in `out`.
    fn write_into(&self, out: &mut [u8], offset: usize) {
        let mut t = self.table.clone();
        if self.masked {
            unmask(&mut t);
        }
        let start = offset + SECTION_HEADER;
        out[start..start + t.len()].copy_from_slice(&t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpk::{fixture, Cpk};

    fn open(bytes: &[u8]) -> (tempdir::Dir, Cpk) {
        let dir = tempdir::Dir::new();
        let path = dir.0.join("t.cpk");
        std::fs::write(&path, bytes).unwrap();
        let cpk = Cpk::open(&path).unwrap();
        (dir, cpk)
    }

    mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new() -> Self {
                use std::sync::atomic::{AtomicU32, Ordering};
                static N: AtomicU32 = AtomicU32::new(0);
                let p = std::env::temp_dir().join(format!(
                    "cpk-write-{}-{}",
                    std::process::id(),
                    N.fetch_add(1, Ordering::Relaxed)
                ));
                std::fs::create_dir_all(&p).unwrap();
                Self(p)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn an_unchanged_repack_is_byte_exact_both_ways_round() {
        for toc_last in [false, true] {
            let original = fixture::cpk_full(
                &[("a/one.txt", b"first"), ("a/two.txt", b"second!")],
                8,
                toc_last,
            );
            assert_eq!(
                repack(&original, &[]).unwrap(),
                original,
                "toc_last={toc_last}"
            );
            let same = vec![("a/one.txt", b"first".to_vec())];
            assert_eq!(
                repack(&original, &same).unwrap(),
                original,
                "toc_last={toc_last}"
            );
        }
    }

    #[test]
    fn a_replaced_entry_reads_back_and_its_neighbours_survive() {
        for toc_last in [false, true] {
            let original = fixture::cpk_full(
                &[
                    ("a/one.txt", b"first"),
                    ("b/two.txt", b"second!"),
                    ("c/three.bin", b"3"),
                ],
                16,
                toc_last,
            );
            let out = repack(
                &original,
                &[("b/two.txt", b"a much longer second entry".to_vec())],
            )
            .unwrap();
            let (_d, cpk) = open(&out);
            let read = |p: &str| cpk.read(cpk.find(p).unwrap()).unwrap();
            assert_eq!(read("a/one.txt"), b"first");
            assert_eq!(read("b/two.txt"), b"a much longer second entry");
            assert_eq!(read("c/three.bin"), b"3");
        }
    }

    #[test]
    fn an_unknown_entry_is_refused() {
        let original = fixture::cpk_full(&[("a/one.txt", b"first")], 8, false);
        assert!(repack(&original, &[("a/missing.txt", vec![1])]).is_err());
    }
}
