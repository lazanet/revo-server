//! The player database of an operator's own PES 2021 install, read at
//! start-up. [`pes2013`] reads PES 2013's team lists the same way, and
//! [`pes2017`] PES 2017's own player database.
//!
//! Nothing from the game is shipped with this server. A deployment that hosts
//! myClub names its install (`[myclub] game_dir`) or a directory it extracted
//! the database into (`[myclub] pesdb_dir`), and this reads the few files the
//! myClub catalogue is built from: players, their clubs, the clubs, and the
//! managers. See `docs/pes2021-community-myclub.md`, section 4.
//!
//! The base database is `Data/dt10_x64.cpk`; live updates ship newer copies in
//! `download/dt80_*_x64.cpk`, listed in `download/DpFileList.bin`. The last
//! pack that holds a file wins (INFERRED: the client loads the packs in that
//! list's order; READ: the newest pack's `Player.bin` is a full database,
//! 25,208 records against `dt10`'s 17,782, not a delta).

pub mod cpk;
pub mod cpk_write;
pub mod esys;
pub mod pes2011;
pub mod pes2012;
pub mod pes2013;
pub mod pes2014;
pub mod pes2015;
pub mod pes2016;
pub mod pes2017;
pub mod pes2018;
pub mod pes2019;
pub mod pes2020;
pub mod pesdb;
pub mod str21;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum GameDataError {
    #[error("{path}: {error}")]
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error("{path}: {what}")]
    Format { path: PathBuf, what: String },
    #[error("{path}: no {file} in the base pack or any update")]
    Missing { path: PathBuf, file: &'static str },
}

/// The files read, by their name in `common/etc/pesdb/`.
pub const PLAYER: &str = "Player.bin";
pub const ASSIGNMENT: &str = "PlayerAssignment.bin";
pub const TEAM: &str = "Team.bin";
pub const COACH: &str = "Coach.bin";
pub const MYCLUB_COACH: &str = "MyclubCoach.bin";
const FILES: [&str; 5] = [PLAYER, ASSIGNMENT, TEAM, COACH, MYCLUB_COACH];

/// Where the files sit inside a pack.
pub const PESDB_DIR: &str = "common/etc/pesdb";

/// Written by [`extract`] beside the PES 2021 files: the update pack number
/// they came from.
pub const DATAPACK_FILE: &str = "datapack";

type InstallFiles = (
    BTreeMap<&'static str, Vec<u8>>,
    u32,
    BTreeMap<&'static str, String>,
);

/// PES 2021's files merged across the base pack and the update packs, the
/// last pack that holds a file winning, the newest pack number used, and
/// where each file came from.
fn read_install(dir: &Path) -> Result<InstallFiles, GameDataError> {
    let base = dir.join("Data").join("dt10_x64.cpk");
    if !base.is_file() {
        return Err(GameDataError::Io {
            path: base,
            error: std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "not found; is game_dir a PES 2021 install?",
            ),
        });
    }
    let mut packs = vec![(0u32, base)];
    packs.extend(update_packs(&dir.join("download")));
    let mut found: BTreeMap<&'static str, (Vec<u8>, u32, String)> = BTreeMap::new();
    for (number, path) in &packs {
        let cpk = cpk::Cpk::open(path)?;
        for file in FILES {
            if let Some(entry) = cpk.find(&format!("{PESDB_DIR}/{file}")) {
                let data =
                    esys::unwrap(&cpk.read(entry)?).map_err(|what| GameDataError::Format {
                        path: path.clone(),
                        what: format!("{file}: {what}"),
                    })?;
                found.insert(file, (data, *number, path.display().to_string()));
            }
        }
    }
    let datapack = found.values().map(|(_, n, _)| *n).max().unwrap_or(0);
    let sources = found.iter().map(|(f, (_, _, p))| (*f, p.clone())).collect();
    let mut files = BTreeMap::new();
    for file in FILES {
        let (data, _, _) = found.remove(file).ok_or(GameDataError::Missing {
            path: dir.to_path_buf(),
            file,
        })?;
        files.insert(file, data);
    }
    Ok((files, datapack, sources))
}

/// The games [`extract`] knows, by the name the command line takes.
pub const EXTRACT_TITLES: [&str; 7] = [
    "pes2015", "pes2016", "pes2017", "pes2018", "pes2019", "pes2020", "pes2021",
];

/// Write the files the myClub catalogue of `title` reads from the install at
/// `install` into `out/common/etc/pesdb/`, merged across the base pack and
/// the update packs exactly as the loader merges them and ESYS-wrapped
/// (zlib) to keep them small. Returns each file written and its size. The
/// result loads through the title's `from_pesdb_dir`.
pub fn extract(
    title: &str,
    install: &Path,
    out: &Path,
) -> Result<Vec<(String, u64)>, GameDataError> {
    let (files, datapack): (BTreeMap<&'static str, Vec<u8>>, Option<u32>) = match title {
        "pes2021" => {
            let (files, datapack, _) = read_install(install)?;
            (files, Some(datapack))
        }
        "pes2015" => (
            pes2017::read_packs_with(install, pes2015::BASE_PACK, "PES 2015", true)?.0,
            None,
        ),
        "pes2016" => (
            pes2017::read_packs_with(install, pes2016::BASE_PACK, "PES 2016", true)?.0,
            None,
        ),
        "pes2017" => (
            pes2017::read_packs(install, pes2017::BASE_PACK, "PES 2017")?.0,
            None,
        ),
        "pes2018" => (
            pes2017::read_packs(install, pes2018::BASE_PACK, "PES 2018")?.0,
            None,
        ),
        "pes2019" => (
            pes2017::read_packs(install, pes2019::BASE_PACK, "PES 2019")?.0,
            None,
        ),
        "pes2020" => (
            pes2017::read_packs(install, pes2020::BASE_PACK, "PES 2020")?.0,
            None,
        ),
        other => {
            return Err(GameDataError::Format {
                path: install.to_path_buf(),
                what: format!(
                    "unknown title {other:?}; one of {}",
                    EXTRACT_TITLES.join(", ")
                ),
            })
        }
    };
    let dir = out.join(PESDB_DIR);
    let io = |path: &Path, error| GameDataError::Io {
        path: path.to_path_buf(),
        error,
    };
    std::fs::create_dir_all(&dir).map_err(|e| io(&dir, e))?;
    let mut written = Vec::new();
    for (name, data) in &files {
        let wrapped = esys::wrap(data);
        let path = dir.join(name);
        std::fs::write(&path, &wrapped).map_err(|e| io(&path, e))?;
        written.push((name.to_string(), wrapped.len() as u64));
    }
    if let Some(number) = datapack {
        let path = dir.join(DATAPACK_FILE);
        std::fs::write(&path, format!("{number}\n")).map_err(|e| io(&path, e))?;
        written.push((DATAPACK_FILE.to_string(), 4));
    }
    Ok(written)
}

/// What was loaded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Database {
    pub players: Vec<pesdb::Player>,
    pub assignments: Vec<pesdb::Assignment>,
    pub teams: Vec<pesdb::Team>,
    pub coaches: Vec<pesdb::Coach>,
    pub myclub_coaches: Vec<pesdb::Coach>,
    /// The newest update pack that supplied a file, by the number
    /// `DpFileList.bin` gives it (700 for `dt80_700E_x64.cpk`), or 0 when
    /// everything came from the base pack or a directory.
    pub datapack: u32,
    /// Which file came from where, for the log.
    pub sources: BTreeMap<&'static str, String>,
}

impl Database {
    /// Read an install: `Data/dt10_x64.cpk`, then the update packs.
    pub fn from_game_dir(dir: &Path) -> Result<Self, GameDataError> {
        let (files, datapack, sources) = read_install(dir)?;
        let mut db = Self::parse(dir, &files)?;
        db.datapack = datapack;
        db.sources = sources;
        Ok(db)
    }

    /// Read a directory holding an extracted `common/etc/pesdb` (or the
    /// files themselves), wrapped or not, as [`extract`] writes it. An
    /// optional `datapack` file there holds the update pack number the files
    /// came from.
    pub fn from_pesdb_dir(dir: &Path) -> Result<Self, GameDataError> {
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
        let mut db = Self::parse(&root, &files)?;
        db.sources = sources;
        db.datapack = std::fs::read_to_string(root.join(DATAPACK_FILE))
            .ok()
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0);
        Ok(db)
    }

    /// Each team's strength, by team id: the mean of its starting eleven's
    /// [`pesdb::player_strength`]. The eleven are the assignments with the
    /// lowest squad order (INFERRED to be the starting lineup, see
    /// [`pesdb::Assignment::order`]). A team with fewer than eleven players
    /// in the database, or whose players are missing from it, is left out,
    /// so a caller treats it as unrated. The abilities are READ from the
    /// database; averaging them this way is CHOSEN, because the database
    /// stores no team rating.
    pub fn team_strengths(&self) -> BTreeMap<u32, u32> {
        let players: BTreeMap<u32, &pesdb::Player> =
            self.players.iter().map(|p| (p.id, p)).collect();
        let mut squads: BTreeMap<u32, Vec<&pesdb::Assignment>> = BTreeMap::new();
        for a in &self.assignments {
            squads.entry(a.team_id).or_default().push(a);
        }
        let mut out = BTreeMap::new();
        for (team, mut squad) in squads {
            squad.sort_by_key(|a| (a.order, a.number));
            let eleven: Vec<u32> = squad
                .iter()
                .take(11)
                .filter_map(|a| players.get(&a.player_id))
                .map(|p| pesdb::player_strength(&p.parameters))
                .collect();
            if eleven.len() == 11 {
                let sum: u32 = eleven.iter().sum();
                out.insert(team, (sum + 5) / 11);
            }
        }
        out
    }

    fn parse(at: &Path, files: &BTreeMap<&'static str, Vec<u8>>) -> Result<Self, GameDataError> {
        let fmt = |what: String| GameDataError::Format {
            path: at.to_path_buf(),
            what,
        };
        Ok(Self {
            players: pesdb::players(&files[PLAYER]).map_err(fmt)?,
            assignments: pesdb::assignments(&files[ASSIGNMENT]).map_err(fmt)?,
            teams: pesdb::teams(&files[TEAM]).map_err(fmt)?,
            coaches: pesdb::coaches(&files[COACH]).map_err(fmt)?,
            myclub_coaches: pesdb::myclub_coaches(&files[MYCLUB_COACH]).map_err(fmt)?,
            datapack: 0,
            sources: BTreeMap::new(),
        })
    }
}

/// The update packs in the order `DpFileList.bin` lists them, each with its
/// number; packs the list does not name follow in name order.
///
/// `DpFileList.bin` (READ by inspection): a u32 at `+0x04` counting entries,
/// then entries of 0x30 bytes from `+0x08`: u32 pack number (100, 200, ...),
/// u32 a version, the file name NUL-padded to 36 bytes, u32 a flag. A list
/// that does not read that way is ignored, and name order is used.
pub fn update_packs(download: &Path) -> Vec<(u32, PathBuf)> {
    let (mut out, rest) = update_packs_split(download);
    out.extend(rest);
    out
}

/// The update packs `DpFileList.bin` names, in its order, and nothing else.
/// A title that ships one pack per region (PES 2015's `dt80_100A`, `E`,
/// `J` and `U`) lists the one its install uses; reading the others would let
/// another region's copy of a file win. Without a readable list this is the
/// same as [`update_packs`].
pub fn listed_update_packs(download: &Path) -> Vec<(u32, PathBuf)> {
    let (listed, rest) = update_packs_split(download);
    if listed.is_empty() {
        rest
    } else {
        listed
    }
}

type Packs = Vec<(u32, PathBuf)>;

fn update_packs_split(download: &Path) -> (Packs, Packs) {
    let mut on_disk: Vec<PathBuf> = std::fs::read_dir(download)
        .map(|d| {
            d.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("dt80_") && n.ends_with(".cpk"))
                })
                .collect()
        })
        .unwrap_or_default();
    on_disk.sort();
    let listed = std::fs::read(download.join("DpFileList.bin"))
        .ok()
        .and_then(|b| parse_file_list(&b))
        .unwrap_or_default();
    let mut out = Vec::new();
    let mut rest = Vec::new();
    for (number, name) in listed {
        if let Some(i) = on_disk
            .iter()
            .position(|p| p.file_name().and_then(|n| n.to_str()) == Some(name.as_str()))
        {
            out.push((number, on_disk.remove(i)));
        }
    }
    for path in on_disk {
        let number = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix("dt80_"))
            .map(|n| {
                n.chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>()
            })
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        rest.push((number, path));
    }
    (out, rest)
}

pub fn parse_file_list(b: &[u8]) -> Option<Vec<(u32, String)>> {
    let count = u32::from_le_bytes(b.get(4..8)?.try_into().ok()?) as usize;
    if count > 1000 {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let e = b.get(8 + i * 0x30..8 + (i + 1) * 0x30)?;
        let number = u32::from_le_bytes(e[0..4].try_into().ok()?);
        let name = &e[8..8 + 36];
        let end = name.iter().position(|c| *c == 0).unwrap_or(36);
        let name = std::str::from_utf8(&name[..end]).ok()?.to_string();
        if !name.ends_with(".cpk") {
            return None;
        }
        out.push((number, name));
    }
    Some(out)
}
