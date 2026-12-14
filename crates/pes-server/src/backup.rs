//! Online SQLite backups: on a schedule, with rotation, and by hand.
//!
//! One call away from `pes_storage_sqlite::backup_to`, which does the actual
//! work (`VACUUM INTO`, consistent under a live writer because that is
//! SQLite's own guarantee for that statement - see its doc comment). This
//! module is only the scheduling, the naming, and deleting what rotation
//! says to.
//!
//! # What a backup here is a snapshot of, and what it is not
//!
//! `config.database` is the projection the event log (`crate::durability`)
//! feeds; the log is the actual durability boundary. A backup taken here is a
//! consistent snapshot of the projection as of the moment it ran, which is
//! everything up to the database's last synced checkpoint - not necessarily
//! everything the log holds, since the log may be ahead of the database by
//! whatever has not been projected and synced yet (normally a few turns'
//! worth; see `crate::durability::compact_if_due`). Restoring from a backup
//! therefore loses at most that gap, never more, and the log itself (kept
//! separately, see [`Self::event_log`] usage in `main.rs`) is what an operator
//! who wants zero loss also copies. See `docs/operations.md` for the restore
//! procedure this implies.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A backup's filename: `pes-<unix-seconds>.db`.
///
/// Epoch seconds sort the same as text as they do as numbers for as long as
/// they stay ten digits, which is true until the year 2286 - a **chosen**
/// naming scheme, not a format anything reads back structurally; rotation
/// only needs "oldest first" and a human needs "when was this taken", and a
/// raw timestamp answers both without pulling in a date-formatting
/// dependency this project otherwise has no use for.
fn backup_name(at: SystemTime) -> String {
    let secs = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    format!("pes-{secs:010}.db")
}

/// Take a snapshot of `database` into `dir`, then delete the oldest backups
/// in `dir` past `keep`.
///
/// `keep = 0` means unlimited: nothing is ever deleted. Returns the path just
/// written.
pub fn backup_now(database: &str, dir: &Path, keep: usize) -> std::io::Result<PathBuf> {
    let dest = dir.join(backup_name(SystemTime::now()));
    pes_storage_sqlite::backup_to(database, &dest)
        .map_err(|e| std::io::Error::other(format!("backup: {e}")))?;
    rotate(dir, keep)?;
    Ok(dest)
}

/// Modification time of `path`, or `None` when it does not exist.
fn mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The newest `pes-*.db` in `dir` by name, which is by age.
fn newest_backup(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("pes-") && n.ends_with(".db"))
        })
        .max()
}

/// True when the newest backup in `dir` was written after the last write to
/// `database` or its SQLite log (`-wal`), so another copy would be identical.
///
/// Compares modification times, which is cheap and errs toward copying: a
/// checkpoint rewrites the file without changing its content and costs one
/// redundant backup, while a missed write cannot happen, because a commit
/// touches the `-wal` file before it returns. No backup in `dir` is never
/// "unchanged". Survives a restart, since it reads the files and keeps no
/// state.
pub fn unchanged_since_last_backup(database: &str, dir: &Path) -> bool {
    let Some(backup) = newest_backup(dir).and_then(|p| mtime(&p)) else {
        return false;
    };
    let wal = format!("{database}-wal");
    [mtime(Path::new(database)), mtime(Path::new(&wal))]
        .into_iter()
        .flatten()
        .all(|written| written <= backup)
}

/// [`backup_now`], unless nothing was written since the last backup. Returns
/// `None` for a skipped one, which costs no I/O beyond three `stat` calls and
/// a directory listing.
pub fn backup_if_changed(
    database: &str,
    dir: &Path,
    keep: usize,
) -> std::io::Result<Option<PathBuf>> {
    if unchanged_since_last_backup(database, dir) {
        return Ok(None);
    }
    backup_now(database, dir, keep).map(Some)
}

/// Delete the oldest `pes-*.db` files in `dir` past `keep`, by filename -
/// which is by age, since [`backup_name`] is monotonic in the clock. Any
/// other file in the directory is left alone: an operator may keep other
/// things beside these.
fn rotate(dir: &Path, keep: usize) -> std::io::Result<()> {
    if keep == 0 {
        return Ok(());
    }
    let mut backups: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("pes-") && n.ends_with(".db"))
        })
        .collect();
    backups.sort();
    let excess = backups.len().saturating_sub(keep);
    for old in &backups[..excess] {
        if let Err(e) = std::fs::remove_file(old) {
            // Rotation failing to delete one file is not a reason to fail the
            // backup that just succeeded; it is reported so a full disk does
            // not go unnoticed.
            tracing::warn!(path = %old.display(), error = %e, "could not remove a rotated backup");
        } else {
            tracing::info!(path = %old.display(), "rotated out an old backup");
        }
    }
    Ok(())
}

/// Run [`backup_now`] every `interval`, for as long as the process lives.
///
/// Spawned once, from `main.rs`, when a deployment configures a backup
/// directory and a nonzero interval; off (nothing spawned) otherwise, which
/// is the default - an operator who wants none configured pays for none. The
/// first backup runs after the first interval, not immediately: a process
/// that is about to be replaced during a rolling restart should not spend its
/// first seconds vacuuming a multi-hundred-megabyte database it may exit
/// again before finishing.
/// `on_success` is how a caller learns a backup finished, without this module
/// needing to know what a caller does with that (`crate::metrics::Status`
/// records it for `/metrics`; a test can just push to a `Vec`).
pub fn spawn_scheduled(
    database: String,
    dir: PathBuf,
    keep: usize,
    interval: Duration,
    on_success: impl Fn(SystemTime) + Send + Sync + 'static,
) {
    if interval.is_zero() {
        return;
    }
    tokio::spawn(async move {
        // `interval` fires its first tick at once, which would vacuum the whole
        // database on every start; the first backup is one interval away.
        let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            match tokio::task::spawn_blocking({
                let database = database.clone();
                let dir = dir.clone();
                move || backup_if_changed(&database, &dir, keep)
            })
            .await
            {
                Ok(Ok(Some(path))) => {
                    tracing::info!(path = %path.display(), "scheduled backup written");
                    on_success(SystemTime::now());
                }
                // The newest backup is still current, so it counts as taken.
                Ok(Ok(None)) => {
                    tracing::debug!("nothing written since the last backup; skipped");
                    on_success(SystemTime::now());
                }
                Ok(Err(e)) => tracing::error!(error = %e, "scheduled backup failed"),
                Err(e) => tracing::error!(error = %e, "scheduled backup task panicked"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_storage::storage::Storage;
    use pes_storage_sqlite::SqliteStorage;
    use pes_world::command::Event;
    use pes_world::ids::{ProfileId, UserId};

    fn a_database(dir: &Path) -> String {
        let path = dir.join("pes.db");
        let mut db = SqliteStorage::open(&path).expect("opened");
        db.apply(
            1,
            &[Event::ProfileCreated {
                profile: ProfileId(1),
                user: UserId(1),
                name: "alice".into(),
                slot: 0,
            }],
        )
        .expect("applied");
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn a_manual_backup_is_a_readable_snapshot() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let database = a_database(dir.path());
        let backups = dir.path().join("backups");
        std::fs::create_dir_all(&backups).expect("made the backup dir");

        let written = backup_now(&database, &backups, 0).expect("backed up");
        let restored = SqliteStorage::open(&written).expect("the backup opens");
        assert_eq!(restored.all_profile_owners().expect("readable").len(), 1);
    }

    /// Rotation keeps the newest `keep` and deletes the rest, leaving an
    /// unrelated file in the directory untouched.
    #[test]
    fn rotation_keeps_only_the_newest() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let backups = dir.path();
        for secs in [100u64, 200, 300, 400] {
            let name = backup_name(UNIX_EPOCH + Duration::from_secs(secs));
            std::fs::write(backups.join(name), b"x").expect("wrote a stand-in backup");
        }
        std::fs::write(backups.join("notes.txt"), b"keep me").expect("wrote an unrelated file");

        rotate(backups, 2).expect("rotated");

        let mut left: Vec<String> = std::fs::read_dir(backups)
            .expect("read")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            vec!["notes.txt", "pes-0000000300.db", "pes-0000000400.db"]
        );
    }

    #[test]
    fn keep_zero_deletes_nothing() {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(
            dir.path()
                .join(backup_name(UNIX_EPOCH + Duration::from_secs(1))),
            b"x",
        )
        .expect("wrote a stand-in backup");
        rotate(dir.path(), 0).expect("rotated");
        assert_eq!(std::fs::read_dir(dir.path()).expect("read").count(), 1);
    }

    fn write_another_profile(database: &str, seq: u64) {
        let mut db = SqliteStorage::open(database).expect("opened");
        db.apply(
            seq,
            &[Event::ProfileCreated {
                profile: ProfileId(seq as i32),
                user: UserId(seq as u32),
                name: format!("player{seq}"),
                slot: 0,
            }],
        )
        .expect("applied");
    }

    /// An idle database costs no second copy, and a write brings the next
    /// backup back.
    #[test]
    fn a_backup_is_skipped_until_something_is_written() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let database = a_database(dir.path());
        let backups = dir.path().join("backups");
        std::fs::create_dir_all(&backups).expect("made the backup dir");

        assert!(!unchanged_since_last_backup(&database, &backups));
        let first = backup_if_changed(&database, &backups, 0).expect("backed up");
        assert!(first.is_some(), "no backup yet");
        assert!(unchanged_since_last_backup(&database, &backups));
        assert_eq!(
            backup_if_changed(&database, &backups, 0).expect("checked"),
            None
        );
        assert_eq!(std::fs::read_dir(&backups).expect("read").count(), 1);

        // Past the clock tick that stamped the backup, and into the next
        // second so the new file has its own name.
        std::thread::sleep(Duration::from_millis(1100));
        write_another_profile(&database, 2);
        let second = backup_if_changed(&database, &backups, 0).expect("backed up");
        assert!(second.is_some(), "a write since the last backup");
        assert_eq!(std::fs::read_dir(&backups).expect("read").count(), 2);
    }

    /// `interval` fires at once; a backup at every start would vacuum the whole
    /// database on every restart.
    #[tokio::test(start_paused = true)]
    async fn the_first_scheduled_backup_is_an_interval_away() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let database = a_database(dir.path());
        let backups = dir.path().join("backups");
        std::fs::create_dir_all(&backups).expect("made the backup dir");
        let taken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = taken.clone();
        spawn_scheduled(
            database,
            backups.clone(),
            0,
            Duration::from_secs(3600),
            move |_| {
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            },
        );
        tokio::time::sleep(Duration::from_secs(1800)).await;
        assert_eq!(taken.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(std::fs::read_dir(&backups).expect("read").count(), 0);
        tokio::time::sleep(Duration::from_secs(1900)).await;
        for _ in 0..500 {
            if taken.load(std::sync::atomic::Ordering::SeqCst) > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            tokio::task::yield_now().await;
        }
        assert_eq!(taken.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(std::fs::read_dir(&backups).expect("read").count(), 1);
    }
}
