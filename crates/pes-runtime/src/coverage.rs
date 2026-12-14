//! What the server was asked for and could not do.
//!
//! This exists because of how this protocol fails. A client that receives a
//! refusal shows the player an error. A client that receives nothing waits
//! forever, which looks exactly like a network fault and is the hardest thing an
//! operator can be asked to diagnose.
//!
//! So an unimplemented packet is never silently dropped. It is counted, logged
//! once, and where the title can name a reply packet, refused. The counts turn
//! the first session with a real client into a coverage report instead of a
//! mystery.
//!
//! See `docs/coverage.md` section 1a.

use std::collections::BTreeMap;

use crate::profile::RequestKey;

/// Why a packet reached the coverage log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    /// No handler exists for this id yet.
    NoHandler,
    /// A handler exists and the body did not parse. More urgent than
    /// [`Gap::NoHandler`]: it means a layout we believe is finished is not.
    BadBody,
}

impl Gap {
    fn label(self) -> &'static str {
        match self {
            Gap::NoHandler => "no handler",
            Gap::BadBody => "BAD BODY ",
        }
    }
}

/// Per-id tally of packets no handler exists for.
///
/// Ordered rather than hashed: the map is touched once per unhandled packet,
/// which is rare by construction, and a sorted report is worth more than the
/// lookup difference at these sizes.
#[derive(Debug, Default)]
pub struct Coverage {
    counts: BTreeMap<RequestKey, UnhandledStats>,
    /// Packets whose request was new once [`MAX_KEYS`] were already held.
    /// Counted, so the totals stay true, and not itemised.
    overflow: u64,
}

/// What was seen for one unhandled packet id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnhandledStats {
    pub count: u64,
    /// Body length of the first one seen. Bodies of a given id are usually a
    /// fixed size, so this is the first thing worth knowing when mapping it.
    pub first_body_len: usize,
    /// Leading bytes of the first body, for the corpus tooling to work from.
    pub first_bytes: Vec<u8>,
    /// Whether a refusal was sent, or the client was left waiting.
    pub answered: bool,
    /// Why it was recorded.
    pub gap: Gap,
}

/// Bytes retained from the first body of each unhandled id.
///
/// Enough to recognise a shape, small enough that a client spraying unknown
/// packets cannot grow this without bound: the cap is per request, and
/// requests are bounded by [`MAX_KEYS`].
pub const SAMPLE_LEN: usize = 16;

/// The most distinct requests itemised.
///
/// **Chosen.** The map lives for the whole process and is shared by every
/// connection, and a key-value request is keyed by a client-supplied command
/// name, so a client that invents a name per request would otherwise grow it
/// for as long as the process runs. A real session leaves a few dozen requests
/// unserved; this is far above that, and bounds the map to a few megabytes
/// even with every name at [`MAX_NAME_LEN`].
pub const MAX_KEYS: usize = 4096;

/// The longest command name kept, in bytes; a longer one is cut to this.
///
/// **Chosen.** The longest name in any vocabulary read out of a client is 61
/// bytes (inferred, from `corpus/pes2021/reference/command-schema.txt`). A name
/// cut short still identifies a real command in the report, and one that needs
/// cutting is not a real command.
pub const MAX_NAME_LEN: usize = 128;

/// `key` as it is recorded and logged: a command name cut to [`MAX_NAME_LEN`],
/// on a character boundary.
pub fn bounded(key: RequestKey) -> RequestKey {
    match key {
        RequestKey::Named {
            envelope,
            mut command,
        } if command.len() > MAX_NAME_LEN => {
            let mut end = MAX_NAME_LEN;
            while !command.is_char_boundary(end) {
                end -= 1;
            }
            command.truncate(end);
            RequestKey::Named { envelope, command }
        }
        key => key,
    }
}

impl Coverage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one unhandled packet.
    ///
    /// Returns true the first time an id is seen, which is the caller's cue to
    /// log it. Logging every occurrence would let a client in a retry loop fill
    /// the disk. A new request once [`MAX_KEYS`] are held is only counted, and
    /// returns false, so it is not logged either.
    pub fn record(&mut self, key: RequestKey, body: &[u8], answered: bool, gap: Gap) -> bool {
        let key = bounded(key);
        let full = self.counts.len() >= MAX_KEYS;
        match self.counts.get_mut(&key) {
            Some(stats) => {
                stats.count += 1;
                // A bad body on an id also seen as unhandled is the more
                // interesting of the two, so it wins the label.
                if gap == Gap::BadBody {
                    stats.gap = Gap::BadBody;
                }
                false
            }
            None if full => {
                if self.overflow == 0 {
                    tracing::warn!(
                        max = MAX_KEYS,
                        "unserved requests past this many distinct names are counted, not itemised",
                    );
                }
                self.overflow += 1;
                false
            }
            None => {
                let take = body.len().min(SAMPLE_LEN);
                self.counts.insert(
                    key,
                    UnhandledStats {
                        count: 1,
                        first_body_len: body.len(),
                        first_bytes: body[..take].to_vec(),
                        answered,
                        gap,
                    },
                );
                true
            }
        }
    }

    /// Requests recorded because a handler exists and the body did not parse.
    ///
    /// Worth surfacing separately: these are defects rather than missing work.
    pub fn malformed(&self) -> impl Iterator<Item = (&RequestKey, &UnhandledStats)> {
        self.iter().filter(|(_, s)| s.gap == Gap::BadBody)
    }

    pub fn get(&self, key: &RequestKey) -> Option<&UnhandledStats> {
        self.counts.get(key)
    }

    /// Distinct unhandled requests seen.
    pub fn distinct(&self) -> usize {
        self.counts.len()
    }

    /// Total unhandled packets seen, itemised or not.
    pub fn total(&self) -> u64 {
        self.counts.values().map(|s| s.count).sum::<u64>() + self.overflow
    }

    /// Unhandled packets counted and not itemised, because [`MAX_KEYS`]
    /// distinct requests were already held.
    pub fn overflow(&self) -> u64 {
        self.overflow
    }

    pub fn iter(&self) -> impl Iterator<Item = (&RequestKey, &UnhandledStats)> {
        self.counts.iter()
    }

    pub fn is_empty(&self) -> bool {
        self.counts.is_empty() && self.overflow == 0
    }

    /// A report suitable for a log line at shutdown.
    ///
    /// The point of this is that a session with a real client tells us which
    /// packets to implement next, in the order the client actually needs them.
    ///
    /// `name` comes from the title profile rather than from a table here. This
    /// module is era-neutral and a packet id means different things in different
    /// generations, so a built-in table would have printed a PES6 name for every
    /// title that is not PES6.
    pub fn report(&self, name: impl Fn(u16) -> &'static str) -> String {
        if self.is_empty() {
            return "no unhandled packets".to_string();
        }
        let mut out = format!(
            "{} requests not served, {} packets total:",
            self.distinct(),
            self.total()
        );
        for (key, stats) in self.iter() {
            out.push_str(&format!(
                "\n  {:<24} {:<20} x{:<6} body {:>4}B  {}  {}  {}",
                key.to_string(),
                key.command().unwrap_or_else(|| name(key.envelope())),
                stats.count,
                stats.first_body_len,
                stats.gap.label(),
                if stats.answered {
                    "refused "
                } else {
                    "NO REPLY"
                },
                hex(&stats.first_bytes),
            ));
        }
        if self.overflow > 0 {
            out.push_str(&format!(
                "\n  and {} packets of requests past the first {MAX_KEYS}, not itemised",
                self.overflow,
            ));
        }
        out
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_sighting_is_reported_once() {
        let mut c = Coverage::new();
        assert!(c.record(RequestKey::Id(0x1234), &[1, 2, 3], false, Gap::NoHandler));
        assert!(!c.record(RequestKey::Id(0x1234), &[9, 9], false, Gap::NoHandler));
        assert!(!c.record(RequestKey::Id(0x1234), &[], false, Gap::NoHandler));
        assert!(c.record(RequestKey::Id(0x5678), &[], false, Gap::NoHandler));

        assert_eq!(c.distinct(), 2);
        assert_eq!(c.total(), 4);
    }

    #[test]
    fn keeps_the_first_body_not_the_latest() {
        // The first one is the one captured while the client was doing something
        // known; later ones may be retries with different content.
        let mut c = Coverage::new();
        c.record(RequestKey::Id(0x1234), &[0xaa, 0xbb], false, Gap::NoHandler);
        c.record(RequestKey::Id(0x1234), &[0xcc], false, Gap::NoHandler);

        let stats = c.get(&RequestKey::Id(0x1234)).unwrap();
        assert_eq!(stats.first_body_len, 2);
        assert_eq!(stats.first_bytes, vec![0xaa, 0xbb]);
    }

    #[test]
    fn sample_is_capped() {
        let mut c = Coverage::new();
        let body = vec![7u8; 512];
        c.record(RequestKey::Id(0x0001), &body, false, Gap::NoHandler);

        let stats = c.get(&RequestKey::Id(0x0001)).unwrap();
        assert_eq!(
            stats.first_body_len, 512,
            "the true length is still recorded"
        );
        assert_eq!(stats.first_bytes.len(), SAMPLE_LEN);
    }

    #[test]
    fn report_distinguishes_refused_from_silent() {
        let mut c = Coverage::new();
        c.record(RequestKey::Id(0x4349), &[0; 4], true, Gap::NoHandler);
        c.record(RequestKey::Id(0x5020), &[0; 8], false, Gap::NoHandler);

        let report = c.report(|_| "TEST");
        assert!(report.contains("refused"), "{report}");
        assert!(report.contains("NO REPLY"), "{report}");
    }

    /// A client inventing a new command name per request stops growing the map
    /// at the limit, and its packets are still counted.
    #[test]
    fn distinct_requests_past_the_limit_are_counted_and_not_kept() {
        let mut c = Coverage::new();
        let extra = 100;
        for i in 0..MAX_KEYS + extra {
            let key = RequestKey::Named {
                envelope: 0x4300,
                command: format!("CMD_{i}"),
            };
            assert_eq!(c.record(key, &[], true, Gap::NoHandler), i < MAX_KEYS);
        }
        assert_eq!(c.distinct(), MAX_KEYS);
        assert_eq!(c.overflow(), extra as u64);
        assert_eq!(c.total(), (MAX_KEYS + extra) as u64);
        assert!(c.report(|_| "TEST").contains("not itemised"));

        // A request already held is still counted against itself.
        let held = RequestKey::Named {
            envelope: 0x4300,
            command: "CMD_0".into(),
        };
        c.record(held.clone(), &[], true, Gap::NoHandler);
        assert_eq!(c.get(&held).unwrap().count, 2);
    }

    #[test]
    fn an_overlong_command_name_is_cut_short() {
        let mut c = Coverage::new();
        // Multi-byte, so a cut at the byte limit would land inside a character.
        let name = "\u{e9}".repeat(32 << 10);
        let key = RequestKey::Named {
            envelope: 0x4300,
            command: name.clone(),
        };
        assert!(c.record(key.clone(), &[], true, Gap::NoHandler));
        assert!(
            !c.record(key, &[], true, Gap::NoHandler),
            "the same name, cut the same way"
        );
        let (kept, stats) = c.iter().next().unwrap();
        assert!(kept.command().unwrap().len() <= MAX_NAME_LEN);
        assert!(name.starts_with(kept.command().unwrap()));
        assert_eq!(stats.count, 2);
    }

    #[test]
    fn empty_report_says_so() {
        assert_eq!(Coverage::new().report(|_| "TEST"), "no unhandled packets");
    }

    #[test]
    fn a_bad_body_is_reported_apart_from_a_missing_handler() {
        // The two mean different things: one is work not done, the other is a
        // handler we believe is finished and is not.
        let mut c = Coverage::new();
        c.record(RequestKey::Id(0x4310), &[0xff], true, Gap::BadBody);
        c.record(RequestKey::Id(0x5030), &[0; 4], false, Gap::NoHandler);

        assert_eq!(c.malformed().count(), 1);
        assert_eq!(c.malformed().next().unwrap().0, &RequestKey::Id(0x4310));
        assert!(
            c.report(|_| "TEST").contains("BAD BODY"),
            "{}",
            c.report(|_| "TEST")
        );
    }
}
