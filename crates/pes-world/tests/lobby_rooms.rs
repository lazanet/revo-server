//! Lobby moves, room chat, guests and kicks: the room operations the later
//! key-value titles use and the earlier ones did not need.

use pes_world::command::{ChatAudience, Effect, Event, Message, Operation, Reject};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Profile, QuickMatchCriteria, RelayPolicy};
use pes_world::{Command, LobbyConfig, Outcome, World};

fn world() -> World {
    World::new((1..=2).map(|i| LobbyConfig {
        id: LobbyId(i),
        name: format!("Lobby {i}"),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes2021,
    }))
}

/// Logged in with a profile selected, in no lobby.
fn player(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n));
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes2021,
    });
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

fn messages_to(outcome: &Outcome, target: ConnId) -> Vec<Message> {
    outcome
        .effects
        .iter()
        .flat_map(|e| match e {
            Effect::Send { conn, message } if *conn == target => vec![message.clone()],
            Effect::Broadcast { conns, message } if conns.contains(&target) => {
                vec![message.clone()]
            }
            _ => vec![],
        })
        .collect()
}

/// Three players in lobby 1; the first owns room 1 and the second is in it.
fn room_of_two() -> (World, ConnId, ConnId, ConnId) {
    let mut w = world();
    let (a, b, c) = (player(&mut w, 1), player(&mut w, 2), player(&mut w, 3));
    for conn in [a, b, c] {
        w.apply(Command::EnterLobby {
            conn,
            lobby: LobbyId(1),
        });
    }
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
    (w, a, b, c)
}

/// A quick match search seats a player in a lobby by itself; opening the lobby
/// screen afterwards must still work.
#[test]
fn entering_a_lobby_moves_a_player_a_search_placed_elsewhere() {
    let mut w = world();
    let a = player(&mut w, 1);
    let criteria = QuickMatchCriteria {
        minutes: 10,
        similar_rating: false,
        chat: true,
        mode: 0,
        unranked: false,
    };
    w.apply(Command::QuickMatch { conn: a, criteria });
    w.apply(Command::CancelQuickMatch { conn: a });

    let refused = w.apply(Command::JoinLobby {
        conn: a,
        lobby: LobbyId(2),
    });
    assert!(matches!(
        messages_to(&refused, a).as_slice(),
        [Message::Rejected {
            reason: Reject::AlreadyInLobby,
            ..
        }]
    ));

    let moved = w.apply(Command::EnterLobby {
        conn: a,
        lobby: LobbyId(2),
    });
    assert!(
        matches!(
            messages_to(&moved, a).as_slice(),
            [Message::LobbyJoined {
                lobby: LobbyId(2),
                ..
            }]
        ),
        "{:?}",
        moved.effects
    );
    let again = w.apply(Command::EnterLobby {
        conn: a,
        lobby: LobbyId(2),
    });
    assert!(matches!(
        messages_to(&again, a).as_slice(),
        [Message::LobbyJoined {
            lobby: LobbyId(2),
            ..
        }]
    ));
}

#[test]
fn a_move_to_a_lobby_that_does_not_exist_leaves_the_player_where_it_was() {
    let mut w = world();
    let (a, b) = (player(&mut w, 1), player(&mut w, 2));
    w.apply(Command::EnterLobby {
        conn: a,
        lobby: LobbyId(1),
    });
    w.apply(Command::EnterLobby {
        conn: b,
        lobby: LobbyId(1),
    });
    let out = w.apply(Command::EnterLobby {
        conn: a,
        lobby: LobbyId(9),
    });
    assert!(matches!(
        messages_to(&out, a).as_slice(),
        [Message::Rejected {
            reason: Reject::NoSuchLobby,
            ..
        }]
    ));
    assert!(messages_to(&out, b).is_empty(), "nobody saw player 1 leave");
}

#[test]
fn room_chat_reaches_the_room_and_not_the_lobby() {
    let (mut w, a, b, c) = room_of_two();
    let out = w.apply(Command::RoomChat {
        conn: b,
        text: "hi".into(),
        audience: ChatAudience::Everyone,
    });
    for conn in [a, b] {
        assert!(
            matches!(messages_to(&out, conn).as_slice(), [Message::ChatPosted(m)] if m.text == "hi" && m.from == ProfileId(2)),
            "{conn:?}: {:?}",
            out.effects
        );
    }
    assert!(
        messages_to(&out, c).is_empty(),
        "player 3 is in the lobby, not the room"
    );
    // The line is posted, and kept in the chat log as room chat.
    assert_eq!(
        out.events[0],
        Event::ChatPosted {
            lobby: LobbyId(1),
            from: ProfileId(2),
            text: "hi".into()
        }
    );
    assert!(
        matches!(
            out.events[1..],
            [Event::ChatLogged {
                scope: pes_world::command::ChatScope::Room,
                ..
            }]
        ),
        "{:?}",
        out.events
    );
}

#[test]
fn room_chat_can_be_kept_from_a_player_and_always_reaches_its_sender() {
    let (mut w, a, b, _) = room_of_two();
    let out = w.apply(Command::RoomChat {
        conn: a,
        text: "x".into(),
        audience: ChatAudience::Except(vec![ProfileId(2)]),
    });
    assert!(messages_to(&out, b).is_empty());
    assert_eq!(messages_to(&out, a).len(), 1);
    let only = w.apply(Command::RoomChat {
        conn: a,
        text: "y".into(),
        audience: ChatAudience::Only(vec![]),
    });
    assert!(messages_to(&only, b).is_empty());
    assert_eq!(
        messages_to(&only, a).len(),
        1,
        "the sender hears its own line"
    );
}

#[test]
fn room_chat_outside_a_room_is_refused() {
    let (mut w, _, _, c) = room_of_two();
    let out = w.apply(Command::RoomChat {
        conn: c,
        text: "x".into(),
        audience: ChatAudience::Everyone,
    });
    assert!(matches!(
        messages_to(&out, c).as_slice(),
        [Message::Rejected {
            operation: Operation::Chat,
            reason: Reject::NotInRoom
        }]
    ));
}

#[test]
fn announcing_a_room_tells_the_lobby_outside_it() {
    let (mut w, a, b, c) = room_of_two();
    let out = w.apply(Command::AnnounceRoom { conn: b, at_ms: 0 });
    assert!(
        matches!(messages_to(&out, c).as_slice(), [Message::RoomUpdated(d)] if d.occupants.len() == 2)
    );
    assert!(messages_to(&out, a).is_empty() && messages_to(&out, b).is_empty());
    let nothing = w.apply(Command::AnnounceRoom { conn: c, at_ms: 0 });
    assert!(
        nothing.is_empty(),
        "a player in no room announces nothing and is refused nothing"
    );
}

#[test]
fn a_guest_is_acknowledged_and_the_room_is_sent_its_members_again() {
    let (mut w, a, b, _) = room_of_two();
    let out = w.apply(Command::SetGuest {
        conn: b,
        guest: Some("sofa".into()),
    });
    let to_b = messages_to(&out, b);
    assert_eq!(
        to_b[0],
        Message::GuestSet {
            profile: ProfileId(2),
            guest: Some(Name::new("sofa"))
        }
    );
    assert!(matches!(to_b[1], Message::PeerAddresses { .. }));
    assert!(matches!(
        messages_to(&out, a).as_slice(),
        [Message::PeerAddresses { .. }]
    ));
    let cleared = w.apply(Command::SetGuest {
        conn: b,
        guest: None,
    });
    assert_eq!(
        messages_to(&cleared, b)[0],
        Message::GuestSet {
            profile: ProfileId(2),
            guest: None
        }
    );
    let unnamed = w.apply(Command::SetGuest {
        conn: b,
        guest: Some(String::new()),
    });
    assert_eq!(
        messages_to(&unnamed, b)[0],
        Message::GuestSet {
            profile: ProfileId(2),
            guest: Some(Name::new(""))
        }
    );
}

#[test]
fn the_owner_kicks_a_member_out_and_both_are_told() {
    let (mut w, a, b, c) = room_of_two();
    let out = w.apply(Command::KickFromRoom {
        conn: a,
        profile: ProfileId(2),
    });
    let kicked = Message::KickedFromRoom {
        room: RoomId(1),
        profile: ProfileId(2),
        by: ProfileId(1),
    };
    let to_b = messages_to(&out, b);
    assert_eq!(to_b[0], kicked);
    assert!(to_b.contains(&Message::RoomLeft { room: RoomId(1) }));
    let to_a = messages_to(&out, a);
    assert_eq!(to_a[0], kicked);
    assert!(to_a.iter().any(|m| matches!(
        m,
        Message::RoomOccupantLeft {
            profile: ProfileId(2),
            ..
        }
    )));
    assert!(messages_to(&out, c)
        .iter()
        .any(|m| matches!(m, Message::RoomUpdated(d) if d.occupants.len() == 1)));

    // Out of the room: it can join again, and cannot be kicked twice.
    let again = w.apply(Command::KickFromRoom {
        conn: a,
        profile: ProfileId(2),
    });
    assert!(matches!(
        messages_to(&again, a).as_slice(),
        [Message::Rejected {
            reason: Reject::NotInRoom,
            ..
        }]
    ));
    let rejoin = w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    assert!(messages_to(&rejoin, b).contains(&Message::RoomJoined {
        room: RoomId(1),
        match_time: None
    }));
}

#[test]
fn a_refresh_sends_the_room_record_to_the_lobby_and_only_for_the_owner() {
    let (mut w, a, b, c) = room_of_two();
    let out = w.apply(Command::RefreshRoomRecord { conn: a });
    for heard_by in [b, c] {
        assert!(messages_to(&out, heard_by)
            .iter()
            .any(|m| matches!(m, Message::RoomUpdated(d) if d.occupants.len() == 2)));
    }
    let by_member = w.apply(Command::RefreshRoomRecord { conn: b });
    assert!(messages_to(&by_member, a).is_empty());
    assert!(messages_to(&by_member, c).is_empty());
}

#[test]
fn only_the_owner_kicks_and_not_itself() {
    let (mut w, a, b, _) = room_of_two();
    let out = w.apply(Command::KickFromRoom {
        conn: b,
        profile: ProfileId(1),
    });
    assert!(matches!(
        messages_to(&out, b).as_slice(),
        [Message::Rejected {
            operation: Operation::KickFromRoom,
            reason: Reject::NotRoomOwner
        }]
    ));
    let own = w.apply(Command::KickFromRoom {
        conn: a,
        profile: ProfileId(1),
    });
    assert!(matches!(
        messages_to(&own, a).as_slice(),
        [Message::Rejected {
            reason: Reject::CannotTargetSelf,
            ..
        }]
    ));
}

/// Two paired quick match players chat before either has taken its seat.
#[test]
fn a_paired_quick_match_player_chats_before_taking_its_seat() {
    let mut w = world();
    let (a, b) = (player(&mut w, 1), player(&mut w, 2));
    let criteria = QuickMatchCriteria {
        minutes: 10,
        similar_rating: false,
        chat: true,
        mode: 0,
        unranked: false,
    };
    w.apply(Command::QuickMatch { conn: a, criteria });
    w.apply(Command::QuickMatch { conn: b, criteria });
    let out = w.apply(Command::RoomChat {
        conn: a,
        text: "gl".into(),
        audience: ChatAudience::Everyone,
    });
    assert!(
        matches!(messages_to(&out, b).as_slice(), [Message::ChatPosted(m)] if m.text == "gl"),
        "{:?}",
        out.effects
    );
    assert_eq!(messages_to(&out, a).len(), 1);
}

/// Room 1 is owned by a, who has switched it to invite-only and put a
/// password on it. b and c are in the lobby.
fn invite_only_room(password: Option<&str>) -> (World, ConnId, ConnId, ConnId) {
    let mut w = world();
    let (a, b, c) = (player(&mut w, 1), player(&mut w, 2), player(&mut w, 3));
    for conn in [a, b, c] {
        w.apply(Command::EnterLobby {
            conn,
            lobby: LobbyId(1),
        });
    }
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: password.map(String::from),
        capacity: None,
    });
    w.apply(Command::SetRoomInviteOnly {
        conn: a,
        invite_only: true,
    });
    (w, a, b, c)
}

fn join(w: &mut World, conn: ConnId, password: Option<&str>) -> Outcome {
    w.apply(Command::JoinRoom {
        conn,
        room: RoomId(1),
        password: password.map(String::from),
    })
}

fn refused_with(outcome: &Outcome, conn: ConnId) -> Option<Reject> {
    messages_to(outcome, conn)
        .into_iter()
        .find_map(|m| match m {
            Message::Rejected { reason, .. } => Some(reason),
            _ => None,
        })
}

#[test]
fn an_invite_only_room_admits_only_the_invited() {
    let (mut w, a, b, c) = invite_only_room(None);
    w.apply(Command::InviteToRoom {
        conn: a,
        name: "p2".into(),
    });

    assert_eq!(
        refused_with(&join(&mut w, c, None), c),
        Some(Reject::NotInvited)
    );
    let ok = join(&mut w, b, None);
    assert_eq!(refused_with(&ok, b), None);
    assert!(messages_to(&ok, b)
        .iter()
        .any(|m| matches!(m, Message::RoomJoined { .. })));
}

#[test]
fn an_invited_player_needs_no_password_and_an_uninvited_one_is_refused_first() {
    let (mut w, a, b, c) = invite_only_room(Some("secret"));
    w.apply(Command::InviteToRoom {
        conn: a,
        name: "p2".into(),
    });

    // Even with the right password, an uninvited player is turned away.
    assert_eq!(
        refused_with(&join(&mut w, c, Some("secret")), c),
        Some(Reject::NotInvited)
    );
    assert_eq!(refused_with(&join(&mut w, b, None), b), None);
}

#[test]
fn an_open_room_asks_a_player_who_was_not_invited_for_its_password() {
    let (mut w, a, b, _c) = invite_only_room(Some("secret"));
    w.apply(Command::SetRoomInviteOnly {
        conn: a,
        invite_only: false,
    });
    assert_eq!(
        refused_with(&join(&mut w, b, None), b),
        Some(Reject::WrongPassword)
    );
}

#[test]
fn only_the_owner_switches_a_room_to_invite_only() {
    let (mut w, _a, b, _c) = invite_only_room(None);
    w.apply(Command::InviteToRoom {
        conn: _a,
        name: "p2".into(),
    });
    join(&mut w, b, None);
    let out = w.apply(Command::SetRoomInviteOnly {
        conn: b,
        invite_only: false,
    });
    assert_eq!(refused_with(&out, b), Some(Reject::NotRoomOwner));
}

fn chat_texts(outcome: &Outcome, conn: ConnId) -> Vec<String> {
    messages_to(outcome, conn)
        .into_iter()
        .filter_map(|m| match m {
            Message::ChatPosted(line) => Some(line.text),
            _ => None,
        })
        .collect()
}

#[test]
fn a_player_on_the_block_list_does_not_see_the_blockers_lobby_chat() {
    let mut w = world();
    let (a, b, c) = (player(&mut w, 1), player(&mut w, 2), player(&mut w, 3));
    for conn in [a, b, c] {
        w.apply(Command::EnterLobby {
            conn,
            lobby: LobbyId(1),
        });
    }
    w.apply(Command::BlockPlayer {
        conn: a,
        profile: ProfileId(2),
    });

    let said = w.apply(Command::Chat {
        conn: a,
        text: "hello".into(),
    });
    assert!(chat_texts(&said, b).is_empty(), "b is on a's block list");
    assert_eq!(chat_texts(&said, c), vec!["hello"]);
    assert_eq!(
        chat_texts(&said, a),
        vec!["hello"],
        "the speaker hears itself"
    );

    // The block is one way: a still hears b.
    let back = w.apply(Command::Chat {
        conn: b,
        text: "hi".into(),
    });
    assert_eq!(chat_texts(&back, a), vec!["hi"]);

    // Unblocking restores it.
    w.apply(Command::UnblockPlayer {
        conn: a,
        profile: ProfileId(2),
    });
    let again = w.apply(Command::Chat {
        conn: a,
        text: "again".into(),
    });
    assert_eq!(chat_texts(&again, b), vec!["again"]);
}
