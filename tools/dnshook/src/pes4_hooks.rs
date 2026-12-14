//! The ws2_32 hooks and the pairing thread behind [`crate::pes4`].
//!
//! PES4 imports every ws2_32 function by ordinal (READ, IAT
//! 0x9a5360-0x9a5394); `hook.rs` patches those by their bound address, so the
//! four hooked here (`bind` 2, `sendto` 20, `recvfrom` 17, `closesocket` 3)
//! are caught like any named import. They are patched into the game's own
//! modules only.
//!
//! The pairing thread talks to the pairing service and, on the host, punches
//! from the game socket. It calls the real functions, never the hooks, so its
//! own socket is never mistaken for the game's.

use std::ffi::c_void;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::hook::{capture as capture_one, policy, Hook};
use crate::log::log_line;
use crate::pes4::{
    is_punch, pairing_request, parse_pairing_reply, parse_seat_reply, set_settings_direct_ip,
    settings_check, settings_direct_ip, settings_port, PairReply, Pes4, Role, SeatReply, SeatUrl,
    PUNCH, SETTINGS_LEN,
};
use crate::sys::*;

static REAL_BIND: AtomicUsize = AtomicUsize::new(0);
static REAL_SENDTO: AtomicUsize = AtomicUsize::new(0);
static REAL_RECVFROM: AtomicUsize = AtomicUsize::new(0);
static REAL_CLOSESOCKET: AtomicUsize = AtomicUsize::new(0);
static REAL_SOCKET: AtomicUsize = AtomicUsize::new(0);
static REAL_SETSOCKOPT: AtomicUsize = AtomicUsize::new(0);
static REAL_WSASTARTUP: AtomicUsize = AtomicUsize::new(0);

/// The host's game socket: the one bound to the game port. Zero when the
/// game is not hosting.
static GAME_SOCKET: AtomicUsize = AtomicUsize::new(0);
/// This side's role: 0 until known, then 1 (host) or 2 (join). The table gives
/// it at load, or the panel's seat does once the pairing thread has read it.
static ROLE: AtomicU8 = AtomicU8::new(0);
/// This side's end of the relay pair, once the pairing service has answered.
static RELAY: Mutex<Option<SocketAddrV4>> = Mutex::new(None);
/// When the game itself last sent to the relay from its game socket, so the
/// pairing thread punches only while the game is quiet.
static LAST_GAME_SEND: AtomicU32 = AtomicU32::new(0);
static GAME_SENT: AtomicBool = AtomicBool::new(false);

const SOCKET_ERROR: i32 = -1;
const INVALID_SOCKET: usize = !0;
const SOCK_DGRAM: i32 = 2;
const IPPROTO_UDP: i32 = 17;
const SOL_SOCKET: i32 = 0xffff;
const SO_RCVTIMEO: i32 = 0x1006;

/// How often an unpaired side asks, and how often a paired one asks again, so
/// a pair the relay reclaimed for being idle is replaced (CHOSEN).
const ASK_UNPAIRED_MS: u32 = 2000;
const ASK_PAIRED_MS: u32 = 15000;
/// A quiet host game socket is punched this often (CHOSEN): well inside the
/// 30 s a home router commonly keeps an idle UDP mapping, and twice the
/// host's own 5000 ms keepalive (READ, 0x8c7290), so a host with a joiner
/// connected never needs one.
const PUNCH_MS: u32 = 10000;
/// How often the panel's seat is read again (CHOSEN): the panel gives a match
/// a new code when its joiner leaves, and a host whose game is already
/// running has to follow it to pair with the next joiner.
const SEAT_MS: u32 = 15000;

/// Read the panel's seat once. Plain std sockets from this thread, which the
/// hooks never see (they are patched into the game's modules only).
fn read_seat(seat: &SeatUrl) -> Result<SeatReply, String> {
    use std::io::{Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    use std::time::Duration;
    let wait = Duration::from_secs(2);
    let addr = seat
        .authority
        .to_socket_addrs()
        .map_err(|e| format!("{}: {e}", seat.authority))?
        .next()
        .ok_or_else(|| format!("{}: no address", seat.authority))?;
    let mut stream = TcpStream::connect_timeout(&addr, wait).map_err(|e| format!("{addr}: {e}"))?;
    stream.set_read_timeout(Some(wait)).ok();
    stream.set_write_timeout(Some(wait)).ok();
    stream
        .write_all(seat.request().as_bytes())
        .map_err(|e| format!("{addr}: {e}"))?;
    let mut response = Vec::new();
    stream
        .take(16 * 1024)
        .read_to_end(&mut response)
        .map_err(|e| format!("{addr}: {e}"))?;
    parse_seat_reply(&response).ok_or_else(|| format!("{addr}: not a seat reply"))
}

type BindFn = unsafe extern "system" fn(usize, *const c_void, i32) -> i32;
type SendToFn = unsafe extern "system" fn(usize, *const u8, i32, i32, *const c_void, i32) -> i32;
type RecvFromFn = unsafe extern "system" fn(usize, *mut u8, i32, i32, *mut c_void, *mut i32) -> i32;
type CloseSocketFn = unsafe extern "system" fn(usize) -> i32;
type SocketFn = unsafe extern "system" fn(i32, i32, i32) -> usize;
type SetSockOptFn = unsafe extern "system" fn(usize, i32, i32, *const u8, i32) -> i32;
type WsaStartupFn = unsafe extern "system" fn(u16, *mut u8) -> i32;

fn config() -> Option<&'static Pes4> {
    policy()?.pes4.as_ref()
}

unsafe fn real<T>(slot: &AtomicUsize) -> T {
    std::mem::transmute_copy(&slot.load(Ordering::Acquire))
}

fn role() -> Option<Role> {
    match ROLE.load(Ordering::Acquire) {
        1 => Some(Role::Host),
        2 => Some(Role::Join),
        _ => None,
    }
}

fn set_role(r: Role) {
    ROLE.store(if r == Role::Host { 1 } else { 2 }, Ordering::Release);
}

fn relay() -> Option<SocketAddrV4> {
    RELAY.lock().ok().and_then(|r| *r)
}

/// Write one line the first time `flag` is seen, for events that repeat with
/// every datagram.
fn once(flag: &AtomicBool, line: impl FnOnce() -> String) {
    if !flag.swap(true, Ordering::AcqRel) {
        say(&line());
    }
}

/// One log line, marked with this side's role: two instances sharing a game
/// folder share the log file too.
fn say(message: &str) {
    let role = role().map_or("?", Role::as_str);
    log_line(&format!("pes4 ({role}): {message}"));
}

unsafe fn read_v4(addr: *const c_void, len: i32) -> Option<SocketAddrV4> {
    if addr.is_null() || (len as usize) < std::mem::size_of::<SOCKADDR_IN>() {
        return None;
    }
    let sa = std::ptr::read_unaligned(addr as *const SOCKADDR_IN);
    (sa.family == AF_INET)
        .then(|| SocketAddrV4::new(Ipv4Addr::from(sa.addr.to_ne_bytes()), u16::from_be(sa.port)))
}

fn sockaddr(v4: SocketAddrV4) -> SOCKADDR_IN {
    SOCKADDR_IN {
        family: AF_INET,
        port: v4.port().to_be(),
        addr: u32::from_ne_bytes(v4.ip().octets()),
        zero: [0; 8],
    }
}

/// Write the joiner's Direct IP into `settings.dat` before the game reads it.
///
/// Runs from `DllMain`, under the loader lock, because the game reads the file
/// once at startup (0x403280) and only a write before that reaches the Direct
/// IP editor; a file read and write is safe there. A file that is missing or
/// not 912 bytes is left alone and the reason logged: the game writes its own
/// on first run, and the address can be typed in the editor instead.
pub(crate) fn prepare(dir: &str) {
    let Some(p) = config() else { return };
    if let Some(r) = p.role {
        set_role(r);
    }
    let named = |what: &str, v: Option<String>| {
        v.map_or(format!("{what} from the panel's seat"), |v| {
            format!("{what} {v}")
        })
    };
    say(&format!(
        "{}, {}, {}, game port {}, Direct IP {}",
        named("role", p.role.map(|r| r.as_str().to_string())),
        named("code", Some(p.code.clone()).filter(|c| !c.is_empty())),
        named("pairing service", p.server.map(|s| s.to_string())),
        p.game_port,
        p.direct_ip,
    ));
    match &p.seat {
        Some(seat) => say(&format!("seat http://{}{}", seat.authority, seat.path)),
        None => {}
    }
    // The role may still be unknown here (it comes from the seat once the
    // game is running), so a hook without one writes the address too: a host
    // never reads the field, a joiner has to have it before the game starts.
    if p.role == Some(Role::Host) {
        return;
    }
    let path = if p.settings.contains(':') || p.settings.starts_with('\\') {
        p.settings.clone()
    } else {
        format!("{dir}\\{}", p.settings)
    };
    let mut image = match std::fs::read(&path) {
        Ok(image) => image,
        Err(e) => {
            say(&format!(
                "cannot read {path} ({e}); start PES4 once so it writes one, or type {} in Direct IP",
                p.direct_ip
            ));
            return;
        }
    };
    if image.len() != SETTINGS_LEN {
        say(&format!(
            "{path} is {} bytes, not {SETTINGS_LEN}; left alone",
            image.len()
        ));
        return;
    }
    let (was, port) = (settings_direct_ip(&image), settings_port(&image));
    if port != p.game_port {
        say(&format!(
            "settings.dat's game port is {port}, the config's {}; the joiner dials {port}, so set pes4.game_port to it",
            p.game_port
        ));
    }
    if was == p.direct_ip && settings_check(&image).is_ok() {
        say(&format!("settings.dat Direct IP is already {was}"));
        return;
    }
    match set_settings_direct_ip(&mut image, p.direct_ip)
        .and_then(|()| std::fs::write(&path, &image).map_err(|e| e.to_string()))
    {
        Ok(()) => say(&format!(
            "settings.dat Direct IP set to {} (was {was})",
            p.direct_ip
        )),
        Err(e) => say(&format!("settings.dat not written: {e}")),
    }
}

pub(crate) fn capture(ws2: HMODULE) -> Vec<Hook> {
    if config().is_none() || ws2.is_null() {
        return Vec::new();
    }
    let mut out = Vec::new();
    unsafe {
        let hooks: [(&'static [u8], &'static AtomicUsize, usize); 4] = [
            (b"bind\0", &REAL_BIND, hook_bind as *const () as usize),
            (b"sendto\0", &REAL_SENDTO, hook_sendto as *const () as usize),
            (
                b"recvfrom\0",
                &REAL_RECVFROM,
                hook_recvfrom as *const () as usize,
            ),
            (
                b"closesocket\0",
                &REAL_CLOSESOCKET,
                hook_closesocket as *const () as usize,
            ),
        ];
        for (name, slot, replacement) in hooks {
            out.extend(capture_one(ws2, name, slot, replacement, true));
        }
        for (name, slot) in [
            (b"socket\0".as_ref(), &REAL_SOCKET),
            (b"setsockopt\0".as_ref(), &REAL_SETSOCKOPT),
            (b"WSAStartup\0".as_ref(), &REAL_WSASTARTUP),
        ] {
            slot.store(
                GetProcAddress(ws2, name.as_ptr()) as usize,
                Ordering::Release,
            );
        }
        let mut id = 0u32;
        let thread = CreateThread(
            std::ptr::null_mut(),
            0,
            pairing_thread,
            std::ptr::null_mut(),
            0,
            &mut id,
        );
        if thread.is_null() {
            say("no pairing thread; nothing will be paired");
        } else {
            CloseHandle(thread);
        }
    }
    say(&format!("{} socket functions hooked", out.len()));
    out
}

unsafe extern "system" fn hook_bind(s: usize, name: *const c_void, len: i32) -> i32 {
    let f: BindFn = real(&REAL_BIND);
    let r = f(s, name, len);
    if let (0, Some(p), Some(at)) = (r, config(), read_v4(name, len)) {
        if role() != Some(Role::Join) && at.port() == p.game_port {
            GAME_SOCKET.store(s, Ordering::Release);
            say(&format!("host game socket bound on {at}"));
        }
    }
    r
}

unsafe extern "system" fn hook_closesocket(s: usize) -> i32 {
    if s != 0
        && GAME_SOCKET
            .compare_exchange(s, 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    {
        say("host game socket closed");
    }
    let f: CloseSocketFn = real(&REAL_CLOSESOCKET);
    f(s)
}

unsafe extern "system" fn hook_sendto(
    s: usize,
    buf: *const u8,
    len: i32,
    flags: i32,
    to: *const c_void,
    tolen: i32,
) -> i32 {
    static REROUTED: AtomicBool = AtomicBool::new(false);
    static MAPPED: AtomicBool = AtomicBool::new(false);
    static UNPAIRED: AtomicBool = AtomicBool::new(false);
    let f: SendToFn = real(&REAL_SENDTO);
    if let (Some(p), Some(dest)) = (config(), read_v4(to, tolen)) {
        match (role(), relay()) {
            (Some(Role::Host), Some(end)) if dest == end => {
                let game = GAME_SOCKET.load(Ordering::Acquire);
                if game != 0 {
                    LAST_GAME_SEND.store(GetTickCount(), Ordering::Release);
                    GAME_SENT.store(true, Ordering::Release);
                }
                if game != 0 && s != game {
                    // The accept or decline reply (0x40e220, 0x40e2d0), sent
                    // from a fresh socket. Through the game socket, the relay
                    // sees the source it latched.
                    let n = if len >= 4 {
                        u16::from_le_bytes([*buf.add(2), *buf.add(3)])
                    } else {
                        0
                    };
                    say(&format!("a {len}-byte datagram (result {n}) from a fresh socket sent through the game socket"));
                    once(&REROUTED, || {
                        "replies from fresh sockets are rerouted from here on".to_string()
                    });
                    return f(game, buf, len, flags, to, tolen);
                }
            }
            (Some(Role::Join), Some(end)) => {
                if let Some(real_dest) = p.peer_map(end).outbound(dest) {
                    once(&MAPPED, || {
                        format!("joiner dials {dest}; sent to the relay at {real_dest}")
                    });
                    let moved = sockaddr(real_dest);
                    return f(
                        s,
                        buf,
                        len,
                        flags,
                        &moved as *const SOCKADDR_IN as *const c_void,
                        tolen,
                    );
                }
            }
            (Some(Role::Join), None)
                if dest == std::net::SocketAddrV4::new(p.direct_ip, p.game_port) =>
            {
                once(&UNPAIRED, || {
                    format!("joiner dials {dest} before pairing answered; sent unchanged")
                });
            }
            _ => {}
        }
    }
    let moved = crate::ports_hooks::outbound(to, tolen);
    let to = match &moved {
        Some(sa) => sa as *const SOCKADDR_IN as *const c_void,
        None => to,
    };
    f(s, buf, len, flags, to, tolen)
}

unsafe extern "system" fn hook_recvfrom(
    s: usize,
    buf: *mut u8,
    len: i32,
    flags: i32,
    from: *mut c_void,
    fromlen: *mut i32,
) -> i32 {
    static PUNCHED: AtomicBool = AtomicBool::new(false);
    static FIRST_FROM_RELAY: AtomicBool = AtomicBool::new(false);
    let f: RecvFromFn = real(&REAL_RECVFROM);
    let n = loop {
        let n = f(s, buf, len, flags, from, fromlen);
        if n > 0 && is_punch(std::slice::from_raw_parts(buf, n as usize)) {
            once(&PUNCHED, || {
                "a host punch reached the joiner through the relay; dropped".to_string()
            });
            continue;
        }
        break n;
    };
    if n == SOCKET_ERROR {
        return n;
    }
    if let (Some(p), Some(end)) = (config(), relay()) {
        if !fromlen.is_null() {
            if let Some(source) = read_v4(from, *fromlen) {
                if source == end {
                    once(&FIRST_FROM_RELAY, || {
                        format!("first {n}-byte datagram from the other player through {end}")
                    });
                    if role() == Some(Role::Join) {
                        if let Some(shown) = p.peer_map(end).inbound(source) {
                            std::ptr::write_unaligned(from as *mut SOCKADDR_IN, sockaddr(shown));
                        }
                    }
                    return n;
                }
            }
        }
    }
    crate::ports_hooks::inbound(from, fromlen);
    n
}

/// Pair, then keep the pairing fresh and, on the host, the NAT open.
unsafe extern "system" fn pairing_thread(_: *mut c_void) -> u32 {
    let Some(p) = config() else { return 0 };
    let mut wsa = [0u8; 512];
    if REAL_WSASTARTUP.load(Ordering::Acquire) != 0 {
        let startup: WsaStartupFn = real(&REAL_WSASTARTUP);
        startup(0x0202, wsa.as_mut_ptr());
    }
    let socket: SocketFn = real(&REAL_SOCKET);
    let sendto: SendToFn = real(&REAL_SENDTO);
    let recvfrom: RecvFromFn = real(&REAL_RECVFROM);
    let setsockopt: SetSockOptFn = real(&REAL_SETSOCKOPT);

    let sock = socket(AF_INET as i32, SOCK_DGRAM, IPPROTO_UDP);
    if sock == INVALID_SOCKET {
        say("no socket for the pairing service; nothing will be paired");
        return 0;
    }
    let timeout_ms: u32 = 1000;
    setsockopt(
        sock,
        SOL_SOCKET,
        SO_RCVTIMEO,
        &timeout_ms as *const u32 as *const u8,
        4,
    );

    let mut code = p.code.clone();
    let mut server = p.server;
    let mut last_seat: Option<u32> = None;
    let mut seat_said = String::new();
    let mut last_ask: Option<u32> = None;
    let mut last_said = String::new();
    let mut punched: Option<(usize, SocketAddrV4, u32)> = None;
    let mut punches = 0u32;

    loop {
        let now = GetTickCount();
        // Until role, code and pairing service are all known the seat is asked
        // as often as an unpaired side asks the pairing service.
        let complete = role().is_some() && !code.is_empty() && server.is_some();
        let seat_every = if complete { SEAT_MS } else { ASK_UNPAIRED_MS };
        if let Some(seat) = p
            .seat
            .as_ref()
            .filter(|_| last_seat.map_or(true, |t| now.wrapping_sub(t) >= seat_every))
        {
            last_seat = Some(now);
            let said = match read_seat(seat) {
                Ok(SeatReply::Seat { role: seated_role, code: seated, server: seated_server }) => {
                    if role().is_none() {
                        set_role(seated_role);
                        say(&format!("the panel's seat names the {} role", seated_role.as_str()));
                    }
                    if server.is_none() {
                        server = seated_server;
                        if let Some(s) = server {
                            say(&format!("the panel's seat names the pairing service {s}"));
                        }
                    }
                    if role() != Some(seated_role) {
                        format!(
                            "the panel's seat is now the {} role; start PES4 again to play it",
                            seated_role.as_str()
                        )
                    } else {
                        if seated != code {
                            if code.is_empty() {
                                say(&format!("the panel's seat names code {seated}; pairing with it"));
                            } else {
                                say(&format!("the panel's seat now names code {seated} (was {code}); pairing with it"));
                            }
                            code = seated;
                            if let Ok(mut r) = RELAY.lock() {
                                *r = None;
                            }
                            last_ask = None;
                            last_said.clear();
                        }
                        format!("seat: code {code}")
                    }
                }
                Ok(SeatReply::NoSeat(404)) => {
                    "no match on the panel for this player yet (404); the game runs, waiting for a match to be hosted or joined on the panel's PES4 page"
                        .to_string()
                }
                Ok(SeatReply::NoSeat(status)) => format!("the panel's seat answered {status}; trying again"),
                Err(e) => format!("the panel's seat did not answer ({e}); trying again"),
            };
            if said != seat_said {
                if !said.starts_with("seat: ") {
                    say(&said);
                }
                seat_said = said;
            }
        }
        let (Some(my_role), Some(server_v4), false) = (role(), server, code.is_empty()) else {
            Sleep(250);
            continue;
        };
        let request = pairing_request(my_role, &code);
        let server_addr = sockaddr(server_v4);
        let now = GetTickCount();
        let every = if relay().is_some() {
            ASK_PAIRED_MS
        } else {
            ASK_UNPAIRED_MS
        };
        if last_ask.map_or(true, |t| now.wrapping_sub(t) >= every) {
            last_ask = Some(now);
            sendto(
                sock,
                request.as_ptr(),
                request.len() as i32,
                0,
                &server_addr as *const SOCKADDR_IN as *const c_void,
                std::mem::size_of::<SOCKADDR_IN>() as i32,
            );
            let mut buf = [0u8; 256];
            let mut from: SOCKADDR_IN = std::mem::zeroed();
            let mut fromlen = std::mem::size_of::<SOCKADDR_IN>() as i32;
            let n = recvfrom(
                sock,
                buf.as_mut_ptr(),
                buf.len() as i32,
                0,
                &mut from as *mut SOCKADDR_IN as *mut c_void,
                &mut fromlen,
            );
            let said = if n > 0 {
                match parse_pairing_reply(&buf[..n as usize]) {
                    Some(PairReply::Wait) => "waiting for the other player".to_string(),
                    Some(PairReply::Relay(end)) => {
                        if let Ok(mut r) = RELAY.lock() {
                            *r = Some(end);
                        }
                        if end.ip() != server_v4.ip() {
                            format!("paired: relay end {end} (not the pairing service's address {}; the relay checks the address each side asked from)", server_v4.ip())
                        } else {
                            format!("paired: relay end {end}")
                        }
                    }
                    Some(PairReply::Error(reason)) => format!("refused: {reason}"),
                    None => format!("an answer that is not a pairing reply ({n} bytes)"),
                }
            } else {
                format!("no answer from {server_v4}")
            };
            if said != last_said {
                say(&format!("{said}"));
                last_said = said;
            }
        }

        if my_role == Role::Host {
            let game = GAME_SOCKET.load(Ordering::Acquire);
            if let (Some(end), true) = (relay(), game != 0) {
                let now = GetTickCount();
                let quiet = !GAME_SENT.load(Ordering::Acquire)
                    || now.wrapping_sub(LAST_GAME_SEND.load(Ordering::Acquire)) >= PUNCH_MS;
                let due = match punched {
                    Some((s, to, at)) => s != game || to != end || now.wrapping_sub(at) >= PUNCH_MS,
                    None => true,
                };
                if quiet && due {
                    let to = sockaddr(end);
                    let r = sendto(
                        game,
                        PUNCH.as_ptr(),
                        PUNCH.len() as i32,
                        0,
                        &to as *const SOCKADDR_IN as *const c_void,
                        std::mem::size_of::<SOCKADDR_IN>() as i32,
                    );
                    if punched.map_or(true, |(s, t, _)| s != game || t != end) {
                        say(&format!(
                            "punching {end} from the game socket ({})",
                            if r == SOCKET_ERROR {
                                "send failed"
                            } else {
                                "sent"
                            }
                        ));
                    }
                    punches += 1;
                    if punches % 30 == 0 {
                        say(&format!(
                            "{punches} punches sent while the game socket was quiet"
                        ));
                    }
                    punched = Some((game, end, now));
                }
            }
        }
        Sleep(250);
    }
}
