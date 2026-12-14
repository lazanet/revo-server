//! PES 2016's player database, read from the operator's own install, in the
//! shape [`crate::pes2017::Database`] already has.
//!
//! The packaging is PES 2017's: `common/etc/pesdb/*.bin` in
//! `Data/dt10_win.cpk`, newer copies in `download/dt80_*_win.cpk` when an
//! install has any (the retail install read here has none). The files are
//! stored plain, without the ESYS wrapper PES 2017's carry; [`crate::esys`]
//! passes an unwrapped blob through. READ by inspection of a retail install
//! (`dt10_win.cpk`):
//!
//! - `Player.bin` 2,095,392 bytes = 11,388 records of 184. The u32 at `+0x04`
//!   is unique across the file and every `PlayerAssignment.bin` player (11,747
//!   of 11,747) is one of them, so it is INFERRED to be the `gameplayer_id`
//!   myClub's replies carry. The shirt name sits at `+0x5a` (`DUNNE`) and the
//!   name the game prints at `+0x88` (`R. DUNNE`).
//! - `PlayerAssignment.bin` 187,952 bytes = 11,747 records of 16, PES 2017's
//!   layout: the player at `+0x04`, the team at `+0x08` (all are in
//!   `Team.bin`), the shirt number in the byte at `+0x0c` and the squad order
//!   in the byte at `+0x0d`.
//! - `Team.bin` 646,800 bytes = 462 records of 1,400: the id at `+0x08`, the
//!   English name at `+0xea` (`IRELAND`), three letters at `+0x2ec` (`KOR`),
//!   and at `+0x00` the id of a `Coach.bin` manager (462 of 462).
//! - `Coach.bin` 49,896 bytes = 462 records of 108: the id at `+0x00`, the
//!   name at `+0x3e` (`J. JESUS`).

use std::collections::BTreeMap;
use std::path::Path;

use crate::pes2017::{
    read_packs_with, records, text_at, u32_at, Assignment, Coach, Database, Player, Team,
    ASSIGNMENT, ASSIGNMENT_RECORD, COACH, COACH_RECORD, PLAYER, TEAM, TEAM_RECORD,
};
use crate::GameDataError;

pub const BASE_PACK: &str = "Data/dt10_win.cpk";
pub const PLAYER_RECORD: usize = 184;

/// Read an install: [`BASE_PACK`], then the update packs its list names.
pub fn from_game_dir(dir: &Path) -> Result<Database, GameDataError> {
    let (files, sources) = read_packs_with(dir, BASE_PACK, "PES 2016", true)?;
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
    parse_with(files, PLAYER_RECORD, 0x04, 0x88)
}

/// The shared reader: the four files with a `Player.bin` of `player_record`
/// bytes, the id at `id_at` and the printed name at `name_at`. Teams, coaches
/// and assignments are PES 2017's records in both PES 2015 and PES 2016.
pub(crate) fn parse_with(
    files: &BTreeMap<&str, Vec<u8>>,
    player_record: usize,
    id_at: usize,
    name_at: usize,
) -> Result<Database, String> {
    let get = |name: &str| files.get(name).ok_or_else(|| format!("no {name}"));
    Ok(Database {
        players: records(get(PLAYER)?, player_record, PLAYER)?
            .map(|r| Player {
                id: u32_at(r, id_at),
                name: text_at(r, name_at, 0x30),
            })
            .collect(),
        assignments: records(get(ASSIGNMENT)?, ASSIGNMENT_RECORD, ASSIGNMENT)?
            .map(|r| Assignment {
                player_id: u32_at(r, 4),
                team_id: u32_at(r, 8),
                number: r[12],
                rank: r[13],
            })
            .collect(),
        teams: records(get(TEAM)?, TEAM_RECORD, TEAM)?
            .map(|r| Team {
                id: u32_at(r, 0x08),
                name: text_at(r, 0xea, 0x46),
                short_name: text_at(r, 0x2ec, 8),
                coach_id: u32_at(r, 0),
            })
            .collect(),
        coaches: records(get(COACH)?, COACH_RECORD, COACH)?
            .map(|r| Coach {
                id: u32_at(r, 0),
                name: text_at(r, 0x3e, 0x2e),
            })
            .collect(),
        sources: BTreeMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pes2017::fixture;

    #[test]
    fn the_records_read_at_pes_2016_s_offsets() {
        let files = fixture::files_with(2, 3, PLAYER_RECORD, 0x04, 0x88);
        let db = parse(&files).expect("parses");
        assert_eq!(db.players.len(), 6);
        assert_eq!(db.players[0].id, 100_000);
        assert_eq!(db.players[0].name, "P100000");
        assert_eq!(db.teams[1].coach_id, 5101);
        assert_eq!(db.assignments[1].number, 2);
    }

    #[test]
    fn a_player_file_of_another_size_is_refused() {
        let mut files = fixture::files_with(1, 2, PLAYER_RECORD, 0x04, 0x88);
        files.get_mut(PLAYER).unwrap().push(0);
        assert!(parse(&files).unwrap_err().contains("Player.bin"));
    }

    /// Reads the install `PES2016_GAME_DIR` names; skips cleanly without one.
    #[test]
    fn a_retail_install_reads_whole_when_present() {
        let Some(dir) = std::env::var_os("PES2016_GAME_DIR").map(std::path::PathBuf::from) else {
            eprintln!("skipped: PES2016_GAME_DIR is not set");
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
        assert!(db.players.iter().any(|p| p.name == "R. DUNNE"));
    }
}
