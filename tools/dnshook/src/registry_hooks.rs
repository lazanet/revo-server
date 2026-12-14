//! The advapi32 hooks behind [`crate::registry`].
//!
//! Patched into the game's own modules only. A virtual key is a handle this
//! hook makes up: an odd number, which no real registry handle is (kernel
//! handles are multiples of four, and the predefined roots are fixed
//! constants), so a made-up handle can never be mistaken for a real one or
//! the other way round.
//!
//! Every function that takes a key handle is hooked, not only open and query:
//! a made-up handle reaching the real advapi32 would fail with
//! `ERROR_INVALID_HANDLE`, which a game reports as a broken install.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_void, CStr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::hook::{capture as capture_one, policy, wide_to_string, Hook};
use crate::log::log_line;
use crate::registry::{
    copy_out, join, predefined_root, root_handle, RegValue, Standing, VirtualRegistry,
};
use crate::sys::*;

const ERROR_SUCCESS: i32 = 0;
const ERROR_FILE_NOT_FOUND: i32 = 2;
const ERROR_ACCESS_DENIED: i32 = 5;
const ERROR_INVALID_PARAMETER: i32 = 87;
const ERROR_MORE_DATA: i32 = 234;
const ERROR_NO_MORE_ITEMS: i32 = 259;
const ERROR_UNSUPPORTED_TYPE: i32 = 1630;
/// `REG_OPENED_EXISTING_KEY`, what a create reports for a key that exists.
const REG_OPENED_EXISTING_KEY: u32 = 2;
/// `MAXIMUM_ALLOWED`, for probing a key a legacy create names without a mask.
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;

struct State {
    reg: VirtualRegistry,
    /// Made-up handle to the path it stands for.
    fake: HashMap<usize, String>,
    /// Real handles opened on keys above a configured one, so a later open
    /// relative to them can be recognised.
    real: HashMap<usize, String>,
    next: usize,
    /// Value reads already logged, so a game polling a value does not flood.
    logged: HashSet<String>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: std::sync::OnceLock<Mutex<State>> = std::sync::OnceLock::new();
    STATE
        .get_or_init(|| {
            Mutex::new(State {
                reg: policy().map(|p| p.registry.clone()).unwrap_or_default(),
                fake: HashMap::new(),
                real: HashMap::new(),
                next: 0x5ec0_0001,
                logged: HashSet::new(),
            })
        })
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn log_all() -> bool {
    policy().is_some_and(|p| p.log_registry)
}

macro_rules! reals {
    ($($name:ident),* $(,)?) => { $(static $name: AtomicUsize = AtomicUsize::new(0);)* };
}
reals!(
    OPENKEYEXA,
    OPENKEYEXW,
    OPENKEYA,
    OPENKEYW,
    CREATEKEYEXA,
    CREATEKEYEXW,
    CREATEKEYA,
    CREATEKEYW,
    QUERYVALUEEXA,
    QUERYVALUEEXW,
    QUERYVALUEA,
    QUERYVALUEW,
    GETVALUEA,
    GETVALUEW,
    SETVALUEEXA,
    SETVALUEEXW,
    DELETEVALUEA,
    DELETEVALUEW,
    ENUMVALUEA,
    ENUMVALUEW,
    QUERYINFOKEYA,
    QUERYINFOKEYW,
    ENUMKEYEXA,
    ENUMKEYEXW,
    ENUMKEYA,
    ENUMKEYW,
    CLOSEKEY,
    SHGETVALUEA,
    SHGETVALUEW,
    SHQUERYVALUEEXA,
    SHQUERYVALUEEXW,
    SHREGGETVALUEA,
    SHREGGETVALUEW,
    QUERYMULTIPLEA,
    QUERYMULTIPLEW,
);

/// The registry hooks, or `None` when advapi32 is not loaded and `load` says
/// not to load it (from `DllMain`, where loading a library is not safe).
pub(crate) fn capture(load: bool) -> Option<Vec<Hook>> {
    let wanted = policy().is_some_and(|p| !p.registry.is_empty() || p.log_registry);
    if !wanted {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    unsafe {
        let mut advapi = GetModuleHandleA(b"advapi32.dll\0".as_ptr());
        if advapi.is_null() && load {
            advapi = LoadLibraryA(b"advapi32.dll\0".as_ptr());
        }
        if advapi.is_null() {
            return None;
        }
        let hooks: [(&'static [u8], &'static AtomicUsize, usize); 27] = [
            (
                b"RegOpenKeyExA\0",
                &OPENKEYEXA,
                open_key_ex_a as *const () as usize,
            ),
            (
                b"RegOpenKeyExW\0",
                &OPENKEYEXW,
                open_key_ex_w as *const () as usize,
            ),
            (
                b"RegOpenKeyA\0",
                &OPENKEYA,
                open_key_a as *const () as usize,
            ),
            (
                b"RegOpenKeyW\0",
                &OPENKEYW,
                open_key_w as *const () as usize,
            ),
            (
                b"RegCreateKeyExA\0",
                &CREATEKEYEXA,
                create_key_ex_a as *const () as usize,
            ),
            (
                b"RegCreateKeyExW\0",
                &CREATEKEYEXW,
                create_key_ex_w as *const () as usize,
            ),
            (
                b"RegCreateKeyA\0",
                &CREATEKEYA,
                create_key_a as *const () as usize,
            ),
            (
                b"RegCreateKeyW\0",
                &CREATEKEYW,
                create_key_w as *const () as usize,
            ),
            (
                b"RegQueryValueExA\0",
                &QUERYVALUEEXA,
                query_value_ex_a as *const () as usize,
            ),
            (
                b"RegQueryValueExW\0",
                &QUERYVALUEEXW,
                query_value_ex_w as *const () as usize,
            ),
            (
                b"RegQueryValueA\0",
                &QUERYVALUEA,
                query_value_a as *const () as usize,
            ),
            (
                b"RegQueryValueW\0",
                &QUERYVALUEW,
                query_value_w as *const () as usize,
            ),
            (
                b"RegGetValueA\0",
                &GETVALUEA,
                get_value_a as *const () as usize,
            ),
            (
                b"RegGetValueW\0",
                &GETVALUEW,
                get_value_w as *const () as usize,
            ),
            (
                b"RegSetValueExA\0",
                &SETVALUEEXA,
                set_value_ex_a as *const () as usize,
            ),
            (
                b"RegSetValueExW\0",
                &SETVALUEEXW,
                set_value_ex_w as *const () as usize,
            ),
            (
                b"RegDeleteValueA\0",
                &DELETEVALUEA,
                delete_value_a as *const () as usize,
            ),
            (
                b"RegDeleteValueW\0",
                &DELETEVALUEW,
                delete_value_w as *const () as usize,
            ),
            (
                b"RegEnumValueA\0",
                &ENUMVALUEA,
                enum_value_a as *const () as usize,
            ),
            (
                b"RegEnumValueW\0",
                &ENUMVALUEW,
                enum_value_w as *const () as usize,
            ),
            (
                b"RegQueryInfoKeyA\0",
                &QUERYINFOKEYA,
                query_info_key_a as *const () as usize,
            ),
            (
                b"RegQueryInfoKeyW\0",
                &QUERYINFOKEYW,
                query_info_key_w as *const () as usize,
            ),
            (
                b"RegEnumKeyExA\0",
                &ENUMKEYEXA,
                enum_key_ex_a as *const () as usize,
            ),
            (
                b"RegEnumKeyExW\0",
                &ENUMKEYEXW,
                enum_key_ex_w as *const () as usize,
            ),
            (
                b"RegEnumKeyA\0",
                &ENUMKEYA,
                enum_key_a as *const () as usize,
            ),
            (
                b"RegEnumKeyW\0",
                &ENUMKEYW,
                enum_key_w as *const () as usize,
            ),
            (b"RegCloseKey\0", &CLOSEKEY, close_key as *const () as usize),
        ];
        for (name, real, replacement) in hooks {
            out.extend(capture_one(advapi, name, real, replacement, true));
        }
        // shlwapi's registry helpers call advapi32 from inside shlwapi, which
        // this overlay does not patch, so a game importing them would read the
        // machine's registry past every hook above. RegQueryMultipleValues is
        // advapi32's, and not in the list above only because few games use it.
        let mut shlwapi = GetModuleHandleA(b"shlwapi.dll\0".as_ptr());
        if shlwapi.is_null() && load {
            shlwapi = LoadLibraryA(b"shlwapi.dll\0".as_ptr());
        }
        let extra: [(HMODULE, &'static [u8], &'static AtomicUsize, usize); 8] = [
            (
                shlwapi,
                b"SHGetValueA\0",
                &SHGETVALUEA,
                sh_get_value_a as *const () as usize,
            ),
            (
                shlwapi,
                b"SHGetValueW\0",
                &SHGETVALUEW,
                sh_get_value_w as *const () as usize,
            ),
            (
                shlwapi,
                b"SHQueryValueExA\0",
                &SHQUERYVALUEEXA,
                sh_query_value_ex_a as *const () as usize,
            ),
            (
                shlwapi,
                b"SHQueryValueExW\0",
                &SHQUERYVALUEEXW,
                sh_query_value_ex_w as *const () as usize,
            ),
            (
                shlwapi,
                b"SHRegGetValueA\0",
                &SHREGGETVALUEA,
                sh_reg_get_value_a as *const () as usize,
            ),
            (
                shlwapi,
                b"SHRegGetValueW\0",
                &SHREGGETVALUEW,
                sh_reg_get_value_w as *const () as usize,
            ),
            (
                advapi,
                b"RegQueryMultipleValuesA\0",
                &QUERYMULTIPLEA,
                query_multiple_a as *const () as usize,
            ),
            (
                advapi,
                b"RegQueryMultipleValuesW\0",
                &QUERYMULTIPLEW,
                query_multiple_w as *const () as usize,
            ),
        ];
        for (module, name, real, replacement) in extra {
            out.extend(capture_one(module, name, real, replacement, true));
        }
    }
    log_line(&format!(
        "registry: {} functions hooked in the game's own modules",
        out.len()
    ));
    Some(out)
}

unsafe fn read_arg(p: *const u8, wide: bool) -> String {
    if p.is_null() {
        return String::new();
    }
    if wide {
        wide_to_string(p as *const u16).unwrap_or_default()
    } else {
        CStr::from_ptr(p as *const i8)
            .to_string_lossy()
            .into_owned()
    }
}

/// The path a handle stands for, and whether it is made up.
fn base_of(st: &State, hkey: usize) -> Option<(String, bool)> {
    if let Some(root) = predefined_root(hkey) {
        return Some((root.to_string(), false));
    }
    if let Some(path) = st.fake.get(&hkey) {
        return Some((path.clone(), true));
    }
    st.real.get(&hkey).map(|p| (p.clone(), false))
}

fn fake_path(hkey: usize) -> Option<String> {
    state().fake.get(&hkey).cloned()
}

enum Plan {
    /// Not ours: the real function, unchanged.
    Real(Option<String>),
    /// A virtual key that exists.
    Fake(String),
    NotFound(String),
    /// A create outside the configuration, under a key that is only virtual.
    Denied(String),
    /// Above a configured key: real where the machine has it, made up where not.
    Probe(String),
}

fn plan(hkey: usize, sub: &str, create: bool) -> Plan {
    let mut st = state();
    let Some((base, made_up)) = base_of(&st, hkey) else {
        return Plan::Real(None);
    };
    let path = join(&base, sub);
    match st.reg.standing(&path) {
        Standing::Virtual if st.reg.exists(&path) || (create && st.reg.create(&path)) => {
            Plan::Fake(path)
        }
        Standing::Virtual => Plan::NotFound(path),
        Standing::Ancestor if made_up => Plan::Fake(path),
        Standing::Ancestor => Plan::Probe(path),
        Standing::Unrelated if made_up && create => Plan::Denied(path),
        Standing::Unrelated if made_up => Plan::NotFound(path),
        Standing::Unrelated => Plan::Real(Some(path)),
    }
}

/// `KEY_READ`, all an overlay needs from the machine's own key.
const KEY_READ: u32 = 0x2_0019;

/// Read the machine's own values for a virtual `path` into the overlay, once
/// (see [`VirtualRegistry::import`]). Opened by absolute path through the real
/// advapi32, so a made-up handle never reaches it. Returns whether the key
/// exists, in the config or on the machine.
unsafe fn import_real(path: &str) -> bool {
    if !state().reg.needs_import(path) {
        return state().reg.exists(path);
    }
    let real_values = (|| {
        let (root, rest) = path.split_once('\\')?;
        let root = root_handle(root)?;
        let open: OpenExFn = real(&OPENKEYEXW);
        let enumerate: unsafe extern "system" fn(
            usize,
            u32,
            *mut u8,
            *mut u32,
            *mut u32,
            *mut u32,
            *mut u8,
            *mut u32,
        ) -> i32 = real(&ENUMVALUEW);
        let close: unsafe extern "system" fn(usize) -> i32 = real(&CLOSEKEY);
        let wide: Vec<u16> = rest.encode_utf16().chain(std::iter::once(0)).collect();
        let mut handle = 0usize;
        if open(root, wide.as_ptr() as *const u8, 0, KEY_READ, &mut handle) != ERROR_SUCCESS {
            return None;
        }
        let mut values = Vec::new();
        let mut name = vec![0u16; 16_384];
        let mut data = vec![0u8; 65_536];
        for index in 0.. {
            let mut name_len = name.len() as u32;
            let mut data_len = data.len() as u32;
            let mut kind = 0u32;
            let rc = enumerate(
                handle,
                index,
                name.as_mut_ptr() as *mut u8,
                &mut name_len,
                std::ptr::null_mut(),
                &mut kind,
                data.as_mut_ptr(),
                &mut data_len,
            );
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc != ERROR_SUCCESS {
                continue;
            }
            let value_name = String::from_utf16_lossy(&name[..name_len as usize]);
            values.push((
                value_name,
                RegValue::from_bytes(kind, &data[..data_len as usize], true),
            ));
        }
        close(handle);
        Some(values)
    })();
    let found = real_values.as_ref().map(Vec::len);
    let exists = state().reg.import(path, real_values);
    match found {
        Some(n) => log_line(&format!(
            "registry: {path} overlaid on the machine's key ({n} values of its own)"
        )),
        None => log_line(&format!(
            "registry: {path} not on the machine; answered from the config alone"
        )),
    }
    exists
}

/// A plan for a call that reads through a subkey without opening it, with the
/// machine's own key laid under a virtual one first.
unsafe fn overlaid(plan: Plan) -> Plan {
    match plan {
        Plan::Fake(path) => {
            import_real(&path);
            Plan::Fake(path)
        }
        Plan::NotFound(path) if import_real(&path) => Plan::Fake(path),
        other => other,
    }
}

fn make_up(path: &str) -> usize {
    let mut st = state();
    let handle = st.next;
    st.next += 2;
    st.fake.insert(handle, path.to_string());
    handle
}

/// Every open and create, in both widths.
///
/// `call` runs the real function with the caller's arguments. `probe` opens
/// the key without creating it, which is what an ancestor needs even when the
/// caller asked for a create: the point is to not write the real registry.
unsafe fn open_common(
    hkey: usize,
    sub: String,
    out: *mut usize,
    disposition: *mut u32,
    create: bool,
    call: &dyn Fn() -> i32,
    probe: &dyn Fn(*mut usize) -> i32,
) -> i32 {
    if out.is_null() {
        return call();
    }
    let finish_fake = |path: &str| {
        *out = make_up(path);
        if !disposition.is_null() {
            *disposition = REG_OPENED_EXISTING_KEY;
        }
        log_line(&format!("registry: {path} opened from the config"));
        ERROR_SUCCESS
    };
    match plan(hkey, &sub, create) {
        Plan::Real(path) => {
            let rc = call();
            if log_all() {
                let what = path.unwrap_or_else(|| format!("{hkey:#x}\\{sub}"));
                log_line(&format!(
                    "registry: {what} opened from the machine, result {rc}"
                ));
            }
            rc
        }
        Plan::Fake(path) => {
            import_real(&path);
            finish_fake(&path)
        }
        Plan::NotFound(path) if import_real(&path) => finish_fake(&path),
        Plan::NotFound(path) => {
            log_line(&format!(
                "registry: {path} is in neither the config nor the machine, reported missing"
            ));
            ERROR_FILE_NOT_FOUND
        }
        Plan::Denied(path) => {
            log_line(&format!(
                "registry: {path} not created; it is outside the config"
            ));
            ERROR_ACCESS_DENIED
        }
        Plan::Probe(path) => {
            let rc = probe(out);
            if rc == ERROR_SUCCESS {
                state().real.insert(*out, path);
                if !disposition.is_null() {
                    *disposition = REG_OPENED_EXISTING_KEY;
                }
                rc
            } else if rc == ERROR_FILE_NOT_FOUND {
                finish_fake(&path)
            } else {
                rc
            }
        }
    }
}

type OpenExFn = unsafe extern "system" fn(usize, *const u8, u32, u32, *mut usize) -> i32;
type OpenFn = unsafe extern "system" fn(usize, *const u8, *mut usize) -> i32;
type CreateExFn = unsafe extern "system" fn(
    usize,
    *const u8,
    u32,
    *const u8,
    u32,
    u32,
    *const c_void,
    *mut usize,
    *mut u32,
) -> i32;

unsafe fn real<T>(slot: &AtomicUsize) -> T {
    std::mem::transmute_copy(&slot.load(Ordering::Acquire))
}

unsafe fn open_key_ex(
    wide: bool,
    hkey: usize,
    sub: *const u8,
    options: u32,
    sam: u32,
    out: *mut usize,
) -> i32 {
    let f: OpenExFn = real(if wide { &OPENKEYEXW } else { &OPENKEYEXA });
    open_common(
        hkey,
        read_arg(sub, wide),
        out,
        std::ptr::null_mut(),
        false,
        &|| f(hkey, sub, options, sam, out),
        &|o| f(hkey, sub, options, sam, o),
    )
}

unsafe fn open_key(wide: bool, hkey: usize, sub: *const u8, out: *mut usize) -> i32 {
    let f: OpenFn = real(if wide { &OPENKEYW } else { &OPENKEYA });
    open_common(
        hkey,
        read_arg(sub, wide),
        out,
        std::ptr::null_mut(),
        false,
        &|| f(hkey, sub, out),
        &|o| f(hkey, sub, o),
    )
}

unsafe fn create_key_ex(
    wide: bool,
    hkey: usize,
    sub: *const u8,
    reserved: u32,
    class: *const u8,
    options: u32,
    sam: u32,
    security: *const c_void,
    out: *mut usize,
    disposition: *mut u32,
) -> i32 {
    let f: CreateExFn = real(if wide { &CREATEKEYEXW } else { &CREATEKEYEXA });
    let probe: OpenExFn = real(if wide { &OPENKEYEXW } else { &OPENKEYEXA });
    open_common(
        hkey,
        read_arg(sub, wide),
        out,
        disposition,
        true,
        &|| {
            f(
                hkey,
                sub,
                reserved,
                class,
                options,
                sam,
                security,
                out,
                disposition,
            )
        },
        &|o| probe(hkey, sub, 0, sam, o),
    )
}

unsafe fn create_key(wide: bool, hkey: usize, sub: *const u8, out: *mut usize) -> i32 {
    let f: OpenFn = real(if wide { &CREATEKEYW } else { &CREATEKEYA });
    let probe: OpenExFn = real(if wide { &OPENKEYEXW } else { &OPENKEYEXA });
    open_common(
        hkey,
        read_arg(sub, wide),
        out,
        std::ptr::null_mut(),
        true,
        &|| f(hkey, sub, out),
        &|o| probe(hkey, sub, 0, MAXIMUM_ALLOWED, o),
    )
}

/// A value's bytes for this width, logging the first read of each.
fn value_bytes(path: &str, name: &str, wide: bool) -> Option<(u32, Vec<u8>)> {
    let mut st = state();
    let value = st.reg.value(path, name)?.clone();
    let key = format!("{path}\\{name}");
    if st.logged.insert(key) {
        let shown = match &value {
            RegValue::Sz(_) => "a string".to_string(),
            RegValue::Dword(v) => format!("{v}"),
            RegValue::Binary(b) => format!("{} bytes", b.len()),
        };
        log_line(&format!(
            "registry: {path} value `{name}` answered from the config ({shown})"
        ));
    }
    Some((
        value.kind(),
        if wide {
            value.bytes_w()
        } else {
            value.bytes_a()
        },
    ))
}

/// Answer a value read into the caller's buffers.
unsafe fn answer(
    bytes: &[u8],
    kind: u32,
    kind_out: *mut u32,
    data: *mut u8,
    size: *mut u32,
) -> i32 {
    if !data.is_null() && size.is_null() {
        return ERROR_INVALID_PARAMETER;
    }
    if !kind_out.is_null() {
        *kind_out = kind;
    }
    let buffer = if data.is_null() {
        None
    } else {
        Some(std::slice::from_raw_parts_mut(data, *size as usize))
    };
    let (rc, len) = copy_out(bytes, buffer);
    if !size.is_null() {
        *size = len as u32;
    }
    rc as i32
}

type QueryValueExFn =
    unsafe extern "system" fn(usize, *const u8, *mut u32, *mut u32, *mut u8, *mut u32) -> i32;

unsafe fn query_value_ex(
    wide: bool,
    hkey: usize,
    name: *const u8,
    reserved: *mut u32,
    kind: *mut u32,
    data: *mut u8,
    size: *mut u32,
) -> i32 {
    let Some(path) = fake_path(hkey) else {
        let f: QueryValueExFn = real(if wide { &QUERYVALUEEXW } else { &QUERYVALUEEXA });
        return f(hkey, name, reserved, kind, data, size);
    };
    match value_bytes(&path, &read_arg(name, wide), wide) {
        Some((k, bytes)) => answer(&bytes, k, kind, data, size),
        None => ERROR_FILE_NOT_FOUND,
    }
}

/// `RegQueryValue`, the 16-bit-era call that reads a subkey's default value.
unsafe fn query_value(
    wide: bool,
    hkey: usize,
    sub: *const u8,
    data: *mut u8,
    size: *mut i32,
) -> i32 {
    let f: unsafe extern "system" fn(usize, *const u8, *mut u8, *mut i32) -> i32 =
        real(if wide { &QUERYVALUEW } else { &QUERYVALUEA });
    match overlaid(plan(hkey, &read_arg(sub, wide), false)) {
        Plan::Fake(path) => match value_bytes(&path, "", wide) {
            Some((k, bytes)) => answer(&bytes, k, std::ptr::null_mut(), data, size as *mut u32),
            None => ERROR_FILE_NOT_FOUND,
        },
        Plan::NotFound(_) | Plan::Denied(_) => ERROR_FILE_NOT_FOUND,
        Plan::Real(_) | Plan::Probe(_) => f(hkey, sub, data, size),
    }
}

/// `RegGetValue`, which names the subkey and restricts the type in one call.
unsafe fn get_value(
    wide: bool,
    hkey: usize,
    sub: *const u8,
    name: *const u8,
    flags: u32,
    kind: *mut u32,
    data: *mut c_void,
    size: *mut u32,
) -> i32 {
    let f: unsafe extern "system" fn(
        usize,
        *const u8,
        *const u8,
        u32,
        *mut u32,
        *mut c_void,
        *mut u32,
    ) -> i32 = real(if wide { &GETVALUEW } else { &GETVALUEA });
    match overlaid(plan(hkey, &read_arg(sub, wide), false)) {
        Plan::Fake(path) => match value_bytes(&path, &read_arg(name, wide), wide) {
            // The low 16 bits of the flags are a mask of acceptable types,
            // one bit per type number.
            Some((k, _)) if flags & 0xffff & (1 << k) == 0 => ERROR_UNSUPPORTED_TYPE,
            Some((k, bytes)) => answer(&bytes, k, kind, data as *mut u8, size),
            None => ERROR_FILE_NOT_FOUND,
        },
        Plan::NotFound(_) | Plan::Denied(_) => ERROR_FILE_NOT_FOUND,
        Plan::Real(_) | Plan::Probe(_) => f(hkey, sub, name, flags, kind, data, size),
    }
}

/// `SHGetValue`: open, query and close in one call, with no type filter.
unsafe fn sh_get_value(
    wide: bool,
    hkey: usize,
    sub: *const u8,
    name: *const u8,
    kind: *mut u32,
    data: *mut c_void,
    size: *mut u32,
) -> i32 {
    let f: unsafe extern "system" fn(
        usize,
        *const u8,
        *const u8,
        *mut u32,
        *mut c_void,
        *mut u32,
    ) -> i32 = real(if wide { &SHGETVALUEW } else { &SHGETVALUEA });
    match overlaid(plan(hkey, &read_arg(sub, wide), false)) {
        Plan::Fake(path) => match value_bytes(&path, &read_arg(name, wide), wide) {
            Some((k, bytes)) => answer(&bytes, k, kind, data as *mut u8, size),
            None => ERROR_FILE_NOT_FOUND,
        },
        Plan::NotFound(_) | Plan::Denied(_) => ERROR_FILE_NOT_FOUND,
        Plan::Real(_) | Plan::Probe(_) => f(hkey, sub, name, kind, data, size),
    }
}

/// `SHQueryValueEx`: `RegQueryValueEx` on an open key.
unsafe fn sh_query_value_ex(
    wide: bool,
    hkey: usize,
    name: *const u8,
    reserved: *mut u32,
    kind: *mut u32,
    data: *mut u8,
    size: *mut u32,
) -> i32 {
    let Some(path) = fake_path(hkey) else {
        let f: QueryValueExFn = real(if wide {
            &SHQUERYVALUEEXW
        } else {
            &SHQUERYVALUEEXA
        });
        return f(hkey, name, reserved, kind, data, size);
    };
    match value_bytes(&path, &read_arg(name, wide), wide) {
        Some((k, bytes)) => answer(&bytes, k, kind, data, size),
        None => ERROR_FILE_NOT_FOUND,
    }
}

/// `SHRegGetValue`: `RegGetValue` with the same type-mask flags.
unsafe fn sh_reg_get_value(
    wide: bool,
    hkey: usize,
    sub: *const u8,
    name: *const u8,
    flags: u32,
    kind: *mut u32,
    data: *mut c_void,
    size: *mut u32,
) -> i32 {
    let f: unsafe extern "system" fn(
        usize,
        *const u8,
        *const u8,
        u32,
        *mut u32,
        *mut c_void,
        *mut u32,
    ) -> i32 = real(if wide {
        &SHREGGETVALUEW
    } else {
        &SHREGGETVALUEA
    });
    match overlaid(plan(hkey, &read_arg(sub, wide), false)) {
        Plan::Fake(path) => match value_bytes(&path, &read_arg(name, wide), wide) {
            Some((k, _)) if flags & 0xffff & (1 << k) == 0 => ERROR_UNSUPPORTED_TYPE,
            Some((k, bytes)) => answer(&bytes, k, kind, data as *mut u8, size),
            None => ERROR_FILE_NOT_FOUND,
        },
        Plan::NotFound(_) | Plan::Denied(_) => ERROR_FILE_NOT_FOUND,
        Plan::Real(_) | Plan::Probe(_) => f(hkey, sub, name, flags, kind, data, size),
    }
}

/// `VALENT`: a value name in, its length, data pointer and type out.
#[repr(C)]
struct ValEnt {
    name: *const u8,
    len: u32,
    ptr: usize,
    kind: u32,
}

/// `RegQueryMultipleValues`. The data is packed into the caller's buffer one
/// value after another, as the real call does, and each entry points into it.
unsafe fn query_multiple(
    wide: bool,
    hkey: usize,
    list: *mut ValEnt,
    count: u32,
    buffer: *mut u8,
    total: *mut u32,
) -> i32 {
    let Some(path) = fake_path(hkey) else {
        let f: unsafe extern "system" fn(usize, *mut ValEnt, u32, *mut u8, *mut u32) -> i32 =
            real(if wide {
                &QUERYMULTIPLEW
            } else {
                &QUERYMULTIPLEA
            });
        return f(hkey, list, count, buffer, total);
    };
    if list.is_null() {
        return ERROR_INVALID_PARAMETER;
    }
    let mut found = Vec::new();
    for i in 0..count as usize {
        let entry = &*list.add(i);
        match value_bytes(&path, &read_arg(entry.name, wide), wide) {
            Some(v) => found.push(v),
            None => return ERROR_FILE_NOT_FOUND,
        }
    }
    let needed: usize = found.iter().map(|(_, b)| b.len()).sum();
    if !total.is_null() {
        let capacity = *total as usize;
        *total = needed as u32;
        if buffer.is_null() || capacity < needed {
            return ERROR_MORE_DATA;
        }
    } else if buffer.is_null() {
        return ERROR_INVALID_PARAMETER;
    }
    let mut at = 0usize;
    for (i, (kind, bytes)) in found.iter().enumerate() {
        let entry = &mut *list.add(i);
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.add(at), bytes.len());
        entry.len = bytes.len() as u32;
        entry.ptr = buffer.add(at) as usize;
        entry.kind = *kind;
        at += bytes.len();
    }
    ERROR_SUCCESS
}

unsafe fn set_value_ex(
    wide: bool,
    hkey: usize,
    name: *const u8,
    reserved: u32,
    kind: u32,
    data: *const u8,
    size: u32,
) -> i32 {
    let Some(path) = fake_path(hkey) else {
        let f: unsafe extern "system" fn(usize, *const u8, u32, u32, *const u8, u32) -> i32 =
            real(if wide { &SETVALUEEXW } else { &SETVALUEEXA });
        return f(hkey, name, reserved, kind, data, size);
    };
    let bytes = if data.is_null() {
        &[][..]
    } else {
        std::slice::from_raw_parts(data, size as usize)
    };
    let name = read_arg(name, wide);
    let value = RegValue::from_bytes(kind, bytes, wide);
    if state().reg.set(&path, &name, value) {
        log_line(&format!(
            "registry: {path} value `{name}` written, kept in memory"
        ));
        ERROR_SUCCESS
    } else {
        ERROR_ACCESS_DENIED
    }
}

unsafe fn delete_value(wide: bool, hkey: usize, name: *const u8) -> i32 {
    let Some(path) = fake_path(hkey) else {
        let f: unsafe extern "system" fn(usize, *const u8) -> i32 =
            real(if wide { &DELETEVALUEW } else { &DELETEVALUEA });
        return f(hkey, name);
    };
    if state().reg.delete(&path, &read_arg(name, wide)) {
        ERROR_SUCCESS
    } else {
        ERROR_FILE_NOT_FOUND
    }
}

/// Write a name into a caller's buffer, counted in characters without the
/// terminator, as the enumeration functions count it.
unsafe fn write_name(name: &str, out: *mut u8, capacity: *mut u32, wide: bool) -> i32 {
    if capacity.is_null() {
        return ERROR_INVALID_PARAMETER;
    }
    let units: Vec<u16> = name.encode_utf16().collect();
    let len = units.len() as u32;
    if out.is_null() || *capacity <= len {
        *capacity = len;
        return ERROR_MORE_DATA;
    }
    if wide {
        let out = out as *mut u16;
        for (i, u) in units.iter().enumerate() {
            *out.add(i) = *u;
        }
        *out.add(units.len()) = 0;
    } else {
        let bytes: Vec<u8> = name
            .chars()
            .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
            .collect();
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len());
        *out.add(bytes.len()) = 0;
    }
    *capacity = len;
    ERROR_SUCCESS
}

unsafe fn enum_value(
    wide: bool,
    hkey: usize,
    index: u32,
    name: *mut u8,
    name_len: *mut u32,
    reserved: *mut u32,
    kind: *mut u32,
    data: *mut u8,
    size: *mut u32,
) -> i32 {
    let Some(path) = fake_path(hkey) else {
        let f: unsafe extern "system" fn(
            usize,
            u32,
            *mut u8,
            *mut u32,
            *mut u32,
            *mut u32,
            *mut u8,
            *mut u32,
        ) -> i32 = real(if wide { &ENUMVALUEW } else { &ENUMVALUEA });
        return f(hkey, index, name, name_len, reserved, kind, data, size);
    };
    let entry = {
        let st = state();
        st.reg
            .values(&path)
            .get(index as usize)
            .map(|(n, v)| (n.to_string(), (*v).clone()))
    };
    let Some((value_name, value)) = entry else {
        return ERROR_NO_MORE_ITEMS;
    };
    let rc = write_name(&value_name, name, name_len, wide);
    if rc != ERROR_SUCCESS {
        return rc;
    }
    let bytes = if wide {
        value.bytes_w()
    } else {
        value.bytes_a()
    };
    answer(&bytes, value.kind(), kind, data, size)
}

unsafe fn put(p: *mut u32, v: usize) {
    if !p.is_null() {
        *p = v as u32;
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn query_info_key(
    wide: bool,
    hkey: usize,
    class: *mut u8,
    class_len: *mut u32,
    reserved: *mut u32,
    subkeys: *mut u32,
    max_subkey: *mut u32,
    max_class: *mut u32,
    values: *mut u32,
    max_value_name: *mut u32,
    max_value: *mut u32,
    security: *mut u32,
    written: *mut c_void,
) -> i32 {
    let Some(path) = fake_path(hkey) else {
        let f: unsafe extern "system" fn(
            usize,
            *mut u8,
            *mut u32,
            *mut u32,
            *mut u32,
            *mut u32,
            *mut u32,
            *mut u32,
            *mut u32,
            *mut u32,
            *mut u32,
            *mut c_void,
        ) -> i32 = real(if wide { &QUERYINFOKEYW } else { &QUERYINFOKEYA });
        return f(
            hkey,
            class,
            class_len,
            reserved,
            subkeys,
            max_subkey,
            max_class,
            values,
            max_value_name,
            max_value,
            security,
            written,
        );
    };
    let st = state();
    let children = st.reg.subkeys(&path);
    let list = st.reg.values(&path);
    if !class.is_null() && !class_len.is_null() && *class_len > 0 {
        *class = 0;
        if wide {
            *class.add(1) = 0;
        }
    }
    put(class_len, 0);
    put(subkeys, children.len());
    put(
        max_subkey,
        children
            .iter()
            .map(|c| c.encode_utf16().count())
            .max()
            .unwrap_or(0),
    );
    put(max_class, 0);
    put(values, list.len());
    put(
        max_value_name,
        list.iter()
            .map(|(n, _)| n.encode_utf16().count())
            .max()
            .unwrap_or(0),
    );
    let size = |v: &RegValue| {
        if wide {
            v.bytes_w().len()
        } else {
            v.bytes_a().len()
        }
    };
    put(
        max_value,
        list.iter().map(|(_, v)| size(v)).max().unwrap_or(0),
    );
    put(security, 0);
    if !written.is_null() {
        std::ptr::write_bytes(written as *mut u8, 0, 8);
    }
    ERROR_SUCCESS
}

fn child(hkey: usize, index: u32) -> Option<Option<String>> {
    let path = fake_path(hkey)?;
    Some(state().reg.subkeys(&path).get(index as usize).cloned())
}

unsafe fn enum_key_ex(
    wide: bool,
    hkey: usize,
    index: u32,
    name: *mut u8,
    name_len: *mut u32,
    reserved: *mut u32,
    class: *mut u8,
    class_len: *mut u32,
    written: *mut c_void,
) -> i32 {
    let Some(found) = child(hkey, index) else {
        let f: unsafe extern "system" fn(
            usize,
            u32,
            *mut u8,
            *mut u32,
            *mut u32,
            *mut u8,
            *mut u32,
            *mut c_void,
        ) -> i32 = real(if wide { &ENUMKEYEXW } else { &ENUMKEYEXA });
        return f(
            hkey, index, name, name_len, reserved, class, class_len, written,
        );
    };
    let Some(found) = found else {
        return ERROR_NO_MORE_ITEMS;
    };
    let rc = write_name(&found, name, name_len, wide);
    if rc == ERROR_SUCCESS {
        if !class.is_null() && !class_len.is_null() && *class_len > 0 {
            *class = 0;
        }
        put(class_len, 0);
        if !written.is_null() {
            std::ptr::write_bytes(written as *mut u8, 0, 8);
        }
    }
    rc
}

unsafe fn enum_key(wide: bool, hkey: usize, index: u32, name: *mut u8, capacity: u32) -> i32 {
    let Some(found) = child(hkey, index) else {
        let f: unsafe extern "system" fn(usize, u32, *mut u8, u32) -> i32 =
            real(if wide { &ENUMKEYW } else { &ENUMKEYA });
        return f(hkey, index, name, capacity);
    };
    let Some(found) = found else {
        return ERROR_NO_MORE_ITEMS;
    };
    let mut len = capacity;
    write_name(&found, name, &mut len, wide)
}

unsafe extern "system" fn close_key(hkey: usize) -> i32 {
    {
        let mut st = state();
        if st.fake.remove(&hkey).is_some() {
            return ERROR_SUCCESS;
        }
        st.real.remove(&hkey);
    }
    let f: unsafe extern "system" fn(usize) -> i32 = real(&CLOSEKEY);
    f(hkey)
}

// The exported shapes, both widths, each a thin call into the shared body.

unsafe extern "system" fn open_key_ex_a(
    k: usize,
    s: *const u8,
    o: u32,
    m: u32,
    r: *mut usize,
) -> i32 {
    open_key_ex(false, k, s, o, m, r)
}
unsafe extern "system" fn open_key_ex_w(
    k: usize,
    s: *const u8,
    o: u32,
    m: u32,
    r: *mut usize,
) -> i32 {
    open_key_ex(true, k, s, o, m, r)
}
unsafe extern "system" fn open_key_a(k: usize, s: *const u8, r: *mut usize) -> i32 {
    open_key(false, k, s, r)
}
unsafe extern "system" fn open_key_w(k: usize, s: *const u8, r: *mut usize) -> i32 {
    open_key(true, k, s, r)
}
unsafe extern "system" fn create_key_ex_a(
    k: usize,
    s: *const u8,
    z: u32,
    c: *const u8,
    o: u32,
    m: u32,
    a: *const c_void,
    r: *mut usize,
    d: *mut u32,
) -> i32 {
    create_key_ex(false, k, s, z, c, o, m, a, r, d)
}
unsafe extern "system" fn create_key_ex_w(
    k: usize,
    s: *const u8,
    z: u32,
    c: *const u8,
    o: u32,
    m: u32,
    a: *const c_void,
    r: *mut usize,
    d: *mut u32,
) -> i32 {
    create_key_ex(true, k, s, z, c, o, m, a, r, d)
}
unsafe extern "system" fn create_key_a(k: usize, s: *const u8, r: *mut usize) -> i32 {
    create_key(false, k, s, r)
}
unsafe extern "system" fn create_key_w(k: usize, s: *const u8, r: *mut usize) -> i32 {
    create_key(true, k, s, r)
}
unsafe extern "system" fn query_value_ex_a(
    k: usize,
    n: *const u8,
    z: *mut u32,
    t: *mut u32,
    d: *mut u8,
    c: *mut u32,
) -> i32 {
    query_value_ex(false, k, n, z, t, d, c)
}
unsafe extern "system" fn query_value_ex_w(
    k: usize,
    n: *const u8,
    z: *mut u32,
    t: *mut u32,
    d: *mut u8,
    c: *mut u32,
) -> i32 {
    query_value_ex(true, k, n, z, t, d, c)
}
unsafe extern "system" fn query_value_a(k: usize, s: *const u8, d: *mut u8, c: *mut i32) -> i32 {
    query_value(false, k, s, d, c)
}
unsafe extern "system" fn query_value_w(k: usize, s: *const u8, d: *mut u8, c: *mut i32) -> i32 {
    query_value(true, k, s, d, c)
}
unsafe extern "system" fn get_value_a(
    k: usize,
    s: *const u8,
    n: *const u8,
    f: u32,
    t: *mut u32,
    d: *mut c_void,
    c: *mut u32,
) -> i32 {
    get_value(false, k, s, n, f, t, d, c)
}
unsafe extern "system" fn get_value_w(
    k: usize,
    s: *const u8,
    n: *const u8,
    f: u32,
    t: *mut u32,
    d: *mut c_void,
    c: *mut u32,
) -> i32 {
    get_value(true, k, s, n, f, t, d, c)
}
unsafe extern "system" fn sh_get_value_a(
    k: usize,
    s: *const u8,
    n: *const u8,
    t: *mut u32,
    d: *mut c_void,
    c: *mut u32,
) -> i32 {
    sh_get_value(false, k, s, n, t, d, c)
}
unsafe extern "system" fn sh_get_value_w(
    k: usize,
    s: *const u8,
    n: *const u8,
    t: *mut u32,
    d: *mut c_void,
    c: *mut u32,
) -> i32 {
    sh_get_value(true, k, s, n, t, d, c)
}
unsafe extern "system" fn sh_query_value_ex_a(
    k: usize,
    n: *const u8,
    z: *mut u32,
    t: *mut u32,
    d: *mut u8,
    c: *mut u32,
) -> i32 {
    sh_query_value_ex(false, k, n, z, t, d, c)
}
unsafe extern "system" fn sh_query_value_ex_w(
    k: usize,
    n: *const u8,
    z: *mut u32,
    t: *mut u32,
    d: *mut u8,
    c: *mut u32,
) -> i32 {
    sh_query_value_ex(true, k, n, z, t, d, c)
}
unsafe extern "system" fn sh_reg_get_value_a(
    k: usize,
    s: *const u8,
    n: *const u8,
    f: u32,
    t: *mut u32,
    d: *mut c_void,
    c: *mut u32,
) -> i32 {
    sh_reg_get_value(false, k, s, n, f, t, d, c)
}
unsafe extern "system" fn sh_reg_get_value_w(
    k: usize,
    s: *const u8,
    n: *const u8,
    f: u32,
    t: *mut u32,
    d: *mut c_void,
    c: *mut u32,
) -> i32 {
    sh_reg_get_value(true, k, s, n, f, t, d, c)
}
unsafe extern "system" fn query_multiple_a(
    k: usize,
    l: *mut ValEnt,
    n: u32,
    b: *mut u8,
    t: *mut u32,
) -> i32 {
    query_multiple(false, k, l, n, b, t)
}
unsafe extern "system" fn query_multiple_w(
    k: usize,
    l: *mut ValEnt,
    n: u32,
    b: *mut u8,
    t: *mut u32,
) -> i32 {
    query_multiple(true, k, l, n, b, t)
}
unsafe extern "system" fn set_value_ex_a(
    k: usize,
    n: *const u8,
    z: u32,
    t: u32,
    d: *const u8,
    c: u32,
) -> i32 {
    set_value_ex(false, k, n, z, t, d, c)
}
unsafe extern "system" fn set_value_ex_w(
    k: usize,
    n: *const u8,
    z: u32,
    t: u32,
    d: *const u8,
    c: u32,
) -> i32 {
    set_value_ex(true, k, n, z, t, d, c)
}
unsafe extern "system" fn delete_value_a(k: usize, n: *const u8) -> i32 {
    delete_value(false, k, n)
}
unsafe extern "system" fn delete_value_w(k: usize, n: *const u8) -> i32 {
    delete_value(true, k, n)
}
unsafe extern "system" fn enum_value_a(
    k: usize,
    i: u32,
    n: *mut u8,
    l: *mut u32,
    z: *mut u32,
    t: *mut u32,
    d: *mut u8,
    c: *mut u32,
) -> i32 {
    enum_value(false, k, i, n, l, z, t, d, c)
}
unsafe extern "system" fn enum_value_w(
    k: usize,
    i: u32,
    n: *mut u8,
    l: *mut u32,
    z: *mut u32,
    t: *mut u32,
    d: *mut u8,
    c: *mut u32,
) -> i32 {
    enum_value(true, k, i, n, l, z, t, d, c)
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn query_info_key_a(
    k: usize,
    c: *mut u8,
    cl: *mut u32,
    z: *mut u32,
    s: *mut u32,
    ms: *mut u32,
    mc: *mut u32,
    v: *mut u32,
    mn: *mut u32,
    mv: *mut u32,
    sd: *mut u32,
    w: *mut c_void,
) -> i32 {
    query_info_key(false, k, c, cl, z, s, ms, mc, v, mn, mv, sd, w)
}
#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn query_info_key_w(
    k: usize,
    c: *mut u8,
    cl: *mut u32,
    z: *mut u32,
    s: *mut u32,
    ms: *mut u32,
    mc: *mut u32,
    v: *mut u32,
    mn: *mut u32,
    mv: *mut u32,
    sd: *mut u32,
    w: *mut c_void,
) -> i32 {
    query_info_key(true, k, c, cl, z, s, ms, mc, v, mn, mv, sd, w)
}
unsafe extern "system" fn enum_key_ex_a(
    k: usize,
    i: u32,
    n: *mut u8,
    l: *mut u32,
    z: *mut u32,
    c: *mut u8,
    cl: *mut u32,
    w: *mut c_void,
) -> i32 {
    enum_key_ex(false, k, i, n, l, z, c, cl, w)
}
unsafe extern "system" fn enum_key_ex_w(
    k: usize,
    i: u32,
    n: *mut u8,
    l: *mut u32,
    z: *mut u32,
    c: *mut u8,
    cl: *mut u32,
    w: *mut c_void,
) -> i32 {
    enum_key_ex(true, k, i, n, l, z, c, cl, w)
}
unsafe extern "system" fn enum_key_a(k: usize, i: u32, n: *mut u8, c: u32) -> i32 {
    enum_key(false, k, i, n, c)
}
unsafe extern "system" fn enum_key_w(k: usize, i: u32, n: *mut u8, c: u32) -> i32 {
    enum_key(true, k, i, n, c)
}
