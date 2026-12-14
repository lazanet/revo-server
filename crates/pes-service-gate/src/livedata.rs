//! The data files a PES 2021 client downloads before it will play.
//!
//! A client posts `CMD_GET_DLC_FILELIST` and is answered with a manifest: a
//! name, size, sha256 and url for each file it should hold. It then fetches
//! every url, showing "Downloading new data assets" while it does, and will not
//! enter an online mode until it has them.
//!
//! This serves whatever a deployment puts in a directory. Nothing here ships
//! any: the files are Konami's player and team data, and a server operator
//! supplies their own.
//!
//! # What the names mean
//!
//! Observed from the recorded session's manifest. A file whose name begins `LIVE` is
//! listed under `dlcfile_list` and one beginning `VARIATION` under
//! `variation_file_list`; the client fetches both lists the same way, and the
//! split is the server's own. Anything else is ignored rather than guessed at.

use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

/// Lowercase hex SHA-256, the digest the client computes over a downloaded
/// payload and compares with the manifest's `hash` (READ: the client's
/// `Sha256Impl` is selected by the flag its live-data download passes, and the
/// hex is built two digits per byte with no uppercase manipulator seen).
pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The `dlc_version` of a file that carries no embedded version.
///
/// The client takes `dlc_version` through `atoi` and installs an entry only
/// when the number is greater than the one it recorded at its last install
/// (READ), and a client that took Konami's own updates recorded a version in
/// the 200,000,000s (OBSERVED: `202108261`). A file whose own version is not
/// known is listed above any such number so it is always offered; the client
/// then fetches it again at every login, which is why [`embedded_version`]
/// comes first.
/// CHOSEN: 2,000,000,000 plus minutes since 2020-01-01 UTC of the newest
/// file, which grows with any newer file and stays inside `i32` for about 280
/// years. An empty set, or a clock before 2020, gives the base.
pub fn derive_version(newest_unix_secs: u64) -> u32 {
    const EPOCH_2020: u64 = 1_577_836_800;
    const BASE: u32 = 2_000_000_000;
    let minutes = newest_unix_secs.saturating_sub(EPOCH_2020) / 60;
    u32::try_from(minutes)
        .ok()
        .and_then(|m| m.checked_add(BASE))
        .unwrap_or(i32::MAX as u32)
        .min(i32::MAX as u32)
}

/// The version a package file carries inside itself.
///
/// OBSERVED in the seventeen files of one package as distributed: a CPK whose
/// first content sector (2048-byte aligned, at 4096 or 6144, or the last
/// sector of the file) starts with the version as NUL-terminated decimal text
/// in Konami's date form, `202108261` for 26 August 2021 release 1. A client
/// records exactly this number when it installs the file (OBSERVED: it then
/// reports `202108261` as its `livedata_version`, and a variation offered at
/// its own embedded version was not fetched again while the others were).
/// So a manifest entry listed at this number is downloaded only by a client
/// holding an older one. `None` when no sector starts that way.
pub fn embedded_version(bytes: &[u8]) -> Option<u32> {
    const SECTOR: usize = 2048;
    bytes.chunks(SECTOR).skip(1).find_map(|sector| {
        let digits = sector.iter().take_while(|b| b.is_ascii_digit()).count();
        if !(6..=10).contains(&digits) || sector.get(digits) != Some(&0) {
            return None;
        }
        std::str::from_utf8(&sector[..digits])
            .ok()?
            .parse::<u32>()
            .ok()
            .filter(|v| *v <= i32::MAX as u32)
    })
}

/// One file, as the manifest describes it and as the client will ask for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveDataFile {
    pub name: String,
    pub size: u64,
    /// Lowercase hex sha256, which is what a recorded session sends (observed).
    pub hash: String,
    /// See [`embedded_version`].
    pub embedded: Option<u32>,
}

impl LiveDataFile {
    /// Which of the manifest's two lists this belongs in.
    fn is_variation(&self) -> bool {
        self.name.starts_with("VARIATION")
    }
}

/// Everything a deployment offers, read once at start-up.
///
/// Read once rather than per request: hashing thirteen megabytes on every
/// client's boot would be work done to produce an answer that cannot change
/// while the process runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LiveDataSet {
    dir: Option<PathBuf>,
    files: Vec<LiveDataFile>,
    /// The operator's `dlc_version` for every entry, zero when unset.
    chosen: u32,
    /// The `dlc_version` of a file with no embedded version, see
    /// [`derive_version`].
    fallback: u32,
}

impl LiveDataSet {
    /// Scan a directory, hashing what is in it.
    ///
    /// A directory that does not exist is the same as an empty one: a
    /// deployment with no live data is a supported deployment, and the client
    /// is told there is nothing to download.
    pub fn from_dir(dir: impl AsRef<Path>) -> Self {
        Self::from_dir_versioned(dir, 0)
    }

    /// As [`Self::from_dir`], with the version an operator chose for every
    /// file. Zero lists each file at its embedded version, see
    /// [`embedded_version`] and [`Self::version_of`].
    pub fn from_dir_versioned(dir: impl AsRef<Path>, version: u32) -> Self {
        let dir = dir.as_ref().to_path_buf();
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Self::default();
        };
        let mut newest = 0u64;
        let mut files: Vec<LiveDataFile> = entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                // The client asks for these two families by name and ignores
                // anything else, so a stray file in the directory is not served.
                if !(name.starts_with("LIVE") || name.starts_with("VARIATION")) {
                    return None;
                }
                let bytes = std::fs::read(e.path()).ok()?;
                let modified = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs());
                newest = newest.max(modified);
                Some(LiveDataFile {
                    name,
                    size: bytes.len() as u64,
                    hash: sha256_hex(&bytes),
                    embedded: embedded_version(&bytes),
                })
            })
            .collect();
        // The client fetches them in the order given and a stable order makes
        // one boot comparable with the next.
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Self {
            dir: Some(dir),
            files,
            chosen: version,
            fallback: derive_version(newest),
        }
    }

    /// The `dlc_version` text a file's manifest entry carries: the operator's
    /// number when set, else the file's embedded version, else the fallback.
    pub fn version_of(&self, file: &LiveDataFile) -> String {
        if self.chosen != 0 {
            return self.chosen.to_string();
        }
        file.embedded.unwrap_or(self.fallback).max(1).to_string()
    }

    /// The versions the manifest lists, lowest and highest, for the log.
    pub fn version_range(&self) -> (String, String) {
        let mut all: Vec<u32> = self
            .files
            .iter()
            .filter_map(|f| self.version_of(f).parse().ok())
            .collect();
        all.sort_unstable();
        let text = |v: Option<&u32>| v.map_or_else(String::new, u32::to_string);
        (text(all.first()), text(all.last()))
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The files listed under `dlcfile_list`.
    pub fn dlc(&self) -> impl Iterator<Item = &LiveDataFile> {
        self.files.iter().filter(|f| !f.is_variation())
    }

    /// The files listed under `variation_file_list`.
    pub fn variations(&self) -> impl Iterator<Item = &LiveDataFile> {
        self.files.iter().filter(|f| f.is_variation())
    }

    /// The bytes of one file, by the name the client asks for.
    ///
    /// The name is matched against what was scanned rather than joined onto the
    /// directory, so a request cannot name a path at all.
    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        let dir = self.dir.as_ref()?;
        self.files.iter().find(|f| f.name == name)?;
        std::fs::read(dir.join(name)).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory of its own per test, named after the test, so two running
    /// together do not read each other's files.
    fn fixture(who: &str) -> (PathBuf, LiveDataSet) {
        let dir = std::env::temp_dir().join(format!("pes-livedata-{who}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        std::fs::write(dir.join("LIVE00000000"), b"live").unwrap();
        std::fs::write(dir.join("VARIATION0000000000"), b"variation").unwrap();
        std::fs::write(dir.join("notes.txt"), b"ignored").unwrap();
        let set = LiveDataSet::from_dir(&dir);
        (dir, set)
    }

    #[test]
    fn a_directory_is_split_into_the_two_lists_the_manifest_has() {
        let (dir, set) = fixture("split");
        assert_eq!(
            set.dlc().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["LIVE00000000"]
        );
        assert_eq!(
            set.variations()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            ["VARIATION0000000000"]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A file the client would never ask for is not served, and a request
    /// cannot name a path.
    #[test]
    fn nothing_outside_the_two_families_is_served() {
        let (dir, set) = fixture("families");
        assert!(set.read("notes.txt").is_none());
        assert!(set.read("../notes.txt").is_none());
        assert_eq!(set.read("LIVE00000000"), Some(b"live".to_vec()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_hash_is_the_sha256_a_live_server_sends() {
        let (dir, set) = fixture("hash");
        let live = set.dlc().next().expect("one dlc file");
        assert_eq!(live.size, 4);
        // sha256("live")
        assert_eq!(live.hash, format!("{:x}", Sha256::digest(b"live")),);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_digest_is_known_sha256_in_lowercase_hex() {
        // FIPS 180 test vector for "abc".
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn the_version_grows_with_the_newest_file_and_fits_atoi() {
        assert_eq!(derive_version(0), 2_000_000_000);
        assert_eq!(derive_version(1_577_836_800), 2_000_000_000);
        assert_eq!(derive_version(1_577_836_800 + 600), 2_000_000_010);
        assert!(derive_version(2_000_000_000) < derive_version(2_000_000_060));
        assert!(derive_version(u64::MAX) <= i32::MAX as u32);
    }

    fn version(set: &LiveDataSet, name: &str) -> String {
        let file = set
            .dlc()
            .chain(set.variations())
            .find(|f| f.name == name)
            .expect("listed");
        set.version_of(file)
    }

    #[test]
    fn a_chosen_version_wins_and_an_unset_one_follows_the_files() {
        let (dir, set) = fixture("version");
        assert!(version(&set, "LIVE00000000").parse::<u32>().unwrap() > 1);
        let chosen = LiveDataSet::from_dir_versioned(&dir, 42);
        assert_eq!(version(&chosen, "LIVE00000000"), "42");
        let live = dir.join("LIVE00000000");
        let f = std::fs::File::options().write(true).open(&live).unwrap();
        f.set_modified(
            std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_577_836_800 + 6000),
        )
        .unwrap();
        let g = std::fs::File::options()
            .write(true)
            .open(dir.join("VARIATION0000000000"))
            .unwrap();
        g.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_577_836_800))
            .unwrap();
        let set = LiveDataSet::from_dir(&dir);
        assert_eq!(version(&set, "LIVE00000000"), "2000000100");
        assert_eq!(version(&set, "VARIATION0000000000"), "2000000100");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The shape observed in a distributed package: a header sector, then a
    /// sector that starts with the version as NUL-terminated decimal.
    fn packaged(version: &[u8], header_sectors: usize) -> Vec<u8> {
        let mut bytes = b"CPK ".to_vec();
        bytes.resize(2048 * header_sectors, 0x9e);
        bytes.extend_from_slice(version);
        bytes.extend_from_slice(b"\0\0\0\0\0\0\0\0\0\0\x004324");
        bytes
    }

    #[test]
    fn a_file_s_own_version_is_read_from_the_start_of_a_sector() {
        assert_eq!(
            embedded_version(&packaged(b"202108261", 2)),
            Some(202108261)
        );
        assert_eq!(
            embedded_version(&packaged(b"202106171", 3)),
            Some(202106171)
        );
        // The header sector is never taken, whatever it starts with.
        assert_eq!(embedded_version(b"202108261\0"), None);
        assert_eq!(embedded_version(&packaged(b"20210826x", 2)), None);
        assert_eq!(embedded_version(&packaged(b"99999999999", 2)), None);
    }

    #[test]
    fn each_file_is_listed_at_its_own_version_unless_one_is_chosen() {
        let dir = std::env::temp_dir().join(format!("pes-livedata-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("LIVE00000000"), packaged(b"202108261", 2)).unwrap();
        std::fs::write(dir.join("VARIATION0300000000"), packaged(b"202106100", 2)).unwrap();
        let set = LiveDataSet::from_dir(&dir);
        assert_eq!(version(&set, "LIVE00000000"), "202108261");
        assert_eq!(version(&set, "VARIATION0300000000"), "202106100");
        assert_eq!(
            set.version_range(),
            ("202106100".to_string(), "202108261".to_string())
        );
        let chosen = LiveDataSet::from_dir_versioned(&dir, 7);
        assert_eq!(version(&chosen, "VARIATION0300000000"), "7");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_directory_is_a_deployment_with_no_live_data() {
        let set = LiveDataSet::from_dir("/nonexistent/livedata");
        assert!(set.is_empty());
        assert!(set.read("LIVE00000000").is_none());
    }
}
