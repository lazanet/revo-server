//! `[pes2013]` at start-up: read what PES 2013 features need from the
//! operator's own install. Today that is the team groups the community Group
//! Completion pages list (`pes_gamedata::pes2013`,
//! `pes_era_keyvalue::pes2013_commu_completion::load_leagues`), the player
//! names of the panel's Master League squads and the player ratings the
//! Master League market prices by (`pes_era_keyvalue::pes2013_ratings`).

use std::path::Path;

use crate::config::Pes2013Config;

/// Load what is configured. An install that does not read stops the start
/// with the path named, rather than leaving every page empty unexplained.
pub fn load(config: &Pes2013Config) -> Result<(), String> {
    let dir = config.game_dir.trim();
    if dir.is_empty() {
        return Ok(());
    }
    let groups = pes_gamedata::pes2013::team_groups(Path::new(dir))
        .map_err(|e| format!("[pes2013] game_dir: the team lists did not load: {e}"))?;
    let leagues = pes_era_keyvalue::pes2013_commu_completion::load_leagues(&groups);
    tracing::info!(groups = groups.len(), leagues, "pes2013 team lists loaded");
    load_names(dir);
    load_ratings(dir);
    Ok(())
}

/// The market prices each player by the client's own rating. A table that
/// does not read leaves every player at the one flat price and says so.
fn load_ratings(dir: &str) {
    match pes_gamedata::pes2013::players(Path::new(dir)) {
        Ok(players) => {
            tracing::info!(
                players = players.len(),
                "pes2013 player ratings loaded: the market prices each player by rating"
            );
            pes_era_keyvalue::pes2013_ratings::set_ratings(
                players.into_iter().map(|p| (p.id, p.overall)),
            );
        }
        Err(e) => tracing::warn!(
            error = %e,
            "[pes2013] game_dir: the ratings did not load; every player costs the flat price"
        ),
    }
}

/// Player names are shown on the panel only, so a table that does not read
/// leaves the squads as ids and says so, and does not stop the start.
fn load_names(dir: &str) {
    match pes_gamedata::pes2013::names(Path::new(dir)) {
        Ok(names) => {
            tracing::info!(players = names.len(), "pes2013 player names loaded");
            pes_era_keyvalue::ml_names::set_names(pes_proto::Title::Pes2013, names);
        }
        Err(e) => tracing::warn!(error = %e, "[pes2013] game_dir: the player names did not load"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_configured_reads_nothing_and_a_wrong_dir_names_itself() {
        assert!(load(&Pes2013Config::default()).is_ok());
        let err = load(&Pes2013Config {
            game_dir: "/nonexistent/pes2013".into(),
            ..Default::default()
        })
        .unwrap_err();
        // Windows joins with a backslash and words the OS error differently.
        assert!(
            err.replace('\\', "/")
                .contains("/nonexistent/pes2013/img/dt04.img"),
            "{err}"
        );
    }
}
