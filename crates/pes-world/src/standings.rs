//! A player's rating, league points and Online Division, and what one
//! finished match does to each.
//!
//! # Computed once, replayed everywhere
//!
//! The rating after a match depends on both players' ratings before it, and a
//! division season on rules a deployment configures. Storage cannot recompute
//! either from one stored match without that state and that configuration, so
//! the World computes both as the match ends ([`crate::records::Records::progress`])
//! and writes the outcome into the record, as a [`Progress`] on each side.
//! [`crate::records::PlayerStats::apply`] copies it from there, in the World
//! and in the SQLite projection alike, so a restart reads back exactly the
//! standing the running World had. This is the same one-rule discipline
//! `crate::records` keeps for the counters.
//!
//! # What is chosen
//!
//! Nothing here is observed: no capture carries a rating that moved, and no
//! client computes one. Every rule is chosen, and says so:
//!
//! - **Rating**: Elo with K = [`RATING_K`], starting at [`START_RATING`], never
//!   below [`RATING_FLOOR`]. The start is the one number any evidence offers:
//!   a captured PES 2013 server shows a brand-new player a rating of 500, and
//!   the two players of a replayed PES 2009 LAN server sit at 500 and 486
//!   (both observed). The floor keeps zero free to mean "no
//!   rated match yet".
//! - **League points**: three for a win, one for a draw
//!   ([`league_points`]), the football convention; the ranking already orders
//!   by them.
//! - **Who won, for a rating and a division**: the record's verdict
//!   (`crate::records`), the same one the win, draw and loss counts take. A
//!   walk-out is charged where the match is concluded: a key-value give-up
//!   or forfeit names the other side the winner, and the fixed-binary
//!   disconnect policy decides whether the score stands or the leaver
//!   loses. A no contest
//!   (abnormal end or own goals with no winner) changes nobody's rating or
//!   division, because nothing says whose fault it was.
//! - **Team strength bonus**: off by default. When on, the side with the
//!   weaker chosen team earns extra league points on a win or draw, from
//!   the gap between the teams' strengths ([`DivisionRules::strength_bonus`]).
//! - **Divisions**: numbered from 1, the top, to [`DivisionRules::divisions`].
//!   A season is a player's own run of [`DivisionRules::season_matches`]
//!   counted matches, not a calendar period, so it needs no clock and every
//!   player's season ends on a match. At its end the season's league points
//!   decide: at least `double_promotion_points` goes up two, at least
//!   `promotion_points` up one, fewer than `relegation_points` down one. Every
//!   counted match counts, whichever mode it was played in, because this
//!   server pairs every mode the same way.

use crate::ids::ProfileId;
use crate::model::Side;

/// The rating a player has before their first rated match. **Chosen**; see the
/// module doc.
pub const START_RATING: u32 = 500;
/// How far one match moves a rating at most. **Chosen**: the common Elo value.
pub const RATING_K: f64 = 32.0;
/// The lowest rating a player can fall to. **Chosen**, so that zero can mean
/// unrated.
pub const RATING_FLOOR: u32 = 1;

/// How a match went for one player, for the purposes of this module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Finish {
    Win,
    Draw,
    Loss,
}

impl Finish {
    /// The Elo score: 1, a half, or 0.
    fn score(self) -> f64 {
        match self {
            Finish::Win => 1.0,
            Finish::Draw => 0.5,
            Finish::Loss => 0.0,
        }
    }
}

/// League points for one match: three a win, one a draw. **Chosen.**
pub fn league_points(finish: Finish) -> u32 {
    match finish {
        Finish::Win => 3,
        Finish::Draw => 1,
        Finish::Loss => 0,
    }
}

/// Team strengths by game team id, read from the operator's game data at
/// start. See [`DivisionRules::strength_bonus`].
static TEAM_STRENGTH: std::sync::RwLock<Option<std::collections::HashMap<u16, u32>>> =
    std::sync::RwLock::new(None);

/// Use these team strengths from now on.
pub fn set_team_strengths(strengths: std::collections::HashMap<u16, u32>) {
    *TEAM_STRENGTH.write().expect("no panic holds this lock") = Some(strengths);
}

/// A team's strength, or `None` when none was read for it.
pub fn team_strength(team: u16) -> Option<u32> {
    TEAM_STRENGTH
        .read()
        .expect("no panic holds this lock")
        .as_ref()?
        .get(&team)
        .copied()
}

/// `mine` after a match against `theirs` that finished as `finish`.
pub fn elo(mine: u32, theirs: u32, finish: Finish) -> u32 {
    let expected = 1.0 / (1.0 + 10f64.powf((f64::from(theirs) - f64::from(mine)) / 400.0));
    let next = f64::from(mine) + RATING_K * (finish.score() - expected);
    (next.round().max(f64::from(RATING_FLOOR))) as u32
}

/// Where a player stands in the Online Divisions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DivisionStanding {
    /// From 1, the top. Zero is a player who has not been placed yet, which
    /// reads as [`DivisionRules::start_division`] (see [`DivisionRules::placed`]).
    pub division: u8,
    /// Seasons finished.
    pub season: u32,
    /// Counted matches in the season under way, and the league points they
    /// earned.
    pub season_played: u32,
    pub season_points: u32,
    /// How the last finished season moved the player: 2 and 1 up, 0 stayed,
    /// -1 down.
    pub last_change: i8,
}

/// The season rule a deployment runs. Every default is **chosen**.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct DivisionRules {
    /// How many divisions there are. At most [`MAX_DIVISIONS`], the size of
    /// the clients' own division tables.
    pub divisions: u8,
    /// Where a new player starts. The bottom by default.
    pub start_division: u8,
    /// Counted matches in a season.
    pub season_matches: u32,
    /// League points in a season that go up one division.
    pub promotion_points: u32,
    /// League points in a season that go up two.
    pub double_promotion_points: u32,
    /// A season with fewer league points than this goes down one.
    pub relegation_points: u32,
    /// How far past a threshold a season has to go to undo the last season's
    /// move: a player who was just promoted is relegated only below
    /// `relegation_points - buffer`, and one just relegated is promoted only
    /// from `promotion_points + buffer` (and `double_promotion_points +
    /// buffer` for two). Zero is no buffer, and leaves every season decided by
    /// the plain thresholds. **Chosen**: off by default so existing players'
    /// standings do not change under an upgrade; the gap between the
    /// relegation and promotion thresholds already keeps a middling season in
    /// place, and this adds the margin against bouncing straight back.
    pub buffer: u32,
    /// Rating points of gap between the two chosen teams that earn the weaker
    /// side one extra league point; zero turns the bonus off. See
    /// [`DivisionRules::strength_bonus`]. **Chosen**: off by default, so
    /// scoring is the plain three, one and nothing until an operator opts in.
    pub strength_step: u32,
    /// The most extra league points one match can earn from the gap.
    pub strength_bonus_max: u32,
}

/// Divisions the key-value clients can name: PES 2017 and PES 2021 both carry
/// `D12` down to `D1` (OBSERVED in PES 2021's table at `0x143801b50`, getter
/// `0x141b9f6e0`, whose entry 0 is `NONE`; the same twelve literals sit in
/// PES 2017's string pool in the same order, INFERRED to be the same table).
pub const MAX_DIVISIONS: u8 = 12;

impl Default for DivisionRules {
    fn default() -> Self {
        Self {
            divisions: MAX_DIVISIONS,
            start_division: MAX_DIVISIONS,
            season_matches: 10,
            promotion_points: 16,
            double_promotion_points: 24,
            relegation_points: 8,
            buffer: 0,
            strength_step: 0,
            strength_bonus_max: 2,
        }
    }
}

impl DivisionRules {
    /// Why these rules cannot run, or `None` when they can. A problem here is
    /// a configuration mistake, so the text is for an operator.
    pub fn problem(&self) -> Option<String> {
        if self.divisions == 0 || self.divisions > MAX_DIVISIONS {
            return Some(format!(
                "There must be between 1 and {MAX_DIVISIONS} divisions, not {}.",
                self.divisions
            ));
        }
        if self.start_division == 0 || self.start_division > self.divisions {
            return Some(format!(
                "The start division must be between 1 and {}, not {}.",
                self.divisions, self.start_division
            ));
        }
        if self.season_matches == 0 {
            return Some("A season must have at least one match.".into());
        }
        if self.double_promotion_points < self.promotion_points {
            return Some("Double promotion cannot need fewer points than promotion.".into());
        }
        if self.relegation_points > self.promotion_points {
            return Some("Relegation cannot need more points than promotion.".into());
        }
        None
    }

    /// Extra league points for a match played with the weaker chosen team:
    /// `gap / strength_step` points, at most `strength_bonus_max`, where the
    /// gap is how far `mine` is below `theirs` in [`team_strength`]. **Chosen.**
    /// Only a win or a draw earns it, so a weak team is paid for getting
    /// something out of a stronger one and not for losing to it. Nothing is
    /// added when the option is off, when the teams are equal or the side is
    /// the stronger, or when either team's strength is unknown.
    pub fn strength_bonus(&self, finish: Finish, mine: Option<u16>, theirs: Option<u16>) -> u32 {
        if self.strength_step == 0 || finish == Finish::Loss {
            return 0;
        }
        let (Some(mine), Some(theirs)) =
            (mine.and_then(team_strength), theirs.and_then(team_strength))
        else {
            return 0;
        };
        (theirs.saturating_sub(mine) / self.strength_step).min(self.strength_bonus_max)
    }

    /// A standing with a division, placing an unplaced player at the start.
    /// A division stored under rules with more divisions than these reads as
    /// the bottom one, so a deployment that shrinks its table names nobody
    /// outside it.
    pub fn placed(&self, standing: DivisionStanding) -> DivisionStanding {
        let bottom = self.divisions.max(1);
        let division = match standing.division {
            0 => self.start_division.clamp(1, bottom),
            d => d.min(bottom),
        };
        DivisionStanding {
            division,
            ..standing
        }
    }

    /// The standing after one more counted match earning `points`, ending the
    /// season when it is the season's last.
    pub fn advance(&self, standing: DivisionStanding, points: u32) -> DivisionStanding {
        let mut s = self.placed(standing);
        s.season_played += 1;
        s.season_points += points;
        if s.season_played < self.season_matches {
            return s;
        }
        let top = 1u8;
        let bottom = self.divisions.max(1);
        let before = s.division;
        let points = s.season_points;
        let (up_margin, down_margin) = match standing.last_change.signum() {
            -1 => (self.buffer, 0),
            1 => (0, self.buffer),
            _ => (0, 0),
        };
        s.division = if points >= self.double_promotion_points.saturating_add(up_margin) {
            before.saturating_sub(2).max(top)
        } else if points >= self.promotion_points.saturating_add(up_margin) {
            before.saturating_sub(1).max(top)
        } else if points < self.relegation_points.saturating_sub(down_margin) {
            before.saturating_add(1).min(bottom)
        } else {
            before
        };
        s.last_change = i8::try_from(i16::from(before) - i16::from(s.division)).unwrap_or(0);
        s.season += 1;
        s.season_played = 0;
        s.season_points = 0;
        s
    }

    /// Matches left in the season under way.
    pub fn matches_left(&self, standing: &DivisionStanding) -> u32 {
        self.season_matches.saturating_sub(standing.season_played)
    }
}

/// What one finished match did to one of its players. Carried on the
/// match's record (`crate::records::MatchSide::progress`); see the module doc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Progress {
    pub finish: Finish,
    pub rating_before: u32,
    pub rating_after: u32,
    /// League points this match earned.
    pub points: u32,
    /// The division standing after the match, whole.
    pub standing: DivisionStanding,
    /// The side played at the mean of its players' ratings, and every one of
    /// them takes `rating_after` (`crate::records::RatingRule::Elo1000`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
    /// Ladder points this match added to every player on the side (taken
    /// away when negative), under `crate::records::PointsRule::Ladder`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ladder_delta: i64,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

/// One player's line on a result screen: what the match did, and where that
/// leaves them. Sent with `crate::command::Message::MatchResult`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultLine {
    pub profile: ProfileId,
    pub side: Side,
    pub team: Option<u16>,
    pub progress: Progress,
    /// The player's whole record after the match.
    pub stats: crate::records::PlayerStats,
}

/// Which division read a client asked for. Each is its own reply on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DivisionView {
    /// The player's division, the season under way and its matches.
    Info,
    /// The player's points and place in their division.
    Points,
}

/// One match of the season under way, as the player who played it saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeasonMatch {
    /// League points it earned.
    pub points: u32,
    /// The side the player was on.
    pub side: Side,
    pub opponent_name: String,
    pub opponent_team: Option<u16>,
    pub home_score: u32,
    pub away_score: u32,
    pub finish: Finish,
}

/// The answer to `crate::command::Command::GetDivision`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DivisionReport {
    pub view: DivisionView,
    pub profile: ProfileId,
    /// Empty for a player this server has no name for.
    pub name: String,
    /// Placed: `division` is never zero here.
    pub standing: DivisionStanding,
    pub rules: DivisionRules,
    pub stats: crate::records::PlayerStats,
    /// The season under way, oldest first.
    pub season: Vec<SeasonMatch>,
    /// Position among the players in the same division, by this season's
    /// points, from 1.
    pub rank: u32,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn an_even_match_moves_both_ratings_by_half_the_factor() {
        assert_eq!(elo(500, 500, Finish::Win), 516);
        assert_eq!(elo(500, 500, Finish::Loss), 484);
        assert_eq!(elo(500, 500, Finish::Draw), 500);
    }

    #[test]
    fn a_favourite_gains_little_for_winning() {
        assert!(elo(900, 500, Finish::Win) - 900 < 5);
        assert!(500 - elo(500, 900, Finish::Loss) < 5);
    }

    #[test]
    fn a_rating_never_reaches_zero() {
        assert_eq!(elo(1, 3000, Finish::Loss), RATING_FLOOR);
    }

    fn rules() -> DivisionRules {
        DivisionRules {
            divisions: 5,
            start_division: 5,
            season_matches: 3,
            promotion_points: 6,
            double_promotion_points: 9,
            relegation_points: 2,
            buffer: 0,
            ..DivisionRules::default()
        }
    }

    fn season(rules: &DivisionRules, from: DivisionStanding, points: [u32; 3]) -> DivisionStanding {
        points.iter().fold(from, |s, p| rules.advance(s, *p))
    }

    #[test]
    fn a_new_player_starts_at_the_start_division() {
        let s = rules().advance(DivisionStanding::default(), 3);
        assert_eq!((s.division, s.season_played, s.season_points), (5, 1, 3));
    }

    #[test]
    fn a_season_ends_on_its_last_match_and_decides_the_division() {
        let r = rules();
        let up = season(&r, DivisionStanding::default(), [3, 3, 1]);
        assert_eq!(
            (
                up.division,
                up.last_change,
                up.season,
                up.season_played,
                up.season_points
            ),
            (4, 1, 1, 0, 0)
        );
        let twice = season(&r, up, [3, 3, 3]);
        assert_eq!((twice.division, twice.last_change), (2, 2));
        let down = season(&r, twice, [1, 0, 0]);
        assert_eq!((down.division, down.last_change), (3, -1));
        let stay = season(&r, down, [3, 1, 0]);
        assert_eq!((stay.division, stay.last_change), (3, 0));
    }

    #[test]
    fn a_buffer_stops_a_player_bouncing_straight_back() {
        let r = DivisionRules {
            buffer: 1,
            ..rules()
        };
        let up = season(&r, DivisionStanding::default(), [3, 3, 1]);
        assert_eq!((up.division, up.last_change), (4, 1));
        // 1 point is below relegation (2), but not by the buffer (1).
        let held = season(&r, up, [1, 0, 0]);
        assert_eq!((held.division, held.last_change), (4, 0));
        // With no buffer the same season sends the player back.
        let plain = season(&rules(), up, [1, 0, 0]);
        assert_eq!(plain.division, 5);
        // Past the buffer it still relegates.
        let down = season(&r, up, [0, 0, 0]);
        assert_eq!((down.division, down.last_change), (5, -1));
        // A just-relegated player needs the margin to go back up.
        let still = season(&r, down, [3, 3, 0]);
        assert_eq!((still.division, still.last_change), (5, 0));
        let again = season(&r, down, [3, 3, 2]);
        assert_eq!((again.division, again.last_change), (4, 1));
        // A player who held last season is judged by the plain thresholds.
        let fresh = season(&r, held, [3, 3, 0]);
        assert_eq!(fresh.division, 3);
    }

    #[test]
    fn the_ends_of_the_table_hold() {
        let r = rules();
        let bottom = season(&r, DivisionStanding::default(), [0, 0, 0]);
        assert_eq!((bottom.division, bottom.last_change), (5, 0));
        let top = season(
            &r,
            DivisionStanding {
                division: 1,
                ..Default::default()
            },
            [3, 3, 3],
        );
        assert_eq!((top.division, top.last_change), (1, 0));
        let near = season(
            &r,
            DivisionStanding {
                division: 2,
                ..Default::default()
            },
            [3, 3, 3],
        );
        assert_eq!((near.division, near.last_change), (1, 1));
    }

    #[test]
    fn a_smaller_table_places_everyone_inside_it() {
        let r = rules();
        assert_eq!(
            r.placed(DivisionStanding {
                division: 12,
                ..Default::default()
            })
            .division,
            5
        );
        assert_eq!(
            r.placed(DivisionStanding {
                division: 3,
                ..Default::default()
            })
            .division,
            3
        );
    }

    #[test]
    fn the_defaults_run() {
        assert_eq!(DivisionRules::default().problem(), None);
        assert!(DivisionRules {
            divisions: 13,
            ..Default::default()
        }
        .problem()
        .is_some());
        assert!(DivisionRules {
            start_division: 0,
            ..Default::default()
        }
        .problem()
        .is_some());
    }

    /// Strengths shared by every test here that needs a table; the table is
    /// process-wide, so each sets the same one.
    pub(crate) fn test_strengths() {
        set_team_strengths(
            [(60001u16, 80u32), (60002, 70), (60003, 78)]
                .into_iter()
                .collect(),
        );
    }

    fn on() -> DivisionRules {
        DivisionRules {
            strength_step: 4,
            strength_bonus_max: 2,
            ..DivisionRules::default()
        }
    }

    #[test]
    fn the_weaker_team_earns_a_bonus_on_a_win_or_a_draw() {
        test_strengths();
        // Gap 10, a step of 4: 2 points, which is also the cap.
        assert_eq!(
            on().strength_bonus(Finish::Win, Some(60002), Some(60001)),
            2
        );
        assert_eq!(
            on().strength_bonus(Finish::Draw, Some(60002), Some(60001)),
            2
        );
        // Gap 2: under one step.
        assert_eq!(
            on().strength_bonus(Finish::Win, Some(60003), Some(60001)),
            0
        );
        // Gap 8 against a step of 4 would be 2; a cap of 1 holds it to 1.
        let capped = DivisionRules {
            strength_bonus_max: 1,
            ..on()
        };
        assert_eq!(
            capped.strength_bonus(Finish::Win, Some(60002), Some(60003)),
            1
        );
    }

    #[test]
    fn the_stronger_team_and_a_loss_earn_nothing() {
        test_strengths();
        assert_eq!(
            on().strength_bonus(Finish::Win, Some(60001), Some(60002)),
            0
        );
        assert_eq!(
            on().strength_bonus(Finish::Loss, Some(60002), Some(60001)),
            0
        );
    }

    #[test]
    fn the_option_off_changes_nothing() {
        test_strengths();
        let off = DivisionRules::default();
        assert_eq!(off.strength_step, 0);
        assert_eq!(off.strength_bonus(Finish::Win, Some(60002), Some(60001)), 0);
    }

    #[test]
    fn an_unknown_strength_gives_no_bonus() {
        test_strengths();
        assert_eq!(on().strength_bonus(Finish::Win, Some(60002), Some(1)), 0);
        assert_eq!(on().strength_bonus(Finish::Win, Some(1), Some(60001)), 0);
        assert_eq!(on().strength_bonus(Finish::Win, None, Some(60001)), 0);
        assert_eq!(on().strength_bonus(Finish::Win, Some(60002), None), 0);
    }
}
