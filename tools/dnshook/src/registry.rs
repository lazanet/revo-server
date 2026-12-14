//! Registry keys answered from the config instead of the machine.
//!
//! Some titles keep what the server checks in the registry: PES6 reads its
//! serial from there, and the installer that writes it needs administrator
//! rights. A key configured here is an overlay: its configured values win, and
//! every other value the machine has under the same key shows through, read
//! once when the game first opens it. Writes are kept in memory for the life
//! of the process and never reach the real registry. With no real key at all
//! the config alone answers, which makes an install portable and means no
//! administrator account is needed to set one up.
//!
//! What is virtual is exactly the configured keys, anything created under them,
//! and the keys above them where the real registry has none. An ancestor that
//! does exist on the machine is left real, so configuring
//! `HKLM\SOFTWARE\KONAMI\PES6` does not hide the rest of `HKLM\SOFTWARE`.
//!
//! This part is portable and tested on the build host; the hooks that consult
//! it are in `registry_hooks.rs`.

use std::collections::BTreeMap;

/// A value's data, with the type Win32 reports for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegValue {
    Sz(String),
    Dword(u32),
    Binary(Vec<u8>),
}

pub const REG_SZ: u32 = 1;
pub const REG_BINARY: u32 = 3;
pub const REG_DWORD: u32 = 4;

impl RegValue {
    pub fn kind(&self) -> u32 {
        match self {
            RegValue::Sz(_) => REG_SZ,
            RegValue::Dword(_) => REG_DWORD,
            RegValue::Binary(_) => REG_BINARY,
        }
    }

    /// The bytes an `A` function returns. A string is NUL-terminated and
    /// counted with its terminator, as `RegQueryValueExA` counts it. Characters
    /// outside ASCII become `?`, because the ANSI code page of the player's
    /// machine is not knowable here.
    pub fn bytes_a(&self) -> Vec<u8> {
        match self {
            RegValue::Sz(s) => {
                let mut out: Vec<u8> = s
                    .chars()
                    .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
                    .collect();
                out.push(0);
                out
            }
            RegValue::Dword(v) => v.to_le_bytes().to_vec(),
            RegValue::Binary(b) => b.clone(),
        }
    }

    /// The bytes a `W` function returns: UTF-16LE, terminator included.
    pub fn bytes_w(&self) -> Vec<u8> {
        match self {
            RegValue::Sz(s) => s
                .encode_utf16()
                .chain(std::iter::once(0))
                .flat_map(u16::to_le_bytes)
                .collect(),
            other => other.bytes_a(),
        }
    }

    /// A value as a set function was handed it. A string's trailing NULs are
    /// dropped, since callers disagree on whether to count the terminator.
    pub fn from_bytes(kind: u32, data: &[u8], wide: bool) -> RegValue {
        match kind {
            REG_SZ | 2 /* REG_EXPAND_SZ */ => {
                let s = if wide {
                    let units: Vec<u16> =
                        data.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    String::from_utf16_lossy(&units)
                } else {
                    data.iter().map(|&b| b as char).collect()
                };
                RegValue::Sz(s.trim_end_matches('\0').to_string())
            }
            REG_DWORD if data.len() >= 4 => {
                RegValue::Dword(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
            }
            _ => RegValue::Binary(data.to_vec()),
        }
    }

    fn from_toml(value: &toml::Value) -> Result<RegValue, String> {
        match value {
            toml::Value::String(s) => Ok(RegValue::Sz(s.clone())),
            toml::Value::Integer(n) => u32::try_from(*n)
                .map(RegValue::Dword)
                .map_err(|_| format!("{n} does not fit a DWORD (0 to 4294967295)")),
            toml::Value::Array(items) => items
                .iter()
                .map(|i| match i {
                    toml::Value::Integer(n) if (0..=255).contains(n) => Ok(*n as u8),
                    other => Err(format!("{other} is not a byte (0 to 255)")),
                })
                .collect::<Result<Vec<u8>, String>>()
                .map(RegValue::Binary),
            other => Err(format!(
                "{other} is not a string, an integer, or an array of bytes"
            )),
        }
    }
}

/// Where a path stands relative to the configured keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// A configured key, or one created under a configured key. Virtual.
    Virtual,
    /// A key above a configured one. Virtual only where the machine has none.
    Ancestor,
    /// Nothing to do with the configuration. Real.
    Unrelated,
}

#[derive(Debug, Clone, Default)]
struct Key {
    /// Lowercased value name to the name as configured and its data. The empty
    /// name is the key's default value.
    values: BTreeMap<String, (String, RegValue)>,
    /// Values answered only where the machine's own key has none, merged in
    /// when the real key is read (see [`VirtualRegistry::import`]).
    defaults: BTreeMap<String, (String, RegValue)>,
}

#[derive(Debug, Clone, Default)]
pub struct VirtualRegistry {
    /// Normalized path to key. Only virtual keys are here, never ancestors.
    keys: BTreeMap<String, Key>,
    /// The configured roots, which are what ancestors are measured against.
    configured: Vec<String>,
    /// Virtual paths whose real values have been read in already, so the
    /// real key is consulted once and later writes in memory are not undone.
    imported: std::collections::BTreeSet<String>,
}

impl VirtualRegistry {
    pub fn from_config(keys: &[(String, toml::Table)]) -> Result<Self, String> {
        let mut reg = VirtualRegistry::default();
        for (path, values) in keys {
            let normalized = normalize_key(path)?;
            let key = reg.keys.entry(normalized.clone()).or_default();
            for (name, value) in values {
                let data = RegValue::from_toml(value)
                    .map_err(|e| format!("in `{path}`, value `{name}`: {e}"))?;
                key.values
                    .insert(name.to_ascii_lowercase(), (name.clone(), data));
            }
            if !reg.configured.contains(&normalized) {
                reg.configured.push(normalized);
            }
        }
        Ok(reg)
    }

    /// Values for `path` that apply only where the machine's own key lacks
    /// them, so a real install's `version` or language setting shows through
    /// and a portable copy still gets something to read.
    pub fn add_defaults(&mut self, path: &str, defaults: &toml::Table) -> Result<(), String> {
        let normalized = normalize_key(path)?;
        let key = self.keys.entry(normalized.clone()).or_default();
        for (name, value) in defaults {
            let data = RegValue::from_toml(value)
                .map_err(|e| format!("in `{path}`, default `{name}`: {e}"))?;
            key.defaults
                .insert(name.to_ascii_lowercase(), (name.clone(), data));
        }
        if !self.configured.contains(&normalized) {
            self.configured.push(normalized);
        }
        Ok(())
    }

    /// Replace `%GAME_DIR%` and `%GAME_DRIVE%` in every string value with the
    /// folder the game runs from (with its trailing backslash, the form the
    /// installers write) and that folder's drive (`E:`). This is what lets a
    /// generated config answer `installdir` for whatever folder it was
    /// copied into, so a game needs no installer run on that machine.
    pub fn expand_placeholders(&mut self, game_dir: &str) {
        let dir = format!("{}\\", game_dir.trim_end_matches(['\\', '/']));
        let drive: String = dir.chars().take(2).collect();
        for key in self.keys.values_mut() {
            for (_, value) in key.values.values_mut().chain(key.defaults.values_mut()) {
                if let RegValue::Sz(s) = value {
                    if s.contains('%') {
                        *s = s
                            .replace("%GAME_DIR%", &dir)
                            .replace("%GAME_DRIVE%", &drive);
                    }
                }
            }
        }
    }

    /// Whether `path` is virtual and its real values have not been read in yet.
    pub fn needs_import(&self, path: &str) -> bool {
        self.standing(path) == Standing::Virtual && !self.imported.contains(path)
    }

    /// Lay the machine's own values for `path` under the configured ones,
    /// each added unless the config already names it, then the configured
    /// defaults under both. `real` is `None`
    /// when the machine has no such key. Returns whether the key now exists.
    pub fn import(&mut self, path: &str, real: Option<Vec<(String, RegValue)>>) -> bool {
        self.imported.insert(path.to_string());
        if let Some(values) = real {
            if self.create(path) {
                let key = self.keys.get_mut(path).expect("just created");
                for (name, value) in values {
                    key.values
                        .entry(name.to_ascii_lowercase())
                        .or_insert((name, value));
                }
            }
        }
        if let Some(key) = self.keys.get_mut(path) {
            let defaults = std::mem::take(&mut key.defaults);
            for (lower, entry) in defaults {
                key.values.entry(lower).or_insert(entry);
            }
        }
        self.exists(path)
    }

    pub fn is_empty(&self) -> bool {
        self.configured.is_empty()
    }

    pub fn standing(&self, path: &str) -> Standing {
        // Anything under a configured key is virtual whether or not it exists.
        // The hooks read a real key of the same path in once (see
        // [`Self::import`]); one missing from both is answered "not found".
        if self.configured.iter().any(|c| is_under(path, c)) {
            return Standing::Virtual;
        }
        if self.configured.iter().any(|c| is_under(c, path)) {
            return Standing::Ancestor;
        }
        Standing::Unrelated
    }

    /// Whether a virtual key exists (was configured or created).
    pub fn exists(&self, path: &str) -> bool {
        self.keys.contains_key(path)
    }

    /// Create a key under a configured one. False for anything else, because a
    /// key outside the configuration is not this overlay's to make.
    pub fn create(&mut self, path: &str) -> bool {
        if self.keys.contains_key(path) {
            return true;
        }
        if self.configured.iter().any(|c| is_under(path, c)) {
            self.keys.insert(path.to_string(), Key::default());
            return true;
        }
        false
    }

    pub fn value(&self, path: &str, name: &str) -> Option<&RegValue> {
        self.keys
            .get(path)?
            .values
            .get(&name.to_ascii_lowercase())
            .map(|(_, v)| v)
    }

    pub fn set(&mut self, path: &str, name: &str, value: RegValue) -> bool {
        match self.keys.get_mut(path) {
            Some(key) => {
                key.values
                    .insert(name.to_ascii_lowercase(), (name.to_string(), value));
                true
            }
            None => false,
        }
    }

    pub fn delete(&mut self, path: &str, name: &str) -> bool {
        self.keys
            .get_mut(path)
            .is_some_and(|k| k.values.remove(&name.to_ascii_lowercase()).is_some())
    }

    /// Values in a stable order, as `(name, data)`, for enumeration.
    pub fn values(&self, path: &str) -> Vec<(&str, &RegValue)> {
        self.keys
            .get(path)
            .map(|k| k.values.values().map(|(n, v)| (n.as_str(), v)).collect())
            .unwrap_or_default()
    }

    /// Names of the immediate children of a key, virtual or ancestor.
    pub fn subkeys(&self, path: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for key in self.keys.keys().chain(self.configured.iter()) {
            if let Some(rest) = key.strip_prefix(path).and_then(|r| r.strip_prefix('\\')) {
                let child = rest.split('\\').next().unwrap_or(rest).to_string();
                if !child.is_empty() && !out.contains(&child) {
                    out.push(child);
                }
            }
        }
        out
    }
}

/// `a` is `b` or somewhere below it.
fn is_under(a: &str, b: &str) -> bool {
    a == b || (a.len() > b.len() && a.starts_with(b) && a.as_bytes()[b.len()] == b'\\')
}

/// The canonical spelling of a root, or `None` for something that is not one.
pub fn root_name(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_lowercase().as_str() {
        "hklm" | "hkey_local_machine" => "hklm",
        "hkcu" | "hkey_current_user" => "hkcu",
        "hkcr" | "hkey_classes_root" => "hkcr",
        "hku" | "hkey_users" => "hku",
        "hkcc" | "hkey_current_config" => "hkcc",
        _ => return None,
    })
}

/// The root a predefined `HKEY` value stands for.
///
/// Predefined keys are small constants with the top bit set, and on 64-bit they
/// arrive sign-extended, so only the low 32 bits identify them.
pub fn predefined_root(handle: usize) -> Option<&'static str> {
    let high = (handle as u64) >> 32;
    if high != 0 && high != 0xffff_ffff {
        return None;
    }
    Some(match handle as u32 {
        0x8000_0000 => "hkcr",
        0x8000_0001 => "hkcu",
        0x8000_0002 => "hklm",
        0x8000_0003 => "hku",
        0x8000_0005 => "hkcc",
        _ => return None,
    })
}

/// Normalize a full key path from the config: a root, then the subkey.
/// The predefined handle for a normalized root name, the inverse of
/// [`predefined_root`].
pub fn root_handle(root: &str) -> Option<usize> {
    Some(match root {
        "hkcr" => 0x8000_0000,
        "hkcu" => 0x8000_0001,
        "hklm" => 0x8000_0002,
        "hku" => 0x8000_0003,
        "hkcc" => 0x8000_0005,
        _ => return None,
    })
}

pub fn normalize_key(path: &str) -> Result<String, String> {
    let mut parts = path.split(['\\', '/']).filter(|p| !p.is_empty());
    let root = parts
        .next()
        .ok_or_else(|| "an empty key path".to_string())?;
    let root = root_name(root).ok_or_else(|| {
        format!("`{path}` does not start with a root such as HKLM or HKEY_CURRENT_USER")
    })?;
    Ok(join(root, &parts.collect::<Vec<_>>().join("\\")))
}

/// Append a subkey to a normalized path.
///
/// Lowercased, since registry names are case-insensitive. `Wow6432Node` is
/// dropped: a 32-bit game on 64-bit Windows names the key without it and the
/// system redirects, so a config written either way must mean the same key.
pub fn join(base: &str, subkey: &str) -> String {
    let mut out = base.to_string();
    for part in subkey.split(['\\', '/']).filter(|p| !p.is_empty()) {
        let part = part.to_ascii_lowercase();
        if part == "wow6432node" {
            continue;
        }
        out.push('\\');
        out.push_str(&part);
    }
    out
}

/// Copy a value's bytes out the way `RegQueryValueEx` does.
///
/// With no buffer, only the size is reported. With one too small, the size is
/// reported and nothing is copied, which is `ERROR_MORE_DATA`.
pub fn copy_out(data: &[u8], buffer: Option<&mut [u8]>) -> (u32, usize) {
    const ERROR_SUCCESS: u32 = 0;
    const ERROR_MORE_DATA: u32 = 234;
    match buffer {
        None => (ERROR_SUCCESS, data.len()),
        Some(buf) if buf.len() < data.len() => (ERROR_MORE_DATA, data.len()),
        Some(buf) => {
            buf[..data.len()].copy_from_slice(data);
            (ERROR_SUCCESS, data.len())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry(text: &str) -> VirtualRegistry {
        #[derive(serde::Deserialize)]
        struct Raw {
            registry: Vec<RawKey>,
        }
        #[derive(serde::Deserialize)]
        struct RawKey {
            key: String,
            #[serde(default)]
            values: toml::Table,
        }
        let raw: Raw = toml::from_str(text).unwrap();
        let keys: Vec<(String, toml::Table)> = raw
            .registry
            .into_iter()
            .map(|k| (k.key, k.values))
            .collect();
        VirtualRegistry::from_config(&keys).unwrap()
    }

    const PES6: &str = r#"
        [[registry]]
        key = 'HKEY_LOCAL_MACHINE\SOFTWARE\KONAMI\PES6'
        [registry.values]
        code = "ABCD1234EFGH5678IJKL"
        version = 256
        blob = [1, 2, 255]
    "#;

    #[test]
    fn real_values_show_through_and_configured_ones_win() {
        let mut r = registry("[[registry]]\nkey = 'HKLM\\SOFTWARE\\KONAMIPES6\\PES6'\n[registry.values]\ncode = \"MINE\"\n");
        let key = normalize_key(r"HKLM\SOFTWARE\KONAMIPES6\PES6").unwrap();
        assert!(r.needs_import(&key));
        let real = vec![
            ("Code".to_string(), RegValue::Sz("THEIRS".into())),
            ("installdir".to_string(), RegValue::Sz(r"C:\PES6\".into())),
        ];
        assert!(r.import(&key, Some(real)));
        assert!(!r.needs_import(&key));
        assert_eq!(r.value(&key, "code"), Some(&RegValue::Sz("MINE".into())));
        assert_eq!(
            r.value(&key, "installdir"),
            Some(&RegValue::Sz(r"C:\PES6\".into()))
        );
        // A subkey the config never named exists only if the machine has it.
        let sub = format!("{key}\\extra");
        assert!(!r.import(&sub, None));
        assert!(r.import(&format!("{key}\\other"), Some(Vec::new())));
    }

    #[test]
    fn defaults_fill_in_only_what_the_machine_lacks() {
        let mut r = registry("[[registry]]\nkey = 'HKLM\\SOFTWARE\\KONAMI\\PES2013'\n[registry.values]\ncode = \"MINE\"\n");
        let mut defaults = toml::Table::new();
        defaults.insert("version".into(), toml::Value::String("1.00.0000".into()));
        defaults.insert("lang_e".into(), toml::Value::Integer(1));
        r.add_defaults(r"HKLM\SOFTWARE\KONAMI\PES2013", &defaults)
            .unwrap();
        let key = normalize_key(r"HKLM\SOFTWARE\KONAMI\PES2013").unwrap();
        r.import(
            &key,
            Some(vec![("version".into(), RegValue::Sz("1.04.0000".into()))]),
        );
        assert_eq!(
            r.value(&key, "version"),
            Some(&RegValue::Sz("1.04.0000".into())),
            "the machine's own wins"
        );
        assert_eq!(
            r.value(&key, "lang_e"),
            Some(&RegValue::Dword(1)),
            "a missing one is filled in"
        );
        assert_eq!(r.value(&key, "code"), Some(&RegValue::Sz("MINE".into())));

        let mut portable = registry("[[registry]]\nkey = 'HKLM\\SOFTWARE\\KONAMI\\PES2009'\n");
        portable
            .add_defaults(r"HKLM\SOFTWARE\KONAMI\PES2009", &defaults)
            .unwrap();
        let key = normalize_key(r"HKLM\SOFTWARE\KONAMI\PES2009").unwrap();
        assert!(portable.import(&key, None));
        assert_eq!(
            portable.value(&key, "version"),
            Some(&RegValue::Sz("1.00.0000".into()))
        );
    }

    #[test]
    fn game_dir_placeholders_expand_to_the_folder_and_its_drive() {
        let mut r = registry(
            "[[registry]]\nkey = 'HKLM\\SOFTWARE\\KONAMIWE9'\n[registry.values]\n\
             installdir = \"%GAME_DIR%\"\ninstallfrom = \"%GAME_DRIVE%\"\ncode = \"ABC\"\n",
        );
        r.expand_placeholders(r"E:\Games\WE9");
        let key = normalize_key(r"HKLM\SOFTWARE\KONAMIWE9").unwrap();
        assert_eq!(
            r.value(&key, "installdir"),
            Some(&RegValue::Sz(r"E:\Games\WE9\".into()))
        );
        assert_eq!(
            r.value(&key, "installfrom"),
            Some(&RegValue::Sz("E:".into()))
        );
        assert_eq!(r.value(&key, "code"), Some(&RegValue::Sz("ABC".into())));
    }

    #[test]
    fn a_configured_key_answers_its_values_by_any_spelling() {
        let r = registry(PES6);
        let path = normalize_key(r"hklm\Software\Wow6432Node\Konami\PES6").unwrap();
        assert_eq!(r.standing(&path), Standing::Virtual);
        assert_eq!(
            r.value(&path, "CODE"),
            Some(&RegValue::Sz("ABCD1234EFGH5678IJKL".into()))
        );
        assert_eq!(r.value(&path, "version"), Some(&RegValue::Dword(256)));
        assert_eq!(
            r.value(&path, "blob"),
            Some(&RegValue::Binary(vec![1, 2, 255]))
        );
        assert_eq!(r.value(&path, "missing"), None);
    }

    #[test]
    fn keys_above_a_configured_one_are_ancestors_and_the_rest_is_real() {
        let r = registry(PES6);
        assert_eq!(
            r.standing(&normalize_key(r"HKLM\SOFTWARE\KONAMI").unwrap()),
            Standing::Ancestor
        );
        assert_eq!(
            r.standing(&normalize_key(r"HKLM\SOFTWARE").unwrap()),
            Standing::Ancestor
        );
        assert_eq!(
            r.standing(&normalize_key(r"HKLM\SOFTWARE\Microsoft").unwrap()),
            Standing::Unrelated
        );
        assert_eq!(
            r.standing(&normalize_key(r"HKCU\SOFTWARE\KONAMI\PES6").unwrap()),
            Standing::Unrelated
        );
        // A sibling whose name merely starts the same is not below the key.
        assert_eq!(
            r.standing(&normalize_key(r"HKLM\SOFTWARE\KONAMI\PES66").unwrap()),
            Standing::Unrelated
        );
    }

    #[test]
    fn a_relative_open_composes_to_the_same_path() {
        let base = normalize_key(r"HKLM\SOFTWARE").unwrap();
        assert_eq!(
            join(&base, r"KONAMI\PES6"),
            normalize_key(r"HKLM\SOFTWARE\KONAMI\PES6").unwrap()
        );
        assert_eq!(join(&base, ""), base);
    }

    #[test]
    fn writes_stay_in_memory_and_only_under_configured_keys() {
        let mut r = registry(PES6);
        let key = normalize_key(r"HKLM\SOFTWARE\KONAMI\PES6").unwrap();
        assert!(r.set(&key, "Name", RegValue::Sz("x".into())));
        assert_eq!(r.value(&key, "name"), Some(&RegValue::Sz("x".into())));
        assert!(r.delete(&key, "NAME"));
        assert_eq!(r.value(&key, "name"), None);

        let child = join(&key, "Options");
        assert_eq!(r.standing(&child), Standing::Virtual);
        assert!(!r.exists(&child));
        assert!(r.create(&child));
        assert!(r.exists(&child));
        assert!(!r.create(&normalize_key(r"HKLM\SOFTWARE\Other").unwrap()));
        assert_eq!(r.subkeys(&key), vec!["options".to_string()]);
        assert_eq!(
            r.subkeys(&normalize_key(r"HKLM\SOFTWARE").unwrap()),
            vec!["konami".to_string()]
        );
    }

    #[test]
    fn predefined_handles_are_recognised_sign_extended_or_not() {
        assert_eq!(predefined_root(0x8000_0002), Some("hklm"));
        assert_eq!(
            predefined_root(0xffff_ffff_8000_0001u64 as usize),
            Some("hkcu")
        );
        assert_eq!(predefined_root(0x1234), None);
    }

    #[test]
    fn strings_are_encoded_with_their_terminator_in_both_widths() {
        let v = RegValue::Sz("AB".into());
        assert_eq!(v.bytes_a(), b"AB\0");
        assert_eq!(v.bytes_w(), vec![b'A', 0, b'B', 0, 0, 0]);
        assert_eq!(RegValue::Sz("é".into()).bytes_a(), b"?\0");
        assert_eq!(RegValue::Dword(0x0102_0304).bytes_w(), vec![4, 3, 2, 1]);
        assert_eq!(RegValue::from_bytes(REG_SZ, &v.bytes_w(), true), v);
        assert_eq!(RegValue::from_bytes(REG_SZ, b"AB\0", false), v);
        assert_eq!(
            RegValue::from_bytes(REG_DWORD, &[4, 3, 2, 1], false),
            RegValue::Dword(0x0102_0304)
        );
    }

    #[test]
    fn copying_out_reports_the_size_and_refuses_a_short_buffer() {
        let data = b"AB\0";
        assert_eq!(copy_out(data, None), (0, 3));
        let mut small = [0u8; 2];
        assert_eq!(copy_out(data, Some(&mut small)), (234, 3));
        let mut big = [0xffu8; 8];
        assert_eq!(copy_out(data, Some(&mut big)), (0, 3));
        assert_eq!(&big[..3], data);
    }

    /// The machine's own key holds a different `code` (a value typed into an
    /// earlier form, say); the configured one is what every read must see.
    #[test]
    fn a_configured_value_wins_over_a_different_one_in_the_machines_key() {
        let mut r = registry(PES6);
        let key = normalize_key(r"HKLM\SOFTWARE\KONAMI\PES6").unwrap();
        let machine = vec![
            (
                "Code".to_string(),
                RegValue::Sz("5555-5555-5555-5555-LXM2".into()),
            ),
            ("Other".to_string(), RegValue::Sz("kept".into())),
        ];
        assert!(r.import(&key, Some(machine)));
        assert_eq!(
            r.value(&key, "code"),
            Some(&RegValue::Sz("ABCD1234EFGH5678IJKL".into()))
        );
        // Values the config does not name still show through.
        assert_eq!(r.value(&key, "other"), Some(&RegValue::Sz("kept".into())));
        // The name the machine spelled differently is not a second entry.
        let codes = r
            .values(&key)
            .into_iter()
            .filter(|(n, _)| n.eq_ignore_ascii_case("code"))
            .count();
        assert_eq!(codes, 1);
    }

    #[test]
    fn a_configured_value_beats_a_machine_value_of_another_type() {
        let mut r = registry(PES6);
        let key = normalize_key(r"HKLM\SOFTWARE\KONAMI\PES6").unwrap();
        r.import(
            &key,
            Some(vec![("version".into(), RegValue::Sz("9.9".into()))]),
        );
        assert_eq!(r.value(&key, "version"), Some(&RegValue::Dword(256)));
    }

    #[test]
    fn a_bad_value_or_root_is_rejected_with_its_name() {
        let bad_value = vec![(
            r"HKLM\SOFTWARE\X".to_string(),
            toml::from_str::<toml::Table>("v = -1").unwrap(),
        )];
        let err = VirtualRegistry::from_config(&bad_value).unwrap_err();
        assert!(err.contains("`v`"), "{err}");
        let bad_root = vec![(r"SOFTWARE\X".to_string(), toml::Table::new())];
        assert!(VirtualRegistry::from_config(&bad_root)
            .unwrap_err()
            .contains("root"));
    }
}
