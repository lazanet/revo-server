# Events, eFootball League, Matchday and myClub

PES 2017 and PES 2021's event-style modes, command by command: what this server
can host from its own state and an operator's schedule, what needs content
only Konami had, and what needs the client read further first. Item 10 of
`docs/coverage.md` ("What to wire next"). The code is
`crates/pes-era-keyvalue/src/competitions.rs`, `pes2021_events.rs` and
`pes2021_myclub.rs`; the schedule is `[[events]]`, `[[efootball_league]]` and
`[[matchday]]` in `revoserver.toml` (`crates/pes-server/src/competitions_config.rs`).

## The three classes

- **(a) hostable**: the reply is the player's own state, an operator's
  schedule, a count or a table over players, or `result` alone is the whole
  answer. Implemented, and claimed by a handler rather than left to the schema
  fallback.
- **(b) Konami content**: the client expects the server to supply data nobody
  but Konami had: the card pool and draw rates, contracts and prices, the
  present and reward catalogues, currencies sold for money. Each (b) row of
  myClub says whether the client's own data could stand in: `partly, P` means
  player and club ids and base parameters are in the client's own database and
  prices, rates and levels would have to be chosen; `partly, C` the same for
  coaches; `no, O` a server-side catalogue an operator could define if its
  shape were known; `no` nothing local helps.
- **(c) unread**: the layout is read, but what the client does with the values,
  or the flow around the command, is not, so any value would be a guess.

The command sets are each client's own
(`corpus/pes2017/reference/command-schema.txt`,
`corpus/pes2021/reference/command-schema.txt`). The grouping is by name and
matches the audit's counts: `*COMPEV*` and `CMD_GET_EVENT_CATEGORY_LIST` are
events; `*PESLEAGUE*` the eFootball League; `*MATCHDAY*` with the three
watching commands (`CMD_GET_WATCHING_MATCH_LIST`, `CMD_SEND_WATCHING_RESULT`,
`CMD_WATCH_PUNCHING_DATA`) Matchday; `*MYCLUB*` with `CMD_FINISH_SEASON` and
`CMD_GET_HEROSTATS` (both titles), the three eFootball point commands, the two
player parameter lists and `CMD_GET_RANDOMSELECTION_LOTTERY_LIST` (PES 2021)
myClub.

| Title, mode | Commands | (a) | (b) | (c) |
|-|-|-|-|-|
| PES 2017 events | 8 | 7 | 0 | 1 |
| PES 2017 eFootball League | 1 | 0 | 0 | 1 |
| PES 2017 myClub | 104 | 24 | 70 | 10 |
| PES 2021 events | 11 | 10 | 0 | 1 |
| PES 2021 eFootball League | 16 | 14 | 1 | 1 |
| PES 2021 Matchday | 26 | 11 | 4 | 11 |
| PES 2021 myClub | 130 | 28 | 93 | 9 |
| **Total** | **296** | **94** | **168** | **34** |

PES 2017 has no Matchday, and only the eFootball League's main menu.

## Evidence read for this

Two tools were added and their output is tracked:

- `tools/pes2021-decoder-nesting.py` reads, per command, which reply field sits
  inside which record or list, from the loops enclosing each key comparison in
  the generated decoder, and the member offset each string field is stored at.
  It reproduces the hand-read `clan-decoders.txt` exactly. Output:
  `events-decoders.txt` (54 decoders) and
  `myclub-decoders.txt` (122).
- `tools/pes2021-enum-tables.py` reads every string enumeration the client
  builds at start-up (260 tables, `corpus/pes2021/reference/enum-tables.txt`)
  and, with `--converters`, every function that compares a decoded member
  against one (`enum-converters.txt`).

A field's enumeration is OBSERVED where a converter was tied to the decoder by
member offset, and INFERRED where only the table's names say which field it
serves:

| Field | Spellings | Evidence |
|-|-|-|
| `compe_kind` | `ONEMATCH`, `KO`, `LEAGUE`, `COMEVENT`, `EXHIBITION` | OBSERVED: converter `0x1410c9730` at the decoder's offset |
| `entry_type` | `NOTYPE`, `NATIONAL`, `CLUB`, `TEAMSPIRIT`, `TEAMSTRENGTH`, `COACH` | OBSERVED, same converter |
| `difficulty` | `COMPE_DIFFICULTY_NONE`, `_1` .. `_5` | OBSERVED, same converter |
| `compe_list_kind` | `NOW_PLAY`, `NOW_WATCH`, `OLD_ALL`, `OLD_MY`, `SCHEDULE` | OBSERVED: request converter `0x1410cb650` |
| `compe_mode` | `EVENT`, `COM` | INFERRED: the other table that converter uses |
| `compe_cpu_level` | `VERYEASY` .. `LEGEND` | INFERRED by name |
| event `status`, `compe_result` | `PROGRESS`, `END`; `NORESULT`, `FINISHWIN`, `FINISHLOSE` | INFERRED: one converter compares both tables |
| league `match_type` | `PES_LEAGUE_MATCH_1VS1`, `_1VS1_RANDOM`, `_3VS3`, `_1VS1_LOBBY` | OBSERVED: converter `0x1410a8730` at the decoder's offset |
| Matchday `match_type`, `squad_type`, `rating_rank` | `SINGLE_MATCH`/`COOP_MATCH`; `MATCHDAY_SQUAD_SPECIAL`/`_MYCLUB`; `MATCHDAY_RATING_RANK_*` | INFERRED: one converter compares all three; offsets not tied |
| Matchday `group_type`, sides, `matchday_progress` | `MATCHDAY_GROUP_TYPE_*`; `MATCHDAY_GROUP_NONE`/`_A`/`_B`; `MATCHDAY_PROGRESS_*` | INFERRED by name |
| `event_category` | `MYCLUB_EVENT_COMPE`, `MYCLUB_VSCOM_COMPE`, `MYCLUB_PESLEAGUE`, `MYCLUB_MATCHDAY` | INFERRED by name |

PES 2017's binary contains the same spellings. That it uses them for the same
fields, and nests replies as PES 2021 does, is INFERRED; every reply to PES
2017 is cut down to the field names its own schema lists
(`pes2021_events::retain_read`), so it is never sent a field it does not read.

## What is hosted, and how

**The schedule is configuration.** Each `[[events]]`, `[[efootball_league]]`
and `[[matchday]]` table is one competition, with times as Unix seconds or a
UTC date. Every enumerated field is checked against the client's spellings at
start-up and a typo stops the server with the entry and value named.
Operator-set numbers that are unset are not sent, so the client keeps its own
default. `revoserver.toml` carries a commented example of each.

**Player state is persisted through the World.** An entry, an event run, an
eFootball League standing, a Matchday side and points, a myClub team, its
squads and shirt numbers are each a player record in `PlayerSettings`, saved as
`Command::SaveProfileData` and read back at start-up like game plans are. The
keys (`pes2021.compev.*`, `pes2021.pesleague.*`, `pes2021.matchday.*`,
`pes2021.myclub.*`) are CHOSEN. A table is every player's record under one
competition's key, sorted by points, goal difference, goals, fewer matches,
then player id (CHOSEN).

**Results.** A player plays a competition between `CMD_JOIN_*_MODE` and
`CMD_LEAVE_*_MODE`. A `CMD_SEND_GAME_RESULT` in that time is credited to the
reporting player's entry from its own `side`, `home_score` and `away_score`:
three points a win, one a draw (CHOSEN, the World ranking's rule). The World
link keeps the same request as the match record, so the two are handed to the
World as one `Command::Both`, added for this. An event run ends after its
`clear_match_num` matches and is cleared when its points reach
`clear_win_point` (CHOSEN from the names). A Matchday's group stage is
credited until `group_matches_until`; the final is not hosted, so its main
menu goes from `MATCHDAY_PROGRESS_GROUP_MATCH` to `MATCHDAY_PROGRESS_RESULT`
and never offers the pick-up phases.

**myClub.** Only what the player decides about its own club: the team name,
base club and hometown, squads with their members exactly as the client sent
them, which squad is the main and cloud squad, shirt numbers. `gp` and
`pes_point` are 0 (CHOSEN, as `pes2021_settings` already does). Squad game
plans stay with `pes2021_settings`; a squad listing reads them from there.

## Online tournaments (1v1 events)

An `[[events]]` entry in `EVENT` mode is a tournament. Entry, run, results and
the event menu are the ones above. Added on top, all operator configuration:

- `windows`: repeating matchmaking windows inside `start..end`, each
  `{ days, start = "HH:MM", minutes }` in UTC. `days` is `daily`, `weekdays`,
  `weekend`, one day name or a list of them. A window may run past midnight
  and past Sunday. CHOSEN: the client's event record carries only an overall
  start and end, so how matchmaking is limited inside it is this server's own
  format.
- A search (`CMD_START_MATCHING`) sent while the connection is playing an
  `EVENT` run is checked against the windows. Refused outside them with
  `ERR_COMPE_BEFORE_MATCHTIME`, or `ERR_COMPE_AFTER_MATCHTIME` once the event is
  over: both names are OBSERVED in the client's result table, using them for a
  search is CHOSEN. The client's `matching_type` table (`OC_QUICK`, `OC_RANK`,
  `MYCLUB_RANK`, `PES_LEAGUE`, ...`MATCHDAY`) has no event value, so tying a
  search to the event by the join/leave pair is INFERRED.
- `invite`: player ids allowed to enter, refused with `ERR_NOTPERMISSION`
  (CHOSEN). Team limits are the `entry_*` fields, which the client enforces.
- Rating: each `EVENT` result moves an Elo rating kept per event (the World's
  rule, K 32, from 500) against the opponent of the paired match. Served on the
  public `/events` page; the client has no command for an event ranking.

## Defaults for (b) and (c)

- The Matchday final, rewards, qualification, co-op event progress and the
  eFootball League's qualification rights are named seams in `pes2021_events::SEAMS`,
  answered `result` alone with a log line naming why. `result` alone reads as
  an empty list or "nothing here" in every one of these decoders.
- A myClub command whose request carries `use_pes_point` or `tender_gp` (read
  from each client's own schema, so the list is not written by hand) is refused
  with the client's own `ERR_INSUFFICIENT_PES_POINT`, `ERR_INSUFFICIENT_GP` or
  `ERR_INSUFFICIENT_TENDER_GP` (names OBSERVED in both binaries; CHOSEN as the
  answer). The server reports zero of both currencies, so the purchase really
  cannot be made, and the client has a dialog for it. The schema
  acknowledgement this replaces said the purchase worked and then sent no
  player.
- `CMD_CHECK_MYCLUB_STORE` answers the store closed (`NO` for the coin store
  and subscriptions).
- Every other (b) and (c) command keeps the schema acknowledgement
  (`crates/pes-era-keyvalue/src/schema.rs`).

## What would move (b) and (c)

- **Squads without owned cards are empty.** `CMD_CREATE_MYCLUB_TEAM` in the
  retail flow is followed by the starter squad Konami's server handed out, and
  every squad screen lists owned cards (`CMD_GET_MYCLUB_GAMEPLAYERLIST`). An
  operator-made card grant would need the card record's fields (in
  `myclub-decoders.txt`) and a choice of players from the client's own
  database.
- **vs-COM events** are credited with `[myclub] enabled` (2026-10-05): the
  economy issues `CMD_GET_MYCLUB_VSCOM_OPPONENT`'s side, and a
  `CMD_SET_MYCLUB_VSCOM_GAMERESULT` made between `CMD_JOIN_COMPEV_MODE` with
  `COM` and its leave counts for the player's `COM` event run
  (`Pes2021Competitions::credit_com`; a run counts points only). That a `COM`
  event's matches report through that command is INFERRED. Without the
  economy no side is issued and nothing is credited.
- **The Matchday final** needs the pick-up matching flow read (its push shapes
  are in `events-decoders.txt`) and a server-side broadcast of one match.
- **(c) enumerations**: `rank_type` in the eFootball League 1 vs 1 menu
  (READ 2026-10-30: `POINT RATING`; `division` and `new_result` in its main menu were read 2026-10-05), `watch_match_reward_state` and `group_result` in
  Matchday, `progress_status`/`next_status` in the myClub tutorial. Each needs
  its converter tied to its decoder, as `enum-converters.txt` does for the
  others.

## Observed on

Online events and myClub (club creation, the club screen, VS COM matches, event
entry and play) have been run on retail PES 2017, PES 2018 and PES 2019 clients.
Each run, with its date and what it proved, is in `docs/titles.md` and
`docs/coverage.md`; check those rows rather than this document for what is
OBSERVED.

## Command by command

### PES 2017: Events, 8 commands: 7 (a), 0 (b), 1 (c)

| Command | Class | Why |
|-|-|-|
| `CMD_GET_COMPEV_INFO` | (a) | schedule; `event_compe_reward_list` and `squad_bonus` are (b), left out |
| `CMD_GET_COMPEV_LIST` | (a) | schedule; list kinds and enums read |
| `CMD_GET_COMPEV_MAINMENU_INFO` | (c) | PES 2017 reads a match log (`compe_log`) whose nesting is unread; `result` alone |
| `CMD_GET_COMPEV_MYENTRY_COMPEID` | (a) | the player's entry |
| `CMD_JOIN_COMPEV` | (a) | entry and a fresh run, persisted |
| `CMD_JOIN_COMPEV_MODE` | (a) | starts crediting results to the entry |
| `CMD_LEAVE_COMPEV` | (a) | entry cleared |
| `CMD_LEAVE_COMPEV_MODE` | (a) | stops crediting |

### PES 2017: eFootball League, 1 command: 0 (a), 0 (b), 1 (c)

| Command | Class | Why |
|-|-|-|
| `CMD_GET_PESLEAGUE_MAINMENU_INFO` | (c) | `division` and `new_result` (2021), the match counters (2017): semantics unread; `result` alone |

### PES 2017: myClub, 104 commands: 24 (a), 70 (b), 10 (c)

| Command | Class | Why |
|-|-|-|
| `CMD_ADD_MYCLUB_AUCTION_WATCH_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_ADD_MYCLUB_AUCTION_WISH_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_BUY_MYCLUB_MARKET_AGENT` | (b) | agents: draw pools and rates; local data: partly, P |
| `CMD_BUY_MYCLUB_MARKET_COACH` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_CHECK_MYCLUB_STORE` | (b) | store; local data: no, a currency sold for money |
| `CMD_CREATE_MYCLUB_SQUAD` | (a) | squad id allocated |
| `CMD_CREATE_MYCLUB_STAFF` | (b) | trainer cards; local data: no |
| `CMD_CREATE_MYCLUB_TEAM` | (a) | team name, short name, base club, hometown |
| `CMD_DELETE_MYCLUB_AUCTION_WATCH_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_DELETE_MYCLUB_AUCTION_WISH_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_DELETE_MYCLUB_SQUAD` | (a) | squad removed |
| `CMD_EXTEND_MYCLUB_COACH` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_EXTEND_MYCLUB_GAMEPLAYER` | (b) | contracts and prices; local data: partly, P |
| `CMD_EXTEND_MYCLUB_ITEM_GAMEPLAYER` | (b) | contracts and prices; local data: partly, P |
| `CMD_EXTEND_MYCLUB_TEAM_PLAYERMAX` | (b) | paid squad size; local data: no |
| `CMD_EXTEND_MYCLUB_TEAM_SCOUTMAX` | (b) | paid scout slots; local data: partly, P |
| `CMD_FINISH_MYCLUB_SEASON` | (a) | `result`; `player_extend_ticket_num` is (b) |
| `CMD_FINISH_SEASON` | (a) | `result` alone is the whole answer |
| `CMD_GET_HEROSTATS` | (c) | match totals mixed with Division and myClub-Division counts, which the Divisions work owns |
| `CMD_GET_MYCLUB_ACHIEVEMENTLIST` | (b) | milestone catalogue and rewards; local data: no, O |
| `CMD_GET_MYCLUB_AGENTLIST` | (b) | agents: draw pools and rates; local data: partly, P |
| `CMD_GET_MYCLUB_AUCTION_REPORT_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_GET_MYCLUB_AUCTION_SCOUT_DETAIL` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: partly, P |
| `CMD_GET_MYCLUB_AUCTION_WATCH_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_GET_MYCLUB_AUCTION_WISH_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_GET_MYCLUB_CLOUDMATCH_BONUS` | (b) | bonus catalogue; local data: no, O |
| `CMD_GET_MYCLUB_CLOUD_SQUADID` | (a) | cloud squad id |
| `CMD_GET_MYCLUB_COACHLIST` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_GET_MYCLUB_COACH_CONTRACT_NORMA` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_GET_MYCLUB_COMMENTARY_INFO` | (c) | team spirit and streaks for commentary; derivation unread |
| `CMD_GET_MYCLUB_COM_MATCH_INFO` | (c) | vs-COM division and rating; another piece of work |
| `CMD_GET_MYCLUB_DEFAULT_COACHLIST` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST` | (b) | rental players; local data: partly, P |
| `CMD_GET_MYCLUB_DIVISION_INFO` | (c) | Divisions; rating and divisions are another piece of work |
| `CMD_GET_MYCLUB_EVENT_FEED` | (c) | news feed of Konami's events; source unread |
| `CMD_GET_MYCLUB_FEATURED_AUCTION_SCOUT` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: partly, P |
| `CMD_GET_MYCLUB_FREE_COACHLIST` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_GET_MYCLUB_GAMEPLAYERLIST` | (b) | owned player cards (ids, levels, parameters); local data: partly, P |
| `CMD_GET_MYCLUB_GAMEPLAYER_EXPERIENCE` | (b) | owned player cards (ids, levels, parameters); local data: partly, P |
| `CMD_GET_MYCLUB_GAME_BONUS` | (b) | bonus catalogue; local data: no, O |
| `CMD_GET_MYCLUB_HISTORYLIST` | (b) | acquisition history of cards; local data: no |
| `CMD_GET_MYCLUB_INCREASED_COINLIST` | (b) | myClub Coins, a store currency; local data: no, a currency sold for money |
| `CMD_GET_MYCLUB_IS_FIRST_AGENT_MULTIPLE` | (c) | first-time flags; what each gates is unread |
| `CMD_GET_MYCLUB_IS_FIRST_MEMBERLIST` | (c) | first-time flags; what each gates is unread |
| `CMD_GET_MYCLUB_ITEMLIST` | (b) | items; local data: no, O |
| `CMD_GET_MYCLUB_LOGIN_BONUS` | (b) | bonus catalogue; local data: no, O |
| `CMD_GET_MYCLUB_MAINMENU_INFO` | (b) | COM results, weekly ranks, Konami's messages; local data: no |
| `CMD_GET_MYCLUB_MAIN_SQUAD` | (a) | the main squad; `gameplayer_list` and `coach_list` card data are (b) |
| `CMD_GET_MYCLUB_MARKET_AGENTLIST` | (b) | agents: draw pools and rates; local data: partly, P |
| `CMD_GET_MYCLUB_MARKET_COACHLIST` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_GET_MYCLUB_MARKET_SCOUTLIST` | (b) | scouts and their draw pools; local data: partly, P |
| `CMD_GET_MYCLUB_PRESENTLIST` | (b) | present catalogue; local data: no, O |
| `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST` | (b) | draw pools; local data: partly, P |
| `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT` | (b) | scouts and their draw pools; local data: partly, P |
| `CMD_GET_MYCLUB_RANKING` (HTTP) | (b) | HTTP ranking; another piece of work; local data: no |
| `CMD_GET_MYCLUB_RANKING_BYID_CLIENT` (HTTP) | (b) | HTTP ranking; another piece of work; local data: no |
| `CMD_GET_MYCLUB_REFINE_SEARCH_AUCTION_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_GET_MYCLUB_RENTAL_GAMEPLAYERLIST` | (b) | rental players; local data: partly, P |
| `CMD_GET_MYCLUB_SCOUT_FULLMATCHING_RATE` | (b) | scouts and their draw pools; local data: partly, P |
| `CMD_GET_MYCLUB_SERVER_ENV` | (b) | licence-out lists, market scouts; local data: no |
| `CMD_GET_MYCLUB_SPECIAL_COACH_DATA_LIST` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_GET_MYCLUB_SQUADLIST` | (a) | squads as stored |
| `CMD_GET_MYCLUB_SQUAD_BONUS_TARGET_PLAYERLIST` | (b) | bonus catalogue; local data: no, O |
| `CMD_GET_MYCLUB_SQUAD_GAMEPLAN` | (a) | already Real (`pes2021_settings.rs`) |
| `CMD_GET_MYCLUB_STAFF_LIST` | (b) | trainer cards; local data: no |
| `CMD_GET_MYCLUB_USER_INFO` | (a) | team fields; `gp`/`pes_point` 0 (b); `progress_status` (c) |
| `CMD_GET_MYCLUB_VSCOM_OPPONENT` | (b) | the COM side's squad from the player database; local data: partly, P |
| `CMD_LEAVE_MYCLUB_AUCTION_SCOUT_DETAIL` | (a) | `result` alone is the whole answer |
| `CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS` | (b) | milestone catalogue and rewards; local data: no, O |
| `CMD_RECV_MYCLUB_PRESENT` | (b) | present catalogue; local data: no, O |
| `CMD_RENT_MYCLUB_GAMEPLAYER` | (b) | rental players; local data: partly, P |
| `CMD_REPLACE_MYCLUB_COACH` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_RESET_MYCLUB_TEAM` | (a) | clears the team and squads |
| `CMD_SELL_MYCLUB_COACH` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_SELL_MYCLUB_GAMEPLAYER` | (b) | sale prices; local data: partly, P |
| `CMD_SELL_MYCLUB_SCOUT` | (b) | scouts and their draw pools; local data: partly, P |
| `CMD_SEND_MYCLUB_LOTTERY_SKIP` | (c) | a report after an agent draw, which is (b) |
| `CMD_SEND_MYCLUB_MATCH_RATING` | (a) | a report; `result` alone |
| `CMD_SEND_MYCLUB_PROGRESS_STATUS` | (c) | tutorial progression; `next_status` sequence unread |
| `CMD_SEND_MYCLUB_READ_ACHIEVEMENTLIST` | (a) | `result` alone is the whole answer |
| `CMD_SET_MYCLUB_ACHIEVEMENT` | (a) | `result` alone is the whole answer |
| `CMD_SET_MYCLUB_CLOUD_SQUAD` | (a) | cloud squad id |
| `CMD_SET_MYCLUB_HOMETOWN` | (a) | hometown record |
| `CMD_SET_MYCLUB_MAIN_SQUAD` | (a) | main squad id |
| `CMD_SET_MYCLUB_PROTECTED_DISABLE` | (b) | flags on owned cards; local data: no |
| `CMD_SET_MYCLUB_PROTECTED_ENABLE` | (b) | flags on owned cards; local data: no |
| `CMD_SET_MYCLUB_SQUAD_COACH` | (a) | coach id and plan per squad |
| `CMD_SET_MYCLUB_SQUAD_GAMEPLAN` | (a) | already Real (`pes2021_settings.rs`) |
| `CMD_SET_MYCLUB_SQUAD_GAMEPLAYER` | (a) | members as the client sent them |
| `CMD_SET_MYCLUB_SQUAD_NAME` | (a) | squad name |
| `CMD_SET_MYCLUB_TEAM_BASE` | (a) | base club |
| `CMD_SET_MYCLUB_TEAM_NAME` | (a) | team name |
| `CMD_SET_MYCLUB_VSCOM_GAMERESULT` | (c) | vs-COM result: the player's side comes from `CMD_GET_MYCLUB_VSCOM_OPPONENT`, (b); reply carries rating |
| `CMD_TENDER_MYCLUB_AUCTION_SCOUT` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: partly, P |
| `CMD_UPDATE_MYCLUB_COACH_CONTRACT` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_USE_MYCLUB_ADAPTABILITY_RATE_ITEM` | (b) | items; local data: no, O |
| `CMD_USE_MYCLUB_AGENT` | (b) | agents: draw pools and rates; local data: partly, P |
| `CMD_USE_MYCLUB_ITEM_RECOVERY` | (b) | items; local data: no, O |
| `CMD_USE_MYCLUB_MANAGEMENT_ITEM` | (b) | items; local data: no, O |
| `CMD_USE_MYCLUB_SPECIAL_TRAINING_COACH_ITEM` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_USE_MYCLUB_STAFF` | (b) | trainer cards; local data: no |
| `CMD_USE_MYCLUB_TACTICAL_TRAINING` | (b) | consumes owned items or scouts; local data: no |
| `CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: partly, P |

### PES 2021: Events, 11 commands: 10 (a), 0 (b), 1 (c)

| Command | Class | Why |
|-|-|-|
| `CMD_GET_COMPEV_INFO` | (a) | schedule; `event_compe_reward_list` and `squad_bonus` are (b), left out |
| `CMD_GET_COMPEV_LIST` | (a) | schedule; list kinds and enums read |
| `CMD_GET_COMPEV_MAINMENU_INFO` | (a) | the player's run; PES 2017's log shape is (c) and keeps `result` alone |
| `CMD_GET_COMPEV_MYENTRY_COMPEID` | (a) | the player's entry |
| `CMD_GET_EVENT_CATEGORY_LIST` | (a) | counts from the schedule; `event_category` spellings INFERRED; banners and emblems left out |
| `CMD_JOIN_COMPEV` | (a) | entry and a fresh run, persisted |
| `CMD_JOIN_COMPEV_MODE` | (a) | starts crediting results to the entry |
| `CMD_LEAVE_COMPEV` | (a) | entry cleared |
| `CMD_LEAVE_COMPEV_MODE` | (a) | stops crediting |
| `CMD_REENTRY_COMPEV` | (a) | a fresh run |
| `CMD_SYNC_COMPEV_PROGRESS` | (c) | co-op event sync (`target_pid`, `room_id`); semantics unread |

### PES 2021: eFootball League, 16 commands: 14 (a), 1 (b), 1 (c)

| Command | Class | Why |
|-|-|-|
| `CMD_GET_PESLEAGUE_1VS1_MAINMENU_INFO` | (a) | schedule windows and the player's standing; `rank_type` (c) |
| `CMD_GET_PESLEAGUE_COMPE_INFO` | (a) | schedule and entry; `clan_info` and `compe_regulation` left out (clan competitions, (c)) |
| `CMD_GET_PESLEAGUE_COMPE_LIST` | (a) | schedule; `match_type` enum observed |
| `CMD_GET_PESLEAGUE_COMPE_OVERVIEW_INFO` | (a) | operator text |
| `CMD_GET_PESLEAGUE_COMPE_PARTICIPATION_RIGHT` | (c) | qualification for Konami's finals; semantics unread |
| `CMD_GET_PESLEAGUE_COMPE_RANKING` | (a) | table from standings |
| `CMD_GET_PESLEAGUE_COMPE_RANKING_BYID` | (a) | table around the asker |
| `CMD_GET_PESLEAGUE_COMPE_RESULT_LIST` | (a) | ended competitions and the player's place; division moves (c) |
| `CMD_GET_PESLEAGUE_COMPE_REWARD_INFO` | (a) | operator text |
| `CMD_GET_PESLEAGUE_COMPE_REWARD_LIST` | (b) | present catalogue; empty list |
| `CMD_GET_PESLEAGUE_COMPE_TEAM_LIST` | (a) | operator's club list |
| `CMD_GET_PESLEAGUE_MAINMENU_INFO` | (a) | READ 2026-10-05 (handler `0x1410a2ee0`): `division` is `NONE D12 ... D1` (getter `0x141b9f6e0`, the weekly myClub league's table), `new_result` compared with `YES`; answered with the player's weekly myClub division in a myClub `mode` and `NONE` otherwise, `new_result` `NO` (CHOSEN) |
| `CMD_JOIN_PESLEAGUE_COMPE` | (a) | entry and a zero standing, persisted |
| `CMD_JOIN_PESLEAGUE_COMPE_MODE` | (a) | starts crediting results |
| `CMD_LEAVE_PESLEAGUE_COMPE` | (a) | entry cleared, standing kept |
| `CMD_LEAVE_PESLEAGUE_COMPE_MODE` | (a) | stops crediting |

### PES 2021: Matchday, 26 commands: 11 (a), 4 (b), 11 (c)

| Command | Class | Why |
|-|-|-|
| `CMD_CANCEL_MATCHDAY_ENTRY_PICKUP_MATCH` | (c) | pick-up final entry |
| `CMD_GET_MATCHDAY_ACHIEVEMENT_REWARD` | (b) | present catalogue |
| `CMD_GET_MATCHDAY_FINAL_RESULT_INFO` | (c) | the pick-up final is not hosted |
| `CMD_GET_MATCHDAY_INFO` | (a) | schedule and the player's side; `all_reward_info` (b) and `squad_rating_info` (c) left out |
| `CMD_GET_MATCHDAY_LIST` | (a) | schedule and entry counts |
| `CMD_GET_MATCHDAY_MAINMENU_INFO` | (a) | progress, points, rank, side totals; pick-up users and final rewards left out |
| `CMD_GET_MATCHDAY_RANKING` | (a) | table from Matchday points |
| `CMD_GET_MATCHDAY_RANKING_BYID` | (a) | table around the asker |
| `CMD_GET_MATCHDAY_SP_ALL_COOP_MEMBER_LIST` | (b) | special-squad player parameters |
| `CMD_GET_MATCHDAY_SP_CONFIRM_COOP_SQUAD` | (b) | special-squad player parameters |
| `CMD_GET_MATCHDAY_SP_GAMEPLAN` | (a) | already Real (`pes2021_settings.rs`) |
| `CMD_GET_MATCHDAY_WATCH_MATCH_REWARD` | (b) | present catalogue |
| `CMD_GET_WATCHING_MATCH_LIST` | (c) | no broadcast to list |
| `CMD_JOIN_MATCHDAY` | (a) | side and club, persisted; the reply's `squad_rating_info` is (c) |
| `CMD_JOIN_MATCHDAY_MODE` | (a) | starts crediting results |
| `CMD_LEAVE_MATCHDAY` | (a) | acknowledged; a side once chosen is kept |
| `CMD_LEAVE_MATCHDAY_MODE` | (a) | stops crediting |
| `CMD_SEND_WATCHING_RESULT` | (c) | no broadcast |
| `CMD_SET_MATCHDAY_SP_COOP_MEMBER_LIST` | (c) | co-op special squad; its reads are (b) |
| `CMD_SET_MATCHDAY_SP_GAMEPLAN` | (a) | already Real (`pes2021_settings.rs`) |
| `CMD_SET_MATCHDAY_START_WATCH_MATCH` | (c) | watching the final needs a server-side match feed |
| `CMD_START_MATCHDAY_ENTRY_PICKUP_MATCH` | (c) | pick-up final entry |
| `CMD_START_MATCHDAY_PICKUP_MATCHING` | (c) | pick-up final matching; push shape read, flow unread |
| `CMD_WATCH_MATCHDAY_PICKUP_MATCHING` | (c) | push, never sent |
| `CMD_WATCH_MATCHDAY_PICKUP_USER` | (c) | push, never sent |
| `CMD_WATCH_PUNCHING_DATA` | (c) | push for the broadcast's peer setup, never sent |

### PES 2021: myClub, 130 commands: 28 (a), 93 (b), 9 (c)

| Command | Class | Why |
|-|-|-|
| `CMD_ADD_MYCLUB_AUCTION_WATCH_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_ADD_MYCLUB_AUCTION_WISH_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_BUY_MYCLUB_MARKET_COACH` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_CHECK_MYCLUB_BUY_COIN` | (b) | myClub Coins, a store currency; local data: no, a currency sold for money |
| `CMD_CHECK_MYCLUB_STORE` | (b) | store; local data: no, a currency sold for money |
| `CMD_COPY_MYCLUB_SQUAD` | (a) | squad copied |
| `CMD_CREATE_MYCLUB_SQUAD` | (a) | squad id allocated |
| `CMD_CREATE_MYCLUB_STAFF` | (b) | trainer cards; local data: no |
| `CMD_CREATE_MYCLUB_TEAM` | (a) | team name, short name, base club, hometown |
| `CMD_DELETE_MYCLUB_AUCTION_WATCH_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_DELETE_MYCLUB_AUCTION_WISH_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_DELETE_MYCLUB_SQUAD` | (a) | squad removed |
| `CMD_ENTRY_MYCLUB_WEEKLY_RANKING` | (b) | weekly ranking points; Konami's formula and HTTP rankings; local data: no |
| `CMD_EXCHANGE_E_FOOTBALL_POINT` (HTTP) | (b) | eFootball points, a Konami currency; local data: no, a currency sold for money |
| `CMD_EXTEND_MYCLUB_COACH` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_EXTEND_MYCLUB_GAMEPLAYER` | (b) | contracts and prices; local data: partly, P |
| `CMD_EXTEND_MYCLUB_ITEM_GAMEPLAYER` | (b) | contracts and prices; local data: partly, P |
| `CMD_FINISH_SEASON` | (a) | `result` alone is the whole answer |
| `CMD_GET_EFP_MOST_RECENTLY_EXPIRED_POINTS` (HTTP) | (b) | eFootball points, a Konami currency; local data: no, a currency sold for money |
| `CMD_GET_E_FOOTBALL_POINT` (HTTP) | (b) | eFootball points, a Konami currency; local data: no, a currency sold for money |
| `CMD_GET_HEROSTATS` | (c) | match totals mixed with Division and myClub-Division counts, which the Divisions work owns |
| `CMD_GET_MYCLUB_ACHIEVEMENTLIST` | (b) | milestone catalogue and rewards; local data: no, O |
| `CMD_GET_MYCLUB_AGENT_BOX_INFO` | (b) | agents: draw pools and rates; local data: partly, P |
| `CMD_GET_MYCLUB_AGENT_DRAW_RATE` | (b) | draw rates; local data: partly, P |
| `CMD_GET_MYCLUB_ALL_COOP_MEMBER_LIST` | (b) | co-op squads of owned cards; local data: partly, P |
| `CMD_GET_MYCLUB_AUCTION_PRICE_RANKING` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_GET_MYCLUB_AUCTION_REPORT_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_GET_MYCLUB_AUCTION_SCOUT_DETAIL` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: partly, P |
| `CMD_GET_MYCLUB_AUCTION_SCOUT_TENDER_USERINFOLIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: partly, P |
| `CMD_GET_MYCLUB_AUCTION_SUCCESSFUL_BID_INFO` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_GET_MYCLUB_AUCTION_WATCH_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_GET_MYCLUB_AUCTION_WISH_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_GET_MYCLUB_CLOUDMATCH_BONUS` | (b) | bonus catalogue; local data: no, O |
| `CMD_GET_MYCLUB_CLOUD_SQUADID` | (a) | cloud squad id |
| `CMD_GET_MYCLUB_COACHLIST` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_GET_MYCLUB_COACH_CONTRACT_NORMA` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_GET_MYCLUB_COMMENTARY_INFO` | (c) | team spirit and streaks for commentary; derivation unread |
| `CMD_GET_MYCLUB_COM_MATCH_INFO` | (c) | vs-COM division and rating; another piece of work |
| `CMD_GET_MYCLUB_CONFIRM_COOP_SQUAD` | (b) | co-op squads of owned cards; local data: partly, P |
| `CMD_GET_MYCLUB_DEFAULT_COACHLIST` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST` | (b) | rental players; local data: partly, P |
| `CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST` | (b) | store; local data: no, a currency sold for money |
| `CMD_GET_MYCLUB_FEATURE_PLAYER_LIST` | (b) | featured players, Konami's selection; local data: partly, P |
| `CMD_GET_MYCLUB_GAMEPLAYERLIST` | (b) | owned player cards (ids, levels, parameters); local data: partly, P |
| `CMD_GET_MYCLUB_GAMEPLAYER_EXPERIENCE` | (b) | owned player cards (ids, levels, parameters); local data: partly, P |
| `CMD_GET_MYCLUB_GAME_BONUS` | (b) | bonus catalogue; local data: no, O |
| `CMD_GET_MYCLUB_HISTORYLIST` | (b) | acquisition history of cards; local data: no |
| `CMD_GET_MYCLUB_INCREASED_COINLIST` | (b) | myClub Coins, a store currency; local data: no, a currency sold for money |
| `CMD_GET_MYCLUB_IS_FIRST_AGENT_MULTIPLE` | (c) | first-time flags; what each gates is unread |
| `CMD_GET_MYCLUB_IS_FIRST_MEMBERLIST` | (c) | first-time flags; what each gates is unread |
| `CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_GET_MYCLUB_ITEMLIST` | (b) | items; local data: no, O |
| `CMD_GET_MYCLUB_LEGEND_GAMEPLAYERLIST` | (b) | owned player cards (ids, levels, parameters); local data: partly, P |
| `CMD_GET_MYCLUB_LOGIN_BONUS` | (b) | bonus catalogue; local data: no, O |
| `CMD_GET_MYCLUB_MAINMENU_INFO` | (b) | COM results, weekly ranks, Konami's messages; local data: no |
| `CMD_GET_MYCLUB_MAIN_SQUAD` | (a) | the main squad; `gameplayer_list` and `coach_list` card data are (b) |
| `CMD_GET_MYCLUB_MARKET_AGENTLIST` | (b) | agents: draw pools and rates; local data: partly, P |
| `CMD_GET_MYCLUB_MARKET_COACHLIST` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_GET_MYCLUB_PLAYER_NUMBER_FIXATION` | (a) | shirt numbers |
| `CMD_GET_MYCLUB_PRESENTLIST` | (b) | present catalogue; local data: no, O |
| `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST` | (b) | draw pools; local data: partly, P |
| `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_RARITY` | (b) | draw pools; local data: partly, P |
| `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT` | (b) | scouts and their draw pools; local data: partly, P |
| `CMD_GET_MYCLUB_PROCURABLE_SCOUTLIST_GAMEPLAYER` | (b) | scouts and their draw pools; local data: partly, P |
| `CMD_GET_MYCLUB_RANKING` (HTTP) | (b) | HTTP ranking; another piece of work; local data: no |
| `CMD_GET_MYCLUB_RANKING_BYID` (HTTP) | (b) | HTTP ranking; another piece of work; local data: no |
| `CMD_GET_MYCLUB_REFINE_SEARCH_AUCTION_LIST` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_GET_MYCLUB_RENTAL_GAMEPLAYERLIST` | (b) | rental players; local data: partly, P |
| `CMD_GET_MYCLUB_SCOUTLIST` | (b) | scouts and their draw pools; local data: partly, P |
| `CMD_GET_MYCLUB_SERVER_ENV` | (b) | licence-out lists, market scouts; local data: no |
| `CMD_GET_MYCLUB_SQUADLIST` | (a) | squads as stored |
| `CMD_GET_MYCLUB_SQUAD_BONUS_TARGET_PLAYERLIST` | (b) | bonus catalogue; local data: no, O |
| `CMD_GET_MYCLUB_SQUAD_GAMEPLAN` | (a) | already Real (`pes2021_settings.rs`) |
| `CMD_GET_MYCLUB_STAFF_LIST` | (b) | trainer cards; local data: no |
| `CMD_GET_MYCLUB_USER_INFO` | (a) | team fields; `gp`/`pes_point` 0 (b); `progress_status` (c) |
| `CMD_GET_MYCLUB_VSCOM_OPPONENT` | (b) | the COM side's squad from the player database; local data: partly, P |
| `CMD_GET_MYCLUB_WEEKLYPOINT_RESULT` | (b) | weekly ranking points; Konami's formula and HTTP rankings; local data: no |
| `CMD_GET_MYCLUB_WEEKLY_RANKING` (HTTP) | (b) | weekly ranking points; Konami's formula and HTTP rankings; local data: no |
| `CMD_GET_MYCLUB_WEEKLY_RANKING_BASIC_INFO` | (b) | weekly ranking points; Konami's formula and HTTP rankings; local data: no |
| `CMD_GET_MYCLUB_WEEKLY_RANKING_BYID` (HTTP) | (b) | weekly ranking points; Konami's formula and HTTP rankings; local data: no |
| `CMD_GET_OFFMODE_PLAYER_PARAMETERLIST` | (b) | player parameters and form from live data; local data: partly, P |
| `CMD_GET_PLAYER_PARAMETERLIST` | (b) | player parameters and form from live data; local data: partly, P |
| `CMD_GET_RANDOMSELECTION_LOTTERY_LIST` | (c) | random-selection player pool per competition; unread |
| `CMD_LEAVE_MYCLUB_AUCTION_SCOUT_DETAIL` | (a) | `result` alone is the whole answer |
| `CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS` | (b) | milestone catalogue and rewards; local data: no, O |
| `CMD_RECV_MYCLUB_PRESENT` (HTTP) | (b) | present catalogue; local data: no, O |
| `CMD_RENT_MYCLUB_GAMEPLAYER` | (b) | rental players; local data: partly, P |
| `CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: no |
| `CMD_RESET_MYCLUB_AGENT_BOX` | (b) | agent boxes; local data: partly, P |
| `CMD_RESET_MYCLUB_TEAM` | (a) | clears the team and squads |
| `CMD_SELL_MYCLUB_COACH` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_SELL_MYCLUB_GAMEPLAYER` | (b) | sale prices; local data: partly, P |
| `CMD_SELL_MYCLUB_SCOUT` | (b) | scouts and their draw pools; local data: partly, P |
| `CMD_SEND_MYCLUB_MATCH_RATING` | (a) | a report; `result` alone |
| `CMD_SEND_MYCLUB_PROGRESS_STATUS` | (c) | tutorial progression; `next_status` sequence unread |
| `CMD_SEND_MYCLUB_READ_ACHIEVEMENTLIST` | (a) | `result` alone is the whole answer |
| `CMD_SET_MYCLUB_ACHIEVEMENT` | (a) | `result` alone is the whole answer |
| `CMD_SET_MYCLUB_ADD_UNIFORM_ID` | (a) | uniform choice |
| `CMD_SET_MYCLUB_CLOUD_SQUAD` | (a) | cloud squad id |
| `CMD_SET_MYCLUB_CLUB_EDITION_INFO` | (c) | club edition; unread |
| `CMD_SET_MYCLUB_COOP_MEMBER_LIST` | (b) | co-op squads of owned cards; local data: partly, P |
| `CMD_SET_MYCLUB_HOMETOWN` | (a) | hometown record |
| `CMD_SET_MYCLUB_ICONIC_MOMENT_VIEW` | (a) | a flag |
| `CMD_SET_MYCLUB_MAIN_SQUAD` | (a) | main squad id |
| `CMD_SET_MYCLUB_PLAYER_NUMBER_FIXATION` | (a) | shirt numbers |
| `CMD_SET_MYCLUB_PROTECTED_DISABLE` | (b) | flags on owned cards; local data: no |
| `CMD_SET_MYCLUB_PROTECTED_ENABLE` | (b) | flags on owned cards; local data: no |
| `CMD_SET_MYCLUB_SQUAD_COACH` | (a) | coach id and plan per squad |
| `CMD_SET_MYCLUB_SQUAD_GAMEPLAN` | (a) | already Real (`pes2021_settings.rs`) |
| `CMD_SET_MYCLUB_SQUAD_GAMEPLAYER` | (a) | members as the client sent them |
| `CMD_SET_MYCLUB_SQUAD_NAME` | (a) | squad name |
| `CMD_SET_MYCLUB_TEAM_BASE` | (a) | base club |
| `CMD_SET_MYCLUB_TEAM_NAME` | (a) | team name |
| `CMD_SET_MYCLUB_VSCOM_GAMERESULT` | (c) | vs-COM result: the player's side comes from `CMD_GET_MYCLUB_VSCOM_OPPONENT`, (b); reply carries rating |
| `CMD_SET_MYCLUB_WISHLIST_AT_TOP` | (b) | scout auction wish list; local data: no |
| `CMD_TENDER_MYCLUB_AUCTION_SCOUT` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: partly, P |
| `CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: partly, P |
| `CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION_CANCEL` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: partly, P |
| `CMD_TRADE_MYCLUB_GAMEPLAYER` | (b) | player trades from Konami's pool; local data: partly, P |
| `CMD_UPDATE_MYCLUB_COACH_CONTRACT` | (b) | coach catalogue and contracts; local data: partly, C |
| `CMD_USE_MYCLUB_ADAPTABILITY_RATE_ITEM` | (b) | items; local data: no, O |
| `CMD_USE_MYCLUB_ADD_POSITION_APTITUDE_ITEM` | (b) | items; local data: no, O |
| `CMD_USE_MYCLUB_ADD_SKILL_ITEM` | (b) | items; local data: no, O |
| `CMD_USE_MYCLUB_AGENT` | (b) | agents: draw pools and rates; local data: partly, P |
| `CMD_USE_MYCLUB_ITEM_RECOVERY` | (b) | items; local data: no, O |
| `CMD_USE_MYCLUB_MANAGEMENT_ITEM` | (b) | items; local data: no, O |
| `CMD_USE_MYCLUB_SCOUT` | (b) | scouts and their draw pools; local data: partly, P |
| `CMD_USE_MYCLUB_STAFF` | (b) | trainer cards; local data: no |
| `CMD_USE_MYCLUB_TACTICAL_TRAINING` | (b) | consumes owned items or scouts; local data: no |
| `CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL` | (b) | scout auctions: Konami's scout catalogue and bidding; local data: partly, P |
