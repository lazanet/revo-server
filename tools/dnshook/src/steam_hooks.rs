//! Tell a game it runs as a different Steam account.
//!
//! Set by `steam_id` in the config, or by `DNSHOOK_STEAM_ID` in the
//! environment, which wins and may be empty to mean the real account.
//!
//! For testing a server with two instances of one game on one machine, which
//! otherwise both sign in as the same account and look to the server like one
//! player twice. With `steam_id` set, the game's own `GetSteamID` returns that
//! id instead of the signed-in account's. Everything else about Steam is left
//! alone, so the overlay, friends and the authentication ticket are still the
//! real account's; a server that checks tickets against Steam will notice, and
//! this project's does not.
//!
//! # How
//!
//! The game reaches Steam through interface objects. PES 2021 fetches them with
//! `SteamInternal_FindOrCreateUserInterface`, which it imports by name
//! (observed, from its import table), and caches them from start-up, so this
//! hook is installed from `DllMain` with the registry hooks (see
//! `hook::patch_early`).
//!
//! PES 2017's older Steam API takes the other route (observed, from its import
//! table): `SteamInternal_CreateInterface` gives it the Steam client object,
//! and it asks that object's `GetISteamUser` - the sixth method of
//! `ISteamClient`, after the pipe and user management - for the user
//! interface. So that export is hooked too, and the client object gets the
//! same treatment with that one method replaced: the user interface it returns
//! is patched as below before the game sees it.
//!
//! PES 2015 and PES 2016 use the older flat accessors (observed, from their
//! import tables and their `steam_api.dll` exports): they import `SteamUser`,
//! which takes no arguments and returns the `ISteamUser*` the DLL cached when
//! `SteamAPI_Init` ran, and neither export above exists. `SteamUser` is hooked
//! the same way and its result gets the same treatment. The interface version
//! is not passed, so it is fixed by the SDK the DLL belongs to: the unmodified
//! `steam_api.dll` of both titles carries the string `SteamUser017` and no
//! other `SteamUser` version (read from the DLLs). `GetSteamID` is slot 2 in
//! that SDK: its flat `SteamAPI_ISteamUser_GetSteamID` export loads the object's
//! table and calls the entry at offset 8, while `BLoggedOn` calls offset 4 and
//! `GetHSteamUser` offset 0 (read from the export's code in PES 2016's DLL).
//! That the same SDK's flat thunks match `SteamUser017` is inferred from both
//! belonging to one SDK release.
//!
//! PES 2016 also checks the id against the one inside its encrypted app
//! ticket (read from the executable: it decrypts the ticket, reads the id with
//! `SteamEncryptedAppTicket_GetTicketSteamID`, then compares it with
//! `GetSteamID`'s result and sets a failure flag on a mismatch; the process
//! then ends without a dialog, observed with `steam_id` set and no ticket
//! hook). `GetTicketSteamID` is therefore hooked to report the same id, so the
//! two agree. `GetSteamID` itself already uses the convention the game's own
//! calls use: the flat `SteamAPI_ISteamUser_GetSteamID` export pushes a return
//! pointer, loads `this` into ecx, calls table offset 8 and does not pop the
//! argument, so the callee pops it (`ret 4`) and writes the id through the
//! pointer, which the replacement does (read from PES 2016's DLL and from the
//! game's own call at the comparison).
//!
//! When the game asks for `SteamUserNNN`, the object it is given gets a copy of
//! its method table with one entry changed: `GetSteamID`, the third method of
//! `ISteamUser` after `GetHSteamUser` and `BLoggedOn`. The object's own pointer
//! is pointed at the copy; every other method is still Steam's, called with
//! Steam's own object, so nothing else changes.
//!
//! `GetSteamID` returns a `CSteamID`, a class, and a member function returning a
//! class takes a hidden pointer to the return slot after `this` in the Windows
//! calling conventions. The compatibility layer's bridge to the Linux Steam client declares it
//! exactly that way.

use std::ffi::{c_void, CStr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::hook::{capture as capture_one, policy, Hook};
use crate::log::log_line;
use crate::steam_names::{
    is_user_interface, FLAT_USER_VERSION, GET_AUTH_SESSION_TICKET, GET_ENCRYPTED_APP_TICKET,
    GET_STEAM_ID,
};
use crate::sys::*;

static REAL_FIND_OR_CREATE: AtomicUsize = AtomicUsize::new(0);
static REAL_CREATE_INTERFACE: AtomicUsize = AtomicUsize::new(0);
static REAL_STEAM_USER: AtomicUsize = AtomicUsize::new(0);
static REAL_TICKET_STEAM_ID: AtomicUsize = AtomicUsize::new(0);
/// The client object's own `GetISteamUser`, called by the replacement.
static REAL_GET_ISTEAMUSER: AtomicUsize = AtomicUsize::new(0);
static FAKE_ID: AtomicU64 = AtomicU64::new(0);
/// The secret a non-Steam identity signs its tickets with. See `nonsteam.rs`.
static SECRET: OnceLock<String> = OnceLock::new();
static TICKET_COUNTER: AtomicU64 = AtomicU64::new(0);
/// Per interface object, the original `GetAuthSessionTicket` and
/// `GetEncryptedAppTicket`: objects of different interface versions have
/// different ones, so a single global would call the wrong function.
static REAL_TICKETS: Mutex<Vec<(usize, usize, usize)>> = Mutex::new(Vec::new());
/// Objects already given the copied table, so asking twice patches once.
static PATCHED: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// `GetISteamUser`'s index in `ISteamClient`'s method table.
const GET_ISTEAMUSER: usize = 5;
/// How many entries to copy. `ISteamUser` has about 32; the copy is clamped to
/// the memory region the table sits in, so a longer count cannot read past it.
const SLOTS: usize = 64;

#[cfg(target_pointer_width = "64")]
const STEAM_API: &[u8] = b"steam_api64.dll\0";
#[cfg(target_pointer_width = "64")]
const TICKET_DLL: &[u8] = b"sdkencryptedappticket64.dll\0";
#[cfg(target_pointer_width = "32")]
const TICKET_DLL: &[u8] = b"sdkencryptedappticket.dll\0";
#[cfg(target_pointer_width = "32")]
const STEAM_API: &[u8] = b"steam_api.dll\0";

pub(crate) fn capture() -> Vec<Hook> {
    let Some(id) = policy().and_then(|p| p.steam_id) else {
        return Vec::new();
    };
    FAKE_ID.store(id, Ordering::Release);
    if let Some(secret) = policy().and_then(|p| p.steam_secret.clone()) {
        let _ = SECRET.set(secret);
        log_line("steam: the Steam session ticket will be replaced by a signed non-Steam ticket");
    }
    unsafe {
        let module = GetModuleHandleA(STEAM_API.as_ptr());
        if module.is_null() {
            log_line("steam: steam_api is not loaded; the Steam id is left alone");
            return Vec::new();
        }
        let hooks: Vec<Hook> = [
            capture_one(
                module,
                b"SteamInternal_FindOrCreateUserInterface\0",
                &REAL_FIND_OR_CREATE,
                hook_find_or_create as *const () as usize,
                true,
            ),
            capture_one(
                module,
                b"SteamInternal_CreateInterface\0",
                &REAL_CREATE_INTERFACE,
                hook_create_interface as *const () as usize,
                true,
            ),
            capture_one(
                module,
                b"SteamUser\0",
                &REAL_STEAM_USER,
                hook_steam_user as *const () as usize,
                true,
            ),
        ]
        .into_iter()
        .flatten()
        .collect();
        if REAL_STEAM_USER.load(Ordering::Acquire) != 0 {
            log_line(&format!("steam: SteamUser hooked, id {id}"));
        }
        let mut hooks = hooks;
        let ticket = GetModuleHandleA(TICKET_DLL.as_ptr());
        if !ticket.is_null() {
            if let Some(h) = capture_one(
                ticket,
                b"SteamEncryptedAppTicket_GetTicketSteamID\0",
                &REAL_TICKET_STEAM_ID,
                hook_ticket_steam_id as *const () as usize,
                true,
            ) {
                log_line(&format!("steam: GetTicketSteamID hooked, id {id}"));
                hooks.push(h);
            }
        }
        match hooks.len() {
            0 => log_line("steam: no Steam interface export to hook; the Steam id is left alone"),
            _ => log_line(&format!("steam: the game will be told it is Steam id {id}")),
        }
        hooks
    }
}

type FindOrCreateFn = unsafe extern "C" fn(i32, *const u8) -> *mut c_void;

unsafe extern "C" fn hook_find_or_create(user: i32, version: *const u8) -> *mut c_void {
    let real: FindOrCreateFn = std::mem::transmute(REAL_FIND_OR_CREATE.load(Ordering::Acquire));
    let interface = real(user, version);
    if !interface.is_null() && !version.is_null() {
        let name = CStr::from_ptr(version as *const i8).to_bytes();
        // `SteamUser` followed by a version number, which is not
        // `SteamUserStats`.
        if is_user_interface(name) {
            give_fake_identity(interface, &String::from_utf8_lossy(name));
        }
    }
    interface
}

unsafe extern "C" fn hook_steam_user() -> *mut c_void {
    type Real = unsafe extern "C" fn() -> *mut c_void;
    let real: Real = std::mem::transmute(REAL_STEAM_USER.load(Ordering::Acquire));
    let interface = real();
    if !interface.is_null() {
        give_fake_identity(interface, FLAT_USER_VERSION);
    }
    interface
}

/// `SteamEncryptedAppTicket_GetTicketSteamID(ticket, size, CSteamID *out)`,
/// a plain C function.
unsafe extern "C" fn hook_ticket_steam_id(_ticket: *const u8, _size: u32, out: *mut u64) {
    if !out.is_null() {
        *out = FAKE_ID.load(Ordering::Acquire);
    }
}

type CreateInterfaceFn = unsafe extern "C" fn(*const u8) -> *mut c_void;

unsafe extern "C" fn hook_create_interface(version: *const u8) -> *mut c_void {
    let real: CreateInterfaceFn =
        std::mem::transmute(REAL_CREATE_INTERFACE.load(Ordering::Acquire));
    let interface = real(version);
    if !interface.is_null() && !version.is_null() {
        let name = CStr::from_ptr(version as *const i8).to_bytes();
        if name.starts_with(b"SteamClient") && name.get(11).is_some_and(u8::is_ascii_digit) {
            replace_method(
                interface,
                &String::from_utf8_lossy(name),
                GET_ISTEAMUSER,
                get_isteamuser as *const () as usize,
                Some(&REAL_GET_ISTEAMUSER),
            );
        } else if is_user_interface(name) {
            give_fake_identity(interface, &String::from_utf8_lossy(name));
        }
    }
    interface
}

#[cfg(target_pointer_width = "32")]
unsafe extern "thiscall" fn get_isteamuser(
    this: *mut c_void,
    user: i32,
    pipe: i32,
    version: *const u8,
) -> *mut c_void {
    type Real = unsafe extern "thiscall" fn(*mut c_void, i32, i32, *const u8) -> *mut c_void;
    let real: Real = std::mem::transmute(REAL_GET_ISTEAMUSER.load(Ordering::Acquire));
    let interface = real(this, user, pipe, version);
    if !interface.is_null() && !version.is_null() {
        give_fake_identity(
            interface,
            &CStr::from_ptr(version as *const i8).to_string_lossy(),
        );
    }
    interface
}

#[cfg(target_pointer_width = "64")]
unsafe extern "system" fn get_isteamuser(
    this: *mut c_void,
    user: i32,
    pipe: i32,
    version: *const u8,
) -> *mut c_void {
    type Real = unsafe extern "system" fn(*mut c_void, i32, i32, *const u8) -> *mut c_void;
    let real: Real = std::mem::transmute(REAL_GET_ISTEAMUSER.load(Ordering::Acquire));
    let interface = real(this, user, pipe, version);
    if !interface.is_null() && !version.is_null() {
        give_fake_identity(
            interface,
            &CStr::from_ptr(version as *const i8).to_string_lossy(),
        );
    }
    interface
}

unsafe fn give_fake_identity(interface: *mut c_void, version: &str) {
    let mut slots = vec![(GET_STEAM_ID, get_steam_id as *const () as usize)];
    if SECRET.get().is_some() {
        slots.push((
            GET_AUTH_SESSION_TICKET,
            auth_session_ticket as *const () as usize,
        ));
        slots.push((
            GET_ENCRYPTED_APP_TICKET,
            encrypted_app_ticket as *const () as usize,
        ));
    }
    let Some(originals) = replace_methods(interface, version, &slots) else {
        return;
    };
    if let (Some(auth), Some(encrypted)) = (originals.get(1), originals.get(2)) {
        if let Ok(mut reals) = REAL_TICKETS.lock() {
            reals.push((interface as usize, *auth, *encrypted));
        }
    }
    log_line(&format!(
        "steam: {version} now reports Steam id {}",
        FAKE_ID.load(Ordering::Acquire)
    ));
}

/// Point `interface` at a copy of its method table with entry `slot` replaced,
/// keeping the original in `real` when given. Once per object.
unsafe fn replace_method(
    interface: *mut c_void,
    version: &str,
    slot: usize,
    replacement: usize,
    real: Option<&AtomicUsize>,
) -> bool {
    let Some(originals) = replace_methods(interface, version, &[(slot, replacement)]) else {
        return false;
    };
    if let (Some(real), Some(original)) = (real, originals.first()) {
        real.store(*original, Ordering::Release);
    }
    true
}

/// Point `interface` at a copy of its method table with each `(slot,
/// replacement)` entry replaced, and return the originals in the same order.
/// Once per object: `None` if it was already patched or could not be.
unsafe fn replace_methods(
    interface: *mut c_void,
    version: &str,
    replacements: &[(usize, usize)],
) -> Option<Vec<usize>> {
    let Ok(mut patched) = PATCHED.lock() else {
        return None;
    };
    if patched.contains(&(interface as usize)) {
        return None;
    }
    let vptr = interface as *mut *const usize;
    let table = *vptr;
    let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
    if table.is_null()
        || VirtualQuery(
            table as *const c_void,
            &mut info,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        ) == 0
    {
        log_line(&format!(
            "steam: {version} has no readable method table; left alone"
        ));
        return None;
    }
    let region_end = info.base as usize + info.region_size;
    let slots = ((region_end - table as usize) / std::mem::size_of::<usize>()).min(SLOTS);
    if replacements.iter().any(|(slot, _)| *slot >= slots) {
        log_line(&format!(
            "steam: {version}'s method table is too short; left alone"
        ));
        return None;
    }
    let mut copy: Vec<usize> = (0..slots).map(|i| *table.add(i)).collect();
    let originals: Vec<usize> = replacements
        .iter()
        .map(|(slot, replacement)| std::mem::replace(&mut copy[*slot], *replacement))
        .collect();
    let copy = Box::leak(copy.into_boxed_slice()).as_ptr();

    let mut old = 0u32;
    if VirtualProtect(
        vptr as *mut c_void,
        std::mem::size_of::<usize>(),
        PAGE_READWRITE,
        &mut old,
    ) == 0
    {
        log_line(&format!(
            "steam: {version} could not be changed; left alone"
        ));
        return None;
    }
    *vptr = copy;
    let mut back = 0u32;
    VirtualProtect(
        vptr as *mut c_void,
        std::mem::size_of::<usize>(),
        old,
        &mut back,
    );
    patched.push(interface as usize);
    Some(originals)
}

/// The ticket text for this call, written into the game's buffer. `false`
/// leaves the buffer as Steam filled it.
unsafe fn write_ticket(buffer: *mut u8, capacity: i32, length: *mut u32, via: &str) -> bool {
    let Some(secret) = SECRET.get() else {
        return false;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let nonce = crate::nonsteam::nonce(
        secret,
        now.as_nanos(),
        TICKET_COUNTER.fetch_add(1, Ordering::AcqRel),
    );
    let ticket = crate::nonsteam::build_ticket(
        FAKE_ID.load(Ordering::Acquire),
        secret,
        now.as_secs(),
        &nonce,
    );
    if buffer.is_null() || capacity < 0 || (capacity as usize) < ticket.len() {
        log_line(&format!(
            "steam: {via} offered {capacity} bytes, the ticket needs {}; left alone",
            ticket.len()
        ));
        return false;
    }
    std::ptr::copy_nonoverlapping(ticket.as_ptr(), buffer, ticket.len());
    if !length.is_null() {
        *length = ticket.len() as u32;
    }
    log_line(&format!(
        "steam: {via} answered with a {}-byte non-Steam ticket (capacity {capacity})",
        ticket.len()
    ));
    true
}

fn real_ticket_functions(this: *mut c_void) -> (usize, usize) {
    REAL_TICKETS
        .lock()
        .ok()
        .and_then(|reals| {
            reals
                .iter()
                .find(|(object, _, _)| *object == this as usize)
                .map(|(_, auth, encrypted)| (*auth, *encrypted))
        })
        .unwrap_or((0, 0))
}

#[cfg(target_pointer_width = "64")]
type TicketFn = unsafe extern "system" fn(*mut c_void, *mut u8, i32, *mut u32) -> u32;
#[cfg(target_pointer_width = "32")]
type TicketFn = unsafe extern "thiscall" fn(*mut c_void, *mut u8, i32, *mut u32) -> u32;

/// `GetAuthSessionTicket(void *ticket, int capacity, uint32 *length)`, which
/// returns the ticket's handle (0 is invalid). Steam's own is still called, so
/// the handle is a real one that `CancelAuthTicket` can take; its bytes are
/// then replaced.
#[cfg(target_pointer_width = "64")]
unsafe extern "system" fn auth_session_ticket(
    this: *mut c_void,
    buffer: *mut u8,
    capacity: i32,
    length: *mut u32,
) -> u32 {
    auth_session_ticket_impl(this, buffer, capacity, length)
}

#[cfg(target_pointer_width = "32")]
unsafe extern "thiscall" fn auth_session_ticket(
    this: *mut c_void,
    buffer: *mut u8,
    capacity: i32,
    length: *mut u32,
) -> u32 {
    auth_session_ticket_impl(this, buffer, capacity, length)
}

unsafe fn auth_session_ticket_impl(
    this: *mut c_void,
    buffer: *mut u8,
    capacity: i32,
    length: *mut u32,
) -> u32 {
    let (real, _) = real_ticket_functions(this);
    let handle = if real != 0 {
        std::mem::transmute::<usize, TicketFn>(real)(this, buffer, capacity, length)
    } else {
        0
    };
    if write_ticket(buffer, capacity, length, "GetAuthSessionTicket") && handle == 0 {
        return 1;
    }
    handle
}

/// `GetEncryptedAppTicket(void *ticket, int capacity, uint32 *length)`, a bool.
#[cfg(target_pointer_width = "64")]
unsafe extern "system" fn encrypted_app_ticket(
    this: *mut c_void,
    buffer: *mut u8,
    capacity: i32,
    length: *mut u32,
) -> u32 {
    encrypted_app_ticket_impl(this, buffer, capacity, length)
}

#[cfg(target_pointer_width = "32")]
unsafe extern "thiscall" fn encrypted_app_ticket(
    this: *mut c_void,
    buffer: *mut u8,
    capacity: i32,
    length: *mut u32,
) -> u32 {
    encrypted_app_ticket_impl(this, buffer, capacity, length)
}

unsafe fn encrypted_app_ticket_impl(
    this: *mut c_void,
    buffer: *mut u8,
    capacity: i32,
    length: *mut u32,
) -> u32 {
    let (_, real) = real_ticket_functions(this);
    let ok = if real != 0 {
        std::mem::transmute::<usize, TicketFn>(real)(this, buffer, capacity, length)
    } else {
        0
    };
    if write_ticket(buffer, capacity, length, "GetEncryptedAppTicket") {
        return 1;
    }
    ok
}

#[cfg(target_pointer_width = "64")]
unsafe extern "system" fn get_steam_id(_this: *mut c_void, ret: *mut u64) -> *mut u64 {
    *ret = FAKE_ID.load(Ordering::Acquire);
    ret
}

#[cfg(target_pointer_width = "32")]
unsafe extern "thiscall" fn get_steam_id(_this: *mut c_void, ret: *mut u64) -> *mut u64 {
    *ret = FAKE_ID.load(Ordering::Acquire);
    ret
}
