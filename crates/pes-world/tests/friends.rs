//! Friends and blocking, in the World.
//!
//! The thing these tests are really guarding is that half the packets go to
//! somebody other than the sender. An offer reaches the target's screen, an
//! answer reaches the asker's, and both ends get a refreshed list. A version
//! that only ever answered the sender would pass a naive test and leave the
//! other player looking at a window that never closes.
//!
//! The choreography is inferred. A recorded session answers `0x4580` and
//! `0x4780` with empty runs and everything else with its default answer.

use pes_world::command::{Effect, FriendFailure, Message, Operation, Reject};
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::RelayPolicy;
use pes_world::model::{Account, Name, Profile, SocialEntry};
use pes_world::social::{MAX_BLOCKS, MAX_FRIENDS};
use pes_world::world::SocialAuthority;
use pes_world::{Command, Event, LobbyConfig, Outcome, World};

fn lobbies() -> [LobbyConfig; 1] {
    [LobbyConfig {
        id: LobbyId(1),
        name: "England".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]
}

/// Connection `n`, on account `n`, playing profile `n`, in lobby 1.
///
/// Account and profile share a number so a failure names both without a lookup.
fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(n as u64);
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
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

fn friends_of(w: &mut World, conn: ConnId) -> Vec<SocialEntry> {
    let out = w.apply(Command::ListFriends { conn });
    match messages_to(&out, conn).first() {
        Some(Message::FriendList(list)) => list.clone(),
        other => panic!("expected a friend list, got {other:?}"),
    }
}

/// Take `a` and `b` all the way to friends.
fn befriend(w: &mut World, a: ConnId, b: ConnId, b_profile: i32, a_profile: i32) {
    let _ = b_profile;
    w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(a_profile),
    });
    w.apply(Command::RespondToFriendRequest {
        conn: b,
        accept: true,
    });
}

#[test]
fn an_offer_reaches_the_other_players_screen() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);

    let out = w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });
    assert_eq!(messages_to(&out, a), vec![Message::FriendRequestSent]);
    assert_eq!(
        messages_to(&out, b),
        vec![Message::FriendRequestReceived { from: ProfileId(1) }],
        "the offer names who made it, because the answer will not"
    );
}

#[test]
fn accepting_answers_both_players_and_refreshes_both_lists() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });

    let out = w.apply(Command::RespondToFriendRequest {
        conn: b,
        accept: true,
    });
    let to_b = messages_to(&out, b);
    let to_a = messages_to(&out, a);

    // The one-entry pushes come before the answer: PES5 rebuilds its screens'
    // lists when the answer arrives (READ, `0x493590` from `0x49a09d`).
    let answered = to_b
        .iter()
        .position(|m| *m == Message::FriendRequestAnswered)
        .expect("answered");
    let entry = to_b
        .iter()
        .position(|m| matches!(m, Message::FriendListEntryAdded(_)))
        .expect("an entry");
    assert!(entry < answered, "{to_b:?}");
    assert!(
        to_a.contains(&Message::FriendRequestAccepted),
        "the asker learns the outcome on a packet of its own"
    );
    // Nothing in the acknowledgements carries the new list, so the recorded session
    // pushes one to each side and the client relies on it.
    assert!(
        to_a.iter().any(|m| matches!(m, Message::FriendList(_))),
        "asker got a list"
    );
    assert!(
        to_b.iter().any(|m| matches!(m, Message::FriendList(_))),
        "answerer got a list"
    );

    assert!(out.events.contains(&Event::FriendAdded {
        a: UserId(2),
        b: UserId(1)
    }));
}

#[test]
fn a_friendship_shows_on_both_lists() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    befriend(&mut w, a, b, 1, 2);

    let list_a = friends_of(&mut w, a);
    assert_eq!(list_a.len(), 1);
    assert_eq!(list_a[0].profile, ProfileId(2));
    assert_eq!(list_a[0].name.as_str(), "player2");
    assert!(!list_a[0].blocked);
    assert!(list_a[0].online);

    let list_b = friends_of(&mut w, b);
    assert_eq!(list_b.len(), 1);
    assert_eq!(list_b[0].profile, ProfileId(1));
}

#[test]
fn declining_closes_the_askers_window_with_a_reason() {
    // Without the second packet the asker sits looking at an offer nobody will
    // ever answer. Closing that window is the packet's only effect (inferred).
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });

    let out = w.apply(Command::RespondToFriendRequest {
        conn: b,
        accept: false,
    });
    assert_eq!(messages_to(&out, b), vec![Message::FriendRequestAnswered]);
    assert_eq!(
        messages_to(&out, a),
        vec![Message::FriendRequestFailed {
            reason: FriendFailure::Declined
        }]
    );
    assert!(friends_of(&mut w, a).is_empty());
    assert!(out.events.is_empty(), "a decline is not a durable fact");
}

#[test]
fn withdrawing_an_offer_closes_the_other_players_window() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });

    let out = w.apply(Command::CancelFriendRequest { conn: a });
    assert_eq!(messages_to(&out, a), vec![Message::FriendRequestCancelled]);
    assert_eq!(
        messages_to(&out, b),
        vec![Message::FriendRequestFailed {
            reason: FriendFailure::Withdrawn
        }]
    );

    let out = w.apply(Command::RespondToFriendRequest {
        conn: b,
        accept: true,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::RespondToFriendRequest, Reject::NoSuchRequest)),
        "the withdrawn offer cannot still be accepted"
    );
}

#[test]
fn a_full_list_is_reported_to_both_sides_and_says_whose() {
    let mut w = World::new(lobbies());
    let b = seated(&mut w, 2);
    for n in 100..(100 + MAX_FRIENDS as u32) {
        let other = seated(&mut w, n);
        befriend(&mut w, other, b, n as i32, 2);
    }
    let a = seated(&mut w, 1);
    w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });

    let out = w.apply(Command::RespondToFriendRequest {
        conn: b,
        accept: true,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::RespondToFriendRequest, Reject::FriendListFull))
    );
    assert_eq!(
        messages_to(&out, a),
        vec![Message::FriendRequestFailed {
            reason: FriendFailure::TheirListFull
        }],
        "the asker is told it was the other side's list that was full"
    );
}

#[test]
fn a_second_offer_between_the_same_pair_is_refused() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });
    let out = w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::AddFriend, Reject::RequestPending))
    );
    // And in the other direction, because the answer names nobody.
    let out = w.apply(Command::AddFriend {
        conn: b,
        profile: ProfileId(1),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::AddFriend, Reject::RequestPending))
    );
}

/// Adding somebody already on the friend list is not left as a plain
/// refusal. A captured PES6 session shows the requester's client stay on
/// "Awaiting opponent's reply" for over a minute when this was answered
/// `Rejected` (observed, capture t=6441578ms: `0x4504` answered `0x4505`
/// `ffffffff` and nothing else). There is nothing to wait for when the two
/// are friends already, so the asker is sent the same two packets an
/// accepted request ends on.
#[test]
fn adding_an_existing_friend_answers_as_though_it_were_just_accepted() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    befriend(&mut w, a, b, 2, 2);

    let out = w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });
    assert_eq!(rejection(&out), None, "not a refusal");
    assert_eq!(
        messages_to(&out, a),
        vec![Message::FriendRequestSent, Message::FriendRequestAccepted],
        "the same two packets accepting a fresh request ends on, so nothing is left waiting"
    );
}

#[test]
fn offering_to_somebody_who_is_not_connected_is_refused() {
    // The offer is delivered to their screen and answered there, so there is
    // nowhere to put it. The recorded session handles this by dereferencing a null
    // connection.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let out = w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(999),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::AddFriend, Reject::PlayerNotHere))
    );
}

#[test]
fn nobody_friends_themselves() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let out = w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(1),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::AddFriend, Reject::CannotTargetSelf))
    );
}

#[test]
fn removing_a_friend_refreshes_both_lists() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    befriend(&mut w, a, b, 1, 2);

    let out = w.apply(Command::RemoveFriend {
        conn: a,
        profile: ProfileId(2),
    });
    assert!(messages_to(&out, a)
        .iter()
        .any(|m| matches!(m, Message::FriendRemoved { .. })));
    assert!(
        messages_to(&out, b)
            .iter()
            .any(|m| matches!(m, Message::FriendList(_))),
        "the other player's list changed too, so they are sent one"
    );
    assert!(out.events.contains(&Event::FriendRemoved {
        a: UserId(1),
        b: UserId(2)
    }));
    assert!(friends_of(&mut w, a).is_empty());
    assert!(friends_of(&mut w, b).is_empty());
    // The PES6 client drops an entry from its own list only on 0x4525
    // (READ), the remover's included (OBSERVED: the remover kept it).
    assert_eq!(entries_removed(&out, a), vec![ProfileId(2)]);
    assert_eq!(entries_removed(&out, b), vec![ProfileId(1)]);
}

#[test]
fn a_friend_who_has_gone_offline_can_still_be_removed_and_still_shows() {
    // The whole point of a friends list. The graph is account-scoped and the
    // wire is profile-scoped, so this only works because the World remembers
    // which profile each account plays as.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    befriend(&mut w, a, b, 1, 2);
    w.apply(Command::Disconnected { conn: b });

    let list = friends_of(&mut w, a);
    assert_eq!(list.len(), 1, "an offline friend is still a friend");
    assert_eq!(list[0].profile, ProfileId(2));
    assert!(!list[0].online);

    let out = w.apply(Command::RemoveFriend {
        conn: a,
        profile: ProfileId(2),
    });
    assert!(messages_to(&out, a)
        .iter()
        .any(|m| matches!(m, Message::FriendRemoved { .. })));
    assert!(friends_of(&mut w, a).is_empty());
}

#[test]
fn disconnecting_closes_an_outstanding_offer_on_the_other_screen() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });

    let out = w.apply(Command::Disconnected { conn: a });
    assert!(
        messages_to(&out, b).contains(&Message::FriendRequestFailed {
            reason: FriendFailure::Withdrawn
        }),
        "an invitation cannot outlive the connection that made it"
    );
    let out = w.apply(Command::RespondToFriendRequest {
        conn: b,
        accept: true,
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::RespondToFriendRequest, Reject::NoSuchRequest))
    );
}

// --- Blocking --------------------------------------------------------------

#[test]
fn blocking_is_one_way_and_shows_on_the_blockers_list() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);

    let out = w.apply(Command::BlockPlayer {
        conn: a,
        profile: ProfileId(2),
    });
    assert!(messages_to(&out, a).contains(&Message::PlayerBlocked));
    assert!(out.events.contains(&Event::PlayerBlocked {
        by: UserId(1),
        target: UserId(2)
    }));

    let list = friends_of(&mut w, a);
    assert_eq!(list.len(), 1);
    assert!(
        list[0].blocked,
        "blocked players ride in the same list, flagged"
    );
    assert!(
        friends_of(&mut w, b).is_empty(),
        "the blocked player is not told"
    );
}

#[test]
fn blocking_a_friend_ends_the_friendship_and_says_so() {
    // The recorded session keeps friends and blocks in one table with a flag, so it
    // cannot hold both states for one pair. A projector that saw only the block
    // would leave the friend row behind.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    befriend(&mut w, a, b, 1, 2);

    let out = w.apply(Command::BlockPlayer {
        conn: a,
        profile: ProfileId(2),
    });
    assert!(out.events.contains(&Event::FriendRemoved {
        a: UserId(1),
        b: UserId(2)
    }));
    assert!(out.events.contains(&Event::PlayerBlocked {
        by: UserId(1),
        target: UserId(2)
    }));
    assert!(
        messages_to(&out, b)
            .iter()
            .any(|m| matches!(m, Message::FriendList(_))),
        "the other player lost a friend, so their list changed"
    );
    assert!(friends_of(&mut w, b).is_empty());
}

#[test]
fn the_block_cap_is_its_own_refusal() {
    // Counted separately from friends even though the recorded session keeps both in
    // one table, and answered with its own code.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    for n in 100..(100 + MAX_BLOCKS as u32) {
        seated(&mut w, n);
        w.apply(Command::BlockPlayer {
            conn: a,
            profile: ProfileId(n as i32),
        });
    }
    seated(&mut w, 2);
    let out = w.apply(Command::BlockPlayer {
        conn: a,
        profile: ProfileId(2),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::BlockPlayer, Reject::BlockListFull))
    );
}

#[test]
fn unblocking_restores_nothing_but_removes_the_row() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    befriend(&mut w, a, b, 1, 2);
    w.apply(Command::BlockPlayer {
        conn: a,
        profile: ProfileId(2),
    });

    let out = w.apply(Command::UnblockPlayer {
        conn: a,
        profile: ProfileId(2),
    });
    assert!(messages_to(&out, a).contains(&Message::PlayerUnblocked));
    assert!(out.events.contains(&Event::PlayerUnblocked {
        by: UserId(1),
        target: UserId(2)
    }));
    assert!(
        friends_of(&mut w, a).is_empty(),
        "unblocking does not bring back the friendship blocking ended"
    );
}

#[test]
fn unblocking_somebody_who_is_not_blocked_is_refused() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    seated(&mut w, 2);
    let out = w.apply(Command::UnblockPlayer {
        conn: a,
        profile: ProfileId(2),
    });
    assert_eq!(
        rejection(&out),
        Some((Operation::UnblockPlayer, Reject::NotBlocked))
    );
}

// --- Ordering, the inbox and the external-owner seam ------------------------

#[test]
fn the_list_is_ordered_by_name() {
    // The recorded session orders by name ascending. Without an explicit order a
    // hash-backed graph reorders the list on every request.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    for n in [7u32, 3, 9, 5] {
        let other = seated(&mut w, n);
        befriend(&mut w, other, a, n as i32, 1);
    }
    let names: Vec<String> = friends_of(&mut w, a)
        .iter()
        .map(|e| e.name.as_str().to_string())
        .collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    assert_eq!(names.len(), 4);
}

#[test]
fn the_inbox_is_empty_and_is_a_list_rather_than_a_pair_of_markers() {
    // The captured answer is a begin and an end and nothing between. Returning an empty list of messages
    // rather than a hardcoded shape is what makes a real inbox a matter of
    // filling it.
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let out = w.apply(Command::ListInbox { conn: a });
    assert_eq!(messages_to(&out, a), vec![Message::InboxList(vec![])]);
}

#[test]
fn an_externally_owned_graph_refuses_writes_and_still_serves_reads() {
    // The seam for a deployment whose friends come from a forum. A refusal
    // rather than a silent drop, because every operation here has its own reply
    // packet and a request that is quietly ignored leaves the client waiting.
    let mut w = World::new(lobbies()).with_social_authority(SocialAuthority::ReadOnly);
    let a = seated(&mut w, 1);
    seated(&mut w, 2);

    for command in [
        Command::AddFriend {
            conn: a,
            profile: ProfileId(2),
        },
        Command::RespondToFriendRequest {
            conn: a,
            accept: true,
        },
        Command::RemoveFriend {
            conn: a,
            profile: ProfileId(2),
        },
        Command::BlockPlayer {
            conn: a,
            profile: ProfileId(2),
        },
        Command::UnblockPlayer {
            conn: a,
            profile: ProfileId(2),
        },
    ] {
        let out = w.apply(command.clone());
        assert_eq!(
            rejection(&out).map(|(_, r)| r),
            Some(Reject::ManagedExternally),
            "{command:?}"
        );
        assert!(out.events.is_empty(), "{command:?} must not write anything");
    }

    assert!(friends_of(&mut w, a).is_empty(), "reads still work");
}

#[test]
fn a_restored_graph_renders_without_anybody_being_connected() {
    // Start-up seeding, the same shape as `restore_profiles`. Without the
    // directory the edges exist and the list renders nothing, because the graph
    // knows accounts and the wire needs a profile id and a name.
    let mut w = World::new(lobbies());
    w.social_mut()
        .restore([(UserId(1), UserId(2)), (UserId(2), UserId(1))], []);
    w.restore_directory([(UserId(2), ProfileId(2), "player2".to_string())]);
    let a = seated(&mut w, 1);

    let list = friends_of(&mut w, a);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name.as_str(), "player2");
    assert!(!list[0].online);
}

#[test]
fn a_friend_listed_as_another_of_their_profiles_is_still_removed() {
    // The client's list names the profile it was shown; after a restart the
    // World may list the account under another of its profiles.
    let mut w = World::new(lobbies());
    w.social_mut()
        .restore([(UserId(1), UserId(2)), (UserId(2), UserId(1))], []);
    w.restore_account_profiles([
        (UserId(2), ProfileId(2), "player2".to_string(), 0),
        (UserId(2), ProfileId(5), "second".to_string(), 1),
    ]);
    w.restore_directory([(UserId(2), ProfileId(2), "player2".to_string())]);
    let a = seated(&mut w, 1);

    let out = w.apply(Command::RemoveFriend {
        conn: a,
        profile: ProfileId(5),
    });
    assert_eq!(rejection(&out), None);
    assert!(out.events.contains(&Event::FriendRemoved {
        a: UserId(1),
        b: UserId(2)
    }));
    assert!(friends_of(&mut w, a).is_empty());
}

/// A and B in one room: A created it, B joined.
fn roommates() -> (World, ConnId, ConnId) {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: pes_world::ids::RoomId(1),
        password: None,
    });
    (w, a, b)
}

fn entries_added(outcome: &Outcome, target: ConnId) -> Vec<(ProfileId, bool)> {
    messages_to(outcome, target)
        .into_iter()
        .filter_map(|m| match m {
            Message::FriendListEntryAdded(e) => Some((e.profile, e.blocked)),
            _ => None,
        })
        .collect()
}

fn entries_removed(outcome: &Outcome, target: ConnId) -> Vec<ProfileId> {
    messages_to(outcome, target)
        .into_iter()
        .filter_map(|m| match m {
            Message::FriendListEntryRemoved { profile } => Some(profile),
            _ => None,
        })
        .collect()
}

#[test]
fn an_offer_that_names_nobody_goes_to_the_other_player_in_the_room() {
    let (mut w, a, b) = roommates();
    let out = w.apply(Command::AddRoomOpponentAsFriend { conn: b });
    assert_eq!(messages_to(&out, b), vec![Message::FriendRequestSent]);
    assert_eq!(
        messages_to(&out, a),
        vec![Message::FriendRequestReceived { from: ProfileId(2) }]
    );

    let out = w.apply(Command::RespondToFriendRequest {
        conn: a,
        accept: true,
    });
    assert!(messages_to(&out, b).contains(&Message::FriendRequestAccepted));
    assert_eq!(
        entries_added(&out, a),
        vec![(ProfileId(2), false)],
        "one entry each way"
    );
    assert_eq!(entries_added(&out, b), vec![(ProfileId(1), false)]);
}

#[test]
fn an_offer_that_names_nobody_needs_a_room_with_somebody_else_in_it() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let out = w.apply(Command::AddRoomOpponentAsFriend { conn: a });
    assert_eq!(
        rejection(&out),
        Some((Operation::AddFriend, Reject::NotInRoom))
    );

    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    let out = w.apply(Command::AddRoomOpponentAsFriend { conn: a });
    assert_eq!(
        rejection(&out),
        Some((Operation::AddFriend, Reject::PlayerNotHere))
    );
}

#[test]
fn list_changes_are_told_one_entry_at_a_time() {
    let (mut w, a, b) = roommates();
    befriend(&mut w, a, b, 1, 2);

    let out = w.apply(Command::RemoveFriend {
        conn: a,
        profile: ProfileId(2),
    });
    assert!(
        messages_to(&out, a).contains(&Message::FriendRemoved {
            profile: ProfileId(2)
        }),
        "the remover hears the id it named"
    );
    assert_eq!(entries_removed(&out, b), vec![ProfileId(1)]);

    befriend(&mut w, a, b, 1, 2);
    let out = w.apply(Command::BlockPlayer {
        conn: a,
        profile: ProfileId(2),
    });
    assert_eq!(
        entries_removed(&out, a),
        vec![ProfileId(2)],
        "the friend row goes first"
    );
    assert_eq!(
        entries_added(&out, a),
        vec![(ProfileId(2), true)],
        "and the blocked row arrives"
    );
    assert_eq!(entries_removed(&out, b), vec![ProfileId(1)]);

    let out = w.apply(Command::UnblockPlayer {
        conn: a,
        profile: ProfileId(2),
    });
    assert_eq!(entries_removed(&out, a), vec![ProfileId(2)]);
}

#[test]
fn a_withdrawn_offer_is_told_apart_from_a_failed_one() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });
    let out = w.apply(Command::RespondToFriendRequest {
        conn: b,
        accept: false,
    });
    assert_eq!(
        messages_to(&out, a),
        vec![Message::FriendRequestFailed {
            reason: FriendFailure::Declined
        }]
    );

    w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });
    let out = w.apply(Command::Disconnected { conn: b });
    assert!(
        messages_to(&out, a).contains(&Message::FriendRequestFailed {
            reason: FriendFailure::Declined
        }),
        "the asker's offer fails when its target leaves"
    );
}

/// Two players ask a third at once. Answering names one of them, and the other
/// offer is left standing, for clients that carry the asker in the answer.
#[test]
fn an_answer_naming_one_of_two_askers_answers_that_one() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    let c = seated(&mut w, 3);
    w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(3),
    });
    w.apply(Command::AddFriend {
        conn: b,
        profile: ProfileId(3),
    });

    // The newer asker is named; the older one must not be the one accepted.
    let out = w.apply(Command::RespondToFriendRequestFrom {
        conn: c,
        from: ProfileId(2),
        accept: true,
    });
    assert!(messages_to(&out, b).contains(&Message::FriendRequestAccepted));
    assert!(!messages_to(&out, a).contains(&Message::FriendRequestAccepted));

    // The first offer is still there and can be declined by name.
    let out = w.apply(Command::RespondToFriendRequestFrom {
        conn: c,
        from: ProfileId(1),
        accept: false,
    });
    assert!(
        messages_to(&out, a).contains(&Message::FriendRequestFailed {
            reason: pes_world::command::FriendFailure::Declined
        })
    );
    let out = w.apply(Command::RespondToFriendRequestFrom {
        conn: c,
        from: ProfileId(1),
        accept: true,
    });
    assert!(
        !messages_to(&out, a).contains(&Message::FriendRequestAccepted),
        "a declined offer cannot be accepted afterwards"
    );
}

/// A name with no offer behind it falls back to the oldest offer, so a client
/// whose `from_pid` is not a profile here still answers its one request.
#[test]
fn an_answer_naming_nobody_with_an_offer_answers_the_oldest() {
    let mut w = World::new(lobbies());
    let a = seated(&mut w, 1);
    let b = seated(&mut w, 2);
    w.apply(Command::AddFriend {
        conn: a,
        profile: ProfileId(2),
    });
    let out = w.apply(Command::RespondToFriendRequestFrom {
        conn: b,
        from: ProfileId(99),
        accept: true,
    });
    assert!(messages_to(&out, a).contains(&Message::FriendRequestAccepted));
}
