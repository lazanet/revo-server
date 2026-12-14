//! What a new process reads back to seed its World and its handlers.
//!
//! Everything here goes through a file and a reopen, because the failure it
//! guards against is a restart: a value written by one process and not found,
//! or found changed, by the next.

use pes_storage::storage::Storage;
use pes_storage_sqlite::{SqliteStorage, StoredGroup, StoredProfile, StoredProfileData};
use pes_world::command::Event;
use pes_world::ids::{GroupId, MatchId, ProfileId, UserId};

fn fields(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn saved(profile: i32, key: &str, pairs: &[(&str, &str)]) -> Event {
    Event::ProfileDataSaved {
        profile: ProfileId(profile),
        key: key.into(),
        fields: fields(pairs),
    }
}

#[test]
fn a_saved_record_survives_reopening_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pes.db");
    {
        let mut db = SqliteStorage::open(&path).unwrap();
        db.apply(
            1,
            &[saved(
                7,
                "pes2021.quickmatch",
                &[("ping_level", "3"), ("is_league", "0")],
            )],
        )
        .unwrap();
    }
    let db = SqliteStorage::open(&path).unwrap();
    assert_eq!(
        db.all_profile_data().unwrap(),
        vec![StoredProfileData {
            profile: 7,
            key: "pes2021.quickmatch".into(),
            // In the order the client sent them.
            fields: fields(&[("ping_level", "3"), ("is_league", "0")]),
        }],
    );
}

#[test]
fn a_later_save_replaces_the_earlier_one_and_other_keys_are_kept() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(1, &[saved(7, "pes2013.quickmatch", &[("is_rating", "1")])])
        .unwrap();
    db.apply(2, &[saved(7, "pes2013.playerprofile", &[("intro", "hi")])])
        .unwrap();
    db.apply(3, &[saved(7, "pes2013.quickmatch", &[("is_rating", "0")])])
        .unwrap();

    assert_eq!(
        db.profile_data(7, "pes2013.quickmatch").unwrap(),
        Some(fields(&[("is_rating", "0")]))
    );
    assert_eq!(
        db.profile_data(7, "pes2013.playerprofile").unwrap(),
        Some(fields(&[("intro", "hi")]))
    );
    assert_eq!(db.profile_data(8, "pes2013.quickmatch").unwrap(), None);
}

/// Recovery re-offers what the database has. The same record applied again,
/// past the checkpoint guard, is still one record.
#[test]
fn replaying_a_saved_record_is_idempotent() {
    let event = saved(7, "k", &[("a", "1")]);
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(1, std::slice::from_ref(&event)).unwrap();
    db.apply(2, std::slice::from_ref(&event)).unwrap();
    assert_eq!(db.all_profile_data().unwrap().len(), 1);
}

#[test]
fn deleting_a_profile_deletes_its_records() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            Event::ProfileCreated {
                profile: ProfileId(7),
                user: UserId(1),
                name: "a".into(),
                slot: 0,
            },
            saved(7, "k", &[("a", "1")]),
        ],
    )
    .unwrap();
    db.apply(
        2,
        &[Event::ProfileDeleted {
            profile: ProfileId(7),
            user: UserId(1),
        }],
    )
    .unwrap();
    assert!(db.all_profile_data().unwrap().is_empty());
}

/// An id handed out twice must not move a player to another account. Before
/// the World was seeded from this table after replay, a log ahead of the
/// database could do exactly that.
#[test]
fn a_profile_id_is_never_reassigned_to_another_account() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[Event::ProfileCreated {
            profile: ProfileId(3),
            user: UserId(10),
            name: "first".into(),
            slot: 0,
        }],
    )
    .unwrap();
    db.apply(
        2,
        &[Event::ProfileCreated {
            profile: ProfileId(3),
            user: UserId(20),
            name: "second".into(),
            slot: 0,
        }],
    )
    .unwrap();

    assert_eq!(
        db.profiles_of(10).unwrap(),
        vec![(3, "first".to_string(), 0)]
    );
    assert!(db.profiles_of(20).unwrap().is_empty());
    // And the other account cannot delete it either.
    db.apply(
        3,
        &[Event::ProfileDeleted {
            profile: ProfileId(3),
            user: UserId(20),
        }],
    )
    .unwrap();
    assert_eq!(db.profiles_of(10).unwrap().len(), 1);
}

#[test]
fn every_profile_is_listed_with_its_owner() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            Event::ProfileCreated {
                profile: ProfileId(1),
                user: UserId(5),
                name: "a".into(),
                slot: 0,
            },
            Event::ProfileCreated {
                profile: ProfileId(2),
                user: UserId(6),
                name: "b".into(),
                slot: 0,
            },
        ],
    )
    .unwrap();
    assert_eq!(
        db.all_profile_owners().unwrap(),
        vec![
            StoredProfile {
                profile: 1,
                user: 5,
                name: "a".into(),
                slot: 0
            },
            StoredProfile {
                profile: 2,
                user: 6,
                name: "b".into(),
                slot: 0
            },
        ],
    );
}

#[test]
fn the_social_graph_is_listed_for_seeding() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            Event::FriendAdded {
                a: UserId(9),
                b: UserId(2),
            },
            Event::FriendAdded {
                a: UserId(3),
                b: UserId(4),
            },
            Event::FriendRemoved {
                a: UserId(4),
                b: UserId(3),
            },
            Event::PlayerBlocked {
                by: UserId(2),
                target: UserId(7),
            },
        ],
    )
    .unwrap();
    assert_eq!(
        db.all_friends().unwrap(),
        vec![(2, 9)],
        "stored once, as the ordered pair"
    );
    assert_eq!(db.all_blocks().unwrap(), vec![(2, 7)]);
}

#[test]
fn groups_are_listed_with_their_members_roles_and_details() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            Event::GroupCreated {
                group: GroupId(4),
                by: UserId(1),
                name: "House".into(),
            },
            Event::GroupJoined {
                group: GroupId(4),
                user: UserId(2),
            },
            Event::GroupDetailsChanged {
                group: GroupId(4),
                name: None,
                comment: "welcome".into(),
                recruiting: 1,
                recruit_comment: "join us".into(),
            },
            // A handover: the new leader's change is the one that moves the owner.
            Event::GroupRoleChanged {
                group: GroupId(4),
                user: UserId(2),
                role: 3,
            },
            Event::GroupRoleChanged {
                group: GroupId(4),
                user: UserId(1),
                role: 2,
            },
            Event::GroupMatchCounted {
                group: GroupId(4),
                matches: 3,
            },
        ],
    )
    .unwrap();
    assert_eq!(
        db.all_groups().unwrap(),
        vec![StoredGroup {
            group: 4,
            name: "House".into(),
            owner: 2,
            comment: "welcome".into(),
            recruiting: 1,
            recruit_comment: "join us".into(),
            matches: 3,
        }],
    );
    assert_eq!(db.all_group_members().unwrap(), vec![(4, 1, 2), (4, 2, 3)]);
}

/// The World closes a group its last member leaves; storage must not bring it
/// back as an empty group, and its id must still count as used.
#[test]
fn a_group_its_last_member_left_is_not_listed_and_its_id_stays_used() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            Event::GroupCreated {
                group: GroupId(6),
                by: UserId(1),
                name: "Gone".into(),
            },
            Event::GroupLeft {
                group: GroupId(6),
                user: UserId(1),
            },
        ],
    )
    .unwrap();
    assert!(db.all_groups().unwrap().is_empty());
    assert!(db.all_group_members().unwrap().is_empty());
    assert_eq!(db.max_group_id().unwrap(), 6);
}

/// A group created under an id storage already holds for another group does
/// not overwrite it.
#[test]
fn a_stored_group_is_not_overwritten_by_a_reused_id() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[Event::GroupCreated {
            group: GroupId(1),
            by: UserId(1),
            name: "First".into(),
        }],
    )
    .unwrap();
    db.apply(
        2,
        &[Event::GroupCreated {
            group: GroupId(1),
            by: UserId(2),
            name: "Second".into(),
        }],
    )
    .unwrap();
    let groups = db.all_groups().unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].name, "First");
    assert_eq!(db.all_group_members().unwrap(), vec![(1, 1, 3)]);
}

#[test]
fn the_highest_match_id_is_reported() {
    let mut db = SqliteStorage::in_memory().unwrap();
    assert_eq!(db.max_match_id().unwrap(), 0);
    db.apply(
        1,
        &[Event::MatchCompleted {
            match_id: MatchId(12),
            home: ProfileId(1),
            away: ProfileId(2),
            score: (1, 0),
            record: None,
        }],
    )
    .unwrap();
    assert_eq!(db.max_match_id().unwrap(), 12);
}

/// Builds before roles were recorded wrote every membership as 0, which the
/// World reads as "not in a group". Reopening repairs them from the owner.
#[test]
fn memberships_stored_without_a_role_are_repaired_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pes.db");
    {
        let mut db = SqliteStorage::open(&path).unwrap();
        db.apply(
            1,
            &[
                Event::GroupCreated {
                    group: GroupId(2),
                    by: UserId(1),
                    name: "Old".into(),
                },
                Event::GroupJoined {
                    group: GroupId(2),
                    user: UserId(5),
                },
            ],
        )
        .unwrap();
    }
    {
        let conn = rusqlite_open(&path);
        conn.execute("UPDATE group_members SET role = 0", [])
            .unwrap();
    }
    let db = SqliteStorage::open(&path).unwrap();
    assert_eq!(db.all_group_members().unwrap(), vec![(2, 1, 3), (2, 5, 1)]);
}

fn rusqlite_open(path: &std::path::Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).unwrap()
}
