//! A log file, because the failure mode of a hook that does not fire is silence.
//!
//! The game reports nothing when a lookup goes somewhere unexpected: it simply
//! connects to the wrong place, or hangs. Every decision this DLL makes is
//! therefore written down, and so is every reason it could not make one.
//!
//! What reaches the file is bounded by `log_limit`, because a game looping on
//! one connect once grew the log to 231 MB.

use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::log_limit::{Limiter, TRUNCATE_OVER};

static PATH: OnceLock<String> = OnceLock::new();
static STATE: OnceLock<(Instant, Mutex<Limiter>)> = OnceLock::new();

/// Fixes the log path. The first call wins. A file left over from earlier
/// launches that is already past the budget is emptied here, before the game
/// can hold it, and each launch starts with a marker line so a reader can take
/// only the newest launch.
pub fn set_path(path: String) {
    if PATH.set(path.clone()).is_err() {
        return;
    }
    let _ = STATE.set((Instant::now(), Mutex::new(Limiter::new(0))));
    if std::fs::metadata(&path)
        .map(|m| m.len() > TRUNCATE_OVER)
        .unwrap_or(false)
    {
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&path);
    }
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    append(
        &path,
        &[format!(
            "=== dnshook launch pid {} unix {unix} ===",
            std::process::id()
        )],
    );
}

/// Append one line, subject to the limiter. Opens and closes each time: a
/// handful of lookups happen over a whole session, and not holding the file
/// means an operator can read or delete it while the game runs.
pub fn log_line(message: &str) {
    let Some(path) = PATH.get() else { return };
    let Some((start, limiter)) = STATE.get() else {
        return;
    };
    let now_ms = start.elapsed().as_millis() as u64;
    let lines = match limiter.lock() {
        Ok(mut l) => l.admit(message, now_ms),
        Err(p) => p.into_inner().admit(message, now_ms),
    };
    append(path, &lines);
}

fn append(path: &str, lines: &[String]) {
    if lines.is_empty() {
        return;
    }
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    else {
        return;
    };
    for l in lines {
        let _ = writeln!(file, "{l}");
    }
}
