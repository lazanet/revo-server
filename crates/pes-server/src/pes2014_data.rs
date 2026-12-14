//! `[pes2014]` at start-up: read the squads, player names and ratings of the
//! operator's own install for the panel's Master League squads and the
//! market's prices (`pes_gamedata::pes2014`, `pes_era_keyvalue::ml_names`,
//! `pes_era_keyvalue::pes2014_ratings`).

use std::path::Path;

use crate::config::Pes2014Config;

/// Load what is configured. Names are shown on the panel only, so a table
/// that does not read leaves the squads as ids and says so, and does not stop
/// the start. The squads come from the install's own database when it reads;
/// otherwise PES 2013's rosters stand in, and the log says which.
pub fn load(config: &Pes2014Config) {
    let dir = config.game_dir.trim();
    if dir.is_empty() {
        tracing::info!(
            "no [pes2014] game_dir: Master League squads, market and team search use PES 2013's rosters"
        );
        return;
    }
    match pes_gamedata::pes2014::rosters(Path::new(dir)) {
        Ok(rows) => {
            tracing::info!(
                places = rows.len(),
                "pes2014 Master League squads, market and team search: the install's own database"
            );
            pes_era_keyvalue::pes2013_ml::set_pes2014_rosters(rows);
        }
        Err(e) => tracing::warn!(
            error = %e,
            "[pes2014] game_dir: the squads did not load; Master League uses PES 2013's rosters"
        ),
    }
    match pes_gamedata::pes2014::ratings(Path::new(dir)) {
        Ok(ratings) => {
            tracing::info!(
                players = ratings.len(),
                "pes2014 player ratings loaded: the market prices each player by rating"
            );
            pes_era_keyvalue::pes2014_ratings::set_ratings(ratings);
        }
        Err(e) => tracing::warn!(
            error = %e,
            "[pes2014] game_dir: the ratings did not load; every player costs the default rating's price"
        ),
    }
    match pes_gamedata::pes2014::names(Path::new(dir)) {
        Ok(names) => {
            tracing::info!(players = names.len(), "pes2014 player names loaded");
            pes_era_keyvalue::ml_names::set_names(pes_proto::Title::Pes2014, names);
        }
        Err(e) => tracing::warn!(error = %e, "[pes2014] game_dir: the player names did not load"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_configured_and_a_wrong_dir_both_leave_ids_without_stopping() {
        load(&Pes2014Config::default());
        load(&Pes2014Config {
            game_dir: "/nonexistent/pes2014".into(),
        });
        assert_eq!(
            pes_era_keyvalue::ml_names::name_of(pes_proto::Title::Pes2014, 7),
            None
        );
    }
}
