//! SQLite backend behaviour.
//!
//! The idempotence and atomicity cases carry the weight. Recovery replays the
//! write-ahead log from its start, so this backend is routinely handed work it
//! already stored; getting that wrong would double every statistic after a single
//! restart.

use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::Event;
use pes_world::ids::{LobbyId, MatchId, ProfileId, RoomId};

fn completed(id: u64, home: i32, away: i32, score: (u8, u8)) -> Event {
    Event::MatchCompleted {
        match_id: MatchId(id),
        home: ProfileId(home),
        away: ProfileId(away),
        score,
        record: None,
    }
}

#[test]
fn a_completed_match_is_recorded_with_statistics() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(1, &[completed(1, 10, 20, (3, 1))]).unwrap();

    assert_eq!(db.match_count().unwrap(), 1);

    let home = db.stats(10).unwrap();
    assert_eq!((home.played, home.won, home.drawn, home.lost), (1, 1, 0, 0));
    assert_eq!((home.goals_for, home.goals_against), (3, 1));

    let away = db.stats(20).unwrap();
    assert_eq!((away.played, away.won, away.drawn, away.lost), (1, 0, 0, 1));
    assert_eq!((away.goals_for, away.goals_against), (1, 3));
}

#[test]
fn a_draw_counts_for_both_sides() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(1, &[completed(1, 10, 20, (2, 2))]).unwrap();
    for p in [10, 20] {
        let s = db.stats(p).unwrap();
        assert_eq!((s.won, s.drawn, s.lost), (0, 1, 0), "profile {p}");
    }
}

#[test]
fn statistics_accumulate_across_matches() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(1, &[completed(1, 10, 20, (1, 0))]).unwrap();
    db.apply(2, &[completed(2, 20, 10, (4, 0))]).unwrap();
    db.apply(3, &[completed(3, 10, 20, (2, 2))]).unwrap();

    let s = db.stats(10).unwrap();
    assert_eq!(s.played, 3);
    assert_eq!((s.won, s.drawn, s.lost), (1, 1, 1));
    assert_eq!((s.goals_for, s.goals_against), (1 + 2, 4 + 2));
}

#[test]
fn a_batch_below_the_checkpoint_is_ignored() {
    // The case replay produces on every restart.
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(5, &[completed(1, 10, 20, (1, 0))]).unwrap();
    assert_eq!(db.checkpoint().unwrap(), 5);

    db.apply(3, &[completed(2, 10, 20, (5, 0))]).unwrap();
    db.apply(5, &[completed(3, 10, 20, (5, 0))]).unwrap();

    assert_eq!(
        db.match_count().unwrap(),
        1,
        "older batches must not be stored"
    );
    assert_eq!(
        db.stats(10).unwrap().played,
        1,
        "statistics must not double"
    );
    assert_eq!(
        db.checkpoint().unwrap(),
        5,
        "checkpoint must not move backwards"
    );
}

#[test]
fn replaying_the_same_batch_does_not_double_statistics() {
    let mut db = SqliteStorage::in_memory().unwrap();
    let batch = [completed(1, 10, 20, (2, 1))];
    for _ in 0..5 {
        db.apply(1, &batch).unwrap();
    }
    assert_eq!(db.stats(10).unwrap().played, 1);
    assert_eq!(db.match_count().unwrap(), 1);
}

#[test]
fn an_abandoned_match_counts_against_the_player_who_left() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            completed(1, 10, 20, (1, 0)),
            Event::MatchAbandoned {
                match_id: MatchId(1),
                room: RoomId(1),
                by: ProfileId(20),
            },
        ],
    )
    .unwrap();

    assert_eq!(db.stats(20).unwrap().disconnects, 1);
    assert_eq!(
        db.stats(10).unwrap().disconnects,
        0,
        "the opponent is unaffected"
    );
    // The result still stands, so the opponent's record is not lost.
    assert_eq!(db.stats(10).unwrap().won, 1);
}

#[test]
fn presence_and_chat_events_are_not_persisted() {
    // They describe live state, not durable facts. Storing them would grow the
    // database with nothing reading it back.
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            Event::PlayerOnline {
                profile: ProfileId(1),
            },
            Event::PlayerOffline {
                profile: ProfileId(1),
            },
            Event::RoomCreated {
                room: RoomId(1),
                lobby: LobbyId(1),
                by: ProfileId(1),
            },
            Event::RoomClosed { room: RoomId(1) },
            Event::ChatPosted {
                lobby: LobbyId(1),
                from: ProfileId(1),
                text: "hi".into(),
            },
        ],
    )
    .unwrap();

    assert_eq!(db.match_count().unwrap(), 0);
    assert_eq!(db.stats(1).unwrap(), Default::default());
    // The checkpoint still advances, or these events would be replayed forever.
    assert_eq!(db.checkpoint().unwrap(), 1);
}

#[test]
fn state_survives_reopening_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pes.db");

    {
        let mut db = SqliteStorage::open(&path).unwrap();
        db.apply(7, &[completed(1, 10, 20, (3, 2))]).unwrap();
    }

    let mut db = SqliteStorage::open(&path).unwrap();
    assert_eq!(
        db.checkpoint().unwrap(),
        7,
        "checkpoint should survive a restart"
    );
    assert_eq!(db.match_count().unwrap(), 1);
    assert_eq!(db.stats(10).unwrap().won, 1);

    // Recovery re-offers everything from the log; none of it should land twice.
    db.apply(7, &[completed(1, 10, 20, (3, 2))]).unwrap();
    assert_eq!(db.stats(10).unwrap().played, 1);
}

#[test]
fn an_empty_database_reports_a_zero_checkpoint() {
    // First start must need no special case.
    let mut db = SqliteStorage::in_memory().unwrap();
    assert_eq!(db.checkpoint().unwrap(), 0);
    assert_eq!(db.stats(999).unwrap(), Default::default());
}

#[test]
fn a_multi_event_batch_advances_the_checkpoint_once() {
    let mut db = SqliteStorage::in_memory().unwrap();
    let batch: Vec<Event> = (1..=10).map(|i| completed(i, 10, 20, (1, 0))).collect();
    db.apply(10, &batch).unwrap();

    assert_eq!(db.match_count().unwrap(), 10);
    assert_eq!(db.stats(10).unwrap().played, 10);
    assert_eq!(db.checkpoint().unwrap(), 10);
}

// --- The social graph ---
//
// These events were defined in the domain and persisted nowhere: the backend
// matched them with `_ => {}` alongside chat and presence. A friend removed
// through the wire came back at the next restart, which is the failure the
// key-value catalog's refusal rule was written around.

use pes_world::ids::{GroupId, UserId};

#[test]
fn a_friendship_is_one_row_whichever_way_round_it_arrives() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[Event::FriendAdded {
            a: UserId(7),
            b: UserId(3),
        }],
    )
    .unwrap();
    // The same pair the other way about. One friendship, not two.
    db.apply(
        2,
        &[Event::FriendAdded {
            a: UserId(3),
            b: UserId(7),
        }],
    )
    .unwrap();

    assert_eq!(db.friends(3).unwrap(), vec![7]);
    assert_eq!(db.friends(7).unwrap(), vec![3]);
}

#[test]
fn removing_a_friend_survives_a_restart() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[Event::FriendAdded {
            a: UserId(1),
            b: UserId(2),
        }],
    )
    .unwrap();
    db.apply(
        2,
        &[Event::FriendRemoved {
            a: UserId(2),
            b: UserId(1),
        }],
    )
    .unwrap();
    assert!(
        db.friends(1).unwrap().is_empty(),
        "the friendship is gone from both ends"
    );
    assert!(db.friends(2).unwrap().is_empty());
}

/// Replay hands the backend work it already has. Doing it twice must equal
/// doing it once, and the checkpoint guard is not the only thing relied on.
#[test]
fn replaying_the_social_graph_changes_nothing() {
    let batch = [
        Event::FriendAdded {
            a: UserId(1),
            b: UserId(2),
        },
        Event::PlayerBlocked {
            by: UserId(1),
            target: UserId(9),
        },
        Event::GroupCreated {
            group: GroupId(4),
            by: UserId(1),
            name: "House".into(),
        },
        Event::GroupJoined {
            group: GroupId(4),
            user: UserId(2),
        },
    ];
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(1, &batch).unwrap();
    let before = (
        db.friends(1).unwrap(),
        db.blocked(1).unwrap(),
        db.group_members(4).unwrap(),
    );

    // Same sequence number: the checkpoint guard catches it.
    db.apply(1, &batch).unwrap();
    // A higher one: the statements themselves have to be idempotent.
    db.apply(2, &batch).unwrap();

    assert_eq!(before.0, db.friends(1).unwrap());
    assert_eq!(before.1, db.blocked(1).unwrap());
    assert_eq!(before.2, db.group_members(4).unwrap());
}

#[test]
fn blocking_is_not_symmetric() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[Event::PlayerBlocked {
            by: UserId(1),
            target: UserId(2),
        }],
    )
    .unwrap();
    assert_eq!(db.blocked(1).unwrap(), vec![2]);
    assert!(
        db.blocked(2).unwrap().is_empty(),
        "being blocked is not blocking"
    );

    db.apply(
        2,
        &[Event::PlayerUnblocked {
            by: UserId(1),
            target: UserId(2),
        }],
    )
    .unwrap();
    assert!(db.blocked(1).unwrap().is_empty());
}

/// The founder is a member of their own group. Leaving them out produced a
/// group whose owner did not appear in its member list.
#[test]
fn creating_a_group_puts_its_founder_in_it() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[Event::GroupCreated {
            group: GroupId(1),
            by: UserId(5),
            name: "House".into(),
        }],
    )
    .unwrap();
    assert_eq!(db.group_members(1).unwrap(), vec![5]);
    assert_eq!(db.groups_of(5).unwrap(), vec![1]);
}

#[test]
fn disbanding_a_group_empties_it_and_keeps_the_row() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            Event::GroupCreated {
                group: GroupId(1),
                by: UserId(5),
                name: "House".into(),
            },
            Event::GroupJoined {
                group: GroupId(1),
                user: UserId(6),
            },
        ],
    )
    .unwrap();
    db.apply(
        2,
        &[Event::GroupDisbanded {
            group: GroupId(1),
            by: UserId(5),
        }],
    )
    .unwrap();
    assert!(db.group_members(1).unwrap().is_empty());
    assert!(db.groups_of(6).unwrap().is_empty());
}

/// A self-friendship violates the `low < high` check. It must not take the
/// whole batch down with it: a failing batch stalls the projector for good.
#[test]
fn a_nonsensical_event_does_not_poison_the_batch() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            Event::FriendAdded {
                a: UserId(1),
                b: UserId(1),
            },
            Event::FriendAdded {
                a: UserId(1),
                b: UserId(2),
            },
        ],
    )
    .expect("the batch still applies");
    assert_eq!(db.friends(1).unwrap(), vec![2]);
}

/// A profile created on one connection is still there on the next one.
///
/// PES 2013 creates a player, disconnects, reconnects and asks for that player
/// by the id it was given. Before this was projected, the login path could only
/// invent a profile list, the invented id disagreed with the one the client
/// held, and the client was refused its own record.
#[test]
fn a_created_profile_outlives_the_connection_that_made_it() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[Event::ProfileCreated {
            profile: ProfileId(1971844236),
            user: UserId(42),
            name: "tester2".into(),
            slot: 0,
        }],
    )
    .unwrap();

    assert_eq!(
        db.profiles_of(42).unwrap(),
        vec![(1971844236, "tester2".to_string(), 0)],
        "the account owns the profile it created"
    );
    assert!(
        db.profiles_of(43).unwrap().is_empty(),
        "and no other account does"
    );
}

/// Slots count up per account, and a replayed event is not a second profile.
#[test]
fn a_second_profile_takes_the_next_slot_and_a_replay_takes_none() {
    let mut db = SqliteStorage::in_memory().unwrap();
    let first = Event::ProfileCreated {
        profile: ProfileId(1),
        user: UserId(42),
        name: "one".into(),
        slot: 0,
    };
    db.apply(1, std::slice::from_ref(&first)).unwrap();
    db.apply(
        2,
        &[Event::ProfileCreated {
            profile: ProfileId(2),
            user: UserId(42),
            name: "two".into(),
            slot: 1,
        }],
    )
    .unwrap();
    // The log is replayed past a checkpoint on startup, so this happens.
    db.apply(3, &[first]).unwrap();

    assert_eq!(
        db.profiles_of(42).unwrap(),
        vec![(1, "one".to_string(), 0), (2, "two".to_string(), 1)]
    );
}

/// Deleting a profile removes it, so a freed slot is free.
#[test]
fn a_deleted_profile_is_gone() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[Event::ProfileCreated {
            profile: ProfileId(9),
            user: UserId(1),
            name: "x".into(),
            slot: 0,
        }],
    )
    .unwrap();
    db.apply(
        2,
        &[Event::ProfileDeleted {
            profile: ProfileId(9),
            user: UserId(1),
        }],
    )
    .unwrap();

    assert!(db.profiles_of(1).unwrap().is_empty());
}

/// Every profile of every account comes back for seeding a new process's
/// World, which otherwise hands out ids from 1 again after a restart (observed:
/// a second PES 2013 account given profile 1, overwriting the first account's).
#[test]
fn every_stored_profile_is_listed_for_seeding() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[Event::ProfileCreated {
            profile: ProfileId(1),
            user: UserId(1),
            name: "a".into(),
            slot: 1,
        }],
    )
    .unwrap();
    db.apply(
        2,
        &[Event::ProfileCreated {
            profile: ProfileId(7),
            user: UserId(2),
            name: "b".into(),
            slot: 0,
        }],
    )
    .unwrap();
    let mut all = db.all_profiles().unwrap();
    all.sort();
    assert_eq!(all, vec![(1, "a".to_string()), (7, "b".to_string())]);
}
