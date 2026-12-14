//! PES 2018's player database, read from the operator's own install, in the
//! shape [`crate::pes2017::Database`] already has.
//!
//! The packaging is PES 2019's: `common/etc/pesdb/*.bin` in
//! `Data/dt10_x64.cpk`, newer copies in `download/dt80_*_x64.cpk`, the last
//! pack that holds a file winning. The records are PES 2017's own sizes and
//! offsets. READ by inspection of a retail install (`dt10_x64.cpk`, the base
//! pack), unwrapped:
//!
//! - `Player.bin` 2,371,968 bytes = 12,354 records of 192 (PES 2017's); the id
//!   at `+0x08` is unique and every player `PlayerAssignment.bin` names
//!   (12,869 of 12,869) is among them, and the name the game prints sits at
//!   `+0x90` (`A. HUGHES`, `G. BARRY`).
//! - `PlayerAssignment.bin` 205,904 bytes = 12,869 records of 16: the player at
//!   `+0x04`, the team at `+0x08` (all 12,869 are in `Team.bin`), the shirt
//!   number at `+0x0c` and the squad order at `+0x0d`, counting up inside a
//!   team.
//! - `Team.bin` 666,400 bytes = 476 records of 1,400: the id at `+0x08`, the
//!   English name at `+0xea` (`FC SCHALKE 04`), three letters at `+0x2ec`, and
//!   at `+0x00` the id of a `Coach.bin` manager (476 of 476 are there).
//! - `Coach.bin` 51,408 bytes = 476 records of 108: the id at `+0x00`, the name
//!   at `+0x3e` (`G. GASPERINI`).

use std::collections::BTreeMap;
use std::path::Path;

use crate::pes2017::{read_packs, Database};
use crate::GameDataError;

pub const BASE_PACK: &str = "Data/dt10_x64.cpk";

/// Read an install: [`BASE_PACK`], then the update packs.
pub fn from_game_dir(dir: &Path) -> Result<Database, GameDataError> {
    let (files, sources) = read_packs(dir, BASE_PACK, "PES 2018")?;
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

/// The four files, unwrapped, by their names in `common/etc/pesdb/`. The
/// layout is PES 2017's, so its reader is the reader.
pub fn parse(files: &BTreeMap<&str, Vec<u8>>) -> Result<Database, String> {
    Database::parse(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pes2017::fixture;

    #[test]
    fn the_install_is_read_with_pes_2017_s_layout() {
        let db = parse(&fixture::files(2, 3)).expect("parses");
        assert_eq!(db.players.len(), 6);
        assert_eq!(db.teams[1].coach_id, 5101);
        assert_eq!(db.coaches[0].name, "COACH 100");
    }

    /// Reads the install `PES2018_GAME_DIR` names; skips cleanly without one,
    /// as the other installed titles' checks do.
    #[test]
    fn a_retail_install_reads_whole_when_present() {
        let Some(dir) = std::env::var_os("PES2018_GAME_DIR").map(std::path::PathBuf::from) else {
            eprintln!("skipped: PES2018_GAME_DIR is not set");
            return;
        };
        let db = from_game_dir(&dir).expect("reads");
        let players: std::collections::HashSet<u32> = db.players.iter().map(|p| p.id).collect();
        let teams: std::collections::HashSet<u32> = db.teams.iter().map(|t| t.id).collect();
        assert!(db
            .assignments
            .iter()
            .all(|a| players.contains(&a.player_id)));
        assert!(db.assignments.iter().all(|a| teams.contains(&a.team_id)));
        assert!(db.players.iter().any(|p| p.name == "A. HUGHES"));
    }
}
