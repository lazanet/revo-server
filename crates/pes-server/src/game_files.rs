//! The account panel's per-game downloads: one zip for each game this
//! deployment serves, holding at its root exactly the files that game needs
//! beside its executable: the `dinput8.dll` hook of the game's bitness,
//! `pes-dnshook.toml`, and a short `README.txt`.
//!
//! The `pes-dnshook.toml` is the same all-titles file for every game
//! (`crate::client_config::combined_dnshook_toml`): its `[[server]]` entries
//! are each scoped to their own game with `exe`, so the file works beside any
//! of this deployment's games. The DLL's bitness comes from the fixed lists
//! below.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use pes_proto::Title;
use zip::write::SimpleFileOptions;

use crate::config::Config;

/// The titles this project's hook redirects, grouped by which build of
/// `dinput8.dll` their process loads. **Observed**, from each title's own PE
/// header: PES5/WE9/WE9LE take a typed address (see [`DIRECT_IP_TITLES`]) and
/// are not listed here; the 32-bit DLL is still shipped for them because it
/// answers their CD key and redirects their connection test.
/// PES 2009's is **inferred**: no install of it has been read here, and every
/// PC PES of its era is a 32-bit executable.
const HOOKED_32BIT: &[Title] = &[
    Title::Pes6,
    Title::We2007,
    Title::Pes2008,
    Title::Pes2009,
    Title::Pes2010,
    Title::Pes2011,
    Title::Pes2012,
    Title::Pes2013,
    Title::Pes2014,
    Title::Pes2015,
    Title::Pes2016,
    Title::Pes2017,
];
const HOOKED_64BIT: &[Title] = &[
    Title::Pes2018,
    Title::Pes2019,
    Title::Pes2020,
    Title::Pes2021,
];

/// Titles that connect by a direct IP address typed into the game itself.
/// They load the 32-bit hook for the CD key registry answers and for the
/// redirect of their network connection test's STUN host and web host.
const DIRECT_IP_TITLES: &[Title] = &[Title::Pes5, Title::We9, Title::We9Le];

pub(crate) fn configured(config: &Config, title: Title) -> bool {
    config
        .titles
        .iter()
        .any(|t| Title::from_str(&t.title) == Some(title))
}

/// Every title this deployment serves that has a download, in release order,
/// for the account page's list of buttons.
pub fn downloadable_titles(config: &Config) -> Vec<Title> {
    Title::ALL
        .iter()
        .copied()
        .filter(|t| downloadable(*t) && configured(config, *t))
        .collect()
}

fn downloadable(title: Title) -> bool {
    HOOKED_32BIT.contains(&title)
        || HOOKED_64BIT.contains(&title)
        || DIRECT_IP_TITLES.contains(&title)
}

/// The file name of a game's executable as the README names it. The hook's
/// scoping name where there is one; PES5, WE9 and WE9 LE have none (they
/// redirect nothing), so theirs are **inferred** from Konami's naming.
fn exe_name(title: Title) -> &'static str {
    if let Some(name) = crate::client_config::exe_names(title).first() {
        return name;
    }
    match title {
        Title::Pes5 => "PES5.exe",
        Title::We9 => "WE9.exe",
        Title::We9Le => "WE9LE.exe",
        _ => "the game's .exe",
    }
}

/// What the zip needs for PES4, which has no server of its own and so is not a
/// [`Title`]: this account's seat address and the pairing service's address
/// (`crate::web_pes4`).
#[derive(Debug, Clone)]
pub struct Pes4Files {
    /// `http://<panel>/pes4/seat/<ticket>`.
    pub seat_url: String,
    /// The pairing service as players reach it.
    pub server: std::net::SocketAddr,
}

/// PES4's game port when its `settings.exe` has not changed it (READ,
/// `docs/pes4-network.md`); the hook's table has to agree with the game.
const PES4_GAME_PORT: u16 = 5739;

/// The `pes-dnshook.toml` for a PES4 folder: the registry answers the game
/// reads for itself (`tools/pes4/pes-dnshook.toml.example`, READ there) and a
/// `[pes4]` table that leaves role, code and pairing service to the player's
/// seat. `direct_ip` is what the joiner's Direct IP field is set to, which has
/// to be an IPv4 address; the pairing service's is as good as any, since the
/// hook answers for it.
pub fn pes4_dnshook_toml(files: &Pes4Files) -> String {
    let ip = match files.server.ip() {
        std::net::IpAddr::V4(ip) => ip.to_string(),
        std::net::IpAddr::V6(_) => "192.0.2.1".to_string(),
    };
    format!(
        "# pes-dnshook.toml for PES4, made by this server's account panel for one\n\
         # account. The seat below is that account's own: the hook reads the role,\n\
         # code and pairing service of the match you host or join on the panel's PES4\n\
         # page from it, so PES4.exe starts as usual. Download the game files again\n\
         # if you reset your seat.\n\
         \n\
         log = \"pes-dnshook.log\"\n\
         default = \"system\"\n\
         mode = \"watch\"\n\
         \n\
         [[registry]]\n\
         key = 'HKEY_LOCAL_MACHINE\\SOFTWARE\\KONAMI\\PES4'\n\
         [registry.values]\n\
         installdir = \"%GAME_DIR%\"\n\
         lang_e = 1\n\
         lang_f = 1\n\
         lang_g = 1\n\
         lang_i = 1\n\
         lang_s = 1\n\
         \n\
         [pes4]\n\
         seat = \"{seat}\"\n\
         game_port = {port}\n\
         direct_ip = \"{ip}\"\n",
        seat = files.seat_url,
        port = PES4_GAME_PORT,
    )
}
/// Build one game's zip: `dinput8.dll` of the game's bitness (left out, with
/// a README line saying so, when this deployment has no DLL configured for
/// that bitness, `Config::web`'s `hook_dll_x86`/`hook_dll_x64`), the
/// `pes-dnshook.toml`, and a README, all at the root. `steam_id_for_hook` and
/// `cd_keys` are the downloading account's own linked values, threaded
/// straight through to [`crate::client_config::combined_dnshook_toml`].
/// `None` when `title` has no download or this deployment does not serve it.
pub fn build_game_zip(
    config: &Config,
    title: Title,
    steam_id_for_hook: Option<u64>,
    steam_secret: Option<&str>,
    cd_keys: &[(String, String)],
) -> Option<std::io::Result<Vec<u8>>> {
    if !downloadable(title) || !configured(config, title) {
        return None;
    }
    let dll_path = if HOOKED_64BIT.contains(&title) {
        &config.web.hook_dll_x64
    } else {
        &config.web.hook_dll_x86
    };
    let dll = read_hook_dll(dll_path);
    let toml = crate::client_config::combined_dnshook_toml_signed(
        config,
        steam_id_for_hook,
        steam_secret,
        cd_keys,
    );
    let readme = game_readme(config, title, dll.is_some());
    Some(write_zip(&[
        ("dinput8.dll", dll.as_deref().map(|v| v.as_slice())),
        ("pes-dnshook.toml", Some(toml.as_bytes())),
        ("README.txt", Some(readme.as_bytes())),
    ]))
}

/// FL27's executable, a PES 2021 build (OBSERVED, docs/fl27-online.md).
pub const FL27_EXE: &str = "FL_2027.exe";

/// Whether this deployment offers the FL27 download: it serves PES 2021, which
/// FL27 logs into, and has `fl27-online.dll` configured.
pub fn fl27_offered(config: &Config) -> bool {
    configured(config, Title::Pes2021) && !config.web.fl27_dll.is_empty()
}

/// Build the FL27 zip: PES 2021's, with `fl27-online.dll` beside the 64-bit
/// hook and a `[[load]]` entry in `pes-dnshook.toml` that has the hook load it
/// into `FL_2027.exe` only. `fl27-online.dll` reports the toml's `steam_id`,
/// the account's linked one, in place of FL27's shared `SteamID=2027`, so the
/// player logs in as that account. `None` when [`fl27_offered`] is false.
pub fn build_fl27_zip(
    config: &Config,
    steam_id_for_hook: Option<u64>,
    steam_secret: Option<&str>,
    cd_keys: &[(String, String)],
) -> Option<std::io::Result<Vec<u8>>> {
    if !fl27_offered(config) {
        return None;
    }
    let hook = read_hook_dll(&config.web.hook_dll_x64);
    let fl27 = read_hook_dll(&config.web.fl27_dll);
    let mut toml = crate::client_config::combined_dnshook_toml_signed(
        config,
        steam_id_for_hook,
        steam_secret,
        cd_keys,
    );
    toml.push_str(&format!(
        "\n# FL27: the hook loads fl27-online.dll, which restores the online menu and\n\
         # reports the steam_id above to the game.\n\
         [[load]]\n\
         dll = \"fl27-online.dll\"\n\
         exe = [\"{FL27_EXE}\"]\n"
    ));
    let mut readme = format!(
        "FL27\n\n\
         Extract these files into the folder that holds {FL27_EXE}, then start the game.\n\
         Online is back in the main menu, where PES 2021 has it. The first start takes\n\
         longer while fl27-online.dll prepares its copies of the menu data.\n"
    );
    if hook.is_none() || fl27.is_none() {
        readme.push_str(
            "\nA DLL is missing from this zip: this server has not provided it. Ask the\n\
             server operator.\n",
        );
    }
    Some(write_zip(&[
        ("dinput8.dll", hook.as_deref().map(|v| v.as_slice())),
        ("fl27-online.dll", fl27.as_deref().map(|v| v.as_slice())),
        ("pes-dnshook.toml", Some(toml.as_bytes())),
        ("README.txt", Some(readme.as_bytes())),
    ]))
}

/// Build the PES4 zip: the 32-bit hook, this account's own seat in its
/// `pes-dnshook.toml`, and a README, all at the root.
pub fn build_pes4_zip(config: &Config, files: &Pes4Files) -> std::io::Result<Vec<u8>> {
    let dll = read_hook_dll(&config.web.hook_dll_x86);
    let toml = pes4_dnshook_toml(files);
    let readme = pes4_readme(files, dll.is_some());
    write_zip(&[
        ("dinput8.dll", dll.as_deref().map(|v| v.as_slice())),
        ("pes-dnshook.toml", Some(toml.as_bytes())),
        ("README.txt", Some(readme.as_bytes())),
    ])
}

fn write_zip(entries: &[(&str, Option<&[u8]>)]) -> std::io::Result<Vec<u8>> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            if let Some(bytes) = bytes {
                zip.start_file(*name, options)?;
                zip.write_all(bytes)?;
            }
        }
        zip.finish()?;
    }
    Ok(cursor.into_inner())
}

fn read_hook_dll(path: &str) -> Option<Arc<Vec<u8>>> {
    if path.trim().is_empty() {
        return None;
    }
    match HOOK_DLLS.read(Path::new(path)) {
        Ok(bytes) => Some(bytes),
        Err(e) => {
            tracing::warn!(path, error = %e, "configured hook DLL could not be read; the bundle ships without it");
            None
        }
    }
}

/// The hook DLLs, read once and kept, because every download ships them and
/// they are the bulk of the bundle.
static HOOK_DLLS: FileCache = FileCache::new();

/// Files kept in memory until their modification time or size changes, so an
/// operator who rebuilds a DLL in place has the next download ship the new
/// one without a restart.
struct FileCache {
    files: Mutex<Option<HashMap<PathBuf, Cached>>>,
}

struct Cached {
    modified: Option<SystemTime>,
    len: u64,
    bytes: Arc<Vec<u8>>,
}

impl FileCache {
    const fn new() -> Self {
        Self {
            files: Mutex::new(None),
        }
    }

    fn read(&self, path: &Path) -> std::io::Result<Arc<Vec<u8>>> {
        let meta = std::fs::metadata(path)?;
        let (modified, len) = (meta.modified().ok(), meta.len());
        let fresh = |c: &Cached| c.modified.is_some() && c.modified == modified && c.len == len;
        {
            let files = self.files.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(cached) = files
                .as_ref()
                .and_then(|f| f.get(path))
                .filter(|c| fresh(c))
            {
                return Ok(Arc::clone(&cached.bytes));
            }
        }
        // Read outside the lock: a slow disk should delay this download, not
        // every other one.
        let bytes = Arc::new(std::fs::read(path)?);
        let mut files = self.files.lock().unwrap_or_else(|p| p.into_inner());
        files.get_or_insert_with(HashMap::new).insert(
            path.to_path_buf(),
            Cached {
                modified,
                len,
                bytes: Arc::clone(&bytes),
            },
        );
        Ok(bytes)
    }
}

#[cfg(test)]
pub(crate) fn game_readme_for_test(config: &Config, title: Title) -> String {
    game_readme(config, title, true)
}

fn game_readme(config: &Config, title: Title, have_dll: bool) -> String {
    let mut out = format!(
        "{display}\n\n\
         Extract these files into the folder that holds {exe}, then start the game.\n",
        display = title.spec().display,
        exe = exe_name(title),
    );
    if !have_dll {
        out.push_str(
            "\ndinput8.dll is missing from this zip: this server has not provided it. Ask the\n\
             server operator.\n",
        );
    }
    if DIRECT_IP_TITLES.contains(&title) {
        // The address, never the name: the game's field takes digits.
        out.push_str(&format!(
            "\nIn the game's Direct IP screen, enter this server's address: {ip}\n\
             The files here supply the CD key you linked on the account page.\n",
            ip = config.advertise_ip,
        ));
    }
    out
}

fn pes4_readme(files: &Pes4Files, have_dll: bool) -> String {
    let mut out = String::from(
        "PES4\n\n\
         Extract these files into the folder that holds PES4.exe, then start the game.\n",
    );
    if !have_dll {
        out.push_str(
            "\ndinput8.dll is missing from this zip: this server has not provided it. Ask the\n\
             server operator.\n",
        );
    }
    out.push_str(&format!(
        "\nHost or join a match on the server's PES4 page, then play. The game finds your\n\
         match by itself and keeps following it, so you can leave and host or join\n\
         another without restarting. The joiner's Direct IP is filled in when the game\n\
         already has a settings.dat; if it does not show {ip}, type that address.\n\
         This pes-dnshook.toml carries your own seat. Download again if you reset it.\n",
        ip = files.server.ip(),
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn config(toml: &str) -> Config {
        let mut config = Config::from_toml(toml).expect("valid config");
        config.cd_keys = crate::config::shipped_cd_keys();
        config
    }

    fn entries(bytes: &[u8]) -> Vec<String> {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("a valid zip");
        let mut names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_string())
            .collect();
        names.sort();
        names
    }

    fn text(bytes: &[u8], name: &str) -> String {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut out = String::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        out
    }

    fn fake_dll(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> String {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn a_game_zip_holds_exactly_the_dll_the_toml_and_a_readme_at_its_root() {
        let dir = tempfile::tempdir().unwrap();
        let mut config =
            config("[[titles]]\ntitle = \"pes2013\"\n[[titles]]\ntitle = \"pes2021\"\n");
        config.web.hook_dll_x86 = fake_dll(&dir, "h32.dll", b"thirty-two");
        config.web.hook_dll_x64 = fake_dll(&dir, "h64.dll", b"sixty-four");

        let zip13 = build_game_zip(&config, Title::Pes2013, None, None, &[])
            .unwrap()
            .unwrap();
        assert_eq!(
            entries(&zip13),
            ["README.txt", "dinput8.dll", "pes-dnshook.toml"]
        );
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&zip13)).unwrap();
        let mut dll = Vec::new();
        archive
            .by_name("dinput8.dll")
            .unwrap()
            .read_to_end(&mut dll)
            .unwrap();
        assert_eq!(dll, b"thirty-two");
        let readme = text(&zip13, "README.txt");
        assert!(
            readme.contains(
                "Extract these files into the folder that holds pes2013.exe, then start the game."
            ),
            "{readme}"
        );
        assert!(!readme.contains("missing"), "{readme}");

        let zip21 = build_game_zip(&config, Title::Pes2021, None, None, &[])
            .unwrap()
            .unwrap();
        assert_eq!(
            entries(&zip21),
            ["README.txt", "dinput8.dll", "pes-dnshook.toml"]
        );
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&zip21)).unwrap();
        let mut dll = Vec::new();
        archive
            .by_name("dinput8.dll")
            .unwrap()
            .read_to_end(&mut dll)
            .unwrap();
        assert_eq!(dll, b"sixty-four");
        assert!(text(&zip21, "README.txt").contains("PES2021.exe"));
    }

    #[test]
    fn the_fl27_zip_adds_its_dll_and_loads_it_into_fl27_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = config("[[titles]]\ntitle = \"pes2021\"\n");
        config.web.hook_dll_x64 = fake_dll(&dir, "h64.dll", b"sixty-four");
        assert!(
            build_fl27_zip(&config, None, None, &[]).is_none(),
            "no DLL, no download"
        );
        config.web.fl27_dll = fake_dll(&dir, "fl27.dll", b"fl27");

        let bytes = build_fl27_zip(&config, Some(76561198000000042), Some("s"), &[])
            .unwrap()
            .unwrap();
        assert_eq!(
            entries(&bytes),
            [
                "README.txt",
                "dinput8.dll",
                "fl27-online.dll",
                "pes-dnshook.toml"
            ]
        );
        let toml: toml::Table = text(&bytes, "pes-dnshook.toml")
            .parse()
            .expect("valid toml");
        assert_eq!(toml["steam_id"].as_str(), Some("76561198000000042"));
        let loads = toml["load"].as_array().expect("a [[load]] entry");
        assert_eq!(loads.len(), 1);
        assert_eq!(loads[0]["dll"].as_str(), Some("fl27-online.dll"));
        assert_eq!(
            loads[0]["exe"].as_array().unwrap()[0].as_str(),
            Some(FL27_EXE)
        );
        // PES 2021's own redirect applies inside FL27 too.
        let fl27_server = toml["server"].as_array().unwrap().iter().any(|s| {
            s.get("exe")
                .and_then(|e| e.as_array())
                .is_some_and(|e| e.iter().any(|x| x.as_str() == Some(FL27_EXE)))
        });
        assert!(fl27_server, "a [[server]] entry is scoped to {FL27_EXE}");
        let readme = text(&bytes, "README.txt");
        assert!(
            readme.contains(FL27_EXE) && !readme.contains("missing"),
            "{readme}"
        );

        let plain = build_game_zip(&config, Title::Pes2021, None, None, &[])
            .unwrap()
            .unwrap();
        assert!(!text(&plain, "pes-dnshook.toml").contains("[[load]]"));
    }

    #[test]
    fn a_missing_dll_ships_the_rest_and_tells_the_player_to_ask_the_operator() {
        let config = config("[[titles]]\ntitle = \"pes2013\"\n");
        let bytes = build_game_zip(&config, Title::Pes2013, None, None, &[])
            .unwrap()
            .unwrap();
        assert_eq!(entries(&bytes), ["README.txt", "pes-dnshook.toml"]);
        assert!(text(&bytes, "README.txt").contains("Ask the\nserver operator"));
    }

    #[test]
    fn a_game_this_deployment_does_not_serve_has_no_download() {
        let config = config("[[titles]]\ntitle = \"pes2013\"\n");
        assert!(build_game_zip(&config, Title::Pes2021, None, None, &[]).is_none());
        assert_eq!(downloadable_titles(&config), [Title::Pes2013]);
    }

    /// A direct-IP title redirects nothing, but its zip carries the hook and
    /// toml that answer the CD key, and the README gives the address.
    #[test]
    fn a_direct_ip_title_gets_its_cd_key_and_the_address_to_type() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = config("[[titles]]\ntitle = \"pes5\"\n");
        config.web.hook_dll_x86 = fake_dll(&dir, "h32.dll", b"x");
        let keys = [("pes5".to_string(), "ZZZZZ99999ZZZZZ99999".to_string())];
        let bytes = build_game_zip(&config, Title::Pes5, None, None, &keys)
            .unwrap()
            .unwrap();
        assert_eq!(
            entries(&bytes),
            ["README.txt", "dinput8.dll", "pes-dnshook.toml"]
        );
        assert!(text(&bytes, "pes-dnshook.toml").contains("ZZZZZ99999ZZZZZ99999"));
        let readme = text(&bytes, "README.txt");
        assert!(
            readme.contains("PES5.exe") && readme.contains("Direct IP"),
            "{readme}"
        );
        assert!(
            ![
                concat!("Pro", "ton"),
                concat!("WI", "NE"),
                concat!("Wi", "ne"),
                "prefix"
            ]
            .iter()
            .any(|w| readme.contains(w)),
            "{readme}"
        );
    }

    #[test]
    fn the_downloads_follow_the_configured_titles() {
        assert!(downloadable_titles(&Config {
            titles: Vec::new(),
            ..Config::default()
        })
        .is_empty());
        for t in ["pes5", "pes2010", "pes2011", "pes2012"] {
            let c = config(&format!("[[titles]]\ntitle = \"{t}\"\n"));
            assert_eq!(downloadable_titles(&c).len(), 1, "{t}");
        }
        assert!(!downloadable_titles(&Config::default()).is_empty());
    }

    /// Served from memory while the file is unchanged, and read again once
    /// its modification time moves.
    #[test]
    fn a_cached_dll_is_reused_until_the_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hook.dll");
        std::fs::write(&path, b"first").unwrap();
        let cache = FileCache::new();
        let a = cache.read(&path).unwrap();
        let b = cache.read(&path).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "the second read came from memory");

        std::fs::write(&path, b"secnd").unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert_eq!(cache.read(&path).unwrap().as_slice(), b"secnd");

        std::fs::remove_file(&path).unwrap();
        assert!(
            cache.read(&path).is_err(),
            "a file that is gone is not served from memory"
        );
    }

    #[test]
    fn the_pes4_zip_carries_the_accounts_seat_at_its_root() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = config("[[titles]]\ntitle = \"pes2013\"\n");
        config.web.hook_dll_x86 = fake_dll(&dir, "h32.dll", b"fake dll bytes");
        let files = Pes4Files {
            seat_url: "http://203.0.113.7:8080/pes4/seat/0123456789abcdef".into(),
            server: "203.0.113.7:15739".parse().unwrap(),
        };
        let bytes = build_pes4_zip(&config, &files).expect("builds");
        assert_eq!(
            entries(&bytes),
            ["README.txt", "dinput8.dll", "pes-dnshook.toml"]
        );
        let toml = text(&bytes, "pes-dnshook.toml");
        assert!(
            toml.contains("seat = \"http://203.0.113.7:8080/pes4/seat/0123456789abcdef\""),
            "{toml}"
        );
        assert!(
            toml.contains("game_port = 5739") && toml.contains("direct_ip = \"203.0.113.7\""),
            "{toml}"
        );
        assert!(
            toml.contains("installdir = \"%GAME_DIR%\"") && toml.contains("KONAMI\\PES4"),
            "{toml}"
        );
        assert!(
            !toml.contains("role =") && !toml.contains("code ="),
            "the seat supplies those: {toml}"
        );
        assert!(text(&bytes, "README.txt").contains("PES4.exe"));
    }

    /// The generated file is what the hook parses: a key that drifted from the
    /// hook's would fail here.
    #[test]
    fn the_pes4_toml_uses_only_keys_the_hook_knows() {
        let files = Pes4Files {
            seat_url: "http://panel.example/pes4/seat/ab".into(),
            server: "203.0.113.7:15739".parse().unwrap(),
        };
        let toml: toml::Table = pes4_dnshook_toml(&files).parse().expect("valid toml");
        let pes4 = toml["pes4"].as_table().unwrap();
        let mut keys: Vec<&str> = pes4.keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["direct_ip", "game_port", "seat"]);
    }
}
