//! Knockout cups an operator runs for the fixed-binary titles, and the medals
//! they award.
//!
//! A cup is opened, players are entered, and the operator activates it. The
//! rules (inferred, chosen where marked):
//!
//! - Activating needs at least two entrants. They are seeded by points,
//!   highest first; the bracket is the next power of two; the top
//!   `bracket - entrants` seeds get a bye, and the rest are paired highest
//!   against lowest.
//! - A tie is decided by a recorded match between its two players, in either
//!   orientation, while the cup is active. A draw goes to the tie's home
//!   player (chosen).
//! - When every tie of a stage is decided, the players with a bye (in seed
//!   order) and then the winners (in tie order) form the next stage, paired
//!   first against last.
//! - The final's winner gets one gold medal and its loser one silver, of the
//!   cup's kind. An operator may award a tie by walkover.
//!
//! A tie's `round` is the number of matches in its stage, a bye counting as
//! one: the final is 1.
//!
//! The whole cup is one value, so it is stored as one row and restored as one.

use serde::{Deserialize, Serialize};

use crate::ids::ProfileId;

/// Which medal a cup awards. The PES6 profile record carries two pairs of
/// counters (inferred: competition and winners' cup gold and silver).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CupKind {
    Competition,
    WinnersCup,
}

impl CupKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CupKind::Competition => "competition",
            CupKind::WinnersCup => "winnerscup",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "competition" => Some(CupKind::Competition),
            "winnerscup" => Some(CupKind::WinnersCup),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CupStatus {
    Open,
    Active,
    Finished,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntrantStatus {
    Active,
    Eliminated,
    Winner,
    RunnerUp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CupEntrant {
    pub profile: ProfileId,
    pub name: String,
    /// From 1, set on activation.
    pub seed: u32,
    pub status: EntrantStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TieStatus {
    Pending,
    Completed,
    Walkover,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tie {
    /// Matches in this tie's stage, a bye counting as one; the final is 1.
    pub round: u32,
    pub home: ProfileId,
    pub away: ProfileId,
    pub status: TieStatus,
    pub winner: Option<ProfileId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cup {
    pub id: u32,
    pub name: String,
    pub kind: CupKind,
    pub status: CupStatus,
    pub entrants: Vec<CupEntrant>,
    /// Every tie ever drawn, stage after stage.
    pub ties: Vec<Tie>,
    /// Players through to the next stage without playing this one, in seed
    /// order.
    pub byes: Vec<ProfileId>,
}

/// What an operator asks of the cups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CupAction {
    Create {
        name: String,
        kind: CupKind,
    },
    Enter {
        cup: u32,
        profile: ProfileId,
    },
    Withdraw {
        cup: u32,
        profile: ProfileId,
    },
    Activate {
        cup: u32,
    },
    Walkover {
        cup: u32,
        home: ProfileId,
        away: ProfileId,
        winner: ProfileId,
    },
    /// Take a cup away entirely, in any state. The medals it awarded go with
    /// it, since medals are counted from the cups there are.
    Delete {
        cup: u32,
    },
}

/// Why a cup operation was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CupError {
    NotOpen,
    NotActive,
    AlreadyEntered,
    NotEntered,
    TooFewEntrants,
    NoSuchTie,
}

impl Cup {
    pub fn new(id: u32, name: impl Into<String>, kind: CupKind) -> Self {
        Self {
            id,
            name: name.into(),
            kind,
            status: CupStatus::Open,
            entrants: Vec::new(),
            ties: Vec::new(),
            byes: Vec::new(),
        }
    }

    pub fn enter(&mut self, profile: ProfileId, name: impl Into<String>) -> Result<(), CupError> {
        if self.status != CupStatus::Open {
            return Err(CupError::NotOpen);
        }
        if self.entrants.iter().any(|e| e.profile == profile) {
            return Err(CupError::AlreadyEntered);
        }
        self.entrants.push(CupEntrant {
            profile,
            name: name.into(),
            seed: 0,
            status: EntrantStatus::Active,
        });
        Ok(())
    }

    pub fn withdraw(&mut self, profile: ProfileId) -> Result<(), CupError> {
        if self.status != CupStatus::Open {
            return Err(CupError::NotOpen);
        }
        let before = self.entrants.len();
        self.entrants.retain(|e| e.profile != profile);
        if self.entrants.len() == before {
            return Err(CupError::NotEntered);
        }
        Ok(())
    }

    /// Seed by `points` (highest first; ties by entry order) and draw the
    /// first stage.
    pub fn activate(&mut self, points: impl Fn(ProfileId) -> u32) -> Result<(), CupError> {
        if self.status != CupStatus::Open {
            return Err(CupError::NotOpen);
        }
        let n = self.entrants.len();
        if n < 2 {
            return Err(CupError::TooFewEntrants);
        }
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(points(self.entrants[i].profile)));
        let seeded: Vec<ProfileId> = order.iter().map(|&i| self.entrants[i].profile).collect();
        for (rank, &i) in order.iter().enumerate() {
            self.entrants[i].seed = rank as u32 + 1;
        }
        let bracket = n.next_power_of_two();
        let byes = bracket - n;
        self.byes = seeded[..byes].to_vec();
        let rest = &seeded[byes..];
        let ties = rest.len() / 2;
        for k in 0..ties {
            self.ties.push(Tie {
                round: (bracket / 2) as u32,
                home: rest[k],
                away: rest[rest.len() - 1 - k],
                status: TieStatus::Pending,
                winner: None,
            });
        }
        self.status = CupStatus::Active;
        Ok(())
    }

    /// The pending tie between these two players, either way round.
    fn pending_tie(&self, a: ProfileId, b: ProfileId) -> Option<usize> {
        self.ties.iter().position(|t| {
            t.status == TieStatus::Pending
                && ((t.home == a && t.away == b) || (t.home == b && t.away == a))
        })
    }

    /// A recorded match between `home` and `away`, scoring `score` from
    /// `home`'s side. `true` when it decided a tie of this cup.
    pub fn record_match(&mut self, home: ProfileId, away: ProfileId, score: (u32, u32)) -> bool {
        if self.status != CupStatus::Active {
            return false;
        }
        let Some(i) = self.pending_tie(home, away) else {
            return false;
        };
        let tie_home = self.ties[i].home;
        let (tie_home_goals, tie_away_goals) = if tie_home == home {
            score
        } else {
            (score.1, score.0)
        };
        let winner = if tie_away_goals > tie_home_goals {
            self.ties[i].away
        } else {
            tie_home
        };
        self.decide(i, winner, TieStatus::Completed);
        true
    }

    /// Award a pending tie to `winner` without a match.
    pub fn walkover(
        &mut self,
        home: ProfileId,
        away: ProfileId,
        winner: ProfileId,
    ) -> Result<(), CupError> {
        if self.status != CupStatus::Active {
            return Err(CupError::NotActive);
        }
        let i = self.pending_tie(home, away).ok_or(CupError::NoSuchTie)?;
        if winner != self.ties[i].home && winner != self.ties[i].away {
            return Err(CupError::NoSuchTie);
        }
        self.decide(i, winner, TieStatus::Walkover);
        Ok(())
    }

    fn decide(&mut self, i: usize, winner: ProfileId, status: TieStatus) {
        let tie = &mut self.ties[i];
        tie.status = status;
        tie.winner = Some(winner);
        let loser = if tie.home == winner {
            tie.away
        } else {
            tie.home
        };
        let round = tie.round;
        self.set_status(loser, EntrantStatus::Eliminated);
        let stage_done = self
            .ties
            .iter()
            .filter(|t| t.round == round)
            .all(|t| t.status != TieStatus::Pending);
        if !stage_done {
            return;
        }
        if round == 1 {
            self.set_status(winner, EntrantStatus::Winner);
            self.set_status(loser, EntrantStatus::RunnerUp);
            self.status = CupStatus::Finished;
            return;
        }
        let mut next: Vec<ProfileId> = std::mem::take(&mut self.byes);
        next.extend(
            self.ties
                .iter()
                .filter(|t| t.round == round)
                .filter_map(|t| t.winner),
        );
        let ties = next.len() / 2;
        for k in 0..ties {
            self.ties.push(Tie {
                round: ties as u32,
                home: next[k],
                away: next[next.len() - 1 - k],
                status: TieStatus::Pending,
                winner: None,
            });
        }
    }

    fn set_status(&mut self, profile: ProfileId, status: EntrantStatus) {
        if let Some(e) = self.entrants.iter_mut().find(|e| e.profile == profile) {
            e.status = status;
        }
    }
}

/// A player's medals, counted over finished cups.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Medals {
    pub competition_gold: u16,
    pub competition_silver: u16,
    pub winners_gold: u16,
    pub winners_silver: u16,
}

/// `profile`'s medals across `cups`.
pub fn medals_of<'a>(cups: impl IntoIterator<Item = &'a Cup>, profile: ProfileId) -> Medals {
    let mut m = Medals::default();
    for cup in cups.into_iter().filter(|c| c.status == CupStatus::Finished) {
        let Some(e) = cup.entrants.iter().find(|e| e.profile == profile) else {
            continue;
        };
        match (cup.kind, e.status) {
            (CupKind::Competition, EntrantStatus::Winner) => m.competition_gold += 1,
            (CupKind::Competition, EntrantStatus::RunnerUp) => m.competition_silver += 1,
            (CupKind::WinnersCup, EntrantStatus::Winner) => m.winners_gold += 1,
            (CupKind::WinnersCup, EntrantStatus::RunnerUp) => m.winners_silver += 1,
            _ => {}
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(n: i32) -> ProfileId {
        ProfileId(n)
    }

    fn cup(n: i32) -> Cup {
        let mut c = Cup::new(1, "Cup", CupKind::Competition);
        for i in 1..=n {
            c.enter(p(i), format!("p{i}")).unwrap();
        }
        // Points fall with the id, so seed i is profile i.
        c.activate(|x| 1000 - x.0 as u32).unwrap();
        c
    }

    #[test]
    fn five_entrants_seed_three_byes_and_pair_four_against_five() {
        let c = cup(5);
        assert_eq!(c.byes, vec![p(1), p(2), p(3)]);
        assert_eq!(c.ties.len(), 1);
        assert_eq!(
            (c.ties[0].home, c.ties[0].away, c.ties[0].round),
            (p(4), p(5), 4),
            "a stage of eight, byes counted"
        );
    }

    #[test]
    fn eight_entrants_pair_highest_against_lowest() {
        let c = cup(8);
        let pairs: Vec<(i32, i32)> = c.ties.iter().map(|t| (t.home.0, t.away.0)).collect();
        assert_eq!(pairs, vec![(1, 8), (2, 7), (3, 6), (4, 5)]);
        assert!(c.ties.iter().all(|t| t.round == 4));
    }

    #[test]
    fn a_cup_runs_to_a_final_and_awards_medals() {
        let mut c = cup(5);
        // Stage of one tie: 4 v 5, recorded the other way round, 5 wins.
        assert!(c.record_match(p(5), p(4), (2, 1)));
        // Byes then winners, first against last: 1 v 5, 2 v 3.
        let pairs: Vec<(i32, i32, u32)> = c
            .ties
            .iter()
            .filter(|t| t.status == TieStatus::Pending)
            .map(|t| (t.home.0, t.away.0, t.round))
            .collect();
        assert_eq!(pairs, vec![(1, 5, 2), (2, 3, 2)]);
        assert!(
            c.record_match(p(1), p(5), (1, 1)),
            "a draw goes to the tie's home player"
        );
        c.walkover(p(2), p(3), p(3)).unwrap();
        assert_eq!(
            c.ties.last().map(|t| (t.home.0, t.away.0, t.round)),
            Some((1, 3, 1))
        );
        assert!(c.record_match(p(3), p(1), (0, 2)));
        assert_eq!(c.status, CupStatus::Finished);
        assert_eq!(
            medals_of([&c], p(1)),
            Medals {
                competition_gold: 1,
                ..Medals::default()
            }
        );
        assert_eq!(
            medals_of([&c], p(3)),
            Medals {
                competition_silver: 1,
                ..Medals::default()
            }
        );
        assert!(
            !c.record_match(p(1), p(3), (1, 0)),
            "a finished cup decides nothing"
        );
    }

    #[test]
    fn activation_needs_two_entrants_and_entries_close() {
        let mut c = Cup::new(1, "Cup", CupKind::WinnersCup);
        c.enter(p(1), "p1").unwrap();
        assert_eq!(c.activate(|_| 0), Err(CupError::TooFewEntrants));
        c.enter(p(2), "p2").unwrap();
        assert_eq!(c.enter(p(2), "p2"), Err(CupError::AlreadyEntered));
        c.activate(|_| 0).unwrap();
        assert_eq!(c.enter(p(3), "p3"), Err(CupError::NotOpen));
        assert!(!c.record_match(p(1), p(3), (1, 0)), "not a tie of this cup");
    }
}
