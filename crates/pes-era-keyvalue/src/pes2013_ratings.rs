//! PES 2013's market rating and price per player.
//!
//! PES 2013's Sign Player list takes each row's rating from the client's own
//! database, so nothing here changes what that screen prints. The market
//! replies still carry an `overall`, and a purchase charges a price that is
//! also the one the player parameter file lists, so both follow the rating
//! when the operator's install was read: `pes_gamedata::pes2013::players`
//! reads the player table at start-up (the rating is the client's own
//! function, PES 2012's but for the goalkeeper block) and [`set_ratings`]
//! keeps the result. With no
//! install configured nothing is kept, [`overall_of`] answers
//! [`crate::pes2013_ml::OVERALL`] and [`price_of`] answers
//! [`crate::pes2013_ml::PRICE`], today's behavior. The price curve is PES
//! 2011's (`crate::pes2011_ratings::price_for`).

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

/// What `id` costs in the market. [`PRICE`] when no install was read.
pub fn price_of(id: i64) -> i64 {
    if loaded() {
        crate::pes2011_ratings::price_for(overall_of(id))
    } else {
        PRICE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_an_install_every_player_is_the_flat_rating() {
        // No test in this crate loads PES 2013 ratings, so the table is unset.
        assert_eq!(overall_of(7511), OVERALL);
        assert_eq!(price_of(7511), PRICE);
    }
}
