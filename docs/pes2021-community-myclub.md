# PES 2021 myClub with a community catalogue (design)

How this server can host PES 2021's myClub economy and its Store from content
an operator defines, instead of from Konami's catalogue. Steps 1 to 7 of the
plan (section 5) are built, as are presents, the login bonus, achievements, the
eFootball point Store, items, scouts and weekly points (steps 8, 9, 10 and 12);
the exceptions are listed under "What is built". Club creation, the Club House
and VS COM matches have been run on retail clients (`docs/coverage.md`,
`docs/titles.md`); presents, the Store and recovery items are built and have
not been run on a client. It
builds on
`docs/pes-online-events-and-myclub.md`, which classifies every myClub command
as (a) hostable, (b) Konami content or (c) unread, and on
`crates/pes-era-keyvalue/src/pes2021_myclub.rs`, which hosts the (a) commands
today. This document turns the (b) rows into a design, and names the (c) rows
that have to be read before they can be.

Goal: a player can start myClub, sign players and managers (agents, scouts,
the manager market), renew contracts, earn GP, coins and eFootball points from
matches, sell and trade, play myClub matches against COM and online, and buy
from a Store priced in in-game currency or granted free. No real money: Steam
microtransactions (`CMD_START_STORE_TRANSACTION`, `CMD_START_STEAM_STORE`, the
coin store) stay closed.

PES 2017 shares the handler and most of the vocabulary. It is out of scope
here except where noted; its differences are listed under "PES 2017" at the
end.

## Labels

- **READ**: read statically from the retail client (`PES2021.exe`, PE32+,
  image base `0x140000000`, the file on disk) or from its own data files. The
  reference files this cites call the same grade "OBSERVED (static)".
- **OBSERVED**: seen on a wire or on a running client.
- **INFERRED**: follows from what was read, with at least one link not traced.
- **CHOSEN**: a value this project picks because nothing establishes Konami's.
  Every CHOSEN value below has a config key and a default.

Where a passage below is marked OBSERVED it was seen on a retail client:
myClub club creation, the Club House after creation and VS COM matches are
recorded in `docs/coverage.md` and `docs/titles.md`. Passages without a label
are design or built behavior that has not been run on a client.

## What is built

Code: `crates/pes-gamedata` (the reader and the `pes-gamedata` inspection
binary), `crates/pes-era-keyvalue/src/pes2021_myclub_config.rs` (`[myclub]`),
`pes2021_myclub_catalogue.rs` (the catalogue and its validation),
`pes2021_myclub_book.rs` (the player's records), `pes2021_myclub_economy.rs`
(the replies), wired in `pes2021_myclub.rs` and loaded at start-up by
`crates/pes-server/src/myclub.rs`. Tests:
`crates/pes-gamedata/tests/install.rs`,
`crates/pes-era-keyvalue/tests/pes2021_myclub_economy.rs` (every flow through
a real World and SQLite, every reply decoded off the wire and checked for
empty arrays and counts above their lists), and
`crates/pes-server/tests/startup.rs`
(`a_myclub_game_dir_that_does_not_load_stops_the_start_naming_it`).

With `[myclub] enabled = false` (the default) every command behaves as before.
With it on, PES 2021 only (PES 2017's cards are not read), these commands are
answered from the economy:

| Step | Commands |
|-|-|
| 3 | `CMD_GET_MYCLUB_USER_INFO` (adds `gp`, `pes_point`, `progress_status`), `CMD_SEND_MYCLUB_PROGRESS_STATUS`, `CMD_GET_MYCLUB_DEFAULT_COACHLIST`, `CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST`, `CMD_CREATE_MYCLUB_TEAM` (grants, with one loan in the reserves), `CMD_RESET_MYCLUB_TEAM` (clears), `CMD_GET_MYCLUB_IS_FIRST_MEMBERLIST`, `CMD_GET_MYCLUB_IS_FIRST_AGENT_MULTIPLE`, `CMD_GET_MYCLUB_MAINMENU_INFO`, `CMD_GET_MYCLUB_GAMEPLAYERLIST`, `CMD_GET_MYCLUB_COACHLIST`, `CMD_GET_MYCLUB_MAIN_SQUAD` (adds cards, managers, team name), `CMD_SET_MYCLUB_SQUAD_GAMEPLAYER` (refuses a card not held, `ERR_PLAYERNOTEXIST`) |
| 4 | `CMD_GET_MYCLUB_VSCOM_OPPONENT`, `CMD_SET_MYCLUB_VSCOM_GAMERESULT`, `CMD_GET_MYCLUB_GAME_BONUS`, `CMD_GET_MYCLUB_GAMEPLAYER_EXPERIENCE`, `CMD_GET_MYCLUB_COM_MATCH_INFO`, `CMD_SEND_MYCLUB_MATCH_RATING` |
| 5 | `CMD_SEND_GAME_RESULT` after a `CMD_START_MATCHING` with `matching_type` `MYCLUB_RANK` (observed beside the World link, which still answers both) |
| 6 | `CMD_GET_MYCLUB_MARKET_AGENTLIST`, `CMD_GET_MYCLUB_AGENT_DRAW_RATE`, `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST` (at most 500 listed), `CMD_USE_MYCLUB_AGENT` |
| 7 | `CMD_EXTEND_MYCLUB_GAMEPLAYER`, `CMD_SELL_MYCLUB_GAMEPLAYER`, `CMD_SET_MYCLUB_PROTECTED_ENABLE`/`_DISABLE`, `CMD_GET_MYCLUB_MARKET_COACHLIST`, `CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE`, `CMD_BUY_MYCLUB_MARKET_COACH`, `CMD_EXTEND_MYCLUB_COACH`, `CMD_SELL_MYCLUB_COACH` |
| 8 (presents) | `CMD_GET_MYCLUB_PRESENTLIST`, `present_num` in `CMD_GET_MYCLUB_MAINMENU_INFO`, `CMD_RECV_MYCLUB_PRESENT` over HTTP (kind `RECV_MYCLUB_PRESENT`), operator grants (`[[myclub.presents]]`) and match presents (`[[myclub.match_presents]]`) |
| 8 (login bonus) | `CMD_GET_MYCLUB_LOGIN_BONUS` (`[myclub.login_bonus]`) |
| 8 (achievements) | `CMD_GET_MYCLUB_ACHIEVEMENTLIST`, `CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS`, `CMD_SET_MYCLUB_ACHIEVEMENT`, `CMD_SEND_MYCLUB_READ_ACHIEVEMENTLIST`, `achievement_info` in `CMD_GET_MYCLUB_MAINMENU_INFO` (`[[myclub.achievements]]`) |
| 9 (the Store) | `CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST`, `CMD_EXCHANGE_E_FOOTBALL_POINT` over HTTP (kind `KONAMIID_API`), the blockade lifted when `[[myclub.store]]` lists a product, the default set applies (`[myclub] default_market`) or `/admin/myclub` defines one (read at each request) |
| 10 (items) | `CMD_GET_MYCLUB_ITEMLIST`, `CMD_EXTEND_MYCLUB_ITEM_GAMEPLAYER` (contract tickets), `CMD_USE_MYCLUB_ITEM_RECOVERY` |
| 12 (weekly points) | `CMD_ENTRY_MYCLUB_WEEKLY_RANKING`, `CMD_GET_MYCLUB_WEEKLYPOINT_RESULT`, weekly points in `CMD_GET_MYCLUB_COM_MATCH_INFO`, and the HTTP weekly board (`MYCLUB_WEEKLY_RANKING`, `_BYID`) ranking them |
| 10 (scouts) | `CMD_GET_MYCLUB_SCOUTLIST`, `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT`, `CMD_GET_MYCLUB_PROCURABLE_SCOUTLIST_GAMEPLAYER`, `CMD_USE_MYCLUB_SCOUT`, `CMD_SELL_MYCLUB_SCOUT`; scouts in `CMD_GET_MYCLUB_MAINMENU_INFO` and `CMD_GET_MYCLUB_GAME_BONUS`; the wallet in `CMD_SET_GP_ACHIEVEMENT`/`CMD_GET_GP_ACHIEVEMENT` |

Not built, each answered as before (a spend refused as unaffordable, anything
else acknowledged by the schema): agent
boxes (`CMD_GET_MYCLUB_AGENT_BOX_INFO`, `CMD_RESET_MYCLUB_AGENT_BOX`), the
history list, trades, trainers, auctions and PES 2017. Presents, the login
bonus, achievements, the eFootball point Store, items, scouts and weekly points
are built (the table above). The data-pack agreement check
(`require_same_datapack`, U9) is not built; the loaded pack is logged.

Where the build departs from the design below, and why:

- **The starter squad is one club's first 18 by the database's squad
  order** (`[myclub.starter] teams`, empty for every club with 18 players),
  not 18 draws from a pool: positions are in `Player.bin`'s unread bit field
  (U2), and a club's squad holds goalkeepers and every line. `pool` still
  draws 18 from a pool when set.
- **Overall is flat** (`default_overall`, 70) unless `overall_overrides`
  names a TSV of `gameplayer_id overall`, because U2 is not read. Every card
  is therefore bronze by default.
- **`progress_status` stores the `next_status` it answered**, so user info
  reports the step the player is now at. CHOSEN (U5).
- **The inspection tool is `pes-gamedata`**, a Rust binary sharing the
  server's reader, not a Python script. `revoserver-gamedata <game_dir> [--tsv
  out.pesdb.tsv]`; `*.pesdb.tsv` is in `.gitignore`.
- **Agents of every type draw with replacement**; a box is not modelled.
- **Managers renew for a tenth of their price and sell for half** (CHOSEN);
  there are no separate manager renewal keys.
- **COM opponents' members get `gameplayer_unique_id` 900,000,000 and up**
  and `player_level` 1 (CHOSEN; U4 is not read).
- Refusals the design did not name: selling a protected card, a rental or a
  card in a squad, a manager a squad uses, an agent past its limit or closed,
  a price of 0 in the chosen currency: `ERR_REFUSED`. A manager already held:
  `ERR_TEAM_COACH_DUPLICATE`; past `coaches_max`: `ERR_TEAM_COACH_FULL`
  (both INFERRED by name). An action whose records do not fit the store:
  `ERR_TOOMANYRECORDS`, and nothing changes.

### Step 0 answers, as far as they were read

- **U1.** The card decoder's `parameters` loop (`0x141cafdf0`) and
  `enhanced_parameters` loop (`0x141cafeae`) take any number of elements: each
  element's value slot is converted to a 32-bit integer (a double slot,
  type 4, truncated; an integer slot, type 2, taken as is; anything else 0)
  and appended to a growable array, with no length check in the decoder
  (READ, Ghidra decompile of the decoder fragment). The arrays live in a
  stack-local card record at `+0x448` (count) and `+0x450` (data) and
  `+0x458`/`+0x460` before being copied out; their consumers were not traced.
  So the length and meaning are still unread, and the build never sends
  either array (the design's safe default). Read since: the converter
  `0x14102ccb0` takes an array only when it holds exactly 108 values, each
  set into the player record by `0x1414cc810` case by index; a card decoded
  without them keeps the client's own database record (`0x14101d600`), but
  `CMD_USE_MYCLUB_STAFF` overwrites the card with whatever it was sent
  ("Trainers (built)"). Step 3's run decides whether the
  card screen needs them. **Read 2026-10-04**: what the 108 values are and
  where the client gets them; see "The 108 parameters (U1, read)".
- **U2.** Not read. `PlayerAssignment.bin`'s packed u16 at `+0x0c` is read by
  inspection instead: the low seven bits are at most 98 in every club
  (INFERRED shirt number), and bits 10 and up run 0 to n-1 exactly once in
  every one of the 692 clubs of `dt80_700E` (READ; INFERRED squad order).
- **U3, in part.** `Team.bin` is 1,532-byte records (663 in `dt10`, 694 in
  `dt80_700E`, exact multiples), id at `+0x08` (unique, and every assignment's
  club is one of them), English name at `+0x170`, three letters at `+0x372`.
  `Coach.bin` is 100-byte records (663 and 1,047), id at `+0x00`, name at
  `+0x36`. `MyclubCoach.bin` is 192-byte records, id at `+0x00`, name at
  `+0x08`. READ by inspection. How the client turns either into a
  `coach_id`, and where a manager's formations come from, is read in
  "Manager ids and tactics, read from the client" below.
- **U8.** Table `0x1438011f0` holds `OC_QUICK OC_RANK MYCLUB_RANK
  PES_LEAGUE ...`; the co-op search's builder fills `matching_type` from it
  through getter `0x141b9fa80` (READ, `docs/pes2021-coop.md`), and a Quick
  Match's `CMD_START_MATCHING` was OBSERVED sending `OC_QUICK` from the same
  spellings. That myClub's online match sends `CMD_START_MATCHING` with
  `MYCLUB_RANK` is INFERRED, and is what the build keys the myClub window on;
  the step 5 run confirms it or names the value.
- **`DpFileList.bin`**: a u32 count at `+0x04`, then 0x30-byte entries from
  `+0x08` (pack number, a version, the file name in 36 bytes, a flag), READ by
  inspection. The newest pack's `Player.bin` is a full database (25,208
  records against `dt10`'s 17,782), not a delta.
- **`winner_side` and `game_res`.** Tables `0x143800720` (`WINNER_NONE
  WINNER_HOME WINNER_AWAY`) and `0x143800eb8` (`WIN DRAW LOSE`) are INFERRED to
  serve them by name.
- U4, U5, U7, U9, U10 and the `KONAMIID_API` reply format are not read. U6 is
  read (section 1.3).

Checked on the operator machine (static, no client): `pes-gamedata` reports
25,208 players, 20,170 assignments, 694 clubs, 1,047 managers and 21 myClub
managers from `download/dt80_700E_x64.cpk` (datapack 700), and 17,782
players from `dt10_x64.cpk` alone. The server builds its catalogue from that
install in under two seconds and logs `myclub catalogue loaded players=25208
clubs=694 managers=1065 datapack=700`.

## Evidence, and what this document adds to it

Already in the tree:

- `corpus/pes2021/reference/command-schema.txt`: what each command sends and
  the fields its reply decoder reads, with types. READ.
- `myclub-decoders.txt`: the nesting of
  122 myClub reply decoders, with the address of every key comparison. READ.
  Decoder addresses below are the `decode` start addresses from that file.
- `corpus/pes2021/reference/enum-tables.txt` and `enum-converters.txt`: every
  string enumeration the client builds. READ. Which field each table serves is
  READ where a converter is tied to the decoder's member offset, INFERRED by
  name otherwise.

New in this document, each re-checkable in minutes:

1. **The game's player database is plain data in files the operator already
   has.** `Data/dt10_x64.cpk` holds `common/etc/pesdb/*.bin`, each in a Fox
   Engine ESYS (zlib) wrapper that `tools/cpk-list.py --extract pesdb <dir>`
   already unwraps. They are not encrypted: `Player.bin` inflates to
   5,547,984 bytes with player names in clear text. READ. The live update
   packs in `download/dt80_*_x64.cpk` carry newer copies (`dt80_700E_x64.cpk`
   has a 1,724,196-byte compressed `Player.bin` against 1,227,684 in
   `dt10_x64.cpk`). READ.
2. **`Player.bin` is an array of 312-byte records**, 17,782 of them in
   `dt10_x64.cpk`: 5,547,984 = 17,782 x 312, every record's name lands at the
   same offset, and the u32 at `+0x08` is unique across all records (557 to
   1,073,878,823; 5,594 below 100,000, 10,080 in 100,000-199,999). READ for
   the record size and the uniqueness; that `+0x08` is the player id is
   INFERRED (it is the only unique field, and the first record's 557 sits on
   the record named `J.S. PARK`). Names sit at `+0x44` (Japanese), `+0x81`,
   `+0xbe` and `+0xfb` (READ, by inspection). `+0x14` to `+0x43` is a packed
   bit field; that it holds abilities, position and foot is INFERRED.
3. **`PlayerAssignment.bin`** is 16-byte records, 18,497 of them:
   `u32 entry, u32 player_id, u32 team_id, u16 packed, u8, u8`, at most 40
   per team. READ for the size and the counts; the field meanings are INFERRED
   (the second field matches `Player.bin` ids).
4. **`MyclubCoach.bin`** is 21 records of 192 bytes naming myClub's own
   fictitious managers (`ESPIMAS`, `VALENY`, ...), beside `MyclubTactics.bin`
   and `MyclubTacticsFormation.bin`. READ. `Coach.bin` (66,300 bytes) holds the
   licensed managers. So the manager catalogue, like the player one, has a
   local source.
5. **myClub's screen graph is in the client's data.** `Data/dt16_all.cpk`
   holds 616 flow files under `common/script/flow/Online/MyClub/`. READ. The
   ones this design leans on:
   - `ProcessJoinMode`: `0_newmode` -> `MenuDialogWelcomeMyClub` (new club),
     `1_continue` -> `MenuFeatureInfo` (existing club).
   - New club: hometown -> `MenuTeamSelectNewMode` -> name ->
     `ProcessGetDefaultCoachList` -> `MenuDefaultCoachSelect` ->
     `ProcessGetDefaultRentalList` -> `MenuDefaultRentalList` ->
     `ProcessCreateMyTeam` -> `ProcessGetMyTeamData`, whose `0_newmode`
     branch goes to `MenuDecideGameplayerList` -> `MenuDialogStartMyClub`.
   - `MenuMain` has 51 exits; the ones in scope are named per section below.
   - `MenuStoreCategoryList`: `0_coin` -> `ProcessBuyPesPointEula` (the coin
     store, real money) and `1_e_football_point` ->
     `eFootballPoint/MenuStoreList` -> `MenuProcurableList` ->
     `ProcessExchangeEFootballPoint`. **The in-game-currency store the client
     already has is the eFootball point exchange.** That is the Store this
     design hosts.
   - Match entry for every myClub mode passes a `ProcessCheckMatchSquad*` node
     whose exits are `0_squadedit`, `1_suspend_player`, `2_scout_sell`; the
     enum `NOERR, NOT_ENOUGH_PLAYER, INCLUDES_RENTAL, RED_CARD, CONTRACT`
     (`0x1438009a0`) is INFERRED to be that check's verdict. Online myClub
     (`08_rank_match`) continues to `Online/Quick/QuickProcessInit`, the quick
     match this server already runs; vs COM continues to
     `Online/CpuMatch/ProcessMaintenanceInfo`.
6. **`parameters` and `enhanced_parameters` are arrays of 32-bit integers.**
   The `CMD_GET_MYCLUB_GAMEPLAYERLIST` decoder at `0x141cafdf0` compares the
   key, then walks the value's elements (24-byte value slots, `add rbx,0x18`),
   converts each to an integer and appends it to a growable u32 array
   (`0x140243260`); `enhanced_parameters` at `0x141cafeae` is the same loop.
   READ. What the words mean and how many the client expects is not read.
   `rate_table` (`0x141cc68b2`) initialises the same kind of array
   (`0x14023ce20`); that it is an array is INFERRED.
7. **The eFootball point commands go to the `KONAMIID_API` URL kind**, and
   `CMD_RECV_MYCLUB_PRESENT` to `RECV_MYCLUB_PRESENT`. The request
   constructors load the kind's string right after the command's name:
   `CMD_EXCHANGE_E_FOOTBALL_POINT` at `0x141bc6f09`/`0x141bc6f6a`,
   `CMD_GET_E_FOOTBALL_POINT` at `0x141bce909`/`0x141bce96a`,
   `CMD_RECV_MYCLUB_PRESENT` at `0x141cef32e`/`0x141cef38d`. READ.
   `CMD_GET_EFP_MOST_RECENTLY_EXPIRED_POINTS` is INFERRED to use
   `KONAMIID_API` too (`0x141bdacda`). Both kinds are in the URL kind table at
   `0x143801ef8` (READ) and in neither of this server's URL lists today.
8. The command error table pairs `CMD_EXCHANGE_E_FOOTBALL_POINT` with
   `ERR_ENABLE_BUY_NUM` and `ERR_INSUFFICIENT_POINT`, and the eFootball point
   commands with `ERR_KONAMIID_MAINTENANCE` (READ as string neighbours;
   the pairing is INFERRED). `ERR_INSUFFICIENT_EFP_POINT` is in the myClub
   error table (`0x1438027f8`, READ).

Enumerations this design uses (all READ as tables; the field each serves is
INFERRED by name unless a converter is cited):

| Table | Values | Serves |
|-|-|-|
| `0x143801da0` | `PLAYER_RARITY_WHITE`, `_BRONZE`, `_SILVER`, `_GOLD`, `_BLACK` | `default_rarity`; converter `0x1410e1f8c` at member `+0x30` |
| `0x143801010` | `PES_POINT GP COACH AGENT SCOUT RENTAL_PLAYER ITEM UNIFORM PLAYER E_FOOTBALL_POINT` | `present_type`; converters `0x141014e07`, `0x14109f8da` |
| `0x1438017f0` | `RECOVERY_ONE RECOVERY_ALL EXTEND_PLAYER EXTEND_COACH TACTICS_TRAINING IMPROVE_TEAM_ADAPTABILITY_RATE IMPROVE_MANAGEMENT SPECIAL_TRAINING_COACH ADD_SKILL ADD_POSITION_APTITUDE` | `item_type` |
| `0x143801e48` | `SA_RANDOM_BOX SA_COMP_BOX SA_SINGLE TA_SINGLE` | agent `type` |
| `0x143801090` | `PROGRESS_CREATE_TEAM PROGRESS_MEMBER_CHANGE PROGRESS_CONTRACT_SPECIAL_AGENT PROGRESS_SCOUT_SETTING PROGRESS_INFO_MYCLUB PROGRESS_CONTINUE_MYCLUB` | `progress_status`, `status`, `next_status` |
| `0x143801778` | `TEAM NATION COUNTRY POSITION AGE ABILITY FOOT TACTICS HEIGHT SPECIAL TOP_AGENT SPECIAL_AGENT ABILITY_SKILL ABILITY_PLAYSTYLE ABILITY_PLAYSELECTION` | scout `skill_category` |
| `0x143800f28` | `DRAW_CARD_CATEGORY_MAIN _SUB1 _SUB2` | agent draw categories (`main`, `sub1`, `sub2`) |
| `0x143801238` | `BUY FREE` | `pes_point_type` |
| `0x143802a18`, `0x143802a90` | `PES_POINT GP PLAYER ... SQUAD`; `REWARD SIGN TRADE DISMISS CONSUMPTION ...` | history `data_type`, `history_data_kind` |
| `0x143801898` | `RECV_PRESENT PLAY_VSCOM_MATCH ... PERFECT_TEAM_SPIRIT` (24) | `achievement_category` |
| `0x143801ce8` | `VERYEASY EASY NORMAL HARD VERYHARD HARDEST LEGEND` | `cpu_level` |
| `0x143801660` | `HOME AWAY` | `side` |
| `0x1438013d8`, `0x143801cb8` | `NONE YES NO`; `NO YES` | every `is_*` text flag |

## The economy, in one page

Everything below is CHOSEN except where a field name pins it.

- **Currencies.** Three balances per player: **GP** (`gp`), **coins**
  (`pes_point`, the client's name for myClub Coins) and **eFootball points**
  (`e_football_point_num`). Coins are only ever granted free: the server keeps
  the bought/free split the client reads (`pes_point_buy`, `pes_point_free`,
  `CMD_GET_MYCLUB_INCREASED_COINLIST`) and the bought side is always 0.
- **Cards.** A player card is an instance of a catalogue entry: a
  `gameplayer_id` from the game's own database (or an operator-defined variant
  of one), plus per-instance state the server owns: a unique id, level and
  experience, contract matches left, games, goals, assists, average rating,
  protected flag, rental expiry, an added skill. Manager cards likewise, from
  `Coach.bin` or `MyclubCoach.bin` ids.
- **Ways in.** Agents (draw from an operator pool with operator rates, paid in
  GP or coins), scouts (consumable filters that narrow a draw), the manager
  market, rentals, presents (login bonus, achievements, match rewards,
  operator grants), the eFootball point store, trades of duplicates.
- **Ways out.** Selling (GP back), contract expiry, release.
- **Sinks.** Contract renewal (GP or coins), agent draws, managers, items.
- **Sources.** Matches (GP, optionally coins and eFootball points), login
  bonus, achievements, operator grants, sales.

## 1. Command by command

Columns: **Sends** is the request's fields beyond `msgid, rqid, svrtype,
client` (schema, READ). **Reads** is the reply's fields beyond `msgid, rqid,
result`, nested as the decoder walks them (READ, decoder address). **Answer**
is what this design sends and from where. **CHOSEN** lists the values the
operator configures (section 3 has the keys).

Two record shapes recur and are defined once:

**The card record** (`gameplayer`, element of every `gameplayer_list`; READ,
`0x141cae580`): `gameplayer_unique_id, gameplayer_id, games, goal, assist,
tiredness, contract_term, gameplayer_cost, rating, concept{transition_counter,
transition_possession, build_up_long, build_up_short, attacking_area_side,
attacking_area_center, mobility_fix, mobility_float, defence_type_forecheck,
defence_type_retreat, press_rule_net_defence, press_rule_seal_off,
first_df_aggressive, first_df_safety}, is_rental, is_subscription, sell_gp,
contract_gp, contract_pes_point, uniform_number, player_level_need_exp,
level_info{level, level_limit, exp_total, exp_current_level,
exp_to_next_level, parameters[], enhanced_parameters[], add_skill_id},
is_protected, redcard_info_list[{redcard_game_kind, mcountLeft}],
default_overall, default_rarity, team_id, nation_id`.

Rendered from the instance and the catalogue:

| Field | From | Grade |
|-|-|-|
| `gameplayer_unique_id` | instance id, allocated by the server | CHOSEN: per-player sequence from 1 (see unknown U4) |
| `gameplayer_id` | catalogue entry's database id | READ id space (`Player.bin` `+0x08`, INFERRED as id) |
| `games`, `goal`, `assist` | instance counters, from match reports | CHOSEN accounting |
| `tiredness` | 0 | CHOSEN |
| `contract_term` | instance, matches left times 90 | READ unit: every screen divides it by 90 (loan list `contractPeriod_value` `0x140d36336`, squad panel `matchesLeft_value` `0x140df55be`, sort `0x140ddc3c8`, the "contract for %d games" message `0x1413d9f27`) and the expiry check is `contract_term < 90` (`0x14102f719`, `0x14102ffee`, `0x140ddedd4`, `0x1413d3642`), so 10 matches go out as 900; a card sent with 10 showed "Contract Duration 0" and the expired mark |
| `gameplayer_cost` | from overall | CHOSEN table, `cost_by_overall` |
| `rating` | instance mean of `CMD_SEND_MYCLUB_MATCH_RATING` ratings | CHOSEN; scale of the reported value unread, sent back as received |
| `concept{...}` | left out | CHOSEN; the decoder keeps its default |
| `is_rental`, `is_subscription` | instance; subscription always `NO` | CHOSEN |
| `sell_gp`, `contract_gp`, `contract_pes_point` | price tables by rarity and level | CHOSEN |
| `uniform_number` | squad numbers already stored (`pes2021.myclub.numbers`) or the database's | INFERRED source |
| `level_info.level`, `level_limit`, `exp_*`, `player_level_need_exp` | instance experience over a level curve | CHOSEN curve |
| `level_info.parameters`, `enhanced_parameters` | the 108 values of the player's `Player.bin` record, sent only for a card a Position Trainer changed; left out otherwise, which gives the same values from the client's own record | READ (U1, "The 108 parameters") |
| `level_info.add_skill_id` | instance, set by `CMD_USE_MYCLUB_ADD_SKILL_ITEM` | CHOSEN |
| `is_protected` | instance | CHOSEN accounting |
| `redcard_info_list` | left out (no suspensions) | CHOSEN |
| `default_overall` | extracted overall (section 4) or operator override | CHOSEN formula, U2 |
| `default_rarity` | bands over `default_overall` | CHOSEN bands |
| `team_id`, `nation_id` | `PlayerAssignment.bin`, `Player.bin` | INFERRED fields |

### Manager ids and tactics, read from the client

Read statically from `PES2021.exe` (headless Ghidra over the retail file)
after a live client showed a default list of `coach_id` 6..27 with blank
names, except 8, shown as ALEXANDRE GAMA (`Coach.bin` id 8), and every row
with formation 4-2-3-1. OBSERVED, then READ:

- **The client keeps one manager table and both files feed it.** The pesdb
  loader `0x141265350` loads `Data/.../pesdb/*.bin` by index into the table
  of names at `0x1434e46e0` and record sizes at `0x1428c5a70` (`Coach.bin`
  index 3, 100 bytes; `MyclubCoach.bin` 12, 192; `MyclubTactics.bin` 13, 12;
  `MyclubTacticsFormation.bin` 14, 12). `0x1414f7ed0` appends each
  `Coach.bin` manager to the in-memory table (600-byte entries at
  `+0xc4ca0c`, count at `+0xd0bcf0`) under its own `+0x00`. `0x1414f91f0`
  appends each `MyclubCoach.bin` manager under `+0x00 | 0x80000`: it passes
  the id through `0x1414c3560`, which is `bts ecx,0x13; mov eax,ecx; ret`.
  READ. The table is sorted afterwards and `0x1414c09b0` looks a `coach_id`
  up in it; an id it does not hold returns the empty entry at `+0xd0ba90`
  (blank name, default formation), which is the observed blank row.
- **So a myClub manager's `coach_id` is its file id with bit 19 set**: ESPIMAS
  (`+0x00` = 6) is 524294, ROLDAN (27) is 524315. A bare 6..27 names nobody,
  except 8, 19 and 24, which are `Coach.bin` ids of licensed managers. READ.
- **Names.** For a `Coach.bin` manager the client copies `+0x36` (`+0x08` when
  the language is Japanese); for a `MyclubCoach.bin` manager `+0x64` (`+0x36`
  when Japanese), and `+0x64` repeats `+0x08` in all 21 records. An empty name
  becomes `NoName%.06d`. READ (`0x141ef6710`, `0x1414f91f0`).
- **`+0x04` of either file is not an id.** Its low nine bits are looked up as a
  country (`& 0x1ff`, checked against the country list, `0x1414f91f0`) and
  bit 15 and `+0x06` bit 0 are flags. READ for the use; what the flags mean is
  not read.
- **Formations are local.** `0x1414f91f0` keys `MyclubTactics.bin` (12-byte
  records) on the bare `MyclubCoach.bin` id and `MyclubTacticsFormation.bin`
  (12-byte records) on the tactic, and builds each manager's two formations
  (offensive, defensive) from them. READ for the keys; the field meanings are
  not settled.
- **What the screens take from a reply.** `0x14101d1a0` turns an element of
  `default_coach_list` or `market_coach_list` (the 0xd8-byte record
  `0x141d99ce0` fills: `coach_id` `+0x00`, `gp` `+0x04`, `pes_point` `+0x08`,
  `overall` `+0x0c`, the two concepts `+0x10`/`+0x40`, `formation_data`
  `+0x70`, `is_locked` `+0x90`, `management` `+0xb0`, `adaptability_rate`
  `+0xb4`, `is_use_variable_formation` `+0xb8`) into what the screen shows:
  `coach_id`, `overall`, `management`, `adaptability_rate`, the prices and
  `is_locked` come from the reply. When `formation_data` is empty, both
  formations are copied from the table entry for `coach_id`; only a non-empty
  `formation_data` is decoded (base64, `0x14185c790`, into a 0x420-byte
  buffer of 33 12-byte slots and a tail `0x1410132e0` reads), and only then
  are the two concepts applied (`0x14101d540`). `0x14101cb80` does the same
  for a held manager's record, and also treats a `team_id` of 0 as a default
  and a `nation_id` of 0 or 0xffff as 0xffff. READ.

So the server sends the client's `coach_id` and leaves `formation_data` and the
concepts out: the client then shows the manager's real name and formations.
What a well-formed `formation_data` blob holds beyond the slot layout above
is not read, and nothing here needs it.

Not found: which managers Konami's server offered a new club. The client's
data has no list of them (the default list is the reply's), so the default
of every `MyclubCoach.bin` manager stays CHOSEN.

### The starter loan

OBSERVED on a live client: with `CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST`
answered by a bare `NOERR`, the client shows `C_CBDP_0112` and takes
`ProcessGetDefaultRentalList`'s `0_error` exit to `ProcessCreateMyTeam`, so the
club is created without a loan. The post-creation tutorial on the squad screen
then asks for a reserve "who plays at the same position" with a blank name,
opens an empty reserves list, and confirming on it ends the process with no
dialog. So a new club must hold a card outside its 18.

READ: the list's decoder `0x141da7cf0` nests a full card under `gameplayer`
beside `gp`, `pes_point`, `open_date` and `close_date` (numbers). The create
request's builder `0x141d96420` writes `rental_gameplayer_id` from the u32 that
`0x1411086f0` takes from the same new-club object `0x1413d9d80` reads in its
first state, where it is looked up with `0x1414c0e40`, the lookup into the
client's player table (0x17c-byte entries). So `rental_gameplayer_id` is a
`gameplayer_id`. INFERRED: the builder's fields sit 0x118 below where
`0x1411086f0` stores them (`base_team_id`, `coach_id` and
`rental_gameplayer_id` at `+0x230..+0x238`), a match by order and type rather
than a read pointer. Which element field the menu copies
into it is not read, which is why an offer's `gameplayer_unique_id` is set to
its `gameplayer_id` (CHOSEN): either reading names the same player.

The server offers `starter.rentals` and, on `CMD_CREATE_MYCLUB_TEAM`, grants
the chosen one as a loan card (`is_rental` `YES`, `starter.rental_contract`
matches) after the 18 and outside the squad. No choice, a choice not offered,
or one the squad already holds (a player can be in a club and a national side)
falls back to the first offer the squad does not hold, so every new club has a
reserve. CHOSEN. A loan cannot be sold (`ERR_REFUSED`) and goes back when its
contract runs out, as before.

**The loan is a goalkeeper** (2026-10-05). OBSERVED: a new club whose loan was
a CMF (Oxlade-Chamberlain) came out of the tutorial with him at index 0 of
the squad's `member_list`, shown in the goalkeeper's slot rated "GK 40", and
its keeper gone from the squad; the client's `CMD_SET_MYCLUB_SQUAD_GAMEPLAYER`
carried the loan (uid 19) where the keeper (uid 1) had been. READ: the
tutorial's squad screen (`0x140e18790`) walks the squad's cards, reads each
one's parameter 0 through `0x1414cc040` (the registered position,
`pes_gamedata::pesdb::REGISTERED_POSITION`), selects the card whose position
is 0 (GK) and names him in text `0x2260143`, "You can choose to swap players
in your Squad. For example, select %s, who plays at the same position". So the
swap is always with a goalkeeper, and INFERRED from "the same position", the
loans offered were goalkeepers. Which list the screen walks, and so which of
two keepers it names, is not read.

So the offers are goalkeepers: by default, from each of the first five
starter clubs, the first goalkeeper past its 18 in squad order (CHOSEN); a
configured `starter.rentals` entry that is not a goalkeeper is refused at
start-up. A `member_list` is the lineup in order: the first 11 start in the
formation's slots, index 0 the goalkeeper's, and the rest are the bench
(OBSERVED in the run above). A club's own squad order already has a keeper
first (READ: order 0 is a goalkeeper in all 692 clubs of `dt80_700E` with 18
or more players), and a starter drawn from a pool now puts a goalkeeper first
and any other keeper drawn at the end of the bench (CHOSEN).

The dialog that preceded it, "The following squads have been updated using
the latest available data" (text `0x22602d3`), is not about this squad. READ:
the myClub entry sequence (`0x1413de360`, state 0xb) builds its list from six
fixed ids (`0x14289f7f0`: 1349650-1349654 and 9999999, Steam DLC app ids by
their shape, INFERRED) for which `0x141ae8fc0` answers yes, and shows it once
per session outside the tutorial.

**The manager record** (`coach`, `coach_list[]`; READ, `0x141d94110`,
`0x141c6e6e0`): `coach_unique_id, coach_id, contract_term,
offensive_main_concept{12}, defensive_main_concept{12}, formation_data (text),
overall, management, adaptability_rate, sell_gp, contract_gp,
contract_pes_point, current_point_division, current_point_sim,
current_point_vscom, is_use_variable_formation, is_coach_texture_use, team_id,
nation_id`. The two concepts and `formation_data` are the manager's tactics.
A manager record leaves them out, and the client takes the formations from
its own entry for `coach_id` (READ, above).

**The present record** (`present`, element of `present_list`,
`login_bonus_list`, `special_match_bonus_list`, `agent_bonus_item_list`,
`cloud_bonus`, achievement milestones; READ, `0x141c62cd0`): `present_id,
name, name_jp, title, body, entity_id, grade, skill{skill_category, skill_id},
type, player_level, contract_term, team_id, present_type, item{item_type,
item_variation, item_effect_arg, count, pes_point_price}, receipt_deadline,
count`. `present_type` selects what `entity_id`/`count`/`item` mean (INFERRED):
`PLAYER` -> `entity_id` is a `gameplayer_id`, with `player_level` and
`contract_term`; `COACH` -> a coach id; `GP`, `PES_POINT`,
`E_FOOTBALL_POINT` -> `count` is the amount; `ITEM` -> `item`; `SCOUT` ->
`skill` and `grade`.

### 1.1 Entry and the new club

| Command | Sends | Reads | Answer | CHOSEN |
|-|-|-|-|-|
| `CMD_GET_MYCLUB_USER_INFO` | `pid` | `0x141dade20`: `gp, pes_point, progress_status, team_name, team_name_short, base_team_id, team_name_commentary_id, user_team_*, norma_point_division/sim/vscom, home_town{nation_id,label,name}, add_uniform_list, select_add_uniform_id, is_iconic_moment_view` | Today's team fields, plus the wallet's `gp` and `pes_point`, and `progress_status`: `PROGRESS_CREATE_TEAM` with no team, the stored status otherwise | starting wallet; the status sequence (U5) |
| `CMD_SEND_MYCLUB_PROGRESS_STATUS` | `status` | `0x141db6580`: `next_status` | Store `status`; answer `next_status` = the next value of table `0x143801090`, `PROGRESS_CONTINUE_MYCLUB` at the end | the sequence (U5) |
| `CMD_GET_MYCLUB_DEFAULT_COACHLIST` | `pid` | `0x141d99ce0`: `default_coach_list[{coach_id, gp, pes_point, overall, offensive/defensive_main_concept, formation_data, is_locked, management, adaptability_rate, is_use_variable_formation}]`, `default_coach_list_num` | The operator's starter managers by the client's `coach_id`, `gp`/`pes_point` 0, `is_locked` `NO`, no `formation_data` | `starter.coaches` (default: every `MyclubCoach.bin` manager, `+0x00 \| 0x80000`) |
| `CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST` | `pid` | `0x141da7cf0`: `rental_gameplayer_list[{gameplayer: card, gp, pes_point, open_date, close_date}]`, `_num` | The operator's starter loans, each a card with `is_rental` `YES`, `contract_term` `starter.rental_contract`, `gameplayer_unique_id` equal to its `gameplayer_id` (no instance yet; CHOSEN), `gp`/`pes_point` 0, `open_date` now and `close_date` 30 days on (Unix seconds INFERRED, length CHOSEN) | `starter.rentals`, goalkeepers only (default: the first goalkeeper past the 18 of each of the first five starter clubs, CHOSEN; see "The loan is a goalkeeper") |
| `CMD_CREATE_MYCLUB_TEAM` | `team_name, team_name_short, base_team_id, coach_id, rental_gameplayer_id, is_check_team_name(_short), is_coach_texture_use, team_name_commentary_id, home_town{nation_id,label,name}` | `0x141d972a0`: `result` alone | Today's team record, plus: create the wallet with the starting balances, grant the chosen manager, the **starter squad**, and the chosen loan as a card outside the squad (a reserve); create squad 1 holding the 18 and make it the main squad; status `PROGRESS_MEMBER_CHANGE` | starter wallet; `starter.squad` (section 3) |
| `CMD_GET_MYCLUB_IS_FIRST_MEMBERLIST`, `CMD_GET_MYCLUB_IS_FIRST_AGENT_MULTIPLE` | `pid` | `0x141db85c0`, `0x141db75a0`: `is_first` | `YES` the first time, `NO` after; one flag each in the wallet record | none |
| `CMD_GET_MYCLUB_MAINMENU_INFO` | `pid` | `0x141c14030`: `com_countWin_num, com_match_num, cpu_level, oppo_level, weekly_group_rank(_total_num), rank(_total_num), rank_coach(_total_num), present_num, scount_num, staff_num, is_free_enable, is_coop_enable, game_result_wdl[{team_id, game_result}], is_auction_state_changed, achievement_info{...}, agent_panel_file_info, liveevent_panel_file_info, matchday_emblem_info` | Counts from the player's records: `present_num` (unclaimed presents), `scount_num` (scouts held), `staff_num` (trainers), vs-COM counters, `achievement_info` from achievement state; `is_free_enable` and `is_coop_enable` `YES`; ranks, panels and emblem info left out | `cpu_level` starts at `NORMAL` |
| `CMD_GET_MYCLUB_SERVER_ENV` | `get_club_edition_list` | `0x141cd0020`: `license_out_player_list, license_out_coach_list, market_scout_list[scout], is_all_club_edition_set` | `market_scout_list` from the operator's scout market; licence-out lists left out | `[[myclub.scout_market]]` |
| `CMD_GET_MYCLUB_FEATURE_PLAYER_LIST` | `pid` | `0x141c7cb20`: `gameplayer_list, hold_gameplayer_list` (and counts); element nesting unread | Left as today (`result` alone) until its elements are read | none |
| `CMD_GET_MYCLUB_LEGEND_GAMEPLAYERLIST` | `pid` | `0x141cea170`: `gameplayer_list[card]` | The player's cards whose catalogue entry is tagged `legend` | catalogue tags |

The starter squad is the first thing the new player sees
(`MenuDecideGameplayerList`), and every match entry checks the squad, so it
must hold at least 11 cards with contracts left (INFERRED from the
`NOT_ENOUGH_PLAYER` verdict).

### 1.2 Owned cards and squads

| Command | Sends | Reads | Answer | CHOSEN |
|-|-|-|-|-|
| `CMD_GET_MYCLUB_GAMEPLAYERLIST` | `pid` | `0x141cae580`: `gameplayer_list[card], gameplayer_list_num, gameplayer_list_max, main_edition_gameplayer_list[card], _num` | Every owned card rendered; `gameplayer_list_max` = the inventory cap; the edition list left out | `inventory_max` 300 |
| `CMD_GET_MYCLUB_MAIN_SQUAD` | `target_pid` | `0x141c1f8e0`: `squad{...}, gameplayer_list[card], coach_list[manager], team_name, base_team_id` | Today's `squad`, plus the cards and managers the squad references, rendered, and the team name and base club | none |
| `CMD_GET_MYCLUB_SQUADLIST` | `pid` | `0x141ccaf20` | As today; members come back as the client sent them | none |
| `CMD_SET_MYCLUB_SQUAD_GAMEPLAYER` | `squad_id, member_list[...], ...` | `result` | As today, plus a check that every `gameplayer_unique_id` is owned (`ERR_PLAYERNOTEXIST` otherwise) | none |
| `CMD_GET_MYCLUB_GAMEPLAYER_EXPERIENCE` | `pid` | `0x141ca6fa0`: `exp_list[{gameplayer_unique_id, exp_match, exp_info_prematch{level_info}, exp_info_postmatch{level_info}}]` | The experience the last match added to each card that played, from the match record kept at result time | `exp_per_match` |
| `CMD_SELL_MYCLUB_GAMEPLAYER` | `gameplayer_unique_id_list, is_use_cloud_match` | `0x141d22860`: `gain_gp, gp` | Remove the cards (refuse protected ones and those in a squad), credit `sell_gp` each | sell prices |
| `CMD_SET_MYCLUB_PROTECTED_ENABLE` / `_DISABLE` | `gameplayer_unique_id_list` | `result` | Set or clear the flag | none |
| `CMD_GET_MYCLUB_HISTORYLIST` | `start_index` | `0x141bc53c0`: `myclub_history_list[{date, history_data_kind, history_data_in{data_type, entity_id, count, name, item_data}, history_data_out{...}}], _num, index, myclub_history_list_total` | The ledger, newest first, a page from `start_index` | `history_keep` 100, page 20 |
| `CMD_GET_PLAYER_PARAMETERLIST` | `player_list[{gameplayer_unique_id, gameplayer_id}], is_equalization` | schema only: `param_playerlist[{gameplayer_id_info{gameplayer_unique_id, gameplayer_id}, parameters}], is_cost_over` | `result` alone: its sender and handler were not found (no command object or process names `CmdGetPlayerParameterlist`; that is not proof it is never sent, because class names are sometimes abbreviated: the eFootball League main menu's command object is `CommandObjectCmdGetPesLgMainMenuInfo`) | none |
| `CMD_GET_OFFMODE_PLAYER_PARAMETERLIST` | `home_player_list, away_player_list, is_equalization` | `home_param_playerlist[...], away_param_playerlist[...]`; READ: sent by the match menu (`MatchMenu`, `0x140aa4980`), handler `0x1410237b0` applies each element's 108 `parameters` to the match slot of the same index | Built 2026-10-05: one element per requested player in request order; a card of the asker's that a Position Trainer changed carries its 108 values, every other none (the client keeps its own record) | none |

### 1.3 Agents (signing players)

An agent is an operator-defined draw: a pool of catalogue entries, rates per
rarity, a price, and a type from table `0x143801e48`. The flow is
`MarketAgent/MenuMarketAgentCategoryList` -> `0_box`
(`ProcessGetMarketAgentBox`) or `1_single` (`MenuMarketAgentSingle`, whose
exits are `0_buy_pack`, `1_use_pack`, `2_draw_rate`, `3_subscription`). READ.

What the agent screens need from `CMD_GET_MYCLUB_MARKET_AGENTLIST`, READ from
the converter that turns each element into the 0xe0-byte record the menus
use (`0x141013980`) and from the menus:

- **The tile.** `MenuMarketAgentSingle` lists the agents whose `type` is the
  chosen category (`+0x4c`, the index in `0x143801e48`) and draws a buy tile
  for one only when `gp` or `pes_point` is nonzero **and**
  `is_buy_gp_pes_point` is `YES` (`+0x75`), and a token tile when its
  `token_list` is not empty (`0x140cff310`). An agent sent without the flag
  and without tokens has no tile: the page is empty, with no name and no
  price, and nothing can be selected. That is what the new-club tutorial
  showed after `PROGRESS_MEMBER_CHANGE`.
- **Confirm.** On a buy tile whose `is_draw_checked` (`+0x74`) is not `YES`,
  Confirm opens a dialog that sends the player to the draw rates instead of
  buying (`0x140cfeec0`, dialog text `0x22602b7`, its second button the
  `draw_rate` event in `0x140cfea20`).
- **The tutorial.** The new-club step after the squad swap,
  `PROGRESS_CONTRACT_SPECIAL_AGENT`, opens this list with the tutorial
  `tutorial_myClubAgentList_0`, whose entry names the action `draw_rate`
  (table built at `0x1401d3f60`; that it is the only action the step
  permits is INFERRED from the main menu's entries, which name one item each; the text is "This time, we'll use a Special
  Agent to sign the player ... press X to learn more about the Agent" and
  then "An Agent's profile explains which players can be signed and the
  chances of signing them", English text pack `dt20_eng_x64.cpk`). X
  (Profile) on the tile is the way forward (INFERRED, as above). The
  tutorial names a Special Agent, `SA_SINGLE`.
- **Name and art.** The tile prints `name` (`name_jp` when the language is
  Japanese, `0x140cff2c0`) and the type's own icon (`specialAgentPack` for
  `SA_SINGLE`). The category tile's picture is downloaded from
  `banner_file_info` (`0x140d1a400`); without one it shows its default
  image, marked inactive, which is cosmetic: the category decides on any
  agent of the type (`0x140d19820`).
- **Other fields.** `+0x6c` `get_player_num` (the number plate, shown at 2
  or more), `+0x78` `pes_point`, `+0x7c` `gp`, `+0x80`/`+0x84`
  `agent_end_time`/`agent_token_end_time` (the time-remaining label).
- **The time-remaining label** (`0x140cff900`). `agent_end_time` (or
  `agent_token_end_time` on a token tile) is Unix seconds, compared with the
  client's clock (`0x141164e90`), the remainder clamped at 0: the label
  prints days and hours (text `0x2300332`), hours and minutes
  (`0x2300333`), or, under an hour, `0x2300300`, and is hidden at 365 days
  or more. READ. An agent sent without the field showed "Ends in: 0
  min(s)" (OBSERVED). Nothing on the Status Check reads it.
- **Status Check** (`MenuEstimateMarketAgentPay`, class
  `OnlineMyClubEstimateInfo`, vtable `0x1426cd318`, constructor
  `0x140bd49d0`; its AgentPay factory `0x140bd4c60` is kind 0, the first of
  ten estimate screens). The buttons are set in `0x140bd63a0` from
  `0x140bd5160(screen, {what, currency})`: what 0 is the balance (GP
  `0x14104b220`, coins `0x14104b310`, both from the user info), what 1 the
  price, for kind 0 the selected agent's record (`+0x390` of the myClub
  data, looked up with `0x141035780`): `+0x7c` `gp` for GP, `+0x78`
  `pes_point` for coins. READ:
  - Pay with GP: enabled when the GP price is not 0 and the balance covers
    it.
  - Pay with myClub Coins: enabled when the coin balance covers the coin
    price, so a coin price of 0 is enabled on an empty wallet.
  - Buy myClub Coins: enabled.
  - Then, when `0x14101ca00` holds, Pay with GP (for an agent) and Buy
    myClub Coins are disabled. `0x14101ca00` is "in the myClub tutorial":
    the myClub flag at `+0xb0` of the online context and `progress_status`
    one of `PROGRESS_MEMBER_CHANGE` to `PROGRESS_INFO_MYCLUB` (the value the
    user info converter `0x14110cf60` stores through `0x1414e0560` at `+8`
    of the object `0x141962b30` returns; the test is `status - 1 < 4`).
  So during the tutorial an agent can only be paid for in coins, which is
  why a new club (100,000 GP, 0 coins) saw all three disabled on a 100-coin
  agent. The tutorial's "without spending any myClub Coins" fits an agent
  whose coin price is 0; what Konami listed for it is not known.

This server sends `agent_end_time` on every agent: its `closes`, or the end
of the current `agent_market_days` period counted from the Unix epoch
(CHOSEN, 7 days, so a week ending Thursday 00:00 UTC; the agent stays open
after it and the next period starts). It offers the tutorial agent
(`[myclub.tutorial_agent]`, CHOSEN: id 900001, "Special Agent",
`SA_SINGLE`, one draw from the starter pool or the starter clubs' players at
equal weight per rarity, `gp` 10000 so the tile is drawn, coin price 0,
one use) alone while the player's `progress_status` is
`PROGRESS_CONTRACT_SPECIAL_AGENT` or `PROGRESS_MEMBER_CHANGE` and the agent
is unused. The squad step counts too because the tutorial's Squad Management
step has a Skip (Y) that sends no `CMD_SEND_MYCLUB_PROGRESS_STATUS`
(OBSERVED 2026-10-07): the client then asks for "an Agent from the list"
while the server still holds the squad step, and with only the configured
agents, whose GP and coin buttons the client disables in the tutorial, the
player could neither sign nor leave. After the use,
the list is the configured market again. `CMD_USE_MYCLUB_AGENT` accepts the
tutorial agent with `use_pes_point` `YES` at price 0 and charges nothing;
any other zero price stays `ERR_REFUSED`.

This server sends `is_buy_gp_pes_point` `YES` for every agent with a price,
and `is_draw_checked` `YES` once the player has asked for that agent's draw
rates (CHOSEN, kept in the `agents` record as `checked`), so the dialog asks
once. `CMD_GET_MYCLUB_AGENT_DRAW_RATE` answers `main{rate_table,
rate_player_num}`: both lists of integers (READ, decoder `0x141cc68b2`), five
entries read by the screen (READ, `0x140cfbfc0`, `0x140cfc110`), in rarity
order white to black (INFERRED, table `0x143801da0`). The screen divides a
`rate_table` entry by 100 and by 10.0 and prints one decimal, shows 1 to 99
as 0.1%, and hands any shortfall from 1000 to the first rarity with a rate
(READ, `0x140cfc110`), so 100000 is 100%; the agent's weights are scaled to
100000 in steps of 100. `rate_player_num` counts the pool's players of each
rarity the agent can draw. `sub1` and `sub2` are left out.

| Command | Sends | Reads | Answer | CHOSEN |
|-|-|-|-|-|
| `CMD_GET_MYCLUB_MARKET_AGENTLIST` | `pid` | `0x141c38f70`: `market_agent_list[{agent{agent_id, name, name_jp, target_level, type, token_list[{level,count}], token_list_num, bgm_id, uniform, get_player_num, is_draw_checked, is_buy_gp_pes_point}, pes_point, gp, agent_end_time, agent_token_end_time, banner_file_info{filename, hash_str}, skill{...}, limit_count, use_count}], _num, market_subscription{...}` | One element per configured agent open now, or the tutorial agent alone at `PROGRESS_MEMBER_CHANGE` or `PROGRESS_CONTRACT_SPECIAL_AGENT` until used; `is_buy_gp_pes_point` `YES` when it has a price, `is_draw_checked` `YES` once its rates were asked for; `agent_end_time` its `closes` or the rotation's end; `use_count` from the player's record; banner and subscription left out | every agent field, the rotation, the tutorial agent |
| `CMD_GET_MYCLUB_AGENT_DRAW_RATE` | `agent_id` | `0x141cc63e0`: `main{rate_table, rate_player_num}, sub1{...}, sub2{...}` | The agent's rates per rarity scaled to 100000 and the pool's players per rarity, white to black; marks the agent's rates as checked; an unknown or closed agent is `ERR_REFUSED` | rates, the refusal |
| `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST` | `is_top_agent, agent_id, is_subscription` | `0x141d9e740`: `gameplayer_list[{gameplayer_id, level_limit, team_id, is_draw}], _num` | The agent's pool; `agent_id` 0 (the Contract tab's Full Player List, see below) every open agent's players once, top agents left out | pool filters, what 0 lists |
| `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_RARITY` | `rarity` | `0x141dbb1b0`: same | The trade pool (section 1.8) for that rarity | trade pool |
| `CMD_GET_MYCLUB_AGENT_BOX_INFO` | `agent_id` | `0x141c45a10`: `agent_info{agent_info{...as above}, box_size, box_pack_num, reset_remain_count, main/sub1/sub2_player_rarity_info{rarity,count}, is_use_reset}` | For a box agent (`SA_RANDOM_BOX`, `SA_COMP_BOX`): the player's box state; a box is a fixed multiset drawn without replacement | `box_size`, box contents, resets |
| `CMD_USE_MYCLUB_AGENT` | `agent_id, use_pes_point, use_token, use_token_level` | `0x141c90000`: `gameplayer_list[card], _num, agent_bonus_item_list[present], pes_point, gp` | Charge the agent's price in coins (`use_pes_point` `YES`) or GP (the tutorial agent: 0 coins, once); refuse with today's `ERR_INSUFFICIENT_PES_POINT`/`ERR_INSUFFICIENT_GP` when short, `ERR_TOOMANYRECORDS` when the inventory is full; draw `get_player_num` cards, add them, answer the new cards and balances | price, rates, `get_player_num` |
| `CMD_RESET_MYCLUB_AGENT_BOX` | `agent_id` | `0x141cfd150`: `result` | Refill the player's box, counting a reset | `box_resets` |

The draw is CHOSEN: pick a rarity by the configured weights, then a uniform
entry of that rarity from the pool, repeat. The random source is the server's
own; there is nothing to match.

### 1.3a The Contract tab's Full Player List

READ: Y on the myClub menu's agent tile (`MyClubMainMenuChoiceAgent`, vtable
`0x1427b6658`, built at `0x140e21160`; hint "Full Player List" `0x230017e`
at `0x140e24a30`) leaves the menu by its `gameplayerlist` exit. The
procurable request takes `agent_id` from the myClub agent state's `+0x390`
(`0x141109b50`), `is_top_agent` `YES` when that agent's type is
`TA_SINGLE` (`+0x4c == 3`), and `is_subscription` from `+0x394`. Only the
agent list screen writes `+0x390` (`0x140cfeec0`, `0x140cfeff0`,
`0x140d19820`), so from the menu `agent_id` is 0. With 0 the reply handler
(`0x141109cf0`) fills a second list (`+0x8b0`) besides the usual one
(`+0x8d0`); `OnlineMyClubGetProcurableGameplayerList` (`0x1413e1aa0`) shows
"No content available" (`0xce010d`) when `+0x8d0` is empty
(`0x1413e6a10`), which is what an unknown agent's empty pool gave.
INFERRED: 0 asks for every agent's players. This server answers the open
agents' pools together, each player once, at most 500, without the top
agents (`TA_SINGLE`), which have their own tile (`topAgent`).

Live check: myClub > Contract, Y on the agent tile lists the configured
agents' players; with only the default agent configured, its pool.

### 1.4 Scouts and auctions

Built 2026-10-02 (`crates/pes-era-keyvalue/src/pes2021_myclub_scouts.rs`).
Read from the client:

- **The record.** A scout is `{agent_id, skill{skill_category, skill_id},
  grade, count, rate{rate_table, rate_player_num}, target_level, sell_gp}`
  (READ, decoder `0x141c53240`). The scout list handler (`0x1410bdba0`)
  converts each element with `0x1410153c0`, which keeps `agent_id`, the
  category, `skill_id`, `grade`, `count`, `target_level` and `sell_gp` and
  drops `rate`, and skips an element whose `count` is 0. This server sends no
  `rate` and no `target_level` (not read).
- **The key.** A held scout is found by `agent_id` and `grade` (READ, lookup
  `0x141032910`, removal `0x141032730`). `agent_id` -1 is a scout the player
  does not hold: the set screen shows it as a simulation, `test_on` (READ,
  `0x140d21fd0`), and the procurable request builds it from its category and
  `skill_id` (READ, `0x14110a300`).
- **The categories.** `skill_category` is compared against the table at
  `0x143801770` through getter `0x141b9f970` (READ, converter
  `0x141015430`). Its index 0 is `LEAGUE` (READ, the initializer's store at
  `0x14021c330`, name `0x142adf3c4`), which `enum-tables.txt` misses: its
  line `0x143801778` starts at index 1. So the order is `LEAGUE TEAM NATION
  COUNTRY POSITION AGE ABILITY FOOT TACTICS HEIGHT SPECIAL TOP_AGENT
  SPECIAL_AGENT ABILITY_SKILL ABILITY_PLAYSTYLE ABILITY_PLAYSELECTION`.
- **`skill_id` (U7, in part).** The specialist-field label (`0x141018ca0`)
  looks a `TEAM` scout's `skill_id` up as a club (shifted left 14 into
  `0x1414c1120`) and prints the club's name, and a `COUNTRY` scout's as a
  country (`0x1414c0ba0`, 0xffff is none); every other category is a fixed
  table of `{category, skill_id, text}` with 0xa6 entries (positions, age
  bands, leagues, regions and so on). That the club lookup takes `Team.bin`'s
  id is INFERRED.
- **Requests.** `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT`,
  `CMD_USE_MYCLUB_SCOUT` and `CMD_SELL_MYCLUB_SCOUT` send one `scout_list`
  element per slot, each the held scout with `count` 1 (READ, builder
  `0x1410142b0`, callers `0x14110a300`, `0x1410cc2d0`, `0x1410ae240`). After
  a use or a sale the client takes one from each listed scout itself and,
  after a use, adds the card (READ, `0x1410cc4a0`, `0x1410ae3e0`; the sale
  also sets GP from `gp`).
- **The procurable reply** is copied element by element into the set
  screen's list (`gameplayer_id != 0` only; `is_draw` compared against
  `YES`), and `rate`'s two lists index by index (READ, `0x14110a630`), the
  agent draw rate's shape.
- **The use.** `OnlineMyClubConfirmationScout` (`0x1413e9a80`) sends
  `CMD_USE_MYCLUB_SCOUT`; `ERR_ENABLE_BUY_NUM` gets its own dialog
  (`0x2260095`), anything else returns. In the tutorial, at step 3, it sets
  the user record's step to 4 (`PROGRESS_INFO_MYCLUB`) itself and sends
  nothing (READ, `0x1413e9e0a`). The agent's confirmation likewise sets step
  3 after the tutorial agent (READ, `0x1413eb3b9`), and only
  `OnlineMyClubGetMyTeamData` sends `CMD_SEND_MYCLUB_PROGRESS_STATUS`, at
  entry, when the step is 4 (READ, `0x1413de360`).
- **The tutorial needs three stacks.** The set screen leaves the tutorial
  (step 5) when a tutorial player holds fewer than three scouts (READ,
  `0x140d20f80`, comparing the held list's size with 3).
- **One scout of each category in a set.** The Scout List
  (`OnlineMyClubScoutList`, vtable `0x142762940`) keeps a row per held scout
  of 0x24 bytes: `+0` in the set, `+1` selectable, `+4` `agent_id`, `+8`
  category, `+0xc` `skill_id`, `+0x14` grade. Its row update (`0x140d43d30`)
  makes a row that is not in the set selectable only when fewer than three
  are set and the byte at the screen's `+0xb1 + category` is 0; the row
  toggle (`0x140d42640`) writes that byte as a row joins or leaves the set
  (READ). So a second scout of a category already set is greyed out. The
  tutorial's text agrees: "By combining different types of Scout, you can
  narrow the field" (READ, `dt20_eng_x64.cpk`). In the tutorial (step 3)
  the list's cursor starts on the first `SPECIAL` row and then on the row
  numbered by how many are set (READ, `0x140d42170`).
- **Labels of the designated-player categories.** The specialist-field
  table has one `SPECIAL` and one `SPECIAL_AGENT` entry, both `skill_id` 0
  and the same text (READ, `0x141018ca0`, entries 162 and 163); the Scout
  List heads rows of both with the same text (`0x140d41b40`, cases 10 and
  12) and names the categories with different texts (`0x141017850`).
- **The Scouts menu header** prints the user record's `+0x400` over 150, a
  constant (READ, `0x140d0ce70`). `+0x400` is filled from
  `CMD_GET_MYCLUB_MAINMENU_INFO`'s second counter (READ, `0x1410aecb0`;
  that it is `scount_num` is INFERRED by the decoder's order) and decremented
  by a use.
- **The client's own help** (READ, `dt20_eng_x64.cpk`): up to three scouts,
  every one's field must hold; the set's grade is the mean of its stars and a
  higher grade makes higher rarities likelier; one candidate is certain; a
  player already held cannot be signed by a scout; a signed player is level
  1; a scout comes after every match but a Friendly; the tutorial gives "3
  Scouts", the first a "Special Scout ... with access to certain designated
  players", and the three narrow the list "to just one".

The client holds no scout table (nothing in `common/etc/pesdb`), so what the
scouts are is CHOSEN: a `TEAM` scout per club and grade (`agent_id`
800,000,000 plus the club's id), whose candidates are the club's players, and
a `SPECIAL` or `SPECIAL_AGENT` scout for one designated player (`agent_id`
810,000,000 or 820,000,000 plus the player's id, `skill_id` 0). Other
categories need player attributes the database reader does not have (U2) and
match no one. That is the seam: until a nationality, league or position is
read from the database, a club scout combines only with a designated-player
scout, and match awards (all club scouts) are used alone. `[myclub.scouts]` holds the rates by grade, the prices by grade,
the award chance by result and the award grade weights.

| Command | Answer |
|-|-|
| `CMD_GET_MYCLUB_SCOUTLIST` | The stacks held. A club still at or before the scout step that has not had them gets the tutorial's three first (also given at creation): a Special Scout (3 stars) for the last player of the first club the club does not hold, a club scout of his club (2 stars) and a Special Agent scout for him (1 star): three stacks of three categories, which the Scout List lets into one set, narrowing the list to him. The client asks for this list on entering myClub and not again before the scout step (OBSERVED), which is why a club made earlier gets them here. A club at or before the scout step that holds the earlier set (two club scouts reaching the Special Scout's player, OBSERVED live: the third row greyed out and the tutorial stuck) has its lowest such club scout replaced by a Special Agent scout of the same grade; the client sees it on its next scout list, so a club stuck there re-enters myClub |
| `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT` | The players every scout reaches, less the ones held, at most 500, `is_draw` `NO`; `rate` from the set's grade (mean of the stars, rounded): that grade's weights for the rarities present, or evenly when one candidate or none weighed. Simulated scouts (`agent_id` -1) reach by category and `skill_id` |
| `CMD_USE_MYCLUB_SCOUT` | Refuses a scout not held as often as named (`ERR_NOTFOUND`, CHOSEN), a full inventory (`ERR_ENABLE_BUY_NUM`, INFERRED by name), more than three or no candidate (`ERR_REFUSED`, CHOSEN); takes one of each, draws a rarity by weight and a player of it evenly, adds him at level 1 on a `[myclub.contracts] length` contract, answers `gameplayer{card}`. Step 3 moves to step 4 with the client |
| `CMD_SELL_MYCLUB_SCOUT` | One of each named scout for its `sell_gp`: `gain_gp`, `gp` |
| `CMD_GET_MYCLUB_PROCURABLE_SCOUTLIST_GAMEPLAYER` | The held scouts that reach the player, then a club scout (1 star, `count` 0) of each club he plays for that is not held, which the set screen shows as a simulation. The request's `gameplayer` is taken as a number or a record (not read) |
| `CMD_GET_MYCLUB_MAINMENU_INFO` | `scount_num`: every stack's count added up |
| `CMD_GET_MYCLUB_GAME_BONUS` | `scout{...}`: the scout the result left. A vs COM or online myClub result leaves a club scout of a random club with a player the club does not hold, by `award_chance` and `award_grades`, while fewer than 150 are held. The client shows the bonus only when `gain_gp` is not 0 (READ, `0x1410cd139`) |

The tutorial agent's use also moves step 2 to step 3, and user info moves a
club found at step 2 with the tutorial agent used to step 3, so a relaunch
resumes where the client is. An agent never draws a player a held Special
Scout is for.

**Auctions** are built (2026-10-05, `crate::pes2021_myclub_auctions`) and
off unless `[myclub.auctions] enabled`; see "Auction house, as built" below.
Off, the client runs without them: their lists are answered by the schema
(empty, left out), bids keep `ERR_INSUFFICIENT_TENDER_GP`, and
`CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP` is acknowledged with nothing (its
handler, `GPRefundedManager` `0x140ff93e0`, writes the GP header only when
the reply's value at `+0x128` is not 0, READ). `market_scout_list` in
`CMD_GET_MYCLUB_SERVER_ENV` is left out either way: what reads it was not
traced.

The PC client does send them (READ 2026-10-04: each is created by name from
a process, as every command is): `CMD_GET_MYCLUB_AUCTION_REPORT_LIST` from
the myClub main menu (`0x1413f3b80`), `CMD_GET_MYCLUB_REFINE_SEARCH_AUCTION_LIST`
(`0x141075cd0`), `CMD_GET_MYCLUB_AUCTION_WATCH_LIST` (`0x141075eb0`),
`CMD_ADD_MYCLUB_AUCTION_WATCH_LIST` (`0x1413c53e0`),
`CMD_GET_MYCLUB_AUCTION_WISH_LIST` (`0x1413c2f30`),
`CMD_TENDER_MYCLUB_AUCTION_SCOUT` (`0x1413ca540`),
`CMD_GET_MYCLUB_AUCTION_SCOUT_DETAIL` (`0x140d3af60`) and the refund watch
(`0x140ff93e0`). So an auction house is reachable on PC; it stays a seam.

#### Auctions, read from the client

Read 2026-10-05 from the retail image (static only: decoders, handlers,
converters, the bid process, the text pack). Everything below is READ unless
marked INFERRED or CHOSEN. Field lists and types come from
`corpus/pes2021/reference/command-schema.txt` and
`myclub-decoders.txt`, which give each
decoder's address; this section adds what the client does with them.

**The game, in the client's own words** (`dt20_eng_x64.cpk`, ids
`0x79010f`, `0x790122`, `0x2260246`, `0x7a00be`, `0x22601c5`, `0x7f0175`):
an auction sells one scout. It has a 1st Round and a Final Round. Taking
part needs a 1st Round bid; 1st Round bids are open (everyone sees the
current price), must be above the current price, and an outbid player gets
his GP back. With several bidders the auction moves to the Final Round
"after a certain amount of time"; with one bidder the Final Round ends at
once and he wins, paying his Auto Bid if he set one. In the Final Round each
participant bids once, sealed; the highest bid wins and a tie goes to the
earlier bid. The Final Round ends at its deadline or when every participant
has bid. A losing Final Round bid is returned. An Auto Bid (reservation) is a
Final Round bid pre-registered during the 1st Round; it can be changed and
confirmed before the Final Round and withdrawn until it ends. Coins cannot be
used (`0x7900ee`); a player cannot sell his own scouts at auction
(`0x226023a`), so every lot is the server's. A won scout arrives in the
Inbox (`0x22601be`, `0x2260227`), i.e. as a present. The Wish List holds 50
scout types (`0x7a00be`).

**Commands** (CommandObject vtable, slot 9 = reply handler, slot 10 = error
handler). Every request carries `msgid, rqid, svrtype, client, pid`; only the
rest is listed.

| Command | Request | Reply (beyond `result`) | Handler |
|-|-|-|-|
| `CMD_GET_MYCLUB_REFINE_SEARCH_AUCTION_LIST` | `refine_search_auction{grade_list[int], is_settings_rarity, price_min, price_max, is_settings_price, time_limit_min, time_limit_max, is_settings_time_limit, bid_min, bid_max, is_settings_tender, skill_list[{skill_category, skill_id}], skill_list_num, is_settings_agent_skill}, start_index, is_auction_state_changed` (serializer `0x141cecc50`; `is_settings_*` are text YES/NO, the min/max pairs numbers, INFERRED from the packers used) | `auction_info_list[]` (element below), `total_auction_info_list_num` | `0x1410de0f0`, vtable `0x142851b78` |
| `CMD_GET_MYCLUB_AUCTION_WATCH_LIST` | `is_auction_state_changed` | same shape as the search | `0x1410e0710`, vtable `0x142852f58` |
| `CMD_GET_MYCLUB_AUCTION_REPORT_LIST` | nothing | `auction_report_list[]` (same element), `total_auction_report_list_num` | `0x1410bbeb0`, vtable `0x142844898` |
| `CMD_GET_MYCLUB_AUCTION_SCOUT_DETAIL` | `product_id` | `auction_scout_detail{...}` (detail record below) | `0x1410df2d0`, vtable `0x142852168` |
| `CMD_TENDER_MYCLUB_AUCTION_SCOUT` | `product_id, tender_gp, is_finalround` | `auction_scout_detail{...}`, `gp` | `0x14109d960`, vtable `0x1428397b8` |
| `CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION` | `product_id, tender_gp` | `auction_scout_detail{...}`, `gp` | `0x1410c04c0`, vtable `0x142846a58` |
| `CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION_CANCEL` | `product_id` | `auction_scout_detail{...}`, `gp`, `gain_gp` | `0x1410c19a0`, vtable `0x1428475c8` |
| `CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL` | (push) | `update_auction_scout_detail{auction_agent_id, price_now, bid_num, auction_state, is_finished, successful_bid_pid, is_bid_user_max, second_price, third_price, my_price, reservation_price}` | `TaskWatchMyclubAuctionScoutDetail`; the detail screen reacts in `0x140d3d6f0` |
| `CMD_LEAVE_MYCLUB_AUCTION_SCOUT_DETAIL` | nothing | nothing | `0x1410984a0`, vtable `0x142837d08`; ends the push above (INFERRED by name) |
| `CMD_GET_MYCLUB_AUCTION_SCOUT_TENDER_USERINFOLIST` | `product_id` | `auction_tender_userlist[{pid, pname{name, xuid_one, psn_user_id{account_id, online_id, is_valid_cache}, is_deleted}}]`, `auction_tender_userlist_num` | `0x1410c2ad0` ("Auction Participants") |
| `CMD_GET_MYCLUB_AUCTION_PRICE_RANKING` | `ranking_kind` (text, READ 2026-10-05: serializer `0x141c939b0` writes the string at `+0xd8`; the request's prepare step `0x1410cb060` sets it from table `0x143802b10`, index 0 `WEEKLY`, 1 `ALL`, initializer `0x140221d10`, by the screen parameter's `+0x1d8`; that 0 is "This Week's Auctions" and 1 "All Auctions", `0x23002ed`/`0x23002ee`, is INFERRED from the texts' order) | `auction_price_ranking[{product_id, rank, scout_id, grade, skill{...}, price, end_time}]`, `auction_price_ranking_num` | `0x1410cb150` |
| `CMD_GET_MYCLUB_AUCTION_SUCCESSFUL_BID_INFO` | `scout_id, grade, skill{skill_category, skill_id}` | `auction_successful_bid_list` (the "Latest 5 Auctions", `0x2320049`), `auction_successful_bid_list_num`, `best_bid_amount_price`, `best_bid_amount_day`, `average_bid_price` | `0x1410c84b0` |
| `CMD_ADD_MYCLUB_AUCTION_WATCH_LIST` | `product_id` | nothing | `0x1410e4f00` |
| `CMD_DELETE_MYCLUB_AUCTION_WATCH_LIST` | `product_id, is_all` | nothing | ("Clear Watch List" sends `is_all`) |
| `CMD_GET_MYCLUB_AUCTION_WISH_LIST` | `start_index` | `wish_info_list[{wishlist_id, skill{...}, grade, is_exhibited}]`, `total_wish_info_list_num` | `0x1410b8300` |
| `CMD_ADD_MYCLUB_AUCTION_WISH_LIST` / `CMD_DELETE_MYCLUB_AUCTION_WISH_LIST` | `agent, wishlist_id, skill, skill_category, skill_id, grade, is_exhibited` | nothing | |
| `CMD_SET_MYCLUB_WISHLIST_AT_TOP` | `wishlist_id` (schema) | nothing | |
| `CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP` | nothing | `refunded_gp_list[{product_id, skill{...}, gp}]`, `total_gp` | `GPRefundedManager` `0x140ff93e0` |

**The list element** (`auction_info_list`, `auction_report_list`; the
watch list, the search and the report list share it): `product_id` (the
lot), `scout_id`, `grade`, `skill{skill_category, skill_id}` (the scout
record's category text and number, `0x141015430` converts the category as
for held scouts), `price_now`, `bid_num`, `time_limit`,
`finalround_end_time`, `auction_state` (text), `is_bid_user_max`,
`update_time`, `is_highest_bider` (sic, one `d`), `is_register_watchlist`,
`is_bid` (text YES/NO). The converter `0x141014020` keeps a 0x38-byte row:
`+0` product_id, `+4` scout_id, `+8` grade, `+0xc` category, `+0x10`
skill_id, `+0x18` price_now, `+0x1c` bid_num, `+0x20` time_limit, `+0x24`
finalround_end_time, `+0x28` update_time, `+0x2c` state, `+0x30`
is_bid_user_max, `+0x31` is_highest_bider, `+0x32` is_register_watchlist,
`+0x33` is_bid, which is also forced true when the state is
`AUCTION_USER_STATE_NOT_BE_FINAL_ROUND_BID`. That times are epoch seconds is
INFERRED (`time_limit` labelled "Hours Until Bidding Closes", `0x230025f`).

**`auction_state` is the player's state in that auction**, not the
auction's: converter `0x141014170` compares it with the table at
`0x143801320`: `AUCTION_USER_STATE_NONE` 0, `AUCTION_USER_STATE_FINAL_ROUND`
1, `AUCTION_USER_STATE_BID_PARTICIPATION` 2,
`AUCTION_USER_STATE_HIGHEST_BIDER` 3,
`AUCTION_USER_STATE_NOT_BE_FINAL_ROUND_BID` 4,
`AUCTION_USER_STATE_REJECTED` 5; anything else is 6. Meaning by the screens
(INFERRED from the texts each value raises, `0x140d3d6f0`): NONE is 1st
Round, not bidding; BID_PARTICIPATION is bidding and outbid ("Someone else
has made a bid and the Current Price (GP) has changed", `0x22601c1`);
HIGHEST_BIDER leads the 1st Round; FINAL_ROUND is in the Final Round (shows
the sealed-bid rules, `0x22601c5`); NOT_BE_FINAL_ROUND_BID has made its one
Final Round bid (the client treats it as `is_bid`); REJECTED is a suspended
auction ("This auction has been suspended", `0x22601c0`).

**The detail record** (`auction_scout_detail`, converter `0x141013e90`,
0x58-byte struct): `+0` product_id, `+4` scout_id, `+8` grade, `+0xc`
category, `+0x10` skill_id, `+0x18` price_now, `+0x1c` price_start, `+0x20`
bid_num, `+0x24` state, `+0x28` auction_start_time, `+0x2c`
auction_end_time, `+0x30` finalround_end_time, `+0x34` is_bid (also set by
state 4), `+0x35` is_highest_bidder (two `d`s here), `+0x36`
is_bid_user_max, `+0x37` is_reservation, `+0x38` second_price, `+0x3c`
third_price, `+0x40` my_price, `+0x44` reservation_price; `+0x48`
is_finished and `+0x4c` successful_bid_pid come from the push.

**The bid** (`OnlineMyClubTenderAuctionScout`, process `0x1413ca540`,
entered amount at `ParameterMyClubAuction+0x204`). The client checks before
it sends:

- 1st Round: the amount must exceed `price_now` unless the player is the
  highest bidder, otherwise "You can't bid a lower or identical value to the
  current bid" (`0x22601b6`) and nothing is sent. Confirmation "Are you sure
  you want to bid %sGP?" (`0x22601b3`).
- Final Round (state 1): a negative amount, or one below `price_now` from a
  player who does not lead, is refused the same way. A leader's entry is
  added to his 1st Round price: "The amount now being asked for is %sGP,
  totalling a Final Round bid of %sGP" (`0x22601b4`, `price_now + entry`), or
  with 0 "Your Final Round final bid is %s GP" (`0x2260254`). So in the Final
  Round `tender_gp` from the 1st Round leader is the increment over his
  standing bid, and from anyone else the full bid (INFERRED from the
  dialogs; the request carries `is_finalround`, which says which).
- With an Auto Bid set (`is_reservation`): the pre-registered total is
  `reservation_price` plus `my_price` when he bid or leads; the dialog says
  whether the entry adds to it (`0x226024f`), equals it (`0x2260255`) or
  lowers it with the difference returned (`0x2260253`).

On a reply (`0x14109d960`) the client stores the detail in
`ParameterMyClubAuction` (`0x141070bc0`), sets the GP header from `gp`
(`0x14104b8f0`), and, when the parameter's `+0x200` holds a product id
(not -1), appends it to the parameter's list (`0x141070620`; that this is
the watch list, which keeps "Auctions where you already made a bid", is
INFERRED from `0x22601fc`). The process then earns GP achievement bit 0x105
(`0x140ff8c30`; the toast is the client's own) and plays SE 0x83. On an
error it shows the command's error and returns.

**Errors.** The auction ones are `ERR_INSUFFICIENT_TENDER_GP` ("You're
short of GP, so you can't make a bid", `0x22601b8`), `ERR_TENDER_TIMEOUT`
("They're no longer accepting bids", `0x22601b7`/`0x22601bf`),
`ERR_BID_USER_MAX` ("They've already reached the maximum number of
bidders", `0x22601ba`), sent as `result` text like every error (table
`0x143802570`). The pairing of
each code with its text is INFERRED by meaning: the codes are referenced
only by the table initializer `0x14021fb20`, and the texts by dialogs
(`0x140d3c3f0`, `0x140d3d6f0`, `0x1413d124f`). Other texts a server can
raise through a refusal: "They're not accepting bids yet" (`0x22601bb`),
"You already made a bid" (`0x22601bc`), "Your bid wasn't successful as they
received a better offer" (`0x22601b9`), "You cannot add anyone else to the
Watch List" (`0x22601fb`), "You cannot add anyone else to your Wish List"
(`0x226021c`), "The same type of Scout is already on your Wish List"
(`0x2260268`), "You do not have enough GP to set an Auto Bid" (`0x226024d`),
"The Auction has ended. The Final Round Auto Bid cannot be cancelled"
(`0x2260257`). Which `ERR_` each expects is not read; `ERR_REFUSED` with the
closest existing code is the CHOSEN default.

**The push** (`CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL`, read by
`0x140d3d6f0` while the detail screen is open, keyed by
`auction_agent_id` = the lot): when it is marked updated, state 2 raises
"Someone else has made a bid" (`0x22601c1`); `is_bid_user_max` in state 0
"Bidding is closed as they've already reached the maximum number of bidders"
(`0x22601bd`); state 5 "suspended"; `is_finished` with
`successful_bid_pid` equal to the player's pid "You'll be able to find the
Scout you bid for in your Inbox" (`0x22601be`), with another pid "The Final
Round is now over. This Scout was won by another bidder" (`0x22601c6`);
state 1 the Final Round rules (`0x22601c5`).

**The report list** is read at myClub entry (`0x1413f3b80`) and its row
count is shown as "There have been new updates in Auctions you are taking
part in. You have received %d new report(s)" (`0x140d48140`, rows of 0x38
bytes, title "Auction Report"). An empty list shows nothing. So a report is
an auction whose state changed for the player since he last looked (CHOSEN
reading of "new"); `is_auction_state_changed` in
`CMD_GET_MYCLUB_MAINMENU_INFO` and in the list requests is the same flag
(INFERRED by name).

**Refunds** (`GPRefundedManager`, `0x140ff93e0`). The command object is
created once (`0x140ffb200`) and kept at `+0x78`; while the player is in
myClub (scene 0x13) it is polled, and each reply that arrives with
`total_gp` not 0 queues one toast per `refunded_gp_list` element (16 bytes:
product_id, category, skill_id, gp; `0x140ff98c0`), shown by `0x140ff96e0`
as "Auction Bid Repayment GP - "%s"" (`0x230027c`), and writes `total_gp`
into the GP header (`GPAchievementManager+0x94`) as the new balance, not an
increment. A reply with `total_gp` 0 changes nothing. A server can therefore
answer the request at entry and, as a watch, push a further reply with the
same `rqid` whenever a refund happens (INFERRED from the `REQWATCH` prefix
and the kept command object).

**GP history.** The GP log's reasons (`0x143802a90`) include
`SUCCESSFUL_BID` 6, `BID` 7, `ADD_BID` 8, `BID_RESERVATION` 9, `RETURN_GP`
10, shown as "Accepted Offer (Auction)", "Bid (Auction)", "Additional Bid
(Auction)", "Auto Bid (Auction)", "Repayment (Auction)".

**`market_scout_list`** in `CMD_GET_MYCLUB_SERVER_ENV` is a list of scout
records (`agent_id, skill, grade, count, rate, target_level, sell_gp`), the
held-scout shape; what reads it was not traced. It is left out.

#### Running auctions server-side (design, CHOSEN unless marked)

- **Lots.** The server lists scouts it creates: at a fixed interval
  (`[myclub.auctions] interval`, say 6 hours) it opens `lots_per_round`
  auctions of scouts the match awards never give (3-5 stars, any club or
  designated player that `pes2021_myclub_scouts` can build). Each lot has a
  `product_id` (a counter), the scout record, `price_start`
  (`[myclub.auctions] start_price` by grade), `auction_start_time`, a 1st
  Round end (`auction_end_time`) and a Final Round end
  (`finalround_end_time`, `final_round` later). `scout_id` is the scout's
  `agent_id` in this server's numbering.
- **1st Round.** A bid must exceed `price_now` (the client checks this too).
  The bidder's GP is debited at once (`BID`); the previous leader is
  credited his bid back (`RETURN_GP`) and gets a refund entry. Bidders are
  capped at `max_bidders` (`ERR_BID_USER_MAX` past it, `is_bid_user_max`
  YES). A lot with no bid closes unsold at its 1st Round end.
- **Close of the 1st Round.** One bidder: he wins, paying his Auto Bid if he
  set one and his 1st Round bid otherwise (help text `0x79010f`). Several: the lot enters the Final
  Round; every 1st Round bidder may bid once; Auto Bids become their Final
  Round bids at the Final Round end (help text `0x790122`).
- **Final Round.** Sealed bids, one each. The 1st Round leader's
  `tender_gp` is an increment over his standing bid; anyone else's is a full
  bid that must be at least `price_now` (the client's own check). GP is
  debited as bid (`ADD_BID` for the leader). The round ends at
  `finalround_end_time` or when every participant has bid. Highest total
  wins, ties to the earlier bid. Every loser's GP comes back as a refund.
- **Delivery.** The winner's scout goes into his presents (Inbox) with
  `SUCCESSFUL_BID`; the report list carries the lot for every participant
  whose state changed; `is_auction_state_changed` YES in the main menu while
  any is unread.
- **Pushes.** Refunds go out as `CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP`
  replies on the player's open watch (or at next entry), with `total_gp` the
  wallet after the refund. Bids on a lot whose detail screen is open go out
  as `CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL` to each player watching it,
  with `auction_state`, `my_price` and `is_finished` per recipient; leaving
  the screen ends that subscription.
- **Storage.** Lots, bids (pid, amount, round, time, is_reservation) and
  unread reports per pid, in the myClub store; a timer closes rounds, so a
  restart must close overdue rounds on load.
- **What each list returns.** Search: open lots filtered by the request's
  enabled filters, 50 a page from `start_index` (page size CHOSEN). Watch
  list: lots the player added or bid on, at most `watch_max` (the client's
  "cannot add anyone else" implies a cap; value CHOSEN). Wish list: up to 50
  scout types (READ), `is_exhibited` YES when an open lot matches. Price
  ranking: closed lots by price. Successful bid info: the last five closed
  lots of that scout type, best and average price.

#### Auction house, as built (2026-10-05)

`crate::pes2021_myclub_auctions`, under `[myclub.auctions]` (all CHOSEN):

```toml
[myclub.auctions]
enabled = false
interval_minutes = 360        # a round opens at every multiple since the epoch
lots_per_round = 5
first_round_minutes = 1440
final_round_minutes = 120
grades = [0, 0, 60, 30, 10]   # weights, one to five stars
start_price = [1000, 2000, 5000, 10000, 20000]
special_percent = 20          # Special Scouts for one player; the rest club scouts
max_bidders = 30
watch_max = 50
keep_closed = 100             # finished auctions kept for rankings and lists
```

As the design above, with these choices made in building it:

- **Money.** Each bidder holds GP for a lot: his 1st Round bid while he
  leads, his Auto Bid's total, or his Final Round bid, whichever is largest.
  Every action recomputes that and takes or returns the difference. GP
  returned to anyone but the player acting (an outbid leader, the losers at
  the close) waits in the house and is credited the next time that player
  sends any economy command, then shown by the next refund poll
  (`refunded_gp_list`, with `total_gp` the wallet after it, sent both inside
  each element and beside the list because the decoder reads it inside the
  element loop, READ `0x141bba4d8`).
- **Rounds.** `price_now` is the leading 1st Round bid, or `price_start`
  before any, and the first bid may equal it. One bidder at the 1st Round's
  end wins at once, paying his Auto Bid if set. Several go to the Final
  Round: a leader's `tender_gp` adds to his standing bid, anyone else's is
  the whole bid, at least `price_now`; one bid each; the round ends at its
  deadline or once everyone has bid; an Auto Bid stands for a bidder who
  made no Final Round bid; ties go to the earlier bid; with no Final Round
  bid and no Auto Bid the leader wins at his 1st Round price. An Auto Bid is
  set in the 1st Round only, as an amount over the bidder's own 1st Round
  bid (`reservation_price`), and can be cancelled until the lot closes.
- **Delivery.** A won scout goes into the winner's Inbox (a `SCOUT` present
  titled "Auction") the next time he sends an economy command; with a full
  box it waits.
- **Lists.** The search filters on the request's enabled filters
  (`time_limit_*` taken as hours, CHOSEN), 50 rows a page with
  `total_auction_info_list_num` over every page. The Watch List is the lots
  added (at most `watch_max`) and every lot bid on. The report list holds
  the lots whose state changed for the player since he last read it (an
  outbid, the Final Round starting, the close), and reading it clears them;
  `is_auction_state_changed` in the main menu info is `YES` while any is
  unread. The Wish List holds 50 types; `is_exhibited` is `YES` when a lot of
  that type is in its 1st Round. The price ranking lists sold lots by price,
  `WEEKLY` since Monday 00:00 UTC; the successful-bid screen gets the five
  latest prices of that scout and grade as a number list (the decoder reads
  bare numbers, READ; that they are prices is INFERRED), the best price and
  when it closed, and the mean.
- **The detail watch.** `CMD_GET_MYCLUB_AUCTION_SCOUT_DETAIL` marks the lot
  the player's screen shows; `CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL` with
  `update_auction_scout_detail` is pushed once the lot has changed since the
  player last saw it; `CMD_LEAVE_..._DETAIL` ends it. The client never sends
  the watch as a request and sends the refund watch only on entering myClub
  (OBSERVED 2026-10-07, two clients: an outbid player's open detail screen
  and GP header stayed as they were), so both are pushed (`rqid` 0) behind
  the connection's heartbeat, every 30 s (CHOSEN; the heartbeat is the only
  request the client sends while it waits).
- **Refusals.** `ERR_INSUFFICIENT_TENDER_GP` (short of GP, for a bid or an
  Auto Bid), `ERR_TENDER_TIMEOUT` (the lot is closed, or a Final Round bid
  from someone who did not bid in the 1st Round), `ERR_BID_USER_MAX`, and
  `ERR_REFUSED` for everything else (a bid not above the price, a second
  Final Round bid, a full list, a duplicate wish), `ERR_NOTFOUND` for an
  unknown lot. Which `ERR_` each of the client's other texts expects is
  still not read.
- **Storage.** The house is one server setting
  (`pes2021.myclub.auctions`, `Command::SaveSetting` in the same outcome as
  the player's records) and is put back at start; rounds that ended while
  the server was down close on the first request. The Watch and Wish Lists
  are player records (`pes2021.myclub.auction_watch`,
  `pes2021.myclub.auction_wishes`).

Live check (none of this has met a client): with `enabled = true`, myClub >
Auctions lists five lots; a bid takes GP from the header and shows "Highest
Bidder"; a second account outbidding it raises "Someone else has made a bid"
on the first account's open detail screen and, back in myClub, the "Auction
Bid Repayment GP" toast with the header restored; at the 1st Round's end the
report dialog appears on entry. If the toast never shows, the poll's reply
is not reaching `GPRefundedManager`: read its `rqid` against the poll's in
the gate trace.

**The GP header.** Every myClub header prints `GPAchievementManager`'s `+0x94`
as GP and `+0x98` as coins (READ, `0x140c56750`, labels `GP_value` and
`pesPoint_value`). Besides the replies that carry `gp`, the manager writes
`+0x94` from `all_gp` after `CMD_SET_GP_ACHIEVEMENT` (READ, `0x140ff8530`)
and both from `all_gp` and `pes_point` after `CMD_GET_GP_ACHIEVEMENT` (READ,
`0x140ff8230`). Those were answered 0, and the client sends
`CMD_SET_GP_ACHIEVEMENT` right after a signing (OBSERVED), which is why the
Scouts screen showed 0 GP. Both now carry the wallet's GP and coins
(`crate::pes2021_settings`).

**GP achievements.** The "GP: Acquired %d points!!" toasts are the client's
own (READ): `0x140ff8b00` earns a bit the client does not hold whose entry in
its table at `0x142b52c00` (8 bytes per bit, GP in the first `u32`, 458 bits,
read by `0x141e63ea0`) is above 0, shows the toast at once (`0x140ff8ac0`) and
queues the bit; `0x140ff8530` sends the queue as `new_achievement_bit_array`
and takes `all_gp` back into the header. So the server owes the GP: with the
economy hosted, `CMD_SET_GP_ACHIEVEMENT` is answered by `crate::pes2021_myclub`,
which pays each newly held bit the table's amount into the wallet, in the same
batch as the bits (`crate::pes2021_gp_achievements`, table copied from the
file on disk). CHOSEN: a bit pays once; 218 bits pay, 217,760 GP in all.

**The header's third value** (`achievements_value`, message `0x270006`, the
client's generic "%d/%d") is the Records screen's "Progress x/y", and its
source is `CMD_GET_MYCLUB_MAINMENU_INFO`'s `achievement_info` (READ):

- The header is `OnlineUserWidget` (vtable `0x142719e68`, made by
  `0x140c566d0(parent, _, _, mode)`). Its per-frame update `0x140c56b80`
  fills four values with `0x140c56750` and prints them with `0x140c56970`.
  In mode 1, inside myClub, `0x140c56750` takes the third and fourth values
  from the myClub data (`0x14100b450`) at `+0x2c`/`+0x30`; in other modes from
  the widget's own `+0xa4`/`+0xa8`, which only `0x140c56970` writes (the
  member screen's count and 150, a list's page and total). Mode 2 hides the
  value when both are 0.
- The Records screen is `OnlineMyClubAchievementList` (vtable `0x142753658`,
  built at `0x140d11230`, rows of 200 bytes drawn by `0x140d123a0`). It makes
  the widget in mode 1 (`mov r9d, 1` before the call at `0x140d11355`).
- `0x1410aecb0` is the `CMD_GET_MYCLUB_MAINMENU_INFO` handler, not user
  info's as this section said before: its reply object is the decoder's
  (`0x141c14030`) at `+0x118` (`com_countWin_num` `0xb8` to `0x1d0`, the
  seven-value `cpu_level` string at `0x1d8`, the rank counts from `0x1fc`).
  The decoder stores `achievement_not_recieved_num`, `achievement_num` and
  `achievement_total_num` at `0x178`, `0x17c`, `0x180`, so the handler's
  `+0x290`/`+0x294`/`+0x298` copies put `achievement_num` at `+0x2c`,
  `achievement_total_num` at `+0x30` and the not-received count at `+0x34`.
  `norma_point_sim`/`norma_point_vscom` (user info, `0x141dade20` at
  `0x174`/`0x178`) do not reach the header.

So the header is `achievement_num`/`achievement_total_num`, refreshed when
the main menu info is next fetched; the bonus handler (`0x1410bc370`) does
not touch it. 19 is the default catalogue's milestone count. CHOSEN:
`achievement_num` counts milestones reached, received or not, so the header
agrees with the rows, which show `min(value, target)/target` and complete at
`target <= value` (`0x140d123a0`). It counted received milestones before,
which is why three reached and none received showed "Progress 0/19".

Live check: with the default catalogue and three milestones reached, the
Records header shows "Progress 3/19" on entering Records from the myClub
menu, and receiving their bonuses leaves it at 3/19.

### 1.5 Managers

| Command | Sends | Reads | Answer | CHOSEN |
|-|-|-|-|-|
| `CMD_GET_MYCLUB_COACHLIST` | `pid` | `0x141c6e6e0`: `coach_list[manager], _num` | Owned managers | none |
| `CMD_GET_MYCLUB_MARKET_COACHLIST` | `pid` | `0x141d9c050`: `market_coach_list[{coach_id, gp, pes_point, overall, concepts, formation_data, is_locked, management, adaptability_rate, is_use_variable_formation}], _num, now_time, end_time` | The operator's manager market; `now_time` the server clock, `end_time` the market's rotation end | market, rotation |
| `CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE` | `coach_id` | `0x141caa330`: `is_get` | `YES` if on the market and not owned | none |
| `CMD_BUY_MYCLUB_MARKET_COACH` | `coach_id, use_pes_point, is_coach_texture_use` | `0x141d94110`: `gp, pes_point, coach{manager}, is_first` | Charge, add the manager with the configured contract, answer the record and balances | price, `contract_term` |
| `CMD_EXTEND_MYCLUB_COACH` | `coach_unique_id, use_pes_point` | `0x141c02340`: `contract_term, gp, pes_point` | Charge `contract_gp` or `contract_pes_point`, add the configured matches | renewal price and length |
| `CMD_SELL_MYCLUB_COACH` | `coach_unique_id` | `0x141d17c60`: `gain_gp, gp` | Remove (refuse if a squad uses it), credit | price |
| `CMD_GET_MYCLUB_COACH_CONTRACT_NORMA` | `coach_unique_id` | `0x141c747b0`: `current_point_*, norma_point_*, is_contract_end` | Built: the held manager's points per category against `[myclub.coach_norma]`'s targets; `is_contract_end` `YES` once any category with a target reaches it (see "The Contract Extension Option" below) | targets, points per result |
| `CMD_UPDATE_MYCLUB_COACH_CONTRACT` | `coach_unique_id` | `0x141cab390`: `next_norma, contract_term` | Not built (seam): this server never runs a manager's `contract_term` down, so a contract never ends and the extension is never due | new term, next targets |
| `CMD_USE_MYCLUB_ADAPTABILITY_RATE_ITEM`, `CMD_USE_MYCLUB_MANAGEMENT_ITEM` | `coach_unique_id, use_count` | `0x141bf4540`, `0x141bfc0e0`: `coach{manager}` | Built: consume items, raise the value by a step, cap with `ERR_ADAPTABILITY_MAX`/`ERR_MANAGEMENT_MAX` (caps READ); "Manager and skill items" | step |

`overall`, `management` and `adaptability_rate` of a manager are shown from
the reply (READ, `0x14101d1a0`) and have no local source this design has
read; they are operator-configured per manager with a default.

#### The Contract Extension Option

Built 2026-10-05 (`coach_norma` in `crates/pes-era-keyvalue/src/pes2021_myclub_economy.rs`).
READ from the client:

- **The reply.** The decoder (`0x141c747b0`) stores `current_point_division`,
  `_sim`, `_vscom` at `+0xb8`/`+0xbc`/`+0xc0`, `norma_point_*` at
  `+0xc4`/`+0xc8`/`+0xcc` and `is_contract_end` at `+0xd0`. The handler
  (`0x1410c2f40`) copies the current points into the held manager the
  request named (`+0x184`/`+0x188`/`+0x18c`), the targets into the myClub
  state (`+0x3d0`/`+0x3d4`/`+0x3d8`), and `is_contract_end == "YES"` into
  `+0x3dc`. The request's `coach_unique_id` is the selected manager
  (`0x1410c2ec0`). `CMD_GET_MYCLUB_USER_INFO`'s `norma_point_*` reach the
  same `+0x3d0..+0x3d8` (`0x14110cf60`), and `CMD_UPDATE_MYCLUB_COACH_CONTRACT`'s
  `next_norma` list does too, with its `contract_term` into the manager's
  `+0x18` (`0x1410cf320`).
- **The screen** (`0x140d55df1`): three bars, "Ranked Match / Online
  Challenge Cup" (`0x2300189`), "Ranked Match (Sim)" (`0x230018a`) and "vs
  COM/vs COM Challenge Cup" (`0x230018b`), each current over target, capped
  at full. With `+0x3dc` set the option reads "Extension Agreed"
  (`0x2300187`) and "The Contract Extension Option conditions have been
  met" (`0x2260122`); otherwise "Locked" (`0x230012a`) and "The manager's
  contract will be extended at no cost once the Contract Extension Option
  conditions have been met in any match category" (`0x2260121`), or, for a
  manager whose `contract_term` is 0, that the contract has ended unmet
  (`0x2260123`). So `is_contract_end` means the option is met.

CHOSEN: a manager earns `[myclub.coach_norma] points` (3 a win, 1 a draw)
in a finished match's category while it is the main squad's first manager:
vs COM in the vs COM category, a myClub match against a player in the
division category; nothing here plays Sim. The targets default to 30 in each
category, a target of 0 is never met, and a manager the player does not
hold is answered with no points. The points are kept with the manager
(`pes2021.myclub.coaches`, three more numbers per line).

- **Where it is reached** (READ 2026-10-05). The managers list's details
  screen (`MenuModeCoachInfo`, flow node
  `Online/MyClub/MenuCoachSelectDetail`, mode 1, factory `0x140b14ac0`)
  opens a dialog on confirm (`0x140b14eb0`): "Contract Extension Option
  Details" (`0x2300190`), "Contract Renewal" (`0x1d00b3`, greyed while the
  manager's `contract_term` is non-zero) and "Release" (`0x1d00c1`); the
  first fires flow event `extend_info` (`0x140b145e0`) into
  `ProcessGetCoachContractNorma`, which sends the command and opens
  `MenuCoachSelectContractInfo`. Squad Management's manager "Action Menu"
  (`0x140df1698`) carries the same item, into
  `ProcessGetCoachContractNormaSquad`. A manager whose contract has run out
  reaches `CoachContract/ProcessCheckNorma` after a match instead. No reply
  value gates the two menu routes.

Live check: the managers list > a manager > confirm > "Contract Extension
Option Details" (or Squad Management > the manager > Action Menu) shows three
bars at 0/30; after a vs COM win the vs COM bar shows 3/30; with
`vscom = 3` configured, one win shows "Extension Agreed".

### 1.6 Contracts and rentals

| Command | Sends | Reads | Answer | CHOSEN |
|-|-|-|-|-|
| `CMD_EXTEND_MYCLUB_GAMEPLAYER` | `gameplayer_unique_id_list, use_pes_point` | `0x141c0fe70`: `contract_term_list[{gameplayer_unique_id, gameplayer_id, contract_term}], gp, pes_point` | Charge the sum of `contract_gp` (or `contract_pes_point`) for the cards, add the renewal length, answer the new terms and balances | renewal price by rarity and level, length |
| `CMD_EXTEND_MYCLUB_ITEM_GAMEPLAYER` | `gameplayer_unique_id` | `0x141c17910`: `contract_term{...}, extend_ticket` | Consume one `EXTEND_PLAYER` item, extend, answer the remaining tickets | ticket length |
| `CMD_GET_MYCLUB_RENTAL_GAMEPLAYERLIST` | `pid` | `0x141daac00`: `rental_gameplayer_list[{gameplayer{card}, gp, pes_point, open_date, close_date}], _num` | The operator's rental pool | pool, price, length |
| `CMD_RENT_MYCLUB_GAMEPLAYER` | `gameplayer_id, use_pes_point` | `0x141db3870`: `gp, pes_point, gameplayer{card}` | Charge, add a card with `is_rental` `YES` and the rental's contract | none further |

**The Loan Contract market (built 2026-10-06).** Answered by a bare
`NOERR` and then by an empty list, Contract > Loan Contract showed
`C_NDZS_0112` both times (OBSERVED). READ: the list's handler
(`CommandObjectCmdGetMyclubRentalGameplayerlist`, vtable `0x142865de8`, slot
9 `0x14110c8c0`) converts every offer and answers `ERR_NOTFOUND` when it
converted none, so the market must offer someone. The rent handler
(`0x14110e640`) takes `gp` and `pes_point` into the header and converts and
adds `gameplayer{card}`. The client's confirmation fixes the length:
"The duration of contract is set at 10 matches (Non-extendable)" (`0x226010a`).
Built (`[myclub.loans]`, CHOSEN): `players` (empty: the first player past
the 18 of each starter and vs COM club, up to ten), `gp` 1,000, `coins` 20,
`contract` 10; a player not offered is `ERR_REFUSED`, a full club
`ERR_TOOMANYRECORDS`. OBSERVED after it: "List of players available on
loan", Y. Carrasco signed on loan for 1,000 GP and added to myClub Members.

Contract accounting (CHOSEN): every myClub match a card plays in (starts or
comes on) takes one match off its term. The server keeps whole matches and
sends a player card's `contract_term`, here and in `contract_term_list`, as
matches times 90 (READ unit, section 1.1; that the extension reply uses the
same unit is INFERRED, it lands on the same card field). A manager's
`contract_term` is sent in matches: the manager screens print it
unconverted (READ, `managerMatchesLeft_value`, `0x140ceb4d8`). A card at 0 stays owned and
cannot be fielded; the client's own squad check refuses it (INFERRED, the
`CONTRACT` verdict and `MenuContractTermWarn`). A rental at 0 is removed.

### 1.7 Items, trainers, training

| Command | Sends | Reads | Answer | CHOSEN |
|-|-|-|-|-|
| `CMD_GET_MYCLUB_ITEMLIST` | `pid` | `0x141c00ce0`: `item_list[{item_type, item_variation, item_effect_arg, count, pes_point_price}], _num` | The player's item counts, one element per held `(item_type, item_variation)` | item catalogue |
| `CMD_USE_MYCLUB_ITEM_RECOVERY` | `gameplayer_unique_id_list, is_all, use_pes_point` | `0x141ca4e10`: `pes_point` | Consume; condition is not modelled, so the effect is the consumption | none |
| `CMD_USE_MYCLUB_TACTICAL_TRAINING` | `squad_id, coach_unique_id, is_offensive_formation, use_count` | `0x141c08960`: `gameplayer_list[card]` | Phase 2 (raises a card's concept values); refuse with `ERR_CONCEPT_ALL_MAX` until concepts are modelled | none |
| `CMD_USE_MYCLUB_ADD_SKILL_ITEM` | `gameplayer_unique_id` | `0x141cda980`: `result_parameters, add_skill_id` | Built: a random skill and the card's 108 `result_parameters`; "Manager and skill items" | skill draw |
| `CMD_USE_MYCLUB_ADD_POSITION_APTITUDE_ITEM` | `gameplayer_unique_id, use_count` | `0x141cdf550`: `result_parameters` | Built: one outfield position rating below 2 raised to 2 per item, kept on the card | the rating drawn |
| `CMD_CREATE_MYCLUB_STAFF`, `CMD_GET_MYCLUB_STAFF_LIST`, `CMD_USE_MYCLUB_STAFF` | `player_info_list`/`player_info`, `staff_info_list`, `use_item_list` | `0x141cb6570`, `0x141cbc390`, `0x141cbfb70`: `staff_list[{id, base_player_info{...}, base_exp}]`; `exp_added, exp_info_pre/post, traning_result[25 m_* abilities]` | Converting a card into a trainer and spending trainers' experience on another card. Built ("Trainers (built)"), with the card's 108 `parameters` before and after; `traning_result` left out (no growth, CHOSEN) | experience per trainer |

### 1.8 Trades

| Command | Sends | Reads | Answer | CHOSEN |
|-|-|-|-|-|
| `CMD_TRADE_MYCLUB_GAMEPLAYER` | `my_player_trade_list, target_trade_player` | `0x141cd1e80`: `gameplayer{card}` | Built: three duplicates of one rarity for a player of that rarity ("Trades (built)") | duplicate rule, pool |
| `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_RARITY` | `rarity` | `0x141dbb1b0` | Built: the trade pool of that rarity | pool |

### Trades (built 2026-10-04)

Read from the client (`crates/pes-era-keyvalue/src/pes2021_myclub_trades.rs`
has the addresses): the PC client sends both commands, from the trade list
process (`0x1413e6640`) and the confirmation process (`0x1413e9400`). The
rarity request sends the selected cards' rarity as a `PLAYER_RARITY_*`
spelling (`0x14110fd50`, table `0x143801da0`) and reads the agent list's
element. The trade request (`0x1410d8980`) sends up to three of the
player's cards and the chosen player; the reply handler (`0x1410d8a80`)
drops the three from the client's list and adds `gameplayer{card}`; on
`NOERR` the process sets GP achievement bit `0x111`. The help text: "You
can exchange three duplicate cards for another card of the same rarity as
the duplicates", and "*Signings begin at Lv.1.".

Built (CHOSEN where not read): a duplicate is a card whose player the club
holds more than once; three duplicates of one rarity, held, not loaned,
locked (`ERR_PLAYER_PROTECTED`) or in a squad, trade for any player of
that rarity in `[myclub.trades] pool` (default: the whole database, at most
500 listed), who arrives at level 1 on a fresh contract. That the request
lists unique ids and the target by `gameplayer_id` is INFERRED; both plain
and record shapes are read.

Live check: hold three duplicates of one rarity (presents of one player),
open Trade, pick the three and a target: the three leave the member list
and the target arrives at Lv.1.

### 1.9 Matches: vs COM, online, results and rewards

**Online.** `08_rank_match` and the other online exits go through
`ProcessCheckMatchSquad*` (client side) into the quick match this server
already runs. Nothing new is needed to pair players. The match result already
reaches the server as `CMD_SEND_GAME_RESULT`, credited inside a mode window
(`docs/pes-online-events-and-myclub.md`, "Results"). The myClub mode window is
new: from `CMD_JOIN_ONLINE_MODE` reached from myClub to the next leave (U8:
which command marks a myClub online match as such is not read; the
`match_category` enums `RANK_MATCH_COACH ... MATCHDAY_COOP`, `0x143800928`,
are the INFERRED marker).

**vs COM.** The server picks the COM side; the client plays it locally and
reports.

| Command | Sends | Reads | Answer | CHOSEN |
|-|-|-|-|-|
| `CMD_GET_MYCLUB_VSCOM_OPPONENT` | `is_coach_mode, is_team_power_lv` | `0x141db0290`: `side, cpu_level, team_name, team_name_short, base_team_id, team_data{squad_id, name, member_list[{gameplayer_unique_id, gameplayer_id, uniform_number, player_level, parameters, default_rarity}], member_num, is_entry_compe, coach_id_list, coach_unique_id_list, gameplan_data_size, gameplan_data, is_club_edition, club_edition_type}, pes_pname{...}, pid, gameplan_data_size, gameplan_data, coach_adaptability_rate, concept_data[{gameplayer_id, concept}], team_name_commentary_id` | A real club from `Team.bin` with its players from `PlayerAssignment.bin` (18 members, the assignment order as the lineup), `side` `HOME` or `AWAY` at random, the COM's side (READ: handler `0x14110d9e0` stores it with the opponent's record; OBSERVED twice: `side` `HOME`, the player away), `cpu_level` the player's current COM level; game plan, concepts and `pes_pname` left out. The player's side, the other one, is remembered for the result | opponent pool (club ids), COM level ladder |
| `CMD_SET_MYCLUB_VSCOM_GAMERESULT` | `cpu_level, gameend_reason, winner_side, ex_flag, pk_flag, team, score{...}, goal_player_list, assist_player_list, yellow/red/injury_player_list, gameplayer_played_info_list[{play_time, rating, position, ...}], is_coach_mode, ...` | `0x141bb4db0`: `player_data{pid, pes_pname, rating_type, rating, oldrating, rating_boost_type, rating_boost_rate, rating_compe, team_id, side, contWin_num, skill_rank, is_rankup_skill_rank, is_first_skillrank}, is_first, gameend_reason` | Win, draw or loss from `winner_side` against the player's side: from `team` (home club first, away second, OBSERVED) when the opponent's club is in exactly one place, else the remembered side; credit GP and rewards into the pending match bonus; count games, goals, assists from the lists; take contracts down; advance the COM level on a win streak | GP per result, COM ladder |
| `CMD_GET_MYCLUB_GAME_BONUS` | `pid` | `0x141c9fb20`: `gain_gp, gp, scout{...}, special_match_bonus_list[present], squad_bonus_item_list[present], gp_bonus_list[{bonus_kind, bonus_rate}], gp_bonus_list_num, gp_bonus_elected_myplayer_num, base_gp, game_res, match_num, new_cpu_level, old_cpu_level, is_first_win` | The pending bonus from the last result (vs COM or online), then cleared. `bonus_kind` from table `0x143801a18` (`TEAM_LEVEL GAME_RANK EVENT SPECIAL_MATCH SQUAD_BONUS ELECTED_MYPLAYER_NUM`, INFERRED); a win's `scout` reward optional | `rewards.*` |
| `CMD_GET_MYCLUB_COM_MATCH_INFO` | `pid` | `0x141d981a0`: `match_stats{division, rating, max_weekly_point, current_weekly_point, match_num, win_num, lose_num, draw_num, contWin_num, contWinMax_num, goal, lostGoal}` | Counters kept from the vs-COM results; `division` and weekly points left out | none |
| `CMD_SEND_MYCLUB_MATCH_RATING` | `rating_list[{gameplayer_id_info, rating}], opponent_rating_list, rating_num, opponent_rating_num` | `result` | Fold each rating into the card's mean (today: `result` alone) | none |
| `CMD_GET_MYCLUB_CLOUDMATCH_BONUS` | `pid` | `0x141c5c170`: `cloud_bonus{present}, match_num, win_num, lose_num, draw_num, match_list[...]` | Phase 2 (results of other players' matches against this player's cloud squad). Until then `result` alone | none |
| `CMD_GET_MYCLUB_COMMENTARY_INFO`, `CMD_GET_HEROSTATS`, `CMD_FINISH_SEASON` | | | Unchanged ((c) and (a) rows) | none |

The online result needs the same bonus, experience and contract accounting as
vs COM. Its trigger is `CMD_SEND_GAME_RESULT` while the reporting player is in
the myClub window, crediting from its own `side` and scores.

### 1.10 Presents, login bonus, achievements

Presents are how everything an operator grants reaches a player, so this
section carries the operator's levers.

| Command | Sends | Reads | Answer | CHOSEN |
|-|-|-|-|-|
| `CMD_GET_MYCLUB_PRESENTLIST` | `pid` | `0x141c62cd0`: `present_list[present], _num` | Unclaimed presents not past `receipt_deadline` | none |
| `CMD_RECV_MYCLUB_PRESENT` (HTTP, kind `RECV_MYCLUB_PRESENT`) | `pid, present_id, is_all` | `0x141cefe10`: `receive_result_list[{item: present, result}], _num` | Apply each present (add the card, manager, currency, item or scout), remove it, answer one element per present with its own `result` (`ERR_TOOMANYRECORDS` for a card that does not fit) | none |
| `CMD_GET_MYCLUB_LOGIN_BONUS` | `pid` | `0x141c0c6b0`: `login_bonus_list[present], _num, today_bonus_number, is_bonus` | The configured cycle; on the first request of a UTC day, `is_bonus` `YES`, advance the day, add that day's present to the present box | the cycle, reset hour |
| `CMD_GET_MYCLUB_ACHIEVEMENTLIST` | `pid` | `0x141c2a4b0`: `achievement_list[{achievement_category, milestone_list[{target_value, present}], milestone_list_num, received_all, value, received_milestone_level, is_new}], achievement_list_num` | Operator milestones per category with the player's progress `value` | milestones |
| `CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS` | `achievement_category, is_all` | `0x141c4b050`: `recv_achievement_list[{achievement_category, achievement_bonus{present, achievement_id}, received_all, received_milestone_level}]` | Move reached milestones' presents into the present box | none |
| `CMD_SET_MYCLUB_ACHIEVEMENT`, `CMD_SEND_MYCLUB_READ_ACHIEVEMENTLIST` | `achievement_category(_list)` | `result` | Advance `value` for client-reported categories; clear `is_new` | none |
| `CMD_GET_MYCLUB_SQUAD_BONUS_TARGET_PLAYERLIST` | `compe_id` | `0x141c18e40`: `gameplayer_id_list[...], need_player_num` | Players that earn an event's squad bonus; from `[[events]]` when an event names them, left out otherwise | per event |

Server-side achievement categories (CHOSEN to drive from server facts):
`PLAY_VSCOM_MATCH`, `PLAY_RANK_MATCH`, `GET_PLAYER_BY_AGENT`,
`GET_PLAYER_BY_SCOUT`, `EXTEND_PLAYER_CONTRACT`, `RECV_PRESENT`,
`CREATE_SQUAD`. The rest only through `CMD_SET_MYCLUB_ACHIEVEMENT`.

### 1.11 Store and currencies

The coin store (`0_coin`, `MenuBuyPesPoint*`, `CMD_GET_STORE_PRODUCT_LIST`,
`CMD_START_STORE_TRANSACTION`, `CMD_CHECK_MYCLUB_BUY_COIN`, Steam) stays
closed: it sells coins for money. The Store this design hosts is the
eFootball point exchange.

| Command | Sends | Reads | Answer | CHOSEN |
|-|-|-|-|-|
| `CMD_CHECK_MYCLUB_STORE` | `pid` | `0x141c61bf0`: `is_enable_myclub_coin, is_enable_subscription` | Unchanged: `NO`, `NO` | none |
| `CMD_CHECK_MYCLUB_BUY_COIN` | `product_id` | `0x141d23970`: `is_buy` | `NO` | none |
| `CMD_GET_MYCLUB_INCREASED_COINLIST` | `start_index` | `0x141bf19b0`: `increased_pes_point_list[{pes_point, no_use_pes_point, pes_point_type, gain_date, expiration_date}], _num, pes_point_buy, pes_point_free, index, increased_coin_list_total, use_expiration_date` | Coin grants from the ledger, all `pes_point_type` `FREE`; `pes_point_buy` 0, `pes_point_free` the balance; `use_expiration_date` `NO` | none |
| `CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST` | `pid` | `0x141bd4d60`: `store_list[{product_id, name, name_jp, title, body, price, entity_id, player_level, player_level_limit, contract_term, team_id, present_type, item{...}, receipt_deadline, count, limit_count, use_count}], store_list_num` | Operator products open now, `use_count` from the player's purchases | every product |
| `CMD_GET_E_FOOTBALL_POINT` (HTTP, kind `KONAMIID_API`) | `pid` | schema: `e_football_point_num` | The balance | none |
| `CMD_EXCHANGE_E_FOOTBALL_POINT` (HTTP, kind `KONAMIID_API`) | `pid, product_id` | schema: `e_football_point_num` | Refuse `ERR_INSUFFICIENT_POINT` when short and `ERR_ENABLE_BUY_NUM` past `limit_count` (INFERRED pairing); otherwise charge `price`, put the product into the present box as a present, answer the new balance. The flow's `1_exchange_player` exit (`MenuDispGetPlayerEFP`) suggests a player product is shown at once (INFERRED); the present box route works either way | none further |
| `CMD_GET_EFP_MOST_RECENTLY_EXPIRED_POINTS` (HTTP) | `pid, is_warning` | schema: `is_show_dialog, expired_point_list[{point, time}], expired_point_list_num` | `is_show_dialog` `NO`, list left out: points never expire | none |

A store priced in GP or coins is not a screen the client has, so "granted
free" and "priced in GP" are expressed through the parts it does have: free
grants as presents, GP and coin prices on agents, managers, rentals and
renewals, and eFootball point prices in the exchange store. An operator who
wants a GP-priced player sells it as a single-player agent (`SA_SINGLE`, pool
of one, `gp` price).

### 1.12 Weekly ranking, rankings, co-op

| Command | Answer |
|-|-|
| `CMD_ENTRY_MYCLUB_WEEKLY_RANKING`, `CMD_GET_MYCLUB_WEEKLY_RANKING_BASIC_INFO`, `CMD_GET_MYCLUB_WEEKLYPOINT_RESULT`, `CMD_GET_MYCLUB_WEEKLY_RANKING(_BYID)` (HTTP, kinds `MYCLUB_WEEKLY_RANKING(_BYID)`), `CMD_GET_MYCLUB_RANKING(_BYID)` (HTTP, kinds `MYCLUB_RANKING(_BYID)`, table `0x143801e78`) | Out of scope here; they belong with the ranking work (`pes_service_gate::rankings`). Unchanged |
| `CMD_GET_MYCLUB_ALL_COOP_MEMBER_LIST` (`0x141dd96d0`), `CMD_GET_MYCLUB_CONFIRM_COOP_SQUAD` (`0x141ddfc40`), `CMD_SET_MYCLUB_COOP_MEMBER_LIST` | Each member's elected card, rendered from the owning player's inventory; carries `parameters` and so waits for U1 |

### 1.13 Unchanged

The (a) rows of `docs/pes-online-events-and-myclub.md` stay as they are,
except where a section above extends them (`CMD_GET_MYCLUB_USER_INFO`,
`CMD_CREATE_MYCLUB_TEAM`, `CMD_GET_MYCLUB_MAIN_SQUAD`,
`CMD_SET_MYCLUB_SQUAD_GAMEPLAYER`, `CMD_SEND_MYCLUB_MATCH_RATING`,
`CMD_RESET_MYCLUB_TEAM`, which now also clears the economy records).
`CMD_GET_RANDOMSELECTION_LOTTERY_LIST` is offline Random Selection, not
myClub, and stays (c).

## 2. Data model

### 2.1 The catalogue (server side, read-only at run time)

Built at start-up from the game database (section 4) and the operator's
config (section 3), checked, and shared by every connection.

- **Player entries.** Keyed by `gameplayer_id`. From the database: name,
  `team_id`, `nation_id`, position, packed attribute words, and an overall
  (section 4). Derived: rarity from the bands. Operator overrides: overall,
  rarity, tags (`legend`, `featured`), a price override, `level_limit`.
- **Manager entries.** Keyed by the client's `coach_id` (`Coach.bin`'s id,
  `MyclubCoach.bin`'s with bit 19 set), with operator-set `overall`, `management`,
  `adaptability_rate`, prices and contract length.
- **Pools.** Named sets of player entries defined by filters (overall range,
  rarity, positions, teams, nations, explicit ids, exclusions). Agents,
  scouts, rentals, trades, the starter squad and COM opponents all draw from
  pools.
- **Agents, scouts, rentals, manager market, store products, login bonus
  cycle, achievement milestones, operator presents.** Each a config table.
- **Price and progression tables.** Rarity bands, level curve and caps,
  contract prices and lengths, sell prices, `gameplayer_cost` by overall,
  match rewards.

Validation at start-up, failing the start with the entry and value named, as
`[[events]]` already does: every enum spelling against the client's tables
above; every `gameplayer_id` and `coach_id` present in the loaded database;
every pool non-empty; every agent's rates summing to a positive weight over
rarities its pool contains; the starter pool able to fill 18 slots.

### 2.2 Player state (per `pid`)

Kept in `PlayerSettings` and through the World as
`Command::SaveProfileData`, the way `pes2021_myclub.rs` keeps the team and
squads. Keys CHOSEN, prefix `pes2021.myclub.`:

| Key | Fields | Size bound |
|-|-|-|
| `wallet` | `gp`, `coins_free`, `efp`, `progress_status`, `first_memberlist`, `first_agent_multiple`, `next_card_uid`, `next_coach_uid`, `login_day`, `login_index`, `com_level`, `com_streak`, `ledger_seq` | one line |
| `cards.N` (N = 0..3) | one line per card: `uid, gid, lvl, exp, term, games, goals, assists, rate_sum, rate_n, prot, rental_until, add_skill, src, at` | 100 cards per record at about 80 bytes each, about 8 KB |
| `coaches` | one line per manager: `uid, cid, term, overall, management, adapt, at` | `coaches_max` |
| `items` | `type:variation=count` | table-sized |
| `scouts` | one line per scout stack: `skill_category, skill_id, grade, count` | `scouts_max` |
| `agents` | `uses` (per agent: `use_count`), `checked` (agents whose draw rates the player opened); box remaining multiset and resets not built | open agents |
| `presents` | one line per present: `present_id, kind, entity, count, level, term, item, deadline` | `presents_max` |
| `achievements` | per category: `value, received_level, is_new` | 24 categories |
| `store` | per product: purchased count | open products |
| `history` | ring of the last `history_keep` ledger entries | 100 lines |
| `match` | the pending bonus and experience of the last result; the vs-COM opponent and side issued | one result |

Budget against the store's limits (`crate::player_settings`):
`MAX_RECORDS_PER_PLAYER` is 128; today's myClub uses up to 3 + 10 squads + 10
squad plans; this adds 14, about 37 in all. `MAX_VALUE_LEN` is 96 KiB; no
record above comes near it. A 300-card inventory is 3 records.

**Atomicity.** One action changes several records (a draw changes the wallet,
a cards record, `agents` and `history`). The handler computes every new
record first, checks each against the store's limits, and only then saves
them all, in memory and as one chain of `Command::Both`. The World applies a
`Both` as one `apply` and returns one outcome (`pes-world/src/world.rs`, READ),
and storage writes a batch and its checkpoint in one transaction
(`pes-storage-sqlite`, READ). That the events of one outcome never straddle two
batches is INFERRED and gets a test in step 2.

**The HTTP commands need a write path they do not have.**
`CMD_RECV_MYCLUB_PRESENT` and the eFootball point commands arrive over HTTP
(`pes-service-gate`), which reads `PlayerSettings` but cannot send a World
command (`key_value_documents` is a read callback, READ). CHOSEN: the HTTP
handler mutates through the same economy service the TCP handler uses, and
hands the resulting saves to the runtime, which issues them on the player's
live menu connection (a player only reaches these screens connected to the
menu server). With no live connection for that `pid`, the command is refused
with `ERR_DATABASE` and nothing changes. This is a seam to build in step 8.

**Concurrency.** The economy service takes a per-`pid` lock around read,
compute and save, because the TCP and HTTP paths can act for one player at
once.

**Unique ids.** `gameplayer_unique_id` and `coach_unique_id` come from the
wallet's counters, never reused. Whether they must be unique across players
is U4.

### 2.3 The ledger

Every change of a balance or an inventory appends one history line:
`date, history_data_kind` (`REWARD SIGN TRADE DISMISS CONSUMPTION ...`,
`0x143802a90`), what came in, what went out. It feeds
`CMD_GET_MYCLUB_HISTORYLIST` and `CMD_GET_MYCLUB_INCREASED_COINLIST`, and it
is the audit trail an operator reads when a player says a draw vanished. The
ring keeps the last `history_keep`; the server log keeps everything.

## 3. Configuration

One `[myclub]` table in `revoserver.toml`. Every key has a default, so
`[myclub] enabled = true` and a `game_dir` give a working economy. Rates are
weights, not percentages; prices are integers; times are Unix seconds or UTC
dates as `[[events]]` takes them.

**As built**, `[myclub]` accepts: `enabled`, `game_dir`, `pesdb_dir`,
`overall_overrides`, `default_overall` (70), `inventory_max`, `coaches_max`,
`history_keep`, `coach_market_days` (7), `agent_market_days` (7),
`default_market` (true: an empty `[[myclub.agents]]` or `[[myclub.store]]`
takes the default set in `docs/admin.md`, "myClub tuning"),
`[myclub.tutorial_agent]` (`enabled`, `id`, `name`, `type`, `pool`, `gp`,
`draws`, `rates`), `[myclub.start]`, `[myclub.rarity]`,
`[myclub.levels]`, `[myclub.contracts]`, `[myclub.rewards]` (plus
`com_teams`, the vs COM clubs), `[myclub.starter]` (`pool`, `teams`,
`contract`, `coaches`, `rentals`, `rental_contract`), `[[myclub.pools]]`, `[[myclub.coaches]]` and
`[[myclub.agents]]` (`opens`/`closes` optional), `[myclub.coach_norma]`
(`division`, `sim`, `vscom`, each 30, and `points`, `{ win = 3, draw = 1,
loss = 0 }`). Unknown keys stop the start,
so the example's `scouts_max`, `presents_max`,
`[[myclub.scout_market]]`, `[[myclub.rental_pool]]`, `[myclub.trade]`,
`[[myclub.store]]`, `[[myclub.login_bonus]]`, `[[myclub.achievements]]` and
`[[myclub.presents]]` are refused until their step is built. With overall
flat at 70, the example's `starter` pool (`overall = [60, 69]`) matches no
player and is refused too; the default starter needs no pool. A minimal
working table:

```toml
[myclub]
enabled = true
game_dir = "/path/to/eFootball PES 2021"

[[myclub.pools]]
name = "all"

[[myclub.agents]]
id = 1
name = "Standard Agent"
type = "SA_SINGLE"
pool = "all"
gp = 10000
coins = 100
rates = { bronze = 1 }
```

The design's full table follows.

```toml
[myclub]
enabled = false                      # off: today's behaviour, purchases refused as unaffordable
# Where the game's database comes from (section 4). One of these.
game_dir = "/path/to/eFootball PES 2021"   # reads Data/dt10_x64.cpk and the newest download/dt80_*_x64.cpk
# pesdb_dir = "/srv/pes/pesdb"       # or a directory holding an extracted common/etc/pesdb
inventory_max = 300                  # cards a player may hold; sent as gameplayer_list_max
coaches_max = 50
scouts_max = 200
presents_max = 200
history_keep = 100

[myclub.start]                       # granted on CMD_CREATE_MYCLUB_TEAM
gp = 100000
coins = 0
efp = 0

[myclub.rarity]                      # default_overall bands, lowest overall of each
black = 85
gold = 80
silver = 75
bronze = 70                          # below bronze is white

[myclub.levels]                      # level cap by rarity, experience per level step
cap = { white = 30, bronze = 35, silver = 40, gold = 45, black = 50 }
exp_per_level = 100
exp_growth = 1.08                    # each level needs exp_per_level * exp_growth^(level-1)
exp_per_match = { win = 150, draw = 120, loss = 100 }
exp_bench = 0.5                      # factor for a card that came on

[myclub.contracts]
length = 10                          # matches added by a renewal or a signing
renew_gp = { white = 300, bronze = 600, silver = 1200, gold = 2500, black = 5000 }
renew_gp_per_level = 50
renew_coins = { white = 10, bronze = 20, silver = 40, gold = 60, black = 100 }
sell_gp = { white = 500, bronze = 1000, silver = 3000, gold = 8000, black = 20000 }
cost_by_overall = [[85, 10], [80, 7], [75, 4], [70, 2], [0, 1]]   # gameplayer_cost

[myclub.rewards]                     # per finished myClub match, vs COM and online
gp = { win = 2500, draw = 1500, loss = 1000 }
coins = { win = 0, draw = 0, loss = 0 }
efp = { win = 50, draw = 30, loss = 20 }
online_factor = 1.5                  # online matches pay more than vs COM
com_ladder = ["VERYEASY", "EASY", "NORMAL", "HARD", "VERYHARD", "HARDEST", "LEGEND"]
com_start = "NORMAL"
com_promote_after = 3                # consecutive wins to move up a level
com_demote_after = 3                 # consecutive losses to move down

[myclub.starter]
pool = "starter"                     # 18 cards drawn from this pool, at least 2 per position group
contract = 10
coaches = []                         # empty: every MyclubCoach.bin manager
rentals = []                         # goalkeepers' gameplayer_ids offered on loan; empty: one per starter club, five at most
rental_contract = 5                  # matches on the loan

[[myclub.pools]]
name = "starter"
overall = [60, 69]

[[myclub.pools]]
name = "all"
overall = [60, 99]
# teams = [101, 102]; nations = [...]; positions = ["CF", "GK"]; ids = [...]; exclude = [...]

[[myclub.agents]]
id = 1
name = "Standard Agent"
type = "SA_RANDOM_BOX"               # SA_RANDOM_BOX, SA_COMP_BOX, SA_SINGLE, TA_SINGLE
pool = "all"
gp = 10000                           # price in GP; 0 means not sold for GP
coins = 100                          # price in coins; 0 means not sold for coins
draws = 1                            # get_player_num
rates = { black = 1, gold = 9, silver = 30, bronze = 60 }
opens = "2026-10-01"
closes = "2030-01-01"
limit = 0                            # draws per player; 0 = unlimited

[[myclub.agents]]
id = 2
name = "Featured: one player"
type = "SA_SINGLE"
pool = "featured-1"
gp = 50000
draws = 1
rates = { black = 1 }

[[myclub.scout_market]]
skill = { category = "POSITION", id = 11 }
grade = 3
sell_gp = 500

[[myclub.coaches]]
id = 524294                          # the client's coach_id: Coach.bin's id, or MyclubCoach.bin's | 0x80000 (here ESPIMAS, 6)
gp = 20000
coins = 0
contract = 10
overall = 70
management = 50
adaptability_rate = 60000              # thousandths of a percent: 60%

[[myclub.rental_pool]]
pool = "starter"
gp = 1000
contract = 5

[myclub.trainers]                    # built; see "Trainers (built)"
max = 100
exp = { white = 300, bronze = 500, silver = 1000, gold = 2000, black = 4000 }
exp_per_level = 20                   # added per level of the converted card above 1
item_exp = [1000, 3000, 6000]        # SPECIAL_TRAINING_COACH SMALL, MEDIUM, LARGE

[myclub.trade]
duplicates_needed = { white = 2, bronze = 2, silver = 3, gold = 3, black = 5 }
pool = "all"

[[myclub.store]]                     # the eFootball point exchange store
product_id = 1
name = "Gold player"
price = 500                          # eFootball points
present_type = "PLAYER"              # any present_type of table 0x143801010
entity_id = 0                        # 0 with a pool: drawn from the pool at exchange
pool = "all"
rarity = "gold"
contract = 10
limit = 1                            # per player; 0 = unlimited

[[myclub.login_bonus]]               # the cycle, day 1 first
present_type = "GP"
count = 1000

[[myclub.achievements]]
category = "PLAY_VSCOM_MATCH"
milestones = [ { target = 10, present_type = "GP", count = 5000 },
               { target = 50, present_type = "PES_POINT", count = 100 } ]

[[myclub.presents]]                  # operator grants, delivered to the present box
to = "all"                           # or a list of pids
title = "Welcome"
present_type = "PES_POINT"
count = 300
deadline = "2027-01-01"
```

The `[[myclub.presents]]` table is read on every present-list request, as
the online news is (`pes2021_menu.rs` `OnlineNewsFeed`), so a grant reaches
players without a restart; each grant has an id and a player claims it once.

## 4. The player database at run time

Nothing from the game is shipped in this repository. The server reads the
operator's own installed files at start-up, and every test uses a synthetic
database built in the test.

**Where.** `game_dir` names the install. The server opens
`Data/dt10_x64.cpk`, then the `download/dt80_*_x64.cpk` packs in the order
`download/DpFileList.bin` gives (INFERRED that the client loads them in that
order and a later file wins; the fallback is name order), and takes the last
`common/etc/pesdb/{Player,PlayerAssignment,Team,Coach,MyclubCoach,MyclubTactics,MyclubTacticsFormation}.bin`
found. `pesdb_dir` instead names an already extracted directory, for an
operator who runs the server away from the game.

**How.** A small reader in Rust (a new crate, `pes-gamedata`): the CPK table
of contents (`@UTF` tables, CRI's rolling XOR when masked) and the ESYS zlib
wrapper, the same two formats `tools/cpk-list.py` already reads, rewritten
from the formats, not from that script's structure. Only the table of
contents and the seven files are read, never the multi-gigabyte packs whole.

**What is extracted.**

| Value | From | Grade |
|-|-|-|
| `gameplayer_id` | `Player.bin` `+0x08` | READ unique, INFERRED id |
| Name | `Player.bin` `+0x81` (and `+0xbe`, `+0xfb`) | READ by inspection |
| Club and squad order | `PlayerAssignment.bin` | INFERRED fields |
| `team_id` list and club names | `Team.bin` | record size not settled (1,532 bytes fits); U3 |
| Position, position ratings, abilities, height, weight, age, one-bit flags (the 108 parameters) | `Player.bin` `+0x0f..+0x43` | READ (`0x1414cd260`, "The 108 parameters") |
| `nation_id`, foot | `Player.bin` | not read |
| Overall | computed | CHOSEN formula (U2) |
| Manager ids and names | `Coach.bin` (id at `+0`), `MyclubCoach.bin` (192-byte records, `coach_id` = `+0 \| 0x80000`) | READ (`0x1414f91f0`, `0x1414c3560`) |

**Reading the packed fields (U2).** The record layout of `+0x14..+0x43` has
to come from the client, not from an external editor. The method: find the
function that unpacks a `Player.bin` record (it reads the file whose name
`common/etc/pesdb/Player.bin` the client holds as a string; cross-reference
it, follow the loader to the per-record unpack, and read the shifts and masks)
with the headless Ghidra pipeline, then check the unpacked values against the
game's own player screen for three players. Until then the extractor takes
`gameplayer_id`, names and clubs only, and the operator gives overall per
pool entry or accepts a flat default (CHOSEN 70) for every player.

**Overall.** The client computes the overall it shows; the formula is not
read. `default_overall` is used by this server for rarity, prices and pool
filters, so a CHOSEN approximation is enough: the mean of the position's
key abilities, with an operator override file (`overall_overrides`, a TSV of
`gameplayer_id, overall`). Whether the client shows `default_overall` or its
own computation is part of U1's read.

**Inspection tool.** `revoserver-gamedata <game_dir> [--tsv out.pesdb.tsv]` (or
`--pesdb <dir>`; `crates/pes-gamedata/src/bin`) lists what the server would
load (counts, the pack each file came from, and in the TSV ids, names, clubs,
shirt numbers and squad order), so an operator can write pools without
guessing. Its output goes to the operator's own
directory; `.gitignore` gets `*.pesdb.tsv` so an extract is never committed.

**Version agreement.** Every client in a match must hold every
`gameplayer_id` the server sends. A client on an older data pack than the
server's database would be sent ids it does not have. CHOSEN: the server
records the data pack it loaded (the highest `dt80` number) and compares it
with the `dlc_version` each client reports in `CMD_CHECK_CHEAT`
(`crate::cheat`); a mismatch logs a warning naming both and, with
`[myclub] require_same_datapack = true`, refuses `CMD_GET_MYCLUB_USER_INFO`
with `ERR_DIFFDCVERSION` (in the client's error table, `0x143802570`, READ).
How `dlc_version` maps to a `dt80` number is not read (U9).

## 5. Implementation plan

Each step is one reviewable change with its own tests, then one client run
that can come out more than one way. The outcomes listed are what each run
distinguishes; a run that cannot distinguish them is not spent.

**Step 0. Static reads, no client.** Before any code that sends a card:

- U1: decompile the `CMD_GET_MYCLUB_GAMEPLAYERLIST` decoder (`0x141cae580`)
  around `0x141cafdf0` to get the card struct's member offset for
  `parameters`, then the consumers of that member: does the card screen read
  abilities from it, or from the database by `gameplayer_id`, and how many
  words does it expect. The same for `CMD_GET_PLAYER_PARAMETERLIST`'s reply.
- U2: the `Player.bin` record unpack (section 4).
- U5: the branch in `ProcessJoinMode`'s and `ProcessGetMyTeamData`'s process
  code that chooses `0_newmode` over `1_continue`, and the value of
  `progress_status` it tests.
- U4: the width of `gameplayer_unique_id` in the card struct, and whether any
  table keys cards by it alone.
- U6: `rate_table`'s shape at `0x141cc68b2`.
- The `KONAMIID_API` reply format. Answered 2026-10-02: the same as every
  HTTP command of the generation (MessagePack to PES 2021), with the schema's
  keys; see "The HTTP kinds, read 2026-10-02" below.

Output: an addendum to this document with each answer and its address.

Built: steps 1 to 7, as "What is built" lists. Each step's client check
below is still to be run.

**Step 1. Game data reader.** `pes-gamedata` (CPK TOC, ESYS, `Player.bin`,
`PlayerAssignment.bin`, `MyclubCoach.bin`), the inspection tool, and
start-up loading behind `[myclub]`. Tests: synthetic CPK and records; a
startup test that a missing or unreadable `game_dir` stops the server with
the path named. Check on the operator machine: the tool reports 17,782
players from `dt10_x64.cpk`, and the newest `dt80`'s own count when one is
installed. No client run.

**Step 2. Catalogue, config, economy store.** Config parsing and validation
(section 3), pools, the wallet and inventory records, the ledger, atomic
multi-record saves through `Command::Both`, the per-`pid` lock. Tests: every
validation error names its entry; a restart restores wallet and cards
exactly; a draw that would exceed `MAX_RECORDS_PER_PLAYER` changes nothing;
one outcome's events land in one storage batch. No client run.

**Step 3. A new club with a starter squad.** `CMD_GET_MYCLUB_USER_INFO`
(wallet, `progress_status`), `CMD_SEND_MYCLUB_PROGRESS_STATUS`,
`CMD_GET_MYCLUB_DEFAULT_COACHLIST`, `CMD_CREATE_MYCLUB_TEAM` granting the
starter squad, `CMD_GET_MYCLUB_GAMEPLAYERLIST`, `CMD_GET_MYCLUB_COACHLIST`,
`CMD_GET_MYCLUB_MAIN_SQUAD` with cards, the `IS_FIRST` flags. Client run, one
client, fresh player: create a club.
Outcomes: (a) `MenuDecideGameplayerList` shows 18 named players with the
right faces and stats, then the main menu: cards render from the database and
`parameters` may stay omitted; (b) players named right with blank or zero
stats: `parameters` is required, U1's answer decides the content; (c) a
crash or `CODE:` dialog: read the code, back to step 0 with its literal; (d)
the welcome flow repeats: `progress_status` is wrong, U5.

**Step 4. vs COM.** `CMD_GET_MYCLUB_VSCOM_OPPONENT`,
`CMD_SET_MYCLUB_VSCOM_GAMERESULT`, `CMD_GET_MYCLUB_GAME_BONUS`,
`CMD_GET_MYCLUB_GAMEPLAYER_EXPERIENCE`, `CMD_GET_MYCLUB_COM_MATCH_INFO`,
contract accounting. Client run: play one vs COM match.
Outcomes: kickoff against the configured club with its real players, and a
result screen showing `gain_gp` and experience: the loop works; kickoff
against an empty or wrong team: the opponent's member list needs U1's
`parameters`; no kickoff: the server log shows which command preceded the
stop; after the match, contracts on the squad screen down by one.

**Step 5. Online myClub.** The myClub window (U8), crediting
`CMD_SEND_GAME_RESULT` and `CMD_SEND_MYCLUB_MATCH_RATING`, the same bonus
path. Client run: two clients (local driver scripts), one online myClub match.
Outcomes: both result screens show their bonus and both wallets change by the
configured amounts: credited; only one changes: only one client reported, as
`docs/pes-online-events-and-myclub.md` warns; neither: the window is not
entered and U8 is wrong.

**Step 6. Agents.** Market list, draw rates, pools, `CMD_USE_MYCLUB_AGENT`,
boxes. Client run: sign one player for GP, one for coins after a coin grant.
Outcomes: the draw animation, a new card in the member list, the balance
down by the price; or the insufficient-funds dialog when short (already the
default today, so it must still appear with an empty wallet).

**Step 7. Contracts, sales, managers, rentals.** `CMD_EXTEND_*`,
`CMD_SELL_*`, manager market and purchase, rentals. Client run: let a card
reach 0 matches, try to enter a match (expect the client's contract warning),
renew it, enter. Sell one card, buy one manager.

**Step 8. Presents, login bonus, achievements, the HTTP write path.**
`RECV_MYCLUB_PRESENT` added to the PES 2021 URL kinds, the runtime write
seam, operator grants. Client run: an operator grant appears in the present
box after a menu refresh and claiming it changes the balance; the login bonus
shows once per UTC day.

**Step 9. The Store.** `KONAMIID_API` added to the URL kinds,
`CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST`, `CMD_GET_E_FOOTBALL_POINT`,
`CMD_EXCHANGE_E_FOOTBALL_POINT`, `CMD_GET_EFP_MOST_RECENTLY_EXPIRED_POINTS`.
Client run: open Store, choose eFootball points, buy one product.
Outcomes: the product list with prices and the balance, then the exchange
dialog and the item in the present box: done; the category is greyed out or
a Konami ID dialog: the client gates eFootball points on a linked Konami ID,
read that gate (U10); `ERR_KONAMIID_MAINTENANCE`: the reply format is wrong.

**Step 10. Scouts, items, trades, trainers, co-op lists.** After U7 for
scouts and U1 for skill and aptitude items. One client run per feature.

**Step 11. Auctions** as a server-run scout market, if wanted.

**Step 12. PES 2017.** Its own command set (below), its schema's field cut
(`retain_read`), its own client runs.

## 6. Risks

- **Reply shapes that crash.** An empty list sent as `[]` aborts the
  MessagePack generation's decoders (`pes-proto/src/kv2021.rs`, OBSERVED on
  PES 2017); the encoder already leaves empty lists out and keeps the count.
  `pes2021_menu.rs`'s module note says the opposite for its own replies (a
  count without its list crashes); the two notes disagree on the empty case
  and the encoder's rule is the one the tests hold. Either way, never send a
  non-zero count with fewer elements than it says. Records must stay nested
  binary values (the same file: an inline map faulted a client). Every new
  reply gets a test that encodes it through `kv2021` and checks both rules.
- **A myClub squad for a player with no club crashes** (Matchday,
  `STATUS.md`). Any reply that renders a squad must render nothing, not an
  empty squad, for a player with no team.
- **Unknown `gameplayer_id`s.** A card whose id the client does not have is
  untested; it may render blank or fault. Start-up validation covers the
  server's database; version agreement (section 4) covers the clients'.
- **`parameters` wrong in length or content** could fault the card screen or
  give players wrong abilities in a match, which is worse than a crash because
  it looks like it works. U1 is read before any card is sent with it.
- **Reply size.** A 300-card `CMD_GET_MYCLUB_GAMEPLAYERLIST` is a large
  message (the card record has about 45 fields). The envelope can split a
  payload across frames (`envelope.rs`); whether the client reassembles a
  reply this large is untested. Step 3 includes an encoder test at
  `inventory_max`, and one client run uses a full inventory.
- **Two clients, one player.** A player connected twice could double-spend;
  the per-`pid` lock serialises it, and the World already admits one session
  per player (INFERRED from the login path).
- **Economy balance** is the operator's, not a correctness risk; the defaults
  are deliberately generous so a fresh server is playable.

## 7. The biggest unknowns

| Id | Unknown | Blocks | How to settle |
|-|-|-|-|
| U1 | What `parameters`/`enhanced_parameters` hold and how many words; whether the client falls back to its database when they are absent | card stats, COM squads, parameter lists, skill items, co-op | **read** 2026-10-04: 108 values, the client's conversion of `Player.bin` (section "The 108 parameters"); absent, the client uses its own record. Growth by level is not in the client |
| U2 | `Player.bin` packed layout and the overall formula | rarity, prices, pools by position | step 0 static read of the record unpack |
| U3 | `Team.bin` and `MyclubTactics*.bin` field meanings | club names, manager stats | manager ids and the formation fallback are read; stats stay operator values |
| U4 | `gameplayer_unique_id` width and scope | inventory ids | step 0 |
| U5 | The `progress_status` sequence and the new-club branch | entry | step 0, then step 3 |
| U6 | `rate_table` shape | draw rate screen | read: a list of integers per rarity, 100000 = 100% (section 1.3); the rarity order is INFERRED |
| U7 | `skill_id` meaning per scout category | scouts | `TEAM` and `COUNTRY` read (a club, a country); the fixed label table for the rest is not transcribed (section 1.4) |
| U8 | What marks an online match as myClub on the server | online rewards | read the quick-match entry from `ProcessCheckMatchSquad` |
| U9 | `dlc_version` against the data pack | version agreement | a client run logging `CMD_CHECK_CHEAT` with the server's data pack |
| U10 | Whether eFootball points need a linked Konami ID client-side | the Store | in part: the functional blockade gates the category (below); the link itself is the cooperation check |

## The HTTP kinds, read 2026-10-02

Every myClub-adjacent HTTP kind is now in the URL list, answered by
`pes_service_gate::rankings` (the boards) and
`pes_service_gate::account_services` (the rest). Each command object is
built by name from a registry (`0x1434e1d70` and on); the function naming it
is a state function of the screen below. READ, static.

| Kind | Sent by (PC) | Answer |
|-|-|-|
| `MYCLUB_RANKING`, `_BYID` (also PES 2017) | `TaskOnlineRanking` (`0x14106f5d0`; PES 2017 `0x34b9e21`) | players holding a myClub team, by their record; `team_id` the base club (CHOSEN) |
| `MYCLUB_WEEKLY_RANKING`, `_BYID` | `TaskOnlineRanking` (`0x14106f830`) | the same players by this week's league points, Monday 00:00 UTC (CHOSEN) |
| `RECV_MYCLUB_PRESENT` | `OnlineMyClubRecvPresent` (`0x1413d8a90`) | an empty receipt list: the box never holds a present |
| `KONAMIID_API` | `MenuSelectEulaNation` (login), `OnlineSettingsSubMenu`, `OnlineCheckKonamiIdCooperation`, `MenuOnlineMyClubStoreTypeSelect`, `OnlineMyClubExchangeEFootballPoint`, `OnlineMyClubCheckExpiredEFootballPoints`, `OnlineMyClubEFPStoreTypeSelect` | blockade `YES`/`YES`, not linked, the wallet's eFootball points, nothing expired; link URL and exchange `ERR_KONAMIID_MAINTENANCE` |
| `STORELINK` | `TaskStoreLink` (`0x141037540`), from the top menu's store tile | `NOERR`; the task then opens the platform store |
| `LOCAL_GAMERELAY` | `OnlineSettingInit`, `OnlineMatchdayProcGetCompeDetail` | `NOERR` |
| `PLAYDATA_MATCH` | `CmnUpdatePreMatch`, `ProcessMatchEnd`, `MatchResultRematchMenu` | `NOERR` |

The blockade (U10, in part): `MenuOnlineMyClubStoreTypeSelect`
(`0x140d2e850`) disables the eFootball point category when either flag is
set or the command fails; `OnlineSettingsSubMenu` (`0x140ac1830`) drops its
Konami ID entry on `is_blocked` or a failure; the cooperation check
(`0x1413a1650`) leaves by `failed_onsetting` or `cooperation_no_store` on
`is_blocked`. Both flags are answered `YES` (CHOSEN) until step 9's exchange
is built; that step's run then answers them `NO` and reads the cooperation
check's linked branch.

`MatchResultRematchMenu` (READ 2026-10-13, vtable `0x1425bfcf0`): three
choices named in its layout, `proceed` (Play Rematch), `plan` and `topMenu`
(`0x1404de390`, names at `0x1425bfb48`). `proceed` sends `CmdSetPlaydataMatch`
(the `PLAYDATA_MATCH` row above) and returns `proceed` to the match flow. No
`CMD_*` goes to the server. The flow after it (`MatchSetupRematch`,
`MatchRematchPlan`) is not read.

Left as seams: the Steam store (`STEAM_STORE_*`, real money, built only by
`MenuOnlineMyClubPesPointPurchase`'s `Store@onlinesystem`; its error table
pairs only `ERR_INVALID_TICKET` and `ERR_DATABASE`), and `WEB_API` and the
four `TRIAL_*` kinds, which no PC code creates.

Not checked on a client. A run that opens each screen above and finds no
error dialog, and the server log line `account service requested` or
`ranking board requested` with the kind, is the check.

## PES 2017

PES 2017 has the same myClub shape with older commands
(`docs/pes-online-events-and-myclub.md` lists its 104): agents are bought
(`CMD_BUY_MYCLUB_MARKET_AGENT`, `CMD_GET_MYCLUB_AGENTLIST`), there is a
lottery-skip report (`CMD_SEND_MYCLUB_LOTTERY_SKIP`), scout auctions have
fewer commands, and there is no eFootball point store, so its Store is closed
and coins are granted only through presents. The catalogue and player state
carry over unchanged; the database comes from PES 2017's own
`Data/dt10_win.cpk` (`common/etc/pesdb/Player.bin`, 665,486 bytes in its
table of contents, READ), whose layout is separate work.

## Presents, login bonus, achievements, Store and items, read 2026-10-02

Read from `PES2021.exe` with the headless Ghidra project (decompiles of the
addresses below) and from `Data/dt16_all.cpk`'s flow files. READ unless
marked. Code: `crates/pes-era-keyvalue/src/pes2021_myclub_presents.rs`;
tests in `crates/pes-era-keyvalue/tests/pes2021_myclub_economy.rs`.

### Presents (built)

- **The present record** is read by converter `0x141014cd0`: it keeps
  `present_id`, `name`, `title`, `body`, `entity_id`; `present_type` through
  table `0x143801010`; `type` through the agent types `0x143801e48`;
  `item_type` (`0x1438017f0`) and `item_variation` (`0x143801cc8`, `NONE SMALL
  MEDIUM LARGE`); `grade` and the skill only for `SCOUT`; `player_level` and
  `contract_term` only for `RENTAL_PLAYER` and `PLAYER`. `name_jp` is dropped.
- **`CMD_RECV_MYCLUB_PRESENT`**: the request carries `present_id` and
  `is_all` (`0x1410de590`). The reply handler (`0x1410de6a0`) removes the
  received presents from the client's own box itself (the one named, or all),
  then reads each `receive_result_list` element `{item: <present>, result}`,
  `result` from table `0x143802b28`: `SUCCESS_ADDED SUCCESS_EXTEND
  FAIL_DUPLICATE FAIL_FULL FAIL_KONAMIID_MAINTENANCE`, and counts the
  elements by present type and result. The process (`0x1413d8a90`) exits by
  `return` on any top-level result but `NOERR`; on `NOERR` it refetches
  `CmdGetMyclubGameplayerlist` when a `PLAYER` or `RENTAL_PLAYER` was received
  (`0x1413d9750`), then picks its closing dialog from the counts
  (`0x1413d9570`) and exits by `onerecv`, `allrecv`, `allrecvbacklist`,
  `proceedbackmain` or `player_received` (flow `ProcessRecvPresent`).
- The box screen (`0x140d0c100`, `0x140d0c3c0`) draws one row per present
  and its own empty message on an empty list.

Built: the box (`pes2021.myclub.presents`), the items held
(`pes2021.myclub.items`), `CMD_GET_MYCLUB_PRESENTLIST`, `present_num`, and
the HTTP receive. CHOSEN: an operator grant (`[[myclub.presents]]`, `id`,
`pids` (empty for everyone), `title`, `body`, `opens`, `deadline`,
`present = {...}`) is delivered once per player, when the player next opens
the box or the main menu; `[[myclub.match_presents]]` (`every`, `title`,
`present`; default a Contract Renewal Ticket, `ITEM` `EXTEND_PLAYER`, every 5th
myClub match) after vs COM and online results; `presents_max` (200) and
`present_days` (30). `receipt_deadline` is Unix seconds and a player
present's `contract_term` is in the card's unit, 90 per match (both
INFERRED). A manager already held has its contract extended
(`SUCCESS_EXTEND`); a card, manager or scout that does not fit stays in the
box (`FAIL_FULL`). `AGENT` and `UNIFORM` presents are refused at start-up.

**The HTTP write path** (section 2.2's seam): `http_answer` changes the
player's records under the economy's lock and posts them to the economy's
outbox (`Economy::post`); the player's menu connection hands them to the
World ahead of its own on its next command (`Pes2021MyClub::world_side_effect`).
CHOSEN: until then the change is in memory only. The gate's
`AccountState::myclub` callback carries it (`crates/pes-server/src/main.rs`,
`account_state`); without the economy the box answers empty as before.

Live check: grant `PES_POINT` 300 in `[[myclub.presents]]`, open myClub. The
main menu's Present Box shows a count of 1; the box lists "Grant" with 300
myClub Coins; receiving it shows the client's closing dialog and no error, the
coin balance on the Store and contract screens reads 300, and the server log
has `account service requested kind=RECV_MYCLUB_PRESENT` and a `myclub
ledger` line. A `PLAYER` grant leaves the box and appears in the member list
at its level. Five vs COM matches leave a Contract Renewal Ticket in the box.

### Login bonus (built)

- The reply handler (`0x1410ace40`) keeps `login_bonus_list` only when
  `is_bonus` is `YES` and the list is not empty, renumbers the days from 1
  itself, and takes `today_bonus_number - 1` as today's tile. The check
  process (`0x1413ed6f0`, flow `ProcessCheckLoginBonus`) goes on to the screen
  (`proceed`) only then and leaves by `skip` otherwise. The screen
  (`0x140d46e90`, `0x140d47060`) draws nine tiles and marks the days before
  today's as received.

Built: `CMD_GET_MYCLUB_LOGIN_BONUS` from `[myclub.login_bonus]` (`enabled`,
`reset_hour`, `days`, 1 to 9 presents; default seven days of GP, coins and a
Contract Renewal Ticket). CHOSEN: the first request of a UTC day (turning at
`reset_hour`) moves one day along the cycle, back to day 1 after the last, a
missed day not resetting it, and puts that day's present in the present box;
the wallet keeps the day and the place in the cycle.

Live check: open myClub on a fresh club. The login bonus screen shows seven
tiles with day 1 current; after it, the Present Box holds "Login Bonus: Day
1" with 1,000 GP. Re-entering myClub the same day skips the screen; the next
UTC day shows day 2.

### Achievements (built)

- **The category table has 25 entries, slot 0 `NONE`**, one slot before the
  table `enum-tables.txt` lists at `0x143801898`: getter `0x141b9f8e0` reads
  `0x143801890`, stored at `0x14021b5ed` from the string `NONE`, and the
  handlers loop below `0x19`.
- The client reports four categories itself with `CMD_SET_MYCLUB_ACHIEVEMENT`
  (the index each caller stores at the command's `+0x120`, turned into the
  spelling by `0x1410b6490`): `SET_CLOUD_MATCH_SQUAD` (`0x1413c49f0`),
  `CHECK_TACTICS_COMPARISON_MENU` (`0x140aa7fb0`),
  `GET_JUST_ONE_PLAYER_BY_SCOUT` (`0x1413ea0a0`, a scout set with one
  candidate) and `PERFECT_TEAM_SPIRIT` (`0x1413e7650`). The rest are the
  server's to count.
- `CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS` sends `is_all` `YES` and no category,
  or one category and `NO` (`0x1410bc220`). The handler (`0x1410bc370`)
  reads one `recv_achievement_list` element per present received and updates
  `received_milestone_level` and `received_all` itself; the dialog then
  refetches `CmdGetMyclubUserInfo` (`0x140d1de10`) and shows
  `CollectiveRecvDialog` for `is_all`. So a bonus is paid at once, not
  through the present box (the design above said the box; the client says
  otherwise).
- `CMD_SEND_MYCLUB_READ_ACHIEVEMENTLIST` sends the categories it showed as
  `achievement_category_list`, or `NONE` alone (`0x1410b9490`).

Built (`crates/pes-era-keyvalue/src/pes2021_myclub_achievements.rs`,
record `pes2021.myclub.achievements`). The server counts `RECV_PRESENT`,
`PLAY_VSCOM_MATCH`, `PLAY_RANK_MATCH`, `GET_PLAYER_BY_AGENT`,
`GET_PLAYER_BY_SCOUT`, `GET_COACH` and `EXTEND_PLAYER_CONTRACT`; the client's
four are counted from its reports, and a report of any other category is
acknowledged and not counted. CHOSEN: the default milestones (eleven
categories, GP, coins and a ticket), `is_new` set when a milestone is reached
and cleared when read, `achievement_id` the category index times 100 plus the
level, the main menu's counts (INFERRED by name), and achievements surviving
`CMD_RESET_MYCLUB_TEAM` so they are not collected twice.

Live check: play one vs COM match. The main menu's Achievements entry shows
one bonus waiting; the list shows "vs. COM" at 1 with its first milestone
reached and new; receiving it raises GP by 5,000 at once with no error, and
the next visit shows it read.

### The eFootball point store (built)

- The store category screen (`MenuOnlineMyClubStoreTypeSelect`,
  `0x140d2e850`) disables the eFootball point category when either blockade
  flag is set, when its commands fail, or when the client's region setting is
  `US` (compared at `0x14275c144`). The category goes straight to
  `eFootballPoint/MenuStoreList` (flow `MenuStoreCategoryList`); no Konami ID
  cooperation check is on that path (U10, answered for this path).
- The list is requested by the category screen's constructor (`0x140d5a7e0`).
- The exchange process (`0x1413f5870`) asks `CmdGetEFootballPoint`, words its
  confirmation by the product's present type (`RENTAL_PLAYER`/`PLAYER` by
  name, `ITEM` by item type, `UNIFORM`), sends `CmdExchangeEFootballPoint`,
  and on success refetches `CmdGetMyclubGameplayerlist` for a player (then
  `exchange_player`, showing the newest card whose `gameplayer_id` is the
  product's `entity_id`), `CmdGetMyclubItemlist` for an item,
  `CmdGetMyclubUserInfo` for a uniform. So an exchange is given at once, not
  through the present box, and a player product names its player in advance.

Built (`crates/pes-era-keyvalue/src/pes2021_myclub_store.rs`, record
`pes2021.myclub.store`): `[[myclub.store]]` (`product_id`, `name`, `title`,
`body`, `price` in eFootball points, `present = {...}` of type `PLAYER`,
`RENTAL_PLAYER` or `ITEM`, `limit`, `opens`, `closes`); empty by default,
which keeps the blockade on. With a product, `CMD_GET_KONAMIID_FUNCTIONAL_BLOCKADE`
answers `NO`/`NO` (`pes_service_gate::account_services`, `efp_store_open`),
which also shows Online Settings' Konami ID entry: its cooperation check finds
no link and the link URL stays `ERR_KONAMIID_MAINTENANCE`. Refusals, INFERRED
by name: `ERR_INSUFFICIENT_EFP_POINT`, `ERR_ENABLE_BUY_NUM` past `limit`,
`ERR_REFUSED` for a product not open, `ERR_TOOMANYRECORDS` for a card that
does not fit. eFootball points come from match rewards (`[myclub.rewards]
efp`), `[myclub.start] efp` and `E_FOOTBALL_POINT` presents; none expire.

```toml
[[myclub.store]]
product_id = 1
name = "Featured striker"
price = 500
limit = 1
present = { present_type = "PLAYER", entity_id = 104002, level = 5 }
```

Live check: with the product above and 500 points, Store shows the
eFootball Points category enabled; it lists "Featured striker" at 500; the
exchange dialog names the player, the exchange shows him and he is the newest
card in the member list; the balance reads 0, and a second exchange is
refused. With no `[[myclub.store]]` the default products are listed; with
`default_market = false` as well, the category stays greyed out as before.
Risk to watch: Online Settings now lists the Konami ID entry; selecting it
should end in the client's "unavailable" dialog, not a hang.

### Items (built)

- `CMD_EXTEND_MYCLUB_ITEM_GAMEPLAYER`'s handler (`0x1410afdd0`) sets the held
  `EXTEND_PLAYER` count to the reply's `extend_ticket` and the card's
  `contract_term` to `contract_term.contract_term`, so `extend_ticket` is the
  tickets left and the term is in the card's unit (90 per match).
- `CMD_USE_MYCLUB_ITEM_RECOVERY` reads `pes_point` alone (`0x141ca4e10`).

Built: the item list, a contract ticket renewing one owned card (not a loan)
by its `item_effect_arg` (CHOSEN, `[myclub.contracts] length`, 10 matches),
and recovery items spent (one `RECOVERY_ALL` for `is_all`, else one
`RECOVERY_ONE` per card; condition is not modelled, so spending is the whole
effect). Recovery items are not sold for coins (`ERR_REFUSED`); short items
are `ERR_UNUSABLE_ITEM_RECOVERY` (INFERRED by name). Items reach a player as
presents: the login bonus, the match presents, grants and the store.

Manager and skill items are built (next section), and Tactical Training
(below). Trainers are built (below).

### Tactical Training (built 2026-10-05)

Read from the client:

- The help texts: a Tactical Training item boosts "the tactical prowess of
  players in relation to how they play under certain Team Instructions",
  for the Preset Tactics selected in Squad Management; "the highest rating
  for tactical prowess of 99" (`0x790110`); the confirmation: "When your
  squad has fewer than 17 players registered or includes a player with a
  compatibility of 99 with the preset tactic, each individual player will
  experience improved results" (`0x22601f6`); the majority rule
  (`0x7e0225`).
- The confirmation (`OnlineMyClubConfirmationTacticalTrainingItem`,
  `0x1413f0790`) counts the item (type 4, `TACTICS_TRAINING`) and sends
  `CMD_USE_MYCLUB_TACTICAL_TRAINING` with `squad_id`, `coach_unique_id`,
  `is_offensive_formation` (YES/NO from the screen's formation) and
  `use_count` (prepare `0x1410ac3f0`, at least 1).
- The reply handler (`0x1410ac600`) converts every card in
  `gameplayer_list` into the held card (`0x14101d600`) and takes
  `use_count` items off its own count. The card converter copies 14 bytes,
  the card's `concept` record in the decoder's order (`transition_counter`
  ... `first_df_safety`, decoder `0x141caf021`-`0x141caf6b7`), into the card
  at `+0x28`, whether the element carried them or not.
- `ERR_CONCEPT_ALL_MAX` is the client's own result code.

Built (`crate::pes2021_myclub_items::use_tactical_training`), CHOSEN where
nothing above says: each item adds `[myclub.tactical_training] step` (10)
to all 14 values of every member of the named squad, up to 99, starting
from `base` (0) for a card never trained; the step is doubled for a squad of
fewer than 17 members or one holding a member at 99. Which option of each
Team Instruction the Preset Tactic uses is in the client's game plan, which
this server keeps but does not decode, so both options of each are raised.
`ERR_CONCEPT_ALL_MAX` when every member is at 99 everywhere, `ERR_REFUSED`
when the items are short. A trained card carries `concept` in every card
list (`card_record`); a card never trained still carries none, as before.

Live check: with a Tactical Training item in the box (a `[[myclub.presents]]`
grant of `ITEM`/`TACTICS_TRAINING`), Squad Management > Team Menu > Tactical
Training: the confirmation names the items left; after it the result screen
lists the squad with each player's values raised, and they stay after
leaving myClub and coming back. Note what an untrained card shows for its
Team Instruction values before training: if not 0, `base` should be that.

Live check: receive a Contract Renewal Ticket from the box, then on the
member list choose a card's contract renewal with the ticket. The card's
matches left grow by 10, the item list no longer shows the ticket, and the
server log has a `CONSUMPTION` ledger line for `ITEM`.

### Manager and skill items (built 2026-10-04)

Read from the client (`crates/pes-era-keyvalue/src/pes2021_myclub_items.rs`
has the addresses): each reply handler (slot 9 of the command object's
vtable) takes the items off the client's own count first, by the request's
`use_count` (one for a Skill Trainer). The two manager handlers convert the
reply's `coach` record with the held-manager converter and put it in place
of the held manager and its copy in each squad, so the reply is the whole
manager record. The skill handler sets the card's `add_skill_id` from the
reply and its abilities from `result_parameters` (the card's 108 values,
sent since U1 was read); the position handler reads `result_parameters`
alone. A skill id indexes
the client's 41-entry player skill table (`0x1427dd2c0`: 0 Scissors Feint
... 40 Fighting Spirit; INFERRED that `add_skill_id` is that index). The
client's texts give the caps: Management Skills 1,200 (`0x790112`),
Familiarity (％) 120％, with every item spent past it (`0x22601f7`); a Skill
Trainer draws "one player skill ... at random" and a second use exchanges
it (`0x2260293`, `0x2260294`).

**Familiarity (％) is thousandths of a percent** (READ 2026-10-06): the
Familiarity Boost's result screen (`0x140d030f0`) divides the manager's
value and the boosted one by 1000.0 (the float at `0x142573e34`) and prints
them as percents; a manager sent with 60 showed "0.06％" (OBSERVED). So
`adaptability_rate`, `[[myclub.coaches]] adaptability_rate` and
`[myclub.manager_items] familiarity` are in that unit (60,000 is 60％, the
step 10,000, the cap 120,000), and a held value below 1,000 (written in
whole percent before) is ignored. OBSERVED after it: "60.00％ > 70.00％".

**Skill ids** (READ 2026-10-06): `add_skill_id` is not the skill table's
index. The card's taught skill goes through `0x141015570`, a switch from the
id to the table index (`ADD_SKILL_ORDER` in
`crate::pes2021_myclub_items`), before the Skill Trainer screen names it;
and each skill is one of the 108 values' flags through `0x1414c5d50`
(table `0x142983b20`, `SKILL_PARAMETER`; T. Pietermaat's seven flags are
the seven skills his card lists, OBSERVED). The Skill Trainer screen
(`0x140d09970`) counts the card's skills but the taught one and at 10
refuses itself ("The player cannot learn any more skills.", `0x22602aa`).
The client's result table has `ERR_ADD_SKILL_FULL` and
`ERR_ADD_POSITION_FULL` (`0x1438027f8`), now answered for a full card. A
Skill Trainer now draws from the skills the card lacks, goalkeeping skills
(GK Low Punt, GK High Punt, GK Long Throw, GK Penalty Saver) for keepers
only (CHOSEN). OBSERVED before the fix: an outfield DMF was taught "GK
High Punt", and id 11 showed as "One-time Shot", the skill at table index
18 (`ADD_SKILL_ORDER[11]`; "First-time Shot" in the text pack read here);
after it, id 1 showed "Flip Flap", the skill drawn.

Built (CHOSEN where not read): a Management Skills Boost adds
`[myclub.manager_items] management` (50) per item to the held manager,
refused with `ERR_MANAGEMENT_MAX` at 1,200; a Familiarity Boost sets
`adaptability_rate` (Familiarity, in thousandths of a percent, above) up by
`familiarity` (10,000) per item, to 120,000, refused with
`ERR_ADAPTABILITY_MAX` at the cap; both answer
`coach{manager}` and are kept per held manager (two more numbers on its
line). A Skill Trainer teaches a card a skill drawn uniformly from the 41
but the one it holds, kept as the card's `add_skill` (index plus one, so 0
is none) and sent as `level_info.add_skill_id`, with the card's 108 values
as `result_parameters`. A Position Trainer raises one outfield position
rating below 2 to 2 per item, drawn uniformly (CHOSEN reading of "Maxes out
one random low-compatibility Position", `0x2260298`); a goalkeeper, or a
card with fewer such ratings than items, is refused with `ERR_REFUSED`. The
raised ratings are kept on the card (a fifteenth number on its line) and
sent as `result_parameters` and, from then on, as the card's
`level_info.parameters` and `enhanced_parameters`. Short items are `ERR_REFUSED`; a
manager or card not held `ERR_NOTFOUND` or `ERR_PLAYERNOTEXIST`. The item
list's `item_effect_arg` for the two boosts is the configured step.

Live check: give a Management Skills Boost and a Familiarity Boost as
presents, receive them, and use each from Squad Management > Manager Menu:
the manager's Management Skills and Familiarity (％) rise by the step and
stay after leaving the screen; at the cap the client shows its own error.
A Skill Trainer on a card shows the skill learned on the result screen and
in the card's skills after the member list is fetched again, and the card's
abilities stay as they were (not zero). A Position Trainer on an outfield
card shows one more position at full proficiency on the result screen and
on the card after the member list is fetched again and after a restart.

### Trainers (built)

What the client sends and reads (READ):

- `base_player_info`, carried by all three staff commands, is twelve keys,
  written from the client's 0xa8-byte card description (request builder
  `0x141cb54d0`, the record copied by `0x1410d1020`):
  `gameplayer_unique_id` (64-bit), `gameplayer_base_id`, `gameplayer_id`,
  `gameplayer_level`, `registared_position` (text), `position` (array of
  text), `stronger_foot` (text), `overall`, `ability` (array of numbers),
  `play_style` (text), `nation_id`, `club_team_id`. The reply decoders
  (`0x141cb6570`, `0x141cbc390`) read the same twelve keys.
- `CMD_CREATE_MYCLUB_STAFF` sends `player_info_list` (one record per card)
  and `is_use_cloud_match`, and reads `staff_info_list[{id,
  base_player_info, base_exp}]` (`id` and `base_exp` 32-bit). Its handler
  (`CommandObjectCmdCreateMyclubStaff`, slot 9, `0x1410d1ac0`) adds each
  trainer and removes from the member list the card the reply's
  `base_player_info.gameplayer_unique_id` names.
- `CMD_GET_MYCLUB_STAFF_LIST` sends a `player_info` (the card about to be
  trained) and reads `staff_list_num`, `staff_list[...]`; its handler
  (`0x1410d3030`) replaces the client's trainer list.
- `CMD_USE_MYCLUB_STAFF` sends `player_info`, `staff_info_list` and
  `use_item_list[{item_variation (text), count}]` (`0x141cbdf20`), and reads
  `gameplayer_unique_id`, `exp_added`, `exp_info_pre` and `exp_info_post`
  (a card's `level_info` keys), `sell_gp`, `contract_gp`,
  `contract_pes_point` and `traning_result[25 m_* values]` (`0x141cbfb70`).
  The handler (`0x1410d39c0`) writes the post-training level, parameters
  and prices into the card the reply names, keeps `traning_result` for the
  result screen, and takes the counts it sent off its own
  `SPECIAL_TRAINING_COACH` items of variations 1 to 3 (`SMALL`, `MEDIUM`,
  `LARGE`).
- Results the client's error table names: `ERR_PLAYER_PROTECTED`,
  `ERR_TEAM_MEMBER_LACK`, `ERR_TEAM_STAFF_FULL` for creating;
  `ERR_INSUFFICIENT_ITEM`, `ERR_PLAYER_LEVEL_MAX` for using (`0x1428ac1e0`,
  `0x1428b0020`).

Built (`crate::pes2021_myclub_trainers`): converting owned cards into
trainers, which leave the inventory and are kept per player (record
`pes2021.myclub.staff`); the trainer list; and training one card with
trainers and special trainer items, which adds their experience up to the
card's cap. The main menu's `staff_num` counts trainers. CHOSEN
(`[myclub.trainers]`): a trainer gives 300, 500, 1,000, 2,000 or 4,000
experience by the converted card's rarity, plus 20 for each level above 1;
special trainer items give 1,000, 3,000 and 6,000 by variation, which is also
their `item_effect_arg` (that the client shows it as experience is INFERRED
by name); at most 100 trainers. `base_exp` does not depend on the card being
trained, so the list's `player_info` is not used. Refusals: a protected
card `ERR_PLAYER_PROTECTED`, a card in a squad `ERR_TEAM_MEMBER_LACK`
(INFERRED by name), a loan `ERR_REFUSED`, too many trainers
`ERR_TEAM_STAFF_FULL`, items not held `ERR_INSUFFICIENT_ITEM`, a card at its
level cap `ERR_PLAYER_LEVEL_MAX`. The positions, foot, abilities, style,
nation and club in a trainer's `base_player_info` are kept as the client
sent them, for display; the ids, level and overall are the server's. Each
use counts once for `TRAINING_PLAYER` when that achievement is configured.
`exp_info_pre` and `exp_info_post` carry the card's 108 `parameters` (U1,
below). Not sent: `traning_result`, because abilities do not grow with level
here (CHOSEN, below), so every delta would be zero.

What the training screens read (READ, after the 2026-10-04 run):

- A trainer row's experience ("500+") is the staff record's `base_exp`
  (`0x140d05430`, message `0x1fd00d7`; the record's `+0x68` is filled from
  `base_exp` by `0x14101e200`).
- The Training Details preview (`0x140d07a10`, `0x140d07440`) adds the chosen
  trainers' `base_exp` and items, then from the card's level and
  `exp_to_next_level` steps up a level while the total exceeds the step,
  taking the next step from the card's table at `+0x388`, which the card
  decoder fills from `player_level_need_exp` as an **array** (`0x141cafa88`).
  The server sent a bare number there, so the table was unusable and 500
  experience reached the cap (Lv.35). Cards now carry the array of steps,
  level 1 to 2 first, up to the cap (`need_exp`).
- The use handler (`0x1410d39c0`) stages `exp_info_pre` and `exp_info_post`
  (level, cap, totals) and `exp_added` in one 0x648-byte block that the
  results screen copies as one entry (`0x140d69730`, `0x140d68310`): the
  entry's levels are the two `level`s and its experience is `exp_added`
  (`0x140d68d60`, `exp_value`, `level_value_0`/`_1`). The 24 and Lv.1 > Lv.2
  seen live are INFERRED to be the screen's level-by-level animation stepping
  through the unusable table, which the array fixes.
- Abilities: each `exp_info_*.parameters` must be exactly 108 values
  (`0x14102ccb0` converts only a count of `0x6c`), value `i` set into the
  player record by `0x1414cc810` case `i` (index 0 a 4-bit field, 1 to 13
  two-bit fields, 14 on seven-bit abilities). The handler zeroes both staged
  records first and copies the post record's first 0x2c bytes into the card
  unconditionally, so without `parameters` the results screen and the card
  show zero abilities (overall 40) until the card is decoded again, when the
  client's own database record is used (`0x14101d600`: the database record
  first, the server's `parameters` over it only when sent). `traning_result`
  (one 25-value entry per level gained, added onto the post record by
  `0x140d697e0`) is likewise the ability growth. Both arrays are now sent
  (below); `traning_result` is not, as nothing grows.

Leaving Player Training (`C_WNJJ_0002`, seen live twice): the code is
`CMD_GET_MYCLUB_MAIN_SQUAD` (msgid hash `WNJJ`) with result index 2,
`ERR_CLIENT_TIMEOUT`. The exit task (`0x1413ea560`) sends the command and
waits for it to complete; the handler (`CommandObjectCmdGetMyclubMainSquad`,
vtable `0x142841520`, slot 9 `0x1410b1910`) completes it ("proceed",
`0x1410b20ca`).

A traced run (OBSERVED, 2026-10-04, gate at a5b8825) settled it: the task
waited in state 2 for the whole timeout and neither the reply's decoder
(`0x141c1f8e0`) nor the handler ever ran, although the gate answered `NOERR`
with the right `rqid`. The reply was the only one over the frame limit this
family has (`envelope::MAX_FRAME_BODY`, 1024 bytes of frame body, OBSERVED
on PES 2013): about 11.8 KB of MessagePack, 1,317 bytes deflated, sent as
one frame. `CMD_GET_MYCLUB_GAMEPLAYERLIST`, 9.8 KB deflating to 771 bytes,
is accepted. PES 2021 splits its own long messages across `0x0070`, `0x0071`
and `0x0072` (OBSERVED, `docs/pes2021-matching-sequence.md`), and the server
now sends any MessagePack reply past the limit the same way: the FIRST frame
carries the deflated total, its slice length, the inflated size and the flag,
then 1011 bytes; MORE and LAST carry their own length and up to 1020
(`envelope::encode_frames_for`). That the client's receive path reassembles a
deflated reply this way is INFERRED from its own uploads and from PES 2013's
receive path (`envelope::chunk_slice`); the live check below decides it.

Live check: with a card outside every squad, Trainers > convert it. The card
leaves the member list, the trainer list shows it with its position, and the
myClub menu's trainer count is 1. Then train a squad card with that trainer:
the result screen shows experience gained (the trainer's `base_exp`), the
card's level rises on the member list, and the trainer list is empty. With a
special trainer item from the box, its count drops by the number used.

### The 108 parameters (U1, read 2026-10-04)

A card's abilities on the wire are 108 numbers, the same 108 the client
keeps for a player. Everything here is READ from the client image unless
marked; `crates/pes-gamedata/src/pesdb.rs` (`parameters`, `FIELDS`) holds
the layout.

- **Where the client gets them.** The card converter `0x14101d600` looks the
  player up in its database (`0x1414c0e40`: 0x17c-byte records keyed by the
  id at `+0x30`, binary search `0x1414bdbe0`), copies the record into the
  card twice (`+0x68` and `+0x1e4`, `0x140af6d10`), and applies the reply's
  `parameters` to the first and `enhanced_parameters` to the second with
  `0x14102ccb0` only when they are sent. Nothing in it depends on the level:
  the client holds no growth data, and myClub abilities change only by what
  the server sends.
- **The in-memory record's first 0x2c bytes** are eleven packed 32-bit words
  that the setter `0x1414cc810` (index `i`, value) and getter `0x1414cc040`
  address: index 0 four bits, 1 to 13 two bits, 14 to 39 seven bits except
  32, and so on (the setter's switch is the layout).
- **Where those come from.** The loader `0x1414f9f70` takes `Player.bin`
  (file index 15 of the database's table; 0x138-byte records gathered by
  `0x1414f5b30`) and converts each with `0x1414fde90`, which calls
  `0x1414cd260(dst, record, 0)`: one setter call per index, each value a bit
  field of the file record plus a constant. Then `0x1414fd440` clamps 46 of
  the indices between two records `0x1414fe270` builds with `0x1414cd260`
  modes 1 and 2 (abilities 40 to 99, height 100 to 250, weight 30 to 150,
  age 15 to 63, registered position 0 to 12, and the style and rating
  fields to their ranges). The table of bit offsets was taken by running
  `0x1414cd260` (out of the image, in an emulator) on records with one bit
  set at a time, and checked against it on 300 random records; the clamp
  bounds from running modes 1 and 2. Every field sits in `+0x0f..+0x43` of
  the file record: abilities are six bits plus 40, height the byte at
  `+0x1b` plus 100, weight seven bits at `+0x20` plus 30, age six bits at
  `+0x33` plus 15.
- **What the indices are.** 0 the registered position (0 GK ... 12 CF); 1 to
  13 the position ratings, two bits, 2 the highest (INFERRED mapping from
  the data: in all 17,782 records of `dt10` the index
  `POSITION_RATING[registered]` holds 2, GK's index 13 only for
  goalkeepers); 14 to 39 but 32 the 25 abilities, whose names the training
  result gives (`traning_result`'s `m_*` keys in decoder order, added by
  `0x140d697e0` to indices 14, 18, 17, 19, 21, 22, 20, 26, 27, 23, 15, 24,
  25, 36, 33, 37, 35, 34, 38, 16, 28, 29, 30, 31, 39); 45 age, 46 height,
  47 weight; 60 to 107 one-bit flags, of which 67 to 107 (41, the size of the
  player skill table) are what the item handlers' converter mode 1 copies
  into the card's second record together with 1 to 13. A check against a
  known player: MESSI (`gameplayer_id` 7511) converts to offensive
  awareness 95, dribbling 97, finishing 95, low pass 90, lofted pass 91,
  place kicking 94, speed 81, height 170, weight 72, age 33, registered
  position 10 (RWF).
- **What the handlers do with them.** `CMD_USE_MYCLUB_STAFF`'s handler
  (`0x1410d39c0`) and the skill and position item handlers (`0x1410da6e0`,
  `0x1410dbbf0`) zero a new record, apply the reply's array, and copy it into
  the card whether or not an array came; the item handlers then apply the
  same array's ratings and flags (mode 1) to the card's second record. So
  those replies must carry the card's 108 values, or the card shows zeros.
- **The second record after training.** `0x1410d39c0` stages
  `exp_info_post.enhanced_parameters` in a zeroed record (`+0x3420`,
  applied only when sent, count at reply `+0x248`) and copies it into the
  card's second record (`+0x1e4..+0x210`) unconditionally. The item
  handlers copy the card's own second record into their staging first
  (`+0x1e4` to `+0x3420`), so they keep it; the trainer does not. OBSERVED
  2026-10-05: after training, Oxlade-Chamberlain (Lv.5) showed 82 on the
  members list and the results screen and 40 in Squad Management; that
  Squad Management reads the second record is INFERRED from that split.
- **Squad lists.** `CMD_GET_MYCLUB_MAIN_SQUAD` (`0x1410b1910`) and
  `CMD_GET_MYCLUB_SQUADLIST` (`0x1410d6ae0`) pass each squad to
  `0x14101ddf0`, which looks every member up among the held cards
  (`0x141032840`) and takes a held one from the card (`0x141030640`); only a
  member it does not hold is built from the element (`0x141030390`: database
  record into both records, then `parameters` over both when sent). The main
  squad's own `gameplayer_list` goes through the card converter
  `0x14101d600` first, so those cards are held. A member's `parameters` thus
  never zero a card. The client's own `CMD_SET_MYCLUB_SQUAD_GAMEPLAYER` sends
  `parameters` empty (OBSERVED).
- **vs COM experience.** `CMD_GET_MYCLUB_GAMEPLAYER_EXPERIENCE`'s handler
  (`0x1410ce670`) builds its pre- and post-match records from the database
  record and the reply's arrays into a list of its own (`0x141032db0`); it
  does not write the cards.

Built: `pes-gamedata` reads every player's 108 values from the operator's
`Player.bin` at start-up (nothing from the game is in the tree; the tests
use synthetic records with the values `0x1414cd260` gave for them).
`CMD_USE_MYCLUB_STAFF` sends them in `exp_info_pre` and `exp_info_post` as
both `parameters` and `enhanced_parameters`, the skill and position items in
`result_parameters`, and a card a Position Trainer changed carries them as
`level_info.parameters` and `enhanced_parameters` in every card list and as
`parameters` on its squad members; other cards leave them out, which gives
the client the same values from its own record and keeps lists short.

Since 2026-10-05 the vs COM experience reply's `exp_info_prematch` and
`exp_info_postmatch` carry the 108 values for a card a Position Trainer
changed, as card lists do, and `CMD_GET_OFFMODE_PLAYER_PARAMETERLIST` is
answered (section 1.2).

Not built: growth by level (CHOSEN none; to grow, every card of every list
would have to carry its 108 values, a SEAM, `card_parameters`);
`CMD_GET_PLAYER_PARAMETERLIST` (its handler was not found, section 1.2) and
co-op member lists, which U1 no longer blocks.

Live check: train a card with a trainer. The result screen shows the card's
abilities (not zero, overall not 40) before and after, the same values, and
the card shows them on the member list and in Squad Management without
leaving the screen. Use a
Skill Trainer and a Position Trainer on a card: the abilities stay; the
Position Trainer's result shows one more position at full proficiency.

### Weekly points and the weekly board (built, in part)

- `CMD_ENTRY_MYCLUB_WEEKLY_RANKING` sends `is_entry` and reads `result`
  alone (`0x141c85980`). `CMD_GET_MYCLUB_WEEKLYPOINT_RESULT` (sends
  `oppo_pid`) reads `weekly_point_info[{weekly_point, old_weekly_point,
  oppo_skill_rank, gain_point_by_skill_rank, weekly_point_rate,
  gain_point_by_weekly_point, is_entry_weekly_myclub}]`, `hi_score`,
  `old_hi_score`, `hi_score_rank`, `old_hi_score_rank`, `is_hi_score`
  (`0x141cc7f50`). What the screens show of them is not read; the meanings are
  INFERRED by name.

Built: every finished myClub match, vs COM and online, adds
`[myclub] weekly_points` (CHOSEN, win 3, draw 1, loss 0) to the week's total,
the week starting Monday 00:00 UTC as the HTTP board's does; the wallet keeps
the week, its points, the best week's (`hi_score`) and the values before the
last match. The point result answers those, `COM_MATCH_INFO` adds
`current_weekly_point` and `max_weekly_point`, and `is_entry` `NO` takes a
player off the board (CHOSEN: everyone is on it until then). With the
economy on, the HTTP weekly board (`pes_service_gate::rankings`,
`Standings::myclub_weekly`, `crates/pes-server/src/standings.rs`) ranks these
points instead of the week's World matches; `max_weekly_point` is the week's
points.

`CMD_GET_MYCLUB_WEEKLY_RANKING_BASIC_INFO` (READ, decoder `0x141c9bc70`,
handler `0x1410ccab0`, copy `0x141015780`) reads `basic_info{eura_url,
is_beginner, is_join, is_rejected, is_season_end, reward{present},
division, division_change_type, is_no_play_season, is_group_rank_1st}`. The
flags become booleans (`YES` true); `division` indexes `NONE D12 ... D1`
and `division_change_type` `NONE PROMOTION DEMOTION`. What they drive
(READ): the weekly entry is offered (`0x1413d2700`) only when neither
`is_join` nor `is_rejected` is set (and not for a beginner unless a check
on a list passes), and the entry dialog (`0x1413ca0b0`) sets one of them
itself; `!is_beginner && is_join && is_season_end` starts the season-end
screens with `reward` (`0x140d0a530`, `0x140d0ac30`, the main menu at
`0x1413f3b80`); `is_no_play_season` opens a "DivisionExchange" dialog
(`0x140ded750`); `is_group_rank_1st` earns GP achievement bit `0x10f`
(`0x140ded9d0`); division D1 or a promotion sets a flag on the weekly menu
(`0x140d0a8d0`).

Built: the reply follows the kept entry (CHOSEN): on the board `is_join`
`YES`, after `is_entry` `NO` `is_rejected` `YES`. Seasons, below, fill
`division`, `division_change_type`, `is_season_end`, `reward`,
`is_group_rank_1st` and `is_no_play_season`; `is_beginner` is `NO` and
`eura_url` is left out. Not built: skill ranks.

### Weekly divisions and seasons (built 2026-10-04)

Read from the client (`crates/pes-era-keyvalue/src/pes2021_myclub_weekly.rs`
has the addresses):

- The English text pack (`dt20_eng_x64.cpk`, one ESYS blob of id sections;
  an id is section `<< 16` | index, the form the code pushes) calls the
  mode Weekly eFootball League: "Ranking is reset every week, and you can
  earn rewards based on your final position" (`0x790134`); "You earned a
  Weekly eFootball League Group Rankings reward." (`0x2260274`); "You were
  relegated to Division %d due to a period of inactivity in Ranked Match."
  (`0x22602c5`, the `is_no_play_season` dialog); "No Group Rankings found.
  You will be registered for Group Rankings after entering Weekly eFootball
  League and playing a match." (`0x22602a3`); the group board's header
  "Division %1$d| Group %2$d| Rankings" (`0x2300351`). It also says draws,
  penalty shoot-outs, void matches and an opponent off the league change no
  weekly points (`0x2260276` to `0x226027a`), and that Ranked Match games
  count; this server's `[myclub] weekly_points` still counts vs COM matches
  and draws (CHOSEN, unchanged).
- A division shows as `13 - index` of `NONE D12 ... D1` (`0x14102d230`), so
  `D1` is Division 1, the top.
- The reward dialog (`0x140ded9d0`) shows `reward` only for a `GP` present
  with a non-zero `count`; the group board's reward panel (`0x140d0b4f0`)
  lists `reward_list` as each row's `rank` and the reward's `count`, the
  sixteenth row as "%d or lower". Closing the reward dialog opens
  `dialogDivisionChange`, flagged for `D1` or a promotion (`0x140d0a8d0`).
- The board request carries `group_search_target_pid` and
  `is_group_ranking`; the header reads the board's `division` and
  `group_number` (`0x140d0bac0`).

What a season does (CHOSEN, `[myclub.weekly_season]`): a season is a week,
Monday 00:00 UTC. Each division is one group (`group_number` 1): the
players on the league who played that week in that division, ranked by the
week's points and then `pid`. A player starts in `start_division` (12). At
the season's end the top `promote_percent` (20, at least the first of a
group of two or more) go up a division and the bottom `demote_percent` (20)
go down one; the `rewards` GP by group rank (1st 10,000, to 3rd 5,000, to
10th 3,000, to 100th 1,000) go straight to the wallet with a ledger line; a
group's first place sets `is_group_rank_1st`. The season is settled for a
player when its basic info is first asked for after the week ends, from
every wallet's record of that week (each wallet keeps the week before the
one it plays as `prev_*`), and the news is told once. A player on the league
who played the week before the one just ended but not that one goes down a
division (`inactive_demotion`) and is told by `is_no_play_season`. A group
board (`is_group_ranking=YES`) lists the asker's division this week with
`division` and `reward_list`; the overall board lists everyone.

Checked 2026-10-07 on two clients (`STATUS.md`, "PES 2021 weekly season
end"): the reward dialog and the division change for both, with the week
moved back in the database. The season-end screens first ask for the
weekly board with `is_old_season` `YES` (OBSERVED); it is now the week
before's board (`board` takes a past week, read from each wallet's `prev_*`
or its unplayed-since week).

Live check: two clubs on the league play in one week, one winning more; in
the next week, the first basic info shows the season-end screens (the GP
reward dialog for the winner, then the division change: the winner promoted
to Division 11), and the second shows nothing new. Rankings > Weekly
eFootball League > Group Rankings shows "Division 12 Group 1 Rankings" with
the reward rows. A season skipped shows the inactivity dialog once.

Live check: after two vs COM matches, one won and one lost, the vs COM
records screen and the post-match weekly point result show 3; Rankings >
myClub Weekly lists the player with 3; sending `is_entry` `NO` (leaving the
weekly ranking, where the client offers it) removes the row. With the basic
info answered, the client should not offer the weekly entry after a match
(it reads `is_join` `YES`), and no season-end screen appears.
