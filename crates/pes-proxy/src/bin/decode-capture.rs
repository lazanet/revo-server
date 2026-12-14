//! Decode a raw capture recorded by `revoserver-proxy --raw`.
//!
//! Raw mode records bytes and decides nothing, which is what makes it safe to
//! point at a title whose framing is unknown. This is the other half: run the
//! project's own codec over such a capture and print what it makes of it.
//!
//! `HEX=1` also dumps the decrypted payload, which is how the inner header and
//! the MessagePack framing inside it were read in the first place.

use std::io::BufRead;

use pes_proto::crypt::{BlowfishOrder, LoginCipher, BLOWFISH_PES2013};
use pes_proto::{kv2021, Framing};

const HEADER: usize = 8;
const DIGEST: usize = 16;

fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .expect("usage: decode-capture <file.jsonl>");
    let file = std::io::BufReader::new(std::fs::File::open(&path)?);
    let cipher = LoginCipher::with_order(&BLOWFISH_PES2013, BlowfishOrder::Standard)
        .expect("the shipped key is a valid blowfish key");
    let hex_dump = std::env::var("HEX").is_ok();
    // How much of each payload to dump. The default shows the inner header and
    // the start of the MessagePack, which is what reading the framing needed.
    // Comparing one reply against a recorded one byte for byte needs the
    // whole thing, and truncating it silently is how a difference past byte 96
    // would be missed.
    let hex_limit: usize = std::env::var("HEX")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or(96);

    for line in file.lines() {
        let line = line?;
        let v: serde_json::Value = serde_json::from_str(&line)?;
        if v["kind"] != "raw" {
            continue;
        }
        let dir = v["dir"].as_str().unwrap_or("?");
        let hex = v["bytes"].as_str().unwrap_or("");
        let chunk: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0))
            .collect();

        // A recorded chunk is a read boundary, not a frame boundary, so walk it
        // by the length each header declares.
        let mut off = 0usize;
        while off + HEADER + DIGEST <= chunk.len() {
            let mut frame = chunk[off..].to_vec();
            pes_proto::xor::xor_in_place_with(&mut frame, Framing::PES2021.key);
            let id = u16::from_be_bytes([frame[0], frame[1]]);
            let len = u16::from_be_bytes([frame[2], frame[3]]) as usize;
            let count = u32::from_be_bytes([frame[4], frame[5], frame[6], frame[7]]);
            if HEADER + DIGEST + len > frame.len() {
                println!("[{dir}] id=0x{id:04x} len={len} truncated");
                break;
            }

            let mut body = frame[HEADER + DIGEST..HEADER + DIGEST + len].to_vec();
            println!("[{dir}] id=0x{id:04x} len={len} count={count}");
            match cipher.decrypt(&mut body) {
                Ok(()) => match kv2021::decode(&body) {
                    Ok(message) => println!("      {}", message.to_payload()),
                    Err(e) => println!("      undecoded: {e}"),
                },
                Err(e) => println!("      blowfish: {e}"),
            }
            if hex_dump {
                for row in body[..body.len().min(hex_limit)].chunks(16) {
                    let hex: Vec<String> = row.iter().map(|b| format!("{b:02x}")).collect();
                    let asc: String = row
                        .iter()
                        .map(|&b| {
                            if (0x20..0x7f).contains(&b) {
                                b as char
                            } else {
                                '.'
                            }
                        })
                        .collect();
                    println!("      {:<48} {asc}", hex.join(" "));
                }
            }
            off += HEADER + DIGEST + len;
        }
    }
    Ok(())
}
