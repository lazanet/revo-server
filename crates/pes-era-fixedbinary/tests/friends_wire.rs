//! Friends, blocking and the inbox on the wire.
//!
//! The choreography, the record layout, the caps and the error codes are
//! inferred. The recorded session answers `0x4580` and `0x4780` and gives the six
//! mutations its default answer, which settles every reply id and body width
//! but one.
//!
//! The exception is `0x4510`: the default answer is request + 1 and the
//! inferred one + 2. + 2 is what is sent, and `ids::FRIEND_REMOVE_REPLY` is the one line to
//! change if a client says otherwise.

use pes_era_fixedbinary::ids;
use pes_era_fixedbinary::*;
use pes_proto::Packet;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Command, FriendFailure, Message, Operation, Reject};
use pes_world::ids::{ConnId, ProfileId};
use pes_world::model::{InboxMessage, Name, SocialEntry};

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

fn render(message: &Message) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    Pes6Profile::new().render(message, &mut out);
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

fn entry(profile: i32, name: &str, blocked: bool) -> SocialEntry {
    SocialEntry {
        profile: ProfileId(profile),
        name: Name::new(name),
        blocked,
        online: true,
        location: None,
    }
}

// --- Requests --------------------------------------------------------------

#[test]
fn the_four_id_carrying_requests_name_a_profile() {
    for (id, build) in [
        (ids::FRIEND_ADD, 0),
        (ids::FRIEND_REMOVE, 1),
        (ids::PLAYER_BLOCK, 2),
        (ids::PLAYER_UNBLOCK, 3),
    ] {
        let _ = build;
        let body = 42i32.to_be_bytes();
        let profile = match command(id, &body) {
            Command::AddFriend { profile, .. }
            | Command::RemoveFriend { profile, .. }
            | Command::BlockPlayer { profile, .. }
            | Command::UnblockPlayer { profile, .. } => profile,
            other => panic!("{id:#06x} produced {other:?}"),
        };
        assert_eq!(profile, ProfileId(42), "{id:#06x}");
    }
}

#[test]
fn answering_an_offer_carries_one_byte_and_only_one_value_accepts() {
    // 1 accepts and anything else declines (inferred). So this is not a
    // boolean the client sends and reading it as `!= 0` would accept on a
    // value that declines.
    let Command::RespondToFriendRequest { accept, .. } =
        command(ids::FRIEND_RESPOND, &[FRIEND_ACCEPT])
    else {
        panic!("wrong command");
    };
    assert!(accept);
    for byte in [0u8, 2, 3, 0xff] {
        let Command::RespondToFriendRequest { accept, .. } = command(ids::FRIEND_RESPOND, &[byte])
        else {
            panic!("wrong command");
        };
        assert!(!accept, "{byte:#04x} must not accept");
    }
}

#[test]
fn withdrawing_an_offer_carries_nothing() {
    // The server already knows who the offer was to, which is why it has to
    // remember it in the first place.
    assert!(matches!(
        command(ids::FRIEND_CANCEL, &[]),
        Command::CancelFriendRequest { .. }
    ));
}

#[test]
fn the_two_list_requests_carry_nothing() {
    assert!(matches!(
        command(ids::FRIEND_LIST_GET, &[]),
        Command::ListFriends { .. }
    ));
    assert!(matches!(
        command(ids::INBOX_GET, &[]),
        Command::ListMail { .. }
    ));
}

#[test]
fn a_short_body_is_malformed_rather_than_unimplemented() {
    // The distinction the coverage report exists to make: a layout we believe is
    // finished and is not, against work nobody has done.
    for id in [
        ids::FRIEND_ADD,
        ids::FRIEND_REMOVE,
        ids::PLAYER_BLOCK,
        ids::PLAYER_UNBLOCK,
    ] {
        assert!(matches!(parse(id, &[0, 0]), Parsed::Malformed), "{id:#06x}");
    }
    assert!(matches!(parse(ids::FRIEND_RESPOND, &[]), Parsed::Malformed));
}

// --- Replies ---------------------------------------------------------------

#[test]
fn each_acknowledgement_lands_on_the_packet_the_recorded_session_answers_on() {
    for (message, id) in [
        (Message::FriendRequestSent, ids::FRIEND_ADD_REPLY),
        (Message::FriendRequestAnswered, ids::FRIEND_RESPOND_REPLY),
        (Message::FriendRequestAccepted, ids::FRIEND_ADD_ACCEPTED),
        (Message::FriendRequestCancelled, ids::FRIEND_CANCEL_REPLY),
        (
            Message::FriendRemoved {
                profile: ProfileId(2),
            },
            ids::FRIEND_REMOVE_REPLY,
        ),
        (Message::PlayerBlocked, ids::PLAYER_BLOCK_REPLY),
        (Message::PlayerUnblocked, ids::PLAYER_UNBLOCK_REPLY),
    ] {
        let packets = render(&message);
        assert_eq!(packets.len(), 1, "{message:?}");
        assert_eq!(packets[0].0, id, "{message:?}");
        assert_eq!(packets[0].1.len(), 4, "{message:?}");
        assert_eq!(read_status(&packets[0].1), Some(STATUS_OK), "{message:?}");
    }
}

#[test]
fn removing_a_friend_is_answered_two_ids_up_not_one() {
    // 0x4511 is only the default answer's arithmetic; 0x4512 is inferred, for
    // both success and failure.
    assert_eq!(ids::FRIEND_REMOVE_REPLY, ids::FRIEND_REMOVE + 2);
    assert_eq!(
        render(&Message::FriendRemoved {
            profile: ProfileId(2)
        })[0]
            .0,
        0x4512
    );
}

#[test]
fn an_offer_arrives_carrying_who_made_it() {
    // The answer names nobody, so this is the only chance the client has to know.
    let packets = render(&Message::FriendRequestReceived { from: ProfileId(9) });
    assert_eq!(packets[0].0, ids::FRIEND_OFFER);
    assert_eq!(packets[0].1, 9i32.to_be_bytes());
}

#[test]
fn a_failed_offer_carries_a_code_that_says_which_failure_it_was() {
    // The client shows a different message for a decline than for a full list,
    // so collapsing these into one code would change what the player reads.
    let declined = render(&Message::FriendRequestFailed {
        reason: FriendFailure::Declined,
    });
    let full = render(&Message::FriendRequestFailed {
        reason: FriendFailure::OwnListFull,
    });
    assert_eq!(declined[0].0, ids::FRIEND_OFFER_FAILED);
    assert_eq!(full[0].0, ids::FRIEND_OFFER_FAILED);
    assert_eq!(read_status(&declined[0].1), Some(FRIEND_OFFER_DECLINED));
    assert_eq!(read_status(&full[0].1), Some(FRIEND_LIST_FULL));
    assert_ne!(declined[0].1, full[0].1);
}

#[test]
fn the_error_codes_are_the_families_already_in_use() {
    // Both are offsets from 0xfffffd00 (inferred), and `WrongPassword` at
    // 0xfffffdda is in the same family. That is some evidence the base is
    // real rather than an artefact of how one author
    // wrote them down.
    for code in [FRIEND_LIST_FULL, FRIEND_OFFER_DECLINED] {
        assert_eq!((code as u32) & 0xffffff00, 0xfffffd00, "{code:#010x}");
    }
}

// --- The friends list ------------------------------------------------------

#[test]
fn a_friends_list_is_bracketed_and_holds_nine_rows_to_a_packet() {
    let list: Vec<SocialEntry> = (1..=10).map(|n| entry(n, "alpha", false)).collect();
    let packets = render(&Message::FriendList(list));
    assert_eq!(
        packets.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![
            ids::FRIEND_LIST_BEGIN,
            ids::FRIEND_LIST_ENTRY,
            ids::FRIEND_LIST_ENTRY,
            ids::FRIEND_LIST_END
        ]
    );
    assert_eq!(
        packets[1].1.len(),
        9 * FRIEND_STATUS_ROW_LEN,
        "990 bytes, inside the 1024 a body may hold"
    );
    assert_eq!(packets[2].1.len(), FRIEND_STATUS_ROW_LEN);
}

#[test]
fn a_row_says_where_the_friend_is_in_the_client_s_110_bytes() {
    // READ, 0xb6bbc0: i32, u16, u8, 32 bytes, u8, u8, u32, 64 bytes, u8.
    assert_eq!(FRIEND_STATUS_ROW_LEN, 110);
    let mut friend = entry(7, "abcd", false);
    friend.location = Some(pes_world::model::PlayerLocation {
        lobby: "Lobby 1".into(),
        lobby_index: 0,
        room: Some("Room".into()),
        room_id: 5,
        in_match: false,
    });
    let row = &render(&Message::FriendList(vec![friend.clone()]))[1].1;
    assert_eq!(
        &row[0..4],
        &7i32.to_be_bytes(),
        "matched to the client's own entry by id"
    );
    assert_eq!(
        &row[4..6],
        &MAIN_SERVER_ID.to_be_bytes(),
        "looked up in the server list; 0 is logged out"
    );
    assert_eq!(row[6], 0, "the lobby's index");
    assert_eq!(&row[7..14], b"Lobby 1");
    assert_eq!(row[39], STATE_IN_LOBBY);
    assert_eq!(&row[41..45], &5i32.to_be_bytes());
    assert_eq!(&row[45..49], b"Room");

    friend.location.as_mut().unwrap().in_match = true;
    assert_eq!(
        render(&Message::FriendList(vec![friend.clone()]))[1].1[39],
        STATE_COMPETITION
    );
    friend.location = None;
    let row = &render(&Message::FriendList(vec![friend.clone()]))[1].1;
    assert_eq!(
        (&row[4..6], row[39]),
        (&MAIN_SERVER_ID.to_be_bytes()[..], STATE_NETWORK_MENU)
    );
    friend.online = false;
    let row = &render(&Message::FriendList(vec![friend]))[1].1;
    assert_eq!((&row[4..6], row[39]), (&[0u8, 0][..], 0), "offline");
}

#[test]
fn a_menu_row_is_an_id_a_flag_and_the_name() {
    let menu = menu_friend_record(3, FRIEND_FLAG_INVITABLE, "abcd");
    assert_eq!(menu.len(), MENU_FRIEND_RECORD_LEN);
    assert_eq!(&menu[0..4], &3i32.to_be_bytes());
    assert_eq!(menu[4], FRIEND_FLAG_INVITABLE);
    assert_eq!(&menu[5..9], b"abcd");
}

#[test]
fn the_flag_byte_is_not_a_boolean_and_zero_is_not_a_safe_default() {
    // Zero stops the list loading (inferred; the only account of what each
    // value does on screen).
    assert_ne!(FRIEND_FLAG_INVITABLE, 0);
    assert_ne!(FRIEND_FLAG_BLOCKED, 0);
    assert_ne!(FRIEND_FLAG_INVITABLE, FRIEND_FLAG_BLOCKED);
}

// --- The inbox -------------------------------------------------------------

#[test]
fn the_inbox_renders_on_the_ids_the_client_reads() {
    // 0x4781 and 0x4783 with nothing between is one known answer to 0x4780.
    // The PES6 client routes neither: it reads a status on 0x4782,
    // a record per mail on 0x4784 and a bodyless 0x4786 (READ,
    // corpus/pes6/reference/message-table.txt). This dialect lists 0x4780
    // through `Command::ListMail`; an `InboxList`, which carries no mail id,
    // still renders on the client's ids.
    let message = InboxMessage {
        from: ProfileId(2),
        from_name: Name::new("player2"),
        subject: "hello".into(),
        body: "well played".into(),
        sent_at: 0,
        read: false,
    };
    let packets = render(&Message::InboxList(vec![message]));
    assert_eq!(
        packets.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        vec![
            ids::MAIL_LIST_BEGIN,
            ids::MAIL_LIST_RECORD,
            ids::MAIL_LIST_END
        ]
    );
    assert_eq!(packets[1].1.len(), mail::RECORD_LEN);
}

// --- Refusals --------------------------------------------------------------

#[test]
fn each_refusal_lands_on_its_own_reply_packet() {
    for (operation, expected) in [
        (Operation::AddFriend, ids::FRIEND_ADD_REPLY),
        (Operation::RespondToFriendRequest, ids::FRIEND_RESPOND_REPLY),
        (Operation::CancelFriendRequest, ids::FRIEND_CANCEL_REPLY),
        (Operation::RemoveFriend, ids::FRIEND_REMOVE_REPLY),
        (Operation::BlockPlayer, ids::PLAYER_BLOCK_REPLY),
        (Operation::UnblockPlayer, ids::PLAYER_UNBLOCK_REPLY),
    ] {
        let msg = Message::Rejected {
            operation,
            reason: Reject::PlayerNotHere,
        };
        let packets = render(&msg);
        assert_eq!(packets[0].0, expected, "{operation:?}");
        assert!(
            read_status(&packets[0].1).is_some_and(|c| c < 0),
            "{operation:?}"
        );
    }
}

#[test]
fn a_refused_list_gets_an_empty_run_rather_than_a_lone_status() {
    // The same failure the room-list seam was fixed for: a client waiting on a
    // begin it never receives hangs, and that is indistinguishable from a
    // network fault.
    for (operation, begin, end) in [
        (
            Operation::ListFriends,
            ids::FRIEND_LIST_BEGIN,
            ids::FRIEND_LIST_END,
        ),
        (
            Operation::ListInbox,
            ids::MAIL_LIST_BEGIN,
            ids::MAIL_LIST_END,
        ),
        (
            Operation::ListMail,
            ids::MAIL_LIST_BEGIN,
            ids::MAIL_LIST_END,
        ),
    ] {
        let msg = Message::Rejected {
            operation,
            reason: Reject::NotAuthenticated,
        };
        let packets = render(&msg);
        assert_eq!(
            packets.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![begin, end],
            "{operation:?}"
        );
    }
}

#[test]
fn a_full_list_is_answered_with_the_recorded_sessions_own_code() {
    for reason in [Reject::FriendListFull, Reject::BlockListFull] {
        let msg = Message::Rejected {
            operation: Operation::AddFriend,
            reason,
        };
        assert_eq!(
            read_status(&render(&msg)[0].1),
            Some(FRIEND_LIST_FULL),
            "{reason:?}"
        );
    }
}

#[test]
fn a_refused_friend_request_also_ends_the_askers_wait() {
    // The PES6 client has no case for 0x4505 (READ, the client's message
    // table), so the refusal on it alone left the asker waiting. 0x450a, the
    // failure a decline is sent on, carries the same code after it.
    for reason in [
        Reject::PlayerNotHere,
        Reject::FriendListFull,
        Reject::CannotTargetSelf,
    ] {
        let packets = render(&Message::Rejected {
            operation: Operation::AddFriend,
            reason,
        });
        let ids: Vec<u16> = packets.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            ids,
            [ids::FRIEND_ADD_REPLY, ids::FRIEND_OFFER_FAILED],
            "{reason:?}"
        );
        assert_eq!(packets[0].1, packets[1].1, "{reason:?}");
        assert!(
            read_status(&packets[1].1).is_some_and(|c| c != 0),
            "{reason:?}"
        );
    }
}

#[test]
fn through_the_world_a_request_to_nobody_ends_on_0x450a() {
    use pes_world::command::Effect;
    use pes_world::ids::{LobbyId, UserId};
    use pes_world::model::{Account, Profile, RelayPolicy};
    use pes_world::{LobbyConfig, World};
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]);
    w.apply(Command::Connected {
        conn: CONN,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
        conn: CONN,
        account: Account {
            id: UserId(1),
            display_name: Name::new("u1"),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(ProfileId(1), UserId(1), Name::new("p1"))],
    });
    w.apply(Command::SelectProfile {
        conn: CONN,
        profile: ProfileId(1),
    });
    let outcome = w.apply(command(ids::FRIEND_ADD, &77i32.to_be_bytes()));
    let mut out = PacketBuf::new();
    for effect in &outcome.effects {
        if let Effect::Send { conn, message } = effect {
            if *conn == CONN {
                Pes6Profile::new().render(message, &mut out);
            }
        }
    }
    let ids: Vec<u16> = out.iter().map(|(id, _)| id).collect();
    assert_eq!(ids, [ids::FRIEND_ADD_REPLY, ids::FRIEND_OFFER_FAILED]);
}

// --- Against the recorded session -----------------------------------------------

/// What the recorded session actually answers these eight requests with.
///
/// Recorded by `tools/capture/probe-social.py`. Only two of them are real
/// handlers; the rest reach the default handler, which is still what establishes
/// each reply id and body width.
fn captured_corpus() -> Option<serde_json::Value> {
    let text = support::capture("seam/captured-fb-social.json")?;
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
fn an_empty_friends_list_reproduces_the_captured_bytes() {
    let Some(want) = captured("friend_list") else {
        return;
    };
    assert_eq!(render(&Message::FriendList(vec![])), want);
}

#[test]
fn an_empty_inbox_departs_from_the_captured_bytes_where_the_client_was_read() {
    // The recorded session's empty inbox is 0x4781 then 0x4783, which the PES6
    // client drops (READ). The client wins; this asserts the departure is the
    // one described.
    let Some(want) = captured("inbox") else {
        return;
    };
    let ids_of = |p: &[(u16, Vec<u8>)]| p.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    assert_eq!(ids_of(&want), [ids::INBOX_BEGIN, ids::INBOX_END]);
    assert_eq!(
        ids_of(&render(&Message::InboxList(vec![]))),
        [ids::MAIL_LIST_BEGIN, ids::MAIL_LIST_END]
    );
}

#[test]
fn the_acknowledgements_reproduce_the_captured_bytes() {
    // Five of the six. `friend_remove` is the disagreement and has its own test.
    for (case, message) in [
        ("friend_add", Message::FriendRequestSent),
        ("friend_respond", Message::FriendRequestAnswered),
        ("friend_cancel", Message::FriendRequestCancelled),
        ("player_block", Message::PlayerBlocked),
        ("player_unblock", Message::PlayerUnblocked),
    ] {
        let Some(want) = captured(case) else { return };
        assert_eq!(render(&message), want, "{case}");
    }
}

#[test]
fn the_capture_records_the_one_id_we_deliberately_diverge_on() {
    // Not a failure. This asserts the divergence is the one described, so that
    // it cannot quietly become two.
    let Some(captured_reply) = captured("friend_remove") else {
        return;
    };
    assert_eq!(captured_reply.len(), 1);
    assert_eq!(
        captured_reply[0].0,
        ids::FRIEND_REMOVE + 1,
        "the default handler's arithmetic"
    );
    assert_eq!(
        render(&Message::FriendRemoved {
            profile: ProfileId(2)
        })[0]
            .0,
        ids::FRIEND_REMOVE_REPLY
    );
    assert_ne!(
        render(&Message::FriendRemoved {
            profile: ProfileId(2)
        })[0]
            .0,
        captured_reply[0].0
    );
    assert_eq!(
        render(&Message::FriendRemoved {
            profile: ProfileId(2)
        })[0]
            .1,
        captured_reply[0].1,
        "same body, different id"
    );
}

#[test]
fn the_captured_request_bodies_are_the_ones_we_parse() {
    let Some(v) = captured_corpus() else { return };
    for (name, case) in v.as_object().expect("object") {
        let id = case["request"].as_u64().expect("request") as u16;
        let hex = case["request_body"].as_str().expect("request_body");
        let body: Vec<u8> = (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
            .collect();
        assert!(
            matches!(parse(id, &body), Parsed::Command(_)),
            "{name} ({id:#06x})"
        );
    }
}
