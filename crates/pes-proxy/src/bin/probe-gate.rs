//! Ask an unknown server which framing it speaks.
//!
//! Written for PES 2021, whose framing this project assumes and has never
//! confirmed, and useful against any server in this family.
//!
//! ```text
//! cargo run --bin probe-gate - 203.0.113.104 --port 15010 --port 28010
//! ```
//!
//! It sends the first thing a real client of the key-value generation sends,
//! `CMD_GET_SVRLIST`, once per candidate framing, and reports which framing
//! decodes the reply. A server that answers under one of them has settled the
//! question. A server that answers bytes no known framing parses has still said
//! something, and the hex is kept.
//!
//! # Why this is a binary in the workspace and not a script
//!
//! The first version of this was a Python script that built the frame by hand.
//! Run against this project's own PES 2013 gate it got no reply at all: the
//! key-value era Blowfish-encrypts its body behind an inner header, and a
//! plaintext body is unreadable, so the server logged a warning and said
//! nothing. A probe that cannot get an answer out of a server we control would
//! have been useless pointed at one we do not.
//!
//! So it builds the request with [`pes_era_keyvalue::envelope`] and reads the
//! reply with [`pes_proto::identify`], which is the same code the server uses.
//! There is nothing here to drift out of agreement with the protocol.
//!
//! `--ask CMD_X` (repeatable) sends that command instead, on a connection of
//! its own, with the fields a real PES 2013 client puts on its gate requests,
//! and `--out file.jsonl` records both directions in `revoserver-proxy --raw` form so
//! the decoders that read captures read these too. That is how a remote
//! server's server list and URL list are read: the same first requests any client sends.
//!
//! # What it deliberately does not do
//!
//! Scan. Ports are named on the command line, one connection is made to each,
//! and the process disconnects. That is the traffic of a client starting up.
//! Pointing this at somebody else's server is fine; enumerating it is not the
//! job.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_proto::{encode_with, identify, Framing, KvMessage, LoginCipher};

/// Framings to try, in the order their evidence is worth. `PES2021` is not
/// listed because it is byte-identical to `PES2013`.
const TRY: &[(&str, Framing)] = &[("pes2013", Framing::PES2013), ("pes6", Framing::PES6)];

/// Enough for one frame of any framing in this family.
const READ_CAP: usize = 8192;

fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(host) = args.next() else {
        eprintln!(
            "usage: probe-gate <host> --port <n> [--port <n>...] [--timeout <seconds>]\n\
             \n\
             Sends one CMD_GET_SVRLIST per candidate framing to each port and\n\
             reports which framing decodes the reply."
        );
        return std::process::ExitCode::FAILURE;
    };

    let mut ports = Vec::new();
    let mut timeout = Duration::from_secs(6);
    let mut asks: Vec<String> = Vec::new();
    let mut out: Option<std::fs::File> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => match args.next().and_then(|v| v.parse().ok()) {
                Some(p) => ports.push(p),
                None => {
                    eprintln!("--port needs a number");
                    return std::process::ExitCode::FAILURE;
                }
            },
            "--timeout" => match args.next().and_then(|v| v.parse().ok()) {
                Some(s) => timeout = Duration::from_secs_f64(s),
                None => {
                    eprintln!("--timeout needs a number of seconds");
                    return std::process::ExitCode::FAILURE;
                }
            },
            "--ask" => match args.next() {
                Some(c) => asks.push(c),
                None => {
                    eprintln!("--ask needs a command name");
                    return std::process::ExitCode::FAILURE;
                }
            },
            "--out" => match args.next().map(std::fs::File::create) {
                Some(Ok(f)) => out = Some(f),
                _ => {
                    eprintln!("--out needs a writable path");
                    return std::process::ExitCode::FAILURE;
                }
            },
            other => {
                eprintln!("unknown argument {other:?}");
                return std::process::ExitCode::FAILURE;
            }
        }
    }
    if ports.is_empty() {
        eprintln!("name at least one --port; PES 2021's gate port is not known");
        return std::process::ExitCode::FAILURE;
    }

    if !asks.is_empty() {
        let mut conn = 0u64;
        for port in &ports {
            for command in &asks {
                conn += 1;
                match ask(&host, *port, command, timeout) {
                    Ok((sent, reply)) => {
                        println!("{host}:{port} {command}: {} bytes back", reply.len());
                        if let Some(f) = out.as_mut() {
                            use std::io::Write as _;
                            for (dir, bytes) in [("c2s", &sent), ("s2c", &reply)] {
                                let _ = writeln!(
                                    f,
                                    "{{\"kind\":\"raw\",\"conn\":{conn},\"port\":{port},\"dir\":\"{dir}\",\"len\":{},\"bytes\":\"{}\"}}",
                                    bytes.len(),
                                    hex(bytes)
                                );
                            }
                        }
                    }
                    Err(e) => println!("{host}:{port} {command}: {e}"),
                }
            }
        }
        return std::process::ExitCode::SUCCESS;
    }

    let mut answered = false;
    for port in ports {
        for (name, framing) in TRY {
            match probe(&host, port, framing, timeout) {
                Err(e) => {
                    println!("{host}:{port} as {name:8} {e}");
                    // A port that refuses or never answers does so for every
                    // framing, so there is nothing to learn from the rest.
                    break;
                }
                Ok(reply) if reply.is_empty() => {
                    println!("{host}:{port} as {name:8} connected, no reply");
                }
                Ok(reply) => {
                    answered = true;
                    let found = identify(&reply, READ_CAP);
                    println!(
                        "{host}:{port} as {name:8} {} bytes back: {}",
                        reply.len(),
                        pes_proto::describe(&reply, READ_CAP),
                    );
                    println!("    hex: {}", hex(&reply));
                    if let Some(best) = found.first() {
                        println!(
                            "    -> speaks {} (packet id {:#06x})",
                            best.framing, best.id,
                        );
                    }
                }
            }
        }
    }

    if !answered {
        println!(
            "\nNothing answered. That is not necessarily a closed port: a server \n\
             whose body encoding differs will read the frame and decline to reply."
        );
    }
    std::process::ExitCode::SUCCESS
}

/// One connection, one request, whatever comes back.
fn probe(host: &str, port: u16, framing: &Framing, timeout: Duration) -> Result<Vec<u8>, String> {
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("resolving: {e}"))?
        .next()
        .ok_or_else(|| "resolved to nothing".to_string())?;

    let mut sock =
        TcpStream::connect_timeout(&addr, timeout).map_err(|e| format!("connect: {e}"))?;
    sock.set_read_timeout(Some(timeout)).ok();
    sock.set_write_timeout(Some(timeout)).ok();

    // Built the way the server builds it: the key-value body is Blowfish behind
    // an inner header, and a plaintext one is simply unreadable.
    let cipher = LoginCipher::pes2013().map_err(|e| format!("cipher: {e}"))?;
    let mut request = KvMessage::new();
    request.set_num(envelope::RQID, 1);
    request.set_text(envelope::MSG, "CMD_GET_SVRLIST");
    request.set_text(envelope::SVRTYPE, "GATE");
    let body = envelope::encode_body(&cipher, &request).ok_or("encoding the body")?;
    let wire = encode_with(framing, ENVELOPE_ID, 1, &body);

    sock.write_all(&wire).map_err(|e| format!("send: {e}"))?;

    let mut reply = vec![0u8; READ_CAP];
    match sock.read(&mut reply) {
        Ok(n) => {
            reply.truncate(n);
            Ok(reply)
        }
        // A read timeout is an answer of sorts: it connected and stayed silent.
        Err(e)
            if e.kind() == std::io::ErrorKind::WouldBlock
                || e.kind() == std::io::ErrorKind::TimedOut =>
        {
            Ok(Vec::new())
        }
        Err(e) => Err(format!("read: {e}")),
    }
}

/// One command on a connection of its own, read until the server goes quiet.
///
/// The fields are the ones a retail PES 2013 puts on its gate requests
/// (observed on the wire): `svrtype`, `lang`, `region` and `client` beside
/// `rqid` and `msg`. A reply split across chunk frames arrives in more than one
/// read, so this keeps reading until a read times out.
fn ask(
    host: &str,
    port: u16,
    command: &str,
    timeout: Duration,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("resolving: {e}"))?
        .next()
        .ok_or_else(|| "resolved to nothing".to_string())?;
    let mut sock =
        TcpStream::connect_timeout(&addr, timeout).map_err(|e| format!("connect: {e}"))?;
    sock.set_read_timeout(Some(Duration::from_secs(3))).ok();
    let cipher = LoginCipher::pes2013().map_err(|e| format!("cipher: {e}"))?;
    let mut request = KvMessage::new();
    request.set_num(envelope::RQID, 1);
    request.set_text(envelope::MSG, command);
    request.set_text(envelope::SVRTYPE, "GATE");
    request.set_text("lang", "EN");
    request.set_text("region", "REGION_ALL");
    request.set_text("client", "NETCLIENT");
    let body = envelope::encode_body(&cipher, &request).ok_or("encoding the body")?;
    let wire = encode_with(&Framing::PES2013, ENVELOPE_ID, 1, &body);
    sock.write_all(&wire).map_err(|e| format!("send: {e}"))?;
    let mut reply = Vec::new();
    let mut buf = vec![0u8; READ_CAP];
    loop {
        match sock.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => reply.extend_from_slice(&buf[..n]),
            Err(_) => break,
        }
    }
    Ok((wire, reply))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
