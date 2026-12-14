//! Append-only write-ahead log.
//!
//! This is the durability boundary. The World emits events, they are appended here,
//! and only then does a backend consume them. A backend may lag arbitrarily or be
//! offline entirely without costing anything but statistics, because recovery
//! replays this file rather than querying the backend.
//!
//! Record format:
//!
//! ```text
//! [8] sequence number, big-endian
//! [4] payload length, big-endian
//! [4] CRC32 of the payload
//! [N] payload
//! ```
//!
//! The sequence number is stored per record rather than inferred from position, so a
//! truncated tail does not silently renumber everything after it.
//!
//! # Crash behaviour
//!
//! A process that dies mid-append leaves a partial record. Replay stops at the first
//! record that is short or fails its checksum and reports the valid prefix, rather
//! than returning a half-written event as data. Callers should then truncate to that
//! prefix so the next append starts from a clean boundary.

use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Bytes of framing before each payload.
pub const RECORD_HEADER_LEN: usize = 16;

/// Longest payload accepted on replay.
///
/// Guards against a corrupt length field turning into a huge allocation on a machine
/// with 1 GB of RAM.
pub const MAX_RECORD_LEN: usize = 1 << 20;

#[derive(Debug, thiserror::Error)]
pub enum WalError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("record at offset {offset} declares {len} bytes, over the {MAX_RECORD_LEN} limit")]
    RecordTooLong { offset: u64, len: usize },
    /// An empty payload is how a floor marker is spelled, so it cannot also be
    /// data. See the module docs on compaction.
    #[error("an empty payload cannot be logged")]
    EmptyPayload,
}

/// When to force data to disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncPolicy {
    /// fsync every append. Safest and slowest.
    Always,
    /// fsync when [`Wal::maybe_sync`] is called and this many appends have
    /// accumulated. The right default on an SD card, where random write latency is
    /// measured in tens of milliseconds.
    EveryN(u32),
    /// Never fsync explicitly; rely on the OS. Appropriate when losing the last few
    /// seconds of match statistics is acceptable, which for a game lobby it is.
    Never,
}

/// One logged event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub seq: u64,
    pub payload: Vec<u8>,
}

/// How a replay ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replay {
    pub records: Vec<Record>,
    /// Offset just past the last intact record. Truncate here to discard a partial
    /// tail before appending again.
    pub valid_len: u64,
    /// Whether a partial or corrupt record was found at the tail.
    pub truncated: bool,
    /// Highest sequence number compacted out of this file, or 0 if it was never
    /// compacted. Every record in `records` is above it.
    pub floor: u64,
}

impl Replay {
    /// Sequence number of the last intact record.
    pub fn last_seq(&self) -> Option<u64> {
        self.records.last().map(|r| r.seq)
    }

    /// Sequence number the next append to this file should receive.
    pub fn next_seq(&self) -> u64 {
        self.last_seq().unwrap_or(0).max(self.floor) + 1
    }
}

/// Append-only log over a single file.
#[derive(Debug)]
pub struct Wal {
    path: PathBuf,
    file: BufWriter<File>,
    policy: SyncPolicy,
    since_sync: u32,
    next_seq: u64,
    /// Bytes in the file, counting what is still buffered. What a caller
    /// compares against its compaction threshold.
    len: u64,
}

impl Wal {
    /// Open a log, replaying it to find where to continue.
    ///
    /// A partial tail is truncated on open, which is the only safe thing to do: the
    /// alternative is appending after a half-written record and corrupting every
    /// subsequent replay.
    pub fn open(path: impl AsRef<Path>, policy: SyncPolicy) -> Result<(Self, Replay), WalError> {
        let path = path.as_ref().to_path_buf();
        let replay = Self::replay(&path)?;

        if replay.truncated {
            let f = OpenOptions::new().write(true).open(&path)?;
            f.set_len(replay.valid_len)?;
            f.sync_all()?;
        }

        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let next_seq = replay.next_seq();
        let len = replay.valid_len;
        Ok((
            Self {
                path,
                file: BufWriter::new(file),
                policy,
                since_sync: 0,
                next_seq,
                len,
            },
            replay,
        ))
    }

    /// Bytes in the log, including appends not yet flushed.
    pub fn len(&self) -> u64 {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Records appended since the last [`sync`](Self::sync). Zero means a sync
    /// would do nothing.
    pub fn unsynced(&self) -> u32 {
        self.since_sync
    }

    /// Number the next append past `seq`, if it would not be already.
    ///
    /// For a caller that knows of a sequence number the file does not: a
    /// backend whose checkpoint is ahead of the log because the log was deleted
    /// or replaced. Appends numbered at or below that checkpoint would be taken
    /// for work already stored and dropped by the backend.
    pub fn advance_past(&mut self, seq: u64) {
        self.next_seq = self.next_seq.max(seq.saturating_add(1));
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Sequence number the next append will receive.
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// Append one payload, returning its sequence number.
    pub fn append(&mut self, payload: &[u8]) -> Result<u64, WalError> {
        if payload.is_empty() {
            return Err(WalError::EmptyPayload);
        }
        let seq = self.next_seq;
        write_record(&mut self.file, seq, payload)?;
        self.len += (RECORD_HEADER_LEN + payload.len()) as u64;

        self.next_seq += 1;
        self.since_sync += 1;
        if self.policy == SyncPolicy::Always {
            self.sync()?;
        }
        Ok(seq)
    }

    /// Flush buffered bytes to the OS without forcing them to disk.
    pub fn flush(&mut self) -> Result<(), WalError> {
        self.file.flush()?;
        Ok(())
    }

    /// Force everything to disk. Does nothing when no record was appended since
    /// the last sync: the file is already as durable as it can be, and an idle
    /// server should cost its disk no `fsync`.
    pub fn sync(&mut self) -> Result<(), WalError> {
        if self.since_sync == 0 {
            return Ok(());
        }
        self.file.flush()?;
        self.file.get_ref().sync_all()?;
        self.since_sync = 0;
        Ok(())
    }

    /// Sync if the policy says it is time.
    pub fn maybe_sync(&mut self) -> Result<(), WalError> {
        match self.policy {
            SyncPolicy::Always => Ok(()),
            SyncPolicy::Never => self.flush(),
            SyncPolicy::EveryN(n) => {
                if self.since_sync >= n {
                    self.sync()
                } else {
                    self.flush()
                }
            }
        }
    }

    /// Drop every record at or below `through` from the file.
    ///
    /// The caller's promise is that a backend holds everything up to
    /// `through` durably, so that the records removed here exist somewhere
    /// else. Records above it are kept, and so is the numbering: see the module
    /// docs on the floor marker.
    ///
    /// The new file is written beside the old one and renamed over it, so a
    /// crash at any point leaves either the old log or the new one, never half
    /// of each. Returns how many records were kept.
    pub fn compact(&mut self, through: u64) -> Result<usize, WalError> {
        // Clamped to what this log has issued. A floor past that would leave a
        // gap in the numbering and buy nothing.
        let through = through.min(self.next_seq.saturating_sub(1));
        self.sync()?;
        let replay = Self::replay(&self.path)?;
        let floor = through.max(replay.floor);

        let mut tmp_name = self.path.as_os_str().to_owned();
        tmp_name.push(".compact");
        let tmp = PathBuf::from(tmp_name);
        let mut len = 0u64;
        let mut kept = 0usize;
        {
            let mut out = BufWriter::new(File::create(&tmp)?);
            if floor > 0 {
                write_record(&mut out, floor, &[])?;
                len += RECORD_HEADER_LEN as u64;
            }
            for record in replay.records.iter().filter(|r| r.seq > floor) {
                write_record(&mut out, record.seq, &record.payload)?;
                len += (RECORD_HEADER_LEN + record.payload.len()) as u64;
                kept += 1;
            }
            out.flush()?;
            out.get_ref().sync_all()?;
        }
        // Windows refuses to rename over a file that still has an open handle,
        // so the append handle is released first. The placeholder keeps the
        // field valid and is replaced below on every path.
        drop(std::mem::replace(
            &mut self.file,
            BufWriter::new(File::open(&tmp)?),
        ));
        let renamed = std::fs::rename(&tmp, &self.path);
        if let Err(e) = renamed {
            self.file = BufWriter::new(OpenOptions::new().append(true).open(&self.path)?);
            return Err(e.into());
        }
        // The rename is only durable once the directory entry is. Without this
        // a power cut can bring back the old file, which is still correct, or
        // on some filesystems neither.
        if let Some(dir) = self.path.parent().filter(|d| !d.as_os_str().is_empty()) {
            if let Ok(d) = File::open(dir) {
                let _ = d.sync_all();
            }
        }

        let file = OpenOptions::new().append(true).open(&self.path)?;
        self.file = BufWriter::new(file);
        self.len = len;
        self.since_sync = 0;
        Ok(kept)
    }

    /// Read every intact record from a log file.
    ///
    /// A missing file replays as empty, so first start needs no special case.
    pub fn replay(path: impl AsRef<Path>) -> Result<Replay, WalError> {
        let path = path.as_ref();
        if !path.exists() {
            return Ok(Replay {
                records: Vec::new(),
                valid_len: 0,
                truncated: false,
                floor: 0,
            });
        }

        let mut r = BufReader::new(File::open(path)?);
        let total = r.seek(SeekFrom::End(0))?;
        r.seek(SeekFrom::Start(0))?;

        let mut records = Vec::new();
        let mut offset: u64 = 0;
        let mut floor: u64 = 0;

        loop {
            if total - offset < RECORD_HEADER_LEN as u64 {
                // Not enough left for a header. Anything here is a partial tail.
                return Ok(Replay {
                    records,
                    valid_len: offset,
                    truncated: offset != total,
                    floor,
                });
            }

            let mut header = [0u8; RECORD_HEADER_LEN];
            if r.read_exact(&mut header).is_err() {
                return Ok(Replay {
                    records,
                    valid_len: offset,
                    truncated: true,
                    floor,
                });
            }

            let seq = u64::from_be_bytes(header[0..8].try_into().expect("8 bytes"));
            let len = u32::from_be_bytes(header[8..12].try_into().expect("4 bytes")) as usize;
            let crc = u32::from_be_bytes(header[12..16].try_into().expect("4 bytes"));

            if len > MAX_RECORD_LEN {
                return Err(WalError::RecordTooLong { offset, len });
            }
            let remaining = total - offset - RECORD_HEADER_LEN as u64;
            if remaining < len as u64 {
                return Ok(Replay {
                    records,
                    valid_len: offset,
                    truncated: true,
                    floor,
                });
            }

            let mut payload = vec![0u8; len];
            if r.read_exact(&mut payload).is_err() {
                return Ok(Replay {
                    records,
                    valid_len: offset,
                    truncated: true,
                    floor,
                });
            }
            if crc32fast::hash(&payload) != crc {
                // A checksum failure means this record is damaged. Everything after
                // it is untrustworthy too, so stop here rather than skipping it.
                return Ok(Replay {
                    records,
                    valid_len: offset,
                    truncated: true,
                    floor,
                });
            }

            if payload.is_empty() {
                floor = floor.max(seq);
            } else {
                records.push(Record { seq, payload });
            }
            offset += RECORD_HEADER_LEN as u64 + len as u64;
        }
    }
}

fn write_record(out: &mut impl Write, seq: u64, payload: &[u8]) -> std::io::Result<()> {
    let crc = crc32fast::hash(payload);
    out.write_all(&seq.to_be_bytes())?;
    out.write_all(&(payload.len() as u32).to_be_bytes())?;
    out.write_all(&crc.to_be_bytes())?;
    out.write_all(payload)
}
