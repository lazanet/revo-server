//! Export forwarding for every supported proxy name.
//!
//! Whichever name the built file is installed under, the game expects that
//! library's real behaviour. Each export here loads the genuine library on
//! first use and calls through, so the only observable difference from not
//! having this DLL at all is the resolver hook.
//!
//! The genuine library is looked for as `<name>.orig.dll` beside this file
//! first, and only then in the system directory. That is what lets this sit
//! behind another proxy DLL that already claimed the name: rename theirs and
//! both run.

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::log::log_line;
use crate::sys::*;

/// Load the real library behind a proxy name, preferring a chained copy.
unsafe fn real_library(name: &str) -> HMODULE {
    let chained = crate::dll_dir().map(|d| format!("{d}\\{name}.orig.dll\0"));
    if let Some(path) = chained {
        let h = LoadLibraryA(path.as_ptr());
        if !h.is_null() {
            log_line(&format!(
                "forwarding {name} to chained {}",
                path.trim_end_matches('\0')
            ));
            return h;
        }
    }

    let mut buf = [0u8; 260];
    let n = GetSystemDirectoryA(buf.as_mut_ptr(), buf.len() as u32) as usize;
    if n == 0 || n >= buf.len() {
        return std::ptr::null_mut();
    }
    let path = format!("{}\\{name}.dll\0", String::from_utf8_lossy(&buf[..n]));
    let h = LoadLibraryA(path.as_ptr());
    if h.is_null() {
        log_line(&format!(
            "cannot load real {name} from {}",
            path.trim_end_matches('\0')
        ));
    }
    h
}

/// Resolve one export of a real library once, caching the address.
///
/// `ours` is this file's own implementation of the same export. A loader that
/// hands back the module already registered under this basename instead of the
/// genuine library would otherwise turn every forwarded call into unbounded
/// recursion, which reaches the player as a crash at startup with no message.
unsafe fn real_proc(cache: &AtomicUsize, library: &str, export: &[u8], ours: usize) -> usize {
    let cached = cache.load(Ordering::Acquire);
    if cached != 0 {
        return cached;
    }
    let module = real_library(library);
    if module.is_null() {
        return 0;
    }
    let mut p = GetProcAddress(module, export.as_ptr()) as usize;
    let name = String::from_utf8_lossy(&export[..export.len() - 1]).into_owned();
    if p == 0 {
        log_line(&format!("real {library} has no {name}"));
    } else if p == ours {
        log_line(&format!(
            "{library}.{name} resolved back to this DLL; not forwarding"
        ));
        p = 0;
    }
    cache.store(p, Ordering::Release);
    p
}

static DIRECTINPUT8CREATE: AtomicUsize = AtomicUsize::new(0);
static DLLCANUNLOADNOW: AtomicUsize = AtomicUsize::new(0);
static DLLGETCLASSOBJECT: AtomicUsize = AtomicUsize::new(0);
static DLLREGISTERSERVER: AtomicUsize = AtomicUsize::new(0);
static DLLUNREGISTERSERVER: AtomicUsize = AtomicUsize::new(0);
static TIMEGETTIME: AtomicUsize = AtomicUsize::new(0);
static TIMEBEGINPERIOD: AtomicUsize = AtomicUsize::new(0);
static TIMEENDPERIOD: AtomicUsize = AtomicUsize::new(0);
static TIMEGETSYSTEMTIME: AtomicUsize = AtomicUsize::new(0);

/// `dinput8.dll`. The single export both PES 2017 and PES 2021 import.
#[no_mangle]
pub unsafe extern "system" fn DirectInput8Create(
    instance: *mut c_void,
    version: u32,
    riid: *const c_void,
    out: *mut *mut c_void,
    outer: *mut c_void,
) -> i32 {
    crate::ensure_started();
    type Fn_ = unsafe extern "system" fn(
        *mut c_void,
        u32,
        *const c_void,
        *mut *mut c_void,
        *mut c_void,
    ) -> i32;
    match real_proc(
        &DIRECTINPUT8CREATE,
        "dinput8",
        b"DirectInput8Create\0",
        DirectInput8Create as *const () as usize,
    ) {
        0 => E_FAIL,
        p => {
            let f: Fn_ = std::mem::transmute(p);
            f(instance, version, riid, out, outer)
        }
    }
}

/// The COM entry points `dinput8.dll` also exports.
///
/// A proxy has to answer for everything the real library exports, not just what
/// the executable imports. Anything left out is bound by the loader to a stub
/// that aborts the process when something finally calls it, which arrives as a
/// game that closes at startup with no error.
#[no_mangle]
pub unsafe extern "system" fn DllCanUnloadNow() -> i32 {
    crate::ensure_started();
    type Fn_ = unsafe extern "system" fn() -> i32;
    match real_proc(
        &DLLCANUNLOADNOW,
        "dinput8",
        b"DllCanUnloadNow\0",
        DllCanUnloadNow as *const () as usize,
    ) {
        0 => S_FALSE,
        p => std::mem::transmute::<usize, Fn_>(p)(),
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const c_void,
    riid: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    crate::ensure_started();
    type Fn_ = unsafe extern "system" fn(*const c_void, *const c_void, *mut *mut c_void) -> i32;
    match real_proc(
        &DLLGETCLASSOBJECT,
        "dinput8",
        b"DllGetClassObject\0",
        DllGetClassObject as *const () as usize,
    ) {
        0 => CLASS_E_CLASSNOTAVAILABLE,
        p => std::mem::transmute::<usize, Fn_>(p)(rclsid, riid, out),
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllRegisterServer() -> i32 {
    crate::ensure_started();
    type Fn_ = unsafe extern "system" fn() -> i32;
    match real_proc(
        &DLLREGISTERSERVER,
        "dinput8",
        b"DllRegisterServer\0",
        DllRegisterServer as *const () as usize,
    ) {
        0 => E_FAIL,
        p => std::mem::transmute::<usize, Fn_>(p)(),
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllUnregisterServer() -> i32 {
    crate::ensure_started();
    type Fn_ = unsafe extern "system" fn() -> i32;
    match real_proc(
        &DLLUNREGISTERSERVER,
        "dinput8",
        b"DllUnregisterServer\0",
        DllUnregisterServer as *const () as usize,
    ) {
        0 => E_FAIL,
        p => std::mem::transmute::<usize, Fn_>(p)(),
    }
}

/// `winmm.dll`. Only the four exports both titles import, which is why `winmm`
/// is not a supported proxy name: the real library exports 186, and the rest
/// would become abort-on-call stubs.
///
/// Each falls back to an implementation of its own if the real library cannot
/// be reached. A game whose clock is stuck at zero is worse than one running on
/// a slightly coarser timer, and these four are shallow enough to stand in for.
#[no_mangle]
pub unsafe extern "system" fn timeGetTime() -> u32 {
    crate::ensure_started();
    type Fn_ = unsafe extern "system" fn() -> u32;
    match real_proc(
        &TIMEGETTIME,
        "winmm",
        b"timeGetTime\0",
        timeGetTime as *const () as usize,
    ) {
        0 => GetTickCount(),
        p => std::mem::transmute::<usize, Fn_>(p)(),
    }
}

#[no_mangle]
pub unsafe extern "system" fn timeBeginPeriod(period: u32) -> u32 {
    crate::ensure_started();
    type Fn_ = unsafe extern "system" fn(u32) -> u32;
    match real_proc(
        &TIMEBEGINPERIOD,
        "winmm",
        b"timeBeginPeriod\0",
        timeBeginPeriod as *const () as usize,
    ) {
        // The call only asks the scheduler for a finer timer. Reporting success
        // without one costs frame pacing, where failing outright can stop a
        // title from starting at all.
        0 => TIMERR_NOERROR,
        p => std::mem::transmute::<usize, Fn_>(p)(period),
    }
}

#[no_mangle]
pub unsafe extern "system" fn timeEndPeriod(period: u32) -> u32 {
    crate::ensure_started();
    type Fn_ = unsafe extern "system" fn(u32) -> u32;
    match real_proc(
        &TIMEENDPERIOD,
        "winmm",
        b"timeEndPeriod\0",
        timeEndPeriod as *const () as usize,
    ) {
        0 => TIMERR_NOERROR,
        p => std::mem::transmute::<usize, Fn_>(p)(period),
    }
}

#[no_mangle]
pub unsafe extern "system" fn timeGetSystemTime(time: *mut c_void, size: u32) -> u32 {
    crate::ensure_started();
    type Fn_ = unsafe extern "system" fn(*mut c_void, u32) -> u32;
    match real_proc(
        &TIMEGETSYSTEMTIME,
        "winmm",
        b"timeGetSystemTime\0",
        timeGetSystemTime as *const () as usize,
    ) {
        0 => {
            // An MMTIME is a type tag followed by a union. TIME_MS selects the
            // millisecond member, which is the first one.
            if time.is_null() || (size as usize) < 8 {
                return MMSYSERR_ERROR;
            }
            let fields = time as *mut u32;
            fields.write(TIME_MS);
            fields.add(1).write(GetTickCount());
            TIMERR_NOERROR
        }
        p => std::mem::transmute::<usize, Fn_>(p)(time, size),
    }
}

const E_FAIL: i32 = -2147467259;
const S_FALSE: i32 = 1;
const CLASS_E_CLASSNOTAVAILABLE: i32 = -2147221231;
const MMSYSERR_ERROR: u32 = 1;
const TIMERR_NOERROR: u32 = 0;
const TIME_MS: u32 = 1;
