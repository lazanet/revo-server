//! Durability and write-behind persistence.
//!
//! The World never calls into this crate. It emits events, they are appended to a
//! write-ahead log, and a projector feeds them to a backend afterwards. Three
//! properties follow, and they are the reason for the arrangement:
//!
//! - **The hot path never awaits storage.** Appending is a local write; the backend
//!   is downstream of it.
//! - **A backend may lag or be offline.** The WAL is the durability boundary, and a
//!   backend resumes from the sequence number it last stored, so losing the database
//!   costs statistics rather than gameplay.
//! - **Backends are interchangeable.** SQLite, Postgres, an HTTP endpoint or an SMF
//!   forum are all the same trait.

pub mod projector;
pub mod storage;
pub mod wal;

pub use projector::{Projector, ProjectorConfig};
pub use storage::{MemoryStorage, Storage, StorageError};
pub use wal::{Record, Replay, SyncPolicy, Wal, WalError};
