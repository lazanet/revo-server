//! Quick match and player search on the wire.
//!
//! Every constant here is sourced in a comment, because this is the part of
//! the protocol with the least evidence behind it. The criteria and the flow
//! are inferred. Where two inferred answers disagree the choice is recorded
//! rather than smoothed over.

use pes_era_fixedbinary::ids;
use pes_era_fixedbinary::*;
use pes_proto::Packet;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Command, Message, Operation, QuickMatchReport, Reject};
use pes_world::ids::{ConnId, ProfileId, RoomId, UserId};
use pes_world::model::{Name, Profile, QuickMatchCriteria};

#[path = "support/mod.rs"]
mod support;

const CONN: ConnId = ConnId(1);

fn parse(id: u16, body: &[u8]) -> Parsed {
    Pes6Profile::new().parse(CONN, &Packet::new(id, 1, body.to_vec()))
}

fn command(id: u16, body: &[u8]) -> Command {
    match parse(id, body) {
        Parsed::Command(c) => c,
        other => panic!("{id:#06x} did not parse: {other:?}"),
    }
}

fn render_with(profile: &Pes6Profile, message: &Message) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    profile.render(message, &mut out);
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

fn render(message: &Message) -> Vec<(u16, Vec<u8>)> {
    render_with(&Pes6Profile::new(), message)
}

// --- Requests --------------------------------------------------------------

#[test]
fn the_three_criteria_bytes_are_read_as_inferred() {
    // Inferred: byte 0 is the match length in minutes, byte 1 selects a
    // similar opponent when non-zero, byte 2 allows chat when non-zero.
    let Command::QuickMatch { criteria, .. } = command(ids::QUICK_GAME_SEARCH, &[0x0a, 0x01, 0x00])
    else {
        panic!("wrong command");
    };
    assert_eq!(criteria.minutes, 10);
    assert!(criteria.similar_rating);
    assert!(!criteria.chat);
}

#[test]
fn a_non_boolean_flag_byte_still_reads_as_set() {
    // Any value other than zero sets a flag (inferred); `1e 73 61`, none of
    // which is 0 or 1, is a known example payload.
    let Command::QuickMatch { criteria, .. } = command(ids::QUICK_GAME_SEARCH, &[0x1e, 0x73, 0x61])
    else {
        panic!("wrong command");
    };
    assert_eq!(criteria.minutes, 0x1e);
    assert!(criteria.similar_rating);
    assert!(criteria.chat);
}

#[test]
fn criteria_round_trip_through_their_bytes() {
    for bytes in [[0, 0, 0], [10, 1, 1], [5, 0, 1]] {
        let c = QuickMatchCriteria::from_bytes(bytes);
        assert_eq!(c.to_bytes(), bytes);
    }
}

#[test]
fn a_short_criteria_body_is_malformed_rather_than_defaulted() {
    // The three fields are independent, so a missing one is not a default: it is
    // a request whose meaning is unknown. Reporting it as malformed puts it in
    // the coverage report as a layout that is wrong, rather than as an id nobody
    // has implemented.
    assert!(matches!(
        parse(ids::QUICK_GAME_SEARCH, &[0x0a, 0x01]),
        Parsed::Malformed
    ));
}

#[test]
fn the_cancel_and_result_requests_carry_no_body() {
    assert!(matches!(
        command(ids::QUICK_GAME_CANCEL, &[]),
        Command::CancelQuickMatch { .. }
    ));
    assert!(matches!(
        command(ids::QUICK_GAME_RESULT_GET, &[]),
        Command::GetQuickMatch { .. }
    ));
    match command(ids::QUICK_MATCH_LEGACY, &[]) {
        Command::LegacyQuickMatch { criteria, .. } => {
            assert_eq!(criteria.mode, pes_world::competition::QUALIFYING_SEARCH)
        }
        other => panic!("expected a legacy search, got {other:?}"),
    }
    assert!(matches!(
        command(ids::QUICK_MATCH_LEGACY_CANCEL, &[]),
        Command::CancelQuickMatch { .. }
    ));
    assert!(matches!(
        command(ids::QUICK_MATCH_LEGACY_OPPONENT_GET, &[]),
        Command::GetQuickMatch { .. }
    ));
}

fn legacy(message: Message) -> Message {
    Message::LegacyQuickMatch(Box::new(message))
}

#[test]
fn a_legacy_search_is_acknowledged_found_and_ended_with_one_status_word() {
    assert_eq!(
        render(&legacy(Message::QuickMatchSearching)),
        vec![(0x4a01, vec![0, 0, 0, 0])]
    );
    assert_eq!(
        render(&legacy(Message::QuickMatchPaired {
            room: RoomId(1),
            members: vec![],
        })),
        vec![(0x4a04, vec![0, 0, 0, 0])]
    );
    assert_eq!(
        render(&legacy(Message::QuickMatchCancelled)),
        vec![(0x4a03, vec![0, 0, 0, 0])]
    );
    assert!(render(&legacy(Message::QuickMatchFound { room: RoomId(1) })).is_empty());
    assert_eq!(
        render(&legacy(Message::QuickMatchRoom {
            room: None,
            opponent: None,
        })),
        vec![(0x4a03, vec![0, 0, 0, 1])]
    );
}

#[test]
fn a_refused_legacy_search_gets_the_ids_status_that_ends_the_search() {
    let reject = |operation| {
        legacy(Message::Rejected {
            operation,
            reason: Reject::NotInLobby,
        })
    };
    assert_eq!(
        render(&reject(Operation::QuickMatch)),
        vec![(0x4a01, vec![0, 0, 0, 1])]
    );
    assert_eq!(
        render(&reject(Operation::CancelQuickMatch)),
        vec![(0x4a03, vec![0, 0, 0, 1])]
    );
}

#[test]
fn the_legacy_opponent_record_is_the_0x4a11_layout_the_client_reads() {
    // Field order and widths are from the parser at 0xb6e410.
    let packets = render(&legacy(Message::QuickMatchRoom {
        room: Some(RoomId(1)),
        opponent: Some(opponent(true)),
    }));
    assert_eq!(packets.len(), 1);
    let (id, body) = &packets[0];
    assert_eq!(*id, 0x4a11);
    let mut r = Reader(body, 0);
    assert_eq!(r.u8(), 1, "the first-seat flag");
    assert_eq!(r.u32(), 77, "the opponent's id");
    assert_eq!(r.text(48), "Rival");
    r.u32();
    r.text(48);
    r.u8();
    r.u8();
    r.u32();
    r.u16();
    for _ in 0..7 {
        r.u16();
    }
    r.u32();
    r.u32();
    r.text(256);
    r.u32();
    for _ in 0..15 {
        r.u16();
    }
    assert_eq!(r.text(16), "203.0.113.9");
    assert_eq!(r.text(32), "Rival");
    r.u8();
    r.u8();
    assert_eq!(r.u16(), 7777);
    assert_eq!(r.text(16), "192.168.1.20");
    assert_eq!(r.u16(), 7778);
    assert_eq!(r.u16(), 7000, "the asker's own port");
    r.u8();
    assert_eq!(r.1, body.len(), "the parser consumes the whole body");
}

#[test]
fn a_player_search_reads_a_type_byte_then_a_name() {
    // Byte 0 is a match type and the name starts at offset 1 (inferred).
    let mut body = vec![0x01];
    body.extend_from_slice(b"abcd\0\0\0\0\0\0\0\0\0\0\0\0");
    let Command::SearchPlayers { query, .. } = command(ids::PLAYER_SEARCH, &body) else {
        panic!("wrong command");
    };
    assert_eq!(query.name, "abcd");
    assert!(!query.exact, "0x01 is a partial match");
}

#[test]
fn search_type_two_is_an_exact_match() {
    let mut body = vec![SEARCH_EXACT];
    body.extend_from_slice(b"abcd\0\0\0\0\0\0\0\0\0\0\0\0");
    let Command::SearchPlayers { query, .. } = command(ids::PLAYER_SEARCH, &body) else {
        panic!("wrong command");
    };
    assert!(query.exact);
}

#[test]
fn a_search_name_is_bounded_at_the_field_width() {
    // Sixteen bytes and no more (inferred). A longer body must
    // not extend the name, or a client sending trailing fields would search
    // for them.
    let mut body = vec![0x01];
    body.extend_from_slice(&[b'a'; 40]);
    let Command::SearchPlayers { query, .. } = command(ids::PLAYER_SEARCH, &body) else {
        panic!("wrong command");
    };
    assert_eq!(query.name.len(), SEARCH_NAME_LEN);
}

#[test]
fn an_empty_search_body_is_malformed() {
    assert!(matches!(parse(ids::PLAYER_SEARCH, &[]), Parsed::Malformed));
}

// --- Replies ---------------------------------------------------------------

#[test]
fn the_search_acknowledgement_has_an_empty_body() {
    // Probed against the recorded session, which is what settled it: the two
    // implementations disagree, an earlier version of this file picked the
    // wrong one on reasoning, and 0x6021 really does come back empty. See
    // `QUICK_MATCH_SEARCH_REPLY_BODY`.
    let packets = render(&Message::QuickMatchSearching);
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].0, ids::QUICK_GAME_SEARCH_REPLY);
    assert!(packets[0].1.is_empty());
}

#[test]
fn the_inferred_quick_match_packets_carry_four_bytes() {
    // Not an inconsistency with the empty acknowledgement above. The same
    // recorded session answers 0x6023 and 0x6030 with four zero bytes, its
    // default answer, and the inferred answer is four as well.
    for message in [
        Message::QuickMatchCancelled,
        Message::QuickMatchFound { room: RoomId(1) },
    ] {
        let packets = render(&message);
        assert_eq!(packets[0].1.len(), 4, "{message:?}");
    }
}

#[test]
fn a_quick_match_refusal_looks_exactly_like_the_recorded_sessions_success() {
    // The recorded session holds no search state, so it cannot refuse either
    // of these: 0x6020 always answers with an empty 0x6021 and 0x6023 always
    // reaches the default handler. Both probed against a recorded session. Sending
    // an error status instead would put four bytes on 0x6021 where every
    // successful search sends none.
    for (operation, id, len) in [
        (Operation::QuickMatch, ids::QUICK_GAME_SEARCH_REPLY, 0),
        (Operation::CancelQuickMatch, ids::QUICK_GAME_CANCEL_REPLY, 4),
    ] {
        let msg = Message::Rejected {
            operation,
            reason: Reject::NotInLobby,
        };
        let packets = render(&msg);
        assert_eq!(packets.len(), 1, "{operation:?}");
        assert_eq!(packets[0].0, id, "{operation:?}");
        assert_eq!(packets[0].1.len(), len, "{operation:?}");
        if len == 4 {
            assert_eq!(read_status(&packets[0].1), Some(STATUS_OK), "{operation:?}");
        }
    }
}

#[test]
fn the_find_notice_carries_no_room_id() {
    // If it did, 0x6030 would have nothing to ask for. The separate request is
    // the reason to believe the notice is bare.
    let packets = render(&Message::QuickMatchFound { room: RoomId(7) });
    assert_eq!(packets[0].0, ids::QUICK_GAME_FOUND);
    assert_eq!(read_status(&packets[0].1), Some(STATUS_OK));
    assert!(!packets[0].1.windows(4).any(|w| w == 7i32.to_be_bytes()));
}

fn opponent(first: bool) -> pes_world::command::QuickMatchOpponent {
    use pes_world::model::{PeerAddresses, SocketAddrPair};
    let addresses = |a: &str, ap: u16, b: &str, bp: u16| PeerAddresses {
        primary: SocketAddrPair {
            addr: a.into(),
            port: ap,
        },
        secondary: SocketAddrPair {
            addr: b.into(),
            port: bp,
        },
        ntl: None,
    };
    pes_world::command::QuickMatchOpponent {
        member: pes_world::command::QuickMatchMember {
            profile: Profile::new(ProfileId(77), UserId(7), Name::new("Rival")),
            addresses: addresses("203.0.113.9", 7777, "192.168.1.20", 7778),
            guests: false,
        },
        own: addresses("198.51.100.4", 7000, "192.168.1.10", 7001),
        first,
    }
}

/// A reader shaped like the client's `0x6031` parser (`0xb6ea90`): the same
/// field sequence and widths, so a body that reads back the expected values
/// here has the layout the client consumes.
struct Reader<'a>(&'a [u8], usize);

impl Reader<'_> {
    fn u8(&mut self) -> u8 {
        self.1 += 1;
        self.0[self.1 - 1]
    }
    fn u16(&mut self) -> u16 {
        u16::from_be_bytes([self.u8(), self.u8()])
    }
    fn u32(&mut self) -> u32 {
        u32::from_be_bytes([self.u8(), self.u8(), self.u8(), self.u8()])
    }
    fn text(&mut self, n: usize) -> String {
        let bytes = &self.0[self.1..self.1 + n];
        self.1 += n;
        String::from_utf8_lossy(bytes.split(|b| *b == 0).next().unwrap_or(&[])).into_owned()
    }
}

#[test]
fn the_result_is_the_opponents_record_in_the_clients_field_order() {
    // Field order and widths are from the client's parser at 0xb6ea90; see
    // `quick_match_result_body`.
    let packets = render(&Message::QuickMatchRoom {
        room: Some(RoomId(516)),
        opponent: Some(opponent(true)),
    });
    assert_eq!(packets[0].0, ids::QUICK_GAME_RESULT);
    let body = &packets[0].1;
    assert_eq!(body.len(), QUICK_MATCH_RESULT_LEN);
    let mut r = Reader(body, 0);
    assert_eq!(r.u32(), 0, "result: zero lets the client read on");
    assert_eq!(r.u8(), 1, "the asking player is the first seat");
    assert_eq!(r.u32(), 77, "opponent id");
    assert_eq!(r.text(48), "Rival");
    assert_eq!(r.u32(), 0, "no second player on their side");
    assert_eq!(r.text(48), "");
    r.1 += 2 + 4 + 2 + 14 + 8; // fields the followed code does not read
    assert_eq!(r.text(256), "");
    r.1 += 4 + 30;
    assert_eq!(r.text(16), "203.0.113.9", "primary address");
    assert_eq!(r.text(32), "Rival");
    r.1 += 2;
    assert_eq!(r.u16(), 7777, "primary port");
    assert_eq!(r.text(16), "192.168.1.20", "secondary address");
    assert_eq!(r.u16(), 7778, "secondary port");
    assert_eq!(r.u16(), 7000, "the asking player's own port");
    assert_eq!(r.u8(), 0);
    assert_eq!(r.1, body.len(), "the parser consumes the body exactly");
}

#[test]
fn the_two_players_are_told_opposite_seats() {
    let first = render(&Message::QuickMatchRoom {
        room: Some(RoomId(1)),
        opponent: Some(opponent(true)),
    });
    let second = render(&Message::QuickMatchRoom {
        room: Some(RoomId(1)),
        opponent: Some(opponent(false)),
    });
    assert_eq!((first[0].1[4], second[0].1[4]), (1, 0));
}

#[test]
fn no_opponent_reports_a_nonzero_result() {
    // The client reads a zero result as success and an opponent record after
    // it, so "nothing found" must not be zero.
    let packets = render(&Message::QuickMatchRoom {
        room: None,
        opponent: None,
    });
    assert_eq!(packets[0].1, QUICK_MATCH_NO_ROOM.to_be_bytes());
    assert_ne!(QUICK_MATCH_NO_ROOM, 0);
}

#[test]
fn cancelling_is_acknowledged() {
    let packets = render(&Message::QuickMatchCancelled);
    assert_eq!(packets[0].0, ids::QUICK_GAME_CANCEL_REPLY);
    assert_eq!(read_status(&packets[0].1), Some(STATUS_OK));
}

#[test]
fn the_legacy_reply_is_the_recorded_sessions_own_four_bytes() {
    // Not a status and not zeros: the recorded session carries exactly this for
    // "no results".
    let packets = render(&Message::QuickMatchLegacyEmpty);
    assert_eq!(packets[0].0, QUICK_MATCH_LEGACY_REPLY);
    assert_eq!(packets[0].1, [0, 0, 0, 1]);
    assert_ne!(
        packets[0].1,
        status_body(STATUS_OK),
        "deliberately not a status"
    );
}

// --- Player search results -------------------------------------------------

fn found(n: i32) -> pes_world::model::SearchHit {
    pes_world::model::SearchHit {
        profile: Profile::new(
            ProfileId(n),
            UserId(n as u32),
            Name::new(format!("player{n}")),
        ),
        location: None,
    }
}

#[test]
fn a_search_result_is_bracketed_even_when_nothing_matched() {
    let packets = render(&Message::PlayerSearchResults(vec![]));
    assert_eq!(
        packets.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![0x4601, 0x4603]
    );
}

#[test]
fn entries_are_the_client_s_own_records_by_default() {
    // READ, 0xb6bde0: 158-byte records to the end of the packet.
    let packets = render(&Message::PlayerSearchResults(vec![found(1), found(2)]));
    assert_eq!(
        packets.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![0x4601, 0x4602, 0x4603]
    );
    assert_eq!(packets[1].1.len(), 2 * 158);
}

#[test]
fn the_captured_empty_run_is_still_available() {
    let profile = Pes6Profile::new().with_search_entries(SearchEntries::Omit);
    let packets = render_with(&profile, &Message::PlayerSearchResults(vec![found(1)]));
    assert_eq!(
        packets.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![0x4601, 0x4603]
    );
}

#[test]
fn the_entry_layout_is_available_behind_the_seam() {
    // The domain half is finished, so turning entries on is a constructor
    // argument rather than a rewrite. The record is the same 127-byte one the
    // lobby user list carries, which is the plausible guess and the thing a
    // client test would confirm or kill.
    let profile = Pes6Profile::new().with_search_entries(SearchEntries::PlayerList);
    let packets = render_with(
        &profile,
        &Message::PlayerSearchResults(vec![found(1), found(2)]),
    );
    assert_eq!(
        packets.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![0x4601, 0x4602, 0x4602, 0x4603]
    );
    assert_eq!(packets[1].1.len(), lobby::PLAYER_INFO_LEN);
    let decoded = lobby::read_player_info(&packets[1].1).expect("decodes");
    assert_eq!(decoded.name, "player1");
}

// --- Refusals --------------------------------------------------------------

#[test]
fn each_refusal_lands_on_the_packet_its_request_is_answered_on() {
    for (operation, expected) in [
        (Operation::GetQuickMatch, ids::QUICK_GAME_RESULT),
        (Operation::QuickMatchLegacy, QUICK_MATCH_LEGACY_REPLY),
    ] {
        let msg = Message::Rejected {
            operation,
            reason: Reject::NotInLobby,
        };
        let packets = render(&msg);
        assert_eq!(packets[0].0, expected, "{operation:?}");
        assert!(
            read_status(&packets[0].1).is_some_and(|c| c < 0),
            "{operation:?} is a failure"
        );
    }
}

#[test]
fn a_refused_search_still_gets_an_empty_run() {
    // A lone status packet where a client is waiting for a begin and an end is a
    // shape it does not know, and it waits forever. This is the same failure the
    // room-list seam was fixed for.
    let msg = Message::Rejected {
        operation: Operation::SearchPlayers,
        reason: Reject::NotAuthenticated,
    };
    let packets = render(&msg);
    assert_eq!(
        packets.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![0x4601, 0x4603]
    );
}

// --- The seam --------------------------------------------------------------

#[test]
fn every_quick_match_request_now_has_a_real_handler() {
    // These used to reach the unhandled-packet seam, which answered them with a
    // success status and counted them. Answering with a handler is the point of
    // this phase, and this test is what would notice a dispatch arm being lost.
    for (id, body) in [
        (ids::QUICK_GAME_SEARCH, vec![10, 0, 0]),
        (ids::QUICK_GAME_CANCEL, vec![]),
        (ids::QUICK_GAME_RESULT_GET, vec![]),
        (ids::QUICK_MATCH_LEGACY, vec![]),
        (ids::PLAYER_SEARCH, vec![1, b'x', 0]),
    ] {
        assert!(
            matches!(parse(id, &body), Parsed::Command(_)),
            "{id:#06x} fell through to the seam"
        );
    }
}

// --- Against the recorded session -----------------------------------------------

/// What the recorded session actually answers these five requests with.
///
/// Recorded by `tools/capture/probe-quick-match.py`. Reading the source was
/// not enough here: `0x6021` comes back empty while `0x6024` and `0x6031`,
/// which reach the same server's default handler, come back with four bytes,
/// and an earlier version of the renderer picked four for all three on
/// reasoning.
fn captured_corpus() -> Option<serde_json::Value> {
    let text = support::capture("seam/captured-fb-quick-match.json")?;
    Some(serde_json::from_str(&text).expect("valid corpus"))
}

fn captured(case: &str) -> Option<Vec<(u16, Vec<u8>)>> {
    let v = captured_corpus()?;
    Some(
        v[case]["packets"]
            .as_array()
            .expect("packets")
            .iter()
            .map(|p| {
                let id = p["id"].as_u64().expect("id") as u16;
                let hex = p["body"].as_str().expect("body");
                let body = (0..hex.len() / 2)
                    .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
                    .collect();
                (id, body)
            })
            .collect(),
    )
}

#[test]
fn a_fruitless_search_reproduces_the_captured_bytes() {
    // The recorded session has no search state, so every 0x6020 it answers is
    // this one.
    let Some(want) = captured("quick_match_search") else {
        return;
    };
    assert_eq!(render(&Message::QuickMatchSearching), want);
}

#[test]
fn a_cancel_reproduces_the_captured_bytes() {
    let Some(want) = captured("quick_match_cancel") else {
        return;
    };
    assert_eq!(render(&Message::QuickMatchCancelled), want);
}

#[test]
fn an_empty_player_search_reproduces_the_captured_bytes() {
    let Some(want) = captured("player_search") else {
        return;
    };
    assert_eq!(render(&Message::PlayerSearchResults(vec![])), want);
}

#[test]
fn the_legacy_request_reproduces_the_captured_bytes() {
    let Some(want) = captured("quick_match_legacy") else {
        return;
    };
    assert_eq!(render(&Message::QuickMatchLegacyEmpty), want);
}

#[test]
fn the_captured_request_bodies_are_the_ones_we_parse() {
    // The capture is only worth something if it probed the requests we claim to
    // handle. This checks the recorded request bytes still parse into commands,
    // so a future edit to either side cannot quietly drift from the other.
    let Some(v) = captured_corpus() else { return };
    for (_, case) in v.as_object().expect("object") {
        let id = case["request"].as_u64().expect("request") as u16;
        let hex = case["request_body"].as_str().expect("request_body");
        let body: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
            .collect();
        assert!(matches!(parse(id, &body), Parsed::Command(_)), "{id:#06x}");
    }
}

// --- Leaving a setup (READ from the PES6 client) ----------------------------

#[test]
fn the_setup_left_and_exit_requests_reach_the_world_and_are_answered_on_the_next_id() {
    // READ: `0x60c2` is sent by `0xa64fe0` once a server `0x60c0` has told the
    // client the other player left; `0x60f0` by `0xa616e0`, the quick match's
    // room exit. Both are empty and the client has no case for `0x60c3` or
    // `0x60f1`, so the replies are for the log only.
    for (id, expected) in [
        (ids::QUICK_MATCH_SETUP_LEFT, QuickMatchReport::SetupLeft),
        (ids::QUICK_MATCH_EXIT, QuickMatchReport::Exit),
    ] {
        match command(id, &[]) {
            Command::ReportQuickMatch { report, .. } => assert_eq!(report, expected),
            other => panic!("{id:#06x} parsed as {other:?}"),
        }
        assert_eq!(
            render(&Message::QuickMatchReported(expected)),
            vec![(id + 1, vec![0, 0, 0, 0])]
        );
    }
}

#[test]
fn a_room_setup_that_lost_a_player_is_pushed_as_an_empty_0x437e() {
    // READ: the parser (`0xb6d480`) reads no body, and the client's handler is
    // the one a quick match's server `0x60c0` reaches (`0xa5883d`).
    assert_eq!(
        render(&Message::RoomSetupAbandoned),
        vec![(0x437e, Vec::new())]
    );
}
