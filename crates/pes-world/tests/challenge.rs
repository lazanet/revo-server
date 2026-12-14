//! The PES5 challenge flow.
//!
//! PES6 lets a player walk into a room. PES5 makes them ask its owner, and the
//! ordering is easy to get wrong: the challenger is put in the
//! room **before** the owner agrees, and a refusal takes them back out. So an
//! unanswered challenge is visible to the whole lobby, and a refused one changes
//! the room's occupancy twice.
//!
//! Reading the flow the other way round would produce a server that looks
//! correct in every single-player test and shows the wrong room state to
//! everybody else in the lobby.

use pes_world::command::{Effect, Message, Operation, Reject};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::RelayPolicy;
use pes_world::model::{Account, Name, Profile};
use pes_world::{Command, LobbyConfig, Outcome, World};

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "England".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes5,
    }])
}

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

fn rejection(outcome: &Outcome) -> Option<(Operation, Reject)> {
    outcome.effects.iter().find_map(|e| match e {
        Effect::Send {
            message: Message::Rejected { operation, reason },
            ..
        } => Some((*operation, *reason)),
        _ => None,
    })
}

fn occupants(w: &mut World, conn: ConnId, room: RoomId) -> usize {
    let out = w.apply(Command::ListRooms { conn });
    out.effects
        .iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::RoomList(rooms),
                ..
            } => rooms
                .iter()
                .find(|r| r.id == room)
                .map(|r| r.occupants.len()),
            _ => None,
        })
        .expect("a room list")
}

/// An owner with a room, and a challenger in the same lobby.
fn with_room(w: &mut World) -> (ConnId, ConnId, RoomId) {
    let owner = seated(w, 1);
    let challenger = seated(w, 2);
    let out = w.apply(Command::CreateRoom {
        conn: owner,
        name: "TestRoom".into(),
        password: None,
        capacity: None,
    });
    let to_owner = messages_to(&out, owner);
    let room = to_owner
        .iter()
        .find_map(|m| match m {
            Message::RoomJoined { room, .. } => Some(*room),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{to_owner:?}"));
    (owner, challenger, room)
}

#[test]
fn a_challenger_enters_the_room_before_the_owner_has_agreed() {
    // The inferred ordering, which an obvious reading would invert.
    let mut w = world();
    let (owner, challenger, room) = with_room(&mut w);

    let out = w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0x63,
        password: None,
    });
    assert!(messages_to(&out, owner).iter().any(|m| matches!(
        m,
        Message::ChallengeReceived { challenger, ping: 0x63 } if challenger.id == ProfileId(2)
    )));
    assert_eq!(occupants(&mut w, owner, room), 2, "in the room already");
}

#[test]
fn the_whole_lobby_sees_the_room_change_while_the_challenge_is_pending() {
    // Which is the visible consequence of the ordering above.
    let mut w = world();
    let (_owner, challenger, room) = with_room(&mut w);
    let watcher = seated(&mut w, 3);

    let out = w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });
    assert!(
        messages_to(&out, watcher)
            .iter()
            .any(|m| matches!(m, Message::RoomUpdated(_))),
        "a bystander is told"
    );
}

#[test]
fn the_ping_the_challenger_measured_reaches_the_owner() {
    // The owner decides on it, so dropping it would leave them choosing blind.
    let mut w = world();
    let (owner, challenger, room) = with_room(&mut w);
    let out = w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0xff,
        password: None,
    });
    assert!(messages_to(&out, owner).iter().any(|m| matches!(
        m,
        Message::ChallengeReceived { challenger, ping: 0xff } if challenger.id == ProfileId(2)
    )));
}

#[test]
fn accepting_tells_both_sides_and_hands_over_the_addresses() {
    // The two are about to connect to each other and nothing else would give
    // them the addresses; the join path does this and the challenge path has to
    // as well.
    let mut w = world();
    let (owner, challenger, room) = with_room(&mut w);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });

    let out = w.apply(Command::RespondToChallenge {
        conn: owner,
        accept: true,
    });
    assert!(messages_to(&out, challenger).contains(&Message::ChallengeAccepted { room }));
    assert!(messages_to(&out, owner)
        .iter()
        .any(|m| matches!(m, Message::ChallengeSettled { room: r, .. } if *r == room)));
    for conn in [owner, challenger] {
        assert!(
            messages_to(&out, conn)
                .iter()
                .any(|m| matches!(m, Message::PeerAddresses { .. })),
            "{conn:?} got no addresses"
        );
    }
    assert_eq!(occupants(&mut w, owner, room), 2);
}

#[test]
fn refusing_takes_the_challenger_back_out_of_the_room() {
    let mut w = world();
    let (owner, challenger, room) = with_room(&mut w);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });
    assert_eq!(occupants(&mut w, owner, room), 2);

    let out = w.apply(Command::RespondToChallenge {
        conn: owner,
        accept: false,
    });
    assert!(messages_to(&out, challenger).contains(&Message::ChallengeRefused));
    assert_eq!(
        occupants(&mut w, owner, room),
        1,
        "and the room is the owner's again"
    );
}

#[test]
fn a_refused_challenger_is_not_told_they_left_a_room() {
    // As far as their client is concerned they never entered one. The
    // room-departure notice the shared leave path produces is dropped and
    // replaced by the refusal.
    let mut w = world();
    let (owner, challenger, room) = with_room(&mut w);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });

    let out = w.apply(Command::RespondToChallenge {
        conn: owner,
        accept: false,
    });
    let to_challenger = messages_to(&out, challenger);
    assert!(to_challenger.contains(&Message::ChallengeRefused));
    assert!(
        !to_challenger
            .iter()
            .any(|m| matches!(m, Message::RoomLeft { .. })),
        "{to_challenger:?}"
    );
}

#[test]
fn only_the_owner_answers_a_challenge() {
    // Anyone else in the room saying yes would let a spectator admit a
    // challenger the owner had not agreed to.
    let mut w = world();
    let (owner, challenger, room) = with_room(&mut w);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });

    let out = w.apply(Command::RespondToChallenge {
        conn: challenger,
        accept: true,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::RespondToChallenge, Reject::NotACaptain))
    );
    let _ = owner;
}

#[test]
fn a_second_challenge_is_refused_while_one_is_waiting() {
    // The challenger is kept on the owner's connection (inferred), so a second
    // would overwrite the first and the owner would answer a request that was no
    // longer the one on screen.
    let mut w = world();
    let (_owner, challenger, room) = with_room(&mut w);
    let other = seated(&mut w, 3);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });

    let out = w.apply(Command::Challenge {
        conn: other,
        room,
        ping: 0,
        password: None,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::Challenge, Reject::ChallengePending))
    );
}

#[test]
fn withdrawing_tells_the_owner_and_empties_the_room_again() {
    let mut w = world();
    let (owner, challenger, room) = with_room(&mut w);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });

    let out = w.apply(Command::CancelChallenge { conn: challenger });
    assert!(messages_to(&out, challenger).contains(&Message::ChallengeCancelled));
    assert!(messages_to(&out, owner).contains(&Message::ChallengeWithdrawn));
    assert_eq!(occupants(&mut w, owner, room), 1);
}

#[test]
fn an_owner_cancelling_leaves_and_refuses_the_waiting_challenge() {
    // `0x4325` from anyone seated is leaving the room (inferred); an owner
    // with a challenge waiting refuses it on the way out (chosen).
    let mut w = world();
    let (owner, challenger, room) = with_room(&mut w);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });

    let out = w.apply(Command::CancelChallenge { conn: owner });
    assert_eq!(rejection(&out), None);
    assert!(messages_to(&out, owner).contains(&Message::ChallengeCancelled));
    assert!(messages_to(&out, challenger).contains(&Message::ChallengeRefused));
    let listed = w.apply(Command::ListRooms { conn: challenger }).effects.iter().any(|e| {
        matches!(e, Effect::Send { message: Message::RoomList(rooms), .. } if rooms.iter().any(|r| r.id == room))
    });
    assert!(!listed, "the room is gone");
}

#[test]
fn an_accepted_challenger_cancelling_leaves_the_room() {
    // The client sends `0x4325` only from its challenge-wait screen (READ:
    // callers 0x48a1b9 and 0x48a30d of the sender 0x83c090), so an accepted
    // challenger sends it when its cancel crosses the owner's accept.
    let mut w = world();
    let (owner, challenger, room) = with_room(&mut w);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });
    w.apply(Command::RespondToChallenge {
        conn: owner,
        accept: true,
    });

    let out = w.apply(Command::CancelChallenge { conn: challenger });
    assert_eq!(rejection(&out), None);
    assert_eq!(occupants(&mut w, owner, room), 1, "only the owner is left");
    assert!(
        messages_to(&out, owner).contains(&Message::ChallengeWithdrawn),
        "the owner hears 0x4324"
    );
    assert!(
        messages_to(&out, challenger).contains(&Message::ChallengeCancelled),
        "the sender hears 0x4326"
    );
    assert!(!messages_to(&out, challenger)
        .iter()
        .any(|m| matches!(m, Message::RoomLeft { .. })));
}

#[test]
fn answering_a_challenge_nobody_made_is_refused() {
    let mut w = world();
    let (owner, _challenger, _room) = with_room(&mut w);
    let out = w.apply(Command::RespondToChallenge {
        conn: owner,
        accept: true,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::RespondToChallenge, Reject::NoSuchChallenge))
    );
}

#[test]
fn challenging_a_room_that_does_not_exist_is_refused() {
    let mut w = world();
    let (_owner, challenger, _room) = with_room(&mut w);
    let out = w.apply(Command::Challenge {
        conn: challenger,
        room: RoomId(99),
        ping: 0,
        password: None,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::Challenge, Reject::NoSuchRoom))
    );
}

#[test]
fn a_player_already_in_a_room_cannot_challenge() {
    let mut w = world();
    let (owner, _challenger, room) = with_room(&mut w);
    let out = w.apply(Command::Challenge {
        conn: owner,
        room,
        ping: 0,
        password: None,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::Challenge, Reject::AlreadyInRoom))
    );
}

#[test]
fn a_challenge_from_outside_the_lobby_is_refused() {
    let mut w = world();
    let (_owner, _challenger, room) = with_room(&mut w);
    let stranger = ConnId(99);
    w.apply(Command::Connected {
        conn: stranger,
        title: pes_proto::Title::Pes5,
    });
    let out = w.apply(Command::Challenge {
        conn: stranger,
        room,
        ping: 0,
        password: None,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::Challenge, Reject::NotInLobby))
    );
}

#[test]
fn a_challenger_who_disconnects_leaves_the_room_and_the_challenge_behind() {
    // Found by this test. The shared disconnect path took the challenger out of
    // the room and left the challenge on it, so the owner could accept a match
    // against somebody who had gone, and the acceptance sent addresses for a
    // connection that no longer existed.
    let mut w = world();
    let (owner, challenger, room) = with_room(&mut w);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });

    w.apply(Command::Disconnected { conn: challenger });
    assert_eq!(occupants(&mut w, owner, room), 1);
    let out = w.apply(Command::RespondToChallenge {
        conn: owner,
        accept: true,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::RespondToChallenge, Reject::NoSuchChallenge))
    );
}

#[test]
fn a_declined_challenge_sends_the_owner_nothing() {
    let mut w = world();
    let (owner, challenger, room) = with_room(&mut w);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });
    let out = w.apply(Command::RespondToChallenge {
        conn: owner,
        accept: false,
    });
    assert!(!messages_to(&out, owner)
        .iter()
        .any(|m| matches!(m, Message::ChallengeSettled { .. })));
    assert!(messages_to(&out, challenger).contains(&Message::ChallengeRefused));
}

#[test]
fn a_withdrawn_challenger_is_not_told_it_left_a_room() {
    let mut w = world();
    let (_owner, challenger, room) = with_room(&mut w);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });
    let out = w.apply(Command::CancelChallenge { conn: challenger });
    assert_eq!(
        messages_to(&out, challenger)
            .iter()
            .filter(|m| matches!(m, Message::RoomLeft { .. }))
            .count(),
        0
    );
}

#[test]
fn an_accepted_challenge_seats_both_players_in_the_lobby_s_eyes() {
    let mut w = world();
    let (owner, challenger, room) = with_room(&mut w);
    w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: None,
    });
    let out = w.apply(Command::RespondToChallenge {
        conn: owner,
        accept: true,
    });
    let seated: Vec<_> = messages_to(&out, owner)
        .into_iter()
        .filter_map(|m| match m {
            Message::LobbyOccupantMoved {
                profile,
                seated: true,
                ..
            } => Some(profile.id),
            _ => None,
        })
        .collect();
    assert_eq!(seated.len(), 2, "{seated:?}");
}

#[test]
fn a_challenge_to_a_password_room_needs_the_password() {
    let mut w = world();
    let owner = seated(&mut w, 1);
    let challenger = seated(&mut w, 2);
    let out = w.apply(Command::CreateRoom {
        conn: owner,
        name: "Locked".into(),
        password: Some("secret".into()),
        capacity: None,
    });
    let room = messages_to(&out, owner)
        .iter()
        .find_map(|m| match m {
            Message::RoomJoined { room, .. } => Some(*room),
            _ => None,
        })
        .expect("a room");
    for wrong in [None, Some("nope".to_string())] {
        let out = w.apply(Command::Challenge {
            conn: challenger,
            room,
            ping: 0,
            password: wrong,
        });
        assert_eq!(
            rejection(&out),
            Some((Operation::Challenge, Reject::WrongPassword))
        );
        assert_eq!(occupants(&mut w, challenger, room), 1);
    }
    let out = w.apply(Command::Challenge {
        conn: challenger,
        room,
        ping: 0,
        password: Some("secret".into()),
    });
    assert_eq!(rejection(&out), None);
    assert_eq!(occupants(&mut w, challenger, room), 2);
}
