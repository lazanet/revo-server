//! The unhandled-packet seam, from the title's side.
//!
//! The runtime's half is covered in `pes-server`'s `runtime_e2e.rs`. What matters
//! here is which packets this title is willing to refuse, and which it leaves
//! alone because a refusal would be the wrong shape.

use pes_era_fixedbinary::ids;
use pes_era_fixedbinary::replies::{shape_for, status_reply_for, ReplyShape};
use pes_era_fixedbinary::Pes6Profile;
use pes_proto::{Framing, Packet};
use pes_runtime::RequestKey;
use pes_runtime::{Parsed, TitleProfile};
use pes_world::ConnId;

fn packet(id: u16, body: Vec<u8>) -> Packet {
    Packet { id, count: 1, body }
}

fn profile() -> Pes6Profile {
    Pes6Profile::new()
}

#[test]
fn an_unimplemented_handler_is_answered_on_the_captured_reply_id() {
    // 0x4349 (set owner) has no handler here. The recorded session answers it on
    // 0x434a, so that is where the placeholder goes.
    let reply = profile()
        .unhandled_reply(&RequestKey::Id(0x4349))
        .expect("answerable");
    assert_eq!(reply.packets, vec![(0x434au16, vec![0, 0, 0, 0])]);
}

#[test]
fn the_body_is_the_success_status_the_recorded_session_sends_not_an_error() {
    // The recorded session's default handler sends four zero bytes, which is a
    // success status, and real clients work against it. An error code is
    // something no recorded session sends, so its effect is unknown, and
    // guessing wrong means a client gives up where it would otherwise have
    // continued.
    for id in [0x4349u16, 0x436c, 0x4b00] {
        let reply = profile()
            .unhandled_reply(&RequestKey::Id(id))
            .expect("answerable");
        assert!(
            reply.packets.iter().all(|(_, b)| b == &[0, 0, 0, 0]),
            "{id:#06x} must carry the recorded session's success status",
        );
    }
}

#[test]
fn a_list_request_gets_an_empty_list_rather_than_a_status() {
    // 0x4210 (user list) is answered with a begin, entry, end run. A lone status
    // packet in place of that run is a shape the client does not know; an empty
    // list is one it does.
    assert!(matches!(shape_for(0x4210), Some(ReplyShape::List { .. })));
    assert_eq!(status_reply_for(0x4210), None, "not status-shaped");

    let reply = profile()
        .unhandled_reply(&RequestKey::Id(0x4210))
        .expect("answerable");
    assert_eq!(
        reply.packets,
        vec![(0x4211u16, vec![0, 0, 0, 0]), (0x4213, vec![0, 0, 0, 0])]
    );
}

#[test]
fn a_packet_neither_capture_handles_falls_to_the_default_shape() {
    // 0x5030 is a group packet the recorded session has no handler for, so it
    // gets the default answer: id + 1 with four zero bytes.
    let reply = profile()
        .unhandled_reply(&RequestKey::Id(0x5030))
        .expect("answerable");
    assert_eq!(reply.packets, vec![(0x5031u16, vec![0, 0, 0, 0])]);
}

#[test]
fn a_request_the_recorded_session_answers_with_nothing_is_left_alone() {
    // 0x3087 and 0x3088 send no reply, and askForSettings sent nothing when
    // probed. Answering would put a packet on the wire the client is not
    // waiting for.
    for id in [0x3087u16, 0x3088, 0x308a] {
        assert!(
            profile().unhandled_reply(&RequestKey::Id(id)).is_none(),
            "{id:#06x}"
        );
    }
}

#[test]
fn an_implemented_handler_is_not_treated_as_unhandled() {
    // The seam must not swallow packets that do work. A room list request has a
    // handler, so it parses into a command rather than being recorded.
    let parsed = profile().parse(ConnId(1), &packet(ids::ROOM_LIST_GET, vec![]));
    assert!(matches!(parsed, Parsed::Command(_)));
}

#[test]
fn login_is_consumed_rather_than_reported_as_missing() {
    // Authentication happens on the connection task, so this produces no command
    // and nothing is missing. Recording it would put a permanent false entry at
    // the top of every coverage report.
    let parsed = profile().parse(ConnId(1), &packet(ids::LOGIN_AUTH, vec![0; 64]));
    assert!(matches!(parsed, Parsed::Consumed));
}

#[test]
fn a_short_body_on_a_known_handler_is_malformed_not_unhandled() {
    // Room join needs four bytes for the room id. Two bytes is our layout being
    // wrong or the client sending something unexpected, which is a defect rather
    // than work nobody has done, and the report distinguishes them.
    let parsed = profile().parse(ConnId(1), &packet(ids::ROOM_JOIN, vec![0, 1]));
    assert!(
        matches!(parsed, Parsed::Malformed),
        "a known id with an unparseable body must not be silently dropped",
    );
}

#[test]
fn framing_is_unchanged_by_any_of_this() {
    assert_eq!(*profile().framing(), Framing::PES6);
}

// --- Checked against the recorded session --------------------------------------
//
// `corpus/seam/captured-fb-default-handler.json` records what a captured
// server actually does with packets it has no handler for, probed on all four
// services. These assertions are against that observed behaviour rather than
// against a reading of its source, because the two disagreed once already:
// 0x3080 is registered on the main service, so on a login connection
// `0x3080` falls through to the default handler and comes back as `0x3081`
// rather than the `0x3082` its handler sends.

#[test]
fn the_default_shape_matches_what_the_recorded_session_actually_sends() {
    // Probed: 0x5030 -> 0x5031, 0x4504 -> 0x4505, 0x7777 -> 0x7778, each with a
    // four-byte zero body, identically on the login, network-menu and main
    // services.
    for (request, expected) in [(0x5030u16, 0x5031u16), (0x4504, 0x4505), (0x7777, 0x7778)] {
        let reply = profile()
            .unhandled_reply(&RequestKey::Id(request))
            .expect("answerable");
        assert_eq!(
            reply.packets,
            vec![(expected, vec![0, 0, 0, 0])],
            "{request:#06x} must match the recorded session's default handler",
        );
    }
}

#[test]
fn the_reply_id_wraps_rather_than_panicking() {
    // 0xffff + 1 has to go somewhere. A client can send it, and an overflow
    // panic in the seam would turn a stray packet into a crashed connection.
    let reply = profile()
        .unhandled_reply(&RequestKey::Id(0xffff))
        .expect("answerable");
    assert_eq!(reply.packets[0].0, 0x0000);
}

#[test]
fn a_refused_list_gets_an_empty_list_rather_than_silence() {
    // Found by running every service in one process and asking an
    // unauthenticated connection for a room list: it got nothing at all. The
    // recorded session always answers these with a run, and a client waiting
    // on a begin it never receives hangs the same way an unhandled packet
    // would.
    use pes_era_fixedbinary::empty_list_for;
    use pes_world::command::{Message, Operation, Reject};

    for (op, begin, end) in [
        (Operation::ListRooms, 0x4301u16, 0x4303u16),
        (Operation::ListLobbyUsers, 0x4211, 0x4213),
        (Operation::RequestPeerAddresses, 0x4346, 0x4348),
    ] {
        assert_eq!(empty_list_for(op), Some((begin, end)), "{op:?}");

        let mut out = pes_runtime::PacketBuf::new();
        profile().render(
            &Message::Rejected {
                operation: op,
                reason: Reject::NotInLobby,
            },
            &mut out,
        );
        let ids: Vec<u16> = (0..out.len()).map(|i| out.get(i).unwrap().0).collect();
        assert_eq!(ids, vec![begin, end], "{op:?} must answer with a run");
    }
}

#[test]
fn a_refused_scalar_operation_still_gets_its_error_code() {
    // The empty-list path must not swallow the operations that do carry one.
    use pes_world::command::{Message, Operation, Reject};

    let mut out = pes_runtime::PacketBuf::new();
    profile().render(
        &Message::Rejected {
            operation: Operation::CreateRoom,
            reason: Reject::WrongPassword,
        },
        &mut out,
    );
    let (id, body) = out.get(0).unwrap();
    assert_eq!(id, 0x4311);
    assert_ne!(body, &[0, 0, 0, 0], "a refusal carries a failure code");
}
