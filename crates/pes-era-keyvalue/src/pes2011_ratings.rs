//! PES 2011's market rating and price per player.
//!
//! PES 2011's market search reply carries each player's `overall` itself (PES
//! 2012's client reads it from its own database), so a server that sends one
//! number shows every player alike. The operator's own install holds the
//! player table; `pes_gamedata::pes2011` reads it at start-up and
//! [`set_ratings`] keeps the result. With no install configured nothing is
//! kept, [`overall_of`] answers [`crate::pes2013_ml::OVERALL`] and
//! [`price_of`] answers [`crate::pes2013_ml::PRICE`], today's behaviour.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::pes2013_ml::{OVERALL, PRICE};

static RATINGS: OnceLock<HashMap<i64, i64>> = OnceLock::new();

/// Keep the ratings of the install, `(player id, overall)`. The first call
/// wins; the server calls it once at start-up.
pub fn set_ratings(ratings: impl IntoIterator<Item = (i64, i64)>) {
    let _ = RATINGS.set(ratings.into_iter().collect());
}

/// The rating the market shows for `id`: its own when an install was read,
/// otherwise (and for an id the install does not hold) [`OVERALL`].
pub fn overall_of(id: i64) -> i64 {
    RATINGS
        .get()
        .and_then(|r| r.get(&id))
        .copied()
        .unwrap_or(OVERALL)
}

/// Whether an install's ratings are loaded.
pub fn loaded() -> bool {
    RATINGS.get().is_some_and(|r| !r.is_empty())
}

/// The price of a player of rating `overall`. CHOSEN: [`PRICE`] at the
/// default rating, doubling for every 16 points above it and halving below,
/// in whole thousands, so a 99 costs about three and a half times a 70 and the
/// starting funds still buy the best player.
pub fn price_for(overall: i64) -> i64 {
    let factor = 2f64.powf((overall - OVERALL) as f64 / 16.0);
    ((PRICE as f64 * factor / 1000.0).round() as i64 * 1000).max(1000)
}

/// What `id` costs in the market. [`PRICE`] when no install was read.
pub fn price_of(id: i64) -> i64 {
    if loaded() {
        price_for(overall_of(id))
    } else {
        PRICE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_rating_costs_the_flat_price_and_better_players_cost_more() {
        assert_eq!(price_for(OVERALL), PRICE);
        assert_eq!(price_for(OVERALL + 16), 2 * PRICE);
        assert!(price_for(99) > 3 * PRICE && price_for(99) < 4 * PRICE);
        assert!(price_for(50) < PRICE);
        assert!(price_for(1) >= 1000);
        assert!(price_for(99) < crate::pes2013_ml::START_FUNDS);
    }

    #[test]
    fn without_an_install_every_player_is_the_flat_rating() {
        // No test in this crate loads ratings, so the table is unset here.
        assert_eq!(overall_of(7511), OVERALL);
        assert_eq!(price_of(7511), PRICE);
    }
}
