//! A group's name and the requests waiting on it, as stored.
//!
//! Both are state a restart has to get back: a clan renamed by its owner, and
//! every application and invitation nobody has answered yet.

use pes_storage::storage::Storage;
use pes_storage_sqlite::{
    SqliteStorage, StoredGroupRequest, GROUP_REQUEST_APPLICATION, GROUP_REQUEST_INVITATION,
};
use pes_world::command::Event;
use pes_world::ids::{GroupId, UserId};

fn created(db: &mut SqliteStorage) {
    db.apply(
        1,
        &[Event::GroupCreated {
            group: GroupId(1),
            by: UserId(5),
            name: "House".into(),
        }],
    )
    .unwrap();
}

#[test]
fn a_rename_is_stored_and_a_change_without_one_keeps_the_name() {
    let mut db = SqliteStorage::in_memory().unwrap();
    created(&mut db);
    let details = |name: Option<&str>, comment: &str| Event::GroupDetailsChanged {
        group: GroupId(1),
        name: name.map(str::to_string),
        comment: comment.into(),
        recruiting: 1,
        recruit_comment: String::new(),
    };
    db.apply(2, &[details(Some("Home"), "friendly")]).unwrap();
    db.apply(3, &[details(None, "still friendly")]).unwrap();
    let group = &db.all_groups().unwrap()[0];
    assert_eq!(
        (group.name.as_str(), group.comment.as_str()),
        ("Home", "still friendly")
    );
    assert_eq!(db.group_name(1).unwrap().as_deref(), Some("Home"));
}

#[test]
fn an_old_log_record_without_a_name_still_reads() {
    let old =
        br#"{"GroupDetailsChanged":{"group":7,"comment":"x","recruiting":1,"recruit_comment":""}}"#;
    let event: Event = serde_json::from_slice(old).unwrap();
    assert_eq!(
        event,
        Event::GroupDetailsChanged {
            group: GroupId(7),
            name: None,
            comment: "x".into(),
            recruiting: 1,
            recruit_comment: String::new(),
        }
    );
}

#[test]
fn requests_are_kept_until_closed_and_dropped_with_their_group() {
    let mut db = SqliteStorage::in_memory().unwrap();
    created(&mut db);
    db.apply(
        2,
        &[
            Event::GroupApplied {
                group: GroupId(1),
                user: UserId(6),
                at: 100,
            },
            Event::GroupInvited {
                group: GroupId(1),
                by: UserId(5),
                user: UserId(7),
                at: 200,
            },
            Event::GroupInvited {
                group: GroupId(1),
                by: UserId(5),
                user: UserId(8),
                at: 300,
            },
        ],
    )
    .unwrap();
    db.apply(
        3,
        &[Event::GroupInvitationClosed {
            group: GroupId(1),
            user: UserId(8),
        }],
    )
    .unwrap();
    assert_eq!(
        db.group_requests().unwrap(),
        vec![
            StoredGroupRequest {
                group: 1,
                user: 6,
                kind: GROUP_REQUEST_APPLICATION,
                invited_by: None,
                at: 100,
            },
            StoredGroupRequest {
                group: 1,
                user: 7,
                kind: GROUP_REQUEST_INVITATION,
                invited_by: Some(5),
                at: 200,
            },
        ]
    );

    db.apply(
        4,
        &[Event::GroupApplicationClosed {
            group: GroupId(1),
            user: UserId(6),
        }],
    )
    .unwrap();
    assert_eq!(db.group_requests().unwrap().len(), 1);
    db.apply(
        5,
        &[Event::GroupDisbanded {
            group: GroupId(1),
            by: UserId(5),
        }],
    )
    .unwrap();
    assert!(db.group_requests().unwrap().is_empty());
}
