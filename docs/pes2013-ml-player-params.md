# PES 2013: the Master League player parameter file behind Sign Player

Labels: READ = taken from the client's code (a dump of the running `pes2013.exe`,
2026-10-20). INFERRED = implied by the code or by PES 2012's identical reader, not
seen on the wire. CHOSEN = a value this project picked.

PES 2012's version of the same file is in `docs/pes2010-2012-community-ml.md`
and `crates/pes-era-keyvalue/src/ml_player_params.rs`.

## What the client does

The Sign Player scene's download task is a six-state machine at `0x65f790` (jump
table `0x65f9fc`). READ.

1. State 2, `0x65f740`: sets `svrtype` and `pid` and names the command
   `CMD_GET_ML_PLAYERPARAMSIZE` (string `0x1435278`).
2. The command is `CMD_COMMON_HTTP` with urltype `ML_MARKET_PLAYER_PARAM_SIZE`
   (`corpus/pes2013/reference/command-kinds.txt`, enumerator 0x20 in the kind table
   at `0x1690828`). So the request is not sent on the lobby connection: the network
   library POSTs the command's fields as a form (`msg=CMD_GET_ML_PLAYERPARAMSIZE`,
   `pid`, `svrtype`) to the url the url list gives for that kind, and hands the body
   to the consumer. With no url of that kind the client fails the command itself.
3. State 3, reply reader `0x65f520`: after the shared result check (`0x589650`)
   the body is parsed as a key-value record and two numbers are read with the
   unsigned accessor `0xce5660`: `file_size` (string `0x1435294`) and
   `uncompressed_file_size` (`0x14352a0`). A missing key leaves that size 0.
   `file_size` 0 ends the task with no list.
4. The file url is the one for kind `ML_MARKET_PLAYER_PARAM` (enumerator 0x1f,
   `0x53e1d0(0x1f)`). A buffer of `file_size` bytes is allocated and the download
   starts through `0x69ca20` with a limit of 20000 ms. A null url ends the task.
5. State 4 waits for the download (`0x69b660`) and builds the list (`0x661a90`,
   or `0x662210` for the other branch of the state's flag).
6. Download completion, `0x65fc00`: identical in structure to PES 2012's
   `0x65d710`. If the two sizes differ and the uncompressed one is not 0, the
   body is a zlib stream inflated into a buffer of twice the larger size
   (`0x1302ac0`); otherwise it is used as text. The text is split at `\n`
   (`0x4dd340`) and the remainder after the last newline is parsed too.
7. Line reader, `0x65fa20`: seven decimal integers, each followed by one
   discarded separator character, the fourth read into a 16-bit value (`0x6620c0`);
   the last starts at -1. A line is kept when its first field is nonzero and the
   last field was read (the `!= -1` test). It calls the record adder `0x661b00`
   whose argument types (u16 fourth, byte sixth) match PES 2012's `0x65f5c0`.
   Field meanings: PES 2012's table, INFERRED identical here because the reader and
   the adder have the same shape (READ: shape; INFERRED: that the field-to-meaning
   map did not change).

A second copy of the same size reader and request builder exists at `0x6625e0`
and `0x662800` (the strings at `0x14357e0`, `0x14357fc`, `0x1435808`). Which
other scene uses it was not identified; it fetches the same urls, so it is served
by the same files.

## Player lookup and the group lists

The record adder only stores the id and values. Names, ratings and clubs come
from the client's own database, as in PES 2012. The group filters in the line
reader (`0x117e010` flag, `0x117e020` membership test, kinds 10 and 11 of the
category object) drop ids listed in two groups that come from an update pack; with
no pack they are empty (INFERRED from PES 2012, not checked for 2013).

The id-to-record lookup of PES 2013 was not read. INFERRED from PES 2012: bit 20
means an edit slot, bit 24 never resolves, anything else is found by binary search
of the base database. PES 2013's base database is `img/dt04.img` AFS entry 0x1a:
7940 records of 0xe4 bytes, id first (same layout as 2012's; read from the
install, ids only, `corpus/pes2013/reference/player-db-ids.txt`, 7939 ids plus the
placeholder). `rosters.tsv` names exactly those 7939 ids plus 32 edit-slot ids.

## What this server sends

- The url list for PES 2013 offers `ML_MARKET_PLAYER_PARAM_SIZE` at
  `/pes2013/ml/playerparamsize` and `ML_MARKET_PLAYER_PARAM` at
  `/pes2013/ml/playerparam`. The older titles' lists do not get either
  (PES 2011's list holds at most 23 entries; PES 2012 has its own entry).
- The size url answers a record `result=NOERR`, `file_size`, `uncompressed_file_size`
  (`crate::pes2013_ml::http_document`).
- The file url serves the zlib stream (`binary_documents` route of the asset
  service). Text lines: `id,price,0,2,1,1,contract_price`, ending in one NUL.
- CHOSEN: every one of the 7939 base-database ids, without the 32 edit-slot ids
  (the same policy as PES 2012, whose blank-row effect is INFERRED). Every row is
  priced at `pes2013_ml::PRICE` (without `[pes2013] game_dir`) or by the player's
  rating (with it, see "Ratings and prices" below) and the contract price is
  `CONTRACT_PRICE`, so the list price equals what a purchase charges.
  `condition_rhythm` 2, `owner_num` 1, tradable.

## Ratings and prices (READ, 2026-10-30)

Before this change every PES 2013 player cost the one flat `PRICE` (PES 2011 and
PES 2012 already priced by rating). PES 2013's reader takes the price from the same
field as PES 2012's (field 2 of each line), so the list now follows the player's
rating when `[pes2013] game_dir` names the install.

READ in a dump of the running client (`pes2013.exe`, image 0x400000 to 0x1c8c000):

- The Sign Player worker ("PREPARE MLO PLAYER SEARCH", string at `0x143c450`, used at
  `0x69b722`) looks the id up, copies the record's block from `+0x78` into a struct
  (`0xd47b40`: 44 bytes as they are, then a few derived bytes), reads the registered
  position with field 2 of the field getter (`0x1193500`, a switch over ids up to 0x6a,
  the same shape as PES 2012's `0x11a52c0`) and stores `0xcebb10(struct, position)` as
  the row's rating (`0x69b9fb`, the result stored at `[esi+0x18]`).
- `0xcebb10` sends a position of 15 or more to 13, maps it through the byte table at
  `0x153bff0` (`0 4 3 8 9 12 19 22 23 26 29 30 33 38 0`, the table PES 2012 has at
  `0x1559628`) and tail-jumps to `0xce91d0`. That function dispatches the class
  (`cmp bl, 4/8/10/0xf/0x11...`) to straight-line blocks of terms exactly as PES 2012's
  `0xd3ebd0` does: a bonus of 10 or 1 when field 2 is the block's position, flag terms,
  and `weight * max(ability - 50, 0)` terms (the threshold is the double at `0x1544b30`),
  each added into a single-precision slot; the tail (`0xceba77` onward) clamps to 1.0
  through 109.0, adds 0.5 and truncates (`0x92e3c0`). The adjustment branch after it
  (`0xcebac7`, for the sixth argument) is not taken from the worker, whose stale stack
  slots at that place are 0.
- Compared with PES 2012's function the thirteen blocks other than the goalkeeper's
  give the same rating. The goalkeeper's block (class 0, `0xce91ea`) has seven terms
  where PES 2012's has four: flag 16 x 30, then abilities 36 x 0.2, 32 x 0.32,
  31 x 0.4, 33 x 0.1, 18 x 0.13 and 37 x 0.27, bonus 10.

OBSERVED by running the client's own code in a CPU emulator (the dump loaded
unchanged, the struct built by `0xd47b40`, the position by the getter, then
`0xcebb10`): the 7,939 records of the install and 60,000 random records gave the
ratings of `pes_gamedata::pes2012::overall_2013` (PES 2012's port with this
goalkeeper block); 584 goalkeepers differed from PES 2012's function by one point
before the block was changed. The Sign Player screen of a PES 2013 client was run
afterwards (below).

OBSERVED, one PES 2013 client (2026-10-30), after the server change: Master League Online > Sign
Player > Show All Players fetched `/pes2013/ml/playerparamsize` and `/pes2013/ml/playerparam` (28,661
bytes, the log's "binary document fetched") and listed 1/7939 players with the client's names,
positions and ratings (: A. ACHAHBAR 59, A. ACQUAH 73, A. AMAYA 72,
A. ANDAVERIS 60, A. AREOLA 75, A. CISSOKHO 87). Sign on the first player showed "Transfer Fee 62,000
(100.00%), Contract Fee 5,000 (10.00%)", total 67,000; on the 87-rated A. CISSOKHO 209,000 and 5,000
. Both equal `price_for` at the client's own rating (59: 62,000;
87: 209,000). Signing the first took the funds 500,000 to 433,000 ("Net Funds 433,000", then "You can now
sign 9 player(s)." and 433,000 at the top of the list), and `/admin/clubs/1` listed A. ACHAHBAR as the 29th
player (shirt 29) with funds 433,000, the history entry "Signed A. ACHAHBAR for 62000" and the trade. So
for these two players the rating the client draws is the rating the server priced (the curve at 59 and at
87), and the price in the file is the price the dialog charges. Not compared: the other 7,937 rows. The list has no price column in this build (the cost shows only in the Sign dialog).

The price curve is PES 2011's (CHOSEN: `crate::pes2011_ratings::price_for`, `PRICE` at the
default rating 70, doubling every 16 points); `crate::pes2013_ratings` keeps the
ratings and prices.

## What a retail check must look for

Transfer Market, Sign Player, Show All Players, on PES 2013 against this server.

- The server log shows a POST to `/pes2013/ml/playerparamsize` with
  `msg=CMD_GET_ML_PLAYERPARAMSIZE`, then a GET of `/pes2013/ml/playerparam`
  (`binary document fetched`, the byte count equals `file_size`).
- The list shows players (the screen says "No players meet the search
  conditions" if the size came back 0, the url was refused, or the reply failed
  the result check). Rows come from the client's database: names, ratings, clubs.
- If the list is empty with both requests logged, suspect the reader's line
  drops (field count) or the group lists, in that order. If the first request is
  missing, the url kind was not offered (check `CMD_GET_URLLIST`).
- Unverified: whether the rhythm and owner columns show as chosen, and whether the 32
  edit-slot ids would have added blank rows (they are left out). The price was seen (below).
