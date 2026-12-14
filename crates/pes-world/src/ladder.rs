//! A ladder's points, as an option for the fixed-binary titles' points
//! (`[ranking] points = "ladder"`): the rules a community ladder for these
//! games used, scored here on the regular-time result of every recorded
//! match.
//!
//! Each side plays at the rounded mean of its players' ladder points. The
//! winner gains and the loser loses an amount that follows the gap between
//! them (an Elo-shaped curve over 650 points, scaled to 64); a weaker side
//! that wins gains a draw-sized extra, doubled when it was strictly weaker.
//! On a draw the side with fewer points gains, and the other loses, half the
//! square root of the gap. Two players beating one gain 0.6 of it, one
//! beating two 1.4. Once both sides are above 500, both amounts are scaled
//! by 1000 over their sum. A winner whose team is in a weaker category than
//! the loser's (`[ladder] teams`) gains a bonus. Nobody falls below zero.

use std::collections::HashMap;

/// A category's team points: categories 1 (strongest) to 5, anything else
/// uncategorised.
pub fn category_points(category: u8) -> Option<i64> {
    match category {
        1 => Some(24),
        2 => Some(18),
        3 => Some(12),
        4 => Some(6),
        5 => Some(0),
        _ => None,
    }
}

fn curve(a: i64, b: i64) -> i64 {
    (64.0 * (1.0 - 1.0 / (10f64.powf((a - b) as f64 / 650.0) + 1.0))).round() as i64
}

fn draw_gap(gap: i64) -> i64 {
    ((gap.abs() as f64).sqrt() * 0.5).round() as i64
}

/// A factor rounded to two decimals, as the ladder showed and used them.
fn two_places(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// One side of a ladder match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LadderSide {
    /// The rounded mean of its players' ladder points.
    pub points: i64,
    pub players: usize,
    /// Its team's category, 0 for none.
    pub category: u8,
}

/// What a match does to the ladder: `(winner gains, loser loses)`, for a
/// decided match from `winner` and `loser`, or for a draw, from the side
/// with fewer points (`winner`) and the other.
pub fn step(winner: LadderSide, loser: LadderSide, draw: bool) -> (i64, i64) {
    let (w, l) = (winner.points, loser.points);
    let (mut add, mut rem) = if draw {
        (draw_gap(l - w), draw_gap(w - l))
    } else if w > l {
        (curve(l, w), curve(w, l))
    } else {
        let extra = draw_gap(l - w);
        (
            curve(l, w) + if l < w { extra * 2 } else { extra },
            curve(w, l) + if w < l { extra * 2 } else { extra },
        )
    };
    let scale = match (winner.players, loser.players) {
        (2, 1) => 0.6,
        (1, 2) => 1.4,
        _ => 1.0,
    };
    if scale != 1.0 {
        add = (add as f64 * scale).round() as i64;
        rem = (rem as f64 * scale).round() as i64;
    }
    if w > 500 && l > 500 {
        let factor = two_places(1000.0 / (w + l) as f64);
        add = (add as f64 * factor).round() as i64;
        rem = (rem as f64 * factor).round() as i64;
    }
    // The team bonus, for a winner whose team is weaker.
    if let (Some(win_team), Some(lose_team)) = (
        category_points(winner.category),
        category_points(loser.category),
    ) {
        if win_team < lose_team {
            let factor = two_places(add as f64 / 30.0);
            add += ((lose_team - win_team) as f64 * factor).round() as i64;
        }
    }
    (add, rem)
}

/// Team categories by the game's team id (`[ladder] teams`).
pub type TeamCategories = HashMap<u16, u8>;

#[cfg(test)]
mod tests {
    use super::*;

    fn side(points: i64) -> LadderSide {
        LadderSide {
            points,
            players: 1,
            category: 0,
        }
    }

    #[test]
    fn equal_players_trade_half_the_scale() {
        assert_eq!(step(side(0), side(0), false), (32, 32));
        assert_eq!(step(side(0), side(0), true), (0, 0));
    }

    #[test]
    fn the_favourite_gains_little_and_the_upset_much() {
        let (add, rem) = step(side(400), side(100), false);
        assert!(add < 32 && rem > 32, "{add} {rem}");
        let (add, rem) = step(side(100), side(400), false);
        // The curve plus the draw gap (half the root of 300, about 9), the
        // loser's share doubled.
        assert_eq!((add, rem), (curve(400, 100) + 9, curve(100, 400) + 18));
    }

    #[test]
    fn a_draw_moves_the_gap_and_two_on_one_scales() {
        assert_eq!(step(side(100), side(500), true), (10, 10));
        let two = LadderSide {
            points: 0,
            players: 2,
            category: 0,
        };
        assert_eq!(step(two, side(0), false), (19, 19));
        assert_eq!(step(side(0), two, false), (45, 45));
    }

    #[test]
    fn high_sides_are_scaled_and_a_weaker_team_earns_a_bonus() {
        let (add, rem) = step(side(600), side(600), false);
        assert_eq!(
            (add, rem),
            (
                (32.0f64 * 0.83).round() as i64,
                (32.0f64 * 0.83).round() as i64
            )
        );
        let weak = LadderSide {
            points: 0,
            players: 1,
            category: 4,
        };
        let strong = LadderSide {
            points: 0,
            players: 1,
            category: 1,
        };
        // 32 + (24 - 6) x 1.07.
        assert_eq!(step(weak, strong, false).0, 32 + 19);
        assert_eq!(
            step(strong, weak, false).0,
            32,
            "a better team's win earns nothing extra"
        );
    }
}
