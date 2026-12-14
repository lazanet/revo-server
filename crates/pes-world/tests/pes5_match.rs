//! A PES5 match from team pick to its record: the owner is home, `0x4360`
//! from both players starts it, goals (`0x4368`) count, and `0x4370` says how
//! each left, the last of which records it. `0x3087` is the client's
//! settings-blob upload (READ, `0x83e330`) and records nothing.

use pes_world::command::{Effect, Event, Message, ReadyState};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy, Side};
use pes_world::{Command, LobbyConfig, Outcome, World};

fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes5,
    });
    w.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(n),
            display_name: Name::new(format!("u{n}")),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(
            ProfileId(n as i32),
            UserId(n),
            Name::new(format!("p{n}")),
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

fn room() -> (World, ConnId, ConnId) {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes5,
    }]);
    let (owner, guest) = (seated(&mut w, 1), seated(&mut w, 2));
    w.apply(Command::CreateRoom {
        conn: owner,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: guest,
        room: RoomId(1),
        password: None,
    });
    (w, owner, guest)
}

fn starts(out: &Outcome) -> bool {
    out.effects.iter().any(|e| {
        matches!(
            e,
            Effect::Broadcast {
                message: Message::MatchStarting { .. },
                ..
            }
        )
    })
}

fn completed(out: &Outcome) -> Option<(ProfileId, ProfileId, (u8, u8))> {
    out.events.iter().find_map(|e| match e {
        Event::MatchCompleted {
            home, away, score, ..
        } => Some((*home, *away, *score)),
        _ => None,
    })
}

#[test]
fn a_pes5_match_starts_on_two_readies_and_is_recorded_on_the_last_exit() {
    let (mut w, owner, guest) = room();
    w.apply(Command::SelectTeam {
        conn: owner,
        team: 10,
    });
    w.apply(Command::SelectTeam {
        conn: guest,
        team: 20,
    });

    let one = w.apply(Command::SetReady {
        conn: guest,
        state: ReadyState::from_code(1),
    });
    assert!(!starts(&one), "one ready starts nothing");
    let heard = one.effects.iter().any(|e| matches!(e, Effect::Broadcast { conns, message: Message::ReadyChanged { .. } } if conns.contains(&guest)));
    assert!(!heard, "the sender is not told its own ready");
    let both = w.apply(Command::SetReady {
        conn: owner,
        state: ReadyState::from_code(1),
    });
    assert!(starts(&both), "two readies start the match");

    let goal = w.apply(Command::ReportGoal {
        conn: guest,
        side: Side::Away,
    });
    assert!(goal.effects.iter().any(|e| matches!(
        e,
        Effect::Send {
            message: Message::GoalRecorded,
            ..
        }
    )));

    let first = w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: false,
    });
    assert_eq!(
        completed(&first),
        None,
        "one exit is not the end of the match"
    );
    let last = w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: false,
    });
    assert_eq!(
        completed(&last),
        Some((ProfileId(1), ProfileId(2), (0, 1))),
        "the owner at home, the goal counted"
    );
    assert_eq!(
        completed(&w.apply(Command::ReportMatchExit {
            conn: guest,
            abnormal: false
        })),
        None,
        "recorded once"
    );
    assert_eq!(
        completed(&w.apply(Command::ConcludeMatch { conn: owner })),
        None,
        "and nothing is left to conclude"
    );
}

#[test]
fn a_match_both_players_left_abnormally_is_not_recorded() {
    let (mut w, owner, guest) = room();
    w.apply(Command::SetReady {
        conn: guest,
        state: ReadyState::from_code(1),
    });
    w.apply(Command::SetReady {
        conn: owner,
        state: ReadyState::from_code(1),
    });
    w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: true,
    });
    assert_eq!(
        completed(&w.apply(Command::ReportMatchExit {
            conn: guest,
            abnormal: true
        })),
        None
    );
    assert_eq!(
        completed(&w.apply(Command::ConcludeMatch { conn: owner })),
        None
    );
}

#[test]
fn one_abnormal_exit_still_records_the_score() {
    let (mut w, owner, guest) = room();
    w.apply(Command::SetReady {
        conn: guest,
        state: ReadyState::from_code(1),
    });
    w.apply(Command::SetReady {
        conn: owner,
        state: ReadyState::from_code(1),
    });
    w.apply(Command::ReportGoal {
        conn: owner,
        side: Side::Home,
    });
    w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: true,
    });
    let last = w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: false,
    });
    assert_eq!(completed(&last), Some((ProfileId(1), ProfileId(2), (1, 0))));
}

#[test]
fn concluding_with_no_match_running_does_nothing() {
    let (mut w, owner, guest) = room();
    let out = w.apply(Command::ConcludeMatch { conn: owner });
    assert!(out.effects.is_empty() && out.events.is_empty());
    // An exit report outside a match is answered and records nothing.
    let out = w.apply(Command::ReportMatchExit {
        conn: owner,
        abnormal: false,
    });
    assert_eq!(completed(&out), None);
    let out = w.apply(Command::ReportMatchExit {
        conn: guest,
        abnormal: false,
    });
    assert_eq!(completed(&out), None);
    assert!(out.effects.iter().all(|e| matches!(
        e,
        Effect::Send {
            message: Message::MatchExited { .. },
            ..
        }
    )));
}
