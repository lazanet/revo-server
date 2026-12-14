//! Feeding logged events to a backend.
//!
//! The projector is the only thing that talks to a [`Storage`]. It drains events,
//! batches them, and applies them; on failure it keeps them and retries. Nothing it
//! does can block the World, which is the entire point.
//!
//! Batching is not an optimization here so much as a requirement. On the Raspberry
//! Pi target the backend is SQLite on an SD card, where random write latency runs to
//! tens of milliseconds. One transaction per completed match is fine; one per event
//! is not.

use pes_world::command::Event;

use crate::storage::{Storage, StorageError};

#[derive(Debug, Clone, Copy)]
pub struct ProjectorConfig {
    /// Apply once this many events are queued.
    pub max_batch: usize,
    /// Refuse to queue beyond this. Reaching it means the backend has been failing
    /// for a long time; events are dropped from the queue rather than growing it
    /// without limit, because the write-ahead log still holds them.
    pub max_queue: usize,
}

impl Default for ProjectorConfig {
    fn default() -> Self {
        Self {
            max_batch: 64,
            max_queue: 100_000,
        }
    }
}

/// Drains events into a backend.
#[derive(Debug)]
pub struct Projector<S: Storage> {
    storage: S,
    config: ProjectorConfig,
    /// Queued events, each with the sequence number it was logged under.
    queue: Vec<(u64, Event)>,
    /// Highest sequence number the backend has confirmed.
    confirmed: u64,
    dropped: u64,
    failures: u64,
}

impl<S: Storage> Projector<S> {
    /// Build a projector, resuming from whatever the backend already has.
    ///
    /// A backend that cannot report its checkpoint is treated as having nothing,
    /// which is safe because `apply` is idempotent: the worst case is re-applying
    /// batches it already holds.
    pub fn new(mut storage: S, config: ProjectorConfig) -> Self {
        let confirmed = storage.checkpoint().unwrap_or(0);
        Self {
            storage,
            config,
            queue: Vec::new(),
            confirmed,
            dropped: 0,
            failures: 0,
        }
    }

    /// Sequence number the backend has confirmed.
    pub fn confirmed(&self) -> u64 {
        self.confirmed
    }

    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Events discarded because the queue was full.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Failed apply attempts since construction.
    pub fn failures(&self) -> u64 {
        self.failures
    }

    /// Queue one event. Never blocks and never fails.
    pub fn push(&mut self, seq: u64, event: Event) {
        // Already durable downstream, so this is a replayed event the backend has.
        if seq <= self.confirmed {
            return;
        }
        if self.queue.len() >= self.config.max_queue {
            self.dropped += 1;
            return;
        }
        self.queue.push((seq, event));
    }

    /// Whether a batch is ready under the configured threshold.
    pub fn should_flush(&self) -> bool {
        self.queue.len() >= self.config.max_batch
    }

    /// Apply as much of the queue as the batch size allows.
    ///
    /// Returns the number of events applied. On failure the queue is left intact for
    /// the next attempt, so a backend that comes back finds its work waiting.
    pub fn flush(&mut self) -> Result<usize, StorageError> {
        if self.queue.is_empty() {
            return Ok(0);
        }
        let take = self.queue.len().min(self.config.max_batch);
        let seq = self.queue[take - 1].0;
        let batch: Vec<Event> = self.queue[..take].iter().map(|(_, e)| e.clone()).collect();

        match self.storage.apply(seq, &batch) {
            Ok(()) => {
                self.queue.drain(..take);
                self.confirmed = seq;
                Ok(take)
            }
            Err(e) => {
                self.failures += 1;
                Err(e)
            }
        }
    }

    /// Ask the backend to make what it has confirmed durable. See
    /// [`Storage::sync`].
    pub fn sync_storage(&mut self) -> Result<(), StorageError> {
        self.storage.sync()
    }

    /// Apply everything queued, batch by batch.
    ///
    /// Stops at the first failure and reports how much got through, so a caller can
    /// tell partial progress from none.
    pub fn flush_all(&mut self) -> Result<usize, (usize, StorageError)> {
        let mut total = 0;
        while !self.queue.is_empty() {
            match self.flush() {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(e) => return Err((total, e)),
            }
        }
        Ok(total)
    }
}
