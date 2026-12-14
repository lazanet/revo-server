//! An allowlist for `CMD_CHECK_CHEAT`, PES 2013/2017/2021's own anti-tamper
//! report.
//!
//! All three send the same four fields - OBSERVED, the same names in
//! `corpus/pes2013/reference/command-schema-from-dump.txt`,
//! `corpus/pes2017/reference/command-schema.txt` and
//! `corpus/pes2021/reference/command-schema.txt`: `dlc_type`, `dlc_version`,
//! `entry_check_sum`, `param_check_sum`. `command-errors.txt` names
//! `ERR_PARAMCHECK_FAILED` as one of this command's own refusals (PES 2013),
//! so a mismatch is answered with a code the client already has a path for on
//! this exact command, rather than a general refusal repurposed.
//!
//! Off by default, the same shape as `World::set_roster_comparison`
//! (PES5/PES6's `compareHash`): an empty allowlist accepts every report,
//! matching this project's default of trusting whatever a client sends.
//!
//! # What this does not do
//!
//! It does not compare one player's checksums against their actual opponent's.
//! This era's context handlers answer one connection's own requests and hold
//! no notion of "the match this pid is about to play" - that lives in
//! `pairing.rs`, `pes2013_compe.rs`, `pes2021_rooms.rs` and the room-join path,
//! several call sites per era with no single point all of them pass through
//! (unlike the fixed-binary era's `Command::SetParticipation`, which is why
//! `compare_roster` could be a single check in `World`). Recording every
//! reported checksum and comparing against whoever the reporting player is
//! actually paired or seated with is a real gap this leaves open; see
//! `docs/networking.md`. What is built instead is what the allowlist alone can
//! do without that wiring: refuse a report whose checksums are not on an
//! operator-curated list of accepted builds.
use std::collections::HashSet;
use std::sync::Arc;

/// What a client whose digests differ from the reference is subjected to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum IntegrityAction {
    /// Log it (and so list it on the admin errors page) and change nothing.
    #[default]
    Flag,
    /// Flag it, and refuse the client ranked matchmaking.
    RefuseRanked,
}

/// The digests of the reference install, and what a different client gets.
///
/// CHOSEN: which of `entry_check_sum` and `param_check_sum` covers which data
/// is not established by anything in the repo (the client's field names are the
/// only evidence), so they are configured under those names. A digest left
/// `None` is not compared.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reference {
    entry: Option<String>,
    param: Option<String>,
    action: IntegrityAction,
}

/// Accepted `(entry_check_sum, param_check_sum)` pairs, and optionally the
/// reference digests of a stock install. `None` allowlist means the check is
/// off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheatPolicy(Option<Arc<HashSet<(String, String)>>>, Option<Reference>);

impl CheatPolicy {
    /// Off: every report is accepted. The default.
    pub fn disabled() -> Self {
        Self(None, None)
    }

    /// On, accepting only the given pairs. An empty allowlist is treated the
    /// same as `disabled`, because an operator who enables the check with
    /// nothing on the list almost certainly meant to list something, and
    /// refusing every player is a worse default than accepting all of them.
    pub fn allowing(pairs: impl IntoIterator<Item = (String, String)>) -> Self {
        let set: HashSet<_> = pairs.into_iter().collect();
        if set.is_empty() {
            Self(None, None)
        } else {
            Self(Some(Arc::new(set)), None)
        }
    }

    /// Adds the reference digests. With neither digest given the policy has
    /// no reference.
    pub fn with_reference(
        mut self,
        entry: Option<String>,
        param: Option<String>,
        action: IntegrityAction,
    ) -> Self {
        let clean = |d: Option<String>| {
            d.map(|d| d.trim().to_ascii_lowercase())
                .filter(|d| !d.is_empty())
        };
        let (entry, param) = (clean(entry), clean(param));
        self.1 = (entry.is_some() || param.is_some()).then_some(Reference {
            entry,
            param,
            action,
        });
        self
    }

    /// What differs from the reference, as a line for the log, or `None` when
    /// there is no reference or the report matches it.
    pub fn deviation(&self, entry_check_sum: &str, param_check_sum: &str) -> Option<String> {
        let r = self.1.as_ref()?;
        let differs = |want: &Option<String>, got: &str| {
            want.as_deref()
                .is_some_and(|w| !w.eq_ignore_ascii_case(got.trim()))
        };
        let mut parts = Vec::new();
        if differs(&r.entry, entry_check_sum) {
            parts.push(format!("entry_check_sum {entry_check_sum}"));
        }
        if differs(&r.param, param_check_sum) {
            parts.push(format!("param_check_sum {param_check_sum}"));
        }
        (!parts.is_empty()).then(|| format!("differs from the reference: {}", parts.join(", ")))
    }

    /// Whether a client that deviates is barred from ranked matchmaking.
    pub fn refuses_ranked(&self) -> bool {
        self.1
            .as_ref()
            .is_some_and(|r| r.action == IntegrityAction::RefuseRanked)
    }

    /// Whether a report of these checksums is accepted.
    pub fn accepts(&self, entry_check_sum: &str, param_check_sum: &str) -> bool {
        match &self.0 {
            None => true,
            Some(set) => set.contains(&(entry_check_sum.to_string(), param_check_sum.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_accepts_anything() {
        let policy = CheatPolicy::disabled();
        assert!(policy.accepts("", ""));
        assert!(policy.accepts("deadbeef", "cafef00d"));
    }

    #[test]
    fn an_empty_allowlist_behaves_as_disabled() {
        let policy = CheatPolicy::allowing(Vec::new());
        assert!(policy.accepts("deadbeef", "cafef00d"));
    }

    #[test]
    fn a_listed_pair_is_accepted_and_others_are_not() {
        let policy = CheatPolicy::allowing([("entry1".to_string(), "param1".to_string())]);
        assert!(policy.accepts("entry1", "param1"));
        assert!(
            !policy.accepts("entry1", "param2"),
            "the pair must match exactly"
        );
        assert!(!policy.accepts("other", "other"));
    }

    #[test]
    fn reference_digests_compare_case_blind_and_name_what_differs() {
        let policy = CheatPolicy::disabled().with_reference(
            Some("AA11".into()),
            Some("bb22".into()),
            IntegrityAction::RefuseRanked,
        );
        assert_eq!(policy.deviation("aa11", "BB22 "), None);
        let d = policy.deviation("aa11", "zz").unwrap();
        assert!(d.contains("param_check_sum zz") && !d.contains("entry_check_sum"));
        assert!(policy.refuses_ranked());
    }

    #[test]
    fn no_reference_means_no_deviation_and_a_flag_does_not_refuse() {
        assert_eq!(CheatPolicy::disabled().deviation("x", "y"), None);
        let flag =
            CheatPolicy::disabled().with_reference(None, Some("p".into()), IntegrityAction::Flag);
        assert!(flag.deviation("anything", "q").is_some());
        assert_eq!(flag.deviation("anything", "p"), None);
        assert!(!flag.refuses_ranked());
        let none =
            CheatPolicy::disabled().with_reference(Some(" ".into()), None, IntegrityAction::Flag);
        assert_eq!(none.deviation("a", "b"), None);
    }
}
