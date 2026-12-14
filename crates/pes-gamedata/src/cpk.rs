//! CRI's CPK archive: the table of contents, and one stored entry at a time.
//!
//! The format, READ from the archives PES 2021 ships (`Data/dt10_x64.cpk`,
//! `download/dt80_*_x64.cpk`) and the same one `tools/cpk-list.py` lists:
//!
//! ```text
//! offset  size  field
//!      0     4  "CPK "
//!      8     8  length of the header table, little-endian
//!   0x10     n  the header table, an @UTF table (masked in every PES 2021 pack)
//! ```
//!
//! The header table's `TocOffset` points at a `"TOC "` chunk with the same
//! sixteen-byte preamble, whose table lists one row per file: `DirName`,
//! `FileName`, `FileOffset`, `FileSize`, `ExtractSize`. `FileOffset` counts
//! from whichever of `TocOffset` and `ContentOffset` comes first in the file
//! (READ: the retail packs keep the table of contents first, and FL27's
//! repacked `dt00_x64.cpk` and `dt16_all.cpk` keep it after the content, with
//! offsets from `ContentOffset`; pes-editing-studio's `cpk.js` `contentBase`
//! is the same rule). An entry whose `FileSize`
//! and `ExtractSize` differ is CRI-compressed; none of the files this crate
//! wants is (READ, every `common/etc/pesdb` entry in the packs above), so such
//! an entry is refused rather than decoded.
//!
//! Only the two tables and the entries asked for are read; a pack can be many
//! gigabytes and is never read whole.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::GameDataError;

/// The longest table this reader accepts. CHOSEN: the largest PES 2021 table
/// of contents is a few hundred kilobytes; this refuses a corrupt length
/// before allocating it.
const MAX_TABLE: u64 = 64 << 20;

/// The longest entry this reader accepts. CHOSEN: `Player.bin` in the newest
/// pack is under two megabytes stored.
const MAX_ENTRY: u64 = 256 << 20;

/// One file in an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// `DirName/FileName`.
    pub path: String,
    /// From the archive's base: see the module notes.
    pub offset: u64,
    pub size: u64,
    pub extract_size: u64,
}

/// An opened archive: its path and its table of contents.
#[derive(Debug)]
pub struct Cpk {
    path: PathBuf,
    /// What every `FileOffset` counts from: the smaller of `TocOffset` and
    /// `ContentOffset`.
    base: u64,
    entries: Vec<Entry>,
}

impl Cpk {
    pub fn open(path: &Path) -> Result<Self, GameDataError> {
        let err = |what: String| GameDataError::Format {
            path: path.to_path_buf(),
            what,
        };
        let mut file = File::open(path).map_err(|e| GameDataError::Io {
            path: path.to_path_buf(),
            error: e,
        })?;
        let header = read_chunk(&mut file, 0, b"CPK ").map_err(|w| err(w.to_string()))?;
        let header = read_utf(&header).map_err(|w| err(format!("header table: {w}")))?;
        let row = header
            .first()
            .ok_or_else(|| err("header table has no row".into()))?;
        let toc_offset = row
            .number("TocOffset")
            .ok_or_else(|| err("header has no TocOffset".into()))?;
        let base = toc_offset.min(row.number("ContentOffset").unwrap_or(u64::MAX));
        let toc = read_chunk(&mut file, toc_offset, b"TOC ").map_err(|w| err(w.to_string()))?;
        let rows = read_utf(&toc).map_err(|w| err(format!("table of contents: {w}")))?;
        let entries = rows.iter().map(entry_of).collect();
        Ok(Self {
            path: path.to_path_buf(),
            base,
            entries,
        })
    }

    /// The table of contents of an archive held in memory. `read_from` then
    /// reads its entries out of the same bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, GameDataError> {
        let err = |what: String| GameDataError::Format {
            path: PathBuf::from("<memory>"),
            what,
        };
        let chunk = |at: usize, tag: &[u8; 4]| -> Result<Vec<u8>, GameDataError> {
            if bytes.get(at..at + 4) != Some(tag) {
                return Err(err(format!(
                    "no {} chunk at {at}",
                    String::from_utf8_lossy(tag)
                )));
            }
            let len = bytes
                .get(at + 8..at + 16)
                .map(|s| u64::from_le_bytes(s.try_into().expect("eight")))
                .ok_or_else(|| err("chunk header is truncated".into()))?;
            if len > MAX_TABLE {
                return Err(err("table length is implausible".into()));
            }
            bytes
                .get(at + 16..at + 16 + len as usize)
                .map(<[u8]>::to_vec)
                .ok_or_else(|| err("table is truncated".into()))
        };
        let header =
            read_utf(&chunk(0, b"CPK ")?).map_err(|w| err(format!("header table: {w}")))?;
        let row = header
            .first()
            .ok_or_else(|| err("header table has no row".into()))?;
        let toc_offset = row
            .number("TocOffset")
            .ok_or_else(|| err("header has no TocOffset".into()))?;
        let base = toc_offset.min(row.number("ContentOffset").unwrap_or(u64::MAX));
        let rows = read_utf(&chunk(toc_offset as usize, b"TOC ")?)
            .map_err(|w| err(format!("table of contents: {w}")))?;
        Ok(Self {
            path: PathBuf::from("<memory>"),
            base,
            entries: rows.iter().map(entry_of).collect(),
        })
    }

    /// One entry's stored bytes, out of the archive `from_bytes` read.
    pub fn read_from(&self, bytes: &[u8], entry: &Entry) -> Result<Vec<u8>, GameDataError> {
        let start = (self.base + entry.offset) as usize;
        bytes
            .get(start..start + entry.size as usize)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| GameDataError::Format {
                path: self.path.clone(),
                what: format!("{} lies outside the archive", entry.path),
            })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn find(&self, path: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.path == path)
    }

    /// One entry's stored bytes.
    pub fn read(&self, entry: &Entry) -> Result<Vec<u8>, GameDataError> {
        let err = |what: String| GameDataError::Format {
            path: self.path.clone(),
            what,
        };
        if entry.size != entry.extract_size {
            return Err(err(format!(
                "{} is CRI-compressed, which this reader does not decode",
                entry.path
            )));
        }
        if entry.size > MAX_ENTRY {
            return Err(err(format!("{} claims {} bytes", entry.path, entry.size)));
        }
        let io = |e| GameDataError::Io {
            path: self.path.clone(),
            error: e,
        };
        let mut file = File::open(&self.path).map_err(io)?;
        file.seek(SeekFrom::Start(self.base + entry.offset))
            .map_err(io)?;
        let mut out = vec![0u8; entry.size as usize];
        file.read_exact(&mut out).map_err(io)?;
        Ok(out)
    }
}

fn entry_of(r: &Row) -> Entry {
    let dir = r.text("DirName").unwrap_or("");
    let name = r.text("FileName").unwrap_or("");
    Entry {
        path: if dir.is_empty() {
            name.to_string()
        } else {
            format!("{dir}/{name}")
        },
        offset: r.number("FileOffset").unwrap_or(0),
        size: r.number("FileSize").unwrap_or(0),
        extract_size: r.number("ExtractSize").unwrap_or(0),
    }
}

/// A chunk's table: the four-byte tag, then its length at +8, then the table
/// at +0x10.
fn read_chunk(file: &mut File, at: u64, tag: &[u8; 4]) -> Result<Vec<u8>, &'static str> {
    let mut head = [0u8; 16];
    file.seek(SeekFrom::Start(at)).map_err(|_| "cannot seek")?;
    file.read_exact(&mut head).map_err(|_| "truncated")?;
    if &head[..4] != tag {
        return Err(if tag == b"CPK " {
            "not a CPK archive"
        } else {
            "no TOC chunk at TocOffset"
        });
    }
    let len = u64::from_le_bytes(head[8..16].try_into().expect("eight bytes"));
    if len > MAX_TABLE {
        return Err("table length is implausible");
    }
    let mut table = vec![0u8; len as usize];
    file.read_exact(&mut table)
        .map_err(|_| "table is truncated")?;
    Ok(table)
}

/// A value in an @UTF row.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Number(u64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
}

/// One row, by column name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row(pub Vec<(String, Value)>);

impl Row {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    pub fn number(&self, name: &str) -> Option<u64> {
        match self.get(name)? {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }

    pub fn text(&self, name: &str) -> Option<&str> {
        match self.get(name)? {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }
}

/// CRI's rolling XOR over a masked table. The seed and multiplier are the
/// ones every masked PES 2021 table opens with (READ: unmasked, each starts
/// with `@UTF`).
pub fn unmask(data: &mut [u8]) {
    let mut m: u32 = 0x0000_655F;
    for b in data.iter_mut() {
        *b ^= m as u8;
        m = m.wrapping_mul(0x0000_4115);
    }
}

/// Read an @UTF table, unmasking it first when it does not open with the
/// magic.
///
/// ```text
/// "@UTF", u32 BE body length, then the body:
///   +0  u32 rows offset      +4  u32 strings offset   +8  u32 data offset
///   +12 u32 table name       +16 u16 columns          +18 u16 row length
///   +20 u32 rows             +24 columns: u8 flags, u32 name, [constant]
/// ```
///
/// Every offset counts from the body. A column's flags carry its storage in
/// the high nibble (`0x10` zero, `0x30` one constant, `0x50` per row) and its
/// type in the low one. All of it big-endian.
pub fn read_utf(table: &[u8]) -> Result<Vec<Row>, String> {
    let mut blob = table.to_vec();
    if blob.get(..4) != Some(b"@UTF") {
        unmask(&mut blob);
    }
    if blob.get(..4) != Some(b"@UTF") {
        return Err("not an @UTF table, masked or otherwise".into());
    }
    let size = be32(&blob, 4)? as usize;
    let body = blob.get(8..8 + size).ok_or("@UTF body is truncated")?;
    let rows_off = be32(body, 0)? as usize;
    let strings_off = be32(body, 4)? as usize;
    let data_off = be32(body, 8)? as usize;
    let columns_n = be16(body, 16)? as usize;
    let row_len = be16(body, 18)? as usize;
    let rows_n = be32(body, 20)? as usize;

    let string_at = |offset: u32| -> Result<String, String> {
        let start = strings_off + offset as usize;
        let rest = body.get(start..).ok_or("string offset past the table")?;
        let end = rest
            .iter()
            .position(|b| *b == 0)
            .ok_or("unterminated string")?;
        Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
    };

    struct Column {
        name: String,
        kind: u8,
        storage: u8,
        constant: Option<Value>,
    }
    let mut columns = Vec::with_capacity(columns_n);
    let mut at = 24;
    for _ in 0..columns_n {
        let flags = *body.get(at).ok_or("column list is truncated")?;
        let name = string_at(be32(body, at + 1)?)?;
        at += 5;
        let (storage, kind) = (flags & 0xF0, flags & 0x0F);
        let constant = if storage == 0x30 {
            let (v, next) = value(body, at, kind, &string_at, data_off)?;
            at = next;
            Some(v)
        } else {
            None
        };
        columns.push(Column {
            name,
            kind,
            storage,
            constant,
        });
    }

    let mut rows = Vec::with_capacity(rows_n);
    for r in 0..rows_n {
        let mut at = rows_off + r * row_len;
        let mut row = Row::default();
        for c in &columns {
            let v = match c.storage {
                0x30 => c.constant.clone().unwrap_or(Value::Number(0)),
                0x10 => Value::Number(0),
                _ => {
                    let (v, next) = value(body, at, c.kind, &string_at, data_off)?;
                    at = next;
                    v
                }
            };
            row.0.push((c.name.clone(), v));
        }
        rows.push(row);
    }
    Ok(rows)
}

fn value(
    body: &[u8],
    at: usize,
    kind: u8,
    string_at: &dyn Fn(u32) -> Result<String, String>,
    data_off: usize,
) -> Result<(Value, usize), String> {
    let bytes = |n: usize| {
        body.get(at..at + n)
            .ok_or_else(|| "row is truncated".to_string())
    };
    Ok(match kind {
        0 | 1 => (Value::Number(u64::from(bytes(1)?[0])), at + 1),
        2 | 3 => (Value::Number(u64::from(be16(body, at)?)), at + 2),
        4 | 5 => (Value::Number(u64::from(be32(body, at)?)), at + 4),
        6 | 7 => (
            Value::Number(u64::from_be_bytes(bytes(8)?.try_into().expect("eight"))),
            at + 8,
        ),
        8 => (
            Value::Float(f64::from(f32::from_bits(be32(body, at)?))),
            at + 4,
        ),
        9 => (
            Value::Float(f64::from_bits(u64::from_be_bytes(
                bytes(8)?.try_into().expect("eight"),
            ))),
            at + 8,
        ),
        0xA => (Value::Text(string_at(be32(body, at)?)?), at + 4),
        0xB => {
            let off = be32(body, at)? as usize;
            let len = be32(body, at + 4)? as usize;
            let data = body
                .get(data_off + off..data_off + off + len)
                .unwrap_or(&[])
                .to_vec();
            (Value::Bytes(data), at + 8)
        }
        other => return Err(format!("unknown column type {other:#x}")),
    })
}

fn be32(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|s| u32::from_be_bytes(s.try_into().expect("four")))
        .ok_or_else(|| "truncated".into())
}

fn be16(b: &[u8], at: usize) -> Result<u16, String> {
    b.get(at..at + 2)
        .map(|s| u16::from_be_bytes(s.try_into().expect("two")))
        .ok_or_else(|| "truncated".into())
}

/// Builds small archives for tests, in the layout [`Cpk::open`] reads. Not a
/// general CPK writer: per-row columns only, numbers and text.
pub mod fixture {
    use super::unmask;

    /// A table of `columns`, each row a value per column: `Ok(n)` a u64,
    /// `Err(s)` a string. `mask` writes it the way PES 2021's packs are.
    pub fn utf(
        name: &str,
        columns: &[&str],
        rows: &[Vec<Result<u64, String>>],
        mask: bool,
    ) -> Vec<u8> {
        let mut strings = Vec::new();
        let mut intern = |s: &str| -> u32 {
            let at = strings.len() as u32;
            strings.extend_from_slice(s.as_bytes());
            strings.push(0);
            at
        };
        let table_name = intern(name);
        let kinds: Vec<u8> = columns
            .iter()
            .enumerate()
            .map(|(i, _)| match rows.first().map(|r| &r[i]) {
                Some(Err(_)) => 0xA,
                _ => 6,
            })
            .collect();
        let mut column_bytes = Vec::new();
        for (c, kind) in columns.iter().zip(&kinds) {
            column_bytes.push(0x50 | kind);
            column_bytes.extend_from_slice(&intern(c).to_be_bytes());
        }
        let row_len: usize = kinds.iter().map(|k| if *k == 0xA { 4 } else { 8 }).sum();
        let mut row_bytes = Vec::new();
        for row in rows {
            for v in row {
                match v {
                    Ok(n) => row_bytes.extend_from_slice(&n.to_be_bytes()),
                    Err(s) => row_bytes.extend_from_slice(&intern(s).to_be_bytes()),
                }
            }
        }
        let rows_off = 24 + column_bytes.len();
        let strings_off = rows_off + row_bytes.len();
        let data_off = strings_off + strings.len();
        let mut body = Vec::new();
        body.extend_from_slice(&(rows_off as u32).to_be_bytes());
        body.extend_from_slice(&(strings_off as u32).to_be_bytes());
        body.extend_from_slice(&(data_off as u32).to_be_bytes());
        body.extend_from_slice(&table_name.to_be_bytes());
        body.extend_from_slice(&(columns.len() as u16).to_be_bytes());
        body.extend_from_slice(&(row_len as u16).to_be_bytes());
        body.extend_from_slice(&(rows.len() as u32).to_be_bytes());
        body.extend_from_slice(&column_bytes);
        body.extend_from_slice(&row_bytes);
        body.extend_from_slice(&strings);
        let mut out = b"@UTF".to_vec();
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        out.extend_from_slice(&body);
        if mask {
            unmask(&mut out);
        }
        out
    }

    /// An archive holding `files`, each stored, at the offsets the table of
    /// contents gives.
    pub fn cpk(files: &[(&str, &[u8])]) -> Vec<u8> {
        fn chunk(tag: &[u8; 4], table: &[u8]) -> Vec<u8> {
            let mut out = tag.to_vec();
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&(table.len() as u64).to_le_bytes());
            out.extend_from_slice(table);
            out
        }
        let header_len = 16 + utf("CpkHeader", &["TocOffset"], &[vec![Ok(0)]], true).len();
        let toc_offset = header_len as u64;
        // The table's own length does not depend on the offsets' values, so
        // lay the files out after a first draft of it.
        let draft = toc_rows(files, 0);
        let toc_len = 16 + utf("CpkTocInfo", TOC_COLUMNS, &draft, true).len();
        let rows = toc_rows(files, toc_len as u64);
        let mut out = chunk(
            b"CPK ",
            &utf("CpkHeader", &["TocOffset"], &[vec![Ok(toc_offset)]], true),
        );
        out.extend_from_slice(&chunk(
            b"TOC ",
            &utf("CpkTocInfo", TOC_COLUMNS, &rows, true),
        ));
        for (_, data) in files {
            out.extend_from_slice(data);
        }
        out
    }

    /// An archive with the header fields a repack reads and writes, laid out
    /// by the rules `cpk_write` follows: entries aligned to `align` except the
    /// last, and the table of contents first or, with `toc_last`, after the
    /// content as FL27's packs keep it.
    pub fn cpk_full(files: &[(&str, &[u8])], align: u64, toc_last: bool) -> Vec<u8> {
        fn chunk(tag: &[u8; 4], table: &[u8]) -> Vec<u8> {
            let mut out = tag.to_vec();
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&(table.len() as u64).to_le_bytes());
            out.extend_from_slice(table);
            out
        }
        let up = |n: u64| n.div_ceil(align) * align;
        const HEAD: &[&str] = &[
            "ContentOffset",
            "ContentSize",
            "TocOffset",
            "EtocOffset",
            "Align",
            "EnabledPackedSize",
            "EnabledDataSize",
        ];
        let head = |v: [u64; 7]| {
            chunk(
                b"CPK ",
                &utf(
                    "CpkHeader",
                    HEAD,
                    &[v.iter().map(|n| Ok(*n)).collect()],
                    true,
                ),
            )
        };
        let header_len = head([0; 7]).len() as u64;
        let toc_len = 16 + utf("CpkTocInfo", TOC_COLUMNS, &toc_rows(files, 0), true).len() as u64;
        let (content_offset, toc_offset) = if toc_last {
            (up(header_len), 0)
        } else {
            (up(header_len + toc_len), header_len)
        };
        let mut at = content_offset;
        let mut starts = Vec::new();
        for (i, (_, d)) in files.iter().enumerate() {
            starts.push(at);
            at += if i + 1 == files.len() {
                d.len() as u64
            } else {
                up(d.len() as u64)
            };
        }
        let last_end = at;
        let toc_offset = if toc_last { up(last_end) } else { toc_offset };
        let base = toc_offset.min(content_offset);
        let sum: u64 = files.iter().map(|(_, d)| d.len() as u64).sum();
        let rows: Vec<Vec<Result<u64, String>>> = files
            .iter()
            .zip(&starts)
            .map(|((path, d), s)| {
                let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
                vec![
                    Err(dir.to_string()),
                    Err(name.to_string()),
                    Ok(s - base),
                    Ok(d.len() as u64),
                    Ok(d.len() as u64),
                ]
            })
            .collect();
        let toc = chunk(b"TOC ", &utf("CpkTocInfo", TOC_COLUMNS, &rows, true));
        let mut out = head([
            content_offset,
            up(last_end - content_offset),
            toc_offset,
            0,
            align,
            2 * sum,
            2 * sum,
        ]);
        if !toc_last {
            out.extend_from_slice(&toc);
        }
        out.resize(content_offset as usize, 0);
        for ((_, d), s) in files.iter().zip(&starts) {
            out.resize(*s as usize, 0);
            out.extend_from_slice(d);
        }
        if toc_last {
            out.resize(toc_offset as usize, 0);
            out.extend_from_slice(&toc);
        }
        out
    }

    const TOC_COLUMNS: &[&str] = &[
        "DirName",
        "FileName",
        "FileOffset",
        "FileSize",
        "ExtractSize",
    ];

    fn toc_rows(files: &[(&str, &[u8])], first: u64) -> Vec<Vec<Result<u64, String>>> {
        let mut at = first;
        files
            .iter()
            .map(|(path, data)| {
                let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
                let row = vec![
                    Err(dir.to_string()),
                    Err(name.to_string()),
                    Ok(at),
                    Ok(data.len() as u64),
                    Ok(data.len() as u64),
                ];
                at += data.len() as u64;
                row
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_masked_table_reads_the_same_as_a_plain_one() {
        let rows = vec![vec![Ok(7), Err("Player.bin".to_string())]];
        let plain = read_utf(&fixture::utf("t", &["n", "s"], &rows, false)).unwrap();
        let masked = read_utf(&fixture::utf("t", &["n", "s"], &rows, true)).unwrap();
        assert_eq!(plain, masked);
        assert_eq!(plain[0].number("n"), Some(7));
        assert_eq!(plain[0].text("s"), Some("Player.bin"));
    }

    #[test]
    fn garbage_is_not_a_table() {
        assert!(read_utf(b"not a table at all").is_err());
        assert!(read_utf(b"").is_err());
    }
}
