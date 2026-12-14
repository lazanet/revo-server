//! Durability tests.
//!
//! The crash-recovery cases matter most. A write-ahead log that returns a
//! half-written record as data is worse than no log at all, because the corruption
//! is then indistinguishable from real state.

use std::sync::Arc;

use pes_storage::storage::MemoryStorage;
use pes_storage::{Projector, ProjectorConfig, SyncPolicy, Wal};
use pes_world::command::Event;
use pes_world::ids::{LobbyId, MatchId, ProfileId, RoomId};

fn temp_path(name: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().expect("temp dir");
    let path = dir.path().join(name);
    (dir, path)
}

fn event(n: i32) -> Event {
    Event::PlayerOnline {
        profile: ProfileId(n),
    }
}

// --- Write-ahead log ------------------------------------------------------

#[test]
fn a_missing_log_replays_as_empty() {
    // First start must need no special case.
    let (_d, path) = temp_path("absent.wal");
    let replay = Wal::replay(&path).unwrap();
    assert!(replay.records.is_empty());
    assert!(!replay.truncated);
    assert_eq!(replay.valid_len, 0);
}

#[test]
fn records_round_trip_through_a_replay() {
    let (_d, path) = temp_path("basic.wal");
    let (mut wal, _) = Wal::open(&path, SyncPolicy::Always).unwrap();
    for i in 0..5u8 {
        assert_eq!(wal.append(&[i, i, i]).unwrap(), i as u64 + 1);
    }
    wal.sync().unwrap();

    let replay = Wal::replay(&path).unwrap();
    assert_eq!(replay.records.len(), 5);
    assert!(!replay.truncated);
    assert_eq!(replay.records[0].seq, 1);
    assert_eq!(replay.records[4].payload, vec![4, 4, 4]);
    assert_eq!(replay.last_seq(), Some(5));
}

#[test]
fn sequence_numbers_continue_across_a_reopen() {
    // Restarting must not renumber, or a backend's checkpoint becomes meaningless.
    let (_d, path) = temp_path("resume.wal");
    {
        let (mut wal, _) = Wal::open(&path, SyncPolicy::Always).unwrap();
        wal.append(b"a").unwrap();
        wal.append(b"b").unwrap();
    }
    let (wal, replay) = Wal::open(&path, SyncPolicy::Always).unwrap();
    assert_eq!(replay.records.len(), 2);
    assert_eq!(wal.next_seq(), 3);
}

#[test]
fn a_torn_tail_is_reported_and_not_returned_as_data() {
    // The crash case: the process died part-way through an append.
    let (_d, path) = temp_path("torn.wal");
    {
        let (mut wal, _) = Wal::open(&path, SyncPolicy::Always).unwrap();
        wal.append(b"first").unwrap();
        wal.append(b"second").unwrap();
        wal.sync().unwrap();
    }

    // Chop the last few bytes off, as an interrupted write would.
    let len = std::fs::metadata(&path).unwrap().len();
    let f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.set_len(len - 3).unwrap();
    drop(f);

    let replay = Wal::replay(&path).unwrap();
    assert!(replay.truncated, "a short tail must be flagged");
    assert_eq!(replay.records.len(), 1, "only the intact record");
    assert_eq!(replay.records[0].payload, b"first".to_vec());
}

#[test]
fn opening_truncates_a_torn_tail_so_appends_stay_aligned() {
    // Appending after a partial record would corrupt every later replay, so open
    // must clean up rather than merely report.
    let (_d, path) = temp_path("heal.wal");
    {
        let (mut wal, _) = Wal::open(&path, SyncPolicy::Always).unwrap();
        wal.append(b"keep").unwrap();
        wal.append(b"lose").unwrap();
        wal.sync().unwrap();
    }
    let len = std::fs::metadata(&path).unwrap().len();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(len - 2)
        .unwrap();

    let (mut wal, replay) = Wal::open(&path, SyncPolicy::Always).unwrap();
    assert!(replay.truncated);
    assert_eq!(
        wal.next_seq(),
        2,
        "next append reuses the lost sequence number"
    );
    wal.append(b"new").unwrap();
    wal.sync().unwrap();

    let after = Wal::replay(&path).unwrap();
    assert!(!after.truncated, "log should be clean again");
    assert_eq!(after.records.len(), 2);
    assert_eq!(after.records[1].payload, b"new".to_vec());
}

#[test]
fn a_corrupt_payload_stops_the_replay() {
    // Bit rot in the middle. Everything after a damaged record is untrustworthy, so
    // replay stops rather than skipping past it.
    let (_d, path) = temp_path("corrupt.wal");
    {
        let (mut wal, _) = Wal::open(&path, SyncPolicy::Always).unwrap();
        wal.append(b"good").unwrap();
        wal.append(b"bad!").unwrap();
        wal.append(b"also").unwrap();
        wal.sync().unwrap();
    }

    let mut bytes = std::fs::read(&path).unwrap();
    // First record occupies 16 header + 4 payload bytes; flip a byte in the second.
    let second_payload = 16 + 4 + 16;
    bytes[second_payload] ^= 0xff;
    std::fs::write(&path, &bytes).unwrap();

    let replay = Wal::replay(&path).unwrap();
    assert!(replay.truncated);
    assert_eq!(replay.records.len(), 1);
    assert_eq!(replay.records[0].payload, b"good".to_vec());
}

/// An empty payload is how a compacted log marks its floor, so it cannot be
/// data as well.
#[test]
fn an_empty_payload_is_refused() {
    let (_d, path) = temp_path("empty.wal");
    let (mut wal, _) = Wal::open(&path, SyncPolicy::Always).unwrap();
    assert!(matches!(
        wal.append(b""),
        Err(pes_storage::WalError::EmptyPayload)
    ));
    assert_eq!(
        wal.append(b"x").unwrap(),
        1,
        "a refused append takes no number"
    );
    wal.sync().unwrap();
    let replay = Wal::replay(&path).unwrap();
    assert_eq!(replay.records.len(), 1);
    assert!(!replay.truncated);
}

// --- Compaction -----------------------------------------------------------

fn log_of(path: &std::path::Path, n: u8) -> Wal {
    let (mut wal, _) = Wal::open(path, SyncPolicy::Always).unwrap();
    for i in 1..=n {
        wal.append(&[i]).unwrap();
    }
    wal
}

/// Records a backend already holds are dropped, the rest stay, and the file
/// shrinks to match.
#[test]
fn compaction_keeps_only_what_is_past_the_checkpoint() {
    let (_d, path) = temp_path("compact.wal");
    let mut wal = log_of(&path, 10);
    let before = wal.len();
    assert_eq!(wal.compact(7).unwrap(), 3);
    assert!(wal.len() < before);
    assert_eq!(wal.len(), std::fs::metadata(&path).unwrap().len());

    let replay = Wal::replay(&path).unwrap();
    assert_eq!(replay.floor, 7);
    assert_eq!(
        replay.records.iter().map(|r| r.seq).collect::<Vec<_>>(),
        vec![8, 9, 10]
    );
    assert!(!replay.truncated);
}

/// The property compaction must not break: a backend's checkpoint is a
/// sequence number, so numbering continues past everything ever issued, even
/// once none of it is left in the file.
#[test]
fn numbering_survives_compacting_everything_away() {
    let (_d, path) = temp_path("floor.wal");
    {
        let mut wal = log_of(&path, 5);
        assert_eq!(wal.compact(5).unwrap(), 0);
        assert_eq!(
            wal.append(b"six").unwrap(),
            6,
            "the open log keeps counting"
        );
    }
    let (mut wal, replay) = Wal::open(&path, SyncPolicy::Always).unwrap();
    assert_eq!(replay.floor, 5);
    assert_eq!(replay.records.len(), 1);
    assert_eq!(wal.next_seq(), 7);

    wal.compact(6).unwrap();
    drop(wal);
    let (wal, replay) = Wal::open(&path, SyncPolicy::Always).unwrap();
    assert!(replay.records.is_empty());
    assert_eq!(
        wal.next_seq(),
        7,
        "a reopened, fully compacted log still counts on"
    );
}

/// A checkpoint past anything the log issued is clamped, not written as a
/// floor the log never reached.
#[test]
fn compaction_is_clamped_to_what_was_issued() {
    let (_d, path) = temp_path("clamp.wal");
    let mut wal = log_of(&path, 3);
    wal.compact(100).unwrap();
    assert_eq!(wal.next_seq(), 4);
    assert_eq!(Wal::replay(&path).unwrap().floor, 3);
}

/// A backend ahead of the log - a log deleted or replaced under it - moves
/// the numbering on, so new records are not taken for ones already stored.
#[test]
fn a_log_can_be_numbered_past_a_backends_checkpoint() {
    let (_d, path) = temp_path("advance.wal");
    let (mut wal, _) = Wal::open(&path, SyncPolicy::Always).unwrap();
    wal.advance_past(40);
    assert_eq!(wal.append(b"x").unwrap(), 41);
    wal.advance_past(10);
    assert_eq!(wal.append(b"y").unwrap(), 42, "never moves backwards");
}

#[test]
fn deferred_sync_still_persists() {
    // The Raspberry Pi default. Data must survive a clean close even when no fsync
    // was forced during the run.
    let (_d, path) = temp_path("deferred.wal");
    {
        let (mut wal, _) = Wal::open(&path, SyncPolicy::EveryN(1000)).unwrap();
        for i in 0..10u8 {
            wal.append(&[i]).unwrap();
            wal.maybe_sync().unwrap();
        }
        wal.sync().unwrap();
    }
    assert_eq!(Wal::replay(&path).unwrap().records.len(), 10);
}

#[test]
fn a_sync_with_nothing_appended_does_no_work() {
    let (_d, path) = temp_path("idle.wal");
    let (mut wal, _) = Wal::open(&path, SyncPolicy::EveryN(32)).unwrap();
    assert_eq!(wal.unsynced(), 0);
    wal.sync().unwrap();
    wal.append(&[1]).unwrap();
    wal.maybe_sync().unwrap();
    assert_eq!(wal.unsynced(), 1, "below the threshold, not forced");
    wal.sync().unwrap();
    assert_eq!(wal.unsynced(), 0);
    // A second sync, as the drain makes on shutdown, finds nothing to do and
    // the record is still there.
    wal.sync().unwrap();
    assert_eq!(wal.unsynced(), 0);
    assert_eq!(Wal::replay(&path).unwrap().records.len(), 1);
}

// --- Projector ------------------------------------------------------------

#[test]
fn events_are_applied_in_batches_not_one_at_a_time() {
    // Batching is a requirement, not a nicety: the target backend is SQLite on an SD
    // card, where per-event transactions would dominate everything.
    let store = Arc::new(MemoryStorage::new());
    let mut p = Projector::new(
        store.clone(),
        ProjectorConfig {
            max_batch: 10,
            max_queue: 1000,
        },
    );

    for i in 0..30 {
        p.push(i + 1, event(i as i32));
    }
    assert_eq!(p.flush_all().unwrap(), 30);

    assert_eq!(store.events().len(), 30);
    assert_eq!(
        store.apply_calls(),
        3,
        "30 events should be 3 batches of 10"
    );
    assert_eq!(p.confirmed(), 30);
}

#[test]
fn a_partial_batch_flushes() {
    let store = Arc::new(MemoryStorage::new());
    let mut p = Projector::new(
        store.clone(),
        ProjectorConfig {
            max_batch: 10,
            max_queue: 100,
        },
    );
    p.push(1, event(1));
    p.push(2, event(2));
    assert!(!p.should_flush());
    assert_eq!(p.flush().unwrap(), 2);
    assert_eq!(store.events().len(), 2);
}

#[test]
fn an_offline_backend_costs_nothing_and_recovers() {
    // The property the whole arrangement exists for: losing the database must not
    // stop the server, and the work must still be there when it returns.
    let store = Arc::new(MemoryStorage::new());
    let mut p = Projector::new(
        store.clone(),
        ProjectorConfig {
            max_batch: 5,
            max_queue: 100,
        },
    );

    store.set_offline(Some("connection refused"));
    for i in 0..8 {
        p.push(i + 1, event(i as i32));
    }
    assert!(p.flush().is_err());
    assert_eq!(p.queued(), 8, "failed events must stay queued");
    assert_eq!(p.confirmed(), 0);
    assert!(p.failures() >= 1);

    store.set_offline(None);
    assert_eq!(p.flush_all().unwrap(), 8);
    assert_eq!(store.events().len(), 8);
    assert_eq!(p.queued(), 0);
}

#[test]
fn a_backend_that_already_has_events_is_not_sent_them_again() {
    // Replaying the log after a crash re-offers events the backend already stored.
    // Resuming from its checkpoint is what makes that safe.
    let store = Arc::new(MemoryStorage::new());
    {
        let mut p = Projector::new(store.clone(), ProjectorConfig::default());
        for i in 0..5 {
            p.push(i + 1, event(i as i32));
        }
        p.flush_all().unwrap();
    }
    let before = store.events().len();

    // A fresh projector over the same backend, replaying the whole log.
    let mut p = Projector::new(store.clone(), ProjectorConfig::default());
    assert_eq!(
        p.confirmed(),
        5,
        "should resume from the backend's checkpoint"
    );
    for i in 0..5 {
        p.push(i + 1, event(i as i32));
    }
    assert_eq!(p.queued(), 0, "already-stored events should not be queued");
    assert_eq!(p.flush_all().unwrap(), 0);
    assert_eq!(store.events().len(), before, "no duplicates");
}

#[test]
fn the_queue_is_bounded_when_the_backend_stays_down() {
    // A backend down for hours must not grow the queue without limit. The log still
    // holds the events, so dropping from the queue loses nothing durable.
    let store = Arc::new(MemoryStorage::new());
    store.set_offline(Some("down"));
    let mut p = Projector::new(
        store.clone(),
        ProjectorConfig {
            max_batch: 10,
            max_queue: 50,
        },
    );

    for i in 0..500 {
        p.push(i + 1, event(i as i32));
    }
    assert_eq!(p.queued(), 50);
    assert_eq!(p.dropped(), 450);
}

#[test]
fn flush_all_reports_partial_progress_on_failure() {
    let store = Arc::new(MemoryStorage::new());
    let mut p = Projector::new(
        store.clone(),
        ProjectorConfig {
            max_batch: 5,
            max_queue: 100,
        },
    );
    for i in 0..5 {
        p.push(i + 1, event(i as i32));
    }
    p.flush_all().unwrap();

    store.set_offline(Some("down mid-run"));
    for i in 5..10 {
        p.push(i + 1, event(i as i32));
    }
    match p.flush_all() {
        Err((applied, _)) => assert_eq!(applied, 0, "nothing got through after going offline"),
        Ok(n) => panic!("expected failure, applied {n}"),
    }
    assert_eq!(
        p.confirmed(),
        5,
        "checkpoint must not advance past what was stored"
    );
}

// --- Log and projector together -------------------------------------------

#[test]
fn a_crash_mid_run_loses_nothing_the_log_recorded() {
    // End to end: events are logged, some reach the backend, the process dies, and
    // recovery replays the log to catch the backend up.
    let (_d, path) = temp_path("recovery.wal");
    let store = Arc::new(MemoryStorage::new());

    let events: Vec<Event> = vec![
        Event::PlayerOnline {
            profile: ProfileId(1),
        },
        Event::RoomCreated {
            room: RoomId(1),
            lobby: LobbyId(1),
            by: ProfileId(1),
        },
        Event::MatchCompleted {
            match_id: MatchId(1),
            home: ProfileId(1),
            away: ProfileId(2),
            score: (2, 1),
            record: None,
        },
        Event::RoomClosed { room: RoomId(1) },
    ];

    // Run: log everything, but the crash lands with a partial batch outstanding.
    // A batch size of 3 against 4 events leaves exactly one event logged but not
    // yet stored, which is the case recovery has to handle.
    {
        let (mut wal, _) = Wal::open(&path, SyncPolicy::Always).unwrap();
        let mut p = Projector::new(
            store.clone(),
            ProjectorConfig {
                max_batch: 3,
                max_queue: 100,
            },
        );
        for e in &events {
            let seq = wal
                .append(serde_json::to_string(e).unwrap().as_bytes())
                .unwrap();
            p.push(seq, e.clone());
            if p.should_flush() {
                p.flush().unwrap();
            }
        }
        wal.sync().unwrap();
        // Process dies here: three events applied, one logged but still queued.
        assert_eq!(store.events().len(), 3);
        assert_eq!(p.queued(), 1);
    }

    // Recovery: replay the log and re-offer everything.
    let replay = Wal::replay(&path).unwrap();
    assert_eq!(replay.records.len(), 4);
    let mut p = Projector::new(store.clone(), ProjectorConfig::default());
    assert_eq!(p.confirmed(), 3, "backend remembers what it stored");

    for r in &replay.records {
        let e: Event = serde_json::from_slice(&r.payload).unwrap();
        p.push(r.seq, e);
    }
    assert_eq!(p.queued(), 1, "only the event the backend lacks");
    p.flush_all().unwrap();

    assert_eq!(
        store.events(),
        events,
        "backend ends up with everything, in order"
    );
}
