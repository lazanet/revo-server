//! A resolver hook for the PES titles, loaded as a proxy DLL.
//!
//! The problem it solves: Konami's lobby hostnames either no longer resolve or
//! resolve to servers that are gone, so a client has to be pointed somewhere
//! else. Editing the system hosts file does that, needs administrator rights,
//! is global to the machine, and is easy to leave behind. This does the same
//! job inside the one process that needs it, from a config file the operator
//! ships next to the DLL.
//!
//! How it loads: the file is installed in the game directory under the name of
//! a library the game already imports, so the loader picks it up before the
//! system copy. See `forward.rs` for the names supported and how the real
//! library is reached.
//!
//! What it changes: the name-resolution imports of every loaded module, and
//! nothing else. See `hook.rs`.

pub mod config;
pub mod memwrite;
pub mod patch;
pub mod pes4;
pub mod ports;
pub mod registry;
pub mod rewrite;
pub mod urls;

mod clock;
#[cfg(windows)]
mod dump;
#[cfg(windows)]
mod forward;
#[cfg(windows)]
mod hook;
#[cfg(windows)]
mod log;
// Not windows-only so its tests run on the build host; unused there outside them.
#[cfg_attr(not(windows), allow(dead_code))]
mod log_limit;
// Not windows-only so its tests run on the build host; unused there outside them.
#[cfg_attr(not(windows), allow(dead_code))]
mod nonsteam;
#[cfg(windows)]
mod pes4_hooks;
#[cfg(windows)]
mod ports_hooks;
#[cfg(windows)]
mod registry_hooks;
#[cfg(windows)]
mod sockopt_hooks;
#[cfg(windows)]
mod steam_hooks;
// Not windows-only so its tests run on the build host; unused there outside them.
#[cfg_attr(not(windows), allow(dead_code))]
mod steam_names;
#[cfg(windows)]
mod sys;
#[cfg(windows)]
mod tls_hooks;

#[cfg(windows)]
mod windows_impl {
    use std::ffi::c_void;
    use std::sync::Once;

    use crate::config::{Mode, Policy};
    use crate::log::{log_line, set_path};
    use crate::sys::*;

    static mut SELF_MODULE: HMODULE = std::ptr::null_mut();
    static START: Once = Once::new();
    static LOAD: Once = Once::new();
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();

    /// Directory this DLL was loaded from. Both the config and the log live
    /// beside it, so an installation is one folder and moves as a unit.
    pub fn dll_dir() -> Option<String> {
        unsafe {
            let mut buf = [0u8; 520];
            let n = GetModuleFileNameA(SELF_MODULE, buf.as_mut_ptr(), buf.len() as u32) as usize;
            if n == 0 || n >= buf.len() {
                return None;
            }
            let path = String::from_utf8_lossy(&buf[..n]).into_owned();
            let cut = path.rfind('\\')?;
            Some(path[..cut].to_string())
        }
    }

    /// The running process's own executable file name, for `[[server]]`
    /// entries scoped with `exe`.
    ///
    /// `GetModuleFileNameA` with a null module handle returns the *process's*
    /// image path rather than this DLL's own (contrast [`dll_dir`], which
    /// passes `SELF_MODULE`). The ANSI form, not the wide one, to match every
    /// other path lookup in this file: every game and prefix path seen so far
    /// is plain ASCII.
    fn current_exe_name() -> Option<String> {
        unsafe {
            let mut buf = [0u8; 520];
            let n = GetModuleFileNameA(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32)
                as usize;
            if n == 0 || n >= buf.len() {
                return None;
            }
            let path = String::from_utf8_lossy(&buf[..n]).into_owned();
            Some(crate::config::exe_basename(&path).to_string())
        }
    }

    /// Read the config and install the policy, once.
    ///
    /// Runs from `DllMain` as well as from the start thread, so it does only
    /// what is safe under the loader lock: file reads, parsing, and the clock.
    fn load_policy() -> Option<Mode> {
        LOAD.call_once(|| {
            let dir = dll_dir().unwrap_or_else(|| ".".to_string());

            let config_path = format!("{dir}\\pes-dnshook.toml");
            let text = std::fs::read_to_string(&config_path);
            let exe_name = current_exe_name();

            // A missing or broken config must leave the game exactly as it was.
            // Anything else turns a typo into a title that will not go online
            // and says nothing about why.
            let policy = match &text {
                Ok(t) => match Policy::parse_for_exe(t, exe_name.as_deref()) {
                    Ok(mut p) => {
                        // The DLL is loaded from beside the game's executable,
                        // so its folder is the game's.
                        p.registry.expand_placeholders(&dir);
                        Some(p)
                    }
                    Err(e) => {
                        set_path(format!("{dir}\\pes-dnshook.log"));
                        log_line(&format!("config {config_path} is invalid: {e}"));
                        log_line("no rules are in force; every lookup goes to the real resolver");
                        None
                    }
                },
                Err(e) => {
                    set_path(format!("{dir}\\pes-dnshook.log"));
                    log_line(&format!("cannot read {config_path}: {e}"));
                    log_line("no rules are in force; every lookup goes to the real resolver");
                    None
                }
            };

            let Some(policy) = policy else { return };

            set_path(format!("{dir}\\{}", policy.log));
            log_line(&format!("loaded {config_path}"));
            log_line(&format!(
                "running as {}; exe-scoped server entries are matched against this",
                exe_name.as_deref().unwrap_or("<unknown>"),
            ));
            let _ = MODE.set(policy.mode);
            // Armed before the first patch pass, because `targets()` asks
            // whether it is armed to decide which imports to install.
            crate::clock::arm(&policy.pretend_date);
            if !policy.patches.is_empty() {
                crate::patch::arm(policy.patches.clone());
            }
            if !policy.memory_writes.is_empty() {
                crate::memwrite::arm(policy.memory_writes.clone());
            }
            crate::hook::set_policy(policy);
            // Before the game's entry point, which reads settings.dat once.
            crate::pes4_hooks::prepare(&dir);
        });
        MODE.get().copied()
    }

    /// Start the hook if it has not started. Safe to call from any export.
    pub fn ensure_started() {
        START.call_once(|| {
            let Some(mode) = load_policy() else { return };
            if let Some(p) = crate::hook::policy() {
                if !p.dump_image.is_empty() {
                    let dir = dll_dir().unwrap_or_else(|| ".".to_string());
                    crate::dump::arm(format!("{dir}\\{}", p.dump_image), p.dump_after);
                }
            }

            if mode == Mode::Off {
                log_line("mode is off; no imports were patched");
                return;
            }

            if !crate::hook::capture_originals() {
                log_line("ws2_32 has no getaddrinfo; nothing was hooked");
                return;
            }

            unsafe {
                // The first pass runs here, on the caller's thread, before this
                // function returns. Leaving it to the watcher makes the hook a
                // race against the caller: the exports that trigger this are
                // called early, but nothing stops the process reaching a lookup
                // before a background thread has patched the slot, and when it
                // does the lookup silently goes to the real resolver.
                let n = crate::hook::patch_all_modules(SELF_MODULE);
                log_line(&format!("patched {n} import slots"));

                if mode == Mode::Once {
                    return;
                }

                let mut id: u32 = 0;
                let thread = CreateThread(
                    std::ptr::null_mut(),
                    0,
                    watch,
                    std::ptr::null_mut(),
                    0,
                    &mut id,
                );
                if thread.is_null() {
                    // The first pass above already ran, so this costs only
                    // coverage of modules loaded from here on.
                    log_line("no watcher thread; later modules will not be patched");
                } else {
                    CloseHandle(thread);
                }
            }
        });
    }

    /// Load the `[[load]]` DLLs, in order, once.
    ///
    /// From `DllMain`, under the loader lock, because nothing later is early
    /// enough: loaded from the start thread, the FL27 fix was in place after
    /// the game had already opened every pack it patches, in 4 of 4 runs
    /// (observed). Loading a library under the lock is safe only for a DLL
    /// whose own `DllMain` starts no thread and waits on nothing, which is the
    /// contract for these DLLs (README, "Loading another DLL"). Before the
    /// mode check, so `mode = "off"` still loads them: they are their own
    /// fixes, not this hook's patches.
    fn load_extra_dlls() {
        static ONCE: Once = Once::new();
        let mut first = false;
        ONCE.call_once(|| first = true);
        if !first {
            return;
        }
        let Some(p) = crate::hook::policy() else {
            return;
        };
        if p.load.is_empty() {
            return;
        }
        let dir = dll_dir().unwrap_or_else(|| ".".to_string());
        for name in &p.load {
            let path = if name.contains(':') || name.starts_with('\\') {
                name.clone()
            } else {
                format!("{dir}\\{name}")
            };
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            let module = unsafe { LoadLibraryW(wide.as_ptr()) };
            if module.is_null() {
                let code = unsafe { GetLastError() };
                log_line(&format!("load: {path} failed, error {code}"));
            } else {
                log_line(&format!("load: {path} loaded"));
            }
        }
    }

    /// Keep patching as the game loads more libraries.
    ///
    /// A single pass is not enough. This DLL is loaded while the process is
    /// still resolving its own static imports, so modules that will later call
    /// a resolver may not exist yet, and `winhttp` and `wininet` both resolve
    /// names from inside themselves rather than through the executable's table.
    /// Re-patching is idempotent and costs a module-list walk.
    unsafe extern "system" fn watch(_: *mut c_void) -> u32 {
        // Frequently at first, because the window that matters is process
        // start; then slowly, because a late module load is rare and a busy
        // loop for the rest of a match is not worth catching it sooner.
        let schedule = [(120u32, 250u32), (60, 1000), (u32::MAX, 5000)];
        let mut total = 0usize;
        for (rounds, delay) in schedule {
            let mut round = 0u32;
            while round < rounds {
                let n = crate::hook::patch_all_modules(SELF_MODULE);
                if n > 0 {
                    total += n;
                    log_line(&format!("patched {n} import slots ({total} total)"));
                }
                Sleep(delay);
                round += 1;
            }
        }
        0
    }

    /// Entry point for the thread started from `DllMain`.
    unsafe extern "system" fn start_early(_: *mut c_void) -> u32 {
        ensure_started();
        0
    }

    #[no_mangle]
    pub unsafe extern "system" fn DllMain(
        module: HMODULE,
        reason: u32,
        _reserved: *mut c_void,
    ) -> i32 {
        if reason == DLL_PROCESS_ATTACH {
            SELF_MODULE = module;
            DisableThreadLibraryCalls(module);

            // The registry and Steam hooks cannot wait for the thread below:
            // see `hook::patch_early`.
            if load_policy().is_some_and(|m| m != Mode::Off) {
                crate::hook::patch_early(module);
            }
            if load_policy().is_some() {
                load_extra_dlls();
            }

            // Start as early as the loader allows, on a thread so that no work
            // happens while the loader lock is held.
            //
            // Waiting for the first forwarded export is too late. Those run
            // when the game initialises input, and a title that resolves a
            // hostname before that gets the real resolver and a dead name, with
            // nothing in the log to say it happened: the hook was not installed
            // yet, so it saw nothing to record. Observed, as a launch that
            // patched 97 import slots and logged no lookup at all.
            let mut id: u32 = 0;
            let thread = CreateThread(
                std::ptr::null_mut(),
                0,
                start_early,
                std::ptr::null_mut(),
                0,
                &mut id,
            );
            if !thread.is_null() {
                CloseHandle(thread);
            }
        }
        1
    }
}

#[cfg(windows)]
pub use windows_impl::{dll_dir, ensure_started};
