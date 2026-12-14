//! Where the two dialects of this era disagree.
//!
//! Seven packet ids mean different things in PES5 and PES6. Nothing else in the
//! test suite would catch one of them being read the wrong way, because both
//! readings parse: a server that swapped `0x4360` would answer every packet and
//! never start a match.
//!
//! So these tests hand the same bytes to both profiles and check they produce
//! different commands.

use pes_era_fixedbinary::profile_pes5::{Pes5Profile, COLLIDING_IDS};
use pes_era_fixedbinary::{ids, Pes6Profile};
use pes_proto::{Packet, Title};
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::Message;
use pes_world::{Command, ConnId};

const CONN: ConnId = ConnId(1);

fn parse_as<P: TitleProfile>(profile: &P, id: u16, body: &[u8]) -> Parsed {
    profile.parse(CONN, &Packet::new(id, 1, body.to_vec()))
}

fn command_of(parsed: Parsed) -> Option<Command> {
    match parsed {
        Parsed::Command(c) => Some(c),
        _ => None,
    }
}

/// The command a variant name would print, for comparing two readings.
fn shape(parsed: Parsed) -> String {
    match parsed {
        Parsed::Command(c) => format!("{c:?}")
            .split(['{', ' '])
            .next()
            .unwrap_or("")
            .to_string(),
        Parsed::Consumed => "Consumed".into(),
        Parsed::Unhandled(_) => "Unhandled".into(),
        Parsed::Malformed => "Malformed".into(),
    }
}

#[test]
fn the_colliding_ids_are_read_differently_by_the_two_dialects() {
    let pes5 = Pes5Profile::new();
    let pes6 = Pes6Profile::new();
    // A body long enough for either reading, so a difference is the dialect's
    // doing and not one profile refusing a short body.
    let body = vec![1u8; 64];

    let mut differed = Vec::new();
    for (id, _, _) in COLLIDING_IDS {
        let a = shape(parse_as(&pes5, *id, &body));
        let b = shape(parse_as(&pes6, *id, &body));
        if a != b {
            differed.push(*id);
        }
    }
    // Not every collision is implemented on both sides yet, so this asserts the
    // ones that are rather than all seven. `0x4320` and `0x4360` are the two
    // that decide whether a match ever starts.
    assert!(differed.contains(&0x4320), "challenge against join");
    assert!(
        differed.contains(&0x4360),
        "ready toggle against match start"
    );
}

#[test]
fn four_three_two_zero_is_a_challenge_in_pes5_and_a_join_in_pes6() {
    // The single most consequential of the seven. Reading it the PES6 way on a
    // PES5 connection puts a player straight into a room the owner never agreed
    // to; reading it the PES5 way on PES6 leaves every join waiting for an
    // answer nobody will send.
    let mut body = vec![0u8; 24];
    body[0..4].copy_from_slice(&7i32.to_be_bytes());
    body[20] = 0x63;

    assert!(matches!(
        command_of(parse_as(&Pes5Profile::new(), 0x4320, &body)),
        Some(Command::Challenge { ping: 0x63, .. })
    ));
    assert!(matches!(
        command_of(parse_as(&Pes6Profile::new(), 0x4320, &body)),
        Some(Command::JoinRoom { .. })
    ));
}

#[test]
fn four_three_six_zero_toggles_ready_in_pes5_and_starts_a_match_in_pes6() {
    assert!(matches!(
        command_of(parse_as(&Pes5Profile::new(), 0x4360, &[1])),
        Some(Command::SetReady { .. })
    ));
    assert!(matches!(
        command_of(parse_as(&Pes6Profile::new(), 0x4360, &[1])),
        Some(Command::StartMatch { .. })
    ));
}

#[test]
fn four_three_six_six_picks_a_team_in_pes5_and_spectates_in_pes6() {
    assert!(matches!(
        command_of(parse_as(&Pes5Profile::new(), 0x4366, &[0, 11])),
        Some(Command::SelectTeam { team: 11, .. })
    ));
    assert!(matches!(
        command_of(parse_as(&Pes6Profile::new(), 0x4366, &[0, 11])),
        Some(Command::Spectate { .. })
    ));
}

#[test]
fn four_three_one_zero_reads_a_name_half_as_wide_in_pes5() {
    // PES5 reads thirty-two bytes of name and its password flag at 33; PES6
    // reads sixty-four and its flag at 64. The same bytes make two rooms.
    let mut body = vec![b'r'; 40];
    body.resize(80, 0);
    let five = command_of(parse_as(&Pes5Profile::new(), 0x4310, &body));
    let six = command_of(parse_as(&Pes6Profile::new(), 0x4310, &body));
    assert!(
        matches!(
            five,
            Some(Command::CreateRoom { ref name, password: None, .. }) if name.len() == 32
        ),
        "{five:?}"
    );
    assert!(
        matches!(
            six,
            Some(Command::CreateRoom { ref name, password: None, .. }) if name.len() == 40
        ),
        "{six:?}"
    );

    // And a password: PES5's flag at 33 with the password after it, which
    // PES6 reads as part of its name.
    let mut body = b"Room".to_vec();
    body.resize(80, 0);
    body[33] = 1;
    body[34..38].copy_from_slice(b"pass");
    assert!(matches!(
        command_of(parse_as(&Pes5Profile::new(), 0x4310, &body)),
        Some(Command::CreateRoom { password: Some(ref p), .. }) if p == "pass"
    ));
    assert!(matches!(
        command_of(parse_as(&Pes6Profile::new(), 0x4310, &body)),
        Some(Command::CreateRoom { password: None, .. })
    ));
}

#[test]
fn four_four_zero_zero_scopes_a_room_line_differently_in_pes5() {
    // `0x0102` is PES5's room scope. PES6 routes by the second byte, the
    // channel, and channel 2 is private chat typed in a room (inferred); it
    // never becomes a lobby line.
    use pes_world::command::ChatRoute;
    let mut body = vec![0x01, 0x02, 0, 0, 0, 0, 0, 0, 0, 0];
    body.extend_from_slice(b"hi\0");
    assert!(matches!(
        command_of(parse_as(&Pes5Profile::new(), 0x4400, &body)),
        Some(Command::ScopedChat {
            route: ChatRoute::Room,
            ..
        })
    ));
    assert!(matches!(
        command_of(parse_as(&Pes6Profile::new(), 0x4400, &body)),
        Some(Command::ScopedChat {
            route: ChatRoute::Private(_),
            ..
        })
    ));
    // Team (channel 9) and group (channel 4) lines stay with their audience.
    for (code, want) in [
        ([0x01, 0x09], ChatRoute::Team),
        ([0x01, 0x04], ChatRoute::Group),
    ] {
        let mut body = code.to_vec();
        body.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
        body.extend_from_slice(b"hi\0");
        match command_of(parse_as(&Pes6Profile::new(), 0x4400, &body)) {
            Some(Command::ScopedChat { route, .. }) => assert_eq!(route, want),
            other => panic!("{code:02x?}: {other:?}"),
        }
    }
}

#[test]
fn the_collision_table_is_the_one_the_crate_documents() {
    // The table exists so the difference is stated rather than left for a reader
    // to find by comparing two match statements. This holds it to seven entries
    // with no duplicates, so an eighth cannot be added silently.
    assert_eq!(COLLIDING_IDS.len(), 7);
    let mut ids: Vec<u16> = COLLIDING_IDS.iter().map(|(id, _, _)| *id).collect();
    ids.sort();
    let before = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), before);
}

// --- The challenge flow ----------------------------------------------------

fn render<P: TitleProfile>(profile: &P, message: &Message) -> Vec<(u16, Vec<u8>)> {
    let mut out = PacketBuf::new();
    profile.render(message, &mut out);
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

#[test]
fn a_refused_challenge_is_four_bytes_and_not_a_status() {
    // The recorded session sends `00 00 00 01` for every refusal on this path: a
    // missing room, an ownerless room, a version mismatch and an outright
    // decline all produce the same body. So the client learns a challenge failed
    // and never why, and reproducing that means not inventing codes.
    use pes_era_fixedbinary::profile_pes5::{CHALLENGE_REFUSED_BODY, CHALLENGE_REPLY};
    use pes_world::command::{Operation, Reject};

    let p = Pes5Profile::new();
    let refused = render(&p, &Message::ChallengeRefused);
    assert_eq!(
        refused,
        vec![(CHALLENGE_REPLY, CHALLENGE_REFUSED_BODY.to_vec())]
    );

    for reason in [
        Reject::NoSuchRoom,
        Reject::NoRoomOwner,
        Reject::TitleMismatch,
    ] {
        let msg = Message::Rejected {
            operation: Operation::Challenge,
            reason,
        };
        assert_eq!(render(&p, &msg), refused, "{reason:?} must look the same");
    }
}

#[test]
fn an_accepted_challenge_carries_the_captured_byte_ramp() {
    use pes_era_fixedbinary::profile_pes5::CHALLENGE_REPLY;
    use pes_world::ids::RoomId;

    let packets = render(
        &Pes5Profile::new(),
        &Message::ChallengeAccepted { room: RoomId(3) },
    );
    assert_eq!(packets[0].0, CHALLENGE_REPLY);
    assert_eq!(&packets[0].1[..4], &[0, 0, 0, 0]);
    assert_eq!(packets[0].1[4], 5);
    assert_eq!(*packets[0].1.last().unwrap(), 0x50);
}

#[test]
fn the_owners_confirmation_uses_pes5_field_widths() {
    use pes_era_fixedbinary::pes5::{CHALLENGE_ACCEPTED_LEN, PROFILE_NAME_LEN};
    use pes_era_fixedbinary::profile_pes5::CHALLENGE_SETTLED;
    use pes_world::ids::RoomId;
    use pes_world::model::Name;

    let msg = Message::ChallengeSettled {
        challenger: Name::new("abcd"),
        room: RoomId(3),
        room_name: "TestRoom".into(),
    };
    let packets = render(&Pes5Profile::new(), &msg);
    assert_eq!(packets[0].0, CHALLENGE_SETTLED);
    assert_eq!(packets[0].1.len(), CHALLENGE_ACCEPTED_LEN);
    assert_eq!(&packets[0].1[0..4], b"abcd");
    assert_eq!(
        &packets[0].1[PROFILE_NAME_LEN..PROFILE_NAME_LEN + 8],
        b"TestRoom"
    );
}

#[test]
fn a_challenge_notice_puts_the_ping_where_the_capture_puts_it() {
    use pes_era_fixedbinary::pes5::{CHALLENGE_NOTICE_LEN, CHALLENGE_NOTICE_PING_AT};
    use pes_era_fixedbinary::profile_pes5::CHALLENGE_NOTICE;
    use pes_world::ids::{ProfileId, UserId};
    use pes_world::model::{Name, Profile};

    let challenger = Profile::new(ProfileId(7), UserId(7), Name::new("Seven"));
    let msg = Message::ChallengeReceived {
        challenger: Box::new(challenger),
        ping: 0x63,
    };
    let packets = render(&Pes5Profile::new(), &msg);
    assert_eq!(packets[0].0, CHALLENGE_NOTICE);
    assert_eq!(packets[0].1.len(), CHALLENGE_NOTICE_LEN);
    assert_eq!(packets[0].1[CHALLENGE_NOTICE_PING_AT], 0x63);
}

#[test]
fn a_room_record_is_the_pes5_shape_not_the_pes6_one() {
    // Both dialects send a room on 0x4306 and the records are nothing alike.
    use pes_era_fixedbinary::pes5;
    use pes_world::ids::{ProfileId, RoomId};
    use pes_world::model::{MatchPhase, MatchState, PeriodGoals, RoomDetail, RoomOccupant, Side};

    let detail = RoomDetail {
        id: RoomId(3),
        name: "TestRoom".into(),
        locked: false,
        occupants: vec![RoomOccupant {
            profile: ProfileId(7),
            is_owner: true,
            is_match_starter: true,
            side: Some(Side::Home),
            spectator: false,
            position: 0,
            participant_slot: Some(0),
        }],
        match_state: MatchState {
            phase: MatchPhase::Idle,
            home: None,
            away: None,
            home_team: Some(11),
            away_team: None,
            home_goals: PeriodGoals([0; 5]),
            away_goals: PeriodGoals([0; 5]),
            clock: 0,
            state: 0,
            setup_step: 0,
            extras: vec![],
            goals_scored: Vec::new(),
            returning: Vec::new(),
            walked_out: Vec::new(),
        },
        match_minutes: 10,
        client_options: Vec::new(),
    };
    let five = render(&Pes5Profile::new(), &Message::RoomUpdated(detail.clone()));
    let six = render(&Pes6Profile::new(), &Message::RoomUpdated(detail));
    assert_eq!(five[0].0, six[0].0, "same packet id");
    assert_eq!(five[0].1.len(), pes5::ROOM_STATE_LEN);
    assert_ne!(
        five[0].1.len(),
        six[0].1.len(),
        "and nothing alike inside it"
    );

    let decoded = pes5::read_room_state(&five[0].1).expect("decodes");
    assert_eq!(decoded.name, "TestRoom");
    assert_eq!(decoded.slots.len(), 1);
    assert_eq!(decoded.slots[0].profile, 7);
}

#[test]
fn both_dialects_declare_their_own_title_and_share_a_framing() {
    // The framing is the era's; the title is the profile's. A deployment tells
    // WE9 from PES5 by the port it arrived on, the same way it tells WE2007 from
    // PES6.
    assert_eq!(Pes5Profile::new().variant(), Title::Pes5);
    assert_eq!(Pes5Profile::for_title(Title::We9Le).variant(), Title::We9Le);
    assert_eq!(Pes6Profile::new().variant(), Title::Pes6);
    assert_eq!(Pes5Profile::new().framing(), Pes6Profile::new().framing());
}

#[test]
fn pes5_has_no_two_a_side_and_no_rating() {
    // Both are on the title spec, so a handler never has to ask which dialect it
    // is in to find out.
    assert_eq!(Title::Pes5.spec().max_per_side, 1);
    assert!(!Title::Pes5.spec().has_rating);
    assert_eq!(Title::Pes6.spec().max_per_side, 2);
    assert!(Title::Pes6.spec().has_rating);
}

#[test]
fn both_dialects_answer_an_unknown_packet_the_same_way() {
    // The recorded session's default handler is shared by both, so this must be too: an
    // unhandled request gets request-plus-one with a four-byte success.
    use pes_runtime::RequestKey;
    let key = RequestKey::Id(0x7777);
    let five = Pes5Profile::new()
        .unhandled_reply(&key)
        .expect("answerable");
    let six = Pes6Profile::new()
        .unhandled_reply(&key)
        .expect("answerable");
    assert_eq!(five.packets, six.packets);
    assert_eq!(five.packets[0].0, 0x7778);
}

#[test]
fn the_shared_id_table_still_names_ids_this_dialect_reads_differently() {
    // `describe` is what the coverage report prints. The shared table names the
    // PES6 meaning for a colliding id, so the PES5 profile answers those itself
    // and defers for everything else.
    let five = Pes5Profile::new();
    assert_eq!(five.describe(0x4320), "CHALLENGE");
    assert_eq!(Pes6Profile::new().describe(0x4320), ids::name(0x4320));
    assert_ne!(five.describe(0x4320), Pes6Profile::new().describe(0x4320));
    // A shared id is named the same by both.
    assert_eq!(
        five.describe(ids::HEARTBEAT),
        Pes6Profile::new().describe(ids::HEARTBEAT)
    );
}

// --- Against a captured PES5 server ------------------------------------------

/// What a captured PES5 server answers this dialect's own requests with.
///
/// Recorded by `tools/capture/probe-pes5.py`. It settles less than the PES6
/// captures do, and the reason is worth stating: **PES5's main-service
/// handlers dereference the session before replying**, so an unauthenticated
/// probe gets nothing and the connection is dropped with `'NoneType' object
/// has no attribute 'state'`. Eleven of the twelve requests in the capture
/// come back empty for that reason.
///
/// So the PES5 layouts in this crate are read from the recorded session's
/// source, not confirmed against its wire. That is a weaker footing than
/// PES6, where every record was probed, and it is why the PES5 rows in
/// `STATUS.md` say implemented rather than verified.
///
/// The capture itself is not kept in this repository; see
/// `tests/support/mod.rs`.
#[path = "support/mod.rs"]
mod support;

fn captured_pes5() -> Option<serde_json::Value> {
    let text = support::capture("seam/captured-fb-pes5.json")?;
    Some(serde_json::from_str(&text).expect("valid corpus"))
}

fn captured(case: &str) -> Option<Vec<(u16, Vec<u8>)>> {
    let v = captured_pes5()?;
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
fn the_heartbeat_is_identical_in_both_dialects_and_matches_the_capture() {
    // The one thing the PES5 capture does settle, and it settles it exactly:
    // the heartbeat is answered as PES6's is, the body echoed unchanged.
    let sent = [0x01u8, 0x02, 0x03, 0x04];
    let Some(want) = captured("heartbeat") else {
        return;
    };
    assert_eq!(want, vec![(ids::HEARTBEAT, sent.to_vec())]);

    for profile in [
        &Pes5Profile::new() as &dyn TitleProfile,
        &Pes6Profile::new(),
    ] {
        let mut out = PacketBuf::new();
        let handled =
            profile.handle_directly(&Packet::new(ids::HEARTBEAT, 1, sent.to_vec()), &mut out);
        assert!(
            handled,
            "{:?} did not answer a heartbeat",
            profile.variant()
        );
        let packets: Vec<(u16, Vec<u8>)> = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
        assert_eq!(packets, want, "{:?}", profile.variant());
    }
}

#[test]
fn the_capture_records_that_a_probe_cannot_reach_this_dialects_handlers() {
    // Not a gap to fix later, a property of the recorded session: its PES5
    // main-service handlers touch the session before they reply, so there is
    // nothing to capture without a login. Recorded as a test so that if
    // someone later gets a session-bearing probe working, this fails and
    // points at the capture that needs retaking.
    let Some(v) = captured_pes5() else {
        return;
    };
    let answered: Vec<&String> = v
        .as_object()
        .expect("object")
        .iter()
        .filter(|(_, case)| !case["packets"].as_array().expect("packets").is_empty())
        .map(|(name, _)| name)
        .collect();
    assert_eq!(answered, vec!["heartbeat"], "{answered:?}");
}

#[test]
fn we_answer_where_the_recorded_session_drops_the_connection() {
    // A deliberate divergence, and the seam rule's whole point. The captured
    // server throws on an unauthenticated challenge and closes the socket; a
    // client sees a dropped connection with no explanation. We refuse it on
    // the packet the request is answered on.
    use pes_era_fixedbinary::profile_pes5::{CHALLENGE_REFUSED_BODY, CHALLENGE_REPLY};
    use pes_world::command::{Operation, Reject};

    let Some(challenge) = captured("challenge") else {
        return;
    };
    assert!(challenge.is_empty(), "the recorded session answers nothing");
    let msg = Message::Rejected {
        operation: Operation::Challenge,
        reason: Reject::NotInLobby,
    };
    assert_eq!(
        render(&Pes5Profile::new(), &msg),
        vec![(CHALLENGE_REPLY, CHALLENGE_REFUSED_BODY.to_vec())]
    );
}

/// PES5 drives its match on three ids PES6 moved elsewhere: match length,
/// goals and exit. Each is a request PES6 answers on a different packet, so
/// serving them is the PES5 profile's job alone.
#[test]
fn pes5_parses_the_three_match_ids_pes6_moved() {
    use pes_era_fixedbinary::profile_pes5::{GOAL_SCORED, MATCH_EXIT, MATCH_TIME_SET};
    use pes_world::model::Side;
    use pes_world::Command;

    let five = Pes5Profile::new();
    let conn = CONN;

    // The wire counts fifths of an hour, so 4 is twenty minutes.
    assert_eq!(
        command_of(parse_as(&five, MATCH_TIME_SET, &[4])),
        Some(Command::SetMatchTime { conn, minutes: 20 }),
    );

    // Zero is home; only zero was observed, so anything else is away.
    assert_eq!(
        command_of(parse_as(&five, GOAL_SCORED, &[0])),
        Some(Command::ReportGoal {
            conn,
            side: Side::Home
        }),
    );
    assert_eq!(
        command_of(parse_as(&five, GOAL_SCORED, &[1])),
        Some(Command::ReportGoal {
            conn,
            side: Side::Away
        }),
    );

    // The second byte is not a disconnect flag: both clients send 1 and then
    // 0 at a normal full time (observed).
    for body in [[0, 2], [1, 1], [0, 0]] {
        assert_eq!(
            command_of(parse_as(&five, MATCH_EXIT, &body)),
            Some(Command::ReportMatchExit {
                conn,
                abnormal: false
            }),
        );
    }
}

/// `0x3087` opens the client's settings-blob upload (READ, `0x83e330`: an i32
/// and a u32, then `0x3088` chunks and an empty `0x3089`). It is answered with
/// nothing, as at login, and records no match: a PES5 match is recorded by
/// its last `0x4370`.
#[test]
fn pes5_0x3087_starts_a_settings_upload_and_records_nothing() {
    let five = Pes5Profile::new();
    let header = Packet {
        id: 0x3087,
        count: 1,
        body: vec![0, 0, 0, 0, 0, 0, 5, 0],
    };
    let mut out = PacketBuf::new();
    assert!(
        five.handle_directly(&header, &mut out),
        "answered from the fixed table"
    );
    assert_eq!(out.iter().count(), 0, "with nothing");
    assert_eq!(
        five.side_effect(CONN, &header),
        None,
        "and no match is concluded on it"
    );

    let chunk = Packet {
        id: 0x3088,
        count: 1,
        body: vec![0x3f; 0x40],
    };
    assert!(matches!(
        command_of(five.parse(CONN, &chunk)),
        Some(Command::UploadSettings { .. })
    ));
}

/// PES6 must not pick these up. It sets match length inside its game-settings
/// packet, reports goals on `0x4375` and leaves on `0x4383`, so a PES6 client
/// sending them is asking for something this dialect does not have.
///
/// A captured PES6 server serves them to PES6 clients regardless, because its
/// PES6 handling inherits from its PES5 handling without overriding them. This
/// test is the decision not to copy that: the unhandled seam gives a named
/// refusal and a log line, which beats answering with the other dialect's
/// meaning.
#[test]
fn pes6_does_not_claim_the_pes5_match_ids() {
    use pes_era_fixedbinary::profile_pes5::{GOAL_SCORED, MATCH_EXIT, MATCH_TIME_SET};
    let six = Pes6Profile::new();
    for id in [MATCH_TIME_SET, GOAL_SCORED, MATCH_EXIT] {
        assert_eq!(
            command_of(parse_as(&six, id, &[0, 0])),
            None,
            "{id:#06x} is not PES6's",
        );
    }
}

/// Each acknowledgement is the four-byte success this service uses everywhere,
/// on the id observed on the wire.
#[test]
fn the_three_match_acknowledgements_are_on_the_ids_observed_on_the_wire() {
    use pes_era_fixedbinary::profile_pes5::{
        GOAL_SCORED_REPLY, MATCH_EXIT_REPLY, MATCH_TIME_SET_REPLY,
    };
    use pes_world::command::Message;

    let five = Pes5Profile::new();
    for (message, id) in [
        (Message::MatchTimeSet { minutes: 20 }, MATCH_TIME_SET_REPLY),
        (Message::GoalRecorded, GOAL_SCORED_REPLY),
        (
            Message::MatchExited {
                participants: vec![],
                lines: vec![],
            },
            MATCH_EXIT_REPLY,
        ),
    ] {
        let out = render(&five, &message);
        assert_eq!(out.len(), 1, "one packet for {id:#06x}");
        assert_eq!(out[0].0, id);
        assert_eq!(out[0].1, vec![0u8; 4], "four-byte success");
    }
}

/// Two packets per toggle, not one. The room is told who is playing, and the
/// player who asked is told what happened to their own request.
///
/// Found by asking what a second, independently written PES6 server does with
/// `0x4364` and `0x4370`. Both are ids this server should be **sending**, and it
/// was sending only the broadcasts, so a PES6 client toggling participation or
/// readiness waited on a packet that never came. Two independently captured
/// servers agree on the pair, which is two independent sources.
#[test]
fn a_toggle_is_answered_to_the_room_and_to_the_player_who_asked() {
    use pes_era_fixedbinary::ids;
    use pes_world::ids::ProfileId;

    let six = Pes6Profile::new();

    // Status, what was asked for, then the participant slot the player now
    // has, which for the first participant is zero.
    let ack = render(
        &six,
        &Message::ParticipationAcknowledged {
            requested: true,
            effective: true,
            slot: Some(0),
        },
    );
    assert_eq!(ack.len(), 1);
    assert_eq!(ack[0].0, ids::PARTICIPATE_TOGGLE_REPLY);
    assert_eq!(ack[0].1, vec![0, 0, 0, 0, 1, 0], "status, asked for, slot");

    // A player who is not taking part afterwards has no slot, `ff`.
    let refused = render(
        &six,
        &Message::ParticipationAcknowledged {
            requested: true,
            effective: false,
            slot: None,
        },
    );
    assert_eq!(refused[0].1, vec![0, 0, 0, 0, 1, 0xff]);

    let ready = render(&six, &Message::ReadyAcknowledged);
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].0, ids::READY_TOGGLE_REPLY);
    assert_eq!(ready[0].1, vec![0u8; 4]);

    // And the broadcasts are still on their own ids, which is the whole point of
    // there being two packets.
    let broadcast = render(
        &six,
        &Message::ReadyChanged {
            profile: ProfileId(1),
            ready: true,
            code: 1,
        },
    );
    assert_eq!(broadcast[0].0, 0x4371, "the room's copy is a different id");
}

#[test]
fn pes5_stores_a_favourite_team_and_answers_on_0x4112() {
    use pes_world::command::{Message, Operation};
    use pes_world::Command;
    assert_eq!(
        command_of(parse_as(&Pes5Profile::new(), 0x4110, &[0, 7])),
        Some(Command::SetFavouriteTeam {
            conn: CONN,
            team: 7
        }),
    );
    let mut out = pes_runtime::PacketBuf::new();
    Pes5Profile::new().render(
        &Message::Accepted {
            operation: Operation::SetFavouriteTeam,
        },
        &mut out,
    );
    let sent: Vec<(u16, Vec<u8>)> = out.iter().map(|(i, b)| (i, b.to_vec())).collect();
    assert_eq!(sent, vec![(0x4112, vec![0, 0, 0, 0])]);
}
