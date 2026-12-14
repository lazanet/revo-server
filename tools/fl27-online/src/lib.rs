//! Restores PES 2021's online modes in FL27, for RevoServer.
//!
//! FL27 keeps PES 2021's online code and menus and turns them off in its data
//! (see `patches`). This DLL puts the routes and the menu names back as the
//! game reads its own files: when the game opens one of the archives in
//! [`patches::ARCHIVES`], it is handed a patched copy built from the player's
//! own file, kept in `%LOCALAPPDATA%\RevoServer\fl27-online`. Nothing from the
//! game ships with this DLL, and the game folder is not written to.
//!
//! It is loaded by the resolver hook (`tools/dnshook`, installed as
//! `dinput8.dll`) from a `[[load]]` entry, which also points the game at a
//! RevoServer. Anything that goes wrong leaves the game reading its own files.
//!
//! It also gives each install a Steam id of its own (see `identity`).

pub mod identity;
pub mod patches;

#[cfg(windows)]
mod windows_impl {
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::sync::{Mutex, OnceLock};

    type Handle = *mut c_void;
    type CreateFileW =
        unsafe extern "system" fn(*const u16, u32, u32, *mut c_void, u32, u32, Handle) -> Handle;
    type CreateFileA =
        unsafe extern "system" fn(*const u8, u32, u32, *mut c_void, u32, u32, Handle) -> Handle;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn GetModuleFileNameW(module: *mut c_void, out: *mut u16, size: u32) -> u32;
        fn VirtualProtect(addr: *mut c_void, size: usize, new: u32, old: *mut u32) -> i32;
        fn DisableThreadLibraryCalls(module: *mut c_void) -> i32;
    }

    const GENERIC_WRITE: u32 = 0x4000_0000;
    const PAGE_READWRITE: u32 = 0x04;
    const DLL_PROCESS_ATTACH: u32 = 1;
    /// Bumped whenever `patches` changes, so a copy built by an older DLL is
    /// rebuilt rather than reused.
    const PATCH_VERSION: u32 = 4;

    static mut SELF: *mut c_void = std::ptr::null_mut();
    static REAL_W: OnceLock<CreateFileW> = OnceLock::new();
    static REAL_A: OnceLock<CreateFileA> = OnceLock::new();
    static COPIES: Mutex<Vec<(String, Option<Vec<u16>>)>> = Mutex::new(Vec::new());

    type GetProfileString =
        unsafe extern "system" fn(*const u8, *const u8, *const u8, *mut u8, u32, *const u8) -> u32;
    type SteamInit = unsafe extern "C" fn() -> bool;
    static REAL_PROFILE: OnceLock<GetProfileString> = OnceLock::new();
    static REAL_INIT: OnceLock<SteamInit> = OnceLock::new();
    static STEAM_ID: OnceLock<Option<u64>> = OnceLock::new();

    fn dll_dir() -> Option<PathBuf> {
        let mut buf = [0u16; 1024];
        let n = unsafe { GetModuleFileNameW(SELF, buf.as_mut_ptr(), buf.len() as u32) } as usize;
        if n == 0 || n >= buf.len() {
            return None;
        }
        PathBuf::from(String::from_utf16_lossy(&buf[..n]))
            .parent()
            .map(PathBuf::from)
    }

    fn log(line: &str) {
        use std::io::Write;
        let open = |p: PathBuf| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
        };
        let file = dll_dir()
            .and_then(|d| open(d.join("fl27-online.log")).ok())
            .or_else(|| cache_dir().and_then(|d| open(d.join("fl27-online.log")).ok()));
        if let Some(mut f) = file {
            let _ = writeln!(f, "{line}");
        }
    }

    fn cache_dir() -> Option<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA")?;
        let dir = PathBuf::from(base).join("RevoServer").join("fl27-online");
        std::fs::create_dir_all(&dir).ok()?;
        Some(dir)
    }

    /// The archive this path names, when it is one of ours under `Data`.
    fn ours(path: &str) -> Option<&'static str> {
        let p = path.replace('/', "\\").to_ascii_lowercase();
        crate::patches::ARCHIVES
            .iter()
            .copied()
            .find(|name| p.ends_with(&format!("data\\{name}")))
    }

    /// The patched copy of `source`, built once per source file version.
    fn copy_for(source: &str, name: &str) -> Option<Vec<u16>> {
        let mut copies = COPIES.lock().ok()?;
        if let Some((_, c)) = copies.iter().find(|(s, _)| s == source) {
            return c.clone();
        }
        let built = build_copy(source, name);
        if let Err(e) = &built {
            log(&format!("{name}: left as it is ({e})"));
        }
        let wide = built.ok().map(|p| {
            p.to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect()
        });
        copies.push((source.to_string(), wide.clone()));
        wide
    }

    fn build_copy(source: &str, name: &str) -> Result<PathBuf, String> {
        let meta = std::fs::metadata(source).map_err(|e| format!("cannot stat {source}: {e}"))?;
        let stamp = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let key = format!("{} {} {}\n", meta.len(), stamp, PATCH_VERSION);
        let dir = cache_dir().ok_or("no %LOCALAPPDATA%")?;
        let out = dir.join(name);
        let key_path = dir.join(format!("{name}.key"));
        if out.exists() && std::fs::read_to_string(&key_path).ok().as_deref() == Some(key.as_str())
        {
            log(&format!("{name}: using {}", out.display()));
            return Ok(out);
        }
        let bytes = std::fs::read(source).map_err(|e| format!("cannot read {source}: {e}"))?;
        let patched = crate::patches::patch_archive(name, &bytes)
            .ok_or("not an archive this fix changes")??;
        let tmp = dir.join(format!("{name}.tmp"));
        std::fs::write(&tmp, &patched)
            .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &out).map_err(|e| format!("cannot move {}: {e}", out.display()))?;
        std::fs::write(&key_path, key)
            .map_err(|e| format!("cannot write {}: {e}", key_path.display()))?;
        log(&format!("{name}: built {} from {source}", out.display()));
        Ok(out)
    }

    /// Log the first archives the game opens, so a log shows whether the
    /// hook sees the game's reads at all.
    fn note_archive_open(path: &str) {
        use std::sync::atomic::{AtomicU32, Ordering};
        static SEEN: AtomicU32 = AtomicU32::new(0);
        if path.to_ascii_lowercase().ends_with(".cpk") && SEEN.fetch_add(1, Ordering::Relaxed) < 100
        {
            log(&format!("open {path}"));
        }
    }

    unsafe fn wide_str(p: *const u16) -> Option<String> {
        if p.is_null() {
            return None;
        }
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)))
    }

    unsafe extern "system" fn create_file_w(
        name: *const u16,
        access: u32,
        share: u32,
        sa: *mut c_void,
        disp: u32,
        flags: u32,
        template: Handle,
    ) -> Handle {
        let real = *REAL_W.get().expect("set before the hook is installed");
        if access & GENERIC_WRITE == 0 {
            if let Some(path) = wide_str(name) {
                note_archive_open(&path);
                if let Some(archive) = ours(&path) {
                    if let Some(copy) = copy_for(&path, archive) {
                        return real(copy.as_ptr(), access, share, sa, disp, flags, template);
                    }
                }
            }
        }
        real(name, access, share, sa, disp, flags, template)
    }

    unsafe extern "system" fn create_file_a(
        name: *const u8,
        access: u32,
        share: u32,
        sa: *mut c_void,
        disp: u32,
        flags: u32,
        template: Handle,
    ) -> Handle {
        if access & GENERIC_WRITE == 0 && !name.is_null() {
            let path = std::ffi::CStr::from_ptr(name.cast())
                .to_string_lossy()
                .into_owned();
            note_archive_open(&path);
            if let Some(archive) = ours(&path) {
                if let Some(copy) = copy_for(&path, archive) {
                    let real = *REAL_W.get().expect("set before the hook is installed");
                    return real(copy.as_ptr(), access, share, sa, disp, flags, template);
                }
            }
        }
        let real = *REAL_A.get().expect("set before the hook is installed");
        real(name, access, share, sa, disp, flags, template)
    }

    /// Point `module`'s imports from `dll` at hooks. `hook` gets each
    /// imported name and the address bound to it now, and returns the
    /// replacement to write, if any. Returns how many slots were changed.
    unsafe fn patch_imports(
        module: *const u8,
        dll: &str,
        hook: &dyn Fn(&[u8], usize) -> Option<usize>,
    ) -> usize {
        let base = module;
        if base.is_null() {
            return 0;
        }
        let rd32 = |at: usize| (base.add(at) as *const u32).read_unaligned() as usize;
        let pe = rd32(0x3c);
        let opt = pe + 24;
        let magic = (base.add(opt) as *const u16).read_unaligned();
        let dirs = if magic == 0x20b { opt + 112 } else { opt + 96 };
        let imports = rd32(dirs + 8);
        if imports == 0 {
            return 0;
        }
        let wide = magic == 0x20b;
        let slot = if wide { 8 } else { 4 };
        let mut changed = 0;
        let mut desc = imports;
        loop {
            let (lookup, name, iat) = (rd32(desc), rd32(desc + 12), rd32(desc + 16));
            if name == 0 {
                break;
            }
            let this = std::ffi::CStr::from_ptr(base.add(name).cast())
                .to_string_lossy()
                .to_ascii_lowercase();
            if this == dll {
                let lookup = if lookup != 0 { lookup } else { iat };
                let mut i = 0;
                loop {
                    let entry = if wide {
                        (base.add(lookup + i * slot) as *const u64).read_unaligned()
                    } else {
                        u64::from((base.add(lookup + i * slot) as *const u32).read_unaligned())
                    };
                    if entry == 0 {
                        break;
                    }
                    let by_ordinal = if wide {
                        entry >> 63 != 0
                    } else {
                        entry >> 31 != 0
                    };
                    if !by_ordinal {
                        let func = std::ffi::CStr::from_ptr(base.add(entry as usize + 2).cast())
                            .to_bytes();
                        let at = base.add(iat + i * slot) as *mut usize;
                        if let Some(replacement) = hook(func, at.read_unaligned()) {
                            let mut old = 0;
                            if VirtualProtect(at.cast(), slot, PAGE_READWRITE, &mut old) != 0 {
                                at.write_unaligned(replacement);
                                VirtualProtect(at.cast(), slot, old, &mut old);
                                changed += 1;
                            }
                        }
                    }
                    i += 1;
                }
            }
            desc += 20;
        }
        changed
    }

    /// The executable's `CreateFileW`, `CreateFileA` and `SteamAPI_Init`.
    unsafe fn hook_executable() -> usize {
        let exe = GetModuleHandleW(std::ptr::null()) as *const u8;
        let files = patch_imports(exe, "kernel32.dll", &|func, current| match func {
            b"CreateFileW" => {
                let _ = REAL_W.set(std::mem::transmute::<usize, CreateFileW>(current));
                Some(create_file_w as CreateFileW as usize)
            }
            b"CreateFileA" => {
                let _ = REAL_A.set(std::mem::transmute::<usize, CreateFileA>(current));
                Some(create_file_a as CreateFileA as usize)
            }
            _ => None,
        });
        let init = patch_imports(exe, "steam_api64.dll", &|func, current| {
            (func == b"SteamAPI_Init").then(|| {
                let _ = REAL_INIT.set(std::mem::transmute::<usize, SteamInit>(current));
                steam_init as SteamInit as usize
            })
        });
        files + init
    }

    /// FL27's `steam_api64.dll`'s own `GetPrivateProfileStringA`, so its read
    /// of `SteamID` is answered here. Idempotent: an already hooked slot is
    /// left alone.
    unsafe fn hook_steam_api() -> usize {
        let name: Vec<u16> = "steam_api64.dll"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let dll = GetModuleHandleW(name.as_ptr()) as *const u8;
        patch_imports(dll, "kernel32.dll", &|func, current| {
            (func == b"GetPrivateProfileStringA"
                && current != profile_string as GetProfileString as usize)
                .then(|| {
                    let _ =
                        REAL_PROFILE.set(std::mem::transmute::<usize, GetProfileString>(current));
                    profile_string as GetProfileString as usize
                })
        })
    }

    unsafe extern "C" fn steam_init() -> bool {
        let n = hook_steam_api();
        log(&format!(
            "SteamAPI_Init: {n} steam_api64 import slots hooked"
        ));
        let real = *REAL_INIT.get().expect("set before the hook is installed");
        real()
    }

    /// The id this install logs in as; see `identity`.
    fn steam_id() -> Option<u64> {
        *STEAM_ID.get_or_init(|| {
            if let Ok(v) = std::env::var("DNSHOOK_STEAM_ID") {
                match v.trim().parse::<u64>() {
                    _ if v.trim().is_empty() => {}
                    Ok(id) if crate::identity::valid(id) => {
                        log(&format!("steam id {id}, from DNSHOOK_STEAM_ID"));
                        return Some(id);
                    }
                    _ => log(&format!(
                        "DNSHOOK_STEAM_ID `{v}` is not an individual Steam id; ignored"
                    )),
                }
            }
            if let Some(text) =
                dll_dir().and_then(|d| std::fs::read_to_string(d.join("pes-dnshook.toml")).ok())
            {
                match crate::identity::from_config(&text) {
                    Ok(Some(id)) => {
                        log(&format!("steam id {id}, from pes-dnshook.toml"));
                        return Some(id);
                    }
                    Ok(None) => {}
                    Err(e) => log(&format!("{e}; ignored")),
                }
            }
            let dir = cache_dir()?;
            let file = dir.join("steam_id.txt");
            if let Some(id) = std::fs::read_to_string(&file)
                .ok()
                .and_then(|t| t.trim().parse::<u64>().ok())
                .filter(|id| crate::identity::valid(*id))
            {
                log(&format!("steam id {id}, from {}", file.display()));
                return Some(id);
            }
            use std::hash::{BuildHasher, Hasher};
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u128(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos()),
            );
            let id = crate::identity::generated(h.finish());
            let _ = std::fs::write(&file, format!("{id}\n"));
            log(&format!(
                "steam id {id}, generated and kept in {}",
                file.display()
            ));
            Some(id)
        })
    }

    unsafe extern "system" fn profile_string(
        app: *const u8,
        key: *const u8,
        default: *const u8,
        out: *mut u8,
        size: u32,
        file: *const u8,
    ) -> u32 {
        let real = *REAL_PROFILE
            .get()
            .expect("set before the hook is installed");
        let text = |p: *const u8| {
            (!p.is_null()).then(|| {
                std::ffi::CStr::from_ptr(p.cast())
                    .to_string_lossy()
                    .into_owned()
            })
        };
        let is_id = text(key).is_some_and(|k| k.eq_ignore_ascii_case("SteamID"))
            && text(file).is_some_and(|f| f.to_ascii_lowercase().ends_with("sys.ini"));
        if is_id && !out.is_null() && size > 0 {
            if let Some(id) = steam_id() {
                let value = id.to_string();
                let n = value.len().min(size as usize - 1);
                std::ptr::copy_nonoverlapping(value.as_ptr(), out, n);
                *out.add(n) = 0;
                return n as u32;
            }
        }
        real(app, key, default, out, size, file)
    }

    #[no_mangle]
    pub unsafe extern "system" fn DllMain(module: *mut c_void, reason: u32, _: *mut c_void) -> i32 {
        if reason == DLL_PROCESS_ATTACH {
            SELF = module;
            DisableThreadLibraryCalls(module);
            // Only pointer writes here, which is safe under the loader lock.
            // The copies are built later, on the game's own thread, the first
            // time it opens one of the archives.
            let n = hook_executable() + hook_steam_api();
            log(&format!("fl27-online: hooked {n} import slots"));
        }
        1
    }
}
