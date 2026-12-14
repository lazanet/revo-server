//! PES 2014's market rating and cost per player.
//!
//! READ in the client: a Master League Online team has a total capacity (the
//! club's "Total Asset Points") and a total cost, the sum of its players'
//! costs, which may not exceed it; a player's cost is the number the Sign
//! Player list carries for him (the player parameter file, one column per
//! league, see [`crate::ml_player_params`]) and, in the squad and checklist
//! replies, `gameplayer_cost`. The Recommended Player Search keeps the players
//! whose cost lies between a twentieth and a sixteenth of the total capacity
//! and does not exceed what is left of it (`docs/pes2014-bringup.md`).
//!
//! The client has no formula from rating to cost, so the cost is the
//! server's. CHOSEN: [`COST_AT_80`] for a player rated 80, doubling for every
//! 8 points above and halving below, in steps of 500, at least 1000. With the
//! starting capacity of 500000 that puts the default squad (rated about 70,
//! 10500 each) at 60 percent of it and the Recommended band, 25000 to 31250,
//! at ratings 80 to 82, where the database holds about 1500 players.
//!
//! The rating is PES 2014's own (`pes_gamedata::pes2014::overall`), read from
//! the operator's install at start-up and kept here by [`set_ratings`]. With
//! no install nothing is kept, [`overall_of`] answers
//! [`crate::pes2013_ml::OVERALL`] and [`price_of`] the cost of that rating.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::pes2013_ml::OVERALL;

/// The cost of a player rated 80 (CHOSEN).
pub const COST_AT_80: i64 = 25_000;
/// Rating points for the cost to double (CHOSEN).
pub const DOUBLING: f64 = 8.0;

static RATINGS: OnceLock<HashMap<i64, i64>> = OnceLock::new();

/// Keep the ratings of the install, `(player id, rating)`. The first call
/// wins; the server calls it once at start-up.
pub fn set_ratings(ratings: impl IntoIterator<Item = (i64, i64)>) {
    let _ = RATINGS.set(ratings.into_iter().collect());
}

/// Whether an install's ratings are loaded.
pub fn loaded() -> bool {
    RATINGS.get().is_some_and(|r| !r.is_empty())
}

/// The rating of `id`: its own when an install was read, otherwise (and for an
/// id the install does not hold) [`OVERALL`].
pub fn overall_of(id: i64) -> i64 {
    RATINGS
        .get()
        .and_then(|r| r.get(&id))
        .copied()
        .unwrap_or(OVERALL)
}

/// The cost of a player rated `overall`.
pub fn price_for(overall: i64) -> i64 {
    let factor = 2f64.powf((overall - 80) as f64 / DOUBLING);
    ((COST_AT_80 as f64 * factor / 500.0).round() as i64 * 500).max(1000)
}

/// What `id` costs: the number the list file, the squad and the checklist all
/// carry for him.
pub fn price_of(id: i64) -> i64 {
    price_for(overall_of(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_curve_doubles_every_eight_points_and_floors_at_a_thousand() {
        assert_eq!(price_for(80), 25_000);
        assert_eq!(price_for(88), 50_000);
        assert_eq!(price_for(72), 12_500);
        assert_eq!(price_for(70), 10_500);
        assert_eq!(price_for(40), 1_000);
        assert!(price_for(100) > price_for(99));
    }

    #[test]
    fn the_recommended_band_of_the_starting_capacity_is_a_band_of_ratings() {
        // The client keeps cost >= total / 20 and cost <= total / 16.
        let (low, high) = (500_000 / 20, 500_000 / 16);
        let rated: Vec<i64> = (40..=109)
            .filter(|r| (low..=high).contains(&price_for(*r)))
            .collect();
        assert_eq!(rated, [80, 81, 82]);
    }

    #[test]
    fn without_an_install_every_player_costs_the_default_rating() {
        assert_eq!(overall_of(55244), OVERALL);
        assert_eq!(price_of(55244), price_for(OVERALL));
    }
}
