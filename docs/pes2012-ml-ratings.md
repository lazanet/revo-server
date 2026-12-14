# PES 2012 Master League Online: player ratings

What the market's `overall` and prices are for PES 2012, and where the number
comes from. Sibling of the PES 2011 work (`pes2011/overall.rs`, STATUS.md);
the two clients have different rating functions.

## What the client does (READ, `pes2012.exe`, 2026-10-20)

- The Sign Player list is built by a worker thread ("PREPARE MLO PLAYER
  SEARCH", 0x6b3760). For each id in the downloaded player parameter file it
  looks the player up in the client's own database (virtual slot +0x10 of the
  manager, binary search 0x119b640), copies the record's 44 bytes from +0x78
  into a player struct (0xd7e710) and stores `0xd41460(struct, position)` as
  the row's rating (call at 0x6b391e). The position is field 2 of the field
  getter (0x11a52c0) on the same struct. So the screen's rating never comes
  from the server; the server's `overall` and prices are its own concern.
- 0xd41460 sends a position of 15 or more to 13, maps the position through the
  byte table at 0x1559628 (`0 4 3 8 9 12 19 22 23 26 29 30 33 38 0`, 15
  entries) to a class, and jumps to 0xd3ebd0. That function dispatches the
  class (compares with 4, 8, 10, 15, 17, 22, 24, 29, 31, 36) to a
  straight-line block: bonus when field 2 equals the block's position, then
  one term per step, `weight * field` (flag or small count) or `weight *
  max(field - 50, 0)` (ability), each accumulated into a single-precision slot
  (`fstp dword [esp+4]`), then clamp to 1..109 (0xd4140f onward, 109.0f at
  0x1561fe0) and `+ 0.5` truncated by `_ftol` (0x97dc60).
- The field getter 0x11a52c0 is a switch over 95 ids, each a bit field of the
  struct, capped by the table at 0x1549060 (99 for an ability, 1 for a flag,
  14 for the position). Position is bits 12 to 15 of the first word.
- The weights are decimal constants stored as single precision (0.35 is
  0.3499999940...). Positions 0 to 13 each reach a block of their own; position
  14 reads the table's last entry, class 0, without that block's bonus.
- Compared with PES 2011 (0xc7f1f0): other field ids (the getter is a
  different switch), a 15-entry position map, other weights, and a bonus
  condition on field 2 per class where 2011 compared field 9.

## How the port was made (every constant is from the image)

The decompiler's output for 0xd3ebd0 loses the x87 stack, so the terms were
not typed from it. The extractor is in `tools/pes2012-rating/`; the method was:
disassemble 0xd3ebd0 with capstone, run it symbolically with an x87 stack of
expressions (the getter call becomes `field(id)`, a compare forks and the
branches are merged where they meet), once per class, and read the sum out as
a left fold of `(sum + weight * term)` rounded to `f32` at each step. The
bit-field table was transcribed from the getter's switch by script. The result
is `crates/pes-gamedata/src/pes2012/overall.rs`.

## How it was checked (OBSERVED)

The image was loaded unchanged into a CPU emulator and 0xd41460 was run on
blocks of 44 bytes with a chosen position. Against the port:

- 60,000 random blocks with random positions (positions 14 and 15 included):
  every rating equal.
- Every record of the retail install's player table (7,307 players): see the
  figure in STATUS.md.
- 62 blocks, at least three per position, are in the unit test with the
  emulator's values.

The test `dump_an_install_for_comparison_with_the_client` in
`pes2012.rs` writes the install's blocks and ratings for such a comparison
(`PES2012_DIR`, `PES2012_DUMP`).

## What the server does with it

- CHOSEN: `[pes2012] game_dir` names the install (the directory holding
  `img/`). At start-up the server reads `img/dt04.img` entry 0x1a, table 0
  (0xe4-byte records, u32 id first; the entry and layout READ from the
  client's lookup), rates each player with the client's function, and keeps
  `id -> overall` (`pes_era_keyvalue::pes2012_ratings`).
- CHOSEN: the price curve is PES 2011's: 100,000 at rating 70, doubling every
  16 points, in whole thousands. It is used by the market replies, the
  purchase and sale, and the price column of the player parameter file, so a
  price listed is the price charged.
- Without `game_dir` every player is rated 70 and priced alike, as before.
- To verify on a retail client: Transfer Market > Sign Player > Show All
  Players (ratings come from the client's database, unchanged); buy a strong
  and a weak player and compare the fees, which should differ.
