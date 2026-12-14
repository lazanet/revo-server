//! PES 2011's player ratings, read from the operator's own install.
//!
//! Nothing from the game is shipped with this server: a deployment names its
//! PES 2011 directory (`[pes2011] game_dir`) and this reads one entry of one
//! archive out of it at start-up.
//!
//! READ by inspection of a retail install (`img/dt04.img`, AFS entry 0x19):
//! the entry is an ESYS blob holding a container of two tables (the layout
//! `crate::pes2013::container_tables` reads). Table 0 is the player table:
//! 7,286 records of 0xe4 bytes, the u32 player id first and the Latin name at
//! +0x32 (zero padded). Table 1 is the 350 team rosters.
//!
//! READ in the record, from known players' bytes: 26 ability bytes at +0x7c,
//! each a value in the low seven bits (bit 7 is a flag). Index 23 is the
//! goalkeeping skill, a constant 50 for every outfield player and 60 or more
//! for a goalkeeper; indices 24 and 25 are not ability scores (one reads 107).
//! No byte or bit field of the record holds the rating itself, checked
//! against 13 players whose PES 2012 ratings were on screen.
//!
//! READ in the executable: the client's own rating is a function of the
//! registered position and the ability fields (0xc7f1f0, reached from the
//! caller at 0x67e250); `overall::overall` carries it, with the addresses and
//! how it was checked. A record whose registered position the client's table
//! does not cover (above 12) has no such rating, and [`estimated_overall`]
//! stands in for it: CHOSEN, not read, for a goalkeeper the goalkeeping skill
//! less 3 and for an outfield player a scaled mean of the nine best of
//! ability indices 0 to 22 (anchored on 13 PES 2012 players' mean of 66), so
//! it is right in order of magnitude only.

mod overall;

use std::path::Path;

use crate::GameDataError;

/// The archive the player table is in, relative to the install.
pub const DATABASE_IMG: &str = "img/dt04.img";
/// The entry of [`DATABASE_IMG`] that holds the player and roster tables.
pub const PLAYER_ENTRY: usize = 0x19;
/// Bytes per player record.
pub const RECORD: usize = 0xe4;
/// Where the 26 ability bytes start in a record.
const ABILITY_AT: usize = 0x7c;
/// Index of the goalkeeping skill among the ability bytes.
const GK_SKILL: usize = 23;
/// Abilities that count toward an outfield rating (indices 0 to 22).
const OUTFIELD_ABILITIES: usize = 23;
/// A goalkeeper has at least this goalkeeping skill (INFERRED from the 50
/// every outfield player holds against 70 to 76 for six goalkeepers).
const GK_MIN: u8 = 60;
/// The best abilities averaged for an outfield player. CHOSEN.
const TOP_N: usize = 9;

/// One player: the id the client looks up and its rating.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerRating {
    pub id: i64,
    pub overall: i64,
}

/// The rating of one player record: the client's own where its position has
/// one, [`estimated_overall`] otherwise.
pub fn overall(record: &[u8]) -> i64 {
    let block = record
        .get(overall::BLOCK_AT..overall::BLOCK_AT + overall::BLOCK_LEN)
        .and_then(|b| <&[u8; overall::BLOCK_LEN]>::try_from(b).ok());
    if let Some(rating) = block.and_then(overall::overall) {
        return rating;
    }
    let abilities: [u8; 26] = record
        .get(ABILITY_AT..ABILITY_AT + 26)
        .and_then(|a| a.try_into().ok())
        .unwrap_or([0; 26]);
    estimated_overall(&abilities)
}

/// The fallback rating of one record's ability bytes (see the module note).
pub fn estimated_overall(abilities: &[u8; 26]) -> i64 {
    let a: Vec<i64> = abilities.iter().map(|b| i64::from(b & 0x7f)).collect();
    if abilities[GK_SKILL] & 0x7f >= GK_MIN {
        return (a[GK_SKILL] - 3).clamp(40, 99);
    }
    let mut outfield = a[..OUTFIELD_ABILITIES].to_vec();
    outfield.sort_unstable_by(|x, y| y.cmp(x));
    let top = outfield[..TOP_N].iter().sum::<i64>() as f64 / TOP_N as f64;
    // CHOSEN: 75.5 is the top-nine mean of the 13 PES 2012 players whose
    // rating averaged 66; the slope 1.3 puts a top-nine mean of 93 at 89.
    (66.0 + 1.3 * (top - 75.5)).round().clamp(40.0, 99.0) as i64
}

/// Every player of a player table (table 0 of the entry). A record with id 0
/// (the placeholder) is left out.
pub fn parse_players(table: &[u8]) -> Result<Vec<PlayerRating>, String> {
    if !table.len().is_multiple_of(RECORD) {
        return Err(format!(
            "the player table is {} bytes, not a whole number of {RECORD}-byte records",
            table.len()
        ));
    }
    Ok(table
        .as_chunks::<RECORD>()
        .0
        .iter()
        .filter_map(|r| {
            let id = u32::from_le_bytes(r[..4].try_into().expect("four bytes"));
            (id != 0).then(|| PlayerRating {
                id: i64::from(id),
                overall: overall(r),
            })
        })
        .collect())
}

/// The player names of the install at `game_dir` (Latin, at +0x32 of a record).
pub fn names(game_dir: &Path) -> Result<Vec<(i64, String)>, GameDataError> {
    crate::pes2013::player_names(game_dir, PLAYER_ENTRY)
}

/// The player ratings of the install at `game_dir`.
pub fn players(game_dir: &Path) -> Result<Vec<PlayerRating>, GameDataError> {
    let path = game_dir.join(DATABASE_IMG);
    let format = |what: String| GameDataError::Format {
        path: path.clone(),
        what,
    };
    let blob = crate::pes2013::afs_entry(&path, PLAYER_ENTRY)?;
    let container =
        crate::esys::unwrap(&blob).map_err(|e| format(format!("entry {PLAYER_ENTRY}: {e}")))?;
    let tables = crate::pes2013::container_tables(&container)
        .map_err(|e| format(format!("entry {PLAYER_ENTRY}: {e}")))?;
    let table = tables
        .first()
        .ok_or_else(|| format(format!("entry {PLAYER_ENTRY} has no tables")))?;
    let players = parse_players(table).map_err(|e| format(format!("entry {PLAYER_ENTRY}: {e}")))?;
    // The retail install has 7,285 players; a table far short of that is not
    // the player table.
    if players.len() < 1000 {
        return Err(format(format!(
            "entry {PLAYER_ENTRY} holds {} players, not a retail install's",
            players.len()
        )));
    }
    Ok(players)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: u32, abilities: [u8; 26]) -> Vec<u8> {
        let mut r = vec![0u8; RECORD];
        r[..4].copy_from_slice(&id.to_le_bytes());
        r[ABILITY_AT..ABILITY_AT + 26].copy_from_slice(&abilities);
        r
    }

    #[test]
    fn the_estimate_rates_a_goalkeeper_from_the_goalkeeping_skill() {
        let mut a = [40u8; 26];
        a[GK_SKILL] = 76;
        assert_eq!(estimated_overall(&a), 73);
    }

    #[test]
    fn the_estimate_rates_an_outfield_player_from_the_best_abilities() {
        let mut a = [50u8; 26];
        for v in a.iter_mut().take(9) {
            *v = 0x80 | 90;
        }
        // Top nine average 90: 66 + 1.3 * 14.5 = 84.85.
        assert_eq!(estimated_overall(&a), 85);
        assert_eq!(estimated_overall(&[10u8; 26]), 40);
    }

    #[test]
    fn a_record_with_a_position_the_client_does_not_map_falls_back_to_the_estimate() {
        let mut r = record(5, [90; 26]);
        r[0x79] = 13 << 4;
        assert_eq!(overall(&r), estimated_overall(&[90; 26]));
        r[0x79] = 9 << 4;
        assert_ne!(overall(&r), estimated_overall(&[90; 26]));
    }

    #[test]
    fn records_parse_by_id_and_the_placeholder_is_dropped() {
        let mut table = record(0, [0; 26]);
        table.extend(record(9, [60; 26]));
        table.extend(record(7511, [80; 26]));
        let got = parse_players(&table).unwrap();
        assert_eq!(got.iter().map(|p| p.id).collect::<Vec<_>>(), [9, 7511]);
        assert!(got[1].overall > got[0].overall);
        assert!(parse_players(&table[..RECORD + 1]).is_err());
    }

    #[test]
    fn an_install_reads_through_the_archive_and_esys_layers() {
        let mut table = record(1, [70; 26]);
        for id in 2..1200u32 {
            table.extend(record(id, [65; 26]));
        }
        // A container whose only table is the player table, 20 bytes in.
        let mut c = Vec::new();
        c.extend(1u32.to_le_bytes());
        c.extend(8u32.to_le_bytes());
        c.extend(20u32.to_le_bytes());
        c.extend((table.len() as u32).to_le_bytes());
        c.extend(0xffff_fff0u32.to_le_bytes());
        c.extend(&table);
        let mut entries = vec![Vec::new(); PLAYER_ENTRY + 1];
        entries[PLAYER_ENTRY] = crate::esys::wrap(&c);
        let dir = std::env::temp_dir().join(format!("pes2011-players-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("img")).unwrap();
        std::fs::write(
            dir.join(DATABASE_IMG),
            crate::pes2013::fixture::afs(&entries),
        )
        .unwrap();
        let got = players(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got.len(), 1199);
        assert_eq!(got[0].id, 1);
        assert!(got[0].overall > got[1].overall);
    }
}
