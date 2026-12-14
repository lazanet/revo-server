//! Import-table patching, and the replacement resolver functions.
//!
//! Both PES2017.exe and PES2021.exe import `getaddrinfo` from `ws2_32.dll` in
//! their static import tables and import no other name-resolution entry point
//! (observed, from their PE import tables). Patching the table is therefore
//! enough for the game's own lookups, and is cheaper and far less fragile than
//! writing a trampoline into the function body.
//!
//! The wide and legacy entry points are patched too. `winhttp.dll` and
//! `wininet.dll` are imported by both titles and resolve names themselves
//! rather than through the executable's table, and the older titles this
//! project targets predate `getaddrinfo` entirely.

use std::ffi::{c_void, CStr, CString};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::config::{Action, Policy};
use crate::log::log_line;
use crate::sys::*;

type GetAddrInfoAFn =
    unsafe extern "system" fn(*const u8, *const u8, *const c_void, *mut *mut c_void) -> i32;
type GetAddrInfoWFn =
    unsafe extern "system" fn(*const u16, *const u16, *const c_void, *mut *mut c_void) -> i32;
type GetHostByNameFn = unsafe extern "system" fn(*const u8) -> *mut c_void;
/// `WSAAsyncGetHostByName(hWnd, wMsg, name, buf, buflen)`.
///
/// PES 2013's NTL layer resolves through this and through nothing else the
/// other hooks cover, which is why the lobby gate's name reached the real
/// resolver, failed, and left the client reporting that it had no address for
/// its gate while HTTP through WinINet worked normally.
type WsaAsyncGetHostByNameFn =
    unsafe extern "system" fn(*mut c_void, u32, *const u8, *mut u8, i32) -> *mut c_void;
/// `GetAddrInfoExA/W`: the same substitution, one more indirection.
type GetAddrInfoExAFn = unsafe extern "system" fn(
    *const u8,
    *const u8,
    u32,
    *mut c_void,
    *const c_void,
    *mut *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
) -> i32;
type GetAddrInfoExWFn = unsafe extern "system" fn(
    *const u16,
    *const u16,
    u32,
    *mut c_void,
    *const c_void,
    *mut *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
) -> i32;
/// `WSAConnectByNameA/W` resolves *and* connects, so an unhooked one both
/// hides the lookup and sends the connection somewhere real.
type WsaConnectByNameAFn = unsafe extern "system" fn(
    usize,
    *const u8,
    *const u8,
    *mut u32,
    *mut c_void,
    *mut u32,
    *mut c_void,
    *const c_void,
    *mut c_void,
) -> i32;
type WsaConnectByNameWFn = unsafe extern "system" fn(
    usize,
    *const u16,
    *const u16,
    *mut u32,
    *mut c_void,
    *mut u32,
    *mut c_void,
    *const c_void,
    *mut c_void,
) -> i32;
/// `DnsQuery_A/W/UTF8` from dnsapi, which does not go through winsock at all.
type DnsQueryAFn = unsafe extern "system" fn(
    *const u8,
    u16,
    u32,
    *mut c_void,
    *mut *mut c_void,
    *mut *mut c_void,
) -> i32;
type DnsQueryWFn = unsafe extern "system" fn(
    *const u16,
    u16,
    u32,
    *mut c_void,
    *mut *mut c_void,
    *mut *mut c_void,
) -> i32;
/// `WSALookupServiceBegin` carries the name inside a `WSAQUERYSET`, whose
/// `lpszServiceInstanceName` sits at +4 on 32-bit.
type WsaLookupServiceBeginAFn = unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> i32;
type WsaLookupServiceBeginWFn = unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> i32;
/// `DnsQueryEx` carries `QueryName` at +4 of a `DNS_QUERY_REQUEST`.
type DnsQueryExFn = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;
type WsaSetLastErrorFn = unsafe extern "system" fn(i32);
type GetProcAddressFn = unsafe extern "system" fn(HMODULE, *const u8) -> FARPROC;
type ConnectFn = unsafe extern "system" fn(usize, *const c_void, i32) -> i32;

static REAL_GETADDRINFO: AtomicUsize = AtomicUsize::new(0);
static REAL_GETADDRINFOW: AtomicUsize = AtomicUsize::new(0);
static REAL_GETHOSTBYNAME: AtomicUsize = AtomicUsize::new(0);
static REAL_WSAASYNCGETHOSTBYNAME: AtomicUsize = AtomicUsize::new(0);
static REAL_GETADDRINFOEXA: AtomicUsize = AtomicUsize::new(0);
static REAL_GETADDRINFOEXW: AtomicUsize = AtomicUsize::new(0);
static REAL_WSACONNECTBYNAMEA: AtomicUsize = AtomicUsize::new(0);
static REAL_WSACONNECTBYNAMEW: AtomicUsize = AtomicUsize::new(0);
static REAL_DNSQUERYA: AtomicUsize = AtomicUsize::new(0);
static REAL_DNSQUERYW: AtomicUsize = AtomicUsize::new(0);
static REAL_DNSQUERYUTF8: AtomicUsize = AtomicUsize::new(0);
static REAL_WSALOOKUPSERVICEBEGINA: AtomicUsize = AtomicUsize::new(0);
static REAL_WSALOOKUPSERVICEBEGINW: AtomicUsize = AtomicUsize::new(0);
static REAL_DNSQUERYEX: AtomicUsize = AtomicUsize::new(0);
static REAL_WSASETLASTERROR: AtomicUsize = AtomicUsize::new(0);
static REAL_GETPROCADDRESS: AtomicUsize = AtomicUsize::new(0);
static REAL_CONNECT: AtomicUsize = AtomicUsize::new(0);
static REAL_EXITPROCESS: AtomicUsize = AtomicUsize::new(0);
static REAL_TERMINATEPROCESS: AtomicUsize = AtomicUsize::new(0);
static REAL_NTTERMINATEPROCESS: AtomicUsize = AtomicUsize::new(0);
static REAL_RTLEXITUSERPROCESS: AtomicUsize = AtomicUsize::new(0);
static REAL_FREEADDRINFO: AtomicUsize = AtomicUsize::new(0);

/// One replaced import beyond the resolvers: a feature's hook, installed only
/// when the config turns that feature on.
pub(crate) struct Hook {
    /// The export's name, NUL-terminated, for imports not yet bound.
    pub name: &'static [u8],
    pub replacement: usize,
    /// The real function, which is also how a bound import is recognised.
    pub real: &'static AtomicUsize,
    /// Patched only into the game's own modules. The registry hooks are, because
    /// the system libraries in the same process read the registry for their own
    /// reasons and must keep seeing the real one.
    pub local_only: bool,
}

/// Every feature hook, filled once the real functions are captured.
static EXTRA: std::sync::OnceLock<Vec<Hook>> = std::sync::OnceLock::new();
/// The registry hooks, kept apart because they are captured earlier than the
/// rest: from `DllMain`, before the game's entry point runs. See
/// [`patch_early`].
static REGISTRY_HOOKS: std::sync::OnceLock<Vec<Hook>> = std::sync::OnceLock::new();
/// The Steam identity hook, captured from `DllMain` for the same reason: a game
/// fetches its Steam interfaces as it starts. See `steam_hooks.rs`.
static STEAM_HOOKS: std::sync::OnceLock<Vec<Hook>> = std::sync::OnceLock::new();

fn feature_hooks() -> impl Iterator<Item = &'static Hook> {
    EXTRA.get().into_iter().flatten().chain(early_hooks())
}

fn early_hooks() -> impl Iterator<Item = &'static Hook> {
    REGISTRY_HOOKS
        .get()
        .into_iter()
        .flatten()
        .chain(STEAM_HOOKS.get().into_iter().flatten())
}

/// Install the registry hooks into the game's modules from `DllMain`.
///
/// A game can read the registry first thing in its entry point. PES6 reads its
/// serial long before it opens a socket, and the rest of this hook starts on a
/// thread that runs only once the loader lock is released, by which time the
/// entry point may already have read the real registry. So these few are
/// patched here, synchronously, with only what is safe under the loader lock:
/// advapi32 looked up if it is already loaded (a game that imports it has it
/// loaded by now), never loaded; imports matched by their bound address only.
pub fn patch_early(self_module: HMODULE) {
    if let Some(hooks) = crate::registry_hooks::capture(false).filter(|h| !h.is_empty()) {
        let _ = REGISTRY_HOOKS.set(hooks);
    }
    let steam = crate::steam_hooks::capture();
    if !steam.is_empty() {
        let _ = STEAM_HOOKS.set(steam);
    }
    if early_hooks().next().is_none() {
        return;
    }
    let n = unsafe { patch_modules(self_module, true) };
    log_line(&format!("patched {n} import slots before the game started"));
}

/// Look up an export and remember it, returning the hook entry for it. A
/// missing export yields no entry, so a feature on an old system library
/// degrades to not hooking that one function.
pub(crate) unsafe fn capture(
    module: HMODULE,
    name: &'static [u8],
    real: &'static AtomicUsize,
    replacement: usize,
    local_only: bool,
) -> Option<Hook> {
    if module.is_null() {
        return None;
    }
    let p = GetProcAddress(module, name.as_ptr());
    if p.is_null() {
        return None;
    }
    real.store(p as usize, Ordering::Release);
    Some(Hook {
        name,
        replacement,
        real,
        local_only,
    })
}

/// The game's directory, lowercased: a module loaded from there is the game's.
fn game_dir() -> &'static str {
    static DIR: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    DIR.get_or_init(|| crate::dll_dir().unwrap_or_default().to_ascii_lowercase())
}

/// Module bases found to be the game's own, for [`caller_is_local`].
static LOCAL_MODULES: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

unsafe fn is_local_module(module: HMODULE) -> bool {
    let mut buf = [0u8; 520];
    let n = GetModuleFileNameA(module, buf.as_mut_ptr(), buf.len() as u32) as usize;
    if n == 0 || n >= buf.len() || game_dir().is_empty() {
        return false;
    }
    let path = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
    path.starts_with(game_dir()) && path.as_bytes().get(game_dir().len()) == Some(&b'\\')
}

/// Whether the code that called the current hook belongs to the game.
///
/// Read from the return address. When the stack walk cannot say, the answer
/// is no, which leaves a run-time lookup with the real function.
/// Never inlined: the frame it reads is its caller's caller, which inlining
/// would move.
#[inline(never)]
pub(crate) unsafe fn caller_is_local() -> bool {
    let mut frames: [*mut c_void; 2] = [std::ptr::null_mut(); 2];
    let n = RtlCaptureStackBackTrace(1, 2, frames.as_mut_ptr(), std::ptr::null_mut());
    if n < 2 {
        return false;
    }
    let mut module: HMODULE = std::ptr::null_mut();
    let flags =
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    if GetModuleHandleExA(flags, frames[1] as *const u8, &mut module) == 0 {
        return false;
    }
    LOCAL_MODULES
        .lock()
        .map(|m| m.contains(&(module as usize)))
        .unwrap_or(false)
}

/// Every name this hook replaces, paired with the address that replaces it.
///
/// Kept as one table because the patcher walks each module's imports once and
/// checks every candidate against it.
fn targets(local: bool) -> Vec<(&'static [u8], *const c_void)> {
    let mut out: Vec<(&'static [u8], *const c_void)> = vec![
        (b"getaddrinfo\0", hook_getaddrinfo as *const c_void),
        (b"GetAddrInfoW\0", hook_getaddrinfow as *const c_void),
        (b"gethostbyname\0", hook_gethostbyname as *const c_void),
        (
            b"WSAAsyncGetHostByName\0",
            hook_wsaasyncgethostbyname as *const c_void,
        ),
        (b"GetAddrInfoExA\0", hook_getaddrinfoexa as *const c_void),
        (b"GetAddrInfoExW\0", hook_getaddrinfoexw as *const c_void),
        (
            b"WSAConnectByNameA\0",
            hook_wsaconnectbynamea as *const c_void,
        ),
        (
            b"WSAConnectByNameW\0",
            hook_wsaconnectbynamew as *const c_void,
        ),
        (b"DnsQuery_A\0", hook_dnsquery_a as *const c_void),
        (b"DnsQuery_W\0", hook_dnsquery_w as *const c_void),
        (b"DnsQuery_UTF8\0", hook_dnsquery_utf8 as *const c_void),
        (
            b"WSALookupServiceBeginA\0",
            hook_wsalookupservicebegina as *const c_void,
        ),
        (
            b"WSALookupServiceBeginW\0",
            hook_wsalookupservicebeginw as *const c_void,
        ),
        (b"DnsQueryEx\0", hook_dnsqueryex as *const c_void),
        // Patching import tables reaches everything bound at load time and
        // nothing resolved by name at run time. A caller that asks kernel32 for
        // `getaddrinfo` gets the real one and never touches a patched slot, so
        // the lookup happens with no sign of it in the log at all.
        (b"GetProcAddress\0", hook_getprocaddress as *const c_void),
    ];
    // Only when asked. A title that quits for its own reasons is not this
    // hook's business, and a stack walk on the way out is a cost nobody who
    // is not debugging an exit should pay.
    if crate::config::log_exits() {
        out.extend_from_slice(&[
            (b"ExitProcess\0", hook_exitprocess as *const c_void),
            (
                b"TerminateProcess\0",
                hook_terminateprocess as *const c_void,
            ),
            // The two ntdll entry points kernel32 forwards to. The compatibility layer's own
            // unhandled-exception path calls these directly, so a process that
            // dies from a fault rather than a decision never touches the
            // kernel32 names above - which is exactly what the first run of
            // this hook showed, by logging nothing at all.
            (
                b"NtTerminateProcess\0",
                hook_ntterminateprocess as *const c_void,
            ),
            (
                b"RtlExitUserProcess\0",
                hook_rtlexituserprocess as *const c_void,
            ),
        ]);
    }
    // Only when a date is configured. Patching the clock of a title that does
    // not need it is a behaviour change nobody asked for, and one that would
    // be invisible until something date-dependent misbehaved.
    if crate::clock::armed() {
        out.extend_from_slice(&[
            (
                b"GetSystemTimeAsFileTime\0",
                crate::clock::hook_get_system_time_as_file_time as *const c_void,
            ),
            (
                b"GetSystemTime\0",
                crate::clock::hook_get_system_time as *const c_void,
            ),
            (
                b"GetLocalTime\0",
                crate::clock::hook_get_local_time as *const c_void,
            ),
        ]);
    }
    for hook in feature_hooks() {
        if local || !hook.local_only {
            out.push((hook.name, hook.replacement as *const c_void));
        }
    }
    out
}

/// Resolve the real implementations once, straight from `ws2_32`.
///
/// Deliberately not taken from the import slot being overwritten: that slot may
/// already hold another hook's address, and calling through it would make this
/// hook's behaviour depend on load order. Chaining is the politer choice and is
/// given up here for a predictable one.
pub fn capture_originals() -> bool {
    unsafe {
        let ws2 = LoadLibraryA(b"ws2_32.dll\0".as_ptr());
        if ws2.is_null() {
            return false;
        }
        let k32 = LoadLibraryA(b"kernel32.dll\0".as_ptr());
        if !k32.is_null() {
            let p = GetProcAddress(k32, b"GetProcAddress\0".as_ptr());
            REAL_GETPROCADDRESS.store(p as usize, Ordering::Release);
            for (name, slot) in [
                (b"ExitProcess\0".as_ref(), &REAL_EXITPROCESS),
                (b"TerminateProcess\0".as_ref(), &REAL_TERMINATEPROCESS),
            ] {
                let p = GetProcAddress(k32, name.as_ptr());
                slot.store(p as usize, Ordering::Release);
            }
        }
        // dnsapi is a separate module and is not always loaded; a null handle
        // simply leaves these unhooked rather than failing the whole capture.
        let dnsapi = LoadLibraryA(b"dnsapi.dll\0".as_ptr());
        if !dnsapi.is_null() {
            for (name, slot) in [
                (b"DnsQuery_A\0".as_ref(), &REAL_DNSQUERYA),
                (b"DnsQuery_W\0".as_ref(), &REAL_DNSQUERYW),
                (b"DnsQuery_UTF8\0".as_ref(), &REAL_DNSQUERYUTF8),
                (b"DnsQueryEx\0".as_ref(), &REAL_DNSQUERYEX),
            ] {
                let p = GetProcAddress(dnsapi, name.as_ptr());
                if !p.is_null() {
                    slot.store(p as usize, Ordering::Release);
                }
            }
        }

        let ntdll = LoadLibraryA(b"ntdll.dll\0".as_ptr());
        if !ntdll.is_null() {
            for (name, slot) in [
                (b"NtTerminateProcess\0".as_ref(), &REAL_NTTERMINATEPROCESS),
                (b"RtlExitUserProcess\0".as_ref(), &REAL_RTLEXITUSERPROCESS),
            ] {
                let p = GetProcAddress(ntdll, name.as_ptr());
                slot.store(p as usize, Ordering::Release);
            }
        }
        for (name, slot) in [
            (b"getaddrinfo\0".as_ref(), &REAL_GETADDRINFO),
            (b"GetAddrInfoW\0".as_ref(), &REAL_GETADDRINFOW),
            (b"gethostbyname\0".as_ref(), &REAL_GETHOSTBYNAME),
            (
                b"WSAAsyncGetHostByName\0".as_ref(),
                &REAL_WSAASYNCGETHOSTBYNAME,
            ),
            (b"GetAddrInfoExA\0".as_ref(), &REAL_GETADDRINFOEXA),
            (b"GetAddrInfoExW\0".as_ref(), &REAL_GETADDRINFOEXW),
            (b"WSAConnectByNameA\0".as_ref(), &REAL_WSACONNECTBYNAMEA),
            (b"WSAConnectByNameW\0".as_ref(), &REAL_WSACONNECTBYNAMEW),
            (
                b"WSALookupServiceBeginA\0".as_ref(),
                &REAL_WSALOOKUPSERVICEBEGINA,
            ),
            (
                b"WSALookupServiceBeginW\0".as_ref(),
                &REAL_WSALOOKUPSERVICEBEGINW,
            ),
            (b"WSASetLastError\0".as_ref(), &REAL_WSASETLASTERROR),
            (b"connect\0".as_ref(), &REAL_CONNECT),
            (b"freeaddrinfo\0".as_ref(), &REAL_FREEADDRINFO),
        ] {
            let p = GetProcAddress(ws2, name.as_ptr());
            slot.store(p as usize, Ordering::Release);
        }
        let mut extra = Vec::new();
        extra.extend(crate::tls_hooks::capture());
        // Ahead of the port moves, which hook the same two functions: a
        // replacement is chosen by the first hook whose real address matches,
        // and PES4's falls through to the port moves itself.
        extra.extend(crate::pes4_hooks::capture(ws2));
        extra.extend(crate::ports_hooks::capture(ws2));
        extra.extend(crate::sockopt_hooks::capture(ws2));
        let _ = EXTRA.set(extra);
        if REGISTRY_HOOKS.get().is_none() {
            let _ = REGISTRY_HOOKS.set(crate::registry_hooks::capture(true).unwrap_or_default());
        }
        REAL_GETADDRINFO.load(Ordering::Acquire) != 0
    }
}

/// Write the call stack to the log, so an exit names the code that chose it.
///
/// A game that vanishes with no crash dialog and no coredump is very likely
/// calling this deliberately, and the only question worth answering is which
/// code did. gdb can answer it too, and on a compatibility layer process of this size a
/// syscall catchpoint costs two ptrace stops per syscall per thread and stops
/// the client reaching the state being investigated at all. An import-table
/// hook costs one call.
///
/// The addresses are raw. PES 2017 loads at its preferred base and is not
/// relocated, so they can be read against the executable as it sits on disk.
/// Log who called us, as offsets from the executable's base.
///
/// A name that is resolved and then never connected to is the shape of bug this
/// exists for: the log says the lookup happened and nothing says which code
/// asked for it, so the next question - what that code did instead of
/// connecting - has nowhere to start.
unsafe fn log_caller(what: &str) {
    let mut frames: [*mut c_void; 12] = [std::ptr::null_mut(); 12];
    let n = RtlCaptureStackBackTrace(
        1,
        frames.len() as u32,
        frames.as_mut_ptr(),
        std::ptr::null_mut(),
    );
    let exe = GetModuleHandleA(std::ptr::null()) as usize;
    let mut line = String::new();
    for frame in frames.iter().take(n as usize) {
        let addr = *frame as usize;
        if addr > exe && addr - exe < 0x2000000 {
            line.push_str(&format!(" exe+{:#x}", addr - exe));
        }
    }
    if !line.is_empty() {
        crate::log::log_line(&format!("  {what} called from{line}"));
    }
}

unsafe fn log_exit_stack(what: &str, code: u32) {
    crate::log::log_line(&format!("{what} called with code {code:#x}"));
    let mut frames: [*mut c_void; 24] = [std::ptr::null_mut(); 24];
    let n = RtlCaptureStackBackTrace(
        1,
        frames.len() as u32,
        frames.as_mut_ptr(),
        std::ptr::null_mut(),
    );
    let exe = GetModuleHandleA(std::ptr::null()) as usize;
    for frame in frames.iter().take(n as usize) {
        let addr = *frame as usize;
        // Offsets from the executable's own base are what a disassembler can
        // be pointed at; an address in some system library is not.
        if addr >= exe {
            crate::log::log_line(&format!("    {addr:#010x}  exe+{:#x}", addr - exe));
        } else {
            crate::log::log_line(&format!("    {addr:#010x}"));
        }
    }
}

unsafe extern "system" fn hook_exitprocess(code: u32) -> ! {
    log_exit_stack("ExitProcess", code);
    let real: unsafe extern "system" fn(u32) -> ! =
        std::mem::transmute(REAL_EXITPROCESS.load(Ordering::Acquire));
    real(code)
}

unsafe extern "system" fn hook_ntterminateprocess(handle: *mut c_void, status: u32) -> u32 {
    log_exit_stack("NtTerminateProcess", status);
    let real: unsafe extern "system" fn(*mut c_void, u32) -> u32 =
        std::mem::transmute(REAL_NTTERMINATEPROCESS.load(Ordering::Acquire));
    real(handle, status)
}

unsafe extern "system" fn hook_rtlexituserprocess(code: u32) -> ! {
    log_exit_stack("RtlExitUserProcess", code);
    let real: unsafe extern "system" fn(u32) -> ! =
        std::mem::transmute(REAL_RTLEXITUSERPROCESS.load(Ordering::Acquire));
    real(code)
}

unsafe extern "system" fn hook_terminateprocess(handle: *mut c_void, code: u32) -> i32 {
    log_exit_stack("TerminateProcess", code);
    let real: unsafe extern "system" fn(*mut c_void, u32) -> i32 =
        std::mem::transmute(REAL_TERMINATEPROCESS.load(Ordering::Acquire));
    real(handle, code)
}

/// The hook that replaces a given real function, matched by address.
///
/// Address is the only identity both an import-by-name and an import-by-ordinal
/// share once the loader has bound them, and it is equally the only identity a
/// `GetProcAddress` call by ordinal carries. Matching on it covers all three.
///
/// A null address matches nothing, because the `REAL_*` slots are zero until
/// [`capture_originals`] has run and a zero-matches-zero would replace every
/// unbound import in the process.
fn replacement_for(addr: *const c_void, local: bool) -> Option<*const c_void> {
    let addr = addr as usize;
    if addr == 0 {
        return None;
    }
    for hook in feature_hooks() {
        if addr == hook.real.load(Ordering::Acquire) && (local || !hook.local_only) {
            return Some(hook.replacement as *const c_void);
        }
    }
    if addr == REAL_CONNECT.load(Ordering::Acquire) {
        return Some(hook_connect as *const c_void);
    }
    if addr == REAL_GETADDRINFO.load(Ordering::Acquire) {
        Some(hook_getaddrinfo as *const c_void)
    } else if addr == REAL_GETADDRINFOW.load(Ordering::Acquire) {
        Some(hook_getaddrinfow as *const c_void)
    } else if addr == REAL_WSAASYNCGETHOSTBYNAME.load(Ordering::Acquire) {
        Some(hook_wsaasyncgethostbyname as *const c_void)
    } else if addr == REAL_GETADDRINFOEXA.load(Ordering::Acquire) {
        Some(hook_getaddrinfoexa as *const c_void)
    } else if addr == REAL_GETADDRINFOEXW.load(Ordering::Acquire) {
        Some(hook_getaddrinfoexw as *const c_void)
    } else if addr == REAL_WSACONNECTBYNAMEA.load(Ordering::Acquire) {
        Some(hook_wsaconnectbynamea as *const c_void)
    } else if addr == REAL_WSACONNECTBYNAMEW.load(Ordering::Acquire) {
        Some(hook_wsaconnectbynamew as *const c_void)
    } else if addr == REAL_DNSQUERYA.load(Ordering::Acquire) {
        Some(hook_dnsquery_a as *const c_void)
    } else if addr == REAL_DNSQUERYW.load(Ordering::Acquire) {
        Some(hook_dnsquery_w as *const c_void)
    } else if addr == REAL_DNSQUERYUTF8.load(Ordering::Acquire) {
        Some(hook_dnsquery_utf8 as *const c_void)
    } else if addr == REAL_WSALOOKUPSERVICEBEGINA.load(Ordering::Acquire) {
        Some(hook_wsalookupservicebegina as *const c_void)
    } else if addr == REAL_WSALOOKUPSERVICEBEGINW.load(Ordering::Acquire) {
        Some(hook_wsalookupservicebeginw as *const c_void)
    } else if addr == REAL_DNSQUERYEX.load(Ordering::Acquire) {
        Some(hook_dnsqueryex as *const c_void)
    } else if addr == REAL_GETHOSTBYNAME.load(Ordering::Acquire) {
        Some(hook_gethostbyname as *const c_void)
    } else {
        None
    }
}

fn early_replacement(addr: *const c_void) -> Option<*const c_void> {
    let addr = addr as usize;
    early_hooks()
        .find(|h| addr != 0 && addr == h.real.load(Ordering::Acquire))
        .map(|h| h.replacement as *const c_void)
}

/// Patch every loaded module's import table. Idempotent, so it is safe to call
/// repeatedly as the game loads more libraries.
///
/// Returns how many slots were newly redirected, which is what the caller logs:
/// a hook that never fires is otherwise indistinguishable from one that was
/// never installed.
pub fn patch_all_modules(self_module: HMODULE) -> usize {
    unsafe { patch_modules(self_module, false) + patch_import_tables() }
}

/// Redirect slots in the configured `import_tables` ranges, which belong to
/// the executable and so are treated as local. See
/// [`crate::config::parse_import_table`].
unsafe fn patch_import_tables() -> usize {
    let Some(policy) = policy() else { return 0 };
    let step = std::mem::size_of::<usize>();
    let mut patched = 0;
    for &(start, end) in &policy.import_tables {
        let mut at = start;
        while at + step <= end {
            if !crate::patch::readable(at, step) {
                at += step;
                continue;
            }
            let slot = at as *mut *const c_void;
            if let Some(replacement) = replacement_for(*slot, true) {
                if *slot != replacement && write_slot(slot, replacement) {
                    patched += 1;
                    log_line(&format!("patched the import slot at {at:#x}"));
                }
            }
            at += step;
        }
    }
    patched
}

/// Walk the process's modules. `early` restricts the walk to the game's own
/// modules and the registry hooks; see [`patch_early`].
unsafe fn patch_modules(self_module: HMODULE, early: bool) -> usize {
    let mut modules: Vec<HMODULE> = vec![std::ptr::null_mut(); 1024];
    let mut needed: u32 = 0;
    unsafe {
        let bytes = (modules.len() * std::mem::size_of::<HMODULE>()) as u32;
        if K32EnumProcessModules(
            GetCurrentProcess(),
            modules.as_mut_ptr(),
            bytes,
            &mut needed,
        ) == 0
        {
            return 0;
        }
    }
    let count = (needed as usize / std::mem::size_of::<HMODULE>()).min(modules.len());

    let mut patched = 0;
    for &module in &modules[..count] {
        if module == self_module || module.is_null() {
            continue;
        }
        // The list is a snapshot, so a module can in principle be unmapped
        // between here and the last header read. Taking a reference first with
        // `GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS)` is the
        // documented way to prevent that. It is left out only because nothing
        // here has ever been seen to need it, not because it misbehaves: an
        // earlier note claiming it broke the hook was wrong, and the real cause
        // was a first pass that ran on a background thread and lost a race to
        // the caller.
        let local = unsafe { is_local_module(module) };
        if early && !local {
            continue;
        }
        if local {
            if let Ok(mut m) = LOCAL_MODULES.lock() {
                if !m.contains(&(module as usize)) {
                    m.push(module as usize);
                }
            }
        }
        patched += unsafe { patch_module(module, local, early) };
    }
    patched
}

/// The file name of a module, for the log. A patch that goes somewhere
/// unexpected is only diagnosable if the log says where it went.
unsafe fn module_name(module: HMODULE) -> String {
    let mut buf = [0u8; 520];
    let n = GetModuleFileNameA(module, buf.as_mut_ptr(), buf.len() as u32) as usize;
    if n == 0 || n >= buf.len() {
        return format!("{module:p}");
    }
    let path = String::from_utf8_lossy(&buf[..n]).into_owned();
    match path.rfind('\\') {
        Some(i) => path[i + 1..].to_string(),
        None => path,
    }
}

/// Walk one module's imports, redirecting any slot naming a function we replace.
unsafe fn patch_module(module: HMODULE, local: bool, early: bool) -> usize {
    let base = module as *const u8;

    if read_u16(base, 0) != 0x5a4d {
        return 0; // not `MZ`
    }
    let nt = read_u32(base, 0x3c) as usize;
    if read_u32(base, nt) != 0x0000_4550 {
        return 0; // not `PE\0\0`
    }

    // Every offset below is checked against this. The module list can hand back
    // a module that is being unloaded, and a header field can be anything at
    // all, so a walk that trusts its own arithmetic faults inside the game
    // rather than reporting a problem.
    let image_size = read_u32(base, nt + 24 + 56) as usize;
    if image_size == 0 {
        return 0;
    }
    let ok = |rva: usize, len: usize| rva != 0 && rva.saturating_add(len) <= image_size;

    // The data directory sits after the optional header's fixed part, whose
    // size differs between PE32 and PE32+.
    let dir = match read_u16(base, nt + 24) {
        0x20b => nt + 24 + 112,
        0x10b => nt + 24 + 96,
        _ => return 0,
    };
    if !ok(dir, 16) {
        return 0;
    }
    let import_rva = read_u32(base, dir + 8) as usize;
    if !ok(import_rva, 20) {
        return 0;
    }

    let table = targets(local);
    let step = std::mem::size_of::<usize>();
    let ordinal_flag = 1usize << (step * 8 - 1);
    let mut patched = 0;
    let mut desc = import_rva;

    while ok(desc, 20) {
        let original_first_thunk = read_u32(base, desc) as usize;
        let name_rva = read_u32(base, desc + 12) as usize;
        let first_thunk = read_u32(base, desc + 16) as usize;
        if name_rva == 0 && first_thunk == 0 {
            break;
        }
        desc += 20;

        // With no name array there is no way to tell which import is which:
        // once the loader has bound the module, the address table holds
        // resolved addresses rather than name offsets, and reading one as the
        // other lands outside the image entirely. Such a module is skipped, not
        // guessed at.
        if original_first_thunk == 0 || first_thunk == 0 {
            continue;
        }

        let mut i = 0usize;
        while ok(original_first_thunk + i * step, step) && ok(first_thunk + i * step, step) {
            let thunk = read_usize(base, original_first_thunk + i * step);
            if thunk == 0 {
                break;
            }
            let slot = base.add(first_thunk + i * step) as *mut *const c_void;

            // Match on the address the loader already bound into the slot, not
            // on the import's name.
            //
            // PES 2017 imports ws2_32 almost entirely **by ordinal**:
            // `gethostbyname` arrives as ordinal 52 with no name anywhere in
            // the image. A name-matching patcher cannot see it, so the game's
            // gate lookup went to the real resolver, returned NXDOMAIN for a
            // hostname that no longer exists, and left the connection holding
            // INADDR_NONE - which the client reports as its online service
            // having been retired. Every lookup that *was* redirected went
            // through `getaddrinfo`, which the same binary happens to import by
            // name, so the hook looked like it was working.
            //
            // Addresses are what both forms have in common once bound, and it
            // is the same test `hook_getprocaddress` already applies.
            let bound = if early {
                early_replacement(*slot)
            } else {
                replacement_for(*slot, local)
            };
            if let Some(replacement) = bound {
                if *slot != replacement && write_slot(slot, replacement) {
                    patched += 1;
                    log_line(&format!(
                        "patched a bound import in {}",
                        module_name(module)
                    ));
                }
            } else if thunk & ordinal_flag == 0 && !early {
                // The hint occupies the first two bytes of an
                // IMAGE_IMPORT_BY_NAME; the name follows it. Kept as well as
                // the address test, because an import the loader has not bound
                // yet still has a name and no useful address.
                if let Some(name) = read_name(base, thunk + 2, image_size) {
                    for (target, replacement) in &table {
                        let replacement = *replacement;
                        if name == &target[..target.len() - 1] {
                            if *slot != replacement && write_slot(slot, replacement) {
                                patched += 1;
                                log_line(&format!(
                                    "patched {} in {}",
                                    String::from_utf8_lossy(name),
                                    module_name(module)
                                ));
                            }
                        }
                    }
                }
            }
            i += 1;
        }
    }
    patched
}

/// Read an import name, refusing to run past the end of the module.
unsafe fn read_name(base: *const u8, rva: usize, image_size: usize) -> Option<&'static [u8]> {
    if rva == 0 || rva >= image_size {
        return None;
    }
    let max = (image_size - rva).min(256);
    let bytes = std::slice::from_raw_parts(base.add(rva), max);
    let end = bytes.iter().position(|&b| b == 0)?;
    Some(&bytes[..end])
}

/// Overwrite one import slot, restoring the original page protection after.
unsafe fn write_slot(slot: *mut *const c_void, value: *const c_void) -> bool {
    let size = std::mem::size_of::<*const c_void>();
    let mut old: u32 = 0;
    if VirtualProtect(slot as *mut c_void, size, PAGE_READWRITE, &mut old) == 0 {
        return false;
    }
    *slot = value;
    let mut back: u32 = 0;
    VirtualProtect(slot as *mut c_void, size, old, &mut back);
    true
}

unsafe fn read_u16(base: *const u8, off: usize) -> u16 {
    std::ptr::read_unaligned(base.add(off) as *const u16)
}
unsafe fn read_u32(base: *const u8, off: usize) -> u32 {
    std::ptr::read_unaligned(base.add(off) as *const u32)
}
unsafe fn read_usize(base: *const u8, off: usize) -> usize {
    std::ptr::read_unaligned(base.add(off) as *const usize)
}

/// The policy, installed before any slot is patched.
static POLICY: std::sync::OnceLock<Policy> = std::sync::OnceLock::new();

pub(crate) fn policy() -> Option<&'static Policy> {
    POLICY.get()
}

pub fn set_policy(policy: Policy) {
    // Recorded before the table is built, because `targets()` asks whether
    // exit logging is on to decide which imports to install.
    crate::config::LOG_EXITS.store(policy.log_exits, Ordering::Release);
    let _ = POLICY.set(policy);
}

/// What a hooked entry point should do with one lookup.
///
/// Both kinds of redirect collapse to the same operation, because a hostname
/// target is handed to the real resolver as the name to look up rather than
/// resolved here. That keeps one code path, and it means a target that moves is
/// followed without the game restarting.
enum Decision {
    PassThrough,
    /// Call the real function with this name in place of the requested one.
    Substitute(String),
    Fail,
}

/// Decide one lookup, and say so in the log.
fn decide(host: &str) -> Decision {
    // Before the config is loaded the only safe answer is the one that changes
    // nothing. Saying so matters: a hook that is installed but has no policy
    // behaves exactly like no hook at all, and the log is the only place that
    // difference is visible.
    let Some(policy) = POLICY.get() else {
        log_line(&format!("{host} -> system, no policy loaded yet"));
        return Decision::PassThrough;
    };
    // An entry that moves ports has to know its addresses. One whose target
    // is an address knows it from the file; for a name, the name is looked up
    // here, each time, so a server that moves is followed.
    if let Some(index) = policy
        .server_for(host)
        .filter(|i| !policy.servers[*i].ports.is_empty())
    {
        match &policy.servers[index].to {
            Action::RedirectHost(target) => unsafe { note_server_addresses(target, index) },
            Action::System => unsafe { note_server_addresses(host, index) },
            _ => {}
        }
    }
    match policy.resolve(host) {
        Action::System => {
            log_line(&format!("{host} -> system"));
            Decision::PassThrough
        }
        Action::Block => {
            log_line(&format!("{host} -> blocked"));
            Decision::Fail
        }
        Action::Redirect(ip) => {
            log_line(&format!("{host} -> {ip}"));
            Decision::Substitute(ip.to_string())
        }
        Action::RedirectHost(target) => {
            log_line(&format!("{host} -> {target}, resolved as a name"));
            Decision::Substitute(target.clone())
        }
    }
}

/// Resolve a name and record its IPv4 addresses as a server entry's, for that
/// entry's port moves.
///
/// A second lookup rather than reading the game's result, because the result
/// arrives in a different structure for every resolver API, and for the
/// asynchronous one only after this hook has returned.
unsafe fn note_server_addresses(name: &str, server: usize) {
    let (Some(real), Some(free)) = (
        std::num::NonZeroUsize::new(REAL_GETADDRINFO.load(Ordering::Acquire)),
        std::num::NonZeroUsize::new(REAL_FREEADDRINFO.load(Ordering::Acquire)),
    ) else {
        return;
    };
    let real: GetAddrInfoAFn = std::mem::transmute(real.get());
    let free: unsafe extern "system" fn(*mut c_void) = std::mem::transmute(free.get());
    let Ok(node) = CString::new(name) else { return };
    // ADDRINFOA with only ai_family set: four ints, then the pointer-sized rest.
    let mut hints = [0u8; 64];
    hints[4..8].copy_from_slice(&(AF_INET as i32).to_le_bytes());
    let mut res: *mut c_void = std::ptr::null_mut();
    if real(
        node.as_ptr() as *const u8,
        std::ptr::null(),
        hints.as_ptr() as *const c_void,
        &mut res,
    ) != 0
    {
        return;
    }
    let ptr = std::mem::size_of::<usize>();
    let mut cur = res as *const u8;
    while !cur.is_null() {
        let family = std::ptr::read_unaligned(cur.add(4) as *const i32);
        let addr = std::ptr::read_unaligned(cur.add(16 + 2 * ptr) as *const *const u8);
        if family == AF_INET as i32 && !addr.is_null() {
            let octets = std::ptr::read_unaligned(addr.add(4) as *const [u8; 4]);
            crate::ports_hooks::add_server_address(std::net::Ipv4Addr::from(octets), server);
        }
        cur = std::ptr::read_unaligned(cur.add(16 + 3 * ptr) as *const *const u8);
    }
    free(res);
}

unsafe fn wsa_fail() -> i32 {
    let p = REAL_WSASETLASTERROR.load(Ordering::Acquire);
    if p != 0 {
        let f: WsaSetLastErrorFn = std::mem::transmute(p);
        f(WSAHOST_NOT_FOUND);
    }
    WSAHOST_NOT_FOUND
}

/// Replacement for `GetProcAddress`, so a run-time lookup is redirected too.
///
/// Only a request that resolves to exactly the function this hook replaces is
/// answered with the replacement. Matching on the name alone would hand our
/// address to a caller asking a different library for a same-named export.
/// Every export that takes part in name resolution, whether or not this hook
/// replaces it.
///
/// The split is deliberate. An export is **hooked** only when substituting a
/// name changes where traffic goes: the forward resolvers, and
/// `WSAConnectByName`, which resolves and connects in one call. Everything else
/// is **detected** and passed through untouched - the reverse lookups take an
/// address and return a name, so there is nothing to redirect and hooking them
/// would only add noise.
///
/// Detection is the part that matters for the next title. An unhooked resolver
/// is invisible afterwards, because the lookup then happens with no line in
/// this log at all, and absence reads as silence rather than as a gap. That is
/// precisely how PES 2013's use of `WSAAsyncGetHostByName` hid for a day.
///
/// The ordinals are ws2_32's and are stable across Windows versions; a game
/// that imports by ordinal carries no name at all, so without this a lookup is
/// just a number in a log nobody reads.
const RESOLVER_ORDINALS: &[(usize, &str)] = &[
    (51, "gethostbyaddr"),
    (52, "gethostbyname"),
    (102, "WSAAsyncGetHostByAddr"),
    (103, "WSAAsyncGetHostByName"),
    (105, "WSACancelAsyncRequest"),
];

const RESOLVER_NAMES: &[&str] = &[
    "getaddrinfo",
    "GetAddrInfoW",
    "GetAddrInfoExA",
    "GetAddrInfoExW",
    "gethostbyname",
    "gethostbyaddr",
    "WSAAsyncGetHostByName",
    "WSAAsyncGetHostByAddr",
    "WSAConnectByNameA",
    "WSAConnectByNameW",
    "WSALookupServiceBeginA",
    "WSALookupServiceBeginW",
    "WSALookupServiceNextA",
    "WSALookupServiceNextW",
    "DnsQuery_A",
    "DnsQuery_W",
    "DnsQuery_UTF8",
    "DnsQueryEx",
    "getnameinfo",
    "GetNameInfoW",
];

/// Log a name-resolving export that went through unreplaced.
unsafe fn warn_if_resolver(name: *const u8) {
    if (name as usize) >> 16 == 0 {
        let ordinal = name as usize;
        if let Some((_, known)) = RESOLVER_ORDINALS.iter().find(|(o, _)| *o == ordinal) {
            log_line(&format!(
                "UNHOOKED RESOLVER: ordinal {ordinal} ({known}) handed over unchanged"
            ));
        }
        return;
    }
    if let Ok(requested) = CStr::from_ptr(name as *const i8).to_str() {
        if RESOLVER_NAMES.contains(&requested) {
            log_line(&format!(
                "UNHOOKED RESOLVER: {requested} handed over unchanged"
            ));
        }
    }
}

unsafe extern "system" fn hook_getprocaddress(module: HMODULE, name: *const u8) -> FARPROC {
    let real: GetProcAddressFn = match REAL_GETPROCADDRESS.load(Ordering::Acquire) {
        0 => return std::ptr::null(),
        p => std::mem::transmute(p),
    };
    let result = real(module, name);
    if result.is_null() {
        return result;
    }
    // Decide from the address, not the request. An export can be asked for by
    // ordinal, in which case the pointer is a small integer rather than a
    // string, and an earlier version returned the real function for those -
    // which is the same blind spot that let PES 2017's ordinal-imported
    // `gethostbyname` through.
    // The stack walk that tells whether the caller is the game's own code is
    // paid only for a function whose hook is limited to the game's modules.
    let replacement = replacement_for(result, false)
        .or_else(|| replacement_for(result, true).filter(|_| caller_is_local()));
    let Some(replacement) = replacement else {
        return result;
    };

    // Only the log line needs the name, and only when there is one.
    if (name as usize) >> 16 == 0 {
        log_line(&format!(
            "redirected a run-time lookup by ordinal {}",
            name as usize
        ));
    } else if let Ok(requested) = CStr::from_ptr(name as *const i8).to_str() {
        log_line(&format!("redirected a run-time lookup of {requested}"));
    } else {
        log_line("redirected a run-time lookup of an unreadable name");
    }
    replacement
}

/// Replacement for `getaddrinfo`.
///
/// A redirect rewrites the node name to the address literal and calls the real
/// function, rather than building a result structure here. The caller frees the
/// result with `freeaddrinfo`, which only understands memory `ws2_32` itself
/// allocated, so synthesizing one would trade a working hook for a crash at
/// cleanup.
unsafe extern "system" fn hook_getaddrinfo(
    node: *const u8,
    service: *const u8,
    hints: *const c_void,
    res: *mut *mut c_void,
) -> i32 {
    let real: GetAddrInfoAFn = match REAL_GETADDRINFO.load(Ordering::Acquire) {
        0 => return WSAHOST_NOT_FOUND,
        p => std::mem::transmute(p),
    };
    if node.is_null() {
        return real(node, service, hints, res);
    }
    let Ok(host) = CStr::from_ptr(node as *const i8).to_str() else {
        return real(node, service, hints, res);
    };
    match decide(host) {
        Decision::PassThrough => real(node, service, hints, res),
        Decision::Fail => wsa_fail(),
        Decision::Substitute(name) => match CString::new(name) {
            Ok(name) => real(name.as_ptr() as *const u8, service, hints, res),
            Err(_) => real(node, service, hints, res),
        },
    }
}

/// Replacement for `GetAddrInfoW`, on the same substitution principle.
unsafe extern "system" fn hook_getaddrinfow(
    node: *const u16,
    service: *const u16,
    hints: *const c_void,
    res: *mut *mut c_void,
) -> i32 {
    let real: GetAddrInfoWFn = match REAL_GETADDRINFOW.load(Ordering::Acquire) {
        0 => return WSAHOST_NOT_FOUND,
        p => std::mem::transmute(p),
    };
    if node.is_null() {
        return real(node, service, hints, res);
    }
    let mut len = 0usize;
    while *node.add(len) != 0 {
        len += 1;
    }
    let wide = std::slice::from_raw_parts(node, len);
    let Ok(host) = String::from_utf16(wide) else {
        return real(node, service, hints, res);
    };
    match decide(&host) {
        Decision::PassThrough => real(node, service, hints, res),
        Decision::Fail => wsa_fail(),
        Decision::Substitute(name) => {
            let mut wide: Vec<u16> = name.encode_utf16().collect();
            wide.push(0);
            real(wide.as_ptr(), service, hints, res)
        }
    }
}

/// Replacement for `gethostbyname`.
///
/// Neither PES 2017 nor PES 2021 imports this (observed), but the older titles
/// this project targets resolve names through it, and the substitution trick
/// works here for the same reason: the returned `hostent` lives in `ws2_32`'s
/// own per-thread storage.
unsafe extern "system" fn hook_gethostbyname(node: *const u8) -> *mut c_void {
    let real: GetHostByNameFn = match REAL_GETHOSTBYNAME.load(Ordering::Acquire) {
        0 => return std::ptr::null_mut(),
        p => std::mem::transmute(p),
    };
    if node.is_null() {
        return real(node);
    }
    let Ok(host) = CStr::from_ptr(node as *const i8).to_str() else {
        return real(node);
    };
    let decision = decide(host);
    if !matches!(decision, Decision::PassThrough) {
        log_caller(&format!("gethostbyname({host})"));
    }
    match decision {
        Decision::PassThrough => real(node),
        Decision::Fail => {
            wsa_fail();
            std::ptr::null_mut()
        }
        Decision::Substitute(name) => match CString::new(name) {
            Ok(name) => real(name.as_ptr() as *const u8),
            Err(_) => real(node),
        },
    }
}

/// Replacement for `WSAAsyncGetHostByName`.
///
/// The asynchronous twin of `gethostbyname`, and the one PES 2013's NTL layer
/// actually calls: its resolver posts this with a 1024 byte
/// `MAXGETHOSTSTRUCT` buffer and waits for the completion message. Substituting
/// the name works for the same reason it does for the synchronous call - the
/// reply is written into the caller's own buffer, so nothing here has to
/// understand the result.
unsafe extern "system" fn hook_wsaasyncgethostbyname(
    window: *mut c_void,
    message: u32,
    node: *const u8,
    buf: *mut u8,
    buflen: i32,
) -> *mut c_void {
    let real: WsaAsyncGetHostByNameFn = match REAL_WSAASYNCGETHOSTBYNAME.load(Ordering::Acquire) {
        0 => return std::ptr::null_mut(),
        p => std::mem::transmute(p),
    };
    if node.is_null() {
        return real(window, message, node, buf, buflen);
    }
    let Ok(host) = CStr::from_ptr(node as *const i8).to_str() else {
        return real(window, message, node, buf, buflen);
    };
    match decide(host) {
        Decision::PassThrough => real(window, message, node, buf, buflen),
        Decision::Fail => {
            wsa_fail();
            std::ptr::null_mut()
        }
        Decision::Substitute(name) => match CString::new(name) {
            Ok(name) => real(window, message, name.as_ptr() as *const u8, buf, buflen),
            Err(_) => real(window, message, node, buf, buflen),
        },
    }
}

/// Read a NUL-terminated UTF-16 string into a `String`.
pub(crate) unsafe fn wide_to_string(p: *const u16) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let mut len = 0usize;
    while *p.add(len) != 0 {
        len += 1;
    }
    String::from_utf16(std::slice::from_raw_parts(p, len)).ok()
}

/// Decide for a narrow name and hand back the replacement to pass on, if any.
unsafe fn substitute_narrow(node: *const u8) -> Option<CString> {
    let host = CStr::from_ptr(node as *const i8).to_str().ok()?;
    match decide(host) {
        Decision::Substitute(name) => CString::new(name).ok(),
        _ => None,
    }
}

unsafe extern "system" fn hook_getaddrinfoexa(
    node: *const u8,
    service: *const u8,
    ns: u32,
    nspid: *mut c_void,
    hints: *const c_void,
    res: *mut *mut c_void,
    timeout: *mut c_void,
    overlapped: *mut c_void,
    routine: *mut c_void,
    handle: *mut c_void,
) -> i32 {
    let real: GetAddrInfoExAFn = match REAL_GETADDRINFOEXA.load(Ordering::Acquire) {
        0 => return WSAHOST_NOT_FOUND,
        p => std::mem::transmute(p),
    };
    let sub = if node.is_null() {
        None
    } else {
        substitute_narrow(node)
    };
    let n = sub
        .as_ref()
        .map(|c| c.as_ptr() as *const u8)
        .unwrap_or(node);
    real(
        n, service, ns, nspid, hints, res, timeout, overlapped, routine, handle,
    )
}

unsafe extern "system" fn hook_getaddrinfoexw(
    node: *const u16,
    service: *const u16,
    ns: u32,
    nspid: *mut c_void,
    hints: *const c_void,
    res: *mut *mut c_void,
    timeout: *mut c_void,
    overlapped: *mut c_void,
    routine: *mut c_void,
    handle: *mut c_void,
) -> i32 {
    let real: GetAddrInfoExWFn = match REAL_GETADDRINFOEXW.load(Ordering::Acquire) {
        0 => return WSAHOST_NOT_FOUND,
        p => std::mem::transmute(p),
    };
    let mut wide: Vec<u16>;
    let mut n = node;
    if let Some(host) = wide_to_string(node) {
        if let Decision::Substitute(name) = decide(&host) {
            wide = name.encode_utf16().collect();
            wide.push(0);
            n = wide.as_ptr();
            return real(
                n, service, ns, nspid, hints, res, timeout, overlapped, routine, handle,
            );
        }
    }
    real(
        n, service, ns, nspid, hints, res, timeout, overlapped, routine, handle,
    )
}

/// `WSAConnectByName` resolves and connects in one call, so leaving it unhooked
/// both hides the lookup and lets the connection go to the real address.
unsafe extern "system" fn hook_wsaconnectbynamea(
    sock: usize,
    node: *const u8,
    service: *const u8,
    local_len: *mut u32,
    local: *mut c_void,
    remote_len: *mut u32,
    remote: *mut c_void,
    timeout: *const c_void,
    overlapped: *mut c_void,
) -> i32 {
    let real: WsaConnectByNameAFn = match REAL_WSACONNECTBYNAMEA.load(Ordering::Acquire) {
        0 => return 0,
        p => std::mem::transmute(p),
    };
    let sub = if node.is_null() {
        None
    } else {
        substitute_narrow(node)
    };
    let n = sub
        .as_ref()
        .map(|c| c.as_ptr() as *const u8)
        .unwrap_or(node);
    real(
        sock, n, service, local_len, local, remote_len, remote, timeout, overlapped,
    )
}

unsafe extern "system" fn hook_wsaconnectbynamew(
    sock: usize,
    node: *const u16,
    service: *const u16,
    local_len: *mut u32,
    local: *mut c_void,
    remote_len: *mut u32,
    remote: *mut c_void,
    timeout: *const c_void,
    overlapped: *mut c_void,
) -> i32 {
    let real: WsaConnectByNameWFn = match REAL_WSACONNECTBYNAMEW.load(Ordering::Acquire) {
        0 => return 0,
        p => std::mem::transmute(p),
    };
    if let Some(host) = wide_to_string(node) {
        if let Decision::Substitute(name) = decide(&host) {
            let mut wide: Vec<u16> = name.encode_utf16().collect();
            wide.push(0);
            return real(
                sock,
                wide.as_ptr(),
                service,
                local_len,
                local,
                remote_len,
                remote,
                timeout,
                overlapped,
            );
        }
    }
    real(
        sock, node, service, local_len, local, remote_len, remote, timeout, overlapped,
    )
}

/// `DnsQuery_*` lives in dnsapi and never touches winsock, so nothing else here
/// would see it.
unsafe extern "system" fn hook_dnsquery_a(
    name: *const u8,
    ty: u16,
    opts: u32,
    extra: *mut c_void,
    results: *mut *mut c_void,
    reserved: *mut *mut c_void,
) -> i32 {
    let real: DnsQueryAFn = match REAL_DNSQUERYA.load(Ordering::Acquire) {
        0 => return -1,
        p => std::mem::transmute(p),
    };
    let sub = if name.is_null() {
        None
    } else {
        substitute_narrow(name)
    };
    let n = sub
        .as_ref()
        .map(|c| c.as_ptr() as *const u8)
        .unwrap_or(name);
    real(n, ty, opts, extra, results, reserved)
}

unsafe extern "system" fn hook_dnsquery_utf8(
    name: *const u8,
    ty: u16,
    opts: u32,
    extra: *mut c_void,
    results: *mut *mut c_void,
    reserved: *mut *mut c_void,
) -> i32 {
    let real: DnsQueryAFn = match REAL_DNSQUERYUTF8.load(Ordering::Acquire) {
        0 => return -1,
        p => std::mem::transmute(p),
    };
    let sub = if name.is_null() {
        None
    } else {
        substitute_narrow(name)
    };
    let n = sub
        .as_ref()
        .map(|c| c.as_ptr() as *const u8)
        .unwrap_or(name);
    real(n, ty, opts, extra, results, reserved)
}

unsafe extern "system" fn hook_dnsquery_w(
    name: *const u16,
    ty: u16,
    opts: u32,
    extra: *mut c_void,
    results: *mut *mut c_void,
    reserved: *mut *mut c_void,
) -> i32 {
    let real: DnsQueryWFn = match REAL_DNSQUERYW.load(Ordering::Acquire) {
        0 => return -1,
        p => std::mem::transmute(p),
    };
    if let Some(host) = wide_to_string(name) {
        if let Decision::Substitute(sub) = decide(&host) {
            let mut wide: Vec<u16> = sub.encode_utf16().collect();
            wide.push(0);
            return real(wide.as_ptr(), ty, opts, extra, results, reserved);
        }
    }
    real(name, ty, opts, extra, results, reserved)
}

/// Substitute the name inside a `WSAQUERYSET`.
///
/// Only `lpszServiceInstanceName` at +4 is touched, and only when an entry
/// matches; the caller's structure is restored before returning so nothing
/// downstream sees a pointer it did not supply. Namespace provider lookups are
/// how some titles resolve without touching `getaddrinfo` at all.
unsafe fn with_queryset_narrow<T>(qs: *mut c_void, f: impl FnOnce() -> T) -> T {
    if qs.is_null() {
        return f();
    }
    let slot = (qs as *mut u8).add(4) as *mut *const u8;
    let original = *slot;
    let mut replacement: Option<CString> = None;
    if !original.is_null() {
        replacement = substitute_narrow(original);
    }
    if let Some(ref c) = replacement {
        *slot = c.as_ptr() as *const u8;
    }
    let out = f();
    if replacement.is_some() {
        *slot = original;
    }
    out
}

unsafe extern "system" fn hook_wsalookupservicebegina(
    qs: *mut c_void,
    flags: u32,
    handle: *mut c_void,
) -> i32 {
    let real: WsaLookupServiceBeginAFn = match REAL_WSALOOKUPSERVICEBEGINA.load(Ordering::Acquire) {
        0 => return -1,
        p => std::mem::transmute(p),
    };
    with_queryset_narrow(qs, || real(qs, flags, handle))
}

unsafe extern "system" fn hook_wsalookupservicebeginw(
    qs: *mut c_void,
    flags: u32,
    handle: *mut c_void,
) -> i32 {
    let real: WsaLookupServiceBeginWFn = match REAL_WSALOOKUPSERVICEBEGINW.load(Ordering::Acquire) {
        0 => return -1,
        p => std::mem::transmute(p),
    };
    if !qs.is_null() {
        let slot = (qs as *mut u8).add(4) as *mut *const u16;
        let original = *slot;
        if let Some(host) = wide_to_string(original) {
            if let Decision::Substitute(name) = decide(&host) {
                let mut wide: Vec<u16> = name.encode_utf16().collect();
                wide.push(0);
                *slot = wide.as_ptr();
                let out = real(qs, flags, handle);
                *slot = original;
                return out;
            }
        }
    }
    real(qs, flags, handle)
}

/// `DnsQueryEx` keeps `QueryName` at +4 of its `DNS_QUERY_REQUEST`, as a
/// wide string. Same restore-afterwards discipline as the query set above.
unsafe extern "system" fn hook_dnsqueryex(
    request: *mut c_void,
    results: *mut c_void,
    cancel: *mut c_void,
) -> i32 {
    let real: DnsQueryExFn = match REAL_DNSQUERYEX.load(Ordering::Acquire) {
        0 => return -1,
        p => std::mem::transmute(p),
    };
    if !request.is_null() {
        let slot = (request as *mut u8).add(4) as *mut *const u16;
        let original = *slot;
        if let Some(host) = wide_to_string(original) {
            if let Decision::Substitute(name) = decide(&host) {
                let mut wide: Vec<u16> = name.encode_utf16().collect();
                wide.push(0);
                *slot = wide.as_ptr();
                let out = real(request, results, cancel);
                *slot = original;
                return out;
            }
        }
    }
    real(request, results, cancel)
}

/// Log an outbound connection, then make it.
///
/// The address is never changed, because a hook that redirected addresses as
/// well as names would make the log a description of itself. The port is
/// changed only by its server entry's `ports`, and the log says so. See [`crate::ports`].
unsafe extern "system" fn hook_connect(socket: usize, addr: *const c_void, len: i32) -> i32 {
    let moved = crate::ports_hooks::outbound(addr, len);
    let addr = match &moved {
        Some(sa) => sa as *const SOCKADDR_IN as *const c_void,
        None => addr,
    };
    if !addr.is_null() && len as usize >= std::mem::size_of::<crate::sys::SOCKADDR_IN>() {
        let sa = &*(addr as *const crate::sys::SOCKADDR_IN);
        if sa.family == crate::sys::AF_INET {
            let ip = sa.addr.to_ne_bytes();
            log_line(&format!(
                "connecting to {}.{}.{}.{}:{}",
                ip[0],
                ip[1],
                ip[2],
                ip[3],
                u16::from_be(sa.port),
            ));
        }
    }
    crate::ports_hooks::ensure_bound(socket);
    log_caller("connect");
    let real: ConnectFn = match REAL_CONNECT.load(Ordering::Acquire) {
        0 => return -1,
        p => std::mem::transmute(p),
    };
    real(socket, addr, len)
}
