//! Byte-for-byte equality against a recorded session.
//!
//! `layouts.rs` pins the shape our encoder produces. This file checks that shape
//! is the right one, by rebuilding the recorded session's exact configuration and
//! asserting our bytes equal the ones it actually sent.
//!
//! The capture is a PES6 news session in `corpus/news/`, recorded against a
//! stock recorded session instance. The comparison is not circular even though the
//! host name and news text are read out of the capture itself (see
//! [`field_str`]): those fields are arbitrary operator-chosen content, not a
//! protocol fact, so what is actually under test is everything *around* them -
//! the ids, the flags, the fixed-width padding, the code duplicated per record -
//! which this project's own encoder has to reproduce given the same input.

use std::sync::OnceLock;

use pes_era_fixedbinary::ids;
use pes_proto::{Packet, Title};
use pes_runtime::{PacketBuf, TitleProfile};
use pes_service_gate::{Clock, FixedClock, NewsConfig, NewsItem, NewsProfile};

#[path = "support/mod.rs"]
mod support;

/// One captured request and the packets it produced.
type Capture = (String, Vec<(u16, Vec<u8>)>);

/// The captured responses, as `(name, [(id, body)])`, or `None` when the
/// capture is not present.
fn captured(name: &str) -> Option<Vec<(u16, Vec<u8>)>> {
    static PARSED: OnceLock<Option<Vec<Capture>>> = OnceLock::new();
    let all = PARSED.get_or_init(parse_corpus).as_ref()?;
    Some(
        all.iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("no capture named {name}"))
            .1
            .clone(),
    )
}

/// Minimal reader for the corpus shape, to avoid a JSON dependency in a crate
/// that needs none at runtime.
fn parse_corpus() -> Option<Vec<Capture>> {
    let corpus = support::capture("news/captured-fb-pes6.json")?;
    let mut out: Vec<Capture> = Vec::new();
    let mut current: Option<String> = None;
    for line in corpus.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_suffix("\": {") {
            if let Some(name) = rest.strip_prefix('"') {
                if !name.starts_with('_') {
                    out.push((name.to_string(), Vec::new()));
                    current = Some(name.to_string());
                }
            }
            continue;
        }
        if current.is_none() {
            continue;
        }
        if let Some(rest) = t.strip_prefix("\"id\": ") {
            let id: u16 = rest.trim_end_matches(',').parse().expect("id");
            out.last_mut().unwrap().1.push((id, Vec::new()));
        }
        if let Some(rest) = t.strip_prefix("\"body\": \"") {
            let hex = rest.trim_end_matches(&['"', ','][..]);
            let bytes = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).expect("hex"))
                .collect();
            out.last_mut()
                .unwrap()
                .1
                .last_mut()
                .expect("id before body")
                .1 = bytes;
        }
    }
    Some(out)
}

/// Reads a NUL-terminated (or full-width) text field out of a captured
/// record, so a deployment's own configured text - the recorded session's own
/// server name, news title, and news body, all arbitrary operator-chosen content
/// rather than a protocol fact - never has to be typed into this source.
/// This is what keeps the comparisons below byte-exact without the public
/// tree spelling out whose capture produced them.
fn field_str(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// The recorded session's configuration, built from the arbitrary text this
/// call site extracts out of the capture itself (see [`field_str`]) rather
/// than from a literal in this source.
fn profile_matching_the_reference(
    clock_at: u32,
    hostname: &str,
    news_title: &str,
    news_text: &str,
) -> NewsProfile<FixedClock> {
    let config = NewsConfig::single_host(Title::Pes6, "127.0.0.1", hostname, 20200, 20201, 20202)
        .with_news(vec![NewsItem::new(news_title, news_text)]);
    NewsProfile::new(Title::Pes6, config, FixedClock(clock_at))
}

fn ours(profile: &NewsProfile<FixedClock>, id: u16) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    assert!(profile.handle_directly(
        &Packet {
            id,
            count: 1,
            body: vec![]
        },
        &mut out
    ));
    out.iter().map(|(i, b)| (i, b.to_vec())).collect()
}

#[test]
fn the_server_list_matches_the_reference_byte_for_byte() {
    let Some(want) = captured("server_list") else {
        return;
    };
    // Record layout is id(4) code(4) name(32) ip(15) port(2) occupants(2)
    // code-again(2), 61 bytes each; the middle record is the host's own name.
    let hostname = field_str(&want[1].1[8 + 61..8 + 61 + 32]);
    let got = ours(
        &profile_matching_the_reference(0, &hostname, "x", "x"),
        ids::SERVER_LIST_GET,
    );
    assert_eq!(got, want, "server list diverged from the recorded session");
}

#[test]
fn the_web_server_list_matches_the_reference_byte_for_byte() {
    let Some(want) = captured("web_server_list") else {
        return;
    };
    let got = ours(
        &profile_matching_the_reference(0, "x", "x", "x"),
        ids::WEB_SERVER_LIST_GET,
    );
    assert_eq!(got, want);
}

#[test]
fn a_news_item_matches_the_reference_byte_for_byte() {
    // The timestamp is the one field that cannot match by construction, so the
    // clock is set to the instant the capture was taken and read back out of it.
    let Some(want) = captured("news") else { return };
    let stamp = std::str::from_utf8(&want[1].1[6..25]).expect("ascii timestamp");
    let at = unix_seconds_of(stamp);
    assert_eq!(
        FixedClock(at).timestamp(),
        stamp,
        "our formatter agrees with the recorded session's"
    );

    // Layout after the 4-byte status and 2-byte flags: a 19-byte timestamp
    // (already read above, at 6..25), then a 64-byte title, then the
    // variable-length body.
    let title = field_str(&want[1].1[25..25 + 64]);
    let text = field_str(&want[1].1[25 + 64..]);
    let got = ours(
        &profile_matching_the_reference(at, "x", &title, &text),
        ids::NEWS_GET,
    );
    assert_eq!(got, want, "news diverged from the recorded session");
}

#[test]
fn the_time_reply_shape_matches_the_reference() {
    // The value is the current time and cannot be compared, so what is checked is
    // the id and the width. A four-byte big-endian value read as anything else
    // would put the client's clock centuries out.
    let Some(want) = captured("time") else { return };
    assert_eq!(want.len(), 1);
    assert_eq!(want[0].0, 0x2007);
    assert_eq!(want[0].1.len(), 4);

    let got = ours(
        &profile_matching_the_reference(0x1234_5678, "x", "x", "x"),
        ids::TIME_GET,
    );
    assert_eq!(got[0].0, 0x2007);
    assert_eq!(got[0].1, vec![0x12, 0x34, 0x56, 0x78]);
}

#[test]
fn the_capture_is_the_pes6_ordering_not_the_pes5_one() {
    // Guards the finding this file exists because of. PES5's answer is main,
    // network menu, login with codes 2, 3, 1; PES6's is login, main, network
    // menu with codes 2, 3, 8. Reading only PES5's gives the wrong answer, and
    // only a probe caught it.
    let Some(server_list) = captured("server_list") else {
        return;
    };
    let body = &server_list[1].1;
    let codes: Vec<i32> = (0..3)
        .map(|i| i32::from_be_bytes(body[i * 61 + 4..i * 61 + 8].try_into().unwrap()))
        .collect();
    assert_eq!(codes, vec![2, 3, 8], "PES6 codes");

    let names: Vec<String> = (0..3)
        .map(|i| {
            let f = &body[i * 61 + 8..i * 61 + 40];
            String::from_utf8_lossy(f.split(|b| *b == 0).next().unwrap()).into_owned()
        })
        .collect();
    assert_eq!(names[0], "LOGIN");
    assert_eq!(names[2], "NETWORK_MENU");
}

/// Parse `YYYY-MM-DD HH:MM:SS` back to a Unix timestamp.
///
/// Only used to drive the fixed clock from the captured stamp. Inverse of
/// `pes_service_gate::clock::format_utc`, using the companion `days_from_civil`
/// algorithm.
fn unix_seconds_of(s: &str) -> u32 {
    let n = |a: usize, b: usize| s[a..b].parse::<i64>().expect("numeric field");
    let (y, m, d) = (n(0, 4), n(5, 7), n(8, 10));
    let (hh, mm, ss) = (n(11, 13), n(14, 16), n(17, 19));

    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;

    (days * 86_400 + hh * 3600 + mm * 60 + ss) as u32
}

#[test]
fn the_timestamp_helper_round_trips() {
    // This helper drives the comparison above, so it needs its own check.
    for t in [0u32, 1_632_733_000, 1_582_934_400] {
        assert_eq!(unix_seconds_of(&FixedClock(t).timestamp()), t);
    }
}
