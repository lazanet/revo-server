//! PES 2013's team lists by league, read from the operator's own install.
//!
//! Nothing from the game is shipped with this server: a deployment names its
//! PES 2013 directory (`[pes2013] game_dir`) and this reads one entry of one
//! archive out of it at start-up.
//!
//! READ by inspection of a retail install (`img/dt04.img`, 9,877,504 bytes):
//!
//! - `img/dt*.img` are AFS archives: `"AFS\0"`, a u32 entry count, then a
//!   u32 offset and a u32 size per entry. The client names them by index in
//!   its image table (`0x169dd14`: `dt00_%c.img`, `dt01.img` ... `dt04.img`
//!   fifth).
//! - Each `dt04` entry is an ESYS blob (`crate::esys`, zlib), and the inflated
//!   payloads that hold tables are containers: a u32 table count, a u32 8,
//!   then per table a u32 offset, a u32 size and a u32 `0xfffffff0`, offsets
//!   from the container's start.
//! - Entry 34 is a container of 23 tables of u16 team ids, padded with zeros
//!   to four bytes (no team has id 0: the ids in entry 31's 341 team records
//!   run 1 to 2,515). Every id in these lists is one of entry 31's teams.
//!
//! What each table is: the client keeps its team groups as (pointer, count)
//! pairs at `+0x28 + 8 * group` of its database object (`0x1186450`), tests
//! membership with `0x1186570`, and names a team's group with `0x51bcc0`:
//! groups 0, 1, 2 and 3, and 4 are Europe, Africa, the Americas and
//! Asia-Oceania; 7 to 15 are the leagues it names by competition (English,
//! Ligue 1, Italian, Eredivisie, LIGA BBVA, Portugal, Brazilian, PES League,
//! WE League, through `0x72d470`); 16 is "Other European Teams" (`0x6600d2`).
//! The composite groups it builds from others (`0x1186cd0`: 0x1d of 2 and 3,
//! the Americas; 0x1e of 5 and 6, "Classic Teams") and the contents (entry
//! 34's table 7 holds the English clubs, 8 the French, 16 Bayern and
//! Anderlecht) agree that table `i` of entry 34 is group `i` (INFERRED from
//! that agreement; the loader that copies them was not traced).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::GameDataError;

/// The archive the team lists are in, relative to the install.
pub const DATABASE_IMG: &str = "img/dt04.img";
/// The entry of [`DATABASE_IMG`] that holds the lists by group.
pub const GROUP_ENTRY: usize = 34;

/// The largest entry read. CHOSEN: the lists' entry is about 10 KB packed.
const MAX_ENTRY: u64 = 4 << 20;

/// One entry of an AFS archive, read without loading the rest of it.
pub fn afs_entry(path: &Path, index: usize) -> Result<Vec<u8>, GameDataError> {
    let io = |error| GameDataError::Io {
        path: path.to_path_buf(),
        error,
    };
    let format = |what: String| GameDataError::Format {
        path: path.to_path_buf(),
        what,
    };
    let mut f = File::open(path).map_err(io)?;
    let mut head = [0u8; 8];
    f.read_exact(&mut head).map_err(io)?;
    if &head[..4] != b"AFS\0" {
        return Err(format("not an AFS archive".into()));
    }
    let count = u32::from_le_bytes(head[4..8].try_into().expect("four bytes")) as usize;
    if index >= count {
        return Err(format(format!(
            "entry {index} asked for, the archive has {count}"
        )));
    }
    f.seek(SeekFrom::Start(8 + 8 * index as u64)).map_err(io)?;
    let mut pair = [0u8; 8];
    f.read_exact(&mut pair).map_err(io)?;
    let offset = u64::from(u32::from_le_bytes(
        pair[..4].try_into().expect("four bytes"),
    ));
    let size = u64::from(u32::from_le_bytes(
        pair[4..].try_into().expect("four bytes"),
    ));
    if size > MAX_ENTRY {
        return Err(format(format!("entry {index} is {size} bytes")));
    }
    f.seek(SeekFrom::Start(offset)).map_err(io)?;
    let mut blob = vec![0u8; size as usize];
    f.read_exact(&mut blob).map_err(io)?;
    Ok(blob)
}

/// The tables of an inflated container (layout in the module note).
pub fn container_tables(data: &[u8]) -> Result<Vec<&[u8]>, String> {
    let word = |at: usize| -> Result<usize, String> {
        data.get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")) as usize)
            .ok_or_else(|| format!("container ends at {} bytes, before {at}", data.len()))
    };
    let count = word(0)?;
    if count > 4096 {
        return Err(format!("container declares {count} tables"));
    }
    (0..count)
        .map(|i| {
            let (offset, size) = (word(8 + 12 * i)?, word(12 + 12 * i)?);
            data.get(offset..offset + size)
                .ok_or_else(|| format!("table {i} runs past the container"))
        })
        .collect()
}

/// The player ratings of the install at `game_dir`, by PES 2013's own rating
/// function (`crate::pes2012::overall_2013`). READ in a dump of the client and
/// in the install: the player table is `img/dt04.img` entry 0x1a, the layout
/// of PES 2012's (7,939 players), and the Sign Player worker (0x69b770) stores
/// the result of 0xcebb10 on a block copied from +0x78 of the record, as PES
/// 2012's does. OBSERVED by running the client's code in an emulator: every
/// record of the install and 60,000 random blocks gave the ratings of this
/// port; the Sign Player screen itself was not seen.
pub fn players(game_dir: &Path) -> Result<Vec<crate::pes2012::PlayerRating>, GameDataError> {
    crate::pes2012::players_with(game_dir, crate::pes2012::overall_2013)
}

/// Every group's team ids, group `i` at `i`, padding dropped.
pub fn groups(container: &[u8]) -> Result<Vec<Vec<u16>>, String> {
    Ok(container_tables(container)?
        .into_iter()
        .map(|t| {
            t.as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .filter(|id| *id != 0)
                .collect()
        })
        .collect())
}

/// The team groups of the install at `game_dir`.
pub fn team_groups(game_dir: &Path) -> Result<Vec<Vec<u16>>, GameDataError> {
    let path = game_dir.join(DATABASE_IMG);
    let format = |what: String| GameDataError::Format {
        path: path.clone(),
        what,
    };
    let blob = afs_entry(&path, GROUP_ENTRY)?;
    let container =
        crate::esys::unwrap(&blob).map_err(|e| format(format!("entry {GROUP_ENTRY}: {e}")))?;
    let groups = groups(&container).map_err(|e| format(format!("entry {GROUP_ENTRY}: {e}")))?;
    // The retail install has 23; the leagues used are 0 to 18.
    if groups.len() < 19 {
        return Err(format(format!(
            "entry {GROUP_ENTRY} holds {} team groups, not the 23 of a retail install",
            groups.len()
        )));
    }
    Ok(groups)
}

/// The entry of [`DATABASE_IMG`] that holds PES 2013's player table.
pub const PLAYER_ENTRY: usize = 0x1a;
/// The player names of a PES 2013 install.
pub fn names(game_dir: &Path) -> Result<Vec<(i64, String)>, GameDataError> {
    player_names(game_dir, PLAYER_ENTRY)
}

/// Bytes per record of the player table PES 2011, 2012 and 2013 share.
pub const PLAYER_RECORD: usize = 0xe4;
/// Where a player record's Latin name starts, and the most it holds, zero
/// padded. READ in the retail installs of PES 2011, 2012 and 2013 (`img/dt04.img`:
/// entry 0x19 for PES 2011, 0x1a for the other two; the u32 player id is first,
/// the name at +0x32, and 7,939 of the 7,971 players PES 2013's Master League
/// rosters name are in the PES 2013 table).
const NAME_AT: usize = 0x32;
const NAME_LEN: usize = 0x20;

/// Every player of a player table as `(id, name)`; a record with id 0, the
/// placeholder, or with no name is left out.
pub fn parse_player_names(table: &[u8]) -> Result<Vec<(i64, String)>, String> {
    if !table.len().is_multiple_of(PLAYER_RECORD) {
        return Err(format!(
            "the player table is {} bytes, not a whole number of {PLAYER_RECORD}-byte records",
            table.len()
        ));
    }
    Ok(table
        .as_chunks::<PLAYER_RECORD>()
        .0
        .iter()
        .filter_map(|r| {
            let id = u32::from_le_bytes(r[..4].try_into().expect("four bytes"));
            let raw = &r[NAME_AT..NAME_AT + NAME_LEN];
            let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
            let name = String::from_utf8_lossy(&raw[..end]).trim().to_string();
            (id != 0 && !name.is_empty()).then_some((i64::from(id), name))
        })
        .collect())
}

/// The player names of the install at `game_dir`, from the player table in
/// entry `entry` of its [`DATABASE_IMG`].
pub fn player_names(game_dir: &Path, entry: usize) -> Result<Vec<(i64, String)>, GameDataError> {
    let path = game_dir.join(DATABASE_IMG);
    let format = |what: String| GameDataError::Format {
        path: path.clone(),
        what,
    };
    let blob = afs_entry(&path, entry)?;
    let container =
        crate::esys::unwrap(&blob).map_err(|e| format(format!("entry {entry}: {e}")))?;
    let tables = container_tables(&container).map_err(|e| format(format!("entry {entry}: {e}")))?;
    let table = tables
        .first()
        .ok_or_else(|| format(format!("entry {entry} has no tables")))?;
    let names = parse_player_names(table).map_err(|e| format(format!("entry {entry}: {e}")))?;
    // A retail install has about 7,300 to 7,900 players; a table far short of
    // that is not the player table.
    if names.len() < 1000 {
        return Err(format(format!(
            "entry {entry} holds {} named players, not a retail install's",
            names.len()
        )));
    }
    Ok(names)
}

/// Writers for tests: an archive and a container in the layouts above.
pub mod fixture {
    /// A container of `tables`, each a list of u16 ids padded to four bytes.
    pub fn container(tables: &[Vec<u16>]) -> Vec<u8> {
        let mut bodies: Vec<Vec<u8>> = tables
            .iter()
            .map(|t| {
                let mut b: Vec<u8> = t.iter().flat_map(|id| id.to_le_bytes()).collect();
                while !b.len().is_multiple_of(4) {
                    b.push(0);
                }
                b
            })
            .collect();
        let mut out = Vec::new();
        out.extend((tables.len() as u32).to_le_bytes());
        out.extend(8u32.to_le_bytes());
        let mut offset = 8 + 12 * tables.len();
        for b in &bodies {
            out.extend((offset as u32).to_le_bytes());
            out.extend((b.len() as u32).to_le_bytes());
            out.extend(0xffff_fff0u32.to_le_bytes());
            offset += b.len();
        }
        for b in bodies.iter_mut() {
            out.append(b);
        }
        out
    }

    /// An AFS archive of `entries`.
    pub fn afs(entries: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"AFS\0".to_vec();
        out.extend((entries.len() as u32).to_le_bytes());
        let mut offset = 8 + 8 * entries.len() as u32;
        for e in entries {
            out.extend(offset.to_le_bytes());
            out.extend((e.len() as u32).to_le_bytes());
            offset += e.len() as u32;
        }
        for e in entries {
            out.extend(e);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install(groups: &[Vec<u16>]) -> tempdir::Dir {
        let mut entries = vec![Vec::new(); GROUP_ENTRY + 1];
        entries[GROUP_ENTRY] = crate::esys::wrap(&fixture::container(groups));
        let dir = tempdir::Dir::new("pes2013-groups");
        std::fs::create_dir_all(dir.0.join("img")).unwrap();
        std::fs::write(dir.0.join(DATABASE_IMG), fixture::afs(&entries)).unwrap();
        dir
    }

    mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new(name: &str) -> Self {
                let p = std::env::temp_dir().join(format!(
                    "{name}-{}-{:?}",
                    std::process::id(),
                    std::thread::current().id()
                ));
                let _ = std::fs::remove_dir_all(&p);
                std::fs::create_dir_all(&p).unwrap();
                Dir(p)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    #[test]
    fn groups_read_back_with_the_padding_dropped() {
        let mut want: Vec<Vec<u16>> = (0..23u16).map(|g| vec![g * 100 + 1, g * 100 + 2]).collect();
        want[4] = vec![57, 54, 55];
        let dir = install(&want);
        assert_eq!(team_groups(&dir.0).unwrap(), want);
    }

    #[test]
    fn player_names_read_from_the_table_and_a_short_one_is_refused() {
        let record = |id: u32, name: &str| {
            let mut r = vec![0u8; PLAYER_RECORD];
            r[..4].copy_from_slice(&id.to_le_bytes());
            r[NAME_AT..NAME_AT + name.len()].copy_from_slice(name.as_bytes());
            r
        };
        let mut table = record(0, "DUMMY");
        table.extend(record(7, "ROBBIE KEANE"));
        table.extend(record(8, ""));
        let got = parse_player_names(&table).unwrap();
        assert_eq!(got, [(7, "ROBBIE KEANE".to_string())]);
        assert!(parse_player_names(&table[..PLAYER_RECORD + 1]).is_err());

        let mut table = Vec::new();
        for id in 1..1200u32 {
            table.extend(record(id, "NAME"));
        }
        let mut c = Vec::new();
        c.extend(1u32.to_le_bytes());
        c.extend(8u32.to_le_bytes());
        c.extend(20u32.to_le_bytes());
        c.extend((table.len() as u32).to_le_bytes());
        c.extend(0xffff_fff0u32.to_le_bytes());
        c.extend(&table);
        let mut entries = vec![Vec::new(); 0x1b];
        entries[0x1a] = crate::esys::wrap(&c);
        let dir = tempdir::Dir::new("pes2013-names");
        std::fs::create_dir_all(dir.0.join("img")).unwrap();
        std::fs::write(dir.0.join(DATABASE_IMG), fixture::afs(&entries)).unwrap();
        assert_eq!(player_names(&dir.0, 0x1a).unwrap().len(), 1199);
        assert!(player_names(&dir.0, 0x19)
            .unwrap_err()
            .to_string()
            .contains("dt04.img"));
    }

    #[test]
    fn a_short_container_or_a_missing_archive_is_refused_with_the_path() {
        let dir = install(&[vec![1, 2], vec![3]]);
        let err = team_groups(&dir.0).unwrap_err().to_string();
        assert!(
            err.contains("dt04.img") && err.contains("2 team groups"),
            "{err}"
        );
        let err = team_groups(Path::new("/nonexistent/pes2013"))
            .unwrap_err()
            .to_string();
        // Windows joins with a backslash and words the OS error differently.
        assert!(
            err.replace('\\', "/")
                .contains("/nonexistent/pes2013/img/dt04.img"),
            "{err}"
        );
    }
}
