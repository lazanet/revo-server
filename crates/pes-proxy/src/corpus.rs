//! Corpus record format and writer.
//!
//! One JSON object per line. The format is deliberately plain text so that a
//! capture can be inspected, diffed and grepped without tooling; the volume is
//! low enough that compactness does not matter.

use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncWriteExt, BufWriter};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    /// Client to server.
    C2s,
    /// Server to client.
    S2c,
}

/// One observed packet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    /// Global ordering across all connections, assigned by the writer.
    pub seq: u64,
    /// Milliseconds since the proxy started.
    pub t_ms: u64,
    /// Which proxied connection this belongs to.
    pub conn: u64,
    pub port: u16,
    pub service: String,
    pub dir: Dir,
    /// Packet id, rendered as `0x4320` so captures stay readable.
    pub id: String,
    pub id_name: String,
    pub count: u32,
    pub len: usize,
    /// Packet body, lowercase hex, already deobfuscated.
    pub body: String,
}

/// A decode failure. Recorded rather than dropped, because a capture that hides
/// its own gaps is worse than useless.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Anomaly {
    pub seq: u64,
    pub t_ms: u64,
    pub conn: u64,
    pub port: u16,
    pub dir: Dir,
    pub error: String,
}

/// One chunk of a stream, recorded verbatim with no framing applied.
///
/// This exists for a title whose framing is unresolved. Decoding needs to know
/// where a packet begins, and for PES 2021 that is the question a capture is
/// meant to settle, so raw mode records the bytes and leaves segmentation to
/// whoever reads the file. Chunk boundaries here are read boundaries, not wire
/// segment boundaries - the kernel may coalesce or split - so only the
/// concatenated per-direction byte stream is meaningful, never the split.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawChunk {
    pub seq: u64,
    pub t_ms: u64,
    pub conn: u64,
    pub port: u16,
    pub dir: Dir,
    pub len: usize,
    /// Chunk bytes, lowercase hex, exactly as they crossed the socket.
    pub bytes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Entry {
    Packet(Record),
    Anomaly(Anomaly),
    Raw(RawChunk),
}

/// Handle used by connection tasks to submit entries.
#[derive(Clone)]
pub struct CorpusWriter {
    tx: mpsc::Sender<Entry>,
}

impl CorpusWriter {
    /// Spawn the writer task. Returns the handle plus a join handle to await on
    /// shutdown so the tail of the capture is not lost.
    pub async fn spawn(path: &Path) -> anyhow::Result<(Self, tokio::task::JoinHandle<()>)> {
        let file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .await
            .with_context(|| format!("opening corpus file {}", path.display()))?;

        let (tx, mut rx) = mpsc::channel::<Entry>(1024);
        let handle = tokio::spawn(async move {
            let mut out = BufWriter::new(file);
            let mut seq = 0u64;

            // Write in batches, then flush as soon as the queue drains. A capture
            // needs a live game client to reproduce, so buffering the tail until
            // shutdown risks losing the most expensive data in the run. Flushing
            // at each quiet point keeps the file current without a syscall per
            // packet.
            while let Some(first) = rx.recv().await {
                let mut entry = Some(first);
                while let Some(mut e) = entry.take() {
                    seq += 1;
                    match &mut e {
                        Entry::Packet(r) => r.seq = seq,
                        Entry::Anomaly(a) => a.seq = seq,
                        Entry::Raw(r) => r.seq = seq,
                    }
                    match serde_json::to_vec(&e) {
                        Ok(mut line) => {
                            line.push(b'\n');
                            if let Err(err) = out.write_all(&line).await {
                                tracing::error!("corpus write failed: {err}");
                                return;
                            }
                        }
                        Err(err) => tracing::error!("corpus serialize failed: {err}"),
                    }
                    entry = rx.try_recv().ok();
                }
                if let Err(e) = out.flush().await {
                    tracing::error!("corpus flush failed: {e}");
                    return;
                }
            }
            if let Err(e) = out.flush().await {
                tracing::error!("corpus flush failed: {e}");
            }
        });

        Ok((Self { tx }, handle))
    }

    /// Submit an entry. Drops it with a warning if the writer is backed up, so
    /// recording never stalls the traffic it is observing.
    pub fn submit(&self, entry: Entry) {
        if self.tx.try_send(entry).is_err() {
            tracing::warn!("corpus writer backlogged, entry dropped");
        }
    }
}

/// Lowercase hex encoding, used for packet bodies.
pub fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_is_lowercase_and_padded() {
        assert_eq!(to_hex(&[0x00, 0x0f, 0xa6, 0xff]), "000fa6ff");
        assert_eq!(to_hex(&[]), "");
    }

    #[test]
    fn entry_round_trips_through_json() {
        let entry = Entry::Packet(Record {
            seq: 1,
            t_ms: 42,
            conn: 7,
            port: 20200,
            service: "main".into(),
            dir: Dir::C2s,
            id: "0x4320".into(),
            id_name: "ROOM_JOIN".into(),
            count: 3,
            len: 4,
            body: "deadbeef".into(),
        });
        let json = serde_json::to_string(&entry).unwrap();
        let back: Entry = serde_json::from_str(&json).unwrap();
        match back {
            Entry::Packet(r) => {
                assert_eq!(r.id, "0x4320");
                assert_eq!(r.dir, Dir::C2s);
                assert_eq!(r.body, "deadbeef");
            }
            _ => panic!("expected a packet entry"),
        }
    }
}
