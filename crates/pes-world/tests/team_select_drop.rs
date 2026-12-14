//! A player who drops during team select must not leave the other members'
//! room pointing at a room that no longer exists, and the room lists and
//! status pushes must agree with what the room is.

use pes_proto::Title;
use pes_world::command::{Effect, Message};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{
    Account, MatchPhase, Name, Participation, Profile, QuickMatchCriteria, RelayPolicy,
};
use pes_world::{Command, LobbyConfig, Outcome, World};

const TITLE: Title = Title::Pes2021;

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: TITLE,
    }])
}

fn seated(w: &mut World, n: u32) -> ConnId {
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
    w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

fn listed(w: &mut World, conn: ConnId) -> Vec<RoomId> {
    w.apply(Command::ListRooms { conn })
        .effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::RoomList(rooms),
                ..
            } => Some(rooms.iter().map(|r| r.id).collect()),
            _ => None,
        })
        .expect("a room list")
}

/// The room updates a connection was sent.
fn updates(out: &Outcome, conn: ConnId) -> Vec<pes_world::model::RoomDetail> {
    out.effects
        .iter()
        .filter_map(|e| match e {
            Effect::Broadcast {
                conns,
                message: Message::RoomUpdated(d),
            } if conns.contains(&conn) => Some(d.clone()),
            Effect::Send {
                conn: c,
                message: Message::RoomUpdated(d),
            } if *c == conn => Some(d.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_room_match_dropped_in_team_select_leaves_a_waiting_room() {
    let mut w = world();
    let (a, b, watcher) = (seated(&mut w, 1), seated(&mut w, 2), seated(&mut w, 3));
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
    w.apply(Command::BeginRoomMatch { conn: a });
    assert!(
        listed(&mut w, watcher).is_empty(),
        "a room in team select is hidden from the list"
    );

    let out = w.apply(Command::Disconnected { conn: b });

    assert_eq!(listed(&mut w, watcher), vec![RoomId(1)], "waiting again");
    let to_watcher = updates(&out, watcher);
    let last = to_watcher.last().expect("the lobby is told");
    assert_eq!(last.id, RoomId(1));
    assert!(
        !last.occupants.is_empty(),
        "the room is not announced closed"
    );
    assert_eq!(last.match_state.phase, MatchPhase::Idle);
    assert!(
        w.apply(Command::ListRooms { conn: a }).effects.iter().any(
            |e| matches!(e, Effect::Send { message: Message::RoomList(r), .. } if r.len() == 1)
        ),
        "the survivor still has its room"
    );
}

#[test]
fn a_pairing_dropped_in_team_select_tells_the_other_player_and_lists_nothing() {
    let mut w = world();
    let (a, b, watcher) = (seated(&mut w, 1), seated(&mut w, 2), seated(&mut w, 3));
    let criteria = QuickMatchCriteria {
        minutes: 10,
        ..Default::default()
    };
    w.apply(Command::QuickMatch { conn: a, criteria });
    w.apply(Command::QuickMatch { conn: b, criteria });
    assert!(listed(&mut w, watcher).is_empty());
    w.apply(Command::ReportQuickMatch {
        conn: a,
        report: pes_world::command::QuickMatchReport::TeamSelected { team: 0 },
    });

    let out = w.apply(Command::Disconnected { conn: b });

    assert!(out.effects.iter().any(|e| matches!(
        e,
        Effect::Broadcast { conns, message: Message::QuickMatchOpponentLeft } if conns.contains(&a)
    )));
    assert!(
        listed(&mut w, watcher).is_empty(),
        "the survivor's search room stays hidden"
    );
    w.apply(Command::CancelQuickMatch { conn: a });
    assert!(
        listed(&mut w, watcher).is_empty(),
        "and is gone once it stops searching"
    );
}

/// A client that listed the room while it waited is told it is gone when the
/// match opens, and gets it back when the room waits again, so its list
/// agrees with `ListRooms` throughout.
#[test]
fn pushes_unlist_a_room_for_the_length_of_its_match_setup() {
    let mut w = world();
    let (a, b, watcher) = (seated(&mut w, 1), seated(&mut w, 2), seated(&mut w, 3));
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
    let out = w.apply(Command::BeginRoomMatch { conn: a });

    let to_watcher = updates(&out, watcher);
    assert!(
        to_watcher.iter().all(|d| d.occupants.is_empty()),
        "an outsider is only ever told the room is gone: {to_watcher:?}"
    );
    let to_member = updates(&out, b);
    assert!(
        to_member.iter().all(|d| !d.occupants.is_empty()),
        "a member keeps the room's real state"
    );
    assert!(!to_member.is_empty());

    let out = w.apply(Command::Disconnected { conn: b });
    let back = updates(&out, watcher);
    assert!(back.last().is_some_and(|d| !d.occupants.is_empty()));
}

#[test]
fn a_room_with_a_match_under_way_is_still_listed_to_its_own_members() {
    let mut w = world();
    let (a, b, watcher) = (seated(&mut w, 1), seated(&mut w, 2), seated(&mut w, 3));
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
    w.apply(Command::BeginRoomMatch { conn: a });
    assert!(listed(&mut w, watcher).is_empty(), "closed to joiners");
    assert_eq!(listed(&mut w, a), vec![RoomId(1)]);
    assert_eq!(listed(&mut w, b), vec![RoomId(1)]);
}
