//! Which title each address was last seen playing, so a shared-port server
//! still knows after a restart.
//!
//! The rows are the evidence `pes_service_gate::gate_detect::Sightings` keeps
//! in memory. This module only stores and returns them; what counts as fresh
//! is the gate crate's decision, and timestamps are Unix seconds so they mean
//! the same after the process that wrote them is gone. The title is kept as
//! its short name, so this crate does not depend on the protocol crate.

use rusqlite::{params, Connection};

use crate::to_err;
use pes_storage::storage::StorageError;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS title_sightings (
    address TEXT NOT NULL,
    title TEXT NOT NULL,
    http_at INTEGER,
    gate_at INTEGER,
    PRIMARY KEY (address, title)
);
";

/// One address and title with the last time each kind of evidence was seen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SightingRow {
    pub address: String,
    pub title: String,
    pub http_at: Option<i64>,
    pub gate_at: Option<i64>,
}

pub struct SqliteSightings {
    conn: Connection,
}

impl SqliteSightings {
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, StorageError> {
        Self::init(Connection::open(path).map_err(to_err)?)
    }

    pub fn in_memory() -> Result<Self, StorageError> {
        Self::init(Connection::open_in_memory().map_err(to_err)?)
    }

    fn init(conn: Connection) -> Result<Self, StorageError> {
        conn.execute_batch(SCHEMA).map_err(to_err)?;
        Ok(Self { conn })
    }

    /// Replace the row for this address and title.
    pub fn save(&self, row: &SightingRow) -> Result<(), StorageError> {
        self.conn
            .execute(
                "INSERT INTO title_sightings (address, title, http_at, gate_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(address, title) DO UPDATE SET
                    http_at = excluded.http_at, gate_at = excluded.gate_at",
                params![row.address, row.title, row.http_at, row.gate_at],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Every row at or after `since` (Unix seconds); older ones are deleted,
    /// so the table does not grow without bound.
    pub fn load_since(&self, since: i64) -> Result<Vec<SightingRow>, StorageError> {
        self.conn
            .execute(
                "DELETE FROM title_sightings
                 WHERE MAX(COALESCE(http_at, 0), COALESCE(gate_at, 0)) < ?1",
                params![since],
            )
            .map_err(to_err)?;
        let mut stmt = self
            .conn
            .prepare("SELECT address, title, http_at, gate_at FROM title_sightings")
            .map_err(to_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(SightingRow {
                    address: r.get(0)?,
                    title: r.get(1)?,
                    http_at: r.get(2)?,
                    gate_at: r.get(3)?,
                })
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_round_trip_and_old_ones_are_dropped() {
        let db = SqliteSightings::in_memory().unwrap();
        let row = |a: &str, t: &str, at| SightingRow {
            address: a.into(),
            title: t.into(),
            http_at: None,
            gate_at: Some(at),
        };
        db.save(&row("10.0.0.1", "pes2011", 1000)).unwrap();
        db.save(&row("10.0.0.1", "pes2011", 2000)).unwrap();
        db.save(&row("10.0.0.2", "pes2012", 10)).unwrap();
        let rows = db.load_since(500).unwrap();
        assert_eq!(rows, vec![row("10.0.0.1", "pes2011", 2000)]);
    }
}
