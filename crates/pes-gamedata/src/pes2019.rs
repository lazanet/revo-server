//! PES 2019's player database, read from the operator's own install, in the
//! shape [`crate::pes2017::Database`] already has.
//!
//! The packaging is PES 2017's and PES 2021's: `common/etc/pesdb/*.bin` in
//! `Data/dt10_x64.cpk`, newer copies in `download/dt80_*_x64.cpk`, the last
//! pack that holds a file winning. The records are PES 2019's own sizes.
//! READ by inspection of a retail install (`dt10_x64.cpk`, the base pack):
//!
//! - `Player.bin`, 188 bytes a record (13,805): the u32 at `+0x04` is the
//!   only field unique across the file and 13,637 of the 13,637 distinct
//!   players `PlayerAssignment.bin` names are among them, so it is INFERRED
//!   to be the `gameplayer_id` myClub's replies carry. `+0x5e` holds the shirt
//!   name (`HUGHES`) and `+0x8c` the name the game prints (`A. HUGHES`).
//! - `PlayerAssignment.bin`, 16 bytes: the player at `+0x04`, the team at
//!   `+0x08`, and in the u16 at `+0x0c` the shirt number in the low seven
//!   bits and the squad order from bit 10, as in PES 2021.
//! - `Team.bin`, 1,468 bytes (529 teams): the id at `+0x08` (every
//!   assignment's team is one), the English name at `+0xea`, three letters at
//!   `+0x2ec`, and at `+0x00` the id of a `Coach.bin` manager in every team.
//! - `Coach.bin`, 100 bytes (529): the id at `+0x00`, the name at `+0x36`.

use std::path::Path;

use crate::pes2017::{
    read_packs, records, text_at, u32_at, Assignment, Coach, Database, Player, Team, ASSIGNMENT,
    COACH, PLAYER, TEAM,
};
use crate::GameDataError;

pub const BASE_PACK: &str = "Data/dt10_x64.cpk";

pub const PLAYER_RECORD: usize = 188;
pub const ASSIGNMENT_RECORD: usize = 16;
pub const TEAM_RECORD: usize = 1468;
pub const COACH_RECORD: usize = 100;

/// Read an install: [`BASE_PACK`], then the update packs.
pub fn from_game_dir(dir: &Path) -> Result<Database, GameDataError> {
    let (files, sources) = read_packs(dir, BASE_PACK, "PES 2019")?;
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
pub fn parse(files: &std::collections::BTreeMap<&str, Vec<u8>>) -> Result<Database, String> {
    let get = |name: &str| files.get(name).ok_or_else(|| format!("no {name}"));
    Ok(Database {
        players: records(get(PLAYER)?, PLAYER_RECORD, PLAYER)?
            .map(|r| Player {
                id: u32_at(r, 0x04),
                name: text_at(r, 0x8c, 0x30),
            })
            .collect(),
        assignments: records(get(ASSIGNMENT)?, ASSIGNMENT_RECORD, ASSIGNMENT)?
            .map(|r| {
                let packed = u16::from_le_bytes([r[12], r[13]]);
                Assignment {
                    player_id: u32_at(r, 4),
                    team_id: u32_at(r, 8),
                    number: (packed & 0x7f) as u8,
                    rank: (packed >> 10).min(255) as u8,
                }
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
                name: text_at(r, 0x36, 0x2e),
            })
            .collect(),
        sources: Default::default(),
    })
}

/// Builds the four files for tests, in the layout [`parse`] reads.
pub mod fixture {
    use super::*;
    use std::collections::BTreeMap;

    fn put(r: &mut [u8], at: usize, v: u32) {
        r[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn put_text(r: &mut [u8], at: usize, s: &str) {
        r[at..at + s.len()].copy_from_slice(s.as_bytes());
    }

    /// `teams` teams with ids 100, 101, ..., each with `per_team` players
    /// numbered from 1 (player ids `team * 1000 + n`), and manager
    /// `team + 5000` in `Coach.bin`.
    pub fn files(teams: u32, per_team: u32) -> BTreeMap<&'static str, Vec<u8>> {
        let (mut player, mut assignment, mut team, mut coach) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for t in 0..teams {
            let id = 100 + t;
            let mut r = vec![0u8; TEAM_RECORD];
            put(&mut r, 0, id + 5000);
            put(&mut r, 8, id);
            put_text(&mut r, 0xea, &format!("TEAM {id}"));
            put_text(&mut r, 0x2ec, "TMX");
            team.extend(r);
            let mut r = vec![0u8; COACH_RECORD];
            put(&mut r, 0, id + 5000);
            put_text(&mut r, 0x36, &format!("COACH {id}"));
            coach.extend(r);
            for n in 0..per_team {
                let pid = id * 1000 + n;
                let mut r = vec![0u8; PLAYER_RECORD];
                put(&mut r, 4, pid);
                put_text(&mut r, 0x8c, &format!("P{pid}"));
                player.extend(r);
                let mut r = vec![0u8; ASSIGNMENT_RECORD];
                put(&mut r, 4, pid);
                put(&mut r, 8, id);
                // Squad order in reverse, so a reader that ignores it is caught.
                let packed = (n + 1) | ((per_team - n) << 10);
                r[12..14].copy_from_slice(&(packed as u16).to_le_bytes());
                assignment.extend(r);
            }
        }
        BTreeMap::from([
            (PLAYER, player),
            (ASSIGNMENT, assignment),
            (TEAM, team),
            (COACH, coach),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_records_read_at_their_offsets() {
        let db = parse(&fixture::files(2, 3)).expect("parses");
        assert_eq!(db.players.len(), 6);
        assert_eq!(
            db.players[0],
            Player {
                id: 100_000,
                name: "P100000".into()
            }
        );
        assert_eq!(
            db.assignments[1],
            Assignment {
                player_id: 100_001,
                team_id: 100,
                number: 2,
                rank: 2
            }
        );
        assert_eq!(db.teams[1].name, "TEAM 101");
        assert_eq!(db.teams[1].short_name, "TMX");
        assert_eq!(db.teams[1].coach_id, 5101);
        assert_eq!(db.coaches[0].name, "COACH 100");
    }

    #[test]
    fn a_file_of_the_wrong_size_is_refused() {
        let mut files = fixture::files(1, 1);
        files.get_mut(PLAYER).expect("present").push(0);
        assert!(parse(&files).unwrap_err().contains("Player.bin"));
    }
}
