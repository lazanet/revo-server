//! Ask a PES 2021 gate the boot questions a client asks, and print the
//! answers decoded through this project's own codec.
//!
//! The point is the url list: a server's reply names the HTTP endpoints its
//! client will use, including the Steam authentication one, which is the only
//! way to learn that exchange's shape without owning the server. Probing a
//! running server is this project's preferred kind of evidence (see
//! CONTRIBUTING.md), because bytes on the wire are facts.
//!
//! Usage:
//!   probe-pes2021 <host> [port]                     the boot sequence
//!   probe-pes2021 <host> <port> <MSGID> [k=v ...]    one command, verbatim

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use pes_proto::codec;
use pes_proto::crypt::{BlowfishOrder, LoginCipher, BLOWFISH_PES2013};
use pes_proto::kv::KvMessage;
use pes_proto::{kv2021, Framing};

/// The one envelope id the 2021 era uses; the command lives in the body.
const ENVELOPE_ID: u16 = 0x0060;

fn send(
    cipher: &LoginCipher,
    stream: &mut TcpStream,
    message: &KvMessage,
    count: u32,
) -> anyhow::Result<()> {
    let mut body = kv2021::encode_body(message);
    cipher.encrypt(&mut body)?;
    stream.write_all(&codec::encode_with(
        &Framing::PES2021,
        ENVELOPE_ID,
        count,
        &body,
    ))?;
    Ok(())
}

/// Read whatever arrives until the server goes quiet, decoding each frame.
fn drain(cipher: &LoginCipher, stream: &mut TcpStream) {
    let mut pending = Vec::new();
    let mut buf = [0u8; 16384];
    while let Ok(n) = stream.read(&mut buf) {
        if n == 0 {
            break;
        }
        pending.extend_from_slice(&buf[..n]);
        while let Ok(Some((packet, used))) = codec::decode_with(&pending, &Framing::PES2021, 65535)
        {
            let mut body = packet.body.clone();
            match cipher.decrypt(&mut body) {
                Ok(()) => match kv2021::decode(&body) {
                    Ok(m) => println!("  <- {}", m.to_payload()),
                    Err(e) => println!("  <- undecoded ({e}): {}", hex(&body)),
                },
                Err(e) => println!("  <- blowfish: {e}"),
            }
            pending.drain(..used);
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().take(64).map(|b| format!("{b:02x}")).collect()
}

fn ask(name: &str, fields: &[(&str, &str)], rqid: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("msgid", name).set_num("rqid", rqid);
    for (k, v) in fields {
        m.set_text(k, v);
    }
    m
}

fn main() -> anyhow::Result<()> {
    let host = std::env::args()
        .nth(1)
        .expect("usage: probe-pes2021 <host> [port]");
    let port: u16 = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "10000".into())
        .parse()?;
    let cipher = LoginCipher::with_order(&BLOWFISH_PES2013, BlowfishOrder::Standard)
        .expect("the shipped key is a valid blowfish key");

    let mut stream = TcpStream::connect((host.as_str(), port))?;
    stream.set_read_timeout(Some(Duration::from_secs(6)))?;

    let common = [
        ("client", "NETCLIENT"),
        ("dlc_version", "7.00"),
        ("patch_version", "1.07.02"),
        ("svrtype", "GATE"),
    ];

    // Some replies only exist inside a session, so this runs the account
    // handshake first and then asks. The commands and their order are what a
    // real client sends (observed).
    if std::env::args().nth(3).as_deref() == Some("LOGINSEQ") {
        let mut count = 1;
        let mut step = |m: &KvMessage, stream: &mut TcpStream| -> anyhow::Result<()> {
            send(&cipher, stream, m, count)?;
            count += 1;
            drain(&cipher, stream);
            Ok(())
        };
        for name in ["CMD_GET_CHALLENGECODE", "CMD_LOGIN", "CMD_SEND_PSID"] {
            let mut m = KvMessage::new();
            m.set_text("client", "NETCLIENT")
                .set_text("msgid", name)
                .set_num("rqid", 1)
                .set_text("svrtype", "ACCOUNT");
            step(&m, &mut stream)?;
        }
        for arg in std::env::args().skip(4) {
            let mut m = KvMessage::new();
            m.set_text("client", "NETCLIENT")
                .set_num("rqid", 1)
                .set_text("svrtype", "ACCOUNT");
            let mut parts = arg.split(',');
            m.set_text("msgid", parts.next().unwrap_or(""));
            for kv in parts {
                if let Some((k, v)) = kv.split_once('=') {
                    match v.parse::<i64>() {
                        Ok(n) => m.set_num(k, n),
                        Err(_) => m.set_text(k, v),
                    };
                }
            }
            println!("-> {arg}");
            step(&m, &mut stream)?;
        }
        return Ok(());
    }

    // A named command asks exactly that and nothing else, so a reply can be
    // attributed to it rather than to whatever state a boot sequence left.
    if let Some(msgid) = std::env::args().nth(3) {
        let mut m = KvMessage::new();
        m.set_text("client", "NETCLIENT")
            .set_text("msgid", &msgid)
            .set_num("rqid", 1);
        for arg in std::env::args().skip(4) {
            if let Some((k, v)) = arg.split_once('=') {
                match v.parse::<i64>() {
                    Ok(n) => m.set_num(k, n),
                    Err(_) => m.set_text(k, v),
                };
            }
        }
        println!("-> {msgid}");
        send(&cipher, &mut stream, &m, 1)?;
        drain(&cipher, &mut stream);
        return Ok(());
    }

    let mut svrlist = ask("CMD_GET_SVRLIST", &common, 1);
    svrlist.set_text("lang", "ANY").set_num("timeout", 0);
    println!("-> CMD_GET_SVRLIST");
    send(&cipher, &mut stream, &svrlist, 1)?;
    drain(&cipher, &mut stream);

    let mut urllist = ask("CMD_GET_URLLIST", &common, 2);
    urllist
        .set_text("lang", "US")
        .set_text("region", "REGION_US");
    println!("-> CMD_GET_URLLIST");
    send(&cipher, &mut stream, &urllist, 2)?;
    drain(&cipher, &mut stream);

    Ok(())
}
