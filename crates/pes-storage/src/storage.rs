//! The backend abstraction.
//!
//! One trait, several implementations: SQLite by default, Postgres, a
//! MySQL schema compatible with existing deployments for migration, an HTTP endpoint posting
//! to an existing forum or ladder, or nothing at all.
//!
//! Two properties make backends interchangeable and keep them off the hot path:
//!
//! - **`apply` is batched and idempotent, keyed by sequence number.** Re-applying a
//!   batch already stored is a no-op, so replay after a crash is safe and needs no
//!   coordination.
//! - **A backend may fail.** The projector retries; the write-ahead log holds the
//!   data meanwhile. An unreachable database costs statistics, not gameplay.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use pes_world::command::Event;

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("backend unavailable: {0}")]
    Unavailable(String),
    #[error("backend rejected the batch: {0}")]
    Rejected(String),
}

/// A persistence backend.
///
/// Deliberately not async. Every implementation does blocking I/O against a file or
/// a socket, and the projector already runs off the hot path on its own thread, so
/// an async trait here would add boxing and lifetime friction to buy nothing.
pub trait Storage: Send + 'static {
    /// Apply a batch durably.
    ///
    /// `seq` is the sequence number of the **last** event in `batch`. An
    /// implementation stores it alongside the data in the same transaction, so that
    /// a crash between writing data and recording progress cannot lose either.
    ///
    /// Must be idempotent: a batch whose `seq` is at or below the stored checkpoint
    /// has already been applied and should be ignored.
    fn apply(&mut self, seq: u64, batch: &[Event]) -> Result<(), StorageError>;

    /// The highest sequence number durably stored, or 0 if none.
    fn checkpoint(&mut self) -> Result<u64, StorageError>;

    /// Make everything applied so far survive a power cut, not only a crash
    /// of this process.
    ///
    /// A backend may trade that guarantee away per batch while the log still
    /// holds the batch. Before the log drops records it relies on the backend
    /// for them, and this is where the backend pays the deferred cost. The
    /// default suits a backend whose `apply` is already that durable.
    fn sync(&mut self) -> Result<(), StorageError> {
        Ok(())
    }
}

/// In-memory backend, for tests and for running without persistence.
///
/// Uses interior mutability so an `Arc` can be shared between the projector and a
/// test that wants to inspect what was stored.
#[derive(Debug, Default)]
pub struct MemoryStorage {
    inner: Mutex<MemoryInner>,
}

#[derive(Debug, Default)]
struct MemoryInner {
    events: BTreeMap<u64, Vec<Event>>,
    checkpoint: u64,
    /// When set, every call fails. Used to exercise the offline-backend path.
    offline: Option<String>,
    apply_calls: usize,
}

impl MemoryStorage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Make the backend fail every call, as an unreachable database would.
    pub fn set_offline(&self, reason: Option<&str>) {
        self.inner.lock().expect("not poisoned").offline = reason.map(str::to_string);
    }

    /// Every event applied so far, in sequence order.
    pub fn events(&self) -> Vec<Event> {
        self.inner
            .lock()
            .expect("not poisoned")
            .events
            .values()
            .flatten()
            .cloned()
            .collect()
    }

    /// How many times `apply` was called, including no-ops. Distinguishes batching
    /// from per-event writes.
    pub fn apply_calls(&self) -> usize {
        self.inner.lock().expect("not poisoned").apply_calls
    }
}

impl Storage for Arc<MemoryStorage> {
    fn apply(&mut self, seq: u64, batch: &[Event]) -> Result<(), StorageError> {
        let mut inner = self.inner.lock().expect("not poisoned");
        inner.apply_calls += 1;
        if let Some(reason) = &inner.offline {
            return Err(StorageError::Unavailable(reason.clone()));
        }
        // Idempotence: anything at or below the checkpoint is already stored.
        if seq <= inner.checkpoint {
            return Ok(());
        }
        inner.events.insert(seq, batch.to_vec());
        inner.checkpoint = seq;
        Ok(())
    }

    fn checkpoint(&mut self) -> Result<u64, StorageError> {
        let inner = self.inner.lock().expect("not poisoned");
        if let Some(reason) = &inner.offline {
            return Err(StorageError::Unavailable(reason.clone()));
        }
        Ok(inner.checkpoint)
    }
}
