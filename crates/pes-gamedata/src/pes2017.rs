//! PES 2017's player database, read from the operator's own install.
//!
//! The same files and the same packaging as PES 2021's (`crate::pesdb`):
//! `common/etc/pesdb/*.bin` in `Data/dt10_win.cpk`, newer copies in
//! `download/dt80_*_win.cpk` listed by `download/DpFileList.bin`, each file
//! ESYS-wrapped, and the last pack that holds a file wins. The records are
//! PES 2017's own sizes. READ by inspection of a retail install
//! (`dt80_200E_win.cpk`, the newest pack holding these files):
//!
//! - `Player.bin`, 192 bytes a record (14,141): the u32 at `+0x08` is the
//!   only field unique across the file, and every `PlayerAssignment.bin`
//!   player is one of them; INFERRED to be the `gameplayer_id` myClub's
//!   replies carry, as in PES 2021. `+0x90` holds the name the game prints
//!   (`R. KEANE`), `+0x62` the shirt name (`KEANE`).
//! - `PlayerAssignment.bin`, 16 bytes: the player at `+0x04`, the team at
//!   `+0x08`, the shirt number in the byte at `+0x0c` and a rank in the byte
//!   at `+0x0d` that puts each team's first eleven first (INFERRED: Man Red's
//!   lowest eleven are its usual starters, goalkeeper first).
//! - `Team.bin`, 1,400 bytes (501 teams): the id at `+0x08` (every
//!   assignment's team is one), the English name at `+0xea`, three letters
//!   at `+0x2ec`, and at `+0x00` the id of a `Coach.bin` manager in 496 of
//!   them (INFERRED to be the team's manager).
//! - `Coach.bin`, 108 bytes: the id at `+0x00`, the name at `+0x3e`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::{cpk, esys, update_packs, GameDataError, PESDB_DIR};

pub const BASE_PACK: &str = "Data/dt10_win.cpk";

pub const PLAYER_RECORD: usize = 192;
pub const ASSIGNMENT_RECORD: usize = 16;
pub const TEAM_RECORD: usize = 1400;
pub const COACH_RECORD: usize = 108;

pub(crate) const PLAYER: &str = "Player.bin";
pub(crate) const ASSIGNMENT: &str = "PlayerAssignment.bin";
pub(crate) const TEAM: &str = "Team.bin";
pub(crate) const COACH: &str = "Coach.bin";
pub(crate) const FILES: [&str; 4] = [PLAYER, ASSIGNMENT, TEAM, COACH];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    pub id: u32,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Assignment {
    pub player_id: u32,
    pub team_id: u32,
    pub number: u8,
    /// Lower comes first in the team's squad.
    pub rank: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Team {
    pub id: u32,
    pub name: String,
    pub short_name: String,
    /// `+0x00`; whether it names a manager is up to `Coach.bin`.
    pub coach_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coach {
    pub id: u32,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Database {
    pub players: Vec<Player>,
    pub assignments: Vec<Assignment>,
    pub teams: Vec<Team>,
    pub coaches: Vec<Coach>,
    /// Which file came from where, for the log.
    pub sources: BTreeMap<&'static str, String>,
}

impl Database {
    /// Read an install: [`BASE_PACK`], then the update packs.
    pub fn from_game_dir(dir: &Path) -> Result<Self, GameDataError> {
        let (files, sources) = read_packs(dir, BASE_PACK, "PES 2017")?;
        let fmt = |what: String| GameDataError::Format {
            path: dir.to_path_buf(),
            what,
        };
        let mut db = Self::parse(&files).map_err(fmt)?;
        db.sources = sources;
        Ok(db)
    }

    /// Read a directory written by [`crate::extract`] (or holding the four
    /// files of `common/etc/pesdb`, wrapped or not).
    pub fn from_pesdb_dir(dir: &Path) -> Result<Self, GameDataError> {
        let (files, sources) = read_pesdb_dir(dir)?;
        let mut db = Self::parse(&files).map_err(|what| GameDataError::Format {
            path: dir.to_path_buf(),
            what,
        })?;
        db.sources = sources;
        Ok(db)
    }

    /// The four files, unwrapped, by their names in `common/etc/pesdb/`.
    pub fn parse(files: &BTreeMap<&str, Vec<u8>>) -> Result<Self, String> {
        let get = |name: &str| files.get(name).ok_or_else(|| format!("no {name}"));
        Ok(Self {
            players: records(get(PLAYER)?, PLAYER_RECORD, PLAYER)?
                .map(|r| Player {
                    id: u32_at(r, 0x08),
                    name: text_at(r, 0x90, 0x30),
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
}

/// The four files of `common/etc/pesdb/` from `base` under `dir` and then
/// from every update pack, the last pack that holds a file winning, and
/// where each came from. Shared with the generations whose packaging is the
/// same (`crate::pes2019`).
/// The unwrapped files by name, and where each came from.
pub(crate) type PackFiles = (
    BTreeMap<&'static str, Vec<u8>>,
    BTreeMap<&'static str, String>,
);

/// The four files from an extract directory: `dir/common/etc/pesdb` when it
/// exists, else `dir` itself.
pub(crate) fn read_pesdb_dir(dir: &Path) -> Result<PackFiles, GameDataError> {
    let nested = dir.join(PESDB_DIR);
    let root = if nested.is_dir() {
        nested
    } else {
        dir.to_path_buf()
    };
    let mut files = BTreeMap::new();
    let mut sources = BTreeMap::new();
    for file in FILES {
        let path = root.join(file);
        let raw = std::fs::read(&path).map_err(|error| GameDataError::Io {
            path: path.clone(),
            error,
        })?;
        let data = esys::unwrap(&raw).map_err(|what| GameDataError::Format {
            path: path.clone(),
            what,
        })?;
        files.insert(file, data);
        sources.insert(file, path.display().to_string());
    }
    Ok((files, sources))
}

pub(crate) fn read_packs(dir: &Path, base: &str, title: &str) -> Result<PackFiles, GameDataError> {
    read_packs_with(dir, base, title, false)
}

/// [`read_packs`], reading only the update packs `DpFileList.bin` names when
/// `listed_only` (see [`crate::listed_update_packs`]).
pub(crate) fn read_packs_with(
    dir: &Path,
    base: &str,
    title: &str,
    listed_only: bool,
) -> Result<PackFiles, GameDataError> {
    let base = dir.join(base);
    if !base.is_file() {
        return Err(GameDataError::Io {
            path: base,
            error: std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("not found; is this a {title} install?"),
            ),
        });
    }
    let mut packs = vec![(0u32, base)];
    let download = dir.join("download");
    packs.extend(if listed_only {
        crate::listed_update_packs(&download)
    } else {
        update_packs(&download)
    });
    let mut found: BTreeMap<&'static str, (Vec<u8>, PathBuf)> = BTreeMap::new();
    for (_, path) in &packs {
        let pack = cpk::Cpk::open(path)?;
        for file in FILES {
            if let Some(entry) = pack.find(&format!("{PESDB_DIR}/{file}")) {
                let data =
                    esys::unwrap(&pack.read(entry)?).map_err(|what| GameDataError::Format {
                        path: path.clone(),
                        what: format!("{file}: {what}"),
                    })?;
                found.insert(file, (data, path.clone()));
            }
        }
    }
    let mut files = BTreeMap::new();
    let mut sources = BTreeMap::new();
    for file in FILES {
        let (data, from) = found.remove(file).ok_or(GameDataError::Missing {
            path: dir.to_path_buf(),
            file,
        })?;
        sources.insert(file, from.display().to_string());
        files.insert(file, data);
    }
    Ok((files, sources))
}

pub(crate) fn u32_at(r: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(r[at..at + 4].try_into().expect("four bytes"))
}

pub(crate) fn text_at(r: &[u8], at: usize, len: usize) -> String {
    let field = &r[at..(at + len).min(r.len())];
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
}

pub(crate) fn records<'a>(
    data: &'a [u8],
    size: usize,
    file: &str,
) -> Result<std::slice::ChunksExact<'a, u8>, String> {
    if !data.len().is_multiple_of(size) {
        return Err(format!(
            "{file} is {} bytes, not a whole number of {size}-byte records",
            data.len()
        ));
    }
    Ok(data.chunks_exact(size))
}

/// Builds the four files for tests, in the layout [`Database::parse`] reads.
pub mod fixture {
    use super::*;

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
        files_with(teams, per_team, PLAYER_RECORD, 0x08, 0x90)
    }

    /// [`files`] with another generation's `Player.bin` record: its size,
    /// the offset of the id and the offset of the printed name.
    pub fn files_with(
        teams: u32,
        per_team: u32,
        player_record: usize,
        id_at: usize,
        name_at: usize,
    ) -> BTreeMap<&'static str, Vec<u8>> {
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
            put_text(&mut r, 0x3e, &format!("COACH {id}"));
            coach.extend(r);
            for n in 0..per_team {
                let pid = id * 1000 + n;
                let mut r = vec![0u8; player_record];
                put(&mut r, id_at, pid);
                put_text(&mut r, name_at, &format!("P{pid}"));
                player.extend(r);
                let mut r = vec![0u8; ASSIGNMENT_RECORD];
                put(&mut r, 4, pid);
                put(&mut r, 8, id);
                // Ranks in reverse, so a reader that ignores them is caught.
                r[12] = (n + 1) as u8;
                r[13] = (per_team - n) as u8;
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
        let db = Database::parse(&fixture::files(2, 3)).expect("parses");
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
        assert_eq!(
            db.teams[1],
            Team {
                id: 101,
                name: "TEAM 101".into(),
                short_name: "TMX".into(),
                coach_id: 5101
            }
        );
        assert_eq!(
            db.coaches[0],
            Coach {
                id: 5100,
                name: "COACH 100".into()
            }
        );
    }

    #[test]
    fn a_file_of_the_wrong_size_is_refused() {
        let mut files = fixture::files(1, 1);
        files.get_mut(PLAYER).expect("present").push(0);
        assert!(Database::parse(&files).unwrap_err().contains("Player.bin"));
    }
}
