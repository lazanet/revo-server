//! Follows, match rejects, public profiles and mail, projected and read back.
//!
//! Each reader here is what a start-up restore seeds the World from, so each
//! test ends by reading back what the events wrote. Replaying a batch must not
//! change the answer, because recovery replays the log from its start.

use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::Event;
use pes_world::ids::{MailId, ProfileId, UserId};
use pes_world::model::{MailFolder, RejectList};

#[test]
fn follows_and_their_locks_read_back() {
    let mut db = SqliteStorage::in_memory().unwrap();
    let batch = [
        Event::PlayerFollowed {
            by: UserId(1),
            target: UserId(2),
        },
        Event::PlayerFollowed {
            by: UserId(1),
            target: UserId(3),
        },
        Event::FollowLockChanged {
            by: UserId(1),
            target: UserId(2),
            locked: true,
        },
        Event::PlayerUnfollowed {
            by: UserId(1),
            target: UserId(3),
        },
    ];
    db.apply(1, &batch).unwrap();
    db.apply(1, &batch).unwrap();
    assert_eq!(db.all_follows().unwrap(), vec![(1, 2, true)]);
}

#[test]
fn match_rejects_read_back() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            Event::MatchRejectAdded {
                by: UserId(1),
                target: UserId(2),
                list: RejectList::Match,
            },
            Event::MatchRejectAdded {
                by: UserId(1),
                target: UserId(2),
                list: RejectList::Coop,
            },
            Event::MatchRejectAdded {
                by: UserId(1),
                target: UserId(3),
                list: RejectList::Match,
            },
        ],
    )
    .unwrap();
    db.apply(
        2,
        &[Event::MatchRejectRemoved {
            by: UserId(1),
            target: UserId(2),
            list: RejectList::Match,
        }],
    )
    .unwrap();
    let mut rows = db.all_match_rejects().unwrap();
    rows.sort();
    assert_eq!(
        rows,
        vec![(1, 2, RejectList::Coop), (1, 3, RejectList::Match)]
    );
}

#[test]
fn the_latest_public_profile_wins() {
    let mut db = SqliteStorage::in_memory().unwrap();
    let changed = |intro: &str| Event::PublicProfileChanged {
        profile: ProfileId(7),
        favourite_team: "t".into(),
        favourite_player: "p".into(),
        intro: intro.into(),
    };
    db.apply(1, &[changed("first")]).unwrap();
    db.apply(2, &[changed("second")]).unwrap();
    assert_eq!(
        db.all_public_profiles().unwrap(),
        vec![(7, "t".into(), "p".into(), "second".into())]
    );
}

#[test]
fn mail_keeps_each_ends_copy_until_both_delete() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            Event::ProfileCreated {
                profile: ProfileId(1),
                user: UserId(1),
                name: "alice".into(),
                slot: 0,
            },
            Event::ProfileCreated {
                profile: ProfileId(2),
                user: UserId(2),
                name: "bob".into(),
                slot: 0,
            },
            Event::MailSent {
                mail: MailId(5),
                from: ProfileId(1),
                to: ProfileId(2),
                subject: "hi".into(),
                body: "there".into(),
                sent_at: 42,
            },
        ],
    )
    .unwrap();
    db.apply(
        2,
        &[Event::MailDeleted {
            mail: MailId(5),
            folder: MailFolder::Inbox,
        }],
    )
    .unwrap();
    let mail = db.all_mail().unwrap();
    assert_eq!(mail.len(), 1);
    let m = &mail[0];
    assert_eq!((m.id, m.from, m.to, m.sent_at), (5, 1, 2, 42));
    assert_eq!((m.from_name.as_str(), m.to_name.as_str()), ("alice", "bob"));
    assert_eq!((m.in_inbox, m.in_sent), (false, true));

    db.apply(
        3,
        &[Event::MailDeleted {
            mail: MailId(5),
            folder: MailFolder::Sent,
        }],
    )
    .unwrap();
    assert!(
        db.all_mail().unwrap().is_empty(),
        "gone once neither end holds it"
    );
}
