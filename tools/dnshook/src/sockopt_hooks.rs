//! A socket's IP type-of-service, which Windows accepts and the compatibility layer may refuse.
//!
//! PES 2017's peer-to-peer setup marks its game socket with a DSCP value
//! before it sends anything: Konami's NTL library reads `IP_TOS` with
//! `getsockopt`, puts the value (46, Expedited Forwarding) in the upper six
//! bits, and writes it back with `setsockopt` (observed, control 4 of the
//! socket wrapper at `0x3b8c8ea`). If either call fails, NTL refuses the
//! setting, the P2P strategy start at `0x35f21e8` returns 0, and the match is
//! abandoned as `ER_MATCHING_RETRY` / `EYRH1707` before a single packet is sent
//! (observed under a compatibility layer, traced). Windows accepts `IP_TOS` on a UDP socket,
//! so the refusal is the compatibility layer's and not the game's.
//!
//! So for `IPPROTO_IP` / `IP_TOS` only, a failure is logged with its error code
//! and reported as success: `getsockopt` answers 0 (no marking), `setsockopt`
//! claims to have applied the value. The packets go unmarked, which on a home
//! network is what Windows does unless a policy enables DSCP anyway. Every
//! other option passes through untouched.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::hook::{capture as capture_one, Hook};
use crate::log::log_line;
use crate::sys::*;

static REAL_GETSOCKOPT: AtomicUsize = AtomicUsize::new(0);
static REAL_SETSOCKOPT: AtomicUsize = AtomicUsize::new(0);
static WSAGETLASTERROR: AtomicUsize = AtomicUsize::new(0);
/// One log line per direction, since NTL retries on every match attempt.
static LOGGED_GET: AtomicBool = AtomicBool::new(false);
static LOGGED_SET: AtomicBool = AtomicBool::new(false);

const IPPROTO_IP: i32 = 0;
/// Winsock 2's value (ws2ipdef.h), which is what a game built against it
/// passes; the old winsock.h value is 8.
const IP_TOS: i32 = 3;

pub(crate) fn capture(ws2: HMODULE) -> Vec<Hook> {
    unsafe {
        if !ws2.is_null() {
            let p = GetProcAddress(ws2, b"WSAGetLastError\0".as_ptr());
            WSAGETLASTERROR.store(p as usize, Ordering::Release);
        }
        [
            capture_one(
                ws2,
                b"getsockopt\0",
                &REAL_GETSOCKOPT,
                hook_getsockopt as *const () as usize,
                false,
            ),
            capture_one(
                ws2,
                b"setsockopt\0",
                &REAL_SETSOCKOPT,
                hook_setsockopt as *const () as usize,
                false,
            ),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

unsafe fn last_error() -> i32 {
    match WSAGETLASTERROR.load(Ordering::Acquire) {
        0 => 0,
        p => {
            let f: unsafe extern "system" fn() -> i32 = std::mem::transmute(p);
            f()
        }
    }
}

unsafe extern "system" fn hook_getsockopt(
    s: usize,
    level: i32,
    name: i32,
    value: *mut u8,
    len: *mut i32,
) -> i32 {
    let f: unsafe extern "system" fn(usize, i32, i32, *mut u8, *mut i32) -> i32 =
        std::mem::transmute(REAL_GETSOCKOPT.load(Ordering::Acquire));
    let r = f(s, level, name, value, len);
    if r == 0
        || level != IPPROTO_IP
        || name != IP_TOS
        || value.is_null()
        || len.is_null()
        || *len < 4
    {
        return r;
    }
    if !LOGGED_GET.swap(true, Ordering::AcqRel) {
        log_line(&format!(
            "sockopt: getsockopt IP_TOS failed ({}); answered 0",
            last_error()
        ));
    }
    std::ptr::write_unaligned(value as *mut u32, 0);
    *len = 4;
    0
}

unsafe extern "system" fn hook_setsockopt(
    s: usize,
    level: i32,
    name: i32,
    value: *const u8,
    len: i32,
) -> i32 {
    let f: unsafe extern "system" fn(usize, i32, i32, *const u8, i32) -> i32 =
        std::mem::transmute(REAL_SETSOCKOPT.load(Ordering::Acquire));
    let r = f(s, level, name, value, len);
    if r == 0 || level != IPPROTO_IP || name != IP_TOS {
        return r;
    }
    if !LOGGED_SET.swap(true, Ordering::AcqRel) {
        log_line(&format!(
            "sockopt: setsockopt IP_TOS failed ({}); reported as applied",
            last_error()
        ));
    }
    0
}
