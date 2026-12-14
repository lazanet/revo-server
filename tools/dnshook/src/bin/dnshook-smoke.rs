//! Loads the hook the way a game does, and reports what it did.
//!
//! The DLL only runs on Windows, and the failure that matters most is a game
//! that dies at startup with nothing written down. This is a Windows executable
//! small enough to run under the compatibility layer on the build machine: it imports the same
//! functions the games import, so the hook patches its table the same way, and
//! it prints what came back instead of rendering a football match.
//!
//! Run it in a directory holding `winmm.dll` (this project's, renamed) and
//! `pes-dnshook.toml`.

#[cfg(not(windows))]
fn main() {
    eprintln!("this smoke test only runs on Windows; build it for a windows target");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).cloned().unwrap_or_default();
    unsafe {
        match arg(0).as_str() {
            "reg" => features::registry(&arg(1), &arg(2)),
            "port" => features::ports(arg(1).parse().unwrap_or(0), arg(2).parse().unwrap_or(0)),
            "https" => features::https(&arg(1), arg(2).parse().unwrap_or(443)),
            "openurl" => features::open_url(&arg(1)),
            "" => windows_main("localhost"),
            name => windows_main(name),
        }
    }
}

/// The client-side features, each exercised through the same imports a game
/// uses, so the hook patches this executable's table the way it patches a
/// game's.
#[cfg(windows)]
mod features {
    use std::ffi::CString;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExA(key: usize, sub: *const u8, opts: u32, sam: u32, out: *mut usize) -> i32;
        fn RegQueryValueExA(
            key: usize,
            name: *const u8,
            r: *mut u32,
            kind: *mut u32,
            data: *mut u8,
            size: *mut u32,
        ) -> i32;
        fn RegSetValueExA(
            key: usize,
            name: *const u8,
            r: u32,
            kind: u32,
            data: *const u8,
            size: u32,
        ) -> i32;
        fn RegCloseKey(key: usize) -> i32;
    }

    #[link(name = "ws2_32")]
    extern "system" {
        fn WSAStartup(version: u16, data: *mut u8) -> i32;
        fn socket(af: i32, ty: i32, proto: i32) -> usize;
        fn bind(s: usize, addr: *const u8, len: i32) -> i32;
        fn listen(s: usize, backlog: i32) -> i32;
        fn accept(s: usize, addr: *mut u8, len: *mut i32) -> usize;
        fn connect(s: usize, addr: *const u8, len: i32) -> i32;
        fn sendto(s: usize, buf: *const u8, len: i32, flags: i32, to: *const u8, tolen: i32)
            -> i32;
        fn recvfrom(
            s: usize,
            buf: *mut u8,
            len: i32,
            flags: i32,
            from: *mut u8,
            fromlen: *mut i32,
        ) -> i32;
        fn closesocket(s: usize) -> i32;
        fn WSAGetLastError() -> i32;
    }

    #[link(name = "wininet")]
    extern "system" {
        fn InternetOpenA(
            agent: *const u8,
            access: u32,
            proxy: *const u8,
            bypass: *const u8,
            flags: u32,
        ) -> usize;
        fn InternetConnectA(
            s: usize,
            host: *const u8,
            port: u16,
            u: *const u8,
            p: *const u8,
            service: u32,
            flags: u32,
            ctx: usize,
        ) -> usize;
        fn HttpOpenRequestA(
            c: usize,
            verb: *const u8,
            obj: *const u8,
            ver: *const u8,
            refr: *const u8,
            accept: *const *const u8,
            flags: u32,
            ctx: usize,
        ) -> usize;
        fn HttpSendRequestA(
            r: usize,
            headers: *const u8,
            len: u32,
            body: *const u8,
            blen: u32,
        ) -> i32;
        fn InternetReadFile(r: usize, buf: *mut u8, len: u32, read: *mut u32) -> i32;
        fn InternetCloseHandle(h: usize) -> i32;
        fn InternetOpenUrlA(
            s: usize,
            url: *const u8,
            headers: *const u8,
            len: u32,
            flags: u32,
            ctx: usize,
        ) -> usize;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLastError() -> u32;
    }

    #[link(name = "winmm")]
    extern "system" {
        fn timeGetTime() -> u32;
    }

    /// A forwarded export starts the hook on this thread, the way a game's
    /// first use of the proxied library does. The registry needs no such
    /// start; its hooks are installed before `main`.
    unsafe fn start_hook() {
        timeGetTime();
    }

    const HKLM: usize = 0x8000_0002u32 as i32 as isize as usize;

    pub unsafe fn registry(sub: &str, value: &str) {
        let sub = CString::new(sub).unwrap();
        let mut key = 0usize;
        let rc = RegOpenKeyExA(HKLM, sub.as_ptr() as *const u8, 0, 0x20019, &mut key);
        println!("RegOpenKeyExA -> {rc}, handle {key:#x}");
        if rc != 0 {
            return;
        }
        let name = CString::new(value).unwrap();
        let mut kind = 0u32;
        let mut size = 0u32;
        let rc = RegQueryValueExA(
            key,
            name.as_ptr() as *const u8,
            std::ptr::null_mut(),
            &mut kind,
            std::ptr::null_mut(),
            &mut size,
        );
        println!("RegQueryValueExA size -> {rc}, type {kind}, {size} bytes");
        let mut data = vec![0u8; size as usize];
        let rc = RegQueryValueExA(
            key,
            name.as_ptr() as *const u8,
            std::ptr::null_mut(),
            &mut kind,
            data.as_mut_ptr(),
            &mut size,
        );
        println!(
            "RegQueryValueExA -> {rc}: {:?}",
            String::from_utf8_lossy(&data[..size as usize])
        );
        let written = b"written\0";
        let rc = RegSetValueExA(
            key,
            b"smoke\0".as_ptr(),
            0,
            1,
            written.as_ptr(),
            written.len() as u32,
        );
        let mut back = [0u8; 16];
        let mut size = back.len() as u32;
        let rc2 = RegQueryValueExA(
            key,
            b"smoke\0".as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            back.as_mut_ptr(),
            &mut size,
        );
        println!(
            "RegSetValueExA -> {rc}, read back -> {rc2}: {:?}",
            String::from_utf8_lossy(&back[..size as usize])
        );
        println!("RegCloseKey -> {}", RegCloseKey(key));
    }

    fn sockaddr(port: u16) -> [u8; 16] {
        let mut sa = [0u8; 16];
        sa[0] = 2;
        sa[2..4].copy_from_slice(&port.to_be_bytes());
        sa[4..8].copy_from_slice(&[127, 0, 0, 1]);
        sa
    }

    /// Dial `dial` on 127.0.0.1 while listening on `open`. With a port rule
    /// moving one to the other, both the TCP connect and the UDP exchange
    /// arrive, and the UDP reply reports the port that was dialled.
    pub unsafe fn ports(dial: u16, open: u16) {
        start_hook();
        let mut wsadata = [0u8; 512];
        WSAStartup(0x0202, wsadata.as_mut_ptr());

        let server = socket(2, 1, 6);
        let at = sockaddr(open);
        println!(
            "tcp listen on {open}: bind {} listen {}",
            bind(server, at.as_ptr(), 16),
            listen(server, 1)
        );
        let client = socket(2, 1, 6);
        let to = sockaddr(dial);
        let rc = connect(client, to.as_ptr(), 16);
        println!(
            "tcp connect to {dial} -> {rc} (error {})",
            if rc == 0 { 0 } else { WSAGetLastError() }
        );
        if rc == 0 {
            let peer = accept(server, std::ptr::null_mut(), std::ptr::null_mut());
            println!("tcp accepted on {open}: {}", peer != usize::MAX);
            closesocket(peer);
        }
        closesocket(client);
        closesocket(server);

        let server = socket(2, 2, 17);
        bind(server, at.as_ptr(), 16);
        let client = socket(2, 2, 17);
        let local = sockaddr(0);
        bind(client, local.as_ptr(), 16);
        let rc = sendto(client, b"ping".as_ptr(), 4, 0, to.as_ptr(), 16);
        println!("udp sendto {dial} -> {rc}");
        let mut buf = [0u8; 16];
        let mut from = [0u8; 16];
        let mut fromlen = 16i32;
        let n = recvfrom(
            server,
            buf.as_mut_ptr(),
            16,
            0,
            from.as_mut_ptr(),
            &mut fromlen,
        );
        println!("udp received {n} bytes on {open}");
        if n > 0 {
            sendto(server, b"pong".as_ptr(), 4, 0, from.as_ptr(), fromlen);
            let mut src = [0u8; 16];
            let mut srclen = 16i32;
            let n = recvfrom(
                client,
                buf.as_mut_ptr(),
                16,
                0,
                src.as_mut_ptr(),
                &mut srclen,
            );
            println!(
                "udp reply {n} bytes, reported from port {}",
                u16::from_be_bytes([src[2], src[3]])
            );
        }
        closesocket(client);
        closesocket(server);
    }

    /// One HTTPS GET through WinINet, the way PES 2013 makes its requests:
    /// `INTERNET_FLAG_SECURE` on `HttpOpenRequest`, nothing else.
    pub unsafe fn https(host: &str, port: u16) {
        start_hook();
        let session = InternetOpenA(
            b"smoke\0".as_ptr(),
            1,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        let h = CString::new(host).unwrap();
        let conn = InternetConnectA(
            session,
            h.as_ptr() as *const u8,
            port,
            std::ptr::null(),
            std::ptr::null(),
            3,
            0,
            0,
        );
        let req = HttpOpenRequestA(
            conn,
            b"GET\0".as_ptr(),
            b"/\0".as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0x8080_0000,
            0,
        );
        let ok = HttpSendRequestA(req, std::ptr::null(), 0, std::ptr::null(), 0);
        if ok == 0 {
            println!("https {host}:{port} -> failed, error {}", GetLastError());
        } else {
            let mut buf = [0u8; 256];
            let mut read = 0u32;
            InternetReadFile(req, buf.as_mut_ptr(), buf.len() as u32, &mut read);
            println!(
                "https {host}:{port} -> ok: {:?}",
                String::from_utf8_lossy(&buf[..read as usize])
            );
        }
        InternetCloseHandle(req);
        InternetCloseHandle(conn);
        InternetCloseHandle(session);
    }
    /// One GET through `InternetOpenUrl`, which opens and sends in one call.
    pub unsafe fn open_url(url: &str) {
        start_hook();
        let session = InternetOpenA(
            b"smoke\0".as_ptr(),
            1,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        let u = CString::new(url).unwrap();
        let req = InternetOpenUrlA(
            session,
            u.as_ptr() as *const u8,
            std::ptr::null(),
            0,
            0x8000_0000,
            0,
        );
        if req == 0 {
            println!("openurl {url} -> failed, error {}", GetLastError());
        } else {
            let mut buf = [0u8; 256];
            let mut read = 0u32;
            InternetReadFile(req, buf.as_mut_ptr(), buf.len() as u32, &mut read);
            println!(
                "openurl {url} -> ok: {:?}",
                String::from_utf8_lossy(&buf[..read as usize])
            );
            InternetCloseHandle(req);
        }
        InternetCloseHandle(session);
    }
}

#[cfg(windows)]
unsafe fn windows_main(name: &str) {
    use std::ffi::CString;

    // Imported statically so they land in this executable's import table, which
    // is what the hook patches. Calling through a `GetProcAddress` pointer
    // instead would test nothing.
    #[link(name = "ws2_32")]
    extern "system" {
        fn WSAStartup(version: u16, data: *mut u8) -> i32;
        fn getaddrinfo(
            node: *const u8,
            service: *const u8,
            hints: *const u8,
            res: *mut *mut u8,
        ) -> i32;
        fn freeaddrinfo(res: *mut u8);
    }
    #[link(name = "winmm")]
    extern "system" {
        fn timeGetTime() -> u32;
    }

    let mut wsadata = [0u8; 512];
    let rc = WSAStartup(0x0202, wsadata.as_mut_ptr());
    println!("WSAStartup -> {rc}");

    // Exercising a forwarded export separately from the hook: a proxy DLL that
    // cannot reach the real library shows up here rather than as a frozen game.
    let t1 = timeGetTime();
    let t2 = timeGetTime();
    println!("timeGetTime -> {t1}, then {t2}");
    if t1 == 0 && t2 == 0 {
        println!("  WARNING: a clock stuck at zero means forwarding failed");
    }

    let node = CString::new(name).unwrap();
    let mut res: *mut u8 = std::ptr::null_mut();
    let rc = getaddrinfo(
        node.as_ptr() as *const u8,
        std::ptr::null(),
        std::ptr::null(),
        &mut res,
    );
    println!("getaddrinfo({name}) -> {rc}");
    if rc != 0 || res.is_null() {
        println!("  no result");
        return;
    }

    // ADDRINFOA: ai_addr is the seventh field, and on this target the first six
    // occupy 32 bytes.
    let mut cur = res;
    while !cur.is_null() {
        let family = std::ptr::read_unaligned(cur.add(4) as *const i32);
        let addr = std::ptr::read_unaligned(cur.add(32) as *const *const u8);
        if family == 2 && !addr.is_null() {
            let octets = std::slice::from_raw_parts(addr.add(4), 4);
            println!(
                "  -> {}.{}.{}.{}",
                octets[0], octets[1], octets[2], octets[3]
            );
        } else {
            println!("  -> family {family}");
        }
        cur = std::ptr::read_unaligned(cur.add(40) as *const *mut u8);
    }
    freeaddrinfo(res);
}
