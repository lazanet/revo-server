//! The World's side of the competition match reports: which match a report
//! belongs to, whether its sender may make it, and what becomes of a match's
//! reports once it has a final score. The rules and thresholds are in
//! `crate::competition_reports`.
//!
//! A report is taken only from an entrant who is a player of a qualifying
//! match in play (or, for a result or summary, one that has just ended). The
//! match is the one the room recorded, so its sides and final score are the
//! World's own and a client's reports are checked against them, never the
//! other way round.

use super::competitions::CompeKey;
use super::World;
use crate::command::Outcome;
use crate::competition::qualifying_compe;
use crate::competition_reports::{
    MatchReports, RateLimits, Refusal, Rejection, Report, Verdict, KEPT_MATCHES, KEPT_REJECTIONS,
    OPEN_MAX_SECS,
};
use crate::ids::{ConnId, ProfileId};
use crate::model::{MatchPhase, Score};

/// Matches being reported on, and the per-connection rate windows.
#[derive(Debug, Default)]
pub(super) struct Reports {
    active: Vec<(CompeKey, MatchReports)>,
    limits: RateLimits,
}

impl World {
    fn report_match_index(&self, key: CompeKey, profile: ProfileId) -> Option<usize> {
        self.reports
            .active
            .iter()
            .position(|(k, m)| *k == key && m.has(profile))
    }

    /// The qualifying match `conn` is playing now: its two players.
    fn playing_pair(
        &self,
        conn: ConnId,
        key: CompeKey,
        profile: ProfileId,
    ) -> Result<(ProfileId, ProfileId), Refusal> {
        let (lobby, room) = self.room_of(conn).ok_or(Refusal::NotInMatch)?;
        let r = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .ok_or(Refusal::NotInMatch)?;
        let in_this_cup = r
            .quick_match
            .and_then(|c| qualifying_compe(c.mode))
            .is_some_and(|id| id == key.id);
        // A fixed-binary match is Playing from its kickoff; a key-value one
        // has its sides fixed once a period or goal was reported.
        if !in_this_cup || !(r.match_state.phase == MatchPhase::Playing || r.kicked_off) {
            return Err(Refusal::NotInMatch);
        }
        let (Some(home), Some(away)) = (r.match_state.home, r.match_state.away) else {
            return Err(Refusal::NotInMatch);
        };
        if profile != home && profile != away {
            return Err(Refusal::NotParticipant);
        }
        Ok((home, away))
    }

    fn next_report_number(&self, key: CompeKey) -> u32 {
        self.competitions
            .get(&key)
            .into_iter()
            .flat_map(|r| r.record.reports.iter().map(|m| m.number))
            .chain(
                self.reports
                    .active
                    .iter()
                    .filter(|(k, _)| *k == key)
                    .map(|(_, m)| m.number),
            )
            .max()
            .unwrap_or(0)
            + 1
    }

    pub(super) fn on_competition_report(&mut self, conn: ConnId, report: Report) -> Outcome {
        let now = self.now;
        let allowed = self.reports.limits.allow(conn, now);
        let Some((key, profile)) = self.competition_of(conn) else {
            return Outcome::default();
        };
        let index = match self.report_match_index(key, profile) {
            Some(i) => i,
            None => match self.playing_pair(conn, key, profile) {
                Ok((home, away)) => {
                    let next = self.next_report_number(key);
                    self.reports
                        .active
                        .push((key, MatchReports::new(next, home, away, now)));
                    self.reports.active.len() - 1
                }
                Err(why) => return self.log_rejection(key, profile, why),
            },
        };
        let m = &mut self.reports.active[index].1;
        let result = if allowed {
            m.submit(profile, report, now)
        } else {
            Err(Refusal::Flood)
        };
        if let Err(why) = result {
            m.taint(profile, why);
            return Outcome::default();
        }
        self.judge_if_ready(index)
    }

    /// Keep a report refused outside any match in the competition's log.
    fn log_rejection(&mut self, key: CompeKey, profile: ProfileId, why: Refusal) -> Outcome {
        let now = self.now;
        let Some(r) = self.competitions.get_mut(&key) else {
            return Outcome::default();
        };
        r.record.rejections.push(Rejection {
            at: now,
            profile,
            why,
        });
        let over = r.record.rejections.len().saturating_sub(KEPT_REJECTIONS);
        r.record.rejections.drain(..over);
        Outcome::default().with_event(self.saved(key))
    }

    /// The room recorded a qualifying match's score: close its reports.
    pub(super) fn finish_reports(
        &mut self,
        key: CompeKey,
        home: ProfileId,
        away: ProfileId,
        score: Score,
    ) {
        let now = self.now;
        let i = match self
            .reports
            .active
            .iter()
            .position(|(k, m)| *k == key && m.home.profile == home && m.away.profile == away)
        {
            Some(i) => i,
            None => {
                // A match nobody reported an event in (a goalless one) still
                // has results to come.
                let number = self.next_report_number(key);
                self.reports
                    .active
                    .push((key, MatchReports::new(number, home, away, now)));
                self.reports.active.len() - 1
            }
        };
        self.reports.active[i].1.finish(score.home, score.away, now);
        // The caller saves the competition; a verdict reached here is in it.
        let _ = self.judge_if_ready(i);
    }

    /// Reach a verdict if the match is ready, and move it into its
    /// competition's record, counting it if agreed.
    fn judge_if_ready(&mut self, index: usize) -> Outcome {
        let now = self.now;
        let verdict = self.reports.active[index].1.judge(now);
        if verdict == Verdict::Open {
            return Outcome::default();
        }
        let (key, m) = self.reports.active.remove(index);
        // Nobody reported anything: a client that sends no reports is not a
        // dispute, and there is nothing to keep.
        if m.home.reports.is_empty() && m.away.reports.is_empty() {
            return Outcome::default();
        }
        self.file_report(key, m)
    }

    fn file_report(&mut self, key: CompeKey, m: MatchReports) -> Outcome {
        let Some(r) = self.competitions.get_mut(&key) else {
            return Outcome::default();
        };
        if m.verdict == Verdict::Agreed {
            r.record.tallies.add(&m);
        }
        r.record.reports.push(m);
        let over = r.record.reports.len().saturating_sub(KEPT_MATCHES);
        r.record.reports.drain(..over);
        Outcome::default().with_event(self.saved(key))
    }

    /// Judge matches whose grace is over and drop ones that never ended.
    pub(super) fn settle_reports(&mut self) -> Outcome {
        let now = self.now;
        self.reports.limits.prune(now);
        let mut outcome = Outcome::default();
        let mut i = 0;
        while i < self.reports.active.len() {
            let m = &self.reports.active[i].1;
            if m.ready(now) {
                outcome = outcome.merged(self.judge_if_ready(i));
            } else if m.score.is_none() && now - m.started_at > OPEN_MAX_SECS {
                let (key, mut m) = self.reports.active.remove(i);
                m.verdict = Verdict::Rejected;
                m.reason = "The match never finished".into();
                outcome = outcome.merged(self.file_report(key, m));
            } else {
                i += 1;
            }
        }
        outcome
    }

    /// An operator counts or voids one record.
    pub(super) fn decide_report(&mut self, key: CompeKey, number: u32, accept: bool) -> Outcome {
        let Some(r) = self.competitions.get_mut(&key) else {
            return Outcome::default();
        };
        let Some(m) = r.record.reports.iter_mut().find(|m| m.number == number) else {
            return Outcome::default();
        };
        match (accept, m.verdict) {
            (true, Verdict::Agreed) | (false, Verdict::Rejected) => return Outcome::default(),
            (true, _) => {
                m.decide(Verdict::Agreed);
                let m = m.clone();
                r.record.tallies.add(&m);
            }
            (false, was) => {
                m.decide(Verdict::Rejected);
                let m = m.clone();
                if was == Verdict::Agreed {
                    r.record.tallies.remove(&m);
                }
            }
        }
        Outcome::default().with_event(self.saved(key))
    }
}
