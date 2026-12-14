# PES 2012 top-menu document: flags and records

READ from the PES 2012 dump (image base 0x400000). The `/pes2012/topmenu` body (`key=value,...`,
parsed by `FUN_00d39c40`) is consumed by one 30 KB function at 0x624170 (the flag/record reader;
the object it fills is `this[0x5e]`, the scene's data block). The three favorite/intro flags are
read by a different function, 0x642990. Status words: READ is from the code, INFERRED is a
conclusion with no client run behind it.

## Flag semantics (READ)

- Every flag is a string read with `FUN_00d3a5d0` (0xd3a5d0) and turned into a number with the
  enum lookup `FUN_011109a0(0x5a, text)`. Table 0x5a is `NO` (0), `YES` (1) (table at 0x1524bf0 /
  0x16c21f8, upper case, exact match). The reader stores the flag byte only if the key is present.
- The data block is reset before each parse (`FUN_00623700`, 0x623700, called at the start of
  0x624170): the first byte of every record block and every list-flag byte is zeroed. So
  **an absent flag means 0, "no error"**, not "unavailable".
- Flag is 1 only for the text `YES` (`iVar4 == 1`). `NO`, a missing key and any other text
  (lookup returns -1) all give 0.
- Exception: `error_favorite_team`, `error_favorite_player`, `error_intro` (function 0x642990) test
  `lookup != 0`, so any text that is not `NO` (including a misspelling, lookup -1) is true there.
  Send exactly `NO` or `YES`.
- When a record flag is 1 the reader jumps over that record's parse (0x626090 jne 0x626a84 for
  `last_compe`, same shape for the others), leaving the block at its reset (all zero) state.
- When a flag is 0 the record is parsed key by key and **every record key is optional**: each is
  read with `if (present) store`, so an absent key leaves the reset value (0 or empty string).
  Absent `last_compe.*` therefore gives compe_id 0, match_start_time 0 (01/01/1970) and an empty
  winner, exactly the OBSERVED MLO "Competition Results" panel.
- For list panels the list is read only when the flag is 0 and `<x>_num` is present; the count
  key failing to parse leaves count 0.

Cause of the observed MLO panel (READ rule, INFERRED link to the UI): the server sent no
`error_mlo_last_compe`, so the flag is 0 and the (empty) record is treated as real data. The
fix is `error_mlo_last_compe="YES"`. The scene code that loads the panel's textures also tests
the flag only (0x6e7ce5: `cmp [esi+0x218],bl; jne skip`; and 0x6e8141), so flag 1 skips it. That
the "Unable to obtain ..." texts are what the other panels show on flag 1 is INFERRED: the panel
text code was not located, but the other panels, which the server fills with empty lists, show
those texts.

## Panels

Types: str = string (`FUN_00d3a5d0`); u32 = `FUN_00d3a120` (0xd3a120: decimal number, rejects
values above 0xffffffff; on a parse failure it writes 0x7b to its destination and returns false);
int = `FUN_00d3a1c0` (0xd3a1c0: same reader shape, stored as the 4th slot type; used for ratings,
counts and scores; signedness INFERRED). A quoted value (`"..."`) is accepted for numbers.

| panel | flag key | flag byte (data block +) | record |
|---|---|---|---|
| overall rank | `error_rank` | +4 | `rank_list_num`, `rank_list[i].{name, rank, pid, division, is_restricted}` |
| division 1-5 ranks | `error_div1_rank` .. `error_div5_rank` | +0x8c, +0x70, +0x54, +0x38, +0x1c | `divN_rank_list_num`, `divN_rank_list[i].{name, rank, pid, division, is_restricted}` |
| last competition | `error_last_compe` | +0xc8 | `last_compe.*` below |
| competition notice | `error_compe_notice` | +0x1b0 | `compe_notice.*` below |
| MLO notice | `error_mlo_compe_notice` | +0x300 | `mlo_compe_notice.*` below |
| MLO last competition | `error_mlo_last_compe` | +0x218 | `mlo_last_compe.*` below |
| ML popular | `error_ml_popumar_rank` (sic) | +0x368 | `ml_popular_rank_num`, `ml_popular_rank_list[i].{gameplayer_id, owner_num}` |
| new video | `error_new_video` | +0x380 | `new_video_list_num`, `new_video_list[i].{video_id, title, thumbnail_url, combination, name, pid, is_restricted}` |
| legends | `error_legends_rank` | +0x398 | `legends_rank_list_num`, `legends_rank_list[i].{team_name, pid, rank, point, win_count, lose_count, draw_count}`, and the same for `legends_last_week_rank_list_num` / `legends_last_week_rank_list[i]` |
| community versus | `error_commu_versus_rank` | +0x3c4 | `commu_versus_rank_list_num`, `commu_versus_rank_list[i].*` below |
| digest | `error_digest` | +0x3dc | `digest_list_num`, `digest_list[i].*` below |
| favorite team / player, intro | `error_favorite_team`, `error_favorite_player`, `error_intro` | param+0x28d, +0x28e, +0x28c | flags only, other function (0x642990), other document |

Per-key types in each record (READ from the call order in 0x624170):

- `rank_list` / `divN_rank_list` element: `name` str, `rank` u32, `pid` u32, `division` str
  (division enum table 0x1d: `D5` `D4` `D3` `D2` `D1` `NONE` per the PES 2013 notes; the 2012
  lookup for this record was not read, this server sends `D4`/`D5`), `is_restricted` str
  (`NO`/`YES`, table 0x5a).
- `last_compe.` and `mlo_last_compe.` (identical): `compe_id` u32, `compe_name` str, `compe_kind`
  str, `banner_file_name` str, `cup_file_name` str, `ad_filename` str, `match_start_time` u32
  (seconds), then `winner.name` str, `winner.pid` u32, `winner.division` str, `winner.rating` int,
  `winner.team_id` u32, `winner.team_name` str, `winner.last_result` int. `compe_kind` goes
  through enum table 0xd (80 entries, below); an unknown text is looked up as -1.
- `compe_notice.` and `mlo_compe_notice.` (identical): `compe_id` u32, `compe_name` str,
  `compe_kind` str (table 0xd), `banner_file_name` str, `cup_file_name` str, `entry_start_time`
  u32, `entry_end_time` u32.
- `ml_popular_rank_list[i]`: `gameplayer_id` u32, `owner_num` u32 (count key `ml_popular_rank_num`,
  not `_list_num`).
- `new_video_list[i]`: `video_id` u32, `title` str, `thumbnail_url` str, `combination` u32, then
  `name` str, `pid` u32 (the uploader), `is_restricted` str (table 0x5a).
- `legends_*_rank_list[i]`: `team_name` str, `pid` u32, `rank` u32, `point` u32, `win_count` int,
  `lose_count` int, `draw_count` int.
- `commu_versus_rank_list[i]`: `rank` u32, `commu_id` u32, `commu_name` str, `owner_pid` u32,
  `owner_name` str, then under `data.`: `match_count`, `win_count`, `lose_count`, `draw_count`,
  `win_average`, `possession_average`, `score_get.total_count`, `score_get.average`,
  `score_lost.total_count`, `score_lost.average`, `shot.total_count`, `shot.average`,
  `suffer_shot.total_count`, `suffer_shot.average` (all int; spelled `data.match_count` etc.).
- `digest_list[i]`: `compe_kind` str (table 0xd), `compe_id` u32, `compe_name` str, `category`
  str (table 0xb), `dlcver` str, `player_capacity` int, `entry_count` int, `entry_limit` str
  (table 0xc), `entry_limit_rank` int, `entry_limit_division[...]` (list), a second
  `entry_count` int, `is_ml_compe` str, `is_coach_mode` str (both table 0x5a), `banner_file_name`
  str, `cup_file_name` str, `game_result.date` u32, then `game_result.home.` and
  `game_result.away.` each with `is_restricted` str, `name` str, `pid` u32, `division` str,
  `ml_division` str, `team_id` u32, `team_name` str, and under `score.`: `score_1st`,
  `score_2nd`, `score_ex1st`, `score_ex2nd`, `score_pk` (int).

Enum tables used (READ at 0x1524bf0 / 0x16c21f8):

- 0x5a: `NO`, `YES`. 0x02: `FALSE`, `TRUE`.
- 0x0b (category): `PLATINUM` `GOLD` `SILVER` `BRONZE`.
- 0x0c (entry limit): `WEEKRANK` `DIVISION` `STATS`.
- 0x0d (compe_kind, 80 entries): `UEFA_Champions_League` `Libertadores`
  `International_Club_Championship` `International_Cup_Online` `KONAMI_CHAMPIONSHIP`
  `KONAMI_CUP_ONLINE` `WEPES_CLUB_OPEN` `WEPES_NATIONAL_OPEN` `WEPES_CHAMPIONSHIP` `D1_Cup`
  `D2_Cup` `D3_Cup` `D4_Cup` `D5_Cup` `J_LEAGUE` `ML_UEFA_Champions_League` `ML_Open`
  `ML_Open_coach_mode` `ML_D1_Cup` `ML_D1_Cup_coach_mode` `ML_D2_Cup` `ML_D2_Cup_coach_mode`
  `ML_D3_Cup` `ML_D3_Cup_coach_mode` `ML_D4_Cup` `ML_D4_Cup_coach_mode` `ML_D5_Cup`
  `ML_D5_Cup_coach_mode` `ML_LIMITED_BY_STATS` `FACEBOOK_CUP` `ML_FACEBOOK_CUP`, then
  `RESERVED_CUP01` .. `RESERVED_CUP49`.

## What the server should send

READ: a panel with no data takes its `error_*` flag as `YES` (`error_rank`, `error_div1_rank` to
`error_div5_rank`, `error_last_compe`, `error_compe_notice`, `error_mlo_compe_notice`,
`error_mlo_last_compe`, `error_ml_popumar_rank`, `error_new_video`, `error_legends_rank`,
`error_commu_versus_rank`, `error_digest`); a panel with data sends `NO` and its keys. The
`error_favorite_*` and `error_intro` flags belong to the document read by 0x642990, as exactly `NO`
or `YES`. Not established: the UI text for flag 1 per panel, the division enum for
`rank_list[i].division`, and the signedness of the `int` slot type.

# Addendum: Final Highlights (CMD_JOIN_DIGEST, CMD_LEAVE_DIGEST, CMD_GET_COMPLG_DIGESTLIST)

READ from the client; the generic error dialog is INFERRED.

## JOIN and LEAVE

Both are tiny request state machines, `FUN_00607c00` (0x607c00, sends `CMD_JOIN_DIGEST` with no
fields at 0x607c3d) and `FUN_00607e30` (0x607e30, sends `CMD_LEAVE_DIGEST` at 0x607e6d). State
byte at +0x18: 0 start, 1 send, 2 wait for the reply (`FUN_005297f0`: reply present), then they
call `FUN_0052a000` (result is not NOERR) and **discard its return value**, set state 0x1869e and
return 0x18601 (done). No key of the reply body is read. A bare `{"msg":..., "result":"NOERR"}`
is complete for both.

Result values: the client's per-command error table (strings at 0x1433048 and 0x1433298) lists
only `ERR_DATABASE` for each of the two commands. `ERR_REFUSED` is in neither table, so it
reaches the generic error path, which is what shows "An error has occurred." (INFERRED; the
state machine itself does nothing with the result). Answer both with `NOERR`.

## CMD_GET_COMPLG_DIGESTLIST

Request (0x605ae0): `digest_begin` and `digest_num` (numbers). Error table (0x1434468):
`ERR_DATABASE` only. Reply parser `FUN_00607470` (0x607470), after `result` = `NOERR`:

| key | type | rule |
|---|---|---|
| `match_total_num` | number (reader 0xd3ab60) | required; stored at +4 |
| `digest_size_max` | number (reader 0xd3aad0) | required; stored at +8 |
| `list_num` | number (reader 0xd3ab60) | required; must be below 0x15 (at most 20) |
| `dlist[i]` | nested records, `list_num` of them | element reader `FUN_006066e0` (0x6066e0); each must be present and non-empty or the whole parse is dropped and the count reset to 0 |

A missing required key drops the whole reply (count stays 0, no error dialog). An empty list is
therefore `result="NOERR",match_total_num=0,digest_size_max=0,list_num=0` (and `dlist=[]`, which
is not read when `list_num` is 0). The element keys of `dlist[i]` match the top-menu
`digest_list[i]` record in the section above plus `env_filename_md5`, `highlight_num`,
`highlight_filename_md5`, `entry_limit_stats` and `game_result.{date, home, away}` with
`pid`, `is_restricted`, `name`, `npid`, `team_id`, `score`, `ml_division`, `team_name`,
`division`; the element reader was not walked key by key.

# Addendum: when the "Latest Competition Results" tile shows data

READ from the tile builder `FUN_006e88f0` (0x6e88f0, 6388 bytes), called once from the scene's
layout setup at 0x6ea2c2 (after 0x6e5d70 and 0x6e6bb0, before 0x6e8340). The scene keeps a pointer
to the shared data block at scene+0x1b0 (`P` below); the block is the one 0x624170 fills.

## The exact conditions (0x6e8e..0x6e8fd8)

    scene[0x1ad] == 0                          else message 0x20f000e
    P[0x00]      == 0                          else message 0x20f000c
    P[0xc8]      == 0   (error_last_compe)     else message 0x20f0044
    P[0xcc]      != 0   (last_compe.compe_id)  else message 0x20f0044

Only when all four hold does the tile draw the record. Nothing else gates it: not the `compe_kind`
index, not the banner/cup/ad file names (empty is fine), not `match_start_time` (used only to
print the date from `P+0x1ac`), not any winner field, not `last_result`. The same tile also reads
`compe_name` (P+0xd4, a string), the winner name (P+0x140), the winner rating (ushort at P+0x184)
and the winner team, but only to display them. No `last_compe_list` or other key set exists; the
panel reads `last_compe.*` only.

Fields of the block (stored by 0x624170, READ): `P+0xcc` compe_id, `P+0xd4` compe_name,
`P+0x1a8` compe_kind (after enum table 0xd and `FUN_00670700`), `P+0x1ac` match_start_time.

## What P[0x00] and scene[0x1ad] are

- `P[0x00]` is written once, at the end of 0x624170 (`*P = (*vtable[+0x14])()` of the request
  object), after being zeroed by 0x623700 at the start of the parse. It is the request object's
  "failed" indicator; every other tile tests it first and shows its generic message when it is
  set (the ranking tile uses 0x20f000c too). It is not derived from any key of the document.
- `scene[0x1ad]` is set at 0x6e7f46 when the global at 0x171871c is non-null and
  `FUN_0051a770` (an `atof` of a version string at +0x3b1c of an object) is greater than
  `FUN_0119d610(FUN_0119d670(1))`: a version comparison, INFERRED as "client older than the
  server's version". Not related to the document.

## Why the observed document did not show

Two candidates were considered here (a tile built before the fetch finished, and a non-zero
`P[0x00]`); neither was walked to the end. The next addendum gives the cause that was found: the
document's dotted names must be nested objects.

# Addendum: the document's dotted names are nested objects (the cause of the empty Competition tile)

READ. Supersedes the "stale scene" and `P[0x00]` candidates above: the scene is rebuilt on re-entry
(OBSERVED), and `P[0x00]` would hit every tile.

## How the reader looks a key up

Every `FUN_00d3a120` / `FUN_00d3a5d0` / flag read goes through `FUN_00d398f0` (0xd398f0), which
calls the path walker `FUN_00d39600` (0xd39600) on the parsed document tree. The document is
tokenized by `FUN_00d39470` and built by `FUN_00d390d0` (0xd390d0); key names are stored whole,
dots included, and are never split into nested nodes by the parser.

The walker splits the requested name on `.`, `[` and `]`:

- It scans the top-level siblings for a node whose key equals the text **up to the first `.`
  or `[`** (length and bytes compared, 0xd39690..0xd397dd).
- At a `.` it requires the matched node's value to be an object `{...}` (check at 0xd397e1:
  value must start with `{`, or `[` with children) and continues with the remainder inside it.
- At `[n]` it requires an array value and steps `n` siblings.

So the name `last_compe.compe_id` is looked up as key `last_compe`, then `compe_id` inside it. A
flat top-level entry whose key text is literally `last_compe.compe_id=1` never matches
(10 vs 19 characters), and the read leaves the reset value. That is why `rank_list[0].name`
works (the server sends `rank_list=[{name=...}]`, an array of objects) while
`last_compe.compe_id=1` does not.

## Consequence for the Competition tile

The server sent `last_compe.compe_id=1,last_compe.winner.name="Yara",...` as flat keys. None of
them is found. `error_last_compe="NO"` is found (no dot), so `P[0xc8]=0`, but `P[0xcc]` (compe_id)
stays 0, and the tile takes the "flag or compe_id 0" branch at 0x6e8e..: message 0x20f0044. That
branch is the only one of the three that fits (the other tiles on the same document pass
`P[0x00]==0`; see below for `scene[0x1ad]`). The same holds for `compe_notice.*`,
`mlo_compe_notice.*` and `mlo_last_compe.*`, and for the `data.`, `score_get.`, `score_lost.`,
`shot.`, `suffer_shot.`, `winner.`, `game_result.home.`, `game_result.away.` and `score.` prefixes
inside lists.

## What the server must send

Nested objects, not dotted keys:

    last_compe={compe_id=1,compe_name="Two-Player Cup",compe_kind="KONAMI_CHAMPIONSHIP",
      banner_file_name="",cup_file_name="",ad_filename="",match_start_time=1792520036,
      winner={name="Yara",pid=34,division="D5",rating=516,team_id=107,
              team_name="WEST MIDLANDS VILLAGE",last_result=0}}
    compe_notice={compe_id=2,compe_name="...",compe_kind="...",banner_file_name="",
      cup_file_name="",entry_start_time=...,entry_end_time=...}

and likewise `mlo_last_compe={...}`, `mlo_compe_notice={...}`. Inside list elements the same rule
applies: `commu_versus_rank_list=[{rank=1,commu_id=..,...,data={match_count=..,score_get={total_count=..,
average=..},shot={...}}}]`, `digest_list=[{...,game_result={date=..,home={...,score={score_1st=..}},
away={...}}}]`. Names without a dot are unaffected. Whether the existing PES 2013 document of this
server has the same problem was not checked (that client's reader was not read here).

## The three message ids

The text resource is not readable (the `dt*.img` files are not plain text; no UI string of the
online menu is in the image or the app directory), so which text each id carries could not be
read. The branch each id belongs to is READ: 0x20f000c when `P[0x00]` is set, 0x20f0044 when
`error_last_compe` is set or `compe_id` is 0, 0x20f000e when `scene[0x1ad]` is set. The list
tiles use 0x2820065 for their flag or empty-list branch and 0x20f000c for `P[0x00]`.

## scene[0x1ad]

Set at 0x6e7f46 when the global at 0x171871c (the account/session object) is non-null and
`FUN_0051a770` (0x51a770: `atof` of the string at that object's +0x3b1c, then a float-to-int)
is greater than the client's own value `FUN_0119d610(FUN_0119d670(1))` (the int at
`[0x1a15870]+0x4c`). The string at +0x3b18 is written by the setter 0x545de0 from the reply
key `dlc_version` of `CMD_GET_SVRVERSION` (parser 0x53fca0 with keys `version`,
`patch_version`, `dlc_version`, `eula_version`; setters 0x545d00, 0x545d70 (+0x3afc, patch),
0x545de0 (+0x3b18, dlc), 0x545e50 (+0x3b34, eula)). The same comparison, with the client below
the server's, makes 0x59a925 show the update state. The server answers `dlc_version="0.00"`
(OBSERVED in its log), which converts to 0, so the flag is not set unless the client's own value
is negative. INFERRED: the client's value is its installed data pack version; keep `dlc_version`
at `0.00` or at the value the client reports.

Check that costs no extra run: the tile built from `compe_notice` (condition `scene[0x1ad]==0`,
`P[0x00]==0`, `P[0x1b0]==0`, at 0x6e8fe9) cannot show either while the keys are flat; once the
document is nested both tiles show data if `0x1ad` is clear.
