//! What the PES5 and PES6 clients report while they play a competition match
//! (`0x8140`, `0x8150`-`0x8158`), checked and rolled up into tallies.
//!
//! A client counts its own side's goals, assists and bookings and sends each
//! as it happens, then sends a rating-point result at the end (READ,
//! `docs/pes6-competition.md` "The in-match reports": each client sends only
//! the events of the side it plays, `0xa63c0e`-`0xa63c38`). The server cannot
//! see the football, so it cannot know a report is true. What it can do is
//! refuse what a match cannot produce and compare what two independent
//! clients said about the same match with the score the room recorded. A
//! match whose reports pass is **agreed** and counts toward tallies; one
//! whose reports disagree is **disputed**, one with a report no honest
//! client sends is **rejected**. Both are kept, with the reason, and neither
//! counts.
//!
//! Every threshold below is CHOSEN: nothing in either client states a limit.
//! The squad size and the point range are READ (squad slots are taken modulo
//! 23, `0xa6e41a`; the points are clamped to 0.0..=40.0, `0xa5c0e0`).
//!
//! Which booking is yellow and which is red is INFERRED from their weights
//! (+1 and +10 in the client's own table, `0xa6460d`, `0xa6474d`).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::ids::{ConnId, ProfileId};

/// Squad slots a side has (READ: the client takes slots modulo 23).
pub const SQUAD_SLOTS: u8 = 23;
/// The slot byte for a goal the client names no scorer for (READ, `0xa63bd0`).
/// It is not an own goal marker: the client sends it for an own goal and for a
/// goal whose scorer record carries 0xff alike, and the goal is always
/// reported by the side it counts for. The World credits the goal to the
/// reporter's side and keeps no scorer.
pub const NO_SLOT: u8 = 0xff;
/// Rating points are a float clamped to 0..=40 (READ).
pub const MAX_POINTS: u32 = 40;
/// Slots a summary line may name (the client's tables hold 40, READ).
pub const SUMMARY_SLOTS: u8 = 40;

/// Goal reports one side may send in one match. CHOSEN.
pub const MAX_GOALS: usize = 30;
/// Bookings of the lighter kind one slot may receive. CHOSEN: two.
pub const MAX_YELLOWS_PER_SLOT: u32 = 2;
/// Reports one connection may send in [`RATE_WINDOW_SECS`]. CHOSEN: a match
/// sends under sixty events and, at its end, up to 23 summary lines.
pub const RATE_MAX: usize = 80;
/// The window of the per-connection rate limit, seconds. CHOSEN.
pub const RATE_WINDOW_SECS: i64 = 30;
/// How long after the final score a result or summary is still accepted,
/// seconds. CHOSEN: the client sends its result as the match ends, which can
/// be on either side of the room's own result.
pub const GRACE_SECS: i64 = 60;
/// A match that never gets a final score is dropped after this long. CHOSEN.
pub const OPEN_MAX_SECS: i64 = 3 * 3600;
/// Match records a competition keeps. CHOSEN.
pub const KEPT_MATCHES: usize = 100;
/// Rejected reports a competition logs. CHOSEN.
pub const KEPT_REJECTIONS: usize = 40;
/// Reports one side's log holds, accepted or not. CHOSEN.
pub const MAX_LOGGED: usize = 120;

/// One report, as the client sent it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Report {
    /// `0x8140`: the two sides' rating points as the sender computed them,
    /// and the sender's slot in the registered-team table.
    Result {
        own_points: u32,
        team_slot: u16,
        other_points: u32,
    },
    /// `0x8150`: a goal by a squad slot, [`NO_SLOT`] when the client names no
    /// scorer. The goal counts for the reporting side either way.
    Goal { scorer: u8 },
    /// `0x8152`: an assist.
    Assist { slot: u8 },
    /// `0x8156`: the lighter booking.
    Booking { slot: u8 },
    /// `0x8158`: the heavier booking.
    SendingOff { slot: u8 },
    /// `0x8154`: a summary line.
    Summary {
        slot: u8,
        record: Vec<u8>,
        first: u16,
        second: u16,
    },
}

/// Why one report was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    /// The sender is in no competition match.
    NotInMatch,
    /// The sender is not one of the match's two players.
    NotParticipant,
    /// A goal, assist or booking after the final score.
    AfterFinal,
    /// A slot outside the squad, or the none-slot where it means nothing.
    BadSlot,
    /// Points above the range the client clamps to.
    BadPoints,
    /// A second result, a repeated summary slot, or more of a kind than a
    /// match can produce.
    TooMany,
    /// An assist with no goal to have come from.
    AssistWithoutGoal,
    /// The connection sent more than [`RATE_MAX`] in the window.
    Flood,
}

impl Refusal {
    /// Plain words for a page.
    pub fn words(self) -> &'static str {
        match self {
            Refusal::NotInMatch => "Report outside a competition match",
            Refusal::NotParticipant => "Report from a player not in this match",
            Refusal::AfterFinal => "Report after the final score",
            Refusal::BadSlot => "Report names a player slot the squad does not have",
            Refusal::BadPoints => "Rating points out of range",
            Refusal::TooMany => "More reports than a match can produce",
            Refusal::Flood => "Too many reports too fast",
            Refusal::AssistWithoutGoal => "Assist with no goal",
        }
    }

    /// Whether the side that sent it is no longer trusted for this match.
    fn taints(self) -> bool {
        matches!(
            self,
            Refusal::BadSlot
                | Refusal::BadPoints
                | Refusal::TooMany
                | Refusal::Flood
                | Refusal::AssistWithoutGoal
        )
    }
}

/// A rejected report kept in the competition's log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejection {
    pub at: i64,
    pub profile: ProfileId,
    pub why: Refusal,
}

/// Where a match's record stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    /// Still being played, or waiting for the other side's result.
    Open,
    /// The reports agree with the score and with each other. Counts.
    Agreed,
    /// The reports disagree. Kept, not counted.
    Disputed,
    /// A report no honest client sends. Kept, not counted.
    Rejected,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Open => "open",
            Verdict::Agreed => "agreed",
            Verdict::Disputed => "disputed",
            Verdict::Rejected => "rejected",
        }
    }
}

/// One player's reports for one match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideReports {
    pub profile: ProfileId,
    /// Every report taken, in order.
    pub reports: Vec<Report>,
    /// Set once a report that taints was refused; the reason.
    pub tainted: Option<Refusal>,
}

impl SideReports {
    fn new(profile: ProfileId) -> Self {
        Self {
            profile,
            reports: Vec::new(),
            tainted: None,
        }
    }

    pub fn goals(&self) -> usize {
        self.reports
            .iter()
            .filter(|r| matches!(r, Report::Goal { .. }))
            .count()
    }

    fn assists(&self) -> usize {
        self.reports
            .iter()
            .filter(|r| matches!(r, Report::Assist { .. }))
            .count()
    }

    pub fn result(&self) -> Option<(u32, u16, u32)> {
        self.reports.iter().find_map(|r| match r {
            Report::Result {
                own_points,
                team_slot,
                other_points,
            } => Some((*own_points, *team_slot, *other_points)),
            _ => None,
        })
    }

    fn count_at(&self, slot: u8, pick: impl Fn(&Report) -> Option<u8>) -> u32 {
        self.reports
            .iter()
            .filter(|r| pick(r) == Some(slot))
            .count() as u32
    }
}

/// One competition match's reports and what became of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchReports {
    /// Number within its competition, from 1.
    pub number: u32,
    pub started_at: i64,
    pub home: SideReports,
    pub away: SideReports,
    /// The room's final score, once there is one: home, away.
    pub score: Option<(u32, u32)>,
    pub closed_at: Option<i64>,
    pub verdict: Verdict,
    /// Plain words for the verdict; empty while open or agreed.
    pub reason: String,
    /// An operator accepted or voided it by hand.
    #[serde(default)]
    pub by_operator: bool,
}

impl MatchReports {
    pub fn new(number: u32, home: ProfileId, away: ProfileId, now: i64) -> Self {
        Self {
            number,
            started_at: now,
            home: SideReports::new(home),
            away: SideReports::new(away),
            score: None,
            closed_at: None,
            verdict: Verdict::Open,
            reason: String::new(),
            by_operator: false,
        }
    }

    fn side_mut(&mut self, profile: ProfileId) -> Option<&mut SideReports> {
        if self.home.profile == profile {
            Some(&mut self.home)
        } else if self.away.profile == profile {
            Some(&mut self.away)
        } else {
            None
        }
    }

    pub fn has(&self, profile: ProfileId) -> bool {
        self.home.profile == profile || self.away.profile == profile
    }

    /// Take one report from `profile`, or say why not.
    pub fn submit(&mut self, profile: ProfileId, report: Report, now: i64) -> Result<(), Refusal> {
        let final_score = self.score.is_some();
        let closed_at = self.closed_at;
        let Some(side) = self.side_mut(profile) else {
            return Err(Refusal::NotParticipant);
        };
        if final_score && now > closed_at.unwrap_or(now) + GRACE_SECS {
            return Err(Refusal::AfterFinal);
        }
        side_check(side, &report, final_score)?;
        if side.reports.len() >= MAX_LOGGED {
            return Err(Refusal::TooMany);
        }
        side.reports.push(report);
        Ok(())
    }

    /// Record the refusal against the side that caused it.
    pub fn taint(&mut self, profile: ProfileId, why: Refusal) {
        if why.taints() {
            if let Some(side) = self.side_mut(profile) {
                side.tainted.get_or_insert(why);
            }
        }
    }

    /// The room recorded the final score.
    pub fn finish(&mut self, home: u32, away: u32, now: i64) {
        if self.score.is_none() {
            self.score = Some((home, away));
            self.closed_at = Some(now);
        }
    }

    /// Whether the verdict can be reached: the score is in and either both
    /// results are or the grace is over.
    pub fn ready(&self, now: i64) -> bool {
        self.verdict == Verdict::Open
            && self.score.is_some()
            && (self.home.result().is_some() && self.away.result().is_some()
                || now >= self.closed_at.unwrap_or(now) + GRACE_SECS)
    }

    /// Reach the verdict. Does nothing unless [`Self::ready`].
    pub fn judge(&mut self, now: i64) -> Verdict {
        if !self.ready(now) {
            return self.verdict;
        }
        let (hs, as_) = self.score.expect("ready implies a score");
        let (verdict, reason) = if let Some(why) = self.home.tainted.or(self.away.tainted) {
            (Verdict::Rejected, why.words().to_string())
        } else if self.home.goals() as u32 != hs || self.away.goals() as u32 != as_ {
            (
                Verdict::Disputed,
                format!(
                    "Goal reports do not add up to the final score: {}-{} reported, {hs}-{as_} played",
                    self.home.goals(),
                    self.away.goals()
                ),
            )
        } else if let (Some(h), Some(a)) = (self.home.result(), self.away.result()) {
            if h.0 != a.2 || h.2 != a.0 {
                (
                    Verdict::Disputed,
                    format!("Rating points disagree: {}-{} vs {}-{}", h.0, h.2, a.2, a.0),
                )
            } else {
                (Verdict::Agreed, String::new())
            }
        } else {
            (Verdict::Agreed, String::new())
        };
        self.verdict = verdict;
        self.reason = reason;
        verdict
    }

    /// Set the verdict by hand.
    pub fn decide(&mut self, verdict: Verdict) {
        self.verdict = verdict;
        self.by_operator = true;
        if verdict == Verdict::Agreed {
            self.reason.clear();
        } else {
            self.reason = "Set by an operator".into();
        }
    }
}

fn side_check(side: &SideReports, report: &Report, final_score: bool) -> Result<(), Refusal> {
    match report {
        Report::Result {
            own_points,
            other_points,
            ..
        } => {
            if *own_points > MAX_POINTS || *other_points > MAX_POINTS {
                return Err(Refusal::BadPoints);
            }
            if side.result().is_some() {
                return Err(Refusal::TooMany);
            }
        }
        Report::Summary { slot, .. } => {
            if *slot >= SUMMARY_SLOTS {
                return Err(Refusal::BadSlot);
            }
            if side
                .reports
                .iter()
                .any(|r| matches!(r, Report::Summary { slot: s, .. } if s == slot))
            {
                return Err(Refusal::TooMany);
            }
        }
        _ if final_score => return Err(Refusal::AfterFinal),
        Report::Goal { scorer } => {
            if *scorer != NO_SLOT && *scorer >= SQUAD_SLOTS {
                return Err(Refusal::BadSlot);
            }
            if side.goals() >= MAX_GOALS {
                return Err(Refusal::TooMany);
            }
        }
        Report::Assist { slot } => {
            if *slot >= SQUAD_SLOTS {
                return Err(Refusal::BadSlot);
            }
            if side.assists() >= side.goals() {
                return Err(Refusal::AssistWithoutGoal);
            }
        }
        Report::Booking { slot } => {
            if *slot >= SQUAD_SLOTS {
                return Err(Refusal::BadSlot);
            }
            let yellows = side.count_at(*slot, |r| match r {
                Report::Booking { slot } => Some(*slot),
                _ => None,
            });
            if yellows >= MAX_YELLOWS_PER_SLOT {
                return Err(Refusal::TooMany);
            }
        }
        Report::SendingOff { slot } => {
            if *slot >= SQUAD_SLOTS {
                return Err(Refusal::BadSlot);
            }
            let reds = side.count_at(*slot, |r| match r {
                Report::SendingOff { slot } => Some(*slot),
                _ => None,
            });
            if reds >= 1 {
                return Err(Refusal::TooMany);
            }
        }
    }
    Ok(())
}

/// One squad slot's totals across a competition's agreed matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotTally {
    pub profile: ProfileId,
    pub slot: u8,
    pub goals: u32,
    pub assists: u32,
    pub yellows: u32,
    pub reds: u32,
}

/// A competition's tallies. Only agreed matches are added.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tallies {
    pub slots: Vec<SlotTally>,
    /// Agreed matches each profile took part in.
    pub matches: Vec<(ProfileId, u32)>,
}

/// One profile's totals.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProfileTotals {
    pub goals: u32,
    pub assists: u32,
    pub yellows: u32,
    pub reds: u32,
    pub matches: u32,
}

impl Tallies {
    fn slot(&mut self, profile: ProfileId, slot: u8) -> &mut SlotTally {
        if let Some(i) = self
            .slots
            .iter()
            .position(|t| t.profile == profile && t.slot == slot)
        {
            return &mut self.slots[i];
        }
        self.slots.push(SlotTally {
            profile,
            slot,
            goals: 0,
            assists: 0,
            yellows: 0,
            reds: 0,
        });
        self.slots.last_mut().expect("just pushed")
    }

    /// Add one agreed match.
    pub fn add(&mut self, m: &MatchReports) {
        for side in [&m.home, &m.away] {
            match self.matches.iter_mut().find(|(p, _)| *p == side.profile) {
                Some((_, n)) => *n += 1,
                None => self.matches.push((side.profile, 1)),
            }
            for r in &side.reports {
                match r {
                    Report::Goal { scorer } if *scorer != NO_SLOT => {
                        self.slot(side.profile, *scorer).goals += 1
                    }
                    Report::Assist { slot } => self.slot(side.profile, *slot).assists += 1,
                    Report::Booking { slot } => self.slot(side.profile, *slot).yellows += 1,
                    Report::SendingOff { slot } => self.slot(side.profile, *slot).reds += 1,
                    _ => {}
                }
            }
        }
    }

    /// Take one match back out (an operator voided an agreed record).
    pub fn remove(&mut self, m: &MatchReports) {
        for side in [&m.home, &m.away] {
            if let Some((_, n)) = self.matches.iter_mut().find(|(p, _)| *p == side.profile) {
                *n = n.saturating_sub(1);
            }
            for r in &side.reports {
                let (slot, pick): (u8, fn(&mut SlotTally) -> &mut u32) = match r {
                    Report::Goal { scorer } if *scorer != NO_SLOT => (*scorer, |t| &mut t.goals),
                    Report::Assist { slot } => (*slot, |t| &mut t.assists),
                    Report::Booking { slot } => (*slot, |t| &mut t.yellows),
                    Report::SendingOff { slot } => (*slot, |t| &mut t.reds),
                    _ => continue,
                };
                if let Some(t) = self
                    .slots
                    .iter_mut()
                    .find(|t| t.profile == side.profile && t.slot == slot)
                {
                    let v = pick(t);
                    *v = v.saturating_sub(1);
                }
            }
        }
    }

    pub fn totals(&self, profile: ProfileId) -> ProfileTotals {
        let mut t = ProfileTotals {
            matches: self
                .matches
                .iter()
                .find(|(p, _)| *p == profile)
                .map_or(0, |(_, n)| *n),
            ..ProfileTotals::default()
        };
        for s in self.slots.iter().filter(|s| s.profile == profile) {
            t.goals += s.goals;
            t.assists += s.assists;
            t.yellows += s.yellows;
            t.reds += s.reds;
        }
        t
    }
}

/// A per-connection sliding window.
#[derive(Debug, Default)]
pub struct RateLimits {
    seen: HashMap<ConnId, Vec<i64>>,
}

impl RateLimits {
    /// Count one report at `now`; false when the connection is over the limit.
    pub fn allow(&mut self, conn: ConnId, now: i64) -> bool {
        let w = self.seen.entry(conn).or_default();
        w.retain(|t| *t > now - RATE_WINDOW_SECS);
        if w.len() >= RATE_MAX {
            return false;
        }
        w.push(now);
        true
    }

    /// Drop windows that have emptied.
    pub fn prune(&mut self, now: i64) {
        self.seen.retain(|_, w| {
            w.retain(|t| *t > now - RATE_WINDOW_SECS);
            !w.is_empty()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m() -> MatchReports {
        MatchReports::new(1, ProfileId(1), ProfileId(2), 100)
    }

    #[test]
    fn an_honest_match_is_agreed_and_tallied() {
        let mut m = m();
        let (a, b) = (ProfileId(1), ProfileId(2));
        for r in [
            Report::Goal { scorer: 9 },
            Report::Assist { slot: 4 },
            Report::Goal { scorer: 9 },
        ] {
            m.submit(a, r, 110).unwrap();
        }
        m.submit(b, Report::Goal { scorer: 7 }, 120).unwrap();
        m.submit(b, Report::Booking { slot: 3 }, 125).unwrap();
        m.finish(2, 1, 400);
        m.submit(
            a,
            Report::Result {
                own_points: 30,
                team_slot: 0,
                other_points: 10,
            },
            401,
        )
        .unwrap();
        assert_eq!(m.judge(401), Verdict::Open);
        m.submit(
            b,
            Report::Result {
                own_points: 10,
                team_slot: 1,
                other_points: 30,
            },
            402,
        )
        .unwrap();
        assert_eq!(m.judge(402), Verdict::Agreed);
        let mut t = Tallies::default();
        t.add(&m);
        let ta = t.totals(a);
        assert_eq!((ta.goals, ta.assists, ta.matches), (2, 1, 1));
        let tb = t.totals(b);
        assert_eq!((tb.goals, tb.yellows), (1, 1));
        t.remove(&m);
        assert_eq!(t.totals(a), ProfileTotals::default());
    }

    #[test]
    fn a_score_that_the_goal_reports_do_not_match_is_disputed() {
        let mut m = m();
        m.submit(ProfileId(1), Report::Goal { scorer: 9 }, 110)
            .unwrap();
        m.finish(2, 0, 400);
        assert_eq!(m.judge(500), Verdict::Disputed);
        assert!(
            m.reason.contains("Goal reports do not add up"),
            "{}",
            m.reason
        );
    }

    #[test]
    fn mirrored_points_must_mirror() {
        let mut m = m();
        m.finish(0, 0, 400);
        m.submit(
            ProfileId(1),
            Report::Result {
                own_points: 30,
                team_slot: 0,
                other_points: 10,
            },
            401,
        )
        .unwrap();
        m.submit(
            ProfileId(2),
            Report::Result {
                own_points: 25,
                team_slot: 0,
                other_points: 15,
            },
            401,
        )
        .unwrap();
        assert_eq!(m.judge(401), Verdict::Disputed);
        assert!(m.reason.starts_with("Rating points disagree"));
    }

    #[test]
    fn a_forged_slot_rejects_the_side() {
        let mut m = m();
        let a = ProfileId(1);
        let why = m.submit(a, Report::Goal { scorer: 200 }, 110).unwrap_err();
        assert_eq!(why, Refusal::BadSlot);
        m.taint(a, why);
        assert_eq!(
            m.submit(a, Report::Assist { slot: 0xff }, 111).unwrap_err(),
            Refusal::BadSlot
        );
        m.finish(0, 0, 400);
        assert_eq!(m.judge(500), Verdict::Rejected);
        assert_eq!(m.reason, Refusal::BadSlot.words());
    }

    #[test]
    fn a_stranger_is_not_a_participant() {
        let mut m = m();
        assert_eq!(
            m.submit(ProfileId(9), Report::Goal { scorer: 1 }, 110)
                .unwrap_err(),
            Refusal::NotParticipant
        );
        assert!(m.home.reports.is_empty() && m.away.reports.is_empty());
    }

    #[test]
    fn a_flood_of_goals_is_capped_and_the_rate_limit_trips() {
        let mut m = m();
        let a = ProfileId(1);
        let mut refused = None;
        for _ in 0..40 {
            if let Err(why) = m.submit(a, Report::Goal { scorer: 1 }, 110) {
                refused = Some(why);
                break;
            }
        }
        assert_eq!(refused, Some(Refusal::TooMany));
        assert_eq!(m.home.goals(), MAX_GOALS);
        let mut rl = RateLimits::default();
        let c = ConnId(1);
        let allowed = (0..200).filter(|_| rl.allow(c, 10)).count();
        assert_eq!(allowed, RATE_MAX);
        assert!(rl.allow(c, 10 + RATE_WINDOW_SECS + 1));
    }

    #[test]
    fn events_after_the_final_score_are_refused_but_a_result_is_not() {
        let mut m = m();
        m.finish(0, 0, 400);
        assert_eq!(
            m.submit(ProfileId(1), Report::Goal { scorer: 1 }, 401)
                .unwrap_err(),
            Refusal::AfterFinal
        );
        assert!(m
            .submit(
                ProfileId(1),
                Report::Result {
                    own_points: 1,
                    team_slot: 0,
                    other_points: 1
                },
                401
            )
            .is_ok());
        assert!(m
            .submit(
                ProfileId(1),
                Report::Result {
                    own_points: 1,
                    team_slot: 0,
                    other_points: 1
                },
                402
            )
            .is_err());
    }
}
