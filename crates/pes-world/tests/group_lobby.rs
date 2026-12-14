//! A group acts as a lobby for its members' rooms.

use pes_world::command::{Effect, Event, MatchEndReason, MatchReport, Message, Operation, Reject};
use pes_world::ids::{ConnId, GroupId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Participation, Period, Profile, RelayPolicy, RoomDetail};
use pes_world::{Command, LobbyConfig, Outcome, World};

const TITLE: pes_proto::Title = pes_proto::Title::Pes2011;

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Lobby".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: TITLE,
    }])
}

fn player(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n));
    w.apply(Command::Connected { conn, title: TITLE });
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
            Name::new(format!("p{n}")),
        )],
    });
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    conn
}

fn sent(outcome: &Outcome, target: ConnId) -> Vec<Message> {
    outcome
        .effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send { conn, message } if *conn == target => Some(message.clone()),
            _ => None,
        })
        .collect()
}

fn found(w: &mut World, leader: ConnId, name: &str) -> GroupId {
    let out = w.apply(Command::CreateGroup {
        conn: leader,
        name: name.into(),
    });
    match sent(&out, leader).first() {
        Some(Message::GroupCreated { group }) => *group,
        other => panic!("expected a group, got {other:?}"),
    }
}

fn recruit(w: &mut World, leader: ConnId, member: ConnId, profile: i32) {
    w.apply(Command::InviteToGroup {
        conn: leader,
        profile: ProfileId(profile),
    });
    w.apply(Command::RespondToGroupInvite {
        conn: member,
        accept: true,
    });
}

fn rooms(w: &mut World, conn: ConnId) -> Result<Vec<RoomDetail>, Reject> {
    let out = w.apply(Command::ListRooms { conn });
    match sent(&out, conn).last() {
        Some(Message::RoomList(rooms)) => Ok(rooms.clone()),
        Some(Message::Rejected { reason, .. }) => Err(*reason),
        other => panic!("expected a room list, got {other:?}"),
    }
}

fn open_room(w: &mut World, conn: ConnId) {
    let out = w.apply(Command::CreateRoom {
        conn,
        name: "match".into(),
        password: None,
        capacity: None,
    });
    assert!(
        sent(&out, conn)
            .iter()
            .any(|m| matches!(m, Message::RoomJoined { .. })),
        "{:?}",
        sent(&out, conn)
    );
}

fn enter(w: &mut World, conn: ConnId, group: GroupId) -> Outcome {
    w.apply(Command::EnterGroupLobby { conn, group })
}

#[test]
fn a_member_sees_the_rooms_another_member_opens() {
    let mut w = world();
    let (a, b) = (player(&mut w, 1), player(&mut w, 2));
    let group = found(&mut w, a, "Elevens");
    recruit(&mut w, a, b, 2);

    assert_eq!(rooms(&mut w, a), Err(Reject::NotInLobby));
    let out = enter(&mut w, a, group);
    assert_eq!(
        sent(&out, a),
        vec![Message::Accepted {
            operation: Operation::EnterGroupLobby
        }]
    );
    enter(&mut w, b, group);
    assert_eq!(rooms(&mut w, b).unwrap().len(), 0);

    open_room(&mut w, a);
    let listed = rooms(&mut w, b).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "match");

    let joined = w.apply(Command::JoinRoom {
        conn: b,
        room: listed[0].id,
        password: None,
    });
    assert!(sent(&joined, b)
        .iter()
        .any(|m| matches!(m, Message::RoomJoined { .. })));
}

#[test]
fn a_non_member_is_refused() {
    let mut w = world();
    let (a, outsider) = (player(&mut w, 1), player(&mut w, 2));
    let group = found(&mut w, a, "Elevens");
    let out = enter(&mut w, outsider, group);
    assert_eq!(
        sent(&out, outsider),
        vec![Message::Rejected {
            operation: Operation::EnterGroupLobby,
            reason: Reject::NotInGroup
        }]
    );
    assert_eq!(rooms(&mut w, outsider), Err(Reject::NotInLobby));

    let out = enter(&mut w, a, GroupId(999));
    assert_eq!(
        sent(&out, a),
        vec![Message::Rejected {
            operation: Operation::EnterGroupLobby,
            reason: Reject::NoSuchGroup
        }]
    );
}

#[test]
fn a_member_of_another_group_does_not_see_the_rooms() {
    let mut w = world();
    let (a, c) = (player(&mut w, 1), player(&mut w, 3));
    let elevens = found(&mut w, a, "Elevens");
    let others = found(&mut w, c, "Others");
    enter(&mut w, a, elevens);
    enter(&mut w, c, others);
    open_room(&mut w, a);
    assert_eq!(rooms(&mut w, c).unwrap().len(), 0);

    // Nor can it walk into the other group's lobby by id, and the operator's
    // board does not list either.
    let board: Vec<LobbyId> = w.lobby_board().iter().map(|l| l.id).collect();
    assert_eq!(board, vec![LobbyId(1)]);
    let out = w.apply(Command::EnterLobby {
        conn: c,
        lobby: LobbyId(0x8000),
    });
    assert!(sent(&out, c).iter().any(|m| matches!(
        m,
        Message::Rejected {
            reason: Reject::NotInGroup,
            ..
        }
    )));
}

#[test]
fn group_lobbies_stay_out_of_the_block_list_and_vanish_when_unused() {
    let mut w = world();
    let (a, b) = (player(&mut w, 1), player(&mut w, 2));
    let group = found(&mut w, a, "Elevens");
    enter(&mut w, a, group);

    let out = w.apply(Command::ListLobbies { conn: b });
    match sent(&out, b).last() {
        Some(Message::LobbyList(list)) => assert_eq!(list.len(), 1),
        other => panic!("{other:?}"),
    }

    let out = w.apply(Command::LeaveGroupLobby { conn: a });
    assert_eq!(
        sent(&out, a),
        vec![Message::Accepted {
            operation: Operation::LeaveGroupLobby
        }]
    );
    assert_eq!(rooms(&mut w, a), Err(Reject::NotInLobby));
    enter(&mut w, a, group);
    assert_eq!(rooms(&mut w, a).unwrap().len(), 0);
}

/// Both players in `host`'s room (the guest joins it), then a match played
/// and ended normally. Returns the events of the ending report.
fn play_match(w: &mut World, host: ConnId, guest: ConnId, ids: (i32, i32)) -> Vec<Event> {
    open_room(w, host);
    let room = rooms(w, host).unwrap()[0].id;
    w.apply(Command::JoinRoom {
        conn: guest,
        room,
        password: None,
    });
    for conn in [host, guest] {
        w.apply(Command::SetParticipation {
            conn,
            participation: Participation::Playing,
        });
    }
    let mut report = |report| {
        w.apply(Command::ReportMatch {
            conn: host,
            report,
            at: 1_790_000_000,
        })
    };
    report(MatchReport::Sides {
        home: Some(ProfileId(ids.0)),
        away: Some(ProfileId(ids.1)),
        extras: Vec::new(),
    });
    report(MatchReport::Period(Period::FirstHalf));
    report(MatchReport::Ended {
        reason: MatchEndReason::Normal,
    })
    .events
}

#[test]
fn a_match_finished_in_a_group_lobby_counts_for_the_group() {
    let mut w = world();
    let (a, b) = (player(&mut w, 1), player(&mut w, 2));
    let group = found(&mut w, a, "Elevens");
    recruit(&mut w, a, b, 2);
    enter(&mut w, a, group);
    enter(&mut w, b, group);
    let events = play_match(&mut w, a, b, (1, 2));
    assert!(events
        .iter()
        .any(|e| matches!(e, Event::GroupMatchCounted { group: g, matches: 1 } if *g == group)));
    assert_eq!(w.groups_mut().get(group).unwrap().matches, 1);
}

#[test]
fn a_match_finished_in_an_ordinary_lobby_counts_for_no_group() {
    let mut w = world();
    let (a, b) = (player(&mut w, 1), player(&mut w, 2));
    let group = found(&mut w, a, "Elevens");
    recruit(&mut w, a, b, 2);
    for conn in [a, b] {
        w.apply(Command::JoinLobby {
            conn,
            lobby: LobbyId(1),
        });
    }
    let events = play_match(&mut w, a, b, (1, 2));
    assert!(events
        .iter()
        .any(|e| matches!(e, Event::MatchCompleted { .. })));
    assert!(!events
        .iter()
        .any(|e| matches!(e, Event::GroupMatchCounted { .. })));
    assert_eq!(w.groups_mut().get(group).unwrap().matches, 0);
}
