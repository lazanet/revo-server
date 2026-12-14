//! `[myclub]` at start-up: load the operator's game database, build the
//! catalogue, and hand back the economy every PES 2021 connection shares.
//! See `pes_era_keyvalue::pes2021_myclub_catalogue`.

use std::path::Path;
use std::sync::Arc;

use pes_era_keyvalue::pes2021_myclub_book::{Economy, SharedEconomy};
use pes_era_keyvalue::pes2021_myclub_catalogue::Catalogue;
use pes_era_keyvalue::pes2021_myclub_config::MyclubConfig;

/// `None` when the economy is off. Every error names what to fix.
pub fn economy(config: &MyclubConfig) -> Result<Option<SharedEconomy>, String> {
    if !config.enabled {
        return Ok(None);
    }
    let (game_dir, pesdb_dir) = (config.game_dir.trim(), config.pesdb_dir.trim());
    let db = match (game_dir.is_empty(), pesdb_dir.is_empty()) {
        (false, true) => pes_gamedata::Database::from_game_dir(Path::new(game_dir)),
        (true, false) => pes_gamedata::Database::from_pesdb_dir(Path::new(pesdb_dir)),
        (true, true) => {
            return Err("[myclub] enabled needs game_dir (a PES 2021 install) or pesdb_dir".into())
        }
        (false, false) => {
            return Err("[myclub] game_dir and pesdb_dir name two sources; set one".into())
        }
    }
    .map_err(|e| format!("[myclub] the game database did not load: {e}"))?;
    let overrides = match config.overall_overrides.trim() {
        "" => None,
        path => Some(
            std::fs::read_to_string(path)
                .map_err(|e| format!("[myclub] overall_overrides {path}: {e}"))?,
        ),
    };
    let catalogue = Catalogue::build(config.clone(), &db, overrides.as_deref())?;
    tracing::info!(
        players = catalogue.players.len(),
        clubs = catalogue.clubs.len(),
        managers = catalogue.coaches.len(),
        pools = catalogue.pools.len(),
        datapack = catalogue.datapack,
        "myclub catalogue loaded",
    );
    Ok(Some(SharedEconomy(Arc::new(Economy::new(catalogue)))))
}

/// Team strengths for the Online Divisions' strength bonus, from the same
/// database `[myclub]` reads (`game_dir`, or `pesdb_dir`). Empty when neither
/// is set. Ids that do not fit the 16-bit team id a result carries are dropped.
pub fn team_strengths(
    config: &MyclubConfig,
) -> Result<std::collections::HashMap<u16, u32>, String> {
    let (game_dir, pesdb_dir) = (config.game_dir.trim(), config.pesdb_dir.trim());
    let db = match (game_dir.is_empty(), pesdb_dir.is_empty()) {
        (true, true) => return Ok(Default::default()),
        (false, _) => pes_gamedata::Database::from_game_dir(Path::new(game_dir)),
        (true, false) => pes_gamedata::Database::from_pesdb_dir(Path::new(pesdb_dir)),
    }
    .map_err(|e| {
        format!("[divisions] strength_step needs the game database, which did not load: {e}")
    })?;
    Ok(db
        .team_strengths()
        .into_iter()
        .filter_map(|(team, strength)| Some((u16::try_from(team).ok()?, strength)))
        .collect())
}

/// Team names for result pages, by the pool of the title that plays them:
/// PES 2021's from `game_dir` (or `pesdb_dir`), PES 2017's from
/// `pes2017_game_dir`. A title with no install configured has no table and
/// its results show the team id. Ids past the 16 bits a result carries are
/// dropped.
pub fn team_names(config: &MyclubConfig) -> Result<crate::live_centre::TeamNames, String> {
    let mut by_pool: std::collections::HashMap<
        &'static str,
        std::collections::HashMap<u16, String>,
    > = Default::default();
    let (game_dir, pesdb_dir) = (config.game_dir.trim(), config.pesdb_dir.trim());
    let db = match (game_dir.is_empty(), pesdb_dir.is_empty()) {
        (true, true) => None,
        (false, _) => Some(pes_gamedata::Database::from_game_dir(Path::new(game_dir))),
        (true, false) => Some(pes_gamedata::Database::from_pesdb_dir(Path::new(pesdb_dir))),
    };
    if let Some(db) = db {
        let db =
            db.map_err(|e| format!("[myclub] team names: the game database did not load: {e}"))?;
        by_pool.insert(
            "pes2021",
            db.teams
                .iter()
                .filter_map(|t| Some((u16::try_from(t.id).ok()?, t.name.clone())))
                .collect(),
        );
    }
    let (dir, extracted) = (
        config.pes2017_game_dir.trim(),
        config.pes2017_pesdb_dir.trim(),
    );
    if !dir.is_empty() || !extracted.is_empty() {
        let db = if dir.is_empty() {
            pes_gamedata::pes2017::Database::from_pesdb_dir(Path::new(extracted))
        } else {
            pes_gamedata::pes2017::Database::from_game_dir(Path::new(dir))
        }
        .map_err(|e| format!("[myclub] pes2017 team names did not load: {e}"))?;
        by_pool.insert(
            "pes2017",
            db.teams
                .iter()
                .filter_map(|t| Some((u16::try_from(t.id).ok()?, t.name.clone())))
                .collect(),
        );
    }
    Ok(crate::live_centre::TeamNames::new(by_pool))
}

/// The card catalogue of each title that has one, when its `[myclub]`
/// `pes2015_game_dir` to `pes2020_game_dir` names an install.
///
/// Nothing is read here but the directory's existence: each catalogue loads
/// when its title's first client connects (`CardSource::claim_prefetch` in
/// `main.rs`), or on the first card command if that comes first. A small VM
/// that serves several titles then holds only the catalogues a client has asked
/// for, 12 to 17 MB each. The cost is that a database that does not parse is
/// reported at that first client and not at start-up; the error names the key.
pub type CardCatalogues = std::collections::HashMap<
    pes_proto::Title,
    std::sync::Arc<pes_era_keyvalue::pes2017_myclub::CardSource>,
>;

pub fn cards(config: &MyclubConfig) -> Result<CardCatalogues, String> {
    use pes_era_keyvalue::pes2017_myclub::{CardSource, Catalogue, Gen};
    let mut out = std::collections::HashMap::new();
    for (gen, key, dir, extracted) in [
        (
            Gen::Pes2015,
            "pes2015",
            &config.pes2015_game_dir,
            &config.pes2015_pesdb_dir,
        ),
        (
            Gen::Pes2016,
            "pes2016",
            &config.pes2016_game_dir,
            &config.pes2016_pesdb_dir,
        ),
        (
            Gen::Pes2017,
            "pes2017",
            &config.pes2017_game_dir,
            &config.pes2017_pesdb_dir,
        ),
        (
            Gen::Pes2018,
            "pes2018",
            &config.pes2018_game_dir,
            &config.pes2018_pesdb_dir,
        ),
        (
            Gen::Pes2019,
            "pes2019",
            &config.pes2019_game_dir,
            &config.pes2019_pesdb_dir,
        ),
        (
            Gen::Pes2020,
            "pes2020",
            &config.pes2020_game_dir,
            &config.pes2020_pesdb_dir,
        ),
    ] {
        let (dir, extracted) = (dir.trim(), extracted.trim());
        if dir.is_empty() && extracted.is_empty() {
            continue;
        }
        if !dir.is_empty() && !extracted.is_empty() {
            return Err(format!(
                "[myclub] {key}_game_dir and {key}_pesdb_dir name two sources; set one"
            ));
        }
        let (field, from_extract, dir) = if dir.is_empty() {
            (format!("{key}_pesdb_dir"), true, extracted)
        } else {
            (format!("{key}_game_dir"), false, dir)
        };
        if !Path::new(dir).is_dir() {
            return Err(format!("[myclub] {field}: {dir} is not a directory"));
        }
        let (dir, terms) = (std::path::PathBuf::from(dir), config.card_economy.clone());
        let source = CardSource::lazy(gen, move || {
            let db = match (gen, from_extract) {
                (Gen::Pes2015, false) => pes_gamedata::pes2015::from_game_dir(&dir),
                (Gen::Pes2016, false) => pes_gamedata::pes2016::from_game_dir(&dir),
                (Gen::Pes2017, false) => pes_gamedata::pes2017::Database::from_game_dir(&dir),
                (Gen::Pes2018, false) => pes_gamedata::pes2018::from_game_dir(&dir),
                (Gen::Pes2019, false) => pes_gamedata::pes2019::from_game_dir(&dir),
                (Gen::Pes2020, false) => pes_gamedata::pes2020::from_game_dir(&dir),
                (Gen::Pes2015, true) => pes_gamedata::pes2015::from_pesdb_dir(&dir),
                (Gen::Pes2016, true) => pes_gamedata::pes2016::from_pesdb_dir(&dir),
                (Gen::Pes2017, true) => pes_gamedata::pes2017::Database::from_pesdb_dir(&dir),
                (Gen::Pes2018, true) => pes_gamedata::pes2018::from_pesdb_dir(&dir),
                (Gen::Pes2019, true) => pes_gamedata::pes2019::from_pesdb_dir(&dir),
                (Gen::Pes2020, true) => pes_gamedata::pes2020::from_pesdb_dir(&dir),
            }
            .map_err(|e| format!("[myclub] {field}: the database did not load: {e}"))?;
            let catalogue = Catalogue::build_for(gen, &db)
                .map_err(|e| format!("[myclub] {field}: {e}"))?
                .with_terms(terms.clone());
            tracing::info!(
                title = ?gen.title(),
                players = catalogue.players.len(),
                clubs = catalogue.full.len(),
                managers = catalogue.coaches.len(),
                "myclub cards loaded",
            );
            Ok(catalogue)
        });
        source.tuning().configure(&config.card_economy.agents);
        out.insert(gen.title(), source);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The minimal table `docs/pes2021-community-myclub.md` gives parses and
    /// builds, so the document cannot drift from what the server accepts.
    #[test]
    fn the_documented_minimal_table_builds() {
        let text = "\
[myclub]
enabled = true
game_dir = \"/path/to/eFootball PES 2021\"

[[myclub.pools]]
name = \"all\"

[[myclub.agents]]
id = 1
name = \"Standard Agent\"
type = \"SA_SINGLE\"
pool = \"all\"
gp = 10000
coins = 100
rates = { bronze = 1 }
opens = \"2026-10-01\"
";
        let config = crate::config::Config::from_toml(text).expect("parses");
        let db = pes_era_keyvalue::pes2021_myclub_catalogue::test_database(2, 20);
        let cat = Catalogue::build(config.myclub, &db, None).expect("builds");
        assert_eq!(cat.agents[0].draws, 1);
        assert_eq!(cat.agents[0].opens, Some(1_790_812_800));
    }

    /// Naming an install loads nothing; a missing directory is still caught at
    /// start-up, and a database that does not parse waits for the first client.
    #[test]
    fn card_catalogues_wait_for_a_client() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let config = MyclubConfig {
            pes2019_game_dir: dir.path().to_string_lossy().into_owned(),
            ..Default::default()
        };
        let loaded = cards(&config).expect("the directory exists");
        let source = &loaded[&pes_proto::Title::Pes2019];
        assert!(!source.is_loaded(), "nothing read at start-up");
        assert!(source.get().is_none(), "an empty directory is no database");
        let early = MyclubConfig {
            pes2015_game_dir: dir.path().to_string_lossy().into_owned(),
            pes2016_game_dir: dir.path().to_string_lossy().into_owned(),
            ..Default::default()
        };
        let loaded = cards(&early).expect("the directory exists");
        for title in [pes_proto::Title::Pes2015, pes_proto::Title::Pes2016] {
            assert!(
                !loaded[&title].is_loaded(),
                "{title:?}: nothing read at start-up"
            );
            assert!(
                loaded[&title].get().is_none(),
                "{title:?}: an empty directory is no database"
            );
        }
        let missing = MyclubConfig {
            pes2016_game_dir: "/nonexistent/pes2016".into(),
            ..Default::default()
        };
        assert!(cards(&missing).unwrap_err().contains("pes2016_game_dir"));
        let missing = MyclubConfig {
            pes2017_game_dir: "/nonexistent/pes2017".into(),
            ..Default::default()
        };
        assert!(cards(&missing).unwrap_err().contains("pes2017_game_dir"));
    }

    #[test]
    fn off_loads_nothing_and_on_needs_one_source() {
        assert!(economy(&MyclubConfig::default()).unwrap().is_none());
        let on = MyclubConfig {
            enabled: true,
            ..Default::default()
        };
        assert!(economy(&on).unwrap_err().contains("game_dir"));
        let both = MyclubConfig {
            game_dir: "/a".into(),
            pesdb_dir: "/b".into(),
            ..on.clone()
        };
        assert!(economy(&both).unwrap_err().contains("set one"));
        let missing = MyclubConfig {
            game_dir: "/nonexistent/pes2021".into(),
            ..on
        };
        let err = economy(&missing).unwrap_err();
        assert!(err.contains("/nonexistent/pes2021"), "{err}");
    }

    /// An extract built from an install loads to the same database and the
    /// same catalogue as the install itself. Each title reads its install from
    /// `PES20NN_GAME_DIR` and skips without one.
    #[test]
    fn an_extract_builds_the_catalogue_its_install_builds() {
        use pes_era_keyvalue::pes2017_myclub::{Catalogue as Cards, Gen};
        for year in 2015..=2021u32 {
            let var = format!("PES{year}_GAME_DIR");
            let Some(install) = std::env::var_os(&var).map(std::path::PathBuf::from) else {
                eprintln!("skipped: {var} is not set");
                continue;
            };
            let title = format!("pes{year}");
            let out = tempfile::tempdir().expect("a temp dir");
            pes_gamedata::extract(&title, &install, out.path()).expect("extracts");
            if year == 2021 {
                let (a, b) = (
                    pes_gamedata::Database::from_game_dir(&install).expect("install"),
                    pes_gamedata::Database::from_pesdb_dir(out.path()).expect("extract"),
                );
                assert_eq!((&a.players, &a.assignments), (&b.players, &b.assignments));
                assert_eq!((&a.teams, &a.coaches), (&b.teams, &b.coaches));
                assert_eq!(a.myclub_coaches, b.myclub_coaches);
                assert_eq!(a.datapack, b.datapack);
                let config = MyclubConfig::default();
                let left = pes_era_keyvalue::pes2021_myclub_catalogue::Catalogue::build(
                    config.clone(),
                    &a,
                    None,
                )
                .expect("builds from the install");
                let right =
                    pes_era_keyvalue::pes2021_myclub_catalogue::Catalogue::build(config, &b, None)
                        .expect("builds from the extract");
                assert!(left == right, "{title}: the catalogues differ");
                continue;
            }
            let (gen, a, b) = match year {
                2015 => (
                    Gen::Pes2015,
                    pes_gamedata::pes2015::from_game_dir(&install),
                    pes_gamedata::pes2015::from_pesdb_dir(out.path()),
                ),
                2016 => (
                    Gen::Pes2016,
                    pes_gamedata::pes2016::from_game_dir(&install),
                    pes_gamedata::pes2016::from_pesdb_dir(out.path()),
                ),
                2017 => (
                    Gen::Pes2017,
                    pes_gamedata::pes2017::Database::from_game_dir(&install),
                    pes_gamedata::pes2017::Database::from_pesdb_dir(out.path()),
                ),
                2018 => (
                    Gen::Pes2018,
                    pes_gamedata::pes2018::from_game_dir(&install),
                    pes_gamedata::pes2018::from_pesdb_dir(out.path()),
                ),
                2019 => (
                    Gen::Pes2019,
                    pes_gamedata::pes2019::from_game_dir(&install),
                    pes_gamedata::pes2019::from_pesdb_dir(out.path()),
                ),
                _ => (
                    Gen::Pes2020,
                    pes_gamedata::pes2020::from_game_dir(&install),
                    pes_gamedata::pes2020::from_pesdb_dir(out.path()),
                ),
            };
            let (a, b) = (a.expect("install"), b.expect("extract"));
            assert_eq!((&a.players, &a.assignments), (&b.players, &b.assignments));
            assert_eq!((&a.teams, &a.coaches), (&b.teams, &b.coaches));
            let left = Cards::build_for(gen, &a).expect("builds from the install");
            let right = Cards::build_for(gen, &b).expect("builds from the extract");
            assert!(left == right, "{title}: the catalogues differ");
        }
    }
}
