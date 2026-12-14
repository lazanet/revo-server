//! An operator correcting a recorded match, or renaming a profile.
//!
//! Editing a score or deleting a match recounts each of its players from
//! the stored matches they played this season: counts, goals, play time and
//! streaks come out exactly as if the match had always been as it now is.
//! The rating moves by the change in that one match's rating step, worked
//! from the ratings both sides had before it (chosen: later matches are not
//! replayed against the opponents' changed ratings). The division standing
//! and the disconnect count stay as they are, but a deleted walkout no
//! longer counts against its leaver. Ladder points move the same way: the
//! match's own step is taken back and the edited match scored from the
//! points before it.

use super::*;
use crate::model::Period;
use crate::records::{MatchRecord, PlayerStats};

/// What an operator does to one recorded match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchEdit {
    /// Set the final score. With `regular` (home, away) the goals up to the
    /// end of the second half are those, and the rest of the score is extra
    /// time; without it all of the score is in the first half.
    Score {
        match_id: MatchId,
        home: u8,
        away: u8,
        regular: Option<(u8, u8)>,
    },
    Delete {
        match_id: MatchId,
    },
}

impl MatchEdit {
    pub fn match_id(self) -> MatchId {
        match self {
            Self::Score { match_id, .. } | Self::Delete { match_id } => match_id,
        }
    }
}

/// `record` with its score set, and its winner and rating steps worked out
/// again from the ratings both sides had before it.
pub fn rescored(
    record: &MatchRecord,
    home: u8,
    away: u8,
    rules: &crate::standings::DivisionRules,
) -> MatchRecord {
    rescored_with_regular(record, home, away, None, rules)
}

/// [`rescored`] with the goals of regular time given apart. A regular-time
/// figure above the final score is cut to it, since a score cannot fall in
/// extra time.
pub fn rescored_with_regular(
    record: &MatchRecord,
    home: u8,
    away: u8,
    regular: Option<(u8, u8)>,
    rules: &crate::standings::DivisionRules,
) -> MatchRecord {
    let mut r = record.clone();
    let (reg_home, reg_away) = regular.map_or((home, away), |(h, a)| (h.min(home), a.min(away)));
    r.home.goals = [reg_home, 0, home - reg_home, 0, 0];
    r.away.goals = [reg_away, 0, away - reg_away, 0, 0];
    if home > reg_home || away > reg_away {
        r.last_period = Period::ExtraFirst.max_with(r.last_period);
    }
    if let Some(extra) = r.extra.as_mut() {
        extra.regular_time = (u32::from(reg_home), u32::from(reg_away));
    }
    r.winner = match home.cmp(&away) {
        std::cmp::Ordering::Greater => Some(Side::Home),
        std::cmp::Ordering::Less => Some(Side::Away),
        std::cmp::Ordering::Equal => None,
    };
    let befores = (
        record.home.progress.map(|p| p.rating_before),
        record.away.progress.map(|p| p.rating_before),
    );
    for side in [Side::Home, Side::Away] {
        let (mine, theirs) = match side {
            Side::Home => (befores.0, befores.1),
            Side::Away => (befores.1, befores.0),
        };
        let finish = r.finish(side);
        let line = match side {
            Side::Home => &mut r.home,
            Side::Away => &mut r.away,
        };
        if let (Some(p), Some(mine), Some(finish)) = (line.progress.as_mut(), mine, finish) {
            p.finish = finish;
            p.rating_after = crate::records::rated(mine, theirs.unwrap_or(mine), finish);
            let (mine_team, their_team) = match side {
                Side::Home => (record.home.team, record.away.team),
                Side::Away => (record.away.team, record.home.team),
            };
            p.points = crate::standings::league_points(finish)
                + rules.strength_bonus(finish, mine_team, their_team);
        }
    }
    r
}

impl World {
    /// Correct or delete one recorded match. `history` is every stored match
    /// its players played, the one being changed among them, as storage
    /// holds them.
    pub(super) fn on_admin_edit_match(
        &mut self,
        edit: MatchEdit,
        mut history: Vec<MatchRecord>,
    ) -> Outcome {
        let id = edit.match_id();
        let Some(old) = history.iter().find(|r| r.match_id == id).cloned() else {
            return Outcome::default();
        };
        let mut new = match edit {
            MatchEdit::Score {
                home,
                away,
                regular,
                ..
            } => Some(rescored_with_regular(
                &old,
                home,
                away,
                regular,
                &self.records.division_rules(),
            )),
            MatchEdit::Delete { .. } => None,
        };
        // The ladder: take back what the match moved, then score the edited
        // one from the points both sides had before it (chosen, as for the
        // rating: later matches are not replayed).
        let ladder_of = |r: &MatchRecord, p: ProfileId| -> i64 {
            r.side_of(p)
                .and_then(|side| r.side(side).progress)
                .map_or(0, |progress| progress.ladder_delta)
        };
        let players = old.participants();
        let moved = players.iter().any(|p| ladder_of(&old, *p) != 0);
        if moved {
            for p in &players {
                let mut s = self.records.stats(*p);
                s.ladder = (i64::from(s.ladder) - ladder_of(&old, *p)).clamp(0, i64::from(u32::MAX))
                    as u32;
                self.records.restore_stats([(*p, s)]);
            }
            if let Some(new) = new.as_mut() {
                let (h, a) = self.records.ladder_deltas(new);
                if let Some(p) = new.home.progress.as_mut() {
                    p.ladder_delta = h;
                }
                if let Some(p) = new.away.progress.as_mut() {
                    p.ladder_delta = a;
                }
            }
        }
        history.retain(|r| r.match_id != id);
        if let Some(new) = &new {
            history.push(new.clone());
        }
        history.sort_by_key(|r| r.match_id);
        let season = self.records.season();
        let counted = |r: &MatchRecord| r.season == season || (r.season == 0 && season == 1);
        let mut outcome = Outcome::default().with_event(Event::MatchEdited {
            match_id: id,
            record: new.clone().map(Box::new),
        });
        for p in &players {
            let mut fresh = PlayerStats::default();
            for r in history
                .iter()
                .filter(|r| counted(r) && r.participants().contains(p))
            {
                fresh.apply(r, *p);
            }
            let mut stats = self.records.stats(*p);
            stats.played = fresh.played;
            stats.won = fresh.won;
            stats.drawn = fresh.drawn;
            stats.lost = fresh.lost;
            stats.goals_for = fresh.goals_for;
            stats.goals_against = fresh.goals_against;
            stats.disconnect_wins = fresh.disconnect_wins;
            stats.disconnect_losses = fresh.disconnect_losses;
            stats.win_streak = fresh.win_streak;
            stats.best_win_streak = fresh.best_win_streak;
            stats.play_seconds = fresh.play_seconds;
            // The rating moves by the change in this match's step.
            let step = |r: &MatchRecord| {
                let side = r.side_of(*p)?;
                let line = r.side(side);
                let progress = line.progress.filter(|_| line.profile == *p)?;
                Some(i64::from(progress.rating_after) - i64::from(progress.rating_before))
            };
            let before = step(&old).unwrap_or(0);
            let after = new.as_ref().and_then(step).unwrap_or(0);
            if before != after && stats.rating != 0 {
                stats.rating =
                    (i64::from(stats.rating) + after - before).clamp(0, i64::from(u32::MAX)) as u32;
            }
            if moved {
                let after = new.as_ref().map_or(0, |n| ladder_of(n, *p));
                stats.ladder =
                    (i64::from(stats.ladder) + after).clamp(0, i64::from(u32::MAX)) as u32;
            }
            if new.is_none() && old.abandoned_by == Some(*p) {
                stats.disconnects = stats.disconnects.saturating_sub(1);
            }
            self.records.restore_stats([(*p, stats)]);
            outcome = outcome.with_event(Event::StatsRecounted {
                profile: *p,
                stats: Box::new(stats),
            });
        }
        self.records.replace_match(id, new);
        self.refresh_stats(&players);
        outcome
    }

    /// Set a profile's division, its season's league points or its ladder
    /// points. The division is held to the rules in force (1 to
    /// `DivisionRules::divisions`) and ladder points to the 0 to 1000 scale,
    /// so a value the rules cannot hold is cut to the nearest one they can.
    /// A profile with no record yet is created by it. The new totals are
    /// stored as the recount of a match edit is (`Event::StatsRecounted`).
    pub(super) fn on_admin_set_standing(
        &mut self,
        profile: ProfileId,
        division: Option<u8>,
        season_points: Option<u32>,
        ladder: Option<u32>,
    ) -> Outcome {
        let rules = self.records.division_rules();
        let mut stats = self.records.stats(profile);
        if division.is_some() || season_points.is_some() {
            let mut standing = rules.placed(stats.standing);
            if let Some(d) = division {
                standing.division = d.clamp(1, rules.divisions.max(1));
            }
            if let Some(p) = season_points {
                standing.season_points = p;
            }
            stats.standing = standing;
        }
        if let Some(l) = ladder {
            stats.ladder = l.min(1000);
        }
        self.records.restore_stats([(profile, stats)]);
        self.refresh_stats(&[profile]);
        Outcome::default().with_event(Event::StatsRecounted {
            profile,
            stats: Box::new(stats),
        })
    }

    /// Rename a profile nobody is playing, to a name nobody holds. Nothing
    /// happens otherwise; the panel checks both before asking.
    pub(super) fn on_admin_rename_profile(&mut self, profile: ProfileId, name: String) -> Outcome {
        let name = name.trim().to_string();
        let key = name_key(&name);
        let held = self.name_taken(&name)
            || self
                .sessions
                .values()
                .flat_map(|s| s.profiles.iter())
                .any(|p| name_key(p.name.as_str()) == key)
            || self
                .account_profiles
                .values()
                .flatten()
                .any(|p| name_key(p.name.as_str()) == key)
            || self
                .directory
                .values()
                .any(|(_, n)| name_key(n.as_str()) == key);
        if name.is_empty() || held {
            return Outcome::default();
        }
        let online = self
            .sessions
            .values()
            .any(|s| s.profiles.iter().any(|p| p.id == profile));
        if online {
            return Outcome::default();
        }
        let new = Name::new(name.clone());
        let mut old = None;
        for profiles in self.account_profiles.values_mut() {
            for p in profiles.iter_mut().filter(|p| p.id == profile) {
                old = Some(p.name.clone());
                p.name = new.clone();
            }
        }
        for (p, n) in self.directory.values_mut() {
            if *p == profile {
                old = old.or_else(|| Some(n.clone()));
                *n = new.clone();
            }
        }
        let Some(old) = old else {
            return Outcome::default();
        };
        self.taken_names.remove(&name_key(old.as_str()));
        self.taken_names.insert(name_key(&name));
        self.records.note_name(profile, &name);
        Outcome::default().with_event(Event::ProfileRenamed { profile, name })
    }
}
