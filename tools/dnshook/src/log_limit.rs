//! Decides which log lines reach the file, so a loop in the game cannot grow it
//! without bound.
//!
//! OBSERVED: a game that connects to the same address in a loop wrote 231 MB of
//! identical lines and call stacks into `pes-dnshook.log`. The limiter is pure
//! state with the clock passed in, so it needs no thread and no timer: a summary
//! is written by whichever line arrives after the interval has passed. It never
//! renames or deletes a file and takes no part in what is hooked.
//!
//! Policy (CHOSEN):
//! - a line seen [`FIRST_COPIES`] times is written; later copies are counted;
//! - counts are written as one line per repeated line, at most once per
//!   [`SUMMARY_MS`] and at most [`SUMMARY_LINES`] lines each time;
//! - once [`BUDGET`] bytes are written, only lines never seen before are
//!   written, cut to [`LATE_MAX_LEN`] bytes, up to [`LATE_DISTINCT`] of them;
//! - nothing is written beyond [`BUDGET`] plus [`RESERVE`] bytes.

use std::collections::HashMap;

pub const BUDGET: u64 = 8 * 1024 * 1024;
pub const RESERVE: u64 = 256 * 1024;
pub const FIRST_COPIES: u32 = 3;
pub const SUMMARY_MS: u64 = 60_000;
pub const SUMMARY_LINES: usize = 8;
pub const LATE_DISTINCT: u32 = 200;
pub const LATE_MAX_LEN: usize = 160;
/// Distinct lines remembered. Past this, a new line is written under the byte
/// budget alone, because it cannot be counted.
pub const TABLE_CAP: usize = 512;
/// A file larger than this is emptied when the DLL starts.
pub const TRUNCATE_OVER: u64 = BUDGET;

struct Seen {
    total: u64,
    pending: u64,
    sample: String,
}

pub struct Limiter {
    seen: HashMap<String, Seen>,
    written: u64,
    late_written: u32,
    announced_budget: bool,
    last_summary_ms: u64,
}

impl Limiter {
    pub fn new(now_ms: u64) -> Self {
        Limiter {
            seen: HashMap::new(),
            written: 0,
            late_written: 0,
            announced_budget: false,
            last_summary_ms: now_ms,
        }
    }

    /// Lines to append for `message` arriving at `now_ms`, in order. Empty means
    /// the message is dropped (and counted if it repeats).
    pub fn admit(&mut self, message: &str, now_ms: u64) -> Vec<String> {
        let mut out = Vec::new();
        self.flush_due(now_ms, &mut out);

        let over = self.written >= BUDGET;
        let known = self.seen.contains_key(message);
        if let Some(s) = self.seen.get_mut(message) {
            s.total += 1;
            if s.total > u64::from(FIRST_COPIES) {
                s.pending += 1;
                return self.finish(out);
            }
        } else if self.seen.len() < TABLE_CAP {
            self.seen.insert(
                message.to_string(),
                Seen {
                    total: 1,
                    pending: 0,
                    sample: cut(message, LATE_MAX_LEN),
                },
            );
        }

        if over {
            if known || self.late_written >= LATE_DISTINCT {
                return self.finish(out);
            }
            if !self.announced_budget {
                self.announced_budget = true;
                out.push(format!(
                    "log budget of {BUDGET} bytes reached; from here only lines not seen before are written, shortened"
                ));
            }
            self.late_written += 1;
            out.push(cut(message, LATE_MAX_LEN));
        } else {
            out.push(message.to_string());
        }
        self.finish(out)
    }

    fn flush_due(&mut self, now_ms: u64, out: &mut Vec<String>) {
        if now_ms.saturating_sub(self.last_summary_ms) < SUMMARY_MS {
            return;
        }
        self.last_summary_ms = now_ms;
        let mut due: Vec<&mut Seen> = self.seen.values_mut().filter(|s| s.pending > 0).collect();
        due.sort_by(|a, b| b.pending.cmp(&a.pending).then(a.sample.cmp(&b.sample)));
        let extra = due.len().saturating_sub(SUMMARY_LINES);
        for s in due.iter_mut().take(SUMMARY_LINES) {
            out.push(format!(
                "repeated {} more times ({} in all): {}",
                s.pending, s.total, s.sample
            ));
            s.pending = 0;
        }
        if extra > 0 {
            out.push(format!("{extra} more repeated lines not itemised"));
        }
    }

    fn finish(&mut self, out: Vec<String>) -> Vec<String> {
        // Each line costs its text plus a newline. Past the hard cap nothing
        // is written at all.
        let mut kept = Vec::with_capacity(out.len());
        for line in out {
            let cost = line.len() as u64 + 1;
            if self.written + cost > BUDGET + RESERVE {
                break;
            }
            self.written += cost;
            kept.push(line);
        }
        kept
    }
}

fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &s[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_copies_are_written_then_counted() {
        let mut l = Limiter::new(0);
        let mut written = 0;
        for i in 0..1000 {
            written += l.admit("connect 255.255.255.255:10000", i).len();
        }
        assert_eq!(written, FIRST_COPIES as usize);
    }

    #[test]
    fn counts_come_out_once_a_minute() {
        let mut l = Limiter::new(0);
        for i in 0..10 {
            l.admit("loop", i);
        }
        assert!(l.admit("loop", SUMMARY_MS - 1).is_empty());
        let out = l.admit("loop", SUMMARY_MS);
        assert_eq!(out.len(), 1);
        assert!(out[0].contains("repeated 8 more times (11 in all): loop"));
        // Nothing pending and the interval restarted: no second summary.
        assert!(l.admit("other", SUMMARY_MS + 1).len() == 1);
        assert!(l.admit("loop", SUMMARY_MS * 2 - 1).is_empty());
    }

    #[test]
    fn summaries_are_capped() {
        let mut l = Limiter::new(0);
        for k in 0..20 {
            for _ in 0..5 {
                l.admit(&format!("line {k}"), 1);
            }
        }
        let out = l.admit("trigger", SUMMARY_MS);
        assert_eq!(out.len(), SUMMARY_LINES + 1 + 1);
        assert!(out[SUMMARY_LINES].contains("12 more repeated lines"));
    }

    #[test]
    fn distinct_lines_are_budgeted_by_bytes() {
        let mut l = Limiter::new(0);
        let big = "x".repeat(1000);
        let mut bytes = 0u64;
        for i in 0..20_000u32 {
            for line in l.admit(&format!("{big}{i}"), 1) {
                bytes += line.len() as u64 + 1;
            }
        }
        assert!(bytes <= BUDGET + RESERVE, "{bytes}");
        // Past the budget only LATE_DISTINCT shortened lines (plus the notice).
        assert!(bytes < BUDGET + 220 * (LATE_MAX_LEN as u64 + 10));
    }

    #[test]
    fn after_the_budget_known_lines_stay_silent_and_new_ones_are_short() {
        let mut l = Limiter::new(0);
        l.written = BUDGET;
        l.seen.insert(
            "old".into(),
            Seen {
                total: 1,
                pending: 0,
                sample: "old".into(),
            },
        );
        assert!(l.admit("old", 1).is_empty());
        let out = l.admit(&"n".repeat(500), 2);
        assert_eq!(out.len(), 2);
        assert!(out[0].contains("log budget"));
        assert!(out[1].len() <= LATE_MAX_LEN + 3);
        assert_eq!(l.admit(&"m".repeat(500), 3).len(), 1);
    }

    #[test]
    fn hard_cap_stops_everything() {
        let mut l = Limiter::new(0);
        l.written = BUDGET + RESERVE - 3;
        assert!(l.admit("a long fresh line", 1).is_empty());
        assert!(l.admit("a long fresh line 2", SUMMARY_MS * 5).is_empty());
    }

    #[test]
    fn table_overflow_still_obeys_the_budget() {
        let mut l = Limiter::new(0);
        for i in 0..(TABLE_CAP as u32 + 50) {
            assert_eq!(l.admit(&format!("d{i}"), 1).len(), 1);
        }
    }

    #[test]
    fn multibyte_lines_are_cut_on_a_boundary() {
        let s = "\u{e9}".repeat(200);
        let c = cut(&s, LATE_MAX_LEN);
        assert!(c.ends_with("..."));
    }
}
