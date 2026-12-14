//! `[pes2012]` at start-up: read the player table of the operator's own
//! install, so the Master League Online market rates and prices each player
//! (`pes_gamedata::pes2012`, `pes_era_keyvalue::pes2012_ratings`).

use std::path::Path;

use crate::config::Pes2012Config;

/// Load what is configured. An install that does not read stops the start
/// with the path named, rather than leaving every player rated alike
/// unexplained.
pub fn load(config: &Pes2012Config) -> Result<(), String> {
    let dir = config.game_dir.trim();
    if dir.is_empty() {
        return Ok(());
    }
    let players = pes_gamedata::pes2012::players(Path::new(dir))
        .map_err(|e| format!("[pes2012] game_dir: the player table did not load: {e}"))?;
    let count = players.len();
    pes_era_keyvalue::pes2012_ratings::set_ratings(players.into_iter().map(|p| (p.id, p.overall)));
    tracing::info!(players = count, "pes2012 player ratings loaded");
    match pes_gamedata::pes2012::names(Path::new(dir)) {
        Ok(names) => pes_era_keyvalue::ml_names::set_names(pes_proto::Title::Pes2012, names),
        Err(e) => tracing::warn!(error = %e, "[pes2012] game_dir: the player names did not load"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_configured_reads_nothing_and_a_wrong_dir_names_itself() {
        assert!(load(&Pes2012Config::default()).is_ok());
        let err = load(&Pes2012Config {
            game_dir: "/nonexistent/pes2012".into(),
        })
        .unwrap_err();
        assert!(
            err.replace('\\', "/")
                .contains("/nonexistent/pes2012/img/dt04.img"),
            "{err}"
        );
    }
}
