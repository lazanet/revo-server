//! Accepting a server's certificate without checking it, for chosen hosts.
//!
//! A server run by this project has no certificate for Konami's names, and the
//! titles check what they are given: PES 2013 opens its requests with
//! `INTERNET_FLAG_SECURE` and rejects a certificate whose name does not match
//! (observed, `CERT_E_CN_NO_MATCH` from WinINet). The alternative is to install
//! a root certificate on the player's machine, which makes it trust whoever
//! holds that key for every site, not just this one game's server.
//!
//! Both HTTP libraries the titles import have a documented per-request switch
//! for this, `SECURITY_FLAGS` set through `InternetSetOption` or
//! `WinHttpSetOption`. The titles never set it themselves (PES 2013 imports
//! neither function, observed), so this hook does it for them. It sets the
//! switch on a request right after the request is opened, and only when the
//! request's server entry says `tls = "skip-verify"`. Every other request, in the
//! game and in anything else in the process, is checked as normal.
//!
//! The host is the name the game connected to, before any resolver rule
//! applied, which is the name the certificate would have been checked against.
//!
//! A second layer covers code that checks a certificate itself through
//! crypt32. A failed SSL policy check against a listed name is reported as
//! passing.
//!
//! What is not covered: `InternetOpenUrl`, which opens and sends in one call
//! and leaves no moment to set the switch. A listed https URL taken that way is
//! logged, so the gap shows up in the log instead of as a silent failure.
//!
//! # Stripping TLS instead
//!
//! `tls = "strip"` goes further: a request to that server is opened without its
//! secure flag, so it goes out as plain HTTP to the same host and port, and the
//! server behind it needs no TLS and no certificate at all. The flag is the
//! game's own request for TLS (PES 2013 sets `INTERNET_FLAG_SECURE` itself,
//! observed), so clearing it before the library sees it is the whole change.
//! `InternetOpenUrl` is covered here, because its URL can be rewritten before
//! the call: `https://host/` becomes `http://host:443/`, keeping the port the
//! game meant.
//!
//! A connect that leaves its port to the library's default (`0`) would reach
//! 80 instead of 443 once stripped. The titles name their ports, so this is
//! not handled.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_void, CStr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::hook::{capture as capture_one, policy, wide_to_string, Hook};
use crate::log::log_line;
use crate::sys::*;

static REAL_INTERNETCONNECTA: AtomicUsize = AtomicUsize::new(0);
static REAL_INTERNETCONNECTW: AtomicUsize = AtomicUsize::new(0);
static REAL_HTTPOPENREQUESTA: AtomicUsize = AtomicUsize::new(0);
static REAL_HTTPOPENREQUESTW: AtomicUsize = AtomicUsize::new(0);
static REAL_INTERNETOPENURLA: AtomicUsize = AtomicUsize::new(0);
static REAL_INTERNETOPENURLW: AtomicUsize = AtomicUsize::new(0);
static REAL_INTERNETCLOSEHANDLE: AtomicUsize = AtomicUsize::new(0);
static REAL_WINHTTPCONNECT: AtomicUsize = AtomicUsize::new(0);
static REAL_WINHTTPOPENREQUEST: AtomicUsize = AtomicUsize::new(0);
static REAL_WINHTTPCLOSEHANDLE: AtomicUsize = AtomicUsize::new(0);
static REAL_HTTPADDHEADERSA: AtomicUsize = AtomicUsize::new(0);
static REAL_HTTPADDHEADERSW: AtomicUsize = AtomicUsize::new(0);
static REAL_WINHTTPADDHEADERS: AtomicUsize = AtomicUsize::new(0);
static REAL_CERTVERIFYPOLICY: AtomicUsize = AtomicUsize::new(0);
/// Called, never replaced.
static INTERNETSETOPTIONA: AtomicUsize = AtomicUsize::new(0);
static INTERNETQUERYOPTIONA: AtomicUsize = AtomicUsize::new(0);
static WINHTTPSETOPTION: AtomicUsize = AtomicUsize::new(0);
static WINHTTPQUERYOPTION: AtomicUsize = AtomicUsize::new(0);

/// `INTERNET_OPTION_SECURITY_FLAGS` and `WINHTTP_OPTION_SECURITY_FLAGS`.
const OPTION_SECURITY_FLAGS: u32 = 31;
/// `SECURITY_FLAG_IGNORE_UNKNOWN_CA | _WRONG_USAGE | _CERT_CN_INVALID |
/// _CERT_DATE_INVALID`, the set WinHTTP accepts.
const IGNORE_CERT_ERRORS: u32 = 0x100 | 0x200 | 0x1000 | 0x2000;
/// WinINet also takes `SECURITY_FLAG_IGNORE_REVOCATION`.
const IGNORE_CERT_ERRORS_WININET: u32 = IGNORE_CERT_ERRORS | 0x80;
/// `INTERNET_FLAG_IGNORE_CERT_CN_INVALID | _DATE_INVALID`, the part of the set
/// that can be given when the request is opened.
const OPEN_FLAGS_IGNORE: u32 = 0x1000 | 0x2000;
/// `INTERNET_FLAG_SECURE` and `WINHTTP_FLAG_SECURE`, which share a value.
const FLAG_SECURE: u32 = 0x0080_0000;
/// `CERT_CHAIN_POLICY_SSL`, passed as an integer in place of an OID string.
const CERT_CHAIN_POLICY_SSL: usize = 4;

/// Connect handle to the host it was opened for. A request only carries its
/// connect handle, so this is how a request learns its host.
fn hosts() -> &'static Mutex<HashMap<usize, String>> {
    static HOSTS: std::sync::OnceLock<Mutex<HashMap<usize, String>>> = std::sync::OnceLock::new();
    HOSTS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What to do about TLS for requests to `host`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Treatment {
    Normal,
    SkipVerify,
    Strip,
}

fn treatment(host: &str) -> Treatment {
    match policy().map(|p| p.tls_for(host)) {
        Some(crate::config::Tls::Strip) => Treatment::Strip,
        Some(crate::config::Tls::SkipVerify) => Treatment::SkipVerify,
        _ => Treatment::Normal,
    }
}

/// The name a connect to `host` is redirected to by the entry's
/// `rewrite_suffix`, so the library's SNI, certificate check and `Host` header
/// all use it.
fn rewritten(host: &str) -> Option<String> {
    let new = policy()?.rewrite_for(host)?;
    log_once(&format!("connect rewritten to {new}"), host);
    Some(new)
}

fn listed(host: &str) -> bool {
    treatment(host) == Treatment::SkipVerify
}

/// One log line per host and library, so a game that opens a request per
/// frame does not bury everything else.
fn log_once(what: &str, host: &str) {
    static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let key = format!("{what} {host}");
    let Ok(mut seen) = SEEN.lock() else { return };
    if seen.get_or_insert_with(HashSet::new).insert(key) {
        log_line(&format!("tls: {what} for {host}"));
    }
}

pub(crate) fn capture() -> Vec<Hook> {
    if !policy().is_some_and(|p| p.changes_tls() || p.rewrites_names()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    unsafe {
        let wininet = LoadLibraryA(b"wininet.dll\0".as_ptr());
        let winhttp = LoadLibraryA(b"winhttp.dll\0".as_ptr());
        let crypt32 = LoadLibraryA(b"crypt32.dll\0".as_ptr());
        let hooks: [(HMODULE, &'static [u8], &'static AtomicUsize, usize); 14] = [
            (
                wininet,
                b"InternetConnectA\0",
                &REAL_INTERNETCONNECTA,
                hook_internetconnecta as *const () as usize,
            ),
            (
                wininet,
                b"InternetConnectW\0",
                &REAL_INTERNETCONNECTW,
                hook_internetconnectw as *const () as usize,
            ),
            (
                wininet,
                b"HttpOpenRequestA\0",
                &REAL_HTTPOPENREQUESTA,
                hook_httpopenrequesta as *const () as usize,
            ),
            (
                wininet,
                b"HttpOpenRequestW\0",
                &REAL_HTTPOPENREQUESTW,
                hook_httpopenrequestw as *const () as usize,
            ),
            (
                wininet,
                b"InternetOpenUrlA\0",
                &REAL_INTERNETOPENURLA,
                hook_internetopenurla as *const () as usize,
            ),
            (
                wininet,
                b"InternetOpenUrlW\0",
                &REAL_INTERNETOPENURLW,
                hook_internetopenurlw as *const () as usize,
            ),
            (
                wininet,
                b"InternetCloseHandle\0",
                &REAL_INTERNETCLOSEHANDLE,
                hook_internetclosehandle as *const () as usize,
            ),
            (
                winhttp,
                b"WinHttpConnect\0",
                &REAL_WINHTTPCONNECT,
                hook_winhttpconnect as *const () as usize,
            ),
            (
                winhttp,
                b"WinHttpOpenRequest\0",
                &REAL_WINHTTPOPENREQUEST,
                hook_winhttpopenrequest as *const () as usize,
            ),
            (
                winhttp,
                b"WinHttpCloseHandle\0",
                &REAL_WINHTTPCLOSEHANDLE,
                hook_winhttpclosehandle as *const () as usize,
            ),
            (
                wininet,
                b"HttpAddRequestHeadersA\0",
                &REAL_HTTPADDHEADERSA,
                hook_httpaddrequestheadersa as *const () as usize,
            ),
            (
                wininet,
                b"HttpAddRequestHeadersW\0",
                &REAL_HTTPADDHEADERSW,
                hook_httpaddrequestheadersw as *const () as usize,
            ),
            (
                winhttp,
                b"WinHttpAddRequestHeaders\0",
                &REAL_WINHTTPADDHEADERS,
                hook_winhttpaddrequestheaders as *const () as usize,
            ),
            (
                crypt32,
                b"CertVerifyCertificateChainPolicy\0",
                &REAL_CERTVERIFYPOLICY,
                hook_certverifycertificatechainpolicy as *const () as usize,
            ),
        ];
        for (module, name, real, replacement) in hooks {
            out.extend(capture_one(module, name, real, replacement, false));
        }
        for (module, name, slot) in [
            (
                wininet,
                b"InternetSetOptionA\0".as_ref(),
                &INTERNETSETOPTIONA,
            ),
            (
                wininet,
                b"InternetQueryOptionA\0".as_ref(),
                &INTERNETQUERYOPTIONA,
            ),
            (winhttp, b"WinHttpSetOption\0".as_ref(), &WINHTTPSETOPTION),
            (
                winhttp,
                b"WinHttpQueryOption\0".as_ref(),
                &WINHTTPQUERYOPTION,
            ),
        ] {
            if !module.is_null() {
                slot.store(
                    GetProcAddress(module, name.as_ptr()) as usize,
                    Ordering::Release,
                );
            }
        }
    }
    log_line(&format!(
        "tls: {} functions hooked for certificate relaxation and stripping",
        out.len()
    ));
    out
}

type SetOptionFn = unsafe extern "system" fn(*mut c_void, u32, *const c_void, u32) -> i32;
type QueryOptionFn = unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *mut u32) -> i32;

/// Add `ignore` to a request's security flags, keeping whatever was there.
///
/// Queried first because the documented usage is read, OR, write: writing the
/// bare ignore set would clear flags the library or the game had set.
unsafe fn relax(request: *mut c_void, query: &AtomicUsize, set: &AtomicUsize, ignore: u32) -> bool {
    let (q, s) = (query.load(Ordering::Acquire), set.load(Ordering::Acquire));
    if s == 0 {
        return false;
    }
    let mut flags: u32 = 0;
    if q != 0 {
        let q: QueryOptionFn = std::mem::transmute(q);
        let mut len = 4u32;
        if q(
            request,
            OPTION_SECURITY_FLAGS,
            &mut flags as *mut u32 as *mut c_void,
            &mut len,
        ) == 0
        {
            flags = 0;
        }
    }
    flags |= ignore;
    let s: SetOptionFn = std::mem::transmute(s);
    // Setting an option can fail and must leave the caller's last error alone:
    // the game reads it only after its own call, and that call succeeded.
    let saved = GetLastError();
    let ok = s(
        request,
        OPTION_SECURITY_FLAGS,
        &flags as *const u32 as *const c_void,
        4,
    ) != 0;
    SetLastError(saved);
    ok
}

fn remember(handle: *mut c_void, host: Option<String>) {
    if let (false, Some(host)) = (handle.is_null(), host) {
        if let Ok(mut h) = hosts().lock() {
            h.insert(handle as usize, host);
        }
    }
}

fn host_of(connect: *mut c_void) -> Option<String> {
    hosts().lock().ok()?.get(&(connect as usize)).cloned()
}

fn forget(handle: *mut c_void) {
    if let Ok(mut h) = hosts().lock() {
        h.remove(&(handle as usize));
    }
}

unsafe fn narrow(p: *const u8) -> Option<String> {
    if p.is_null() {
        return None;
    }
    CStr::from_ptr(p as *const i8)
        .to_str()
        .ok()
        .map(str::to_string)
}

type InternetConnectAFn = unsafe extern "system" fn(
    *mut c_void,
    *const u8,
    u16,
    *const u8,
    *const u8,
    u32,
    u32,
    usize,
) -> *mut c_void;
type InternetConnectWFn = unsafe extern "system" fn(
    *mut c_void,
    *const u16,
    u16,
    *const u16,
    *const u16,
    u32,
    u32,
    usize,
) -> *mut c_void;

unsafe extern "system" fn hook_internetconnecta(
    session: *mut c_void,
    server: *const u8,
    port: u16,
    user: *const u8,
    password: *const u8,
    service: u32,
    flags: u32,
    context: usize,
) -> *mut c_void {
    let real: InternetConnectAFn =
        std::mem::transmute(REAL_INTERNETCONNECTA.load(Ordering::Acquire));
    let original = narrow(server);
    let swapped = original
        .as_deref()
        .and_then(rewritten)
        .and_then(|n| std::ffi::CString::new(n).ok());
    let target = swapped.as_ref().map_or(server, |n| n.as_ptr() as *const u8);
    let handle = real(
        session, target, port, user, password, service, flags, context,
    );
    remember(handle, original);
    handle
}

unsafe extern "system" fn hook_internetconnectw(
    session: *mut c_void,
    server: *const u16,
    port: u16,
    user: *const u16,
    password: *const u16,
    service: u32,
    flags: u32,
    context: usize,
) -> *mut c_void {
    let real: InternetConnectWFn =
        std::mem::transmute(REAL_INTERNETCONNECTW.load(Ordering::Acquire));
    let original = wide_to_string(server);
    let swapped: Option<Vec<u16>> = original
        .as_deref()
        .and_then(rewritten)
        .map(|n| n.encode_utf16().chain(std::iter::once(0)).collect());
    let target = swapped.as_ref().map_or(server, |n| n.as_ptr());
    let handle = real(
        session, target, port, user, password, service, flags, context,
    );
    remember(handle, original);
    handle
}

type HttpOpenRequestFn = unsafe extern "system" fn(
    *mut c_void,
    *const c_void,
    *const c_void,
    *const c_void,
    *const c_void,
    *const c_void,
    u32,
    usize,
) -> *mut c_void;

/// Both widths of `HttpOpenRequest`: nothing here reads the strings, so one
/// body serves both.
unsafe fn open_request(
    real: &AtomicUsize,
    connect: *mut c_void,
    verb: *const c_void,
    object: *const c_void,
    version: *const c_void,
    referrer: *const c_void,
    accept: *const c_void,
    flags: u32,
    context: usize,
) -> *mut c_void {
    let real: HttpOpenRequestFn = std::mem::transmute(real.load(Ordering::Acquire));
    let host = host_of(connect);
    if let Some(h) = host.as_deref().filter(|h| treatment(h) == Treatment::Strip) {
        if flags & FLAG_SECURE != 0 {
            log_once("https sent as plain http (WinINet)", h);
        }
        return real(
            connect,
            verb,
            object,
            version,
            referrer,
            accept,
            flags & !FLAG_SECURE,
            context,
        );
    }
    let host = host.filter(|h| listed(h));
    let flags = if host.is_some() {
        flags | OPEN_FLAGS_IGNORE
    } else {
        flags
    };
    let request = real(
        connect, verb, object, version, referrer, accept, flags, context,
    );
    if let (false, Some(host)) = (request.is_null(), host) {
        if relax(
            request,
            &INTERNETQUERYOPTIONA,
            &INTERNETSETOPTIONA,
            IGNORE_CERT_ERRORS_WININET,
        ) {
            log_once("certificate checks off (WinINet)", &host);
        } else {
            log_once("could not turn certificate checks off (WinINet)", &host);
        }
    }
    request
}

unsafe extern "system" fn hook_httpopenrequesta(
    connect: *mut c_void,
    verb: *const c_void,
    object: *const c_void,
    version: *const c_void,
    referrer: *const c_void,
    accept: *const c_void,
    flags: u32,
    context: usize,
) -> *mut c_void {
    open_request(
        &REAL_HTTPOPENREQUESTA,
        connect,
        verb,
        object,
        version,
        referrer,
        accept,
        flags,
        context,
    )
}

unsafe extern "system" fn hook_httpopenrequestw(
    connect: *mut c_void,
    verb: *const c_void,
    object: *const c_void,
    version: *const c_void,
    referrer: *const c_void,
    accept: *const c_void,
    flags: u32,
    context: usize,
) -> *mut c_void {
    open_request(
        &REAL_HTTPOPENREQUESTW,
        connect,
        verb,
        object,
        version,
        referrer,
        accept,
        flags,
        context,
    )
}

type InternetOpenUrlFn = unsafe extern "system" fn(
    *mut c_void,
    *const c_void,
    *const c_void,
    u32,
    u32,
    usize,
) -> *mut c_void;

/// The plain-http URL to use in place of a stripped host's https one, and a
/// log line for a listed host whose checks cannot be relaxed on this path.
fn open_url_rewrite(url: Option<String>) -> Option<(String, bool)> {
    let url = url?;
    if let Some(renamed) = crate::urls::replace_host(&url, rewritten) {
        log_once("URL host rewritten (InternetOpenUrl)", &renamed);
        return Some((renamed, false));
    }
    let host = crate::urls::https_host(&url)?;
    match treatment(host) {
        Treatment::Strip => {
            log_once("https sent as plain http (InternetOpenUrl)", host);
            crate::urls::https_to_http(&url).map(|u| (u, true))
        }
        Treatment::SkipVerify => {
            log_once(
                "InternetOpenUrl cannot have its certificate checks relaxed; request left as is",
                host,
            );
            None
        }
        Treatment::Normal => None,
    }
}

unsafe extern "system" fn hook_internetopenurla(
    session: *mut c_void,
    url: *const c_void,
    headers: *const c_void,
    len: u32,
    flags: u32,
    context: usize,
) -> *mut c_void {
    let real: InternetOpenUrlFn =
        std::mem::transmute(REAL_INTERNETOPENURLA.load(Ordering::Acquire));
    match open_url_rewrite(narrow(url as *const u8))
        .and_then(|(u, strip)| Some((std::ffi::CString::new(u).ok()?, strip)))
    {
        Some((plain, strip)) => real(
            session,
            plain.as_ptr() as *const c_void,
            headers,
            len,
            if strip { flags & !FLAG_SECURE } else { flags },
            context,
        ),
        None => real(session, url, headers, len, flags, context),
    }
}

unsafe extern "system" fn hook_internetopenurlw(
    session: *mut c_void,
    url: *const c_void,
    headers: *const c_void,
    len: u32,
    flags: u32,
    context: usize,
) -> *mut c_void {
    let real: InternetOpenUrlFn =
        std::mem::transmute(REAL_INTERNETOPENURLW.load(Ordering::Acquire));
    match open_url_rewrite(wide_to_string(url as *const u16)) {
        Some((plain, strip)) => {
            let wide: Vec<u16> = plain.encode_utf16().chain(std::iter::once(0)).collect();
            real(
                session,
                wide.as_ptr() as *const c_void,
                headers,
                len,
                if strip { flags & !FLAG_SECURE } else { flags },
                context,
            )
        }
        None => real(session, url, headers, len, flags, context),
    }
}

unsafe extern "system" fn hook_internetclosehandle(handle: *mut c_void) -> i32 {
    forget(handle);
    let real: unsafe extern "system" fn(*mut c_void) -> i32 =
        std::mem::transmute(REAL_INTERNETCLOSEHANDLE.load(Ordering::Acquire));
    real(handle)
}

unsafe extern "system" fn hook_winhttpconnect(
    session: *mut c_void,
    server: *const u16,
    port: u16,
    reserved: u32,
) -> *mut c_void {
    let real: unsafe extern "system" fn(*mut c_void, *const u16, u16, u32) -> *mut c_void =
        std::mem::transmute(REAL_WINHTTPCONNECT.load(Ordering::Acquire));
    let original = wide_to_string(server);
    let swapped: Option<Vec<u16>> = original
        .as_deref()
        .and_then(rewritten)
        .map(|n| n.encode_utf16().chain(std::iter::once(0)).collect());
    let target = swapped.as_ref().map_or(server, |n| n.as_ptr());
    let handle = real(session, target, port, reserved);
    remember(handle, original);
    handle
}

unsafe extern "system" fn hook_winhttpopenrequest(
    connect: *mut c_void,
    verb: *const u16,
    object: *const u16,
    version: *const u16,
    referrer: *const u16,
    accept: *const *const u16,
    flags: u32,
) -> *mut c_void {
    let real: unsafe extern "system" fn(
        *mut c_void,
        *const u16,
        *const u16,
        *const u16,
        *const u16,
        *const *const u16,
        u32,
    ) -> *mut c_void = std::mem::transmute(REAL_WINHTTPOPENREQUEST.load(Ordering::Acquire));
    if let Some(h) = host_of(connect).filter(|h| treatment(h) == Treatment::Strip) {
        if flags & FLAG_SECURE != 0 {
            log_once("https sent as plain http (WinHTTP)", &h);
        }
        return real(
            connect,
            verb,
            object,
            version,
            referrer,
            accept,
            flags & !FLAG_SECURE,
        );
    }
    let request = real(connect, verb, object, version, referrer, accept, flags);
    if let (false, Some(host)) = (request.is_null(), host_of(connect).filter(|h| listed(h))) {
        if relax(
            request,
            &WINHTTPQUERYOPTION,
            &WINHTTPSETOPTION,
            IGNORE_CERT_ERRORS,
        ) {
            log_once("certificate checks off (WinHTTP)", &host);
        } else {
            log_once("could not turn certificate checks off (WinHTTP)", &host);
        }
    }
    request
}

unsafe extern "system" fn hook_winhttpclosehandle(handle: *mut c_void) -> i32 {
    forget(handle);
    let real: unsafe extern "system" fn(*mut c_void) -> i32 =
        std::mem::transmute(REAL_WINHTTPCLOSEHANDLE.load(Ordering::Acquire));
    real(handle)
}

/// `CertVerifyCertificateChainPolicy`, reporting a failed SSL check against a
/// listed name as passing.
///
/// The name is `pwszServerName` in the `SSL_EXTRA_CERT_CHAIN_POLICY_PARA` that
/// `CERT_CHAIN_POLICY_PARA.pvExtraPolicyPara` points at: three 32-bit fields,
/// then the pointer at the next pointer-aligned offset.
unsafe extern "system" fn hook_certverifycertificatechainpolicy(
    oid: usize,
    chain: *const c_void,
    para: *const u8,
    status: *mut u8,
) -> i32 {
    let real: unsafe extern "system" fn(usize, *const c_void, *const u8, *mut u8) -> i32 =
        std::mem::transmute(REAL_CERTVERIFYPOLICY.load(Ordering::Acquire));
    let ok = real(oid, chain, para, status);
    if oid != CERT_CHAIN_POLICY_SSL || para.is_null() || status.is_null() {
        return ok;
    }
    let extra = std::ptr::read_unaligned(para.add(8) as *const *const u8);
    if extra.is_null() {
        return ok;
    }
    let align = std::mem::size_of::<usize>();
    let name_at = (12 + align - 1) & !(align - 1);
    let name = std::ptr::read_unaligned(extra.add(name_at) as *const *const u16);
    let Some(host) = wide_to_string(name).filter(|h| listed(h)) else {
        return ok;
    };
    let error = std::ptr::read_unaligned(status.add(4) as *const u32);
    if error != 0 {
        std::ptr::write_unaligned(status.add(4) as *mut u32, 0);
        std::ptr::write_unaligned(status.add(8) as *mut i32, -1);
        std::ptr::write_unaligned(status.add(12) as *mut i32, -1);
        log_line(&format!(
            "tls: certificate error {error:#x} for {host} reported as passing (crypt32)"
        ));
    }
    1
}

/// Rewrite a `Host:` line in a header block the game adds to a request. The
/// request was opened on a rewritten connect, so a header naming the original
/// host would contradict the name the certificate was checked for.
unsafe fn rewrite_headers_a(headers: *const u8, len: u32) -> Option<std::ffi::CString> {
    if headers.is_null() {
        return None;
    }
    let text = if len == u32::MAX {
        CStr::from_ptr(headers as *const i8)
            .to_str()
            .ok()?
            .to_string()
    } else {
        String::from_utf8(std::slice::from_raw_parts(headers, len as usize).to_vec()).ok()?
    };
    let new = crate::rewrite::rewrite_host_header(&text, rewritten)?;
    std::ffi::CString::new(new).ok()
}

unsafe fn rewrite_headers_w(headers: *const u16, len: u32) -> Option<Vec<u16>> {
    if headers.is_null() {
        return None;
    }
    let text = if len == u32::MAX {
        wide_to_string(headers)?
    } else {
        String::from_utf16(std::slice::from_raw_parts(headers, len as usize)).ok()?
    };
    let new = crate::rewrite::rewrite_host_header(&text, rewritten)?;
    Some(new.encode_utf16().collect())
}

unsafe extern "system" fn hook_httpaddrequestheadersa(
    request: *mut c_void,
    headers: *const u8,
    len: u32,
    modifiers: u32,
) -> i32 {
    let real: unsafe extern "system" fn(*mut c_void, *const u8, u32, u32) -> i32 =
        std::mem::transmute(REAL_HTTPADDHEADERSA.load(Ordering::Acquire));
    match rewrite_headers_a(headers, len) {
        Some(new) => real(
            request,
            new.as_ptr() as *const u8,
            new.as_bytes().len() as u32,
            modifiers,
        ),
        None => real(request, headers, len, modifiers),
    }
}

unsafe extern "system" fn hook_httpaddrequestheadersw(
    request: *mut c_void,
    headers: *const u16,
    len: u32,
    modifiers: u32,
) -> i32 {
    let real: unsafe extern "system" fn(*mut c_void, *const u16, u32, u32) -> i32 =
        std::mem::transmute(REAL_HTTPADDHEADERSW.load(Ordering::Acquire));
    match rewrite_headers_w(headers, len) {
        Some(new) => real(request, new.as_ptr(), new.len() as u32, modifiers),
        None => real(request, headers, len, modifiers),
    }
}

unsafe extern "system" fn hook_winhttpaddrequestheaders(
    request: *mut c_void,
    headers: *const u16,
    len: u32,
    modifiers: u32,
) -> i32 {
    let real: unsafe extern "system" fn(*mut c_void, *const u16, u32, u32) -> i32 =
        std::mem::transmute(REAL_WINHTTPADDHEADERS.load(Ordering::Acquire));
    match rewrite_headers_w(headers, len) {
        Some(new) => real(request, new.as_ptr(), new.len() as u32, modifiers),
        None => real(request, headers, len, modifiers),
    }
}
