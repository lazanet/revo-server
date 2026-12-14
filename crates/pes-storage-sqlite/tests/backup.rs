//! `backup_to` produces a file-backed snapshot a fresh process can open and
//! read back, and refuses to clobber one that already exists (the caller's
//! job is to name a fresh path, not this function's to decide which is
//! newer).

use pes_storage::storage::Storage;
use pes_storage_sqlite::{backup_to, SqliteStorage};
use pes_world::command::Event;
use pes_world::ids::{ProfileId, UserId};

fn created(profile: i32, user: u32, name: &str) -> Event {
    Event::ProfileCreated {
        profile: ProfileId(profile),
        user: UserId(user),
        name: name.into(),
        slot: 0,
    }
}

#[test]
fn a_backup_holds_what_was_written_before_it_ran() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let database = dir.path().join("pes.db");
    {
        let mut db = SqliteStorage::open(&database).expect("opened");
        db.apply(1, &[created(1, 10, "alice")]).expect("applied");
    }

    let dest = dir.path().join("backups").join("pes-1.db");
    backup_to(&database, &dest).expect("backed up");
    assert!(dest.exists());

    let restored = SqliteStorage::open(&dest).expect("the backup opens");
    let profiles = restored.all_profile_owners().expect("readable");
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].name, "alice");
}

#[test]
fn a_backup_never_overwrites_an_existing_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let database = dir.path().join("pes.db");
    SqliteStorage::open(&database).expect("opened");

    let dest = dir.path().join("pes-1.db");
    std::fs::write(&dest, b"not a database").expect("wrote a placeholder");
    assert!(
        backup_to(&database, &dest).is_err(),
        "VACUUM INTO must refuse an existing destination"
    );
}
