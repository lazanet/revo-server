//! PES 2015's player database, read from the operator's own install, in the
//! shape [`crate::pes2017::Database`] already has.
//!
//! The packaging is the first generation's: `common/etc/pesdb/*.bin` in
//! `Data/dt10.cpk` (no `_win` suffix), a newer copy in the pack
//! `download/DpFileList.bin` names (`dt80_100E.cpk`; the install ships the
//! same pack for four regions and only the listed one is read), stored plain.
//! READ by inspection of a retail install (`dt10.cpk`):
//!
//! - `Player.bin` 1,816,380 bytes = 10,091 records of 180. The u32 at `+0x00`
//!   is unique across the file and every `PlayerAssignment.bin` player
//!   (10,456 of 10,456) is one of them, so it is INFERRED to be the
//!   `gameplayer_id` myClub's replies carry. The shirt name sits at `+0x56`
//!   (`DUNNE`) and the name the game prints at `+0x84` (`R. DUNNE`).
//! - `PlayerAssignment.bin`, `Team.bin` (433 teams) and `Coach.bin` (433
//!   managers) have PES 2016's layouts ([`crate::pes2016`]); `Team.bin`'s
//!   `+0x00` names a `Coach.bin` manager in all 433.

use std::collections::BTreeMap;
use std::path::Path;

use crate::pes2017::{read_packs_with, Database};
use crate::GameDataError;

pub const BASE_PACK: &str = "Data/dt10.cpk";
pub const PLAYER_RECORD: usize = 180;

/// Read an install: [`BASE_PACK`], then the update packs its list names.
pub fn from_game_dir(dir: &Path) -> Result<Database, GameDataError> {
    let (files, sources) = read_packs_with(dir, BASE_PACK, "PES 2015", true)?;
    let mut db = parse(&files).map_err(|what| GameDataError::Format {
        path: dir.to_path_buf(),
        what,
    })?;
    db.sources = sources;
    Ok(db)
}

/// Read a directory written by [`crate::extract`].
pub fn from_pesdb_dir(dir: &Path) -> Result<Database, GameDataError> {
    let (files, sources) = crate::pes2017::read_pesdb_dir(dir)?;
    let mut db = parse(&files).map_err(|what| GameDataError::Format {
        path: dir.to_path_buf(),
        what,
    })?;
    db.sources = sources;
    Ok(db)
}

/// The four files, unwrapped, by their names in `common/etc/pesdb/`.
pub fn parse(files: &BTreeMap<&str, Vec<u8>>) -> Result<Database, String> {
    crate::pes2016::parse_with(files, PLAYER_RECORD, 0x00, 0x84)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pes2017::fixture;

    #[test]
    fn the_records_read_at_pes_2015_s_offsets() {
        let files = fixture::files_with(2, 3, PLAYER_RECORD, 0x00, 0x84);
        let db = parse(&files).expect("parses");
        assert_eq!(db.players.len(), 6);
        assert_eq!(db.players[4].id, 101_001);
        assert_eq!(db.players[4].name, "P101001");
        assert_eq!(db.coaches[0].name, "COACH 100");
    }

    /// Only the pack the list names is read, so another region's copy of a
    /// file cannot win.
    #[test]
    fn only_the_listed_update_pack_is_read() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let download = dir.path().join("download");
        std::fs::create_dir_all(&download).expect("a directory");
        for name in ["dt80_100A.cpk", "dt80_100E.cpk", "dt80_100J.cpk"] {
            std::fs::write(download.join(name), b"").expect("a file");
        }
        let mut list = vec![0u8; 8 + 0x30];
        list[4] = 1;
        list[8..12].copy_from_slice(&100u32.to_le_bytes());
        list[16..16 + 13].copy_from_slice(b"dt80_100E.cpk");
        std::fs::write(download.join("DpFileList.bin"), list).expect("a list");
        let packs = crate::listed_update_packs(&download);
        assert_eq!(packs.len(), 1);
        assert!(packs[0].1.ends_with("dt80_100E.cpk"));
        assert_eq!(crate::update_packs(&download).len(), 3);
    }

    /// Reads the install `PES2015_GAME_DIR` names; skips cleanly without one.
    #[test]
    fn a_retail_install_reads_whole_when_present() {
        let Some(dir) = std::env::var_os("PES2015_GAME_DIR").map(std::path::PathBuf::from) else {
            eprintln!("skipped: PES2015_GAME_DIR is not set");
            return;
        };
        let db = from_game_dir(&dir).expect("reads");
        let players: std::collections::HashSet<u32> = db.players.iter().map(|p| p.id).collect();
        assert!(db
            .assignments
            .iter()
            .all(|a| players.contains(&a.player_id)));
        assert!(db.players.iter().any(|p| p.name == "R. DUNNE"));
    }
}
