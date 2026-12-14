//! The World's cups: what an operator does to them, and the matches that
//! decide their ties. The rules are in [`crate::cup`].

use super::*;
use crate::cup::{Cup, CupAction};

impl World {
    /// Every cup, as stored.
    pub fn cups(&self) -> &[Cup] {
        &self.cups
    }

    /// Put the stored cups back at startup.
    pub fn restore_cups(&mut self, cups: impl IntoIterator<Item = Cup>) {
        self.cups = cups.into_iter().collect();
        self.cups.sort_by_key(|c| c.id);
    }

    pub(super) fn on_admin_cup(&mut self, action: CupAction) -> Outcome {
        let points =
            |records: &crate::records::Records, p: ProfileId| records.stats(p).fixed_points();
        let changed = match action {
            CupAction::Create { name, kind } => {
                let id = self.cups.iter().map(|c| c.id).max().unwrap_or(0) + 1;
                self.cups.push(Cup::new(id, name, kind));
                Some(id)
            }
            CupAction::Enter { cup, profile } => {
                let name = self.current_name(profile);
                self.cups
                    .iter_mut()
                    .find(|c| c.id == cup)
                    .and_then(|c| c.enter(profile, name).ok())
                    .map(|_| cup)
            }
            CupAction::Withdraw { cup, profile } => self
                .cups
                .iter_mut()
                .find(|c| c.id == cup)
                .and_then(|c| c.withdraw(profile).ok())
                .map(|_| cup),
            CupAction::Activate { cup } => {
                let records = &self.records;
                self.cups
                    .iter_mut()
                    .find(|c| c.id == cup)
                    .and_then(|c| c.activate(|p| points(records, p)).ok())
                    .map(|_| cup)
            }
            CupAction::Walkover {
                cup,
                home,
                away,
                winner,
            } => self
                .cups
                .iter_mut()
                .find(|c| c.id == cup)
                .and_then(|c| c.walkover(home, away, winner).ok())
                .map(|_| cup),
            CupAction::Delete { cup } => {
                let before = self.cups.len();
                self.cups.retain(|c| c.id != cup);
                return if self.cups.len() < before {
                    Outcome::default().with_event(Event::CupDeleted { cup })
                } else {
                    Outcome::default()
                };
            }
        };
        let mut outcome = Outcome::default();
        if let Some(cup) = changed.and_then(|id| self.cups.iter().find(|c| c.id == id)) {
            outcome = outcome.with_event(Event::CupSaved {
                cup: Box::new(cup.clone()),
            });
        }
        outcome
    }

    /// A recorded match between `home` and `away`: whichever active cup has a
    /// pending tie between them takes it as the tie's result.
    pub(super) fn cup_match(
        &mut self,
        home: ProfileId,
        away: ProfileId,
        score: (u32, u32),
    ) -> Vec<Event> {
        self.cups
            .iter_mut()
            .filter_map(|c| {
                c.record_match(home, away, score).then(|| Event::CupSaved {
                    cup: Box::new(c.clone()),
                })
            })
            .collect()
    }
}
