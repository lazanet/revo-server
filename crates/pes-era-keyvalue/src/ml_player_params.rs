//! The Master League player parameter file of PES 2012 and PES 2013: the
//! catalog the Transfer Market's "Sign Player" screen lists.
//!
//! # How the client uses it (READ, PES 2012 dump, 2026-10-20)
//!
//! The market scene's download task (state machine `0x65d300`, constructor
//! `0x65da30`) runs three steps:
//!
//! 1. It sends `CMD_GET_ML_PLAYERPARAMSIZE {pid}` over the lobby connection and
//!    reads `file_size` and `uncompressed_file_size` from the reply (`0x65d090`;
//!    the reply must carry `result="NOERR"`). A `file_size` of 0 ends the task
//!    with no list: the screen then says "No players meet the search
//!    conditions" and sends no search command at all (OBSERVED, retail client).
//! 2. It downloads `file_size` bytes over HTTP from the url the url list
//!    offers for kind `ML_MARKET_PLAYER_PARAM` (enumerator 0x21 in PES 2012's
//!    table), into a buffer of exactly that size, with a 20 second limit.
//! 3. When the download completes (`0x65d710`): if the two sizes differ and the
//!    uncompressed one is not 0, the body is a zlib stream (`inflateInit` of
//!    zlib 1.2.3, `inflate` with `Z_FINISH`) inflated into a buffer of twice the
//!    larger size; otherwise the body is used as it is. The text is then split
//!    at `\n` with `strchr`, so it stops at the first NUL, and the remainder
//!    after the last newline is parsed too.
//!
//! One line is one player (`0x65d530`): seven decimal integers, each followed by
//! one separator character the reader discards (this module writes a comma):
//!
//! | # | field | stored as | meaning |
//! | - | ----- | --------- | ------- |
//! | 1 | `gameplayer_id` | u32 | the player id in the client's own database |
//! | 2 | `market_price` | i32 | list price |
//! | 3 | trade stop end | i32 | read into the list entry's slot for `trade_stop_date + trade_stop_term * 60` |
//! | 4 | `condition_rhythm` | u16 | |
//! | 5 | tradable | bool | nonzero kept as true |
//! | 6 | `owner_num` | i32 | |
//! | 7 | `contract_price` | i32 | the last field; a line without it is dropped (the reader starts it at -1 and refuses -1) |
//!
//! A line whose first field is 0 is dropped too. The field-to-meaning mapping
//! comes from where each one lands in the search entry the market screen
//! builds from a record (`0x65f710`) next to the entry it builds from a
//! `CMD_SEARCH_ML` reply (`0x6ab090`, `0x65f630`): record price slot = the
//! reply's `market_price`, and so on. Fields 3 and 5 are INFERRED from that
//! comparison alone (their values stay at "no stop" and "tradable" here).
//!
//! Nothing else about a player is in the file. After the download a worker
//! thread ("PREPARE MLO PLAYER SEARCH", `0x6b3760`) looks every id up in the
//! client's own player database (overall rating, position, name, age) and finds
//! its club by walking the rosters, so the client's own data decides what each
//! row shows.
//!
//! The lookup (`0x4314d0`, the manager's virtual slot +0x10, same logic as
//! `0x119c7b0`) is, in order: id 0 gives the placeholder record; bit 20 set
//! gives edit-player slot `(id & ~bit20) + 12000`; bit 24 set gives the
//! placeholder; otherwise a binary search by id (`0x119b640`) of the base
//! database, 0xe4-byte records with the id first (dt04.img entry 0x1a, 7307
//! players plus the placeholder), and the placeholder when it is not found.
//! The list builder (`0x65f710`) skips an entry whose record starts with id 0,
//! so the placeholder never becomes a row. The rows are sorted by the record's
//! Latin name (`0x6b4170` compares the string `0x6b3760` takes from record
//! +0x32), so an entry with an empty name sorts to the top.
//!
//! # What this server sends
//!
//! CHOSEN: every player id of the base database that the title's rosters name
//! (`corpus/pes2012/reference/rosters.tsv`, ids only, facts about the client's
//! database; `player-db-ids.txt` lists the database), each at the market's one
//! price. Edit-slot ids (bit 20) are left out: the edit-team rosters name 160
//! of them, they resolve to the player's own edit slots, which hold no name and
//! therefore sort to the top of the list as blank rows (OBSERVED: blank rows
//! and a placeholder info pane on a retail client; the link to these ids is
//! INFERRED from the sort and the lookup above). The values are the ones
//! `crate::pes2013_ml` answers everywhere else ([`PRICE`], [`CONTRACT_PRICE`],
//! [`CONDITION_RHYTHM`], [`OWNER_NUM`]), so a price in the list is the price a
//! purchase charges. The price follows each player's rating when `[pes2012]
//! game_dir` names an install (`crate::pes2012_ratings`) and is [`PRICE`] for
//! every player otherwise.
//!
//! PES 2011's client has no such command (its image has no `PLAYERPARAM`
//! string) and its market lists come from `CMD_SEARCH_ML`.
//!
//! # PES 2014 (READ from a dump of the running client, 2026-10-30)
//!
//! A different file and a different reader. The Sign Player scene's script
//! process (`Online/MLO/Command/CmdGetMlPlayerParamSize`, class
//! `onlinemode::TaskReadMlPlayerList`, state machine `0x182ce00`) runs
//! `CMD_GET_ML_PLAYERPARAMSIZE` (HTTP, url kind `ML_MARKET_PLAYER_PARAM_SIZE`),
//! reads `file_size` into the task and `uncompressed_file_size` after it
//! (`0xa91b00`, reply fields at +0x144 and +0x148), and ends the task in
//! error when either is 0. It then allocates a download buffer and an output
//! buffer of twice each size, downloads the url of kind
//! `ML_MARKET_PLAYER_PARAM` into the first and always runs zlib `uncompress`
//! (`0x185e120`) into the second: there is no "sizes equal, use as text"
//! branch, so the body is always a zlib stream. The inflated text goes to the
//! list builder (`0xa35a90`), which splits it at `\n` into lines and each line
//! at `,` (a field may be quoted) into exactly six fields (`0xa3a430`, rows
//! are read at a stride of six strings), and reads each field with `>>`
//! into an unsigned integer: field 0 is the player id, fields 1 to 4 are
//! alternatives for one value stored beside the id (field 2, 3, 4 or 1 when
//! the club's league number is 0, 1, 2 or higher), field 5 is read and not
//! kept. A blank line ends the text. Names, ratings and clubs come from the
//! client's own player database by id, as in PES 2012 and PES 2013.
//!
//! What this server sends for PES 2014: only with `[pes2014] game_dir` set,
//! because ids outside the client's own table show as blank rows; every
//! player id the install's team assignments name, `id,P,P,P,P,P` with `P` the
//! player's cost (`crate::pes2014_ratings`: CHOSEN, a curve over PES 2014's own
//! rating). The kept column is the club's league's, READ and OBSERVED. The
//! reader keeps field 2, 3 or 4 for league index 0, 1 or 2 and field 1 for any
//! other, and a run that wrote the columns as P+1 to P+5 showed P+2 for a club
//! in `LEAGUE_A` (the client's Association League), P+3 in `LEAGUE_B` (Lega
//! Catenaccio), P+4 in `LEAGUE_C` (Continental League) and P+1 in
//! `LEAGUE_PREMIERE` (Galactico League). The client's own text says why there
//! is one column per league: "All leagues are subject to their own rules
//! regarding player costs", and each league lowers the cost of one kind of
//! player (Association League: physical and quick players; Lega Catenaccio:
//! defensive players; Continental League: technical players and good
//! passers) and has a wage cap, which the Galactico League lacks. CHOSEN: the
//! four columns are the same number, because this server runs one market and
//! has no player kinds to discount; the per-league discounts are OPEN. The
//! number is the cost the list entry carries at +0x80 (kind 10 of the client's
//! search conditions reads it, 0xa28160 and neighbours) and is what the dialog
//! adds to the club's total costs.
//!
//! # PES 2013 (READ from a dump of the running client, 2026-10-20)
//!
//! The same file with the same reader. Two differences in how it is reached,
//! and both are in `docs/pes2013-ml-player-params.md` with their addresses:
//! the size comes over HTTP, as `CMD_GET_ML_PLAYERPARAMSIZE` is a
//! `CMD_COMMON_HTTP` command there (urltype `ML_MARKET_PLAYER_PARAM_SIZE`,
//! enumerator 0x20), and the file's url kind is `ML_MARKET_PLAYER_PARAM`
//! (enumerator 0x1f). The ids are the 7939 of its base database
//! (`corpus/pes2013/reference/player-db-ids.txt`), priced like PES 2012's:
//! at [`crate::pes2013_ml::PRICE`] without `[pes2013] game_dir` and by each
//! player's rating (`crate::pes2013_ratings`, the client's own function read
//! from a dump and run in an emulator) with it, because the price in the list
//! is what its market charges.

use std::io::Write;
use std::sync::OnceLock;

use pes_proto::Title;

use crate::pes2013_ml::CONTRACT_PRICE;

/// Where the file is served. Advertised as `ML_MARKET_PLAYER_PARAM`.
pub const PATH_2012: &str = "/pes2012/ml/playerparam";
/// Where PES 2013's copy is served. Advertised as `ML_MARKET_PLAYER_PARAM`.
pub const PATH_2013: &str = "/pes2013/ml/playerparam";
/// Where PES 2014's copy is served. Advertised as `ML_MARKET_PLAYER_PARAM`.
pub const PATH_2014: &str = "/pes2014/ml/playerparam";

/// `condition_rhythm` of every listed player; the value the squad and
/// checklist replies carry (CHOSEN).
pub const CONDITION_RHYTHM: i64 = 2;
/// `owner_num` of every listed player (CHOSEN).
pub const OWNER_NUM: i64 = 1;

/// One line of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record {
    pub gameplayer_id: i64,
    pub market_price: i64,
    pub trade_stop_end: i64,
    pub condition_rhythm: u16,
    pub tradable: bool,
    pub owner_num: i64,
    pub contract_price: i64,
}

impl Record {
    fn for_player(title: Title, gameplayer_id: i64) -> Self {
        Self {
            gameplayer_id,
            market_price: crate::pes2013_ml::price_for_title(title, gameplayer_id),
            trade_stop_end: 0,
            condition_rhythm: CONDITION_RHYTHM as u16,
            tradable: true,
            owner_num: OWNER_NUM,
            contract_price: CONTRACT_PRICE,
        }
    }

    /// PES 2014's line: the id and five numbers (READ, see the module docs).
    fn line_2014(&self) -> String {
        let p = self.market_price;
        format!("{},{p},{p},{p},{p},{p}\n", self.gameplayer_id)
    }

    fn line(&self) -> String {
        format!(
            "{},{},{},{},{},{},{}\n",
            self.gameplayer_id,
            self.market_price,
            self.trade_stop_end,
            self.condition_rhythm,
            u8::from(self.tradable),
            self.owner_num,
            self.contract_price
        )
    }
}

/// The records served for `title`: `None` for a title without the file.
pub fn records(title: Title) -> Option<Vec<Record>> {
    match title {
        Title::Pes2012 | Title::Pes2013 => Some(
            crate::pes2013_ml::all_player_ids(title)
                .into_iter()
                .map(|id| Record::for_player(title, id))
                .collect(),
        ),
        Title::Pes2014 if crate::pes2013_ml::pes2014_rosters_are_own() => Some(
            crate::pes2013_ml::all_player_ids(title)
                .into_iter()
                .map(|id| Record::for_player(title, id))
                .collect(),
        ),
        _ => None,
    }
}

/// The uncompressed file of PES 2014: the lines and nothing after the last
/// newline (the client builds a C string from the inflated bytes).
pub fn text_2014(records: &[Record]) -> Vec<u8> {
    records
        .iter()
        .flat_map(|r| r.line_2014().into_bytes())
        .collect()
}

/// A parsed PES 2014 file, the way its list builder takes it: lines at `\n`,
/// six fields at `,`, the id first. The test's side of the round trip.
pub fn parse_2014(text: &[u8]) -> Vec<(i64, [i64; 5])> {
    let mut out = Vec::new();
    for line in String::from_utf8_lossy(text).split('\n') {
        if line.is_empty() {
            break;
        }
        let fields: Vec<&str> = line.split(',').collect();
        if fields.len() != 6 {
            continue;
        }
        let n = |k: usize| fields[k].trim().parse::<i64>().unwrap_or(0);
        out.push((n(0), [n(1), n(2), n(3), n(4), n(5)]));
    }
    out
}

/// The uncompressed file: the lines, then one NUL, because the client's buffer
/// is not cleared and its line splitter reads until a NUL.
pub fn text(records: &[Record]) -> Vec<u8> {
    let mut out: Vec<u8> = records.iter().flat_map(|r| r.line().into_bytes()).collect();
    out.push(0);
    out
}

/// A parsed file, the way the client's reader (`0x65d530`) takes it. This is
/// the test's side of the round trip and the only parser of the format here.
pub fn parse(text: &[u8]) -> Vec<Record> {
    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
    String::from_utf8_lossy(&text[..end])
        .split('\n')
        .filter_map(parse_line)
        .collect()
}

fn parse_line(line: &str) -> Option<Record> {
    // `istream >> int` skips whitespace, takes an optional sign and digits;
    // `istream >> char` skips whitespace and takes one character.
    let mut rest = line;
    let mut fields = [0i64; 7];
    for (i, slot) in fields.iter_mut().enumerate() {
        rest = rest.trim_start();
        let digits = rest
            .char_indices()
            .take_while(|&(k, c)| c.is_ascii_digit() || (k == 0 && (c == '-' || c == '+')))
            .count();
        *slot = rest.get(..digits)?.parse().ok()?;
        rest = &rest[digits..];
        if i < 6 {
            let mut chars = rest.trim_start().chars();
            chars.next()?;
            rest = chars.as_str();
        }
    }
    let [id, price, stop, rhythm, tradable, owners, contract] = fields;
    (id != 0 && contract != -1).then_some(Record {
        gameplayer_id: id,
        market_price: price,
        trade_stop_end: stop,
        condition_rhythm: rhythm as u16,
        tradable: tradable != 0,
        owner_num: owners,
        contract_price: contract,
    })
}

/// The body of the download and the size the lobby reply announces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamFile {
    /// The zlib stream the client downloads.
    pub body: Vec<u8>,
    /// The size of what it inflates to.
    pub uncompressed: usize,
}

impl ParamFile {
    /// `file_size` of `CMD_GET_ML_PLAYERPARAMSIZE`'s reply.
    pub fn file_size(&self) -> usize {
        self.body.len()
    }
}

/// The file of `title`, built once.
pub fn file(title: Title) -> Option<&'static ParamFile> {
    static PES2012: OnceLock<Option<ParamFile>> = OnceLock::new();
    static PES2013: OnceLock<Option<ParamFile>> = OnceLock::new();
    static PES2014: OnceLock<Option<ParamFile>> = OnceLock::new();
    let cell = match title {
        Title::Pes2012 => &PES2012,
        Title::Pes2013 => &PES2013,
        // Not cached while the install is unread: the rosters are set once at
        // start-up and a miss before that must not stick.
        Title::Pes2014 if crate::pes2013_ml::pes2014_rosters_are_own() => &PES2014,
        _ => return None,
    };
    cell.get_or_init(|| {
        let records = records(title)?;
        let text = if title == Title::Pes2014 {
            text_2014(&records)
        } else {
            text(&records)
        };
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&text).ok()?;
        Some(ParamFile {
            uncompressed: text.len(),
            body: z.finish().ok()?,
        })
    })
    .as_ref()
}

/// The download for an HTTP path, or `None` for a path that is not the file.
pub fn http_file(path: &str) -> Option<Vec<u8>> {
    let title = match path {
        PATH_2012 => Title::Pes2012,
        PATH_2013 => Title::Pes2013,
        PATH_2014 => Title::Pes2014,
        _ => return None,
    };
    file(title).map(|f| f.body.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pes2013_ml::PRICE;
    use std::io::Read;

    fn inflate(body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        flate2::read::ZlibDecoder::new(body)
            .read_to_end(&mut out)
            .expect("a zlib stream");
        out
    }

    #[test]
    fn the_file_round_trips_through_the_clients_reader() {
        let sent = records(Title::Pes2012).expect("PES 2012 has the file");
        assert!(sent.len() > 1000, "{} records", sent.len());
        let f = file(Title::Pes2012).unwrap();
        let text = inflate(&f.body);
        assert_eq!(text.len(), f.uncompressed);
        assert_eq!(parse(&text), sent);
    }

    #[test]
    fn the_sizes_force_the_inflate_path_and_the_text_ends_in_a_nul() {
        let f = file(Title::Pes2012).unwrap();
        assert_ne!(f.file_size(), f.uncompressed, "equal sizes skip inflating");
        assert_ne!(f.uncompressed, 0);
        assert_eq!(*inflate(&f.body).last().unwrap(), 0);
        assert_eq!(http_file(PATH_2012).unwrap().len(), f.file_size());
    }

    #[test]
    fn prices_are_the_ones_a_purchase_charges() {
        let r = records(Title::Pes2012).unwrap();
        assert!(r.iter().all(|r| r.market_price == PRICE
            && r.contract_price == CONTRACT_PRICE
            && r.tradable
            && r.gameplayer_id > 0));
    }

    /// The client's lookup (`0x4314d0`) resolves an id through the base
    /// database only when neither bit 20 nor bit 24 is set; every other id gives
    /// an edit slot or the placeholder, which render as blank rows.
    #[test]
    fn every_listed_id_is_a_player_of_the_clients_database() {
        let db: std::collections::BTreeSet<i64> =
            include_str!("../../../corpus/pes2012/reference/player-db-ids.txt")
                .lines()
                .filter(|l| !l.starts_with('#'))
                .map(|l| l.trim().parse().expect("an id"))
                .collect();
        assert_eq!(db.len(), 7307);
        let sent = records(Title::Pes2012).unwrap();
        assert!(!sent.is_empty());
        for r in &sent {
            assert!(
                r.gameplayer_id & ((1 << 20) | (1 << 24)) == 0,
                "{} is an edit slot or an unlooked-up id",
                r.gameplayer_id
            );
            assert!(
                db.contains(&r.gameplayer_id),
                "{} is not in the database",
                r.gameplayer_id
            );
        }
        assert_eq!(sent.len(), db.len(), "a database player no roster names");
    }

    #[test]
    fn the_reader_drops_what_the_client_drops() {
        // No id, no contract price, text that is not numbers.
        let text = b"0,1,0,2,1,1,5\n7,1,0,2,1,1\nx\n8,100,0,2,1,1,50\n9,100,0,2,1,1,50";
        let got: Vec<i64> = parse(text).iter().map(|r| r.gameplayer_id).collect();
        assert_eq!(got, [8, 9]);
    }

    #[test]
    fn the_url_list_offers_the_file_under_its_kind() {
        let urls = crate::gateinfo::pes2012_urls("http://h:1");
        let url = urls
            .iter()
            .find(|u| u.kind == "ML_MARKET_PLAYER_PARAM")
            .expect("the kind is offered");
        assert_eq!(url.url, format!("http://h:1{PATH_2012}"));
    }

    #[test]
    fn other_titles_have_no_file() {
        assert!(file(Title::Pes2011).is_none());
        assert!(file(Title::Pes2021).is_none());
        assert!(http_file("/pes2011/ml/playerparam").is_none());
    }

    #[test]
    fn pes2013_serves_every_player_of_its_database_and_nothing_else() {
        let db: std::collections::BTreeSet<i64> =
            include_str!("../../../corpus/pes2013/reference/player-db-ids.txt")
                .lines()
                .filter(|l| !l.starts_with('#'))
                .map(|l| l.trim().parse().expect("an id"))
                .collect();
        assert_eq!(db.len(), 7939);
        let sent = records(Title::Pes2013).expect("PES 2013 has the file");
        let ids: std::collections::BTreeSet<i64> = sent.iter().map(|r| r.gameplayer_id).collect();
        assert_eq!(ids, db);
        assert_eq!(sent.len(), db.len(), "an id listed twice");
        assert!(sent
            .iter()
            .all(|r| r.market_price == PRICE && r.contract_price == CONTRACT_PRICE && r.tradable));
    }

    #[test]
    fn pes2013_file_round_trips_and_is_served_over_http() {
        let f = file(Title::Pes2013).unwrap();
        let text = inflate(&f.body);
        assert_eq!(text.len(), f.uncompressed);
        assert_ne!(f.file_size(), f.uncompressed, "equal sizes skip inflating");
        assert_eq!(*text.last().unwrap(), 0);
        assert_eq!(parse(&text), records(Title::Pes2013).unwrap());
        assert_eq!(http_file(PATH_2013).unwrap(), f.body);
    }

    #[test]
    fn pes2013_url_list_offers_the_file_and_its_size() {
        let urls = crate::gateinfo::pes2013_urls("http://h:1");
        let url_of = |kind: &str| urls.iter().find(|u| u.kind == kind).map(|u| u.url.clone());
        assert_eq!(
            url_of("ML_MARKET_PLAYER_PARAM"),
            Some(format!("http://h:1{PATH_2013}"))
        );
        assert_eq!(
            url_of("ML_MARKET_PLAYER_PARAM_SIZE"),
            Some("http://h:1/pes2013/ml/playerparamsize".to_string())
        );
    }
}
