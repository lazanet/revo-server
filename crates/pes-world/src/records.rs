//! What players have done: each player's statistics, and the finished matches
//! they were counted from.
//!
//! Held by the World because the reads that report it - a player's own
//! record, another player's, a results list, a ranking - come from any
//! connection and are about any player, online or not. The World does no I/O,
//! so everything a read can ask for is here in memory: every player's totals,
//! and the last [`HISTORY_LEN`] matches of each. Storage keeps the rest and
//! seeds this at start-up (`pes_server::durability`).
//!
//! # One rule for what a match counts as
//!
//! [`PlayerStats::apply`] is the only place a finished match becomes numbers.
//! The World calls it as matches end and the SQLite projection calls the same
//! function on the stored event, so a restart reads back exactly what the
//! running World had. Two implementations of "who won" would drift, and the
//! drift would only show after a restart.
//!
//! The rule itself is chosen, not observed: nothing establishes how Konami's
//! server counted an abandoned match. What is chosen, and why:
//!
//! - The record's `winner` decides, not the score. A player who gives up while
//!   leading has still lost. For a match played to the end the winner is
//!   whoever scored more, and nobody on a level score.
//! - A match nobody won that ended abnormally or for own goals is **no
//!   contest**: it is kept in history (the client's own results list has a
//!   `no_match` flag for it) and counts in no player's totals, because nothing
//!   says whose fault it was.
//! - Goals count as they stood when the match ended, whatever ended it.
//! - A disconnection is counted from `Event::MatchAbandoned`, once, against
//!   the player it names - the quitter of a give-up, the player lost in a
//!   forfeit, the leaver of a fixed-binary match. The winner of such a match
//!   also gets a disconnection win and the quitter a disconnection loss, which
//!   is what PES 2013's `disconWin_num` and `disconLose_num` are named for
//!   (INFERRED from the names; nothing has been seen to fill them).
//!
//! # Ranked matches, and matches that are not
//!
//! [`MatchRecord::ranked`] is a second gate, checked before the rule above
//! ever runs: an unranked match is kept in history and in storage exactly like
//! any other, but [`PlayerStats::apply`] does nothing for it, so it moves
//! nobody's played/won/drawn/lost, goals, rating, division or streaks.
//!
//! OBSERVED: a retail PES 2013 client's own Friendly Match lobby room help
//! text reads, verbatim, "By entering or creating match rooms in the Friendly
//! Match lobby, you can play Friendly Matches which will have no effect on
//! your overall rankings. Should you play multiple matches, you will be able
//! to check the records." A room entered from that lobby (as opposed to one a
//! quick-match pairing seated a player in) is therefore unranked; the
//! quick-match "Ranking Match" stays ranked. See `pes_world::world::World`'s
//! two callers of `match_record` for where `ranked` is decided.
//!
//! A disconnection from an unranked match still increments
//! [`PlayerStats::disconnects`] through [`Records::abandoned`], which is
//! called independently of [`Records::record`]/[`PlayerStats::apply`] - see
//! [`crate::world::World::conclude`]. **CHOSEN**, because the client's own
//! profile page keeps "Number of Disconnections" in a Courtesy Rating section
//! separate from the Ranking Match page's counters, which reads as a measure
//! of a player's behaviour rather than of their ranked record; nothing
//! establishes whether Konami's own server agreed, so this is a choice and
//! not an observation. `disconnect_wins`/`disconnect_losses`, which only move
//! inside `PlayerStats::apply`, do not move for an unranked match either way.
//!
//! What PES 2013's other modes do - competitions, team-rank/widget matches,
//! communities, Master League Online - is not established either way: nothing
//! in this project's evidence (the client's field tables, or a capture) says
//! whether they are ranked. **CHOSEN**: everything that is not a Friendly
//! Match lobby room stays ranked, the conservative default, until a client or
//! a capture says otherwise for one of them specifically.
//!
//! A player's rating and Online Division move with the same matches, by rules
//! of their own; see [`crate::standings`]. They reach [`PlayerStats`] the same
//! way the counters do, through [`PlayerStats::apply`].
//!
//! # Co-op matches
//!
//! A PES 2021 co-op match ([`MatchRecord::coop`]) is unranked, and counts
//! instead toward the co-op profile's own numbers: matches against another
//! group or against the COM, level points, and the matches a player walked
//! out of. Counted in [`PlayerStats::apply`] like everything else, before the
//! ranked gate. Every rule is **CHOSEN**: Konami's server kept these numbers
//! and nothing establishes how it counted them.
//!
//! - A player who left the match while the rest of its side played on
//!   ([`CoopMatch::left`]) is charged a walk-out and credited nothing.
//! - Everyone else is credited one match of its kind, and level points, when
//!   the match was not a no contest (a match everyone ended abnormally
//!   credits nobody).
//! - [`COOP_MATCH_POINTS`] a match and [`COOP_WIN_POINTS`] more for a win;
//!   a level every [`COOP_POINTS_PER_LEVEL`], from 1 to [`COOP_LEVEL_MAX`].
//! - The courtesy rating ([`PlayerStats::coop_manner`]) follows the share of
//!   co-op matches the player stayed in to the end.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use crate::command::MatchEndReason;
use crate::ids::{MatchId, ProfileId};
use crate::model::{Period, Side, PERIODS};
use crate::standings::{DivisionRules, DivisionStanding, Finish, Progress};

/// How many finished matches are kept per player for the reads to list.
///
/// **Chosen.** Enough for a results screen, small enough that a hundred
/// thousand players who have all played fit comfortably: the records are
/// shared between the two players of a match, so this is at most twenty
/// pointers each. Storage keeps every match; this is only what a read can
/// return without I/O.
pub const HISTORY_LEN: usize = 20;

/// One player's totals across every match this server has seen them finish.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PlayerStats {
    /// Matches that counted: every finished match except a no contest.
    pub played: u32,
    pub won: u32,
    pub drawn: u32,
    pub lost: u32,
    pub goals_for: u32,
    pub goals_against: u32,
    /// Matches this player left or gave up. Counted from
    /// `Event::MatchAbandoned`, not from the result.
    pub disconnects: u32,
    /// Wins because the other player left or gave up.
    pub disconnect_wins: u32,
    /// Losses because this player left or gave up.
    pub disconnect_losses: u32,
    /// Wins in a row, up to the last match.
    pub win_streak: u32,
    /// The longest run of wins.
    pub best_win_streak: u32,
    /// The rating after the last rated match, or zero before the first. Read
    /// it through [`Self::current_rating`]. See [`crate::standings`].
    #[serde(default)]
    pub rating: u32,
    /// Where the player stands in the Online Divisions. See
    /// [`crate::standings`].
    #[serde(default)]
    pub standing: DivisionStanding,
    /// Seconds played across counted matches: the sum of their durations.
    #[serde(default)]
    pub play_seconds: u32,
    /// Co-op matches against another group, credited. See the module doc's
    /// "Co-op matches".
    #[serde(default)]
    pub coop_online: u32,
    /// Co-op matches against the COM, credited.
    #[serde(default)]
    pub coop_vscom: u32,
    /// Co-op level points, all ever earned.
    #[serde(default)]
    pub coop_points: u32,
    /// Co-op matches this player left while the rest of its side played on.
    #[serde(default)]
    pub coop_walkouts: u32,
    /// Ladder points, under [`PointsRule::Ladder`]. See [`crate::ladder`].
    #[serde(default)]
    pub ladder: u32,
    /// Results of the seasons before this one, carried by
    /// [`Self::new_season`], for [`RatingRule::Lifetime`].
    #[serde(default)]
    pub past: PastSeasons,
}

/// Wins, draws, losses and walkouts summed over closed seasons. A walkout
/// already counted as a loss is not counted again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PastSeasons {
    pub won: u32,
    pub drawn: u32,
    pub lost: u32,
    pub disconnects: u32,
}

/// Co-op level points for a credited match, and the extra for a win. CHOSEN.
pub const COOP_MATCH_POINTS: u32 = 10;
pub const COOP_WIN_POINTS: u32 = 5;
/// Points from one co-op level to the next. CHOSEN.
pub const COOP_POINTS_PER_LEVEL: u32 = 100;
/// The highest co-op level. CHOSEN: room settings filter on "under 10" and
/// "over 10" (`docs/pes2021-coop.md`), so levels run past 10; where they stop
/// is not known.
pub const COOP_LEVEL_MAX: u32 = 99;

/// How a counted match went for one of its players.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Won,
    Drawn,
    Lost,
}

impl PlayerStats {
    /// Count one finished match for `profile`.
    ///
    /// Does nothing if `profile` did not play in it or it was no contest. See
    /// the module doc for the rule.
    pub fn apply(&mut self, record: &MatchRecord, profile: ProfileId) {
        if let Some(coop) = &record.coop {
            self.count_coop(record, coop, profile);
        }
        let (Some(side), Some(verdict)) = (record.side_of(profile), record.verdict_for(profile))
        else {
            return;
        };
        if !record.ranked {
            return;
        }
        if !record.counts_individually(scoring().team_matches) {
            return;
        }
        let (mine, theirs) = match side {
            Side::Home => (&record.home, &record.away),
            Side::Away => (&record.away, &record.home),
        };
        self.played += 1;
        self.play_seconds = self.play_seconds.saturating_add(record.duration);
        self.goals_for += mine.total();
        self.goals_against += theirs.total();
        match verdict {
            Verdict::Won => {
                self.won += 1;
                self.win_streak += 1;
                self.best_win_streak = self.best_win_streak.max(self.win_streak);
                if record.abandoned_by == Some(theirs.profile) {
                    self.disconnect_wins += 1;
                }
            }
            Verdict::Drawn => {
                self.drawn += 1;
                self.win_streak = 0;
            }
            Verdict::Lost => {
                self.lost += 1;
                self.win_streak = 0;
                if record.abandoned_by == Some(profile) {
                    self.disconnect_losses += 1;
                }
            }
        }
        // A rating and a division change are the captain's own, but for a
        // side that played at a shared rating, whose every player takes it.
        if let Some(progress) = mine.progress.filter(|_| mine.profile == profile) {
            self.rating = progress.rating_after;
            self.standing = progress.standing;
        } else if let Some(progress) = mine.progress.filter(|p| p.shared) {
            self.rating = progress.rating_after;
        }
        // The ladder moves every player on a side.
        if let Some(delta) = mine.progress.map(|p| p.ladder_delta).filter(|d| *d != 0) {
            self.ladder = (i64::from(self.ladder) + delta).clamp(0, i64::from(u32::MAX)) as u32;
        }
    }

    /// A co-op match, for one of its players. See the module doc.
    fn count_coop(&mut self, record: &MatchRecord, coop: &CoopMatch, profile: ProfileId) {
        let Some(side) = record.side_of(profile) else {
            return;
        };
        if coop.left.contains(&profile) {
            self.coop_walkouts += 1;
            return;
        }
        if record.is_no_contest() {
            return;
        }
        if coop.vs_com {
            self.coop_vscom += 1;
        } else {
            self.coop_online += 1;
        }
        let won = record.winner == Some(side);
        self.coop_points += COOP_MATCH_POINTS + if won { COOP_WIN_POINTS } else { 0 };
    }

    /// Co-op matches credited, of both kinds.
    pub fn coop_matches(&self) -> u32 {
        self.coop_online + self.coop_vscom
    }

    /// The co-op level, from 1. See the module doc.
    pub fn coop_level(&self) -> u32 {
        (1 + self.coop_points / COOP_POINTS_PER_LEVEL).min(COOP_LEVEL_MAX)
    }

    /// The co-op courtesy rating, 0 (`C`) to 4 (`AAA`), the client's own
    /// order (`0x141b9f800`). CHOSEN: a player starts at 2 (`A`), the middle,
    /// and nobody can tell a newcomer apart. Walking out of more than one
    /// match in ten drops it to `B`, more than one in four to `C`; staying in
    /// every match of at least 20 raises it to `AA`, of at least 50 to `AAA`.
    pub fn coop_manner(&self) -> u8 {
        let (stayed, left) = (self.coop_matches(), self.coop_walkouts);
        let all = stayed + left;
        if left * 4 > all {
            0
        } else if left * 10 > all {
            1
        } else if left == 0 && stayed >= 50 {
            4
        } else if left == 0 && stayed >= 20 {
            3
        } else {
            2
        }
    }

    /// The player's rating, which is [`crate::standings::START_RATING`] until
    /// their first rated match.
    pub fn current_rating(&self) -> u32 {
        if scoring().rating == RatingRule::Lifetime {
            return self.lifetime_rating();
        }
        if self.rating == 0 {
            start_rating()
        } else {
            self.rating
        }
    }

    /// [`RatingRule::Lifetime`]: performance over every season, this one
    /// included, with the weight [`performance_points`] uses.
    pub fn lifetime_rating(&self) -> u32 {
        performance_points(
            self.past.won + self.won,
            self.past.drawn + self.drawn,
            self.past.lost + self.lost,
            self.past.disconnects + self.disconnects.saturating_sub(self.disconnect_losses),
        )
    }

    /// The PES5/PES6 division, 0 to 4, under the rules in force.
    pub fn fixed_division(&self) -> u8 {
        match scoring().division {
            DivisionBasis::Points => crate::model::division_of(self.fixed_points()),
            DivisionBasis::Quintiles => quintile_division(self),
            DivisionBasis::Rating => {
                let start = start_rating();
                let thresholds = [start.saturating_sub(100), start, start + 100, start + 200];
                let rating = self.current_rating();
                thresholds.iter().position(|t| rating < *t).unwrap_or(4) as u8
            }
        }
    }

    /// League points: three a win, one a draw. What the ranking orders by.
    pub fn points(&self) -> u32 {
        self.won * 3 + self.drawn
    }

    /// The PES5/PES6 profile's points, 0 to 1000, and so its division
    /// (thresholds 250, 450, 600, 750). Recomputed from the whole record, so
    /// they can fall: a performance of wins plus a third of draws per match,
    /// squared and weighted, less a term that fades as matches are played
    /// (inferred formula; one win from nothing is 467).
    pub fn fixed_points(&self) -> u32 {
        match scoring().points {
            PointsRule::Default => {}
            // A walkout that was recorded is a loss and a disconnect both;
            // it enters the count of matches once.
            PointsRule::Performance => {
                return performance_points(
                    self.won,
                    self.drawn,
                    self.lost,
                    self.disconnects.saturating_sub(self.disconnect_losses),
                )
                .min(1000)
            }
            PointsRule::Goals => {
                return (5 * (self.won + self.drawn + self.lost) + 7 * self.goals_for).min(1000)
            }
            PointsRule::Ladder => return self.ladder.min(1000),
        }
        let games = self.won + self.drawn + self.lost;
        let perf = if games == 0 {
            0.0
        } else {
            (self.won as f64 + 0.333 * self.drawn as f64) / games as f64
        };
        let (w1, w2) = (0.44, 0.56);
        let score = w2 + w1 * perf * perf - w2 * (-(games as f64) * 0.05).exp();
        (1000.0 * score).max(0.0) as u32
    }

    /// The share of counted matches this player did not walk out of, as a
    /// percentage. A player with none has walked out of none: 100.
    pub fn finish_rate(&self) -> u32 {
        if self.played == 0 {
            return 100;
        }
        let finished = self.played.saturating_sub(self.disconnects);
        finished * 100 / self.played
    }
}

/// One side of a finished match.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MatchSide {
    pub profile: ProfileId,
    /// The player's name when the match was played, so a list of old matches
    /// needs nothing else to show who was in them.
    pub name: String,
    /// The game's own team id, when the match reported one.
    pub team: Option<u16>,
    /// Goals by period, in [`Period`] order.
    pub goals: [u8; PERIODS],
    /// What the match did to this player's rating and division. `None` for a
    /// no contest, and in a log written before it was carried.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<Progress>,
}

impl MatchSide {
    pub fn total(&self) -> u32 {
        self.goals.iter().map(|g| u32::from(*g)).sum()
    }
}

/// A finished match, as history keeps it and `Event::MatchCompleted` carries it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MatchRecord {
    pub match_id: MatchId,
    /// When it ended, in Unix seconds, by the World's clock.
    pub date: i64,
    pub home: MatchSide,
    pub away: MatchSide,
    pub winner: Option<Side>,
    pub reason: MatchEndReason,
    /// Who left or gave up, when somebody did.
    pub abandoned_by: Option<ProfileId>,
    /// The furthest period the match reached.
    pub last_period: Period,
    /// Seconds from kickoff to the end, where the server saw both; zero
    /// otherwise. What a fixed-binary profile's play time adds up (the
    /// duration of each match is counted, inferred).
    #[serde(default)]
    pub duration: u32,
    /// When the match kicked off, in Unix seconds, by the World's clock;
    /// zero where the server did not see the kickoff (a record stored before
    /// this was kept, or a match that never reached play).
    #[serde(default)]
    pub started_at: i64,
    /// Players on a side who were not its captain, in a two-a-side match.
    /// Their record counts the side's result, as every participant's does
    /// (inferred).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<(ProfileId, Side)>,
    /// Whether this match counts toward played/won/drawn/lost, goals, rating,
    /// division and streaks. See the module doc's "Ranked matches" section.
    ///
    /// Defaults to `true` on an old stored row with no such field, which
    /// counted every match; a fresh deployment decides `ranked` before the
    /// record is ever built (`World`'s two callers of `match_record`), so this
    /// default is read only on the way back out of storage.
    #[serde(default = "default_ranked")]
    pub ranked: bool,
    /// A PES 2021 co-op match: its kind, and who left it early. `None` for
    /// every other match. See the module doc's "Co-op matches".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coop: Option<CoopMatch>,
    /// The fixed-binary season the match was played in; zero before seasons
    /// were kept, or where they are not. See [`Records::close_season`].
    #[serde(default)]
    pub season: u32,
    /// What a fixed-binary room adds about where and how the match was
    /// played. `None` for every other match, and for one stored before it
    /// was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Box<MatchExtra>>,
}

/// The fuller record of a fixed-binary room match.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MatchExtra {
    /// Home and away goals in the two halves only.
    pub regular_time: (u32, u32),
    /// The roster hash each side's captain logged in with, as hex, where
    /// the login carried one.
    pub home_roster: Option<String>,
    pub away_roster: Option<String>,
    pub lobby: String,
    pub room: String,
    /// The match clock as last reported.
    pub clock: u8,
    /// Players in the match, captains included.
    pub participants: u8,
    /// The room's last settings (`0x436c`), whole: match time, time limit,
    /// pauses, chat, condition, injuries, maximum substitutions, extra time,
    /// penalties, time of day, season, weather (field meanings inferred).
    pub settings: Vec<u8>,
    /// Each player's points and rating after the match, and how they moved.
    pub after: Vec<PlayerAfter>,
    /// The goals, in order, with who controlled each scorer, where the
    /// title's goal report says (PES 2009).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scorers: Vec<crate::model::GoalScored>,
}

/// One player's standing after a match, in [`MatchExtra::after`].
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct PlayerAfter {
    pub profile: ProfileId,
    pub points: u32,
    pub rating: u32,
    pub points_diff: i64,
    pub rating_diff: i64,
}

/// What a co-op match adds to its record.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct CoopMatch {
    /// Played against the COM. Its other side is no player: the away side's
    /// profile is [`COM`].
    pub vs_com: bool,
    /// Players who ended the match on their own machine while the rest of
    /// their side played on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<ProfileId>,
}

/// The profile a side the COM plays is recorded under. Zero is no player's
/// id: every read takes it to mean "the requester's own".
pub const COM: ProfileId = ProfileId(0);

fn default_ranked() -> bool {
    true
}

impl MatchRecord {
    pub fn side(&self, side: Side) -> &MatchSide {
        match side {
            Side::Home => &self.home,
            Side::Away => &self.away,
        }
    }

    pub fn side_of(&self, profile: ProfileId) -> Option<Side> {
        if self.home.profile == profile {
            Some(Side::Home)
        } else if self.away.profile == profile {
            Some(Side::Away)
        } else {
            self.extras
                .iter()
                .find(|(p, _)| *p == profile)
                .map(|(_, s)| *s)
        }
    }

    /// Whether the match counts toward each player's own record under
    /// `rule`: always for two players, for more only with
    /// [`TeamMatches::Count`].
    pub fn counts_individually(&self, rule: TeamMatches) -> bool {
        rule == TeamMatches::Count || self.participants().len() <= 2
    }

    /// Everyone the match counts for: both captains, then the extras. The
    /// COM is nobody.
    pub fn participants(&self) -> Vec<ProfileId> {
        [self.home.profile, self.away.profile]
            .into_iter()
            .chain(self.extras.iter().map(|(p, _)| *p))
            .filter(|p| *p != COM)
            .collect()
    }

    /// Nobody won and nobody can be blamed. See the module doc.
    pub fn is_no_contest(&self) -> bool {
        self.winner.is_none()
            && matches!(
                self.reason,
                MatchEndReason::OwnGoal | MatchEndReason::Abnormal
            )
    }

    /// How the match went for `profile`, or `None` if it was not in it or
    /// the match was no contest.
    pub fn verdict_for(&self, profile: ProfileId) -> Option<Verdict> {
        let side = self.side_of(profile)?;
        if self.is_no_contest() {
            return None;
        }
        Some(match self.winner {
            None => Verdict::Drawn,
            Some(w) if w == side => Verdict::Won,
            Some(_) => Verdict::Lost,
        })
    }

    /// How the match went for one side, for a rating and a division: the
    /// verdict, the same one its win, draw and loss counts take. `None` for
    /// a no contest. See [`crate::standings`].
    ///
    /// A player who walked out is not made to lose here: every path that
    /// charges a walk-out already names the winner (a key-value forfeit or
    /// give-up, a fixed-binary `Loss` policy's score), and the fixed-binary
    /// `Score` policy records the match at its score by design. Overriding
    /// it here made a profile show a draw beside a loss's rating change
    /// (observed, two PES6 clients, a drop at 0-0).
    pub fn finish(&self, side: Side) -> Option<Finish> {
        if self.is_no_contest() {
            return None;
        }
        Some(match self.winner {
            None => Finish::Draw,
            Some(w) if w == side => Finish::Win,
            Some(_) => Finish::Loss,
        })
    }

    /// Whether the match went to extra time.
    pub fn extra_time(&self) -> bool {
        self.last_period.index() >= Period::ExtraFirst.index()
            || self.home.goals[2..4]
                .iter()
                .chain(&self.away.goals[2..4])
                .any(|g| *g > 0)
    }

    /// Whether it went to penalties.
    pub fn penalties(&self) -> bool {
        self.last_period == Period::Penalties || self.home.goals[4] > 0 || self.away.goals[4] > 0
    }
}

/// Which of a player's records a client asked to see.
///
/// The World answers them all with the same [`PlayerRecord`]; the view rides
/// along because each is a different reply on the wire, and a message that
/// answered two requests could not say which one it was answering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordView {
    /// The player's profile page: totals, and the name to show them under.
    Profile,
    /// The list of recent matches.
    MatchResults,
    /// What the player's record was at their last login.
    LastLogin,
    /// How often the player finishes the matches they start.
    FinishRate,
    /// The placement graph's list: the rating each early ranked match left
    /// the player with (PES 2014's `CMD_GET_BEGINNERRATING`).
    BeginnerRating,
}

/// A player's totals, place and recent matches, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerRecord {
    pub view: RecordView,
    pub profile: ProfileId,
    /// Empty for a player this server has no name for.
    pub name: String,
    pub stats: PlayerStats,
    /// Position in [`Records::ranking`], from 1; 0 for a player with no
    /// counted match.
    pub rank: u32,
    pub matches: Vec<MatchRecord>,
    /// The names of the players in `matches` other than the two captains,
    /// as the World last knew them. Empty where a title lists nobody but the
    /// captains.
    pub names: Vec<(ProfileId, String)>,
}

/// One row of a ranking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankEntry {
    /// From 1.
    pub rank: u32,
    pub profile: ProfileId,
    pub name: String,
    pub stats: PlayerStats,
}

/// One page of the ranking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ranking {
    /// How many players are ranked in all.
    pub total: u32,
    /// The position of the first entry, from 0.
    pub from: u32,
    pub entries: Vec<RankEntry>,
}

impl Ranking {
    /// The page of `ranked` (best first) a ranking request asks for: `count`
    /// rows, at most [`crate::world::MAX_RANKING_PAGE`], from position `from`,
    /// or the page holding `around` when that player is ranked.
    pub fn page(
        ranked: &[(ProfileId, PlayerStats)],
        from: u32,
        count: u32,
        around: Option<ProfileId>,
        name: impl Fn(ProfileId) -> String,
    ) -> Self {
        let count = count.clamp(1, crate::world::MAX_RANKING_PAGE);
        let from = match around.and_then(|p| ranked.iter().position(|(q, _)| *q == p)) {
            Some(i) => (i as u32 / count) * count,
            None => from,
        };
        let entries = ranked
            .iter()
            .enumerate()
            .skip(from as usize)
            .take(count as usize)
            .map(|(i, (profile, stats))| RankEntry {
                rank: i as u32 + 1,
                profile: *profile,
                name: name(*profile),
                stats: *stats,
            })
            .collect();
        Ranking {
            total: ranked.len() as u32,
            from,
            entries,
        }
    }
}

/// When two fixed-binary players share a rank. Either way they are listed
/// by points, then by play time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RankTies {
    /// Equal points and equal play time (the default).
    #[default]
    PointsAndPlayTime,
    /// Equal points, whatever the play time (1, 1, 3), and a player with no
    /// match yet is ranked too, after everyone with points.
    Points,
}

impl RankTies {
    /// The key two players share a rank on, larger first.
    pub fn key(self, s: &PlayerStats) -> (u32, u32) {
        match self {
            Self::PointsAndPlayTime => (s.fixed_points(), s.play_seconds),
            Self::Points => (s.fixed_points(), 0),
        }
    }

    /// Whether a player with no counted match has a rank.
    pub fn ranks_everyone(self) -> bool {
        self == Self::Points
    }
}

/// How a PES5/PES6 player's points (0 to 1000 on the client) are worked
/// out from their record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointsRule {
    /// The squared-performance rule this server has always used (inferred).
    #[default]
    Default,
    /// Performance, wins and half the draws over every match counted
    /// disconnects included, times a weight that grows with matches played:
    /// `n/50 + 0.5` up to 20 matches, `0.9 + 0.1 (n - 20)/80` below 100, 1
    /// after (ten wins from nothing: 700).
    Performance,
    /// Five a match and seven a goal scored, never falling.
    Goals,
    /// A ladder's points ([`crate::ladder`]), scored on regular time.
    Ladder,
}

/// How a rating moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RatingRule {
    /// Elo from [`crate::standings::START_RATING`] (the default).
    #[default]
    Default,
    /// Elo from 1000 with K 32, at most 9999; a two-a-side side plays at
    /// the whole-number mean of its players' ratings, and every player on
    /// it takes the side's new rating.
    Elo1000,
    /// No Elo: the rating is the performance over every season played,
    /// closed ones included ([`PlayerStats::lifetime_rating`], 0 to 1000), so
    /// a [`DivisionBasis::Rating`] division and a Rating board follow a
    /// player's whole career.
    Lifetime,
    /// A "category": steps of about 20 by the gap between the
    /// two players ([`category_step`]), from 500.
    Category,
}

/// What a PES5/PES6 division (0 to 4) is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DivisionBasis {
    /// Points, at 250, 450, 600 and 750 (observed).
    #[default]
    Points,
    /// Rating, at the starting rating less 100, the start, and 100 and 200
    /// above it (chosen).
    Rating,
    /// The ranked players split into five equal groups by rank, the top
    /// fifth in division 4 and so on down to 0 (chosen). Players sharing a
    /// rank key share the division of the best of them, and a player with no
    /// counted match is in division 0. The cut is read from the live
    /// ranking ([`Records::refresh_quintiles`]), so a record shown outside
    /// it takes the place its key would have there.
    Quintiles,
}

/// The rank keys ([`RankTies::key`]) of every player with a counted match,
/// best first, as of the last [`Records::refresh_quintiles`].
static QUINTILE_KEYS: std::sync::RwLock<Vec<(u32, u32)>> = std::sync::RwLock::new(Vec::new());

/// The [`DivisionBasis::Quintiles`] division of `s`: 4 for the top fifth of
/// the ranking, 0 for the bottom fifth and for a player with no match.
pub fn quintile_division(s: &PlayerStats) -> u8 {
    let keys = QUINTILE_KEYS.read().expect("no panic holds this lock");
    if s.played == 0 || keys.is_empty() {
        return 0;
    }
    let key = scoring().ties.key(s);
    let ahead = keys.partition_point(|k| *k > key);
    4 - (ahead * 5 / keys.len()).min(4) as u8
}

/// The four ascending points thresholds a ranking page sends the client for
/// its division icon. The observed 250, 450, 600 and 750, except under
/// [`DivisionBasis::Quintiles`], where each is the least points held by a
/// player of the division above it (1001, out of reach, for a division
/// nobody is in), so the icon agrees with the division column.
pub fn division_thresholds() -> [u32; 4] {
    if scoring().division != DivisionBasis::Quintiles {
        return [250, 450, 600, 750];
    }
    let keys = QUINTILE_KEYS.read().expect("no panic holds this lock");
    let mut thresholds = [1001u32; 4];
    for (i, key) in keys.iter().enumerate() {
        let division = 4 - (i * 5 / keys.len()).min(4);
        if division >= 1 {
            thresholds[division - 1] = thresholds[division - 1].min(key.0);
        }
    }
    for j in (0..3).rev() {
        thresholds[j] = thresholds[j].min(thresholds[j + 1]);
    }
    thresholds
}

/// How the fixed-binary titles rank and score players (`[ranking]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RankingRules {
    pub ties: RankTies,
    pub points: PointsRule,
    pub rating: RatingRule,
    pub division: DivisionBasis,
    /// Put each player's rating in the lobby player record (offset 114,
    /// zero in every capture) instead of zero.
    pub lobby_rating: bool,
    /// Whether a match with more than two players counts toward each
    /// player's own record.
    pub team_matches: TeamMatches,
    /// Under the ladder, how many matches two captains may have scored
    /// against each other in one UTC day; later ones move no points. 0 is no
    /// cap (the default).
    pub ladder_daily_pair_cap: u32,
    /// Days after an account's last login that its profiles leave the
    /// rankings and standings, until it logs in again; 0, the default, keeps
    /// everyone.
    pub inactive_after_days: u32,
    /// Give a profile with no counted match the rank after the last ranked
    /// player instead of 0 (unranked), so every profile is ranked.
    pub rank_unplayed: bool,
}

/// Whether 2v2 and larger matches count toward each player's own record
/// (`[ranking] team_matches`). The alternative counts 1v1 only; counting them
/// is this server's default (CHOSEN).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TeamMatches {
    #[default]
    Count,
    Ignore,
}

/// The scoring rules every [`PlayerStats`] read uses: one deployment-wide
/// choice, set once at start ([`set_scoring`]), so a record reads the same
/// wherever it is shown.
static SCORING: std::sync::RwLock<RankingRules> = std::sync::RwLock::new(RankingRules {
    ties: RankTies::PointsAndPlayTime,
    points: PointsRule::Default,
    rating: RatingRule::Default,
    division: DivisionBasis::Points,
    lobby_rating: false,
    team_matches: TeamMatches::Count,
    ladder_daily_pair_cap: 0,
    inactive_after_days: 0,
    rank_unplayed: false,
});

/// The ladder's team categories by game team id (`[ladder] teams`).
static LADDER_TEAMS: std::sync::RwLock<Option<crate::ladder::TeamCategories>> =
    std::sync::RwLock::new(None);

/// Use these team categories for the ladder's team bonus from now on.
pub fn set_ladder_teams(teams: crate::ladder::TeamCategories) {
    *LADDER_TEAMS.write().expect("no panic holds this lock") = Some(teams);
}

fn ladder_category(team: Option<u16>) -> u8 {
    let teams = LADDER_TEAMS.read().expect("no panic holds this lock");
    team.and_then(|t| teams.as_ref()?.get(&t).copied())
        .unwrap_or(0)
}

/// Score every record by `rules` from now on.
pub fn set_scoring(rules: RankingRules) {
    *SCORING.write().expect("no panic holds this lock") = rules;
}

/// The scoring rules in force.
pub fn scoring() -> RankingRules {
    *SCORING.read().expect("no panic holds this lock")
}

/// The rating a player has before their first rated match, under the rule in
/// force.
pub fn start_rating() -> u32 {
    match scoring().rating {
        RatingRule::Default => crate::standings::START_RATING,
        RatingRule::Elo1000 => 1000,
        RatingRule::Lifetime | RatingRule::Category => 500,
    }
}

/// `mine` after a match against `theirs`, under the rating rule in force.
pub fn rated(mine: u32, theirs: u32, finish: crate::standings::Finish) -> u32 {
    if scoring().rating == RatingRule::Category {
        return (i64::from(mine) + category_step(mine, theirs, finish)).clamp(0, 65_535) as u32;
    }
    let next = crate::standings::elo(mine, theirs, finish);
    match scoring().rating {
        RatingRule::Default | RatingRule::Lifetime | RatingRule::Category => next,
        RatingRule::Elo1000 => next.min(9999),
    }
}

/// [`RatingRule::Category`]'s step for a player at `mine` against `theirs`.
/// A win is worth 20, plus 30% of the gap when the opponent was higher, or
/// scaled down by the gap over 200 when lower, never under 2; a loss costs
/// 0.9 of what the winner gained; a draw moves only the gap's 30% (0.9 of it
/// for the higher player). Each part is cut to a whole number before the
/// sum is rounded, as the server this rule comes from did.
pub fn category_step(mine: u32, theirs: u32, finish: crate::standings::Finish) -> i64 {
    use crate::standings::Finish;
    const BASE: f32 = 20.0;
    const MIN: f32 = 2.0;
    const EXTRA: f32 = 0.30;
    const LOSER: f32 = 0.9;
    const MAX_GAP: f32 = 200.0;
    let t = |x: f32| x.trunc();
    let gap = mine as f32 - theirs as f32;
    let step = match finish {
        Finish::Win if gap < 0.0 => BASE + t(-gap * EXTRA),
        Finish::Win if gap < MAX_GAP => BASE - gap / MAX_GAP * BASE,
        Finish::Win => MIN,
        Finish::Loss if gap > 0.0 => t(-BASE * LOSER) + t(-gap * EXTRA * LOSER),
        Finish::Loss if -gap < MAX_GAP => t(-BASE * LOSER) - t(gap / MAX_GAP * BASE * LOSER),
        Finish::Loss => t(-MIN * LOSER),
        Finish::Draw if gap < 0.0 => t(-gap * EXTRA),
        Finish::Draw => t(-gap * EXTRA * LOSER),
    };
    step.round() as i64
}

/// [`PointsRule::Performance`] on a record.
pub fn performance_points(won: u32, drawn: u32, lost: u32, disconnects: u32) -> u32 {
    let n = won + drawn + lost + disconnects;
    if n == 0 {
        return 0;
    }
    let perf = (f64::from(won) + 0.5 * f64::from(drawn)) / f64::from(n);
    let n = f64::from(n);
    let mult = if n <= 20.0 {
        n / 50.0 + 0.5
    } else if n < 100.0 {
        0.9 + 0.1 * (n - 20.0) / 80.0
    } else {
        1.0
    };
    (1000.0 * perf * mult) as u32
}

/// What a ranking puts first.
///
/// [`Self::Points`] is the order of every title whose client has not been
/// read for it (CHOSEN, see [`Records::ranking`]). PES 2013's ranking is
/// asked for by one of the other seven, the keys of its Sort menu (READ, see
/// `pes_era_keyvalue::match_records::ranking_query`), and its Online Ranking
/// is [`Self::Rating`] when nothing else is asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum RankOrder {
    #[default]
    Points,
    Rating,
    Played,
    Won,
    Drawn,
    Lost,
    /// Wins in a row up to the last match ([`PlayerStats::win_streak`]).
    WinStreak,
    /// Wins per counted match.
    WinRate,
}

impl RankOrder {
    /// The ordering key, larger first. A win rate is kept in hundredths of a
    /// percent so it stays an integer.
    fn key(self, s: &PlayerStats) -> i64 {
        match self {
            Self::Points => i64::from(s.points()),
            Self::Rating => i64::from(s.current_rating()),
            Self::Played => i64::from(s.played),
            Self::Won => i64::from(s.won),
            Self::Drawn => i64::from(s.drawn),
            Self::Lost => i64::from(s.lost),
            Self::WinStreak => i64::from(s.win_streak),
            Self::WinRate => (i64::from(s.won) * 10_000)
                .checked_div(i64::from(s.played))
                .unwrap_or(0),
        }
    }

    /// Whether `a` ranks before `b`. Equal keys fall back to the points
    /// order (CHOSEN), whose last step, the profile id, keeps equal records
    /// in a stable order between two requests.
    pub fn compare(
        self,
        (pa, a): &(ProfileId, PlayerStats),
        (pb, b): &(ProfileId, PlayerStats),
    ) -> std::cmp::Ordering {
        let diff = |s: &PlayerStats| i64::from(s.goals_for) - i64::from(s.goals_against);
        self.key(b)
            .cmp(&self.key(a))
            .then(b.points().cmp(&a.points()))
            .then(diff(b).cmp(&diff(a)))
            .then(b.goals_for.cmp(&a.goals_for))
            .then(pa.cmp(pb))
    }
}

/// Every player's statistics and recent matches.
#[derive(Debug, Default)]
pub struct Records {
    stats: HashMap<ProfileId, PlayerStats>,
    /// Newest last. The two players of a match share its record.
    history: HashMap<ProfileId, VecDeque<Arc<MatchRecord>>>,
    /// A name for every profile the World has heard of, online or not, so a
    /// ranking can show players who are not connected.
    names: HashMap<ProfileId, String>,
    /// The Online Divisions' season rule. See [`crate::standings`].
    rules: DivisionRules,
    /// The title each profile was last played on (`Event::ProfileTitled`),
    /// by [`ranking_pool`]. Profile ids are one counter across every title
    /// served, so a ranking that ignored this would rank a PES 2013 player
    /// among PES 2021 and PES6 ones.
    pools: HashMap<ProfileId, &'static str>,
    /// The fixed-binary season being played, from 1. See
    /// [`Self::close_season`].
    season: u32,
}

/// One player's place in a closed fixed-binary season. See
/// [`Records::close_season`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SeasonRow {
    pub season: u32,
    pub pool: String,
    pub profile: ProfileId,
    pub name: String,
    /// From 1; equal points share a place.
    pub position: u32,
    pub points: u32,
    pub games: u32,
    pub won: u32,
    pub lost: u32,
    pub drawn: u32,
    pub disconnects: u32,
}

/// Hall of fame points a season place earns: places 1 to 6 earn 7 minus the
/// place (inferred), anything lower nothing.
pub fn hall_of_fame_points(position: u32) -> u32 {
    if (1..=6).contains(&position) {
        7 - position
    } else {
        0
    }
}

impl PlayerStats {
    /// What a player carries into a new season: the rating, the division
    /// standing and both streaks; every count starts again.
    pub fn new_season(&self) -> Self {
        Self {
            rating: self.rating,
            standing: self.standing,
            win_streak: self.win_streak,
            best_win_streak: self.best_win_streak,
            coop_online: self.coop_online,
            coop_vscom: self.coop_vscom,
            coop_points: self.coop_points,
            coop_walkouts: self.coop_walkouts,
            ladder: self.ladder,
            past: PastSeasons {
                won: self.past.won + self.won,
                drawn: self.past.drawn + self.drawn,
                lost: self.past.lost + self.lost,
                disconnects: self.past.disconnects
                    + self.disconnects.saturating_sub(self.disconnect_losses),
            },
            ..Self::default()
        }
    }
}

/// The ranking a title's players are ranked in, by the title's identifier
/// (`pes_proto::Title::as_str`).
///
/// Each title ranks its own players. **CHOSEN**: WE2007 is ranked with PES6,
/// as the PES6 in-game ranking pages already do (`pes_server::rank_pages`),
/// since the two are one executable lineage and read the same pages. An
/// unknown identifier is a pool of its own.
pub fn ranking_pool(title: &str) -> &'static str {
    match title {
        "we2007" => "pes6",
        // One game and one lobby set (inferred): WE9 and WE9 LE are ranked
        // with PES5.
        "we9" | "we9le" => "pes5",
        t => pes_proto::Title::from_str(t).map_or("", |t| t.as_str()),
    }
}

impl PlayerStats {
    /// Add another player's record to this one, for a group's total: counts
    /// add, the two streaks take the larger (a group has no run of its own),
    /// the rating and division take the best member's (CHOSEN).
    pub fn add_member(&mut self, s: &PlayerStats) {
        self.played += s.played;
        self.won += s.won;
        self.drawn += s.drawn;
        self.lost += s.lost;
        self.goals_for += s.goals_for;
        self.goals_against += s.goals_against;
        self.win_streak = self.win_streak.max(s.win_streak);
        self.best_win_streak = self.best_win_streak.max(s.best_win_streak);
        if s.played > 0 {
            self.rating = self.rating.max(s.current_rating());
            let d = s.standing.division;
            if d > 0 && (self.standing.division == 0 || d < self.standing.division) {
                self.standing.division = d;
            }
        }
    }
}

impl Records {
    pub fn stats(&self, profile: ProfileId) -> PlayerStats {
        self.stats.get(&profile).copied().unwrap_or_default()
    }

    /// Run the Online Divisions by these rules from now on. A standing
    /// already held is kept; the rules decide where it goes next.
    pub fn set_division_rules(&mut self, rules: DivisionRules) {
        self.rules = rules;
    }

    pub fn division_rules(&self) -> DivisionRules {
        self.rules
    }

    /// A player's division standing, placed: an unplaced player reads as the
    /// start division.
    pub fn standing(&self, profile: ProfileId) -> DivisionStanding {
        self.rules.placed(self.stats(profile).standing)
    }

    /// Work out what a finished match does to both players' ratings and
    /// divisions, and write it into the record as each side's
    /// [`MatchSide::progress`]. Called by the World before
    /// [`Self::record`], once per match. See [`crate::standings`].
    pub fn progress(&self, record: &mut MatchRecord) {
        // An unranked match moves nobody's rating or division; see the module
        // doc. Both sides' `progress` stay `None`, as they started.
        if !record.ranked {
            return;
        }
        let (home, away) = (
            self.stats(record.home.profile),
            self.stats(record.away.profile),
        );
        // Under `Elo1000` a side plays at its players' mean rating.
        let shared = scoring().rating == RatingRule::Elo1000 && !record.extras.is_empty();
        let side_rating = |side: Side, captain: &PlayerStats| -> u32 {
            if !shared {
                return captain.current_rating();
            }
            let mut ratings = vec![captain.current_rating()];
            ratings.extend(
                record
                    .extras
                    .iter()
                    .filter(|(_, s)| *s == side)
                    .map(|(p, _)| self.stats(*p).current_rating()),
            );
            (ratings.iter().map(|r| u64::from(*r)).sum::<u64>() / ratings.len() as u64) as u32
        };
        let (home_rating, away_rating) = (
            side_rating(Side::Home, &home),
            side_rating(Side::Away, &away),
        );
        let line = |side: Side, mine: &PlayerStats, my_rating: u32, their_rating: u32| {
            let finish = record.finish(side)?;
            let (mine_team, their_team) = match side {
                Side::Home => (record.home.team, record.away.team),
                Side::Away => (record.away.team, record.home.team),
            };
            let points = crate::standings::league_points(finish)
                + self.rules.strength_bonus(finish, mine_team, their_team);
            Some(Progress {
                finish,
                rating_before: my_rating,
                rating_after: rated(my_rating, their_rating, finish),
                points,
                standing: self.rules.advance(mine.standing, points),
                shared,
                ladder_delta: 0,
            })
        };
        let (mut h, mut a) = (
            line(Side::Home, &home, home_rating, away_rating),
            line(Side::Away, &away, away_rating, home_rating),
        );
        if scoring().points == PointsRule::Ladder && !self.ladder_pair_capped(record) {
            let (home_delta, away_delta) = self.ladder_deltas(record);
            if let Some(p) = h.as_mut() {
                p.ladder_delta = home_delta;
            }
            if let Some(p) = a.as_mut() {
                p.ladder_delta = away_delta;
            }
        }
        record.home.progress = h;
        record.away.progress = a;
    }

    /// Whether the two captains of `record` have already had
    /// `ladder_daily_pair_cap` ladder-scored matches against each other on
    /// its UTC day (0 is no cap).
    fn ladder_pair_capped(&self, record: &MatchRecord) -> bool {
        let cap = scoring().ladder_daily_pair_cap;
        if cap == 0 {
            return false;
        }
        let day = record.date.div_euclid(86_400);
        let (a, b) = (record.home.profile, record.away.profile);
        let scored = self
            .history
            .get(&a)
            .into_iter()
            .flatten()
            .filter(|m| m.date.div_euclid(86_400) == day && m.match_id != record.match_id)
            .filter(|m| {
                (m.home.profile == a && m.away.profile == b)
                    || (m.home.profile == b && m.away.profile == a)
            })
            .filter(|m| {
                [&m.home, &m.away]
                    .iter()
                    .any(|s| s.progress.is_some_and(|p| p.ladder_delta != 0))
            })
            .count();
        scored >= cap as usize
    }

    /// What the ladder does to each side of `record`, on its regular-time
    /// result: `(home, away)` points to add (negative to take away).
    pub(crate) fn ladder_deltas(&self, record: &MatchRecord) -> (i64, i64) {
        let regular = |s: &MatchSide| u32::from(s.goals[0]) + u32::from(s.goals[1]);
        let (hg, ag) = (regular(&record.home), regular(&record.away));
        let side = |side: Side, captain: ProfileId, team: Option<u16>| {
            let mut points = vec![i64::from(self.stats(captain).ladder)];
            points.extend(
                record
                    .extras
                    .iter()
                    .filter(|(_, s)| *s == side)
                    .map(|(p, _)| i64::from(self.stats(*p).ladder)),
            );
            let n = points.len();
            crate::ladder::LadderSide {
                points: (points.iter().sum::<i64>() as f64 / n as f64).round() as i64,
                players: n,
                category: ladder_category(team),
            }
        };
        let home = side(Side::Home, record.home.profile, record.home.team);
        let away = side(Side::Away, record.away.profile, record.away.team);
        match hg.cmp(&ag) {
            std::cmp::Ordering::Greater => {
                let (add, rem) = crate::ladder::step(home, away, false);
                (add, -rem)
            }
            std::cmp::Ordering::Less => {
                let (add, rem) = crate::ladder::step(away, home, false);
                (-rem, add)
            }
            std::cmp::Ordering::Equal => {
                // The side with fewer points gains.
                if home.points <= away.points {
                    let (add, rem) = crate::ladder::step(home, away, true);
                    (add, -rem)
                } else {
                    let (add, rem) = crate::ladder::step(away, home, true);
                    (-rem, add)
                }
            }
        }
    }

    /// Players in `division`, best first by this season's points, then rating,
    /// then profile id for a stable order. Only placed players are ranked.
    /// `pool` limits it to one title's players, as [`Self::ranking_in`].
    pub fn division_table(
        &self,
        division: u8,
        pool: Option<&str>,
    ) -> Vec<(ProfileId, PlayerStats)> {
        let mut table: Vec<(ProfileId, PlayerStats)> = self
            .stats
            .iter()
            .filter(|(p, s)| {
                s.standing.division != 0
                    && self.rules.placed(s.standing).division == division
                    && self.in_pool(**p, pool)
            })
            .map(|(p, s)| (*p, *s))
            .collect();
        table.sort_by(|(pa, a), (pb, b)| {
            b.standing
                .season_points
                .cmp(&a.standing.season_points)
                .then(b.current_rating().cmp(&a.current_rating()))
                .then(pa.cmp(pb))
        });
        table
    }

    /// Put an edited match in place of the one with its id in every history
    /// that holds it, or take it out (`None`).
    pub fn replace_match(&mut self, match_id: MatchId, record: Option<MatchRecord>) {
        let record = record.map(Arc::new);
        for history in self.history.values_mut() {
            match &record {
                Some(r) => {
                    for slot in history.iter_mut().filter(|h| h.match_id == match_id) {
                        *slot = Arc::clone(r);
                    }
                }
                None => history.retain(|h| h.match_id != match_id),
            }
        }
    }

    /// Remember the title `profile` is played on, for the rankings scoped to
    /// a title. The last title wins.
    pub fn note_title(&mut self, profile: ProfileId, title: &str) {
        self.pools.insert(profile, ranking_pool(title));
    }

    /// Put back every profile's stored title tag.
    pub fn restore_titles(&mut self, rows: impl IntoIterator<Item = (ProfileId, String)>) {
        for (profile, title) in rows {
            self.note_title(profile, &title);
        }
    }

    /// Whether `profile` is ranked in `pool` (a [`ranking_pool`]); `None`
    /// takes everyone. A profile with no title tag is in no title's pool
    /// (CHOSEN, as the PES6 ranking pages leave it out): every login or
    /// profile selection tags it, so this is only a profile not played since
    /// tags were kept.
    fn in_pool(&self, profile: ProfileId, pool: Option<&str>) -> bool {
        pool.is_none_or(|pool| self.pools.get(&profile).is_some_and(|p| *p == pool))
    }

    pub fn note_name(&mut self, profile: ProfileId, name: &str) {
        if !name.is_empty() {
            self.names.insert(profile, name.to_string());
        }
    }

    /// The name a profile was last known by: from the World's own profiles,
    /// and failing that from the last match it played.
    pub fn name_of(&self, profile: ProfileId) -> String {
        if let Some(name) = self.names.get(&profile) {
            return name.clone();
        }
        self.history
            .get(&profile)
            .and_then(|h| h.back())
            .and_then(|r| r.side_of(profile).map(|s| r.side(s).name.clone()))
            .unwrap_or_default()
    }

    /// Count a finished match for both players and keep it in both histories.
    /// The fixed-binary season being played, from 1.
    pub fn season(&self) -> u32 {
        self.season.max(1)
    }

    /// Carry on from a stored season at startup.
    pub fn set_season(&mut self, season: u32) {
        self.season = season.max(1);
    }

    /// Close the fixed-binary season: every profile of a fixed-binary title
    /// with a match or a disconnect this season is placed within its title's
    /// ranking by points, highest first and then by name, equal points
    /// sharing a place; its counts start again (rating and streaks kept);
    /// and the season moves on. The places are returned for the history.
    pub fn close_season(&mut self) -> Vec<SeasonRow> {
        let season = self.season();
        let fixed = |pool: &str| {
            pes_proto::Title::from_str(pool).is_some_and(|t| t.era() == pes_proto::Era::FixedBinary)
        };
        let mut by_pool: HashMap<&'static str, Vec<(ProfileId, PlayerStats)>> = HashMap::new();
        for (profile, stats) in &self.stats {
            let pool = self.pools.get(profile).copied().unwrap_or("");
            if fixed(pool) && stats.won + stats.drawn + stats.lost + stats.disconnects > 0 {
                by_pool.entry(pool).or_default().push((*profile, *stats));
            }
        }
        let mut rows = Vec::new();
        let mut pools: Vec<_> = by_pool.into_iter().collect();
        pools.sort_by_key(|(p, _)| *p);
        for (pool, mut players) in pools {
            players.sort_by(|(pa, a), (pb, b)| {
                b.fixed_points()
                    .cmp(&a.fixed_points())
                    .then_with(|| self.name_of(*pa).cmp(&self.name_of(*pb)))
            });
            let points: Vec<u32> = players.iter().map(|(_, s)| s.fixed_points()).collect();
            for (i, (profile, s)) in players.iter().enumerate() {
                let position = 1 + points
                    .iter()
                    .take(i)
                    .filter(|p| **p > s.fixed_points())
                    .count() as u32;
                rows.push(SeasonRow {
                    season,
                    pool: pool.to_string(),
                    profile: *profile,
                    name: self.name_of(*profile),
                    position,
                    points: s.fixed_points(),
                    games: s.won + s.drawn + s.lost,
                    won: s.won,
                    lost: s.lost,
                    drawn: s.drawn,
                    disconnects: s.disconnects,
                });
            }
        }
        for row in &rows {
            if let Some(s) = self.stats.get_mut(&row.profile) {
                *s = s.new_season();
            }
        }
        self.season = season + 1;
        self.refresh_quintiles();
        rows
    }

    pub fn record(&mut self, record: MatchRecord) {
        let record = Arc::new(record);
        for profile in record.participants() {
            self.stats
                .entry(profile)
                .or_default()
                .apply(&record, profile);
            self.remember(profile, Arc::clone(&record));
        }
        self.refresh_quintiles();
    }

    /// Re-read the [`DivisionBasis::Quintiles`] cut from these records. A
    /// no-op under any other basis. Only the live records call it: a
    /// short-lived `Records` built to show one page must not replace the
    /// live cut.
    pub fn refresh_quintiles(&self) {
        if scoring().division != DivisionBasis::Quintiles {
            return;
        }
        let ties = scoring().ties;
        let mut keys: Vec<(u32, u32)> = self
            .stats
            .values()
            .filter(|s| s.played > 0)
            .map(|s| ties.key(s))
            .collect();
        keys.sort_unstable_by(|a, b| b.cmp(a));
        *QUINTILE_KEYS.write().expect("no panic holds this lock") = keys;
    }

    /// Count a disconnection against `by`. See the module doc.
    pub fn abandoned(&mut self, by: ProfileId) {
        self.stats.entry(by).or_default().disconnects += 1;
        self.refresh_quintiles();
    }

    fn remember(&mut self, profile: ProfileId, record: Arc<MatchRecord>) {
        let history = self.history.entry(profile).or_default();
        history.push_back(record);
        while history.len() > HISTORY_LEN {
            history.pop_front();
        }
    }

    /// Fill in the teams of a match already recorded. Returns whether the
    /// match was found and anything changed.
    pub fn set_teams(&mut self, match_id: MatchId, home: Option<u16>, away: Option<u16>) -> bool {
        let Some(record) = self
            .history
            .values()
            .flat_map(|h| h.iter())
            .find(|r| r.match_id == match_id)
            .cloned()
        else {
            return false;
        };
        let mut updated = (*record).clone();
        updated.home.team = home.or(updated.home.team);
        updated.away.team = away.or(updated.away.team);
        if updated == *record {
            return false;
        }
        let updated = Arc::new(updated);
        for profile in record.participants() {
            if let Some(history) = self.history.get_mut(&profile) {
                for slot in history.iter_mut().filter(|r| r.match_id == match_id) {
                    *slot = Arc::clone(&updated);
                }
            }
        }
        true
    }

    /// A player's matches, newest first.
    pub fn history(&self, profile: ProfileId) -> Vec<MatchRecord> {
        self.history
            .get(&profile)
            .map(|h| h.iter().rev().map(|r| (**r).clone()).collect())
            .unwrap_or_default()
    }

    /// Every player with a counted match, best first by [`RankOrder::Points`].
    ///
    /// **Chosen** order, since no reference ranks anybody: league points, then
    /// goal difference, then goals scored, then profile id so that equal
    /// records keep a stable order between two requests.
    pub fn ranking(&self) -> Vec<(ProfileId, PlayerStats)> {
        self.ranking_by(RankOrder::Points)
    }

    /// Every player with a counted match, best first by `order`.
    pub fn ranking_by(&self, order: RankOrder) -> Vec<(ProfileId, PlayerStats)> {
        self.ranking_in(order, None)
    }

    /// [`Self::ranking_by`] over the players of one [`ranking_pool`], or of
    /// every title for `None`.
    pub fn ranking_in(
        &self,
        order: RankOrder,
        pool: Option<&str>,
    ) -> Vec<(ProfileId, PlayerStats)> {
        let mut ranked: Vec<(ProfileId, PlayerStats)> = self
            .stats
            .iter()
            .filter(|(p, s)| s.played > 0 && self.in_pool(**p, pool))
            .map(|(p, s)| (*p, *s))
            .collect();
        ranked.sort_by(|a, b| order.compare(a, b));
        ranked
    }

    /// A player's position in [`Self::ranking`], from 1, or 0 if unranked.
    pub fn rank_of(&self, profile: ProfileId) -> u32 {
        self.rank_of_by(profile, RankOrder::Points)
    }

    /// A player's position in [`Self::ranking_by`], from 1, or 0 if unranked.
    ///
    /// Counted rather than sorted, because every read of a player's record
    /// asks for it.
    pub fn rank_of_by(&self, profile: ProfileId, order: RankOrder) -> u32 {
        self.rank_of_in(profile, order, None)
    }

    /// A player's position in [`Self::ranking_in`], from 1, or 0 if unranked.
    /// The player is placed among `pool`'s players whether or not it is
    /// tagged with that pool itself.
    pub fn rank_of_in(&self, profile: ProfileId, order: RankOrder, pool: Option<&str>) -> u32 {
        let me = (profile, self.stats(profile));
        if me.1.played == 0 {
            if !scoring().rank_unplayed {
                return 0;
            }
            let ranked = self
                .stats
                .iter()
                .filter(|(p, s)| s.played > 0 && self.in_pool(**p, pool))
                .count();
            return ranked as u32 + 1;
        }
        let ahead = self
            .stats
            .iter()
            .filter(|(p, s)| {
                s.played > 0 && self.in_pool(**p, pool) && order.compare(&(**p, **s), &me).is_lt()
            })
            .count();
        ahead as u32 + 1
    }

    /// Put back stored totals. Replaces whatever is held for each profile.
    pub fn restore_stats(&mut self, stats: impl IntoIterator<Item = (ProfileId, PlayerStats)>) {
        for (profile, s) in stats {
            self.stats.insert(profile, s);
        }
    }

    /// Put back stored matches, oldest first, into both players' histories.
    /// Totals are not touched: they are restored whole by
    /// [`Self::restore_stats`], which also counts matches older than any
    /// history keeps.
    pub fn restore_matches(&mut self, matches: impl IntoIterator<Item = MatchRecord>) {
        for record in matches {
            let record = Arc::new(record);
            for profile in record.participants() {
                self.remember(profile, Arc::clone(&record));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn side(profile: i32, goals: [u8; PERIODS]) -> MatchSide {
        MatchSide {
            profile: ProfileId(profile),
            name: format!("p{profile}"),
            team: None,
            goals,
            progress: None,
        }
    }

    fn record(id: u64, winner: Option<Side>, reason: MatchEndReason) -> MatchRecord {
        MatchRecord {
            match_id: MatchId(id),
            date: 0,
            home: side(1, [1, 0, 0, 0, 0]),
            away: side(2, [0, 0, 0, 0, 0]),
            winner,
            reason,
            abandoned_by: None,
            last_period: Period::SecondHalf,
            duration: 0,
            started_at: 0,
            extras: Vec::new(),
            ranked: true,
            coop: None,
            season: 0,
            extra: None,
        }
    }

    /// A new season starts the counts again and carries them into `past`,
    /// so the lifetime rating spans both.
    #[test]
    fn a_new_season_carries_its_results_into_the_past() {
        let s = PlayerStats {
            played: 10,
            won: 6,
            drawn: 2,
            lost: 2,
            disconnects: 1,
            disconnect_losses: 1,
            ..Default::default()
        };
        let before = s.lifetime_rating();
        let next = s.new_season();
        assert_eq!((next.played, next.won), (0, 0));
        assert_eq!(
            next.past,
            PastSeasons {
                won: 6,
                drawn: 2,
                lost: 2,
                disconnects: 0
            }
        );
        assert_eq!(next.lifetime_rating(), before);
        assert_eq!(next.new_season().past, next.past);
    }

    #[test]
    fn the_category_rule_rewards_beating_a_stronger_player() {
        use crate::standings::Finish;
        assert_eq!(category_step(500, 500, Finish::Win), 20);
        assert_eq!(category_step(500, 500, Finish::Loss), -18);
        assert_eq!(category_step(500, 600, Finish::Win), 50);
        assert_eq!(category_step(600, 500, Finish::Loss), -45);
        assert_eq!(category_step(600, 500, Finish::Win), 10);
        assert_eq!(category_step(900, 500, Finish::Win), 2);
        assert_eq!(category_step(500, 900, Finish::Loss), -1);
        assert_eq!(category_step(500, 600, Finish::Draw), 30);
        assert_eq!(category_step(600, 500, Finish::Draw), -27);
    }

    #[test]
    fn a_team_match_counts_individually_only_when_asked() {
        let single = record(1, Some(Side::Home), MatchEndReason::Normal);
        let mut pair = single.clone();
        pair.extras = vec![(ProfileId(3), Side::Home), (ProfileId(4), Side::Away)];
        assert!(single.counts_individually(TeamMatches::Ignore));
        assert!(pair.counts_individually(TeamMatches::Count));
        assert!(!pair.counts_individually(TeamMatches::Ignore));
    }

    #[test]
    fn a_win_extends_a_streak_and_a_draw_ends_it() {
        let mut r = Records::default();
        r.record(record(1, Some(Side::Home), MatchEndReason::Normal));
        r.record(record(2, Some(Side::Home), MatchEndReason::Normal));
        r.record(record(3, None, MatchEndReason::Normal));
        let s = r.stats(ProfileId(1));
        assert_eq!((s.played, s.won, s.drawn, s.lost), (3, 2, 1, 0));
        assert_eq!((s.win_streak, s.best_win_streak), (0, 2));
        assert_eq!(r.stats(ProfileId(2)).lost, 2);
    }

    #[test]
    fn no_contest_is_kept_and_not_counted() {
        let mut r = Records::default();
        r.record(record(1, None, MatchEndReason::Abnormal));
        assert_eq!(r.stats(ProfileId(1)), PlayerStats::default());
        assert_eq!(r.history(ProfileId(2)).len(), 1);
    }

    #[test]
    fn a_player_who_gives_up_loses_whatever_the_score() {
        let mut r = Records::default();
        let mut gave_up = record(1, Some(Side::Away), MatchEndReason::GaveUp);
        gave_up.abandoned_by = Some(ProfileId(1));
        r.record(gave_up);
        r.abandoned(ProfileId(1));
        let quitter = r.stats(ProfileId(1));
        assert_eq!(
            (quitter.lost, quitter.disconnect_losses, quitter.disconnects),
            (1, 1, 1)
        );
        assert_eq!(quitter.goals_for, 1, "goals stand as they were");
        assert_eq!(r.stats(ProfileId(2)).disconnect_wins, 1);
        assert_eq!(quitter.finish_rate(), 0);
    }

    #[test]
    fn history_is_bounded_and_newest_first() {
        let mut r = Records::default();
        for id in 1..=(HISTORY_LEN as u64 + 3) {
            r.record(record(id, None, MatchEndReason::Normal));
        }
        let h = r.history(ProfileId(1));
        assert_eq!(h.len(), HISTORY_LEN);
        assert_eq!(h[0].match_id, MatchId(HISTORY_LEN as u64 + 3));
        assert_eq!(r.stats(ProfileId(1)).played, HISTORY_LEN as u32 + 3);
    }

    #[test]
    fn the_ranking_orders_by_points_then_goal_difference() {
        let mut r = Records::default();
        r.restore_stats([
            (
                ProfileId(1),
                PlayerStats {
                    played: 2,
                    won: 1,
                    drawn: 1,
                    ..Default::default()
                },
            ),
            (
                ProfileId(2),
                PlayerStats {
                    played: 2,
                    won: 1,
                    drawn: 1,
                    goals_for: 3,
                    ..Default::default()
                },
            ),
            (
                ProfileId(3),
                PlayerStats {
                    played: 1,
                    won: 2,
                    ..Default::default()
                },
            ),
            (ProfileId(4), PlayerStats::default()),
        ]);
        let order: Vec<i32> = r.ranking().iter().map(|(p, _)| p.0).collect();
        assert_eq!(order, vec![3, 2, 1]);
        let counted: Vec<u32> = [3, 2, 1].iter().map(|p| r.rank_of(ProfileId(*p))).collect();
        assert_eq!(counted, vec![1, 2, 3], "counting agrees with sorting");
        assert_eq!(r.rank_of(ProfileId(4)), 0, "no counted match, no rank");
    }

    #[test]
    fn every_order_falls_back_to_points_on_a_tie() {
        let mut r = Records::default();
        r.restore_stats([
            (
                ProfileId(1),
                PlayerStats {
                    played: 4,
                    won: 1,
                    drawn: 3,
                    rating: 510,
                    ..Default::default()
                },
            ),
            (
                ProfileId(2),
                PlayerStats {
                    played: 4,
                    won: 2,
                    lost: 2,
                    rating: 510,
                    win_streak: 2,
                    ..Default::default()
                },
            ),
            (
                ProfileId(3),
                PlayerStats {
                    played: 2,
                    won: 2,
                    rating: 520,
                    win_streak: 2,
                    ..Default::default()
                },
            ),
        ]);
        let order = |o| {
            r.ranking_by(o)
                .iter()
                .map(|(p, _)| p.0)
                .collect::<Vec<i32>>()
        };
        assert_eq!(
            order(RankOrder::Rating),
            vec![3, 1, 2],
            "1 and 2 tie on rating and points, the profile id settles it"
        );
        assert_eq!(order(RankOrder::WinRate), vec![3, 2, 1]);
        assert_eq!(
            order(RankOrder::WinStreak),
            vec![2, 3, 1],
            "2 and 3 tie on the run and on points, the profile id settles it"
        );
        assert_eq!(order(RankOrder::Played), vec![1, 2, 3]);
        assert_eq!(
            r.rank_of_by(ProfileId(2), RankOrder::Rating),
            3,
            "counting agrees with sorting"
        );
    }

    #[test]
    fn an_unranked_match_is_kept_but_not_counted() {
        let mut r = Records::default();
        let mut friendly = record(1, Some(Side::Home), MatchEndReason::Normal);
        friendly.ranked = false;
        r.progress(&mut friendly);
        r.record(friendly);
        assert_eq!(
            r.stats(ProfileId(1)),
            PlayerStats::default(),
            "an unranked win moves nothing"
        );
        assert_eq!(r.stats(ProfileId(2)), PlayerStats::default());
        assert_eq!(r.history(ProfileId(1)).len(), 1, "still kept in history");
        assert_eq!(
            r.history(ProfileId(1))[0].home.progress,
            None,
            "progress skipped for an unranked match"
        );
    }

    #[test]
    fn an_unranked_walkout_still_counts_a_disconnection() {
        let mut r = Records::default();
        let mut gave_up = record(1, Some(Side::Away), MatchEndReason::GaveUp);
        gave_up.ranked = false;
        gave_up.abandoned_by = Some(ProfileId(1));
        r.record(gave_up);
        r.abandoned(ProfileId(1));
        let quitter = r.stats(ProfileId(1));
        // Courtesy is separate from ranking (see the module doc): the plain
        // disconnect count still moves, but the ranked-only counters it feeds
        // inside `PlayerStats::apply` (loss, disconnect_losses) do not.
        assert_eq!(quitter.disconnects, 1);
        assert_eq!(
            (quitter.played, quitter.lost, quitter.disconnect_losses),
            (0, 0, 0)
        );
    }

    #[test]
    fn teams_reported_after_the_result_reach_both_histories() {
        let mut r = Records::default();
        r.record(record(7, None, MatchEndReason::Normal));
        assert!(r.set_teams(MatchId(7), Some(101), Some(102)));
        assert!(
            !r.set_teams(MatchId(7), Some(101), Some(102)),
            "nothing changed the second time"
        );
        for p in [1, 2] {
            let h = r.history(ProfileId(p));
            assert_eq!((h[0].home.team, h[0].away.team), (Some(101), Some(102)));
        }
    }

    #[test]
    fn progress_adds_the_strength_bonus_to_the_weaker_winner_only() {
        crate::standings::tests::test_strengths();
        let mut records = Records::default();
        records.set_division_rules(DivisionRules {
            strength_step: 4,
            strength_bonus_max: 2,
            ..DivisionRules::default()
        });
        // Home (70) beats away (80).
        let mut weaker_wins = record(1, Some(Side::Home), MatchEndReason::Normal);
        weaker_wins.home.team = Some(60002);
        weaker_wins.away.team = Some(60001);
        records.progress(&mut weaker_wins);
        assert_eq!(weaker_wins.home.progress.unwrap().points, 3 + 2);
        assert_eq!(weaker_wins.away.progress.unwrap().points, 0);
        // Away (80) beats home (70): no bonus.
        let mut stronger_wins = record(2, Some(Side::Away), MatchEndReason::Normal);
        stronger_wins.home.team = Some(60002);
        stronger_wins.away.team = Some(60001);
        records.progress(&mut stronger_wins);
        assert_eq!(stronger_wins.away.progress.unwrap().points, 3);
        // Option off: the plain three.
        let plain = Records::default();
        let mut again = record(3, Some(Side::Home), MatchEndReason::Normal);
        again.home.team = Some(60002);
        again.away.team = Some(60001);
        plain.progress(&mut again);
        assert_eq!(again.home.progress.unwrap().points, 3);
    }
}

#[cfg(test)]
mod fixed_points_tests {
    use super::PlayerStats;

    fn record(won: u32, drawn: u32, lost: u32) -> PlayerStats {
        PlayerStats {
            played: won + drawn + lost,
            won,
            drawn,
            lost,
            ..PlayerStats::default()
        }
    }

    /// The inferred PES6 scale: one win from nothing is 467, twenty wins, five
    /// draws and five losses 664, and they can fall.
    #[test]
    fn the_fixed_binary_points_follow_the_inferred_scale() {
        assert_eq!(record(0, 0, 0).fixed_points(), 0);
        assert_eq!(record(1, 0, 0).fixed_points(), 467);
        assert_eq!(record(20, 5, 5).fixed_points(), 664);
        assert!(record(1, 0, 1).fixed_points() < record(1, 0, 0).fixed_points());
    }
}

#[cfg(test)]
mod season_tests {
    use super::*;

    fn stats(won: u32, drawn: u32, lost: u32) -> PlayerStats {
        PlayerStats {
            played: won + drawn + lost,
            won,
            drawn,
            lost,
            rating: 600,
            win_streak: 2,
            best_win_streak: 5,
            disconnects: 1,
            ..PlayerStats::default()
        }
    }

    #[test]
    fn a_season_closes_with_places_by_points_and_starts_the_counts_again() {
        let mut r = Records::default();
        for (p, name, s) in [
            (1, "bravo", stats(3, 0, 0)),
            (2, "alpha", stats(3, 0, 0)),
            (3, "charlie", stats(0, 0, 3)),
        ] {
            r.restore_stats([(ProfileId(p), s)]);
            r.note_name(ProfileId(p), name);
            r.note_title(ProfileId(p), "pes6");
        }
        r.restore_stats([(ProfileId(4), stats(1, 0, 0))]);
        r.note_title(ProfileId(4), "pes2013");
        assert_eq!(r.season(), 1);
        let rows = r.close_season();
        let places: Vec<(i32, u32)> = rows
            .iter()
            .map(|row| (row.profile.get(), row.position))
            .collect();
        assert_eq!(
            places,
            vec![(2, 1), (1, 1), (3, 3)],
            "equal points share a place, then by name"
        );
        assert!(
            rows.iter().all(|row| row.season == 1 && row.pool == "pes6"),
            "only fixed-binary titles"
        );
        assert_eq!(rows[0].disconnects, 1);
        let after = r.stats(ProfileId(1));
        assert_eq!((after.won, after.played, after.disconnects), (0, 0, 0));
        assert_eq!(
            (after.rating, after.win_streak, after.best_win_streak),
            (600, 2, 5),
            "rating and streaks kept"
        );
        assert_eq!(
            r.stats(ProfileId(4)).won,
            1,
            "a key-value player is untouched"
        );
        assert_eq!(r.season(), 2);
        assert_eq!(
            (1..=7).map(hall_of_fame_points).collect::<Vec<_>>(),
            vec![6, 5, 4, 3, 2, 1, 0]
        );
    }
}
