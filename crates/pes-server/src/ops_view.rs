//! What the panel's server page shows and changes at run time: the log's
//! last lines, the process's own figures, debug logging, and the World
//! switches an operator flips without a restart.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Lines of log kept for the panel.
pub const LOG_LINES_KEPT: usize = 5000;
/// What the log tail shows by default, and its bounds.
pub const LOG_TAIL_DEFAULT: usize = 30;
pub const LOG_TAIL_MIN: usize = 10;

/// The last [`LOG_LINES_KEPT`] lines the process logged.
#[derive(Clone, Default)]
pub struct LogRing(Arc<Mutex<VecDeque<String>>>);

impl LogRing {
    fn push(&self, line: &str) {
        let mut lines = self.0.lock().expect("no panic holds this lock");
        if lines.len() == LOG_LINES_KEPT {
            lines.pop_front();
        }
        lines.push_back(line.to_string());
    }

    /// The last `n` lines, oldest first, `n` clamped to the bounds.
    pub fn tail(&self, n: usize) -> Vec<String> {
        let n = n.clamp(LOG_TAIL_MIN, LOG_LINES_KEPT);
        let lines = self.0.lock().expect("no panic holds this lock");
        lines
            .iter()
            .skip(lines.len().saturating_sub(n))
            .cloned()
            .collect()
    }
}

/// A log writer that goes to standard output and into a [`LogRing`].
pub struct TeeWriter {
    ring: LogRing,
    pending: Vec<u8>,
}

impl std::io::Write for TeeWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        std::io::stdout().write_all(buf)?;
        self.pending.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        std::io::stdout().flush()
    }
}

impl Drop for TeeWriter {
    fn drop(&mut self) {
        let text = String::from_utf8_lossy(&self.pending);
        for line in text.lines().filter(|l| !l.is_empty()) {
            // The formatter's colour codes would only clutter the page.
            self.ring.push(&strip_ansi(line));
        }
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogRing {
    type Writer = TeeWriter;

    fn make_writer(&'a self) -> Self::Writer {
        TeeWriter {
            ring: self.clone(),
            pending: Vec::new(),
        }
    }
}

fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            for d in chars.by_ref() {
                if d.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Read an operator's on/off: `1`, `true`, `yes`, `on` or `0`, `false`,
/// `no`, `off`.
pub fn parse_switch(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// The process as the panel shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessFigures {
    pub pid: u32,
    pub started: i64,
    pub uptime_secs: i64,
    /// CPU time used over the process's life, as a percentage of one core.
    pub cpu_percent: f64,
    pub rss_kib: u64,
    pub command_line: String,
}

/// Everything the server page reads and the switches it flips.
#[derive(Clone)]
pub struct OpsView {
    pub log: LogRing,
    started: i64,
    debug: Arc<AtomicBool>,
    set_debug: Arc<dyn Fn(bool) -> bool + Send + Sync>,
    pub store_settings: Arc<AtomicBool>,
    pub compare_roster: Arc<AtomicBool>,
}

impl OpsView {
    pub fn new(log: LogRing, set_debug: Arc<dyn Fn(bool) -> bool + Send + Sync>) -> Self {
        Self {
            log,
            started: crate::ops::unix_now(),
            debug: Arc::new(AtomicBool::new(false)),
            set_debug,
            store_settings: Arc::new(AtomicBool::new(false)),
            compare_roster: Arc::new(AtomicBool::new(false)),
        }
    }

    /// For tests: a view that logs nowhere and changes no filter.
    #[cfg(test)]
    pub fn detached() -> Self {
        Self::new(LogRing::default(), Arc::new(|_| true))
    }

    pub fn debug(&self) -> bool {
        self.debug.load(Ordering::Relaxed)
    }

    /// Turn debug logging on or off; `false` when the filter could not be
    /// changed.
    pub fn set_debug(&self, on: bool) -> bool {
        let done = (self.set_debug)(on);
        if done {
            self.debug.store(on, Ordering::Relaxed);
        }
        done
    }

    pub fn figures(&self) -> ProcessFigures {
        let now = crate::ops::unix_now();
        let uptime = (now - self.started).max(0);
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
        // Fields 14 and 15 (utime, stime) in clock ticks, counted after the
        // command name's closing parenthesis.
        let ticks: u64 = stat
            .rsplit_once(')')
            .map(|(_, rest)| {
                rest.split_whitespace()
                    .skip(11)
                    .take(2)
                    .filter_map(|v| v.parse::<u64>().ok())
                    .sum()
            })
            .unwrap_or(0);
        // The usual 100 ticks a second (chosen: no libc call to ask).
        let cpu_secs = ticks as f64 / 100.0;
        let cpu_percent = if uptime > 0 {
            cpu_secs * 100.0 / uptime as f64
        } else {
            0.0
        };
        let rss_kib = std::fs::read_to_string("/proc/self/status")
            .unwrap_or_default()
            .lines()
            .find_map(|l| l.strip_prefix("VmRSS:"))
            .and_then(|v| v.split_whitespace().next()?.parse().ok())
            .unwrap_or(0);
        ProcessFigures {
            pid: std::process::id(),
            started: self.started,
            uptime_secs: uptime,
            cpu_percent,
            rss_kib,
            command_line: std::env::args().collect::<Vec<_>>().join(" "),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn the_ring_keeps_the_last_lines_without_colour() {
        let ring = LogRing::default();
        for i in 0..40 {
            let mut w = tracing_subscriber::fmt::MakeWriter::make_writer(&ring);
            writeln!(w, "\u{1b}[32mline {i}\u{1b}[0m").unwrap();
        }
        let tail = ring.tail(0);
        assert_eq!(tail.len(), LOG_TAIL_MIN, "clamped to the minimum");
        assert_eq!(tail.last().map(String::as_str), Some("line 39"));
        assert_eq!(ring.tail(30).first().map(String::as_str), Some("line 10"));
    }

    #[test]
    fn switches_read_the_usual_spellings() {
        assert_eq!(parse_switch("Yes"), Some(true));
        assert_eq!(parse_switch("0"), Some(false));
        assert_eq!(parse_switch("maybe"), None);
    }

    #[test]
    fn the_process_reports_itself() {
        let f = OpsView::detached().figures();
        assert_eq!(f.pid, std::process::id());
        // The figure is read from /proc, which Windows does not have.
        #[cfg(unix)]
        assert!(f.rss_kib > 0);
        assert!(!f.command_line.is_empty());
    }
}
