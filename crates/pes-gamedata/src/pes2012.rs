//! PES 2012's player ratings, read from the operator's own install.
//!
//! Nothing from the game is shipped with this server: a deployment names its
//! PES 2012 directory (`[pes2012] game_dir`) and this reads one entry of one
//! archive out of it at start-up.
//!
//! READ by inspection of a retail install (`img/dt04.img`, AFS entry 0x1a):
//! the entry is an ESYS blob holding a container whose table 0 is the player
//! table, 0xe4-byte records with the u32 player id first (the layout PES
//! 2011's entry 0x19 has, and the one the client's database lookup binary
//! searches, 0x119b640). The rating is a function of the 44 bytes at +0x78 of
//! the record and nothing else; [`overall`] carries the client's own function
//! (`overall::overall`, with the addresses). The client rates a Sign Player
//! row from its own database, so the server never sends a rating there, but
//! its market replies carry an `overall` and its prices follow the rating.

mod overall;

use std::path::Path;

use crate::GameDataError;

/// The archive the player table is in, relative to the install.
pub const DATABASE_IMG: &str = "img/dt04.img";
/// The entry of [`DATABASE_IMG`] that holds the player table.
pub const PLAYER_ENTRY: usize = 0x1a;
/// Bytes per player record.
pub const RECORD: usize = 0xe4;

/// One player: the id the client looks up and its rating.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerRating {
    pub id: i64,
    pub overall: i64,
}

fn block_of(record: &[u8; RECORD]) -> &[u8; overall::BLOCK_LEN] {
    record[overall::BLOCK_AT..overall::BLOCK_AT + overall::BLOCK_LEN]
        .try_into()
        .expect("the block lies inside the record")
}

/// The rating of one player record.
pub fn overall(record: &[u8; RECORD]) -> i64 {
    overall::overall(block_of(record))
}

/// The rating PES 2013's client shows for a record of the same layout: the
/// same function but for the goalkeeper's block.
pub fn overall_2013(record: &[u8; RECORD]) -> i64 {
    overall::overall_2013(block_of(record))
}

/// Every player of a player table (table 0 of the entry). A record with id 0
/// (the placeholder) is left out.
pub fn parse_players(table: &[u8]) -> Result<Vec<PlayerRating>, String> {
    parse_players_with(table, overall)
}

/// [`parse_players`] with the rating function of another title of the family.
pub fn parse_players_with(
    table: &[u8],
    rate: fn(&[u8; RECORD]) -> i64,
) -> Result<Vec<PlayerRating>, String> {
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
                overall: rate(r),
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
    players_with(game_dir, overall)
}

/// [`players`] with the rating function of another title of the family; PES
/// 2013's install has the same archive, entry and record layout
/// (`crate::pes2013::players`).
pub fn players_with(
    game_dir: &Path,
    rate: fn(&[u8; RECORD]) -> i64,
) -> Result<Vec<PlayerRating>, GameDataError> {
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
    let players = parse_players_with(table, rate)
        .map_err(|e| format(format!("entry {PLAYER_ENTRY}: {e}")))?;
    // The retail install has 7,307 players; a table far short of that is not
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

    fn record(id: u32, position: u8) -> Vec<u8> {
        let mut r = vec![0u8; RECORD];
        r[..4].copy_from_slice(&id.to_le_bytes());
        // Registered position: bits 12 to 15 of the block's first word.
        r[overall::BLOCK_AT + 1] = position << 4;
        r
    }

    #[test]
    fn records_parse_by_id_and_the_placeholder_is_dropped() {
        let mut table = record(0, 0);
        table.extend(record(9, 0));
        table.extend(record(7511, 14));
        let got = parse_players(&table).unwrap();
        assert_eq!(got.iter().map(|p| p.id).collect::<Vec<_>>(), [9, 7511]);
        assert_eq!((got[0].overall, got[1].overall), (10, 1));
        assert!(parse_players(&table[..RECORD + 1]).is_err());
    }

    #[test]
    fn an_install_reads_through_the_archive_and_esys_layers() {
        let mut table = record(1, 0);
        for id in 2..1200u32 {
            table.extend(record(id, 1));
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
        let dir = std::env::temp_dir().join(format!("pes2012-players-{}", std::process::id()));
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
        assert_eq!((got[0].overall, got[1].overall), (10, 5));
    }

    /// Dumps `id TAB position TAB block hex TAB rating` for every player of
    /// the install named by `PES2012_DIR` into the file named by
    /// `PES2012_DUMP`, so the ratings can be compared with the executable's
    /// own function run in an emulator. Skipped without both.
    #[test]
    fn dump_an_install_for_comparison_with_the_client() {
        let (Some(dir), Some(out)) = (
            std::env::var_os("PES2012_DIR"),
            std::env::var_os("PES2012_DUMP"),
        ) else {
            return;
        };
        let path = Path::new(&dir).join(DATABASE_IMG);
        let blob = crate::pes2013::afs_entry(&path, PLAYER_ENTRY).unwrap();
        let container = crate::esys::unwrap(&blob).unwrap();
        let tables = crate::pes2013::container_tables(&container).unwrap();
        let mut text = String::new();
        for r in tables[0].as_chunks::<RECORD>().0 {
            let id = u32::from_le_bytes(r[..4].try_into().unwrap());
            if id == 0 {
                continue;
            }
            let block = &r[overall::BLOCK_AT..overall::BLOCK_AT + overall::BLOCK_LEN];
            let hex: String = block.iter().map(|b| format!("{b:02x}")).collect();
            text.push_str(&format!("{id}\t{hex}\t{}\n", overall(r)));
        }
        std::fs::write(out, text).unwrap();
    }
}
