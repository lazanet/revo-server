//! Wire layouts for the news service.
//!
//! Written against inferred layouts. `verified.rs` checks these same
//! layouts byte-for-byte against the recorded session; this file pins the
//! shape so a refactor cannot quietly change it without one.

use pes_era_fixedbinary::ids;
use pes_proto::{Framing, Packet, Title};
use pes_runtime::RequestKey;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_service_gate::config::{IP_LEN, NAME_LEN, NEWS_TIMESTAMP_LEN, NEWS_TITLE_LEN, RECORD_LEN};
use pes_service_gate::{FixedClock, NewsConfig, NewsItem, NewsProfile, ServerRole};
use pes_world::ConnId;

/// 2021-09-27 08:56:40 UTC.
const T: u32 = 1_632_733_000;

fn profile() -> NewsProfile<FixedClock> {
    let config = NewsConfig::single_host(Title::Pes6, "192.0.2.10", "PES6", 20200, 20201, 20202)
        .with_news(vec![NewsItem::new("Welcome", "Line one\r\nLine two\r\n")]);
    NewsProfile::new(Title::Pes6, config, FixedClock(T))
}

fn ask(id: u16) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    let handled = profile().handle_directly(
        &Packet {
            id,
            count: 1,
            body: vec![],
        },
        &mut out,
    );
    assert!(handled, "{id:#06x} must be answered by this service");
    out.iter().map(|(i, b)| (i, b.to_vec())).collect()
}

#[test]
fn the_server_list_is_a_begin_entry_end_run() {
    let packets = ask(ids::SERVER_LIST_GET);
    let ids: Vec<u16> = packets.iter().map(|(i, _)| *i).collect();
    assert_eq!(ids, vec![0x2002, 0x2003, 0x2004]);

    assert_eq!(
        packets[0].1,
        vec![0, 0, 0, 0],
        "begin carries a success status"
    );
    assert_eq!(
        packets[2].1,
        vec![0, 0, 0, 0],
        "end carries a success status"
    );
    assert_eq!(
        packets[1].1.len(),
        3 * RECORD_LEN,
        "three servers, fixed-size records"
    );
}

#[test]
fn a_server_record_is_sixty_one_bytes_in_the_reference_order() {
    let packets = ask(ids::SERVER_LIST_GET);
    let body = &packets[1].1;
    assert_eq!(RECORD_LEN, 61);

    // PES6 sends login first; see `verified.rs`.
    let first = &body[..RECORD_LEN];
    assert_eq!(&first[0..4], &(-1i32).to_be_bytes(), "id");
    assert_eq!(&first[4..8], &2i32.to_be_bytes(), "PES6 login code");

    let name = &first[8..8 + NAME_LEN];
    assert_eq!(&name[..5], b"LOGIN");
    assert!(
        name[5..].iter().all(|b| *b == 0),
        "name is zero-padded to 32"
    );

    let ip = &first[8 + NAME_LEN..8 + NAME_LEN + IP_LEN];
    assert_eq!(&ip[..10], b"192.0.2.10");
    assert!(
        ip[10..].iter().all(|b| *b == 0),
        "address is zero-padded to 15"
    );

    let tail = &first[8 + NAME_LEN + IP_LEN..];
    assert_eq!(
        tail,
        &[0x4e, 0xea, 0x00, 0x00, 0x00, 0x02],
        "port 20202, 0 occupants, code again"
    );
}

#[test]
fn the_generations_disagree_on_both_codes_and_order() {
    // The client keys its internal service table on the code, so serving a PES5
    // client the PES6 codes would point it at the wrong services. Caught by
    // probing a recorded session; reading `pes5.py` alone gives the PES5 answer for
    // both, because `pes6.py` overrides the handler.
    let codes = |v: Title| -> Vec<i32> {
        let config = NewsConfig::single_host(v, "192.0.2.10", "S", 20200, 20201, 20202);
        let p = NewsProfile::new(v, config, FixedClock(T));
        let mut out = PacketBuf::new();
        p.handle_directly(
            &Packet {
                id: ids::SERVER_LIST_GET,
                count: 1,
                body: vec![],
            },
            &mut out,
        );
        let (_, body) = out.get(1).unwrap();
        (0..3)
            .map(|i| {
                i32::from_be_bytes(
                    body[i * RECORD_LEN + 4..i * RECORD_LEN + 8]
                        .try_into()
                        .unwrap(),
                )
            })
            .collect()
    };
    assert_eq!(
        codes(Title::Pes6),
        vec![2, 3, 8],
        "PES6: login, main, network menu"
    );
    assert_eq!(
        codes(Title::Pes5),
        vec![2, 3, 1],
        "PES5: main, network menu, login"
    );
}

#[test]
fn roles_map_to_the_right_code_per_generation() {
    assert_eq!(ServerRole::Login.code(Title::Pes6), 2);
    assert_eq!(ServerRole::Login.code(Title::Pes5), 1);
    assert_eq!(ServerRole::NetworkMenu.code(Title::Pes6), 8);
    assert_eq!(ServerRole::NetworkMenu.code(Title::Pes5), 3);
    // WE2007 shares PES6's layouts, so it shares its codes.
    assert_eq!(ServerRole::Login.code(Title::We2007), 2);
}

#[test]
fn an_address_that_does_not_fit_is_truncated_rather_than_shifting_the_record() {
    // Fifteen bytes is exactly 255.255.255.255. A longer value has to be cut,
    // because letting it run would move every field after it and the client
    // would read garbage rather than fail.
    let config = NewsConfig::single_host(Title::Pes6, "this.is.far.too.long.to.fit", "X", 1, 2, 3);
    let p = NewsProfile::new(Title::Pes6, config, FixedClock(T));
    let mut out = PacketBuf::new();
    p.handle_directly(
        &Packet {
            id: ids::SERVER_LIST_GET,
            count: 1,
            body: vec![],
        },
        &mut out,
    );
    let (_, body) = out.get(1).unwrap();
    assert_eq!(body.len(), 3 * RECORD_LEN, "records stay fixed width");
}

#[test]
fn the_time_reply_is_four_big_endian_bytes() {
    let packets = ask(ids::TIME_GET);
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].0, 0x2007);
    assert_eq!(packets[0].1, T.to_be_bytes().to_vec());
}

#[test]
fn news_is_a_run_whose_end_marker_is_empty() {
    let packets = ask(ids::NEWS_GET);
    let ids: Vec<u16> = packets.iter().map(|(i, _)| *i).collect();
    assert_eq!(ids, vec![0x2009, 0x200a, 0x200b]);

    assert_eq!(packets[0].1, vec![0, 0, 0, 0], "begin carries a status");
    assert!(
        packets[2].1.is_empty(),
        "the news end marker is zero-length, unlike every other list end in this service",
    );
}

#[test]
fn a_news_item_carries_a_fixed_header_and_variable_text() {
    let packets = ask(ids::NEWS_GET);
    let body = &packets[1].1;

    assert_eq!(&body[0..4], &[0, 0, 0, 0]);
    assert_eq!(&body[4..6], &[0x01, 0x01]);
    assert_eq!(&body[6..6 + NEWS_TIMESTAMP_LEN], b"2021-09-27 08:56:40");

    let title = &body[25..25 + NEWS_TITLE_LEN];
    assert_eq!(&title[..7], b"Welcome");
    assert!(title[7..].iter().all(|b| *b == 0));

    let text = &body[25 + NEWS_TITLE_LEN..];
    assert_eq!(text, b"Line one\r\nLine two\r\n", "text is not padded");
}

#[test]
fn several_news_items_each_get_their_own_packet() {
    let config =
        NewsConfig::single_host(Title::Pes6, "192.0.2.10", "PES6", 1, 2, 3).with_news(vec![
            NewsItem::new("One", "first"),
            NewsItem::new("Two", "second"),
        ]);
    let p = NewsProfile::new(Title::Pes6, config, FixedClock(T));
    let mut out = PacketBuf::new();
    p.handle_directly(
        &Packet {
            id: ids::NEWS_GET,
            count: 1,
            body: vec![],
        },
        &mut out,
    );

    let ids: Vec<u16> = (0..out.len()).map(|i| out.get(i).unwrap().0).collect();
    assert_eq!(ids, vec![0x2009, 0x200a, 0x200a, 0x200b]);
}

#[test]
fn no_news_still_produces_a_well_formed_empty_run() {
    // A deployment with nothing to say must not leave the client waiting.
    let config = NewsConfig::single_host(Title::Pes6, "192.0.2.10", "PES6", 1, 2, 3);
    let p = NewsProfile::new(Title::Pes6, config, FixedClock(T));
    let mut out = PacketBuf::new();
    p.handle_directly(
        &Packet {
            id: ids::NEWS_GET,
            count: 1,
            body: vec![],
        },
        &mut out,
    );

    let ids: Vec<u16> = (0..out.len()).map(|i| out.get(i).unwrap().0).collect();
    assert_eq!(ids, vec![0x2009, 0x200b]);
}

#[test]
fn a_nul_in_configured_text_truncates_rather_than_overruns() {
    // The recorded session pads to 512 then cuts at the first NUL. Configured
    // text containing one would otherwise produce a body the client reads past.
    let config = NewsConfig::single_host(Title::Pes6, "192.0.2.10", "PES6", 1, 2, 3)
        .with_news(vec![NewsItem::new("T", "before\0after")]);
    let p = NewsProfile::new(Title::Pes6, config, FixedClock(T));
    let mut out = PacketBuf::new();
    p.handle_directly(
        &Packet {
            id: ids::NEWS_GET,
            count: 1,
            body: vec![],
        },
        &mut out,
    );

    let (_, body) = out.get(1).unwrap();
    assert_eq!(&body[25 + NEWS_TITLE_LEN..], b"before");
}

#[test]
fn the_web_server_list_is_an_empty_run() {
    // The recorded session has its data packet commented out and real clients
    // work against it, so empty is a complete answer rather than a stub.
    let packets = ask(ids::WEB_SERVER_LIST_GET);
    let ids: Vec<u16> = packets.iter().map(|(i, _)| *i).collect();
    assert_eq!(ids, vec![0x2201, 0x2203]);
    assert!(packets.iter().all(|(_, b)| b == &[0, 0, 0, 0]));
}

#[test]
fn heartbeats_are_echoed() {
    let mut out = PacketBuf::new();
    let handled = profile().handle_directly(
        &Packet {
            id: ids::HEARTBEAT,
            count: 7,
            body: vec![1, 2, 3],
        },
        &mut out,
    );
    assert!(handled);
    assert_eq!(out.get(0).unwrap(), (ids::HEARTBEAT, &[1u8, 2, 3][..]));
}

#[test]
fn a_lobby_packet_on_this_port_is_recorded_not_answered() {
    // A client pointed at the wrong port is a real misconfiguration. It should
    // show up in the coverage report rather than being silently dropped, and it
    // should not be answered, because this service has no idea what a room list
    // reply looks like.
    let p = profile();
    let mut out = PacketBuf::new();
    assert!(!p.handle_directly(
        &Packet {
            id: ids::ROOM_LIST_GET,
            count: 1,
            body: vec![]
        },
        &mut out
    ));
    assert!(matches!(
        p.parse(
            ConnId(1),
            &Packet {
                id: ids::ROOM_LIST_GET,
                count: 1,
                body: vec![]
            }
        ),
        Parsed::Unhandled(pes_runtime::RequestKey::Id(ids::ROOM_LIST_GET))
    ));
    assert!(p
        .unhandled_reply(&RequestKey::Id(ids::ROOM_LIST_GET))
        .is_none());
}

#[test]
fn the_framing_is_the_shared_one() {
    assert_eq!(*profile().framing(), Framing::PES6);
}

#[test]
fn reported_occupancy_lands_on_the_main_entry_and_excludes_the_asker() {
    // Looked up by role rather than by position, because the position differs by
    // generation: PES6 sends login first, PES5 sends main first.
    let mut config = NewsConfig::single_host(Title::Pes6, "192.0.2.10", "PES6", 1, 2, 3);
    let main = |c: &NewsConfig| {
        c.servers
            .iter()
            .find(|s| s.role == ServerRole::Main)
            .unwrap()
            .occupants
    };

    config.report_online(5);
    assert_eq!(main(&config), 4, "the asking client is not counted");
    assert!(
        config
            .servers
            .iter()
            .filter(|s| s.role != ServerRole::Main)
            .all(|s| s.occupants == 0),
        "only the main entry carries a count",
    );

    // And does not underflow when the asker is the only one connected.
    config.report_online(0);
    assert_eq!(main(&config), 0);
}

// --- PES 2009 -----------------------------------------------------------------

fn pes2009_ask(id: u16) -> Vec<(u16, Vec<u8>)> {
    let config = NewsConfig::pes2009("192.0.2.10", 20010, 20020, 20030, 20085);
    let profile = NewsProfile::new(Title::Pes2009, config, FixedClock(T));
    let mut out = PacketBuf::new();
    assert!(
        profile.handle_directly(
            &Packet {
                id,
                count: 1,
                body: vec![]
            },
            &mut out
        ),
        "{id:#06x}"
    );
    out.iter().map(|(i, b)| (i, b.to_vec())).collect()
}

#[test]
fn pes2009s_server_list_is_six_records_with_their_own_last_field() {
    let packets = pes2009_ask(ids::SERVER_LIST_GET);
    let shape: Vec<(u16, usize)> = packets.iter().map(|(i, b)| (*i, b.len())).collect();
    // The markers are empty in the replay, where PES6's carry a status.
    assert_eq!(shape, vec![(0x2002, 0), (0x2003, 366), (0x2004, 0)]);
    let body = &packets[1].1;
    let be16 = |at: usize| u16::from_be_bytes([body[at], body[at + 1]]);
    let be32 = |at: usize| i32::from_be_bytes(body[at..at + 4].try_into().unwrap());
    let records: Vec<(i32, i32, u16, u16)> = (0..6)
        .map(|i| {
            let r = i * RECORD_LEN;
            (
                be32(r),
                be32(r + 4),
                be16(r + 4 + 4 + NAME_LEN + IP_LEN),
                be16(r + RECORD_LEN - 2),
            )
        })
        .collect();
    assert_eq!(
        records,
        vec![
            (0, 1, 20010, 1),
            (0, 2, 20020, 200),
            (0, 3, 20030, 300),
            (0, 8, 20010, 803),
            (0, 8, 20010, 804),
            (0, 8, 20085, 805),
        ],
    );
    assert_eq!(
        &body[40..50],
        b"192.0.2.10",
        "the advertised address in every record"
    );
}

#[test]
fn pes2009s_other_gate_replies_follow_the_replay() {
    let shape = |id: u16| -> Vec<(u16, usize)> {
        pes2009_ask(id).iter().map(|(i, b)| (*i, b.len())).collect()
    };
    assert_eq!(shape(ids::NEWS_GET), vec![(0x2009, 0), (0x200b, 4)]);
    assert_eq!(
        shape(ids::WEB_SERVER_LIST_GET),
        vec![(0x2201, 8), (0x2202, 1002), (0x2202, 835), (0x2203, 4)]
    );
    assert_eq!(shape(0x2300), vec![(0x2301, 6)]);
    assert_eq!(
        pes2009_ask(ids::TIME_GET),
        vec![(0x2007, T.to_be_bytes().to_vec())]
    );
}

/// The main service entry reports the players online, less the one asking
/// (inferred).
#[test]
fn the_server_list_reports_the_live_player_count() {
    let online = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(5));
    let config = pes_service_gate::NewsConfig::single_host(
        pes_proto::Title::Pes6,
        "127.0.0.1",
        "Mine",
        20200,
        20201,
        20202,
    );
    let profile = pes_service_gate::NewsProfile::new(
        pes_proto::Title::Pes6,
        config,
        pes_service_gate::SystemClock,
    )
    .with_online(online.clone());
    let list = |p: &pes_service_gate::NewsProfile<pes_service_gate::SystemClock>| {
        let mut out = PacketBuf::new();
        assert!(p.handle_directly(
            &Packet {
                id: 0x2005,
                count: 1,
                body: vec![]
            },
            &mut out
        ));
        let found = out
            .iter()
            .find(|(id, _)| *id == 0x2003)
            .map(|(_, b)| b.to_vec());
        found.expect("a server list")
    };
    let first = list(&profile);
    online.store(9, std::sync::atomic::Ordering::Relaxed);
    let second = list(&profile);
    assert_ne!(first, second, "the count is read live");
    let n = |body: &[u8], v: u16| body.windows(2).any(|w| w == v.to_be_bytes());
    assert!(n(&first, 4) && n(&second, 8));
    assert!(first.windows(4).any(|w| w == b"Mine"));
}

/// The inferred `0x2200` answer, when a ranking base is configured.
#[test]
fn the_ranking_url_list_is_seven_typed_urls() {
    let config = pes_service_gate::NewsConfig::single_host(
        Title::Pes6,
        "127.0.0.1",
        "x",
        20200,
        20201,
        20202,
    )
    .with_ranking_base("http://192.0.2.1:8080");
    let profile = NewsProfile::new(Title::Pes6, config, FixedClock(0));
    let mut out = PacketBuf::new();
    assert!(profile.handle_directly(
        &Packet {
            id: 0x2200,
            count: 1,
            body: vec![]
        },
        &mut out
    ));
    let sent: Vec<(u16, Vec<u8>)> = out.iter().map(|(i, b)| (i, b.to_vec())).collect();
    assert_eq!(sent[0], (0x2201, vec![0, 0, 0, 0, 0, 0, 0, 0x55]));
    assert_eq!(sent[1].0, 0x2202);
    assert_eq!(sent[1].1.len(), 7 * 130);
    assert_eq!(&sent[1].1[130..132], &[1, 0], "the second entry's type");
    let url = &sent[1].1[2..130];
    assert!(url.starts_with(b"http://192.0.2.1:8080/ranking/we10getrank.html\0"));
    assert_eq!(sent[2], (0x2203, vec![0; 4]));
}

#[test]
fn a_banned_address_is_shown_a_notice_in_place_of_the_news() {
    let policy = std::sync::Arc::new(pes_era_fixedbinary::access::AccessPolicy::new(
        vec!["192.0.2.7".parse().unwrap()],
        0,
        false,
        false,
    ));
    let config = NewsConfig::single_host(Title::Pes6, "127.0.0.1", "x", 20200, 20201, 20202)
        .with_news(vec![NewsItem::new("Hello", "Welcome")]);
    let news = |ip: &str| {
        let p = NewsProfile::new(Title::Pes6, config.clone(), FixedClock(0))
            .with_access(policy.clone(), ip.parse().unwrap());
        let mut out = PacketBuf::new();
        assert!(p.handle_directly(
            &Packet {
                id: 0x2008,
                count: 1,
                body: vec![]
            },
            &mut out
        ));
        let items: Vec<Vec<u8>> = out
            .iter()
            .filter(|(id, _)| *id == 0x200a)
            .map(|(_, b)| b.to_vec())
            .collect();
        items
    };
    let banned = news("192.0.2.7");
    assert_eq!(banned.len(), 1);
    assert!(banned[0].windows(6).any(|w| w == b"Banned"));
    let welcome = news("192.0.2.8");
    assert!(welcome[0].windows(5).any(|w| w == b"Hello"));
}

#[test]
fn maintenance_mode_shows_one_notice_naming_the_server() {
    let policy = std::sync::Arc::new(
        pes_era_fixedbinary::access::AccessPolicy::new(Vec::new(), 0, false, false)
            .with_server_name("Sixty"),
    );
    let config = NewsConfig::single_host(Title::Pes6, "127.0.0.1", "x", 20200, 20201, 20202)
        .with_news(vec![NewsItem::new("Hello", "Welcome")]);
    let news = || {
        let p = NewsProfile::new(Title::Pes6, config.clone(), FixedClock(0))
            .with_access(policy.clone(), "192.0.2.8".parse().unwrap());
        let mut out = PacketBuf::new();
        assert!(p.handle_directly(
            &Packet {
                id: 0x2008,
                count: 1,
                body: vec![]
            },
            &mut out
        ));
        out.iter()
            .filter(|(id, _)| *id == 0x200a)
            .map(|(_, b)| b.to_vec())
            .collect::<Vec<_>>()
    };
    policy.set_maintenance(true);
    let items = news();
    assert_eq!(items.len(), 1);
    let text = String::from_utf8_lossy(&items[0]).into_owned();
    assert!(text.contains("Sixty v"), "{text}");
    assert!(text.contains(
        "Sixty is in maintenance mode. You can try to log in later when maintenance mode is over."
    ));
    policy.set_maintenance(false);
    assert!(news()[0].windows(5).any(|w| w == b"Hello"));
}

#[test]
fn the_server_list_carries_the_name_the_panel_set() {
    let policy = std::sync::Arc::new(pes_era_fixedbinary::access::AccessPolicy::new(
        Vec::new(),
        0,
        false,
        false,
    ));
    let config = NewsConfig::single_host(Title::Pes6, "127.0.0.1", "Old", 20200, 20201, 20202);
    let list = || {
        let p = NewsProfile::new(Title::Pes6, config.clone(), FixedClock(0))
            .with_access(policy.clone(), "192.0.2.8".parse().unwrap());
        let mut out = PacketBuf::new();
        assert!(p.handle_directly(
            &Packet {
                id: 0x2005,
                count: 1,
                body: vec![]
            },
            &mut out
        ));
        out.iter()
            .map(|(_, b)| b.to_vec())
            .collect::<Vec<_>>()
            .concat()
    };
    assert!(list().windows(3).any(|w| w == b"Old"));
    policy.set_server_name("Sixty");
    let bytes = list();
    assert!(bytes.windows(5).any(|w| w == b"Sixty") && !bytes.windows(3).any(|w| w == b"Old"));
}

#[test]
fn the_server_list_hands_out_an_address_detected_since_start() {
    let policy = std::sync::Arc::new(pes_era_fixedbinary::access::AccessPolicy::new(
        Vec::new(),
        0,
        false,
        false,
    ));
    let config = NewsConfig::single_host(Title::Pes6, "127.0.0.1", "x", 20200, 20201, 20202);
    let p = NewsProfile::new(Title::Pes6, config, FixedClock(0))
        .with_access(policy.clone(), "192.0.2.8".parse().unwrap());
    policy.set_advertised("203.0.113.9");
    let mut out = PacketBuf::new();
    assert!(p.handle_directly(
        &Packet {
            id: 0x2005,
            count: 1,
            body: vec![]
        },
        &mut out
    ));
    let bytes: Vec<u8> = out
        .iter()
        .map(|(_, b)| b.to_vec())
        .collect::<Vec<_>>()
        .concat();
    assert!(bytes.windows(11).any(|w| w == b"203.0.113.9"));
    assert!(!bytes.windows(9).any(|w| w == b"127.0.0.1"));
}
