//! The ws2_32 hooks behind [`crate::ports`].
//!
//! Outbound, the destination is copied with its port changed and the copy is
//! what the real function sees; the caller's structure is never written.
//! Inbound, the source a receive reports is written back in the caller's own
//! buffer, since reporting it is the whole point of that buffer.
//!
//! `connect` itself is hooked in `hook.rs`, where it already logged every
//! connection, and calls [`outbound`] from there.
//!
//! What is not covered: `ConnectEx`, which a program reaches through a
//! function pointer from `WSAIoctl` rather than an import, and the source
//! address of an overlapped `WSARecvFrom` that completes later, which the
//! system writes after this hook has returned. The second is logged when it
//! happens.

use std::collections::HashSet;
use std::ffi::c_void;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::hook::{capture as capture_one, policy, Hook};
use crate::log::log_line;
use crate::sys::*;

static REAL_WSACONNECT: AtomicUsize = AtomicUsize::new(0);
static REAL_SENDTO: AtomicUsize = AtomicUsize::new(0);
static REAL_WSASENDTO: AtomicUsize = AtomicUsize::new(0);
static REAL_RECVFROM: AtomicUsize = AtomicUsize::new(0);
static REAL_WSARECVFROM: AtomicUsize = AtomicUsize::new(0);
static REAL_GETPEERNAME: AtomicUsize = AtomicUsize::new(0);
static WSAGETLASTERROR: AtomicUsize = AtomicUsize::new(0);
static REAL_BIND: AtomicUsize = AtomicUsize::new(0);
static REAL_GETSOCKNAME: AtomicUsize = AtomicUsize::new(0);

const SOCKET_ERROR: i32 = -1;
const WSA_IO_PENDING: i32 = 997;

/// Each known server address and the entry it belongs to, by index into
/// `Policy::servers`. See [`crate::ports`].
static SERVER: Mutex<Vec<(Ipv4Addr, usize)>> = Mutex::new(Vec::new());

pub(crate) fn add_server_address(addr: Ipv4Addr, server: usize) {
    if let Ok(mut s) = SERVER.lock() {
        if !s.contains(&(addr, server)) {
            s.push((addr, server));
            let name = policy()
                .and_then(|p| p.servers.get(server))
                .map_or("?", |s| s.name());
            log_line(&format!("ports: {addr} is {name}"));
        }
    }
}

/// The port moves that apply toward `addr`, from every entry it belongs to.
fn moves_for(addr: Ipv4Addr) -> Vec<usize> {
    SERVER
        .lock()
        .map(|s| {
            s.iter()
                .filter(|(a, _)| *a == addr)
                .map(|(_, i)| *i)
                .collect()
        })
        .unwrap_or_default()
}

fn active() -> bool {
    policy().is_some_and(|p| p.moves_ports())
}

fn logging() -> bool {
    policy().is_some_and(|p| p.log_datagrams)
}

/// One line per datagram, for the first twenty to and from each address
/// and every hundredth after.
unsafe fn log_datagram(dir: &str, addr: *const c_void, addrlen: i32, data: *const u8, len: i32) {
    if !logging()
        || addr.is_null()
        || (addrlen as usize) < std::mem::size_of::<SOCKADDR_IN>()
        || len < 0
    {
        return;
    }
    let sa = std::ptr::read_unaligned(addr as *const SOCKADDR_IN);
    if sa.family != AF_INET {
        return;
    }
    let ip = Ipv4Addr::from(sa.addr.to_ne_bytes());
    let port = u16::from_be(sa.port);
    static COUNTS: Mutex<Option<std::collections::HashMap<(bool, Ipv4Addr, u16), u32>>> =
        Mutex::new(None);
    let n = {
        let Ok(mut c) = COUNTS.lock() else { return };
        let e = c
            .get_or_insert_with(Default::default)
            .entry((dir == "out", ip, port))
            .or_insert(0);
        *e += 1;
        *e
    };
    if n > 20 && n % 100 != 0 {
        return;
    }
    let shown = (len as usize).min(24);
    let head: String = if data.is_null() {
        String::new()
    } else {
        std::slice::from_raw_parts(data, shown)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    log_line(&format!("udp {dir} {ip}:{port} #{n} len {len} {head}"));
}

pub(crate) fn capture(ws2: HMODULE) -> Vec<Hook> {
    let Some(p) = policy().filter(|p| p.moves_ports() || p.log_datagrams || p.bind_ip.is_some())
    else {
        return Vec::new();
    };
    for (i, server) in p.servers.iter().enumerate() {
        if !server.ports.is_empty() {
            for addr in &server.addresses {
                add_server_address(*addr, i);
            }
        }
    }
    let mut out = Vec::new();
    unsafe {
        let hooks: [(&'static [u8], &'static AtomicUsize, usize); 6] = [
            (
                b"WSAConnect\0",
                &REAL_WSACONNECT,
                hook_wsaconnect as *const () as usize,
            ),
            (b"sendto\0", &REAL_SENDTO, hook_sendto as *const () as usize),
            (
                b"WSASendTo\0",
                &REAL_WSASENDTO,
                hook_wsasendto as *const () as usize,
            ),
            (
                b"recvfrom\0",
                &REAL_RECVFROM,
                hook_recvfrom as *const () as usize,
            ),
            (
                b"WSARecvFrom\0",
                &REAL_WSARECVFROM,
                hook_wsarecvfrom as *const () as usize,
            ),
            (
                b"getpeername\0",
                &REAL_GETPEERNAME,
                hook_getpeername as *const () as usize,
            ),
        ];
        for (name, real, replacement) in hooks {
            out.extend(capture_one(ws2, name, real, replacement, false));
        }
        if p.bind_ip.is_some() {
            out.extend(capture_one(
                ws2,
                b"bind\0",
                &REAL_BIND,
                hook_bind as *const () as usize,
                false,
            ));
            REAL_GETSOCKNAME.store(
                GetProcAddress(ws2, b"getsockname\0".as_ptr()) as usize,
                Ordering::Release,
            );
            if let Some(ip) = p.bind_ip {
                log_line(&format!("bind_ip: unbound IPv4 sockets bind to {ip}"));
            }
        }
        if !ws2.is_null() {
            let p = GetProcAddress(ws2, b"WSAGetLastError\0".as_ptr());
            WSAGETLASTERROR.store(p as usize, Ordering::Release);
        }
    }
    log_line(&format!(
        "ports: {} socket functions hooked for port moves",
        out.len() + 1
    ));
    out
}

/// Log a move once per destination, so a stream of datagrams is one line.
fn log_move(what: &str, addr: Ipv4Addr, from: u16, to: u16) {
    static SEEN: Mutex<Option<HashSet<(Ipv4Addr, u16, u16)>>> = Mutex::new(None);
    let Ok(mut seen) = SEEN.lock() else { return };
    if seen
        .get_or_insert_with(HashSet::new)
        .insert((addr, from, to))
    {
        log_line(&format!("ports: {what} {addr}:{from} moved to port {to}"));
    }
}

/// The destination with its port moved, if its server entry moves it.
pub(crate) unsafe fn outbound(addr: *const c_void, len: i32) -> Option<SOCKADDR_IN> {
    if !active() || addr.is_null() || (len as usize) < std::mem::size_of::<SOCKADDR_IN>() {
        return None;
    }
    let sa = std::ptr::read_unaligned(addr as *const SOCKADDR_IN);
    if sa.family != AF_INET {
        return None;
    }
    let ip = Ipv4Addr::from(sa.addr.to_ne_bytes());
    let port = u16::from_be(sa.port);
    let policy = policy()?;
    let to = moves_for(ip)
        .into_iter()
        .find_map(|i| policy.servers.get(i)?.ports.outbound(port))?;
    log_move("to", ip, port, to);
    Some(SOCKADDR_IN {
        port: to.to_be(),
        ..sa
    })
}

/// Report a reply from a moved port as coming from the original one.
pub(crate) unsafe fn inbound(addr: *mut c_void, len: *const i32) {
    if !active()
        || addr.is_null()
        || len.is_null()
        || (*len as usize) < std::mem::size_of::<SOCKADDR_IN>()
    {
        return;
    }
    let mut sa = std::ptr::read_unaligned(addr as *const SOCKADDR_IN);
    if sa.family != AF_INET {
        return;
    }
    let ip = Ipv4Addr::from(sa.addr.to_ne_bytes());
    let port = u16::from_be(sa.port);
    let Some(policy) = policy() else { return };
    let Some(original) = moves_for(ip)
        .into_iter()
        .find_map(|i| policy.servers.get(i)?.ports.inbound(port))
    else {
        return;
    };
    sa.port = original.to_be();
    std::ptr::write_unaligned(addr as *mut SOCKADDR_IN, sa);
}

fn moved_ptr(moved: &Option<SOCKADDR_IN>, original: *const c_void) -> *const c_void {
    match moved {
        Some(sa) => sa as *const SOCKADDR_IN as *const c_void,
        None => original,
    }
}

unsafe fn real<T>(slot: &AtomicUsize) -> T {
    std::mem::transmute_copy(&slot.load(Ordering::Acquire))
}

/// The configured per-client source address, if any.
fn bind_ip() -> Option<Ipv4Addr> {
    policy().and_then(|p| p.bind_ip)
}

/// Bind a socket that has no local address yet to the configured one, ahead
/// of its first connect or send. A socket the game already bound is left
/// alone.
pub(crate) unsafe fn ensure_bound(s: usize) {
    let Some(ip) = bind_ip() else { return };
    let (bind, getsockname) = (
        REAL_BIND.load(Ordering::Acquire),
        REAL_GETSOCKNAME.load(Ordering::Acquire),
    );
    if bind == 0 || getsockname == 0 {
        return;
    }
    let getsockname: unsafe extern "system" fn(usize, *mut SOCKADDR_IN, *mut i32) -> i32 =
        std::mem::transmute(getsockname);
    let mut cur = SOCKADDR_IN {
        family: 0,
        port: 0,
        addr: 0,
        zero: [0; 8],
    };
    let mut len = std::mem::size_of::<SOCKADDR_IN>() as i32;
    let rc = getsockname(s, &mut cur, &mut len);
    // A failure means no local address yet; a bound one reports a port.
    if rc == 0 && (cur.family != AF_INET || cur.port != 0 || cur.addr != 0) {
        return;
    }
    let want = SOCKADDR_IN {
        family: AF_INET,
        port: 0,
        addr: u32::from_ne_bytes(ip.octets()),
        zero: [0; 8],
    };
    let bind: unsafe extern "system" fn(usize, *const c_void, i32) -> i32 =
        std::mem::transmute(bind);
    bind(
        s,
        &want as *const SOCKADDR_IN as *const c_void,
        std::mem::size_of::<SOCKADDR_IN>() as i32,
    );
}

/// A bind to the wildcard address becomes a bind to the configured one, with
/// the port the game asked for.
unsafe extern "system" fn hook_bind(s: usize, name: *const c_void, len: i32) -> i32 {
    let f: unsafe extern "system" fn(usize, *const c_void, i32) -> i32 = real(&REAL_BIND);
    if let Some(ip) = bind_ip() {
        if !name.is_null() && len as usize >= std::mem::size_of::<SOCKADDR_IN>() {
            let sa = std::ptr::read_unaligned(name as *const SOCKADDR_IN);
            if sa.family == AF_INET && sa.addr == 0 {
                let moved = SOCKADDR_IN {
                    addr: u32::from_ne_bytes(ip.octets()),
                    ..sa
                };
                log_line(&format!(
                    "bind_ip: bind to port {} moved to {ip}",
                    u16::from_be(sa.port)
                ));
                return f(s, &moved as *const SOCKADDR_IN as *const c_void, len);
            }
        }
    }
    f(s, name, len)
}

unsafe extern "system" fn hook_wsaconnect(
    s: usize,
    name: *const c_void,
    len: i32,
    caller: *mut c_void,
    callee: *mut c_void,
    sqos: *mut c_void,
    gqos: *mut c_void,
) -> i32 {
    let f: unsafe extern "system" fn(
        usize,
        *const c_void,
        i32,
        *mut c_void,
        *mut c_void,
        *mut c_void,
        *mut c_void,
    ) -> i32 = real(&REAL_WSACONNECT);
    let moved = outbound(name, len);
    ensure_bound(s);
    f(s, moved_ptr(&moved, name), len, caller, callee, sqos, gqos)
}

unsafe extern "system" fn hook_sendto(
    s: usize,
    buf: *const u8,
    len: i32,
    flags: i32,
    to: *const c_void,
    tolen: i32,
) -> i32 {
    let f: unsafe extern "system" fn(usize, *const u8, i32, i32, *const c_void, i32) -> i32 =
        real(&REAL_SENDTO);
    let moved = outbound(to, tolen);
    log_datagram("out", to, tolen, buf, len);
    ensure_bound(s);
    f(s, buf, len, flags, moved_ptr(&moved, to), tolen)
}

/// The destination is copied by the system during the call, so a copy on
/// this stack is enough even for an overlapped send.
unsafe extern "system" fn hook_wsasendto(
    s: usize,
    buffers: *const c_void,
    count: u32,
    sent: *mut u32,
    flags: u32,
    to: *const c_void,
    tolen: i32,
    overlapped: *mut c_void,
    routine: *mut c_void,
) -> i32 {
    let f: unsafe extern "system" fn(
        usize,
        *const c_void,
        u32,
        *mut u32,
        u32,
        *const c_void,
        i32,
        *mut c_void,
        *mut c_void,
    ) -> i32 = real(&REAL_WSASENDTO);
    let moved = outbound(to, tolen);
    ensure_bound(s);
    if count > 0 && !buffers.is_null() {
        // WSABUF: a u32 length, then the pointer.
        let len = std::ptr::read_unaligned(buffers as *const u32) as i32;
        let data = std::ptr::read_unaligned(
            (buffers as *const u8).add(std::mem::size_of::<usize>()) as *const *const u8,
        );
        log_datagram("out", to, tolen, data, len);
    }
    f(
        s,
        buffers,
        count,
        sent,
        flags,
        moved_ptr(&moved, to),
        tolen,
        overlapped,
        routine,
    )
}

unsafe extern "system" fn hook_recvfrom(
    s: usize,
    buf: *mut u8,
    len: i32,
    flags: i32,
    from: *mut c_void,
    fromlen: *mut i32,
) -> i32 {
    let f: unsafe extern "system" fn(usize, *mut u8, i32, i32, *mut c_void, *mut i32) -> i32 =
        real(&REAL_RECVFROM);
    let n = f(s, buf, len, flags, from, fromlen);
    if n != SOCKET_ERROR {
        if !fromlen.is_null() {
            log_datagram("in", from, *fromlen, buf, n);
        }
        inbound(from, fromlen);
    }
    n
}

unsafe extern "system" fn hook_wsarecvfrom(
    s: usize,
    buffers: *mut c_void,
    count: u32,
    received: *mut u32,
    flags: *mut u32,
    from: *mut c_void,
    fromlen: *mut i32,
    overlapped: *mut c_void,
    routine: *mut c_void,
) -> i32 {
    let f: unsafe extern "system" fn(
        usize,
        *mut c_void,
        u32,
        *mut u32,
        *mut u32,
        *mut c_void,
        *mut i32,
        *mut c_void,
        *mut c_void,
    ) -> i32 = real(&REAL_WSARECVFROM);
    let rc = f(
        s, buffers, count, received, flags, from, fromlen, overlapped, routine,
    );
    if rc == 0 {
        inbound(from, fromlen);
    } else if !from.is_null() && active() {
        let e = WSAGETLASTERROR.load(Ordering::Acquire);
        if e != 0 {
            let get: unsafe extern "system" fn() -> i32 = std::mem::transmute(e);
            static NOTED: AtomicBool = AtomicBool::new(false);
            if get() == WSA_IO_PENDING && !NOTED.swap(true, Ordering::AcqRel) {
                log_line("ports: an overlapped receive completes later; its source port cannot be mapped back");
            }
        }
    }
    rc
}

unsafe extern "system" fn hook_getpeername(s: usize, name: *mut c_void, len: *mut i32) -> i32 {
    let f: unsafe extern "system" fn(usize, *mut c_void, *mut i32) -> i32 = real(&REAL_GETPEERNAME);
    let rc = f(s, name, len);
    if rc == 0 {
        inbound(name, len);
    }
    rc
}
