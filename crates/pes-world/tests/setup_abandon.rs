//! A match setup that loses a player tells the player who stayed.
//!
//! READ, from the PES6 client: a room match's `0x437e` and a quick match's
//! server `0x60c0` reach the same handler (`0xa5883d`), which on the pre-match
//! screens answers with a lag-out and leaves the setup. Without the push the
//! player who stayed waits at "Kit selection" for good (observed for the quick
//! match, 2026-10-04). The quick match's leave requests, `0x60c2` and `0x60f0`,
//! are the other half: they end the sender's side of the setup.

use pes_world::command::{Effect, Message, QuickMatchReport};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Participation, Profile, QuickMatchCriteria, RelayPolicy};
use pes_world::{Command, LobbyConfig, Outcome, World};

fn world(title: pes_proto::Title) -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "England".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title,
    }])
}

fn seated(w: &mut World, title: pes_proto::Title, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n));
    w.apply(Command::Connected { conn, title });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n),
            display_name: Name::new(format!("user{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(
            ProfileId(n as i32),
            UserId(n),
            Name::new(format!("player{n}")),
        )],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

fn told(out: &Outcome, conn: ConnId, wanted: fn(&Message) -> bool) -> bool {
    out.effects.iter().any(|e| match e {
        Effect::Broadcast { conns, message } => conns.contains(&conn) && wanted(message),
        Effect::Send { conn: c, message } => *c == conn && wanted(message),
        _ => false,
    })
}

fn room_in_setup(title: pes_proto::Title) -> (World, ConnId, ConnId) {
    let mut w = world(title);
    let (a, b) = (seated(&mut w, title, 1), seated(&mut w, title, 2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    for c in [a, b] {
        w.apply(Command::SetParticipation {
            conn: c,
            participation: Participation::Playing,
        });
    }
    w.apply(Command::StartMatch { conn: a });
    (w, a, b)
}

#[test]
fn a_fixed_binary_room_setup_that_loses_a_player_tells_the_one_who_stayed() {
    let (mut w, a, b) = room_in_setup(pes_proto::Title::Pes6);

    let out = w.apply(Command::Disconnected { conn: b });

    assert!(
        told(&out, a, |m| matches!(m, Message::RoomSetupAbandoned)),
        "the survivor is told: {:?}",
        out.effects
    );
    assert!(
        !told(&out, b, |m| matches!(m, Message::RoomSetupAbandoned)),
        "the leaver is not"
    );
}

#[test]
fn a_room_that_is_not_setting_up_sends_no_such_push() {
    let mut w = world(pes_proto::Title::Pes6);
    let (a, b) = (
        seated(&mut w, pes_proto::Title::Pes6, 1),
        seated(&mut w, pes_proto::Title::Pes6, 2),
    );
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });

    let out = w.apply(Command::Disconnected { conn: b });

    assert!(!told(&out, a, |m| matches!(m, Message::RoomSetupAbandoned)));
}

#[test]
fn a_key_value_room_is_not_sent_the_fixed_binary_push() {
    let (mut w, a, b) = room_in_setup(pes_proto::Title::Pes2021);

    let out = w.apply(Command::Disconnected { conn: b });

    assert!(!told(&out, a, |m| matches!(m, Message::RoomSetupAbandoned)));
}

fn paired(w: &mut World) -> (ConnId, ConnId) {
    let criteria = QuickMatchCriteria {
        minutes: 5,
        ..Default::default()
    };
    let (a, b) = (
        seated(w, pes_proto::Title::Pes6, 3),
        seated(w, pes_proto::Title::Pes6, 4),
    );
    w.apply(Command::QuickMatch { conn: a, criteria });
    w.apply(Command::QuickMatch { conn: b, criteria });
    (a, b)
}

fn report(w: &mut World, conn: ConnId, report: QuickMatchReport) -> Outcome {
    w.apply(Command::ReportQuickMatch { conn, report })
}

#[test]
fn leaving_a_quick_match_in_its_setup_releases_the_seat_and_tells_the_other() {
    let mut w = world(pes_proto::Title::Pes6);
    let (a, b) = paired(&mut w);
    report(&mut w, a, QuickMatchReport::TeamSelected { team: 0 });

    let out = report(&mut w, b, QuickMatchReport::Exit);

    assert!(told(&out, b, |m| matches!(
        m,
        Message::QuickMatchReported(QuickMatchReport::Exit)
    )));
    assert!(
        told(&out, a, |m| matches!(m, Message::QuickMatchOpponentLeft)),
        "the player who stayed is told: {:?}",
        out.effects
    );
    // The seat is gone, so a second exit changes nothing and tells nobody.
    let again = report(&mut w, b, QuickMatchReport::Exit);
    assert!(!told(&again, a, |m| matches!(
        m,
        Message::QuickMatchOpponentLeft
    )));
}

#[test]
fn leaving_the_setup_after_being_told_does_not_tell_the_first_leaver_twice() {
    let mut w = world(pes_proto::Title::Pes6);
    let (a, b) = paired(&mut w);
    report(&mut w, a, QuickMatchReport::TeamSelected { team: 0 });
    // `b` drops out of the setup; `a` is told and answers with `0x60c2`.
    let out = w.apply(Command::Disconnected { conn: b });
    assert!(told(&out, a, |m| matches!(
        m,
        Message::QuickMatchOpponentLeft
    )));

    let answer = report(&mut w, a, QuickMatchReport::SetupLeft);

    assert!(told(&answer, a, |m| matches!(
        m,
        Message::QuickMatchReported(QuickMatchReport::SetupLeft)
    )));
    assert!(
        answer.events.is_empty(),
        "no match was played, so none is ended: {:?}",
        answer.events
    );
}

#[test]
fn a_setup_left_report_before_any_other_report_opens_no_match() {
    let mut w = world(pes_proto::Title::Pes6);
    let (a, _b) = paired(&mut w);

    let out = report(&mut w, a, QuickMatchReport::SetupLeft);

    assert!(out.events.is_empty(), "{:?}", out.events);
}
