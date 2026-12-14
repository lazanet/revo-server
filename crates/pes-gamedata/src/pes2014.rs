//! PES 2014's player names, read from the operator's own install.
//!
//! Nothing from the game is shipped with this server: a deployment names its
//! PES 2014 directory (`[pes2014] game_dir`, the one holding `Data/`) and this
//! reads one file of one archive out of it at start-up.
//!
//! READ by inspection of a retail install (`Data/dt10.cpk`, 1 MB, 111 stored
//! files):
//!
//! - The database is `pes14_win_dat/common/etc/pesdb/Player.bin`, stored
//!   plain (no ESYS wrapper), 1,840,184 bytes = 10,001 records of 184. The u32
//!   at `+0x00` is unique across the file.
//! - The shirt name is a zero-padded ASCII string at `+0x5a` (46 bytes), the
//!   full name a zero-padded UTF-8 string at `+0x88` (48 bytes, the end of the
//!   record). 1,166 records have no full name and are named by the shirt
//!   name. A Japanese-script spelling sits earlier in the record and is not
//!   used.
//! - The ids are the ones PES 2013's player table uses: 4,679 ids are in both
//!   tables and 4,619 of those carry the same name (the rest differ by
//!   spelling, one by player). 3,292 of the 7,971 ids PES 2013's Master League
//!   rosters hold are not in PES 2014's table, so a PES 2014 squad built from
//!   PES 2013's rosters (`pes2013_ml`) holds ids this table cannot name.
//!
//! - `PlayerAssignment.bin` is 10,366 records of 16 bytes, one per player
//!   (all 10,366 ids are in `Player.bin`, none repeats): the player at `+0x04`,
//!   the team as a u16 at `+0x08` and the shirt number in the byte at `+0x0b`.
//!   Rows of a team are in squad order, the eleven starters first. Every team
//!   it names is in `Team.bin`, 408 records of 1,332 bytes with the team id as
//!   a u16 at `+0x04`. Team 140 ("ML DEFAULT EUROPE", the Master League
//!   default squad) holds 28 players and the same ids and numbers as PES
//!   2013's team 140, all of them in `Player.bin`.
//! - `Player1.bin` and `Player4.bin` beside them (1,088 and 909 records, with
//!   their own `PlayerAssignment1.bin`/`PlayerAssignment4.bin` of 38 and 32
//!   teams and a `Team1.bin`/`Team4.bin`) are not read: 433 and 6 of their ids
//!   are in the base table and the rest (655 and 903) are not, so they are
//!   regional editions of a few teams, not part of the base database every
//!   install has. CHOSEN: a Master League roster is built from the base files
//!   alone, so it never names a player some installs lack.

mod overall;

pub use overall::{overall, overall_at, registered_position};

use std::path::Path;

use crate::cpk::Cpk;
use crate::GameDataError;

/// The archive the player table is in, relative to the install.
pub const BASE_PACK: &str = "Data/dt10.cpk";
/// The player table's path inside [`BASE_PACK`].
pub const PLAYER_FILE: &str = "pes14_win_dat/common/etc/pesdb/Player.bin";
/// Bytes per player record.
pub const PLAYER_RECORD: usize = 184;
const SHIRT_AT: usize = 0x5a;
const SHIRT_LEN: usize = 0x2e;
const NAME_AT: usize = 0x88;
const NAME_LEN: usize = 0x30;

fn text(raw: &[u8]) -> String {
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    String::from_utf8_lossy(&raw[..end]).trim().to_string()
}

/// Every player of a `Player.bin` as `(id, name)`; a record with id 0 or with
/// neither spelling is left out.
pub fn parse_player_names(table: &[u8]) -> Result<Vec<(i64, String)>, String> {
    if !table.len().is_multiple_of(PLAYER_RECORD) {
        return Err(format!(
            "the player table is {} bytes, not a whole number of {PLAYER_RECORD}-byte records",
            table.len()
        ));
    }
    Ok(table
        .as_chunks::<PLAYER_RECORD>()
        .0
        .iter()
        .filter_map(|r| {
            let id = u32::from_le_bytes(r[..4].try_into().expect("four bytes"));
            let full = text(&r[NAME_AT..NAME_AT + NAME_LEN]);
            let name = if full.is_empty() {
                text(&r[SHIRT_AT..SHIRT_AT + SHIRT_LEN])
            } else {
                full
            };
            (id != 0 && !name.is_empty()).then_some((i64::from(id), name))
        })
        .collect())
}

/// The player names of the install at `game_dir`.
pub fn names(game_dir: &Path) -> Result<Vec<(i64, String)>, GameDataError> {
    let path = game_dir.join(BASE_PACK);
    let format = |what: String| GameDataError::Format {
        path: path.clone(),
        what,
    };
    let cpk = Cpk::open(&path)?;
    let entry = cpk
        .find(PLAYER_FILE)
        .ok_or_else(|| format(format!("no {PLAYER_FILE}")))?;
    let table = crate::esys::unwrap(&cpk.read(entry)?).map_err(&format)?;
    let names = parse_player_names(&table).map_err(&format)?;
    // A retail install has about 10,000 players; a table far short of that is
    // not the player table.
    if names.len() < 1000 {
        return Err(format(format!(
            "{PLAYER_FILE} holds {} named players, not a retail install's",
            names.len()
        )));
    }
    Ok(names)
}

/// Every player of a `Player.bin` as `(id, rating)`, the rating being the one
/// PES 2014's own list prints ([`overall`]); a record with id 0 is left out.
pub fn parse_player_ratings(table: &[u8]) -> Result<Vec<(i64, i64)>, String> {
    if !table.len().is_multiple_of(PLAYER_RECORD) {
        return Err(format!(
            "the player table is {} bytes, not a whole number of {PLAYER_RECORD}-byte records",
            table.len()
        ));
    }
    Ok(table
        .as_chunks::<PLAYER_RECORD>()
        .0
        .iter()
        .filter_map(|r| {
            let id = u32::from_le_bytes(r[..4].try_into().expect("four bytes"));
            (id != 0).then(|| (i64::from(id), overall(r).expect("a whole record")))
        })
        .collect())
}

/// The player ratings of the install at `game_dir`.
pub fn ratings(game_dir: &Path) -> Result<Vec<(i64, i64)>, GameDataError> {
    let path = game_dir.join(BASE_PACK);
    let format = |what: String| GameDataError::Format {
        path: path.clone(),
        what,
    };
    let cpk = Cpk::open(&path)?;
    let entry = cpk
        .find(PLAYER_FILE)
        .ok_or_else(|| format(format!("no {PLAYER_FILE}")))?;
    let table = crate::esys::unwrap(&cpk.read(entry)?).map_err(&format)?;
    let ratings = parse_player_ratings(&table).map_err(&format)?;
    if ratings.len() < 1000 {
        return Err(format(format!(
            "{PLAYER_FILE} holds {} players, not a retail install's",
            ratings.len()
        )));
    }
    Ok(ratings)
}

/// The assignment table's path inside [`BASE_PACK`].
pub const ASSIGNMENT_FILE: &str = "pes14_win_dat/common/etc/pesdb/PlayerAssignment.bin";
/// The team table's path inside [`BASE_PACK`].
pub const TEAM_FILE: &str = "pes14_win_dat/common/etc/pesdb/Team.bin";
const ASSIGNMENT_RECORD: usize = 16;
const TEAM_RECORD: usize = 1332;

/// One place in a team's squad: `(team id, player id, shirt number)`, in the
/// squad order of the file.
pub type RosterRow = (i64, i64, i64);

/// Every team's squad from the three tables. An assignment whose player is
/// not in the player table or whose team is not in the team table is left out,
/// so a roster never names a player or team the game lacks.
pub fn parse_rosters(
    players: &[u8],
    assignments: &[u8],
    teams: &[u8],
) -> Result<Vec<RosterRow>, String> {
    let whole = |name: &str, table: &[u8], size: usize| {
        if table.len().is_multiple_of(size) {
            Ok(())
        } else {
            Err(format!(
                "{name} is {} bytes, not a whole number of {size}-byte records",
                table.len()
            ))
        }
    };
    whole("Player.bin", players, PLAYER_RECORD)?;
    whole("PlayerAssignment.bin", assignments, ASSIGNMENT_RECORD)?;
    whole("Team.bin", teams, TEAM_RECORD)?;
    let player_ids: std::collections::HashSet<u32> = players
        .as_chunks::<PLAYER_RECORD>()
        .0
        .iter()
        .map(|r| u32::from_le_bytes(r[..4].try_into().expect("four bytes")))
        .collect();
    let team_ids: std::collections::HashSet<u16> = teams
        .as_chunks::<TEAM_RECORD>()
        .0
        .iter()
        .map(|r| u16::from_le_bytes([r[4], r[5]]))
        .collect();
    Ok(assignments
        .as_chunks::<ASSIGNMENT_RECORD>()
        .0
        .iter()
        .filter_map(|r| {
            let player = u32::from_le_bytes(r[4..8].try_into().expect("four bytes"));
            let team = u16::from_le_bytes([r[8], r[9]]);
            (player_ids.contains(&player) && team_ids.contains(&team)).then_some((
                i64::from(team),
                i64::from(player),
                i64::from(r[11]),
            ))
        })
        .collect())
}

/// The squads of the install at `game_dir`.
pub fn rosters(game_dir: &Path) -> Result<Vec<RosterRow>, GameDataError> {
    let path = game_dir.join(BASE_PACK);
    let format = |what: String| GameDataError::Format {
        path: path.clone(),
        what,
    };
    let cpk = Cpk::open(&path)?;
    let read = |name: &str| -> Result<Vec<u8>, GameDataError> {
        let entry = cpk.find(name).ok_or_else(|| format(format!("no {name}")))?;
        crate::esys::unwrap(&cpk.read(entry)?).map_err(&format)
    };
    let rows = parse_rosters(
        &read(PLAYER_FILE)?,
        &read(ASSIGNMENT_FILE)?,
        &read(TEAM_FILE)?,
    )
    .map_err(&format)?;
    // A retail install assigns about 10,000 players.
    if rows.len() < 1000 {
        return Err(format(format!(
            "{ASSIGNMENT_FILE} gives {} players a team, not a retail install's",
            rows.len()
        )));
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {

    /// OBSERVED, one retail client: the Sign Player list's first page and the
    /// squad list printed these ratings for these players (shirt name,
    /// registered position, rating). Runs only when `PES2014_GAME_DIR` names an install.
    #[test]
    fn an_install_rates_the_players_the_clients_list_printed() {
        let Ok(dir) = std::env::var("PES2014_GAME_DIR") else {
            eprintln!("skipped: PES2014_GAME_DIR is not set");
            return;
        };
        let cpk = Cpk::open(&Path::new(&dir).join(BASE_PACK)).expect("the pack");
        let entry = cpk.find(PLAYER_FILE).expect("the table");
        let table = crate::esys::unwrap(&cpk.read(entry).expect("read")).expect("plain");
        let seen = [
            ("DUFF", 7, 84),
            ("CARROLL", 0, 81),
            ("GIGGS", 5, 88),
            ("BELLAMY", 11, 81),
            ("BARRY", 4, 87),
            ("FERDINAND", 1, 87),
            ("GERRARD", 5, 86),
            ("SIMAO", 6, 83),
            ("CASILLAS", 0, 95),
            ("PUYOL", 1, 90),
            ("XAVI", 5, 97),
            // The Master League default squad, from the squad list.
            ("IVYGHASEK", 0, 68),
            ("LEISSENTHAR", 0, 68),
            ("IOLECHIA", 0, 67),
            ("STRAMBERG", 1, 72),
            ("JACOMORAC", 1, 69),
            ("EL MOUGHAOUET", 1, 66),
            ("HUDALESKI", 1, 67),
            ("MACOVSHIRE", 2, 69),
            ("PACCINI", 3, 73),
            ("VOLEIMANN", 4, 74),
            ("COYNBOROUGH", 4, 65),
            ("HOULEIGEU", 6, 72),
            ("VAN BORAAD", 7, 71),
            ("GELLAZCA", 8, 77),
            ("MINANDINHO", 12, 73),
        ];
        for (shirt, position, rating) in seen {
            let got: Vec<i64> = table
                .as_chunks::<PLAYER_RECORD>()
                .0
                .iter()
                .filter(|r| {
                    text(&r[SHIRT_AT..SHIRT_AT + SHIRT_LEN]) == shirt
                        && registered_position(&r[..]) == position
                })
                .map(|r| overall(r).unwrap())
                .collect();
            assert!(
                got.contains(&rating),
                "{shirt}: {got:?}, the client printed {rating}"
            );
        }
    }
    use super::*;

    fn assignment(player: u32, team: u16, number: u8) -> Vec<u8> {
        let mut r = vec![0u8; ASSIGNMENT_RECORD];
        r[4..8].copy_from_slice(&player.to_le_bytes());
        r[8..10].copy_from_slice(&team.to_le_bytes());
        r[11] = number;
        r
    }

    fn team(id: u16) -> Vec<u8> {
        let mut r = vec![0u8; TEAM_RECORD];
        r[4..6].copy_from_slice(&id.to_le_bytes());
        r
    }

    #[test]
    fn rosters_keep_file_order_and_drop_what_the_tables_do_not_hold() {
        let mut players = record(7, "A", "ALPHA");
        players.extend(record(8, "B", "BETA"));
        players.extend(record(9, "C", "GAMMA"));
        let mut rows = assignment(8, 140, 22);
        rows.extend(assignment(7, 140, 2));
        rows.extend(assignment(99, 140, 3));
        rows.extend(assignment(9, 555, 4));
        rows.extend(assignment(9, 1207, 5));
        let mut teams = team(140);
        teams.extend(team(1207));
        assert_eq!(
            parse_rosters(&players, &rows, &teams).unwrap(),
            [(140, 8, 22), (140, 7, 2), (1207, 9, 5)]
        );
        assert!(parse_rosters(&players, &rows[..17], &teams).is_err());
        assert!(parse_rosters(&players[..5], &rows, &teams).is_err());
        assert!(parse_rosters(&players, &rows, &teams[..5]).is_err());
    }

    #[test]
    fn a_pack_without_a_full_database_is_refused() {
        let players = record(7, "A", "ALPHA");
        let dir = std::env::temp_dir().join(format!("pes2014-rosters-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Data")).unwrap();
        let pack = crate::cpk::fixture::cpk(&[
            (PLAYER_FILE, &players),
            (ASSIGNMENT_FILE, &assignment(7, 140, 1)),
            (TEAM_FILE, &team(140)),
        ]);
        std::fs::write(dir.join(BASE_PACK), pack).unwrap();
        assert!(rosters(&dir)
            .unwrap_err()
            .to_string()
            .contains("not a retail"));
        let other = crate::cpk::fixture::cpk(&[(PLAYER_FILE, &players)]);
        std::fs::write(dir.join(BASE_PACK), other).unwrap();
        assert!(rosters(&dir).unwrap_err().to_string().contains("no pes14"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn record(id: u32, shirt: &str, full: &str) -> Vec<u8> {
        let mut r = vec![0u8; PLAYER_RECORD];
        r[..4].copy_from_slice(&id.to_le_bytes());
        r[SHIRT_AT..SHIRT_AT + shirt.len()].copy_from_slice(shirt.as_bytes());
        r[NAME_AT..NAME_AT + full.len()].copy_from_slice(full.as_bytes());
        r
    }

    #[test]
    fn the_full_name_wins_and_the_shirt_name_stands_in_for_a_missing_one() {
        let mut table = record(0, "DUMMY", "DUMMY");
        table.extend(record(7, "KEANE", "ROBBIE KEANE"));
        table.extend(record(8, "DUFF", ""));
        table.extend(record(9, "", ""));
        table.extend(record(10, "IBRA", "IBRAHIMOVI\u{106}"));
        assert_eq!(
            parse_player_names(&table).unwrap(),
            [
                (7, "ROBBIE KEANE".to_string()),
                (8, "DUFF".to_string()),
                (10, "IBRAHIMOVI\u{106}".to_string())
            ]
        );
        assert!(parse_player_names(&table[..PLAYER_RECORD + 1]).is_err());
    }

    #[test]
    fn a_pack_with_the_table_reads_and_a_short_table_or_missing_file_is_refused() {
        let mut table = Vec::new();
        for id in 1..1200u32 {
            table.extend(record(id, "NAME", "FULL NAME"));
        }
        let dir = std::env::temp_dir().join(format!("pes2014-names-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Data")).unwrap();
        let pack = crate::cpk::fixture::cpk(&[(PLAYER_FILE, &table)]);
        std::fs::write(dir.join(BASE_PACK), pack).unwrap();
        assert_eq!(names(&dir).unwrap().len(), 1199);

        let short = crate::cpk::fixture::cpk(&[(PLAYER_FILE, &table[..PLAYER_RECORD * 3])]);
        std::fs::write(dir.join(BASE_PACK), short).unwrap();
        assert!(names(&dir)
            .unwrap_err()
            .to_string()
            .contains("not a retail"));
        let other = crate::cpk::fixture::cpk(&[("elsewhere.bin", &table)]);
        std::fs::write(dir.join(BASE_PACK), other).unwrap();
        assert!(names(&dir).unwrap_err().to_string().contains("no pes14"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Reads the install `PES2014_GAME_DIR` names; skips cleanly without one.
    #[test]
    fn a_retail_install_reads_whole_when_present() {
        let Some(dir) = std::env::var_os("PES2014_GAME_DIR").map(std::path::PathBuf::from) else {
            eprintln!("skipped: PES2014_GAME_DIR is not set");
            return;
        };
        let names: std::collections::HashSet<i64> = super::names(&dir)
            .expect("names")
            .into_iter()
            .map(|n| n.0)
            .collect();
        let rows = rosters(&dir).expect("rosters");
        assert!(rows.iter().all(|r| names.contains(&r.1)));
        let default: Vec<_> = rows.iter().filter(|r| r.0 == 140).collect();
        assert_eq!(default.len(), 28);
    }
}
