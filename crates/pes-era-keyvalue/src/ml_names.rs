//! Player names for the Master League Online squads of PES 2011, 2012, 2013
//! and 2014.
//!
//! A squad record holds the game's player id and nothing else. The names are
//! in the operator's own install (`[pes2011]`, `[pes2012]` or `[pes2013]`
//! `game_dir`, read by `pes_gamedata`), so nothing from the game is shipped
//! here: with no install configured [`name_of`] answers `None` and the panel
//! shows the id.

use std::collections::HashMap;
use std::sync::OnceLock;

use pes_proto::Title;

static PES2011: OnceLock<HashMap<i64, String>> = OnceLock::new();
static PES2012: OnceLock<HashMap<i64, String>> = OnceLock::new();
static PES2013: OnceLock<HashMap<i64, String>> = OnceLock::new();
static PES2014: OnceLock<HashMap<i64, String>> = OnceLock::new();

fn cell(title: Title) -> Option<&'static OnceLock<HashMap<i64, String>>> {
    match title {
        Title::Pes2011 => Some(&PES2011),
        Title::Pes2012 => Some(&PES2012),
        Title::Pes2013 => Some(&PES2013),
        Title::Pes2014 => Some(&PES2014),
        _ => None,
    }
}

/// Keep the names of `title`'s install. The first call wins; the server calls
/// it once at start-up. A title without a name table is ignored.
pub fn set_names(title: Title, names: impl IntoIterator<Item = (i64, String)>) {
    if let Some(cell) = cell(title) {
        let _ = cell.set(names.into_iter().collect());
    }
}

/// The name of player `id` in `title`'s database, when an install was read.
pub fn name_of(title: Title, id: i64) -> Option<&'static str> {
    cell(title)?.get()?.get(&id).map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_with_no_table_or_no_install_has_no_names() {
        assert_eq!(name_of(Title::Pes2015, 7), None);
        // No test in this crate loads PES 2011's install.
        assert_eq!(name_of(Title::Pes2011, 7), None);
        set_names(Title::Pes2015, [(7, "ignored".to_string())]);
        assert_eq!(name_of(Title::Pes2015, 7), None);
    }

    #[test]
    fn a_loaded_table_answers_by_id() {
        set_names(Title::Pes2012, [(7, "ROBBIE KEANE".to_string())]);
        assert_eq!(name_of(Title::Pes2012, 7), Some("ROBBIE KEANE"));
        assert_eq!(name_of(Title::Pes2012, 8), None);
        assert_eq!(name_of(Title::Pes2013, 7), None);
        set_names(Title::Pes2014, [(9, "RIO FERDINAND".to_string())]);
        assert_eq!(name_of(Title::Pes2014, 9), Some("RIO FERDINAND"));
        assert_eq!(name_of(Title::Pes2013, 9), None);
    }
}
