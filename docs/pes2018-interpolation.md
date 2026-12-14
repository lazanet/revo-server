# PES 2018 between PES 2017 and PES 2019: every command held against the client's reads

Labels: READ is taken from the PES 2018 image (`corpus/pes2018/reference/`, decompiled with `tools/ghidra`); INFERRED
follows from READ facts and sibling titles; CHOSEN is a value this project picked because nothing establishes the real
one. This was written from the dump, the schemas and the install's data files
before any client run; PES 2018 has since been retail-tested (see the PES 2018
section of `docs/titles.md`).

## What PES 2018 is, command by command

`corpus/pes2018/reference/command-schema.txt` lists the fields each reply decoder reads (names only). Held against the
PES 2017 and PES 2019 schemas, with the envelope (`msgid`, `rqid`, `result`) set aside, PES 2018's reads are:

| Reads compared | Commands |
|---|---|
| nothing beyond the envelope | 141 |
| equal to PES 2017 and PES 2019 | 73 |
| equal to PES 2017 only | 31 |
| equal to PES 2019 only | 32 |
| PES 2018's own (neither, or no sibling has the command) | 103 |

The 103 own sets are mostly PES 2017's set plus the player-record fields PES 2018 adds (`account_id`, `online_id`,
`is_valid_cache`, `psn_user_id`) and the clan, follow and co-op vocabulary PES 2017 lacks. PES 2019's schema lists
`data`, `dummy`, `handler`, `npid`, `opt` and `reserved` beside many of them; those are INFERRED to be an extractor artefact of the
`npid` structure both builds carry, not fields.

## Findings that changed code

1. **Replies were typed from PES 2017 and PES 2021 handlers, and ten decoders had been read.** The other 370 commands
   passed through in whatever type a handler wrote. `tools/pes2018-decoder-types.py` now derives a storage type for every
   read field of every decoder (`corpus/pes2018/reference/decoder-types.txt`): text where the branch calls
   `std::string::assign`, an integer array where it calls the vector helpers, a record where it calls the msgpack walker
   or a nested codec, a number otherwise, and `mixed` where two occurrences of one name disagree. It agrees with the 97
   fields whose decoders were decompiled by hand (one miss: a decoder with a single key). `pes2018_reply::conform_for`
   applies it: a scalar of the wrong kind becomes the kind the decoder reads (a number in a text field is a length with a
   stale pointer, a wild read). Records, lists and `mixed` names are never touched. INFERRED, not run.
2. **Fields PES 2018 does not read are no longer sent**, at any depth, for every command whose schema lists a field
   beyond the envelope. Before: `current_player_id`, `player_id`, `playerid` (`CMD_SET_CURRENTPLAYER`), five ping and
   retry fields (`CMD_GET_SERVER_ENV`), `is_deleted` and `exSubstitution` (room list), `pname` and `is_deleted` (room
   member list: PES 2018 reads `name`, `xuid_one` and `psn_user_id` on the member itself), and four PES 2021 fields in
   the pairing push (`skill_rank`, `weekly_point`, `is_entry_weekly_myclub`, `is_same_group_match`). A command whose
   schema is the envelope only is not pruned: its decoder may be a shared helper the extractor skipped.
3. **`pname` is text in PES 2018** (READ). `CMD_GET_FOLLOW_LIST`'s decoder (0x141ad4b70) reads `pname` with
   `std::string::assign` inside the `user_id` record, beside `pid`, `xuid_one` and `psn_user_id`; `CMD_WATCH_MATCHING`'s
   schema has no `name` after `pname`, as PES 2021's does. The room owner (`owner_pname`, 0x1419ac730) is a record of `name`, `xuid`,
   `xuid_one`, `npid` and `psn_user_id`, with no `is_deleted`. The social, clan, co-op and pairing handlers already send
   text; the room lists sent PES 2021's record and are pruned to this shape.
4. **The room and member lists use PES 2017's merge** (`ADD`, `UPDATE`, `DEL`): the image has no `RELOAD` string (READ,
   no NUL-bounded `RELOAD` in the image). `Title::is_2017_dialect` already says so for 2018; the scenario test confirms the
   handlers follow it.
5. **myClub has a card catalogue** (`Gen::Pes2018`). The install's `Data/dt10_x64.cpk` holds the same four files as
   PES 2017's pack at the same record sizes and offsets (Player 192, Assignment 16, Team 1400, Coach 108; READ and
   cross-checked: every assignment's player and team exists, every team's manager exists), so
   `pes-gamedata/src/pes2018.rs` reads it with PES 2017's reader and `[myclub] pes2018_game_dir` enables it. The record
   shape is PES 2017's plus what PES 2018's decoders add: `default_overall` on a card, `coach_unique_id` and
   `coach_unique_id_list` for managers, no `gameplayer_unique_id` or `default_rarity` (PES 2019's). Scout slots and the
   Records page follow PES 2017.
6. **HTTP stays JSON.** READ: the HTTP body handler passes format 0 (JSON) to the one reply parser (0x1415d2c50, see
   `docs/pes2018-bringup.md`); the gate body is MessagePack. `pes-server` hands a PES 2018 client the `/pes2018` URL
   prefix (PES 2017's dialect and no live data, but its own title for board scoping), which is what makes the asset
   service answer JSON and list PES 2018 players only on the HTTP boards.

## What stays open

- **Fields read but not sent.** A reply that omits a field leaves the client's constructor default, which is safe for the
  keyed member loop and wrong only where the default matters. Where the content needs a feature that is not built
  (rankings content beyond the boards, myClub economy and market, competitions, PES League, store), the reply carries
  the decoder's top-level fields at 0 and empty (`crates/pes-era-keyvalue/src/pes2018_features.rs`).
- **Values nothing establishes.** `CMD_GET_SERVER_ENV` leaves `normalend_*`, `ntl_allow_rtt_*`, `matching_retry_max`,
  `cheat_border_time` and the manner texts at their defaults (zero, empty), as PES 2017's handler does.
  `CMD_GET_QUICKMATCHOPTION` sends the six filters a player saved, empty before one is saved.
- **Nested type conflicts.** The extractor lists a name once per decoder; the `mixed` marks catch the ones it saw twice.
  A name that appears twice in one decoder with different types and was merged before extraction cannot be seen.
- **Not a PC server command:** the console and peer commands (`docs/pes2018-bringup.md`), kept out of the counts.
- Shapes of the 76 World-rendered commands were checked on the ones a scripted three-client session reaches (lobby,
  rooms, chat, clans, follows, co-op, divisions, pairing); the rest carry the same pruning and typing but were not
  exercised.

## The table

Columns: the command; how many fields PES 2018 reads beyond the envelope (names when five or fewer); our reply before
this change (`result only`, the fields the handler sent, or `World-rendered`), with the change after `->`; whose handler
shape the reads match (`2017=2019`, `2017`, `2019`, `2018-own` with the nearer sibling); the result. `right` means the
reply is what PES 2018 reads; `fixed` that this change altered it; `open: defaults` that PES 2018 reads fields the
server answers with the acknowledgement only. The type guard of finding 1 and the pruning of finding 2 apply to every
row, so a row marked `right` is also typed and pruned by them.

Regenerate the inputs with `PES2018_DUMP=<path> PES2018_SCENARIO=<path> cargo test --test pes2018_interpolation --
--ignored`.

| Command | Reads | Our reply before (-> change) | Source of truth | Result | Reused from |
|---|---|---|---|---|---|
| `CMD_ABSTAIN_COMPLG` | 0 | result only | none to read | right | - |
| `CMD_ACCEPT_CLAN_ENTRY` | 0 | World-rendered | none to read | right | - |
| `CMD_ACCEPT_CLAN_INVITE` | 0 | World-rendered | none to read | right | - |
| `CMD_ADD_FOUL` | 0 | result only | none to read | right | - |
| `CMD_ADD_MYCLUB_AUCTION_WATCH_LIST` | 0 | result only | none to read | right | - |
| `CMD_ADD_MYCLUB_AUCTION_WISH_LIST` | 0 | result only | none to read | right | - |
| `CMD_ADD_SCORE` | 0 | result only | none to read | right | - |
| `CMD_AUTH_NPTICKET` | 1 (account_id) | CONSOLE, not sent on PC: PlayStation Network login; a PC cli | 2017=2019 | not a PC server command | - |
| `CMD_AUTH_ONLINEPASS` | 0 | result only | none to read | right | - |
| `CMD_AUTH_STEAM` | 0 | HTTP, JSON (asset service) | none to read | right | - |
| `CMD_BUY_MYCLUB_MARKET_AGENT` | 3 (gp, lose_pes_point, pes_point) | result only | 2017 | reused | pes2017_myclub_market (PES 2017 flat agents; needs [myclub] pes2018_game_dir) |
| `CMD_BUY_MYCLUB_MARKET_COACH` | 34 | result only | 2018-own (nearer 2017) | reused | pes2017_myclub_market (PES 2017 flat agents; needs [myclub] pes2018_game_dir) |
| `CMD_CANCEL_CLAN_ENTRY` | 0 | World-rendered | none to read | right | - |
| `CMD_CANCEL_CLAN_INVITE` | 0 | World-rendered | none to read | right | - |
| `CMD_CANCEL_COOP_GROUP_MATCHING` | 0 | result only | none to read | right | - |
| `CMD_CANCEL_COOP_MATCHING` | 0 | result only | none to read | right | - |
| `CMD_CANCEL_MATCHING` | 0 | World-rendered | none to read | right | - |
| `CMD_CHANGE_GAMEPHASE` | 0 | result only | none to read | right | - |
| `CMD_CHECK_CHEAT` | 0 | result only | none to read | right | - |
| `CMD_CHECK_MYCLUB_STORE` | 1 (is_enable) | result only | 2017=2019 | reused | pes2021_myclub (shared; needs pes2018_game_dir for cards) |
| `CMD_CHECK_STRING` | 0 | result only | none to read | right | - |
| `CMD_CONFIRM_CLAN_REQUEST` | 0 | World-rendered | none to read | right | - |
| `CMD_COPY_MYCLUB_SQUAD` | 1 (squad_id) | result only | 2019 | reused | pes2021_myclub (shared; needs pes2018_game_dir for cards) |
| `CMD_CREATEJOIN_COOP_ROOM` | 1 (room_id) | World-rendered | 2019 | right (World shape checked where exercised) | - |
| `CMD_CREATEJOIN_ROOM` | 1 (room_id) | World-rendered | 2017=2019 | right (World shape checked where exercised) | - |
| `CMD_CREATE_CLAN` | 0 | World-rendered | none to read | right | - |
| `CMD_CREATE_MYCLUB_SQUAD` | 1 (squad_id) | result only | 2017=2019 | reused | pes2021_myclub (shared; needs pes2018_game_dir for cards) |
| `CMD_CREATE_MYCLUB_STAFF` | 14 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_CREATE_MYCLUB_TEAM` | 0 | result only | none to read | right | - |
| `CMD_CREATE_PLAYER` | 0 | result only | none to read | right | - |
| `CMD_DELETE_MYCLUB_AUCTION_WATCH_LIST` | 0 | result only | none to read | right | - |
| `CMD_DELETE_MYCLUB_AUCTION_WISH_LIST` | 0 | result only | none to read | right | - |
| `CMD_DELETE_MYCLUB_SQUAD` | 0 | result only | none to read | right | - |
| `CMD_DISCONNECT` | 0 | result only | none to read | right | - |
| `CMD_END_STEAM_STORE` | 0 | HTTP, JSON (asset service) | none to read | right | - |
| `CMD_END_STORE_TRANSACTION` | 0 | result only | none to read | right | - |
| `CMD_ENTRY_CLAN` | 0 | World-rendered | none to read | right | - |
| `CMD_ENTRY_GAME` | 2 (entryflag, gameNum) | World-rendered | 2017=2019 | right (World shape checked where exercised) | - |
| `CMD_EXPEL_CLAN_MEMBER` | 0 | World-rendered | none to read | right | - |
| `CMD_EXTEND_MYCLUB_COACH` | 3 (contract_term, gp, pes_point) | result only | 2017=2019 | reused | pes2017_myclub_market (PES 2017 flat agents; needs [myclub] pes2018_game_dir) |
| `CMD_EXTEND_MYCLUB_GAMEPLAYER` | 5 (contract_term, contract_term_list, gameplayer_id, gp, pes_point) | result only | 2017 | reused | pes2017_myclub_market (PES 2017 flat agents; needs [myclub] pes2018_game_dir) |
| `CMD_EXTEND_MYCLUB_ITEM_GAMEPLAYER` | 3 (contract_term, extend_ticket, gameplayer_id) | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_EXTEND_MYCLUB_TEAM_PLAYERMAX` | 8 | result only -> ERR_INSUFFICIENT_GP / _TENDER_GP | 2018-own (nearer 2017) | right: refused for want of funds, no wallet is hosted (the refusal is the client's own result for a short balance) | - |
| `CMD_EXTEND_MYCLUB_TEAM_SCOUTMAX` | 8 | result only -> ERR_INSUFFICIENT_GP / _TENDER_GP | 2018-own (nearer 2017) | right: refused for want of funds, no wallet is hosted (the refusal is the client's own result for a short balance) | - |
| `CMD_FINISH_MYCLUB_SEASON` | 1 (player_extend_ticket_num) | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_FINISH_SEASON` | 0 | result only | none to read | right | - |
| `CMD_FOLLOW_USER` | 0 | World-rendered | none to read | right | - |
| `CMD_GET_AVATAR_HTTP` | 3 (avatar_data, avatar_data_size, avatar_md5) | HTTP, JSON (asset service) | 2017=2019 | right | - |
| `CMD_GET_BLOCKLIST` | 6 | fields: bklist, count | 2017=2019 | right | - |
| `CMD_GET_CHALLENGECODE` | 1 (challenge_code) | fields: challenge_code | 2017=2019 | right | - |
| `CMD_GET_CLAN_INFO` | 39 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_CLAN_LIST` | 42 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_CLAN_MEMBER_MODE` | 16 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_CLAN_PENDING_LIST` | 17 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_CLAN_RANKING` | 36 | HTTP, JSON (asset service) | 2018-own (nearer 2019) | right | - |
| `CMD_GET_CLAN_RANKING_BYID` | 36 | HTTP, JSON (asset service) | 2018-own (nearer 2019) | right | - |
| `CMD_GET_CLAN_REQUEST_LIST` | 17 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_CLAN_SETTINGS` | 20 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_CLAN_SIMPLE_INFO_LIST` | 18 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_COMPEV_INFO` | 58 | result only | 2018-own (nearer 2017) | reused | pes2021_events (schedule) |
| `CMD_GET_COMPEV_LIST` | 31 | fields: compe_list, compe_list_kind, compe_num | 2018-own (nearer 2017) | right | - |
| `CMD_GET_COMPEV_MAINMENU_INFO` | 13 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_COMPEV_MYENTRY_COMPEID` | 3 (compe_cpu_level, compe_id, compe_mode) | fields: compe_mode | 2017 | right | - |
| `CMD_GET_COMPLG_ASSISTRANKING` | 24 | fields: rank_count, rank_list, rank_num, start_rank | 2018-own (nearer 2017) | right | - |
| `CMD_GET_COMPLG_COMMENDATION_DATA` | 18 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_COMPLG_GOALRANKING` | 24 | fields: rank_count, rank_list, rank_num, start_rank | 2018-own (nearer 2017) | right | - |
| `CMD_GET_COMPLG_INFO` | 62 | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_COMPLG_LIST` | 27 | fields: compe_list, compe_num | 2018-own (nearer 2019) | right | - |
| `CMD_GET_COMPLG_MYENTRY_COMPEID` | 1 (compe_id) | fields: compe_id | 2017=2019 | right | - |
| `CMD_GET_COMPLG_MYRESULTS` | 32 | fields: match_result_list, match_result_num | 2018-own (nearer 2017) | right | - |
| `CMD_GET_COMPLG_PLAYOFF_MATCH_NTL` | 31 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_COMPLG_PLAYOFF_PLAY_OK` | 0 | result only | none to read | right | - |
| `CMD_GET_COMPLG_PLAYOFF_RESULTS` | 43 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_COMPLG_PRE_RESULTS` | 37 | fields: rank_count, rank_list, rank_num, start_rank | 2018-own (nearer 2017) | right | - |
| `CMD_GET_COMPLG_TEAMRANKING` | 4 (rank_list, rank_list_num, team_id, user_num) | fields: rank_list, rank_list_num | 2017=2019 | right | - |
| `CMD_GET_COMPLG_TEAM_DATA` | 29 | result only -> typed fields | 2018-own (nearer neither) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_COMPLG_TOURNAMENT` | 38 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_COOP_ASSIST_BEGINNER_BONUS` | 3 (gain_gp, gp, is_bonus) | result only -> typed fields | 2018-own (nearer neither) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_COOP_LEVEL_RESULT` | 20 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_COOP_MAINMENU_INFO` | 9 | World-rendered | 2019 | right (World shape checked where exercised) | - |
| `CMD_GET_COOP_MATCH_DATA` | 2 (match_data, match_data_size) | result only | 2019 | reused | pes2021_settings (read back after a save) |
| `CMD_GET_COOP_PROFILE` | 19 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_COOP_QUICKMATCHOPTION` | 4 (cpu_level_max, cpu_level_min, force_alone, is_vscom) | result only | 2019 | reused | pes2021_settings (read back after a save) |
| `CMD_GET_COOP_REJECT_LIST` | 10 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_COOP_ROOMLIST` | 36 | World-rendered -> settings echoed as numbers -> text | 2018-own (nearer 2019) | fixed | - |
| `CMD_GET_COOP_ROOM_MEMBER` | 24 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_COOP_ROOM_OPTION` | 34 | World-rendered -> settings echoed as numbers -> text | 2018-own (nearer 2019) | fixed | - |
| `CMD_GET_DIVISION_INFO` | 36 | World-rendered | 2018-own (nearer 2017) | right (World shape checked where exercised) | - |
| `CMD_GET_DIVISION_POINT_INFO` | 5 (division_list, division_type, point, rank, server_num) | World-rendered | 2017=2019 | right (World shape checked where exercised) | - |
| `CMD_GET_DIVISION_RANKING` | 32 | HTTP, JSON (asset service) | 2018-own (nearer 2017) | right | - |
| `CMD_GET_DIVISION_RANKING_BYID_CLIENT` | 32 | HTTP, JSON (asset service) | 2018-own (nearer 2017) | right | - |
| `CMD_GET_DLC_FILELIST` | 8 | HTTP, JSON (asset service) | 2018-own (nearer 2017) | right | - |
| `CMD_GET_DMM_NOTIFICATION` | 14 | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_DMM_ONLINE_NEWS` | 6 | result only | 2017 | right: `news_info` from `online_news` when configured, omitted when none (the menu handler's note) | - |
| `CMD_GET_ENTRY_GAME` | 5 (entryNum, entry_count, entrygame, gameNum, pid) | World-rendered | 2017=2019 | right (World shape checked where exercised) | - |
| `CMD_GET_FOLLOW_LIST` | 13 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_GAMEPLAN` | 2 (gameplan_data, gameplan_data_size) | result only | 2017=2019 | reused | pes2021_settings (read back after a save) |
| `CMD_GET_GAMERELAY` | 7 | fields: game_sycom | 2017 | right | - |
| `CMD_GET_GAMERELAY_QUALITYCHECKLIST` | 13 | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_GAMERESULTS` | 37 | World-rendered -> card catalogue (Gen::Pes2018) | 2018-own (nearer 2017) | fixed | - |
| `CMD_GET_GAME_SCORE` | 7 | World-rendered | 2017=2019 | right (World shape checked where exercised) | - |
| `CMD_GET_GAME_TEAM_LIST` | 5 (division_point, team_class, team_id, team_list, team_list_num) | fields: team_list, team_list_num | 2017=2019 | right | - |
| `CMD_GET_GLOBALINFOTITLELIST` | 6 | fields: annnounce_info_list_num, announce_info_list | 2017=2019 | right | - |
| `CMD_GET_GP_ACHIEVEMENT` | 3 (all_achievement_bit_array, all_gp, pes_point) | fields: all_achievement_bit_array, all_gp, pes_point | 2017=2019 | right | - |
| `CMD_GET_HEROSTATS` | 13 | result only -> typed fields | 2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_INFOBODY` | 11 | result only | 2017=2019 | right: the operator's announcements (`pes2021_news`); no body without a posted id | - |
| `CMD_GET_IPANDPORT_NTL` | 7 | World-rendered | 2017=2019 | right (World shape checked where exercised) | - |
| `CMD_GET_IS_KONAMIID_COOPERATION` | 1 (is_cooperation) | HTTP, JSON (asset service) | 2019 | right | - |
| `CMD_GET_IS_KONAMIID_REGISTRATION_AGE` | 2 (is_eula_agreement, is_registration) | HTTP, JSON (asset service) | 2019 | right | - |
| `CMD_GET_KONAMIID_FUNCTIONAL_BLOCKADE` | 1 (is_blocked) | HTTP, JSON (asset service) | 2019 | right | - |
| `CMD_GET_LOBBYINFO` | 4 (has_info, sentence_info, sentence_intro, title) | fields: has_info | 2017=2019 | right (exercised) | - |
| `CMD_GET_LOBBYLIST` | 7 | World-rendered | 2017=2019 | right (World shape checked where exercised) | - |
| `CMD_GET_MAINTENANCE_INFO` | 2 (maintenance_time, maintenance_warn) | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MANNER_WARN` | 1 (warn_kind) | fields: warn_kind | 2017=2019 | right | - |
| `CMD_GET_MATCHREJECTLIST` | 18 | World-rendered | 2018-own (nearer 2017) | right (World shape checked where exercised) | - |
| `CMD_GET_MATCH_ANALYZE` | 45 | result only -> typed fields | 2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MATCH_ANALYZE_ENV` | 6 | fields: deffence, favorite_play, favorite_play_rate, match_up, passtype, posession | 2019 | right | - |
| `CMD_GET_MYCLUB_ACHIEVEMENTLIST` | 30 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_AGENTLIST` | 17 | result only | 2017 | reused | pes2017_myclub_market (PES 2017 flat agents; needs [myclub] pes2018_game_dir) |
| `CMD_GET_MYCLUB_ALL_COOP_MEMBER_LIST` | 5 (coop_memberlist, coop_memberlist_num, gameplayer_id, parameters, pid) | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_AUCTION_PRICE_RANKING` | 11 | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_AUCTION_REPORT_LIST` | 18 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_AUCTION_SCOUT_DETAIL` | 22 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_AUCTION_SCOUT_TENDER_USERINFOLIST` | 18 | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_AUCTION_SUCCESSFUL_BID_INFO` | 5 (auction_successful_bid_list, auction_successful_bid_list_num, average_bid_price, best_bid_amount_day, best_bid_amount_price) | result only -> typed fields | 2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_AUCTION_WATCH_LIST` | 18 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_AUCTION_WISH_LIST` | 9 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_CLOUDMATCH_BONUS` | 59 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_CLOUD_SQUADID` | 1 (squad_id) | result only | 2017=2019 | reused | pes2021_myclub (shared; needs pes2018_game_dir for cards) |
| `CMD_GET_MYCLUB_COACHLIST` | 32 | result only -> card catalogue (Gen::Pes2018) | 2018-own (nearer 2017) | fixed | - |
| `CMD_GET_MYCLUB_COACH_CONTRACT_NORMA` | 7 | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_COMMENTARY_INFO` | 21 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_COM_MATCH_INFO` | 11 | result only -> card catalogue (Gen::Pes2018) | 2017 | fixed | - |
| `CMD_GET_MYCLUB_CONFIRM_COOP_SQUAD` | 23 | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_DEFAULT_COACHLIST` | 26 | result only -> card catalogue (Gen::Pes2018) | 2018-own (nearer 2019) | fixed | - |
| `CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST` | 53 | result only -> card catalogue (Gen::Pes2018) | 2018-own (nearer 2017) | fixed | - |
| `CMD_GET_MYCLUB_DIVISION_INFO` | 22 | fields: division_info | 2017 | right | - |
| `CMD_GET_MYCLUB_EVENT_FEED` | 18 | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_GAMEPLAYERLIST` | 49 | result only -> card catalogue (Gen::Pes2018) | 2018-own (nearer 2017) | fixed | - |
| `CMD_GET_MYCLUB_GAMEPLAYER_EXPERIENCE` | 12 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_GAME_BONUS` | 45 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_HISTORYLIST` | 17 | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_INCREASED_COINLIST` | 12 | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_IS_FIRST_AGENT_MULTIPLE` | 1 (is_first) | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_IS_FIRST_MEMBERLIST` | 1 (is_first) | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE` | 1 (is_get) | result only | 2019 | reused | pes2017_myclub_market (PES 2017 flat agents; needs [myclub] pes2018_game_dir) |
| `CMD_GET_MYCLUB_ITEMLIST` | 7 | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_LOGIN_BONUS` | 23 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_MAINMENU_INFO` | 32 | result only -> card catalogue (Gen::Pes2018) | 2018-own (nearer 2017) | fixed | - |
| `CMD_GET_MYCLUB_MAIN_SQUAD` | 87 | result only -> card catalogue (Gen::Pes2018) | 2018-own (nearer 2017) | fixed | - |
| `CMD_GET_MYCLUB_MARKET_AGENTLIST` | 17 | result only | 2017 | reused | pes2017_myclub_market (PES 2017 flat agents; needs [myclub] pes2018_game_dir) |
| `CMD_GET_MYCLUB_MARKET_COACHLIST` | 28 | result only | 2018-own (nearer 2019) | reused | pes2017_myclub_market (PES 2017 flat agents; needs [myclub] pes2018_game_dir) |
| `CMD_GET_MYCLUB_MARKET_SCOUTLIST` | 17 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_PLAYER_NUMBER_FIXATION` | 4 (number, player_id, player_number_list, player_number_list_num) | result only | 2019 | reused | pes2021_myclub (shared; needs pes2018_game_dir for cards) |
| `CMD_GET_MYCLUB_PRESENTLIST` | 21 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST` | 4 (gameplayer_id, gameplayer_list, gameplayer_list_num, level_limit) | result only -> typed fields | 2018-own (nearer neither) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT` | 7 | result only -> typed fields | 2018-own (nearer neither) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_PROCURABLE_SCOUTLIST_GAMEPLAYER` | 17 | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_RANKING` | 33 | HTTP, JSON (asset service) | 2018-own (nearer 2017) | right | - |
| `CMD_GET_MYCLUB_RANKING_BYID_CLIENT` | 33 | HTTP, JSON (asset service) | 2018-own (nearer 2017) | right | - |
| `CMD_GET_MYCLUB_REFINE_SEARCH_AUCTION_LIST` | 18 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_RENTAL_GAMEPLAYERLIST` | 53 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_SERVER_ENV` | 4 (license_out_coach_list, license_out_player_list, player_level_max, player_level_need_exp) | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_SPECIAL_COACH_DATA_LIST` | 19 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_SQUADLIST` | 17 | result only -> card catalogue (Gen::Pes2018) | 2018-own (nearer neither) | fixed | - |
| `CMD_GET_MYCLUB_SQUAD_BONUS_TARGET_PLAYERLIST` | 3 (gameplayer_id_list, gameplayer_id_list_num, need_player_num) | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_SQUAD_GAMEPLAN` | 2 (gameplan_data, gameplan_data_size) | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_MYCLUB_STAFF_LIST` | 15 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_GET_MYCLUB_USER_INFO` | 29 | result only -> card catalogue (Gen::Pes2018) | 2018-own (nearer 2017) | fixed | - |
| `CMD_GET_MYCLUB_VSCOM_OPPONENT` | 52 | result only -> card catalogue (Gen::Pes2018) | 2018-own (nearer 2017) | fixed | - |
| `CMD_GET_OFTEN_USED_TEAM_LIST` | 3 (last_used_team_id, used_team_id_list, used_team_id_list_num) | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_ONLINE_AD_FILE` | 2 (ad_banner_file_name, ad_signage_file_name) | result only -> typed fields | 2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_PESLEAGUE_1VS1_MAINMENU_INFO` | 13 | result only | 2019 | reused | pes2021_events (schedule) |
| `CMD_GET_PESLEAGUE_COMPE_INFO` | 76 | result only | 2018-own (nearer 2019) | reused | pes2021_events (schedule) |
| `CMD_GET_PESLEAGUE_COMPE_LIST` | 17 | fields: compe_list, list_max, list_num | 2018-own (nearer 2019) | right | - |
| `CMD_GET_PESLEAGUE_COMPE_OVERVIEW_INFO` | 1 (overview_info) | result only | 2019 | reused | pes2021_events (schedule) |
| `CMD_GET_PESLEAGUE_COMPE_PARTICIPATION_RIGHT` | 29 | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_PESLEAGUE_COMPE_RANKING` | 36 | result only | 2018-own (nearer 2019) | reused | pes2021_events (schedule) |
| `CMD_GET_PESLEAGUE_COMPE_RANKING_BYID` | 36 | result only | 2018-own (nearer 2019) | reused | pes2021_events (schedule) |
| `CMD_GET_PESLEAGUE_COMPE_RESULT_LIST` | 34 | fields: result_list | 2018-own (nearer 2019) | right | - |
| `CMD_GET_PESLEAGUE_COMPE_REWARD_INFO` | 1 (reward_info) | result only | 2019 | reused | pes2021_events (schedule) |
| `CMD_GET_PESLEAGUE_COMPE_REWARD_LIST` | 21 | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_PESLEAGUE_COMPE_TEAM_LIST` | 2 (team_list, team_list_num) | result only | 2019 | reused | pes2021_events (schedule) |
| `CMD_GET_PESLEAGUE_MAINMENU_INFO` | 2 (division, new_result) | result only | 2019 | reused | pes2021_events (schedule) |
| `CMD_GET_PLATFORM_SESSION` | 2 (data_size, session) | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_PLAYERINFO` | 67 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_GET_PLAYERLIST` | 9 | fields: player_count | 2017 | right | - |
| `CMD_GET_PLAYER_PARAMETERLIST` | 1 (param_playerlist) | result only -> typed fields | 2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_POSITION_RATING` | 6 | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_PRIVATEINFOTITLELIST` | 6 | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_QUICKMATCHOPTION` | 6 | result only -> the six saved filters | 2017=2019 | fixed: read back as `CMD_SET_QUICKMATCHOPTION` saved them, per player | - |
| `CMD_GET_RANDOMSELECTION_LOTTERY_LIST` | 3 (gameplayer_list, gameplayer_list_num, trade_num) | result only -> typed fields | 2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_RANKING` | 32 | HTTP, JSON (asset service) | 2018-own (nearer 2017) | right | - |
| `CMD_GET_RANKING_BYID_CLIENT` | 32 | HTTP, JSON (asset service) | 2018-own (nearer 2017) | right | - |
| `CMD_GET_ROLE_RATING` | 7 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_ROOM_BESTPLAYER` | 5 (game_count, pid, position_best_player, rating, role_best_player) | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_SERVER_ENV` | 23 | fields: is_check_myclub_level, is_revision_check, konamiid_api_retry_sec, lobby_ping_good, lobby_p -> konamiid_api_retry_sec unread, lobby_ping_good unread, lobby_ping_normal unread, quick_ping_good unread, quick_ping_normal unread | 2019 | fixed | - |
| `CMD_GET_STEAM_STORE_STATE` | 1 (state) | HTTP, JSON (asset service) | 2017=2019 | right | - |
| `CMD_GET_STORELINK` | 1 (storelinkinfo) | HTTP, JSON (asset service) | 2019 | right | - |
| `CMD_GET_STORE_PRODUCT_LIST` | 15 | fields: product_list, product_list_num | 2019 | right | - |
| `CMD_GET_STORE_TRANSACTION_STATE` | 9 | fields: live_transaction_id, possession_num, product_id, state, steam_order_id, transaction_id, us | 2017=2019 | right | - |
| `CMD_GET_SVRLIST` | 8 | fields: server_num, svrlist | 2017=2019 | right | - |
| `CMD_GET_SVRTIME` | 1 (date) | fields: date | 2017=2019 | right | - |
| `CMD_GET_SVRVERSION` | 6 | fields: dlc_version, eula_version, patch_version, version | 2017 | right | - |
| `CMD_GET_TRIAL_URLLIST` | 4 (type, ulist, url, url_num) | HTTP, JSON (asset service) | 2019 | right | - |
| `CMD_GET_URGENT_ANNOUNCEMENT` | 8 | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_GET_URLLIST` | 4 (type, ulist, url, url_num) | fields: ulist, url_num | 2017=2019 | right | - |
| `CMD_INVITE_CLAN` | 0 | World-rendered | none to read | right | - |
| `CMD_JOIN_BLOCK` | 0 | result only | none to read | right | - |
| `CMD_JOIN_COMPEV` | 0 | result only | none to read | right | - |
| `CMD_JOIN_COMPEV_MODE` | 0 | result only | none to read | right | - |
| `CMD_JOIN_COMPLG` | 1 (is_select_team) | fields: is_select_team | 2017=2019 | right | - |
| `CMD_JOIN_COMPLG_MODE` | 0 | result only | none to read | right | - |
| `CMD_JOIN_COOP_ROOM` | 0 | World-rendered | none to read | right | - |
| `CMD_JOIN_LOBBY` | 1 (gamerelay_web_url) | World-rendered | 2017=2019 | right (World shape checked where exercised) | - |
| `CMD_JOIN_ONLINE_MODE` | 0 | result only | none to read | right | - |
| `CMD_JOIN_PESLEAGUE_COMPE` | 0 | result only | none to read | right | - |
| `CMD_JOIN_PESLEAGUE_COMPE_MODE` | 0 | result only | none to read | right | - |
| `CMD_JOIN_ROOM_NTL` | 23 | World-rendered | 2018-own (nearer 2017) | right (World shape checked where exercised) | - |
| `CMD_LEAVE_BLOCK` | 0 | result only | none to read | right | - |
| `CMD_LEAVE_CLAN` | 0 | World-rendered | none to read | right | - |
| `CMD_LEAVE_COMPEV` | 0 | result only | none to read | right | - |
| `CMD_LEAVE_COMPEV_MODE` | 0 | result only | none to read | right | - |
| `CMD_LEAVE_COMPLG` | 0 | result only | none to read | right | - |
| `CMD_LEAVE_COMPLG_MODE` | 0 | result only | none to read | right | - |
| `CMD_LEAVE_COOP_ROOM` | 0 | result only | none to read | right | - |
| `CMD_LEAVE_GAME` | 0 | result only | none to read | right | - |
| `CMD_LEAVE_LOBBY` | 0 | World-rendered | none to read | right | - |
| `CMD_LEAVE_MYCLUB_AUCTION_SCOUT_DETAIL` | 0 | result only | none to read | right | - |
| `CMD_LEAVE_ONLINE_MODE` | 0 | result only | none to read | right | - |
| `CMD_LEAVE_PESLEAGUE_COMPE` | 0 | result only | none to read | right | - |
| `CMD_LEAVE_PESLEAGUE_COMPE_MODE` | 0 | result only | none to read | right | - |
| `CMD_LEAVE_ROOM` | 0 | result only | none to read | right | - |
| `CMD_LOCK_FOLLOW_USER` | 0 | World-rendered | none to read | right | - |
| `CMD_LOGIN` | 0 | World-rendered | none to read | right | - |
| `CMD_LOGIN_TRIAL` | 0 | HTTP, JSON (asset service) | none to read | right | - |
| `CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS` | 26 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_RECV_MYCLUB_PRESENT` | 21 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_REENTRY_COMPEV` | 0 | result only | none to read | right | - |
| `CMD_REJECT_CLAN_REQUEST` | 0 | World-rendered | none to read | right | - |
| `CMD_RENT_MYCLUB_GAMEPLAYER` | 2 (gp, pes_point) | result only -> ERR_INSUFFICIENT_GP / _TENDER_GP | 2017 | right: refused for want of funds, no wallet is hosted (the refusal is the client's own result for a short balance) | - |
| `CMD_REQWATCHL_BLOCK_MATCH_LIST` | 33 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_REQWATCHL_COMPLG_MATCHLIST` | 34 | fields: list_data, list_num, list_type | 2018-own (nearer 2017) | right | - |
| `CMD_REQWATCHL_COOP_ROOM_MEMBER` | 26 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_REQWATCHL_ROOMLIST` | 59 | World-rendered -> exSubstitution unread; is_deleted unread | 2018-own (nearer 2017) | fixed | - |
| `CMD_REQWATCHL_ROOMPLAYERLIST_NTL` | 44 | World-rendered -> is_deleted unread; pname unread | 2018-own (nearer 2017) | fixed | - |
| `CMD_REQWATCH_BLOCK` | 3 (block, block_id, block_user_count) | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_REQWATCH_COMPLG_PLAYERNUM` | 1 (player_num) | fields: player_num | 2017=2019 | right | - |
| `CMD_REQWATCH_ERROR_COOP_ROOM_TO_MATCHING` | 2 (error_kind, is_error) | result only -> typed fields | 2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP` | 6 | result only -> typed fields | 2017 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_REQWATCH_ROOM_XUIDONE_LIST` | 2 (list_size, xuid_one_list) | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_REQ_GAMEADDPOINT` | 0 | result only | none to read | right | - |
| `CMD_RESET_MYCLUB_TEAM` | 0 | result only | none to read | right | - |
| `CMD_RETURN_COOP_ROOM` | 0 | result only | none to read | right | - |
| `CMD_ROLLBACK_STORE_TRANSACTION` | 0 | result only | none to read | right | - |
| `CMD_SELL_MYCLUB_COACH` | 2 (gain_gp, gp) | result only | 2017=2019 | reused | pes2017_myclub_market (PES 2017 flat agents; needs [myclub] pes2018_game_dir) |
| `CMD_SELL_MYCLUB_GAMEPLAYER` | 2 (gain_gp, gp) | result only | 2017=2019 | reused | pes2017_myclub_market (PES 2017 flat agents; needs [myclub] pes2018_game_dir) |
| `CMD_SELL_MYCLUB_SCOUT` | 2 (gain_gp, gp) | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_SEND_ABNORMALEND` | 0 | result only | none to read | right | - |
| `CMD_SEND_ALIVE` | 0 | result only | none to read | right | - |
| `CMD_SEND_ALIVEPLAYER` | 0 | result only | none to read | right | - |
| `CMD_SEND_AUTHORIZATION_CODE` | 1 (account_id) | HTTP, JSON (asset service) | 2019 | right | - |
| `CMD_SEND_COOP_ALIVE` | 0 | result only | none to read | right | - |
| `CMD_SEND_DOWNLOAD_STATS_DATA` | 0 | result only | none to read | right | - |
| `CMD_SEND_GAME_RESULT` | 0 | result only | none to read | right | - |
| `CMD_SEND_HEARTBEAT` | 0 | result only | none to read | right | - |
| `CMD_SEND_IPANDPORT_NTL` | 0 | World-rendered | none to read | right | - |
| `CMD_SEND_MATCHING_RESULT` | 0 | result only | none to read | right | - |
| `CMD_SEND_MATCH_ANALYZE` | 0 | result only | none to read | right | - |
| `CMD_SEND_MATCH_TEAM_INFO` | 0 | result only | none to read | right | - |
| `CMD_SEND_MYCLUB_LOTTERY_SKIP` | 0 | result only | none to read | right | - |
| `CMD_SEND_MYCLUB_MATCH_RATING` | 0 | result only | none to read | right | - |
| `CMD_SEND_MYCLUB_PROGRESS_STATUS` | 1 (next_status) | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | pes2021_myclub_economy (not routed) |
| `CMD_SEND_MYCLUB_READ_ACHIEVEMENTLIST` | 0 | result only | none to read | right | - |
| `CMD_SEND_NOTICE` | 0 | result only | none to read | right | - |
| `CMD_SEND_PSID` | 0 | result only | none to read | right | - |
| `CMD_SEND_STATS_DATA` | 0 | result only | none to read | right | - |
| `CMD_SEND_STORE_TRANSACTION_ERROR_INFO` | 0 | result only | none to read | right | - |
| `CMD_SEND_SYSTEM_NOTICE` | 0 | result only | none to read | right | - |
| `CMD_SEND_TAMPER_DATA` | 0 | result only | none to read | right | - |
| `CMD_SEND_TEXTCHAT` | 0 | World-rendered | none to read | right | - |
| `CMD_SEND_TRIAL_AUTHORIZATION_CODE_CLIENT` | 1 (account_id) | HTTP, JSON (asset service) | 2019 | right | - |
| `CMD_SEND_TRIAL_ID` | 0 | HTTP, JSON (asset service) | none to read | right | - |
| `CMD_SET_AVATAR` | 0 | result only | none to read | right | - |
| `CMD_SET_CLAN_SETTINGS` | 0 | World-rendered | none to read | right | - |
| `CMD_SET_COMPLG_TEAM` | 0 | result only | none to read | right | - |
| `CMD_SET_COOP_MATCH_DATA` | 0 | result only | none to read | right | - |
| `CMD_SET_COOP_MATCH_READY` | 0 | result only | none to read | right | - |
| `CMD_SET_COOP_PLAYER_GRADE` | 0 | result only | none to read | right | - |
| `CMD_SET_COOP_QUICKMATCHOPTION` | 0 | result only | none to read | right | - |
| `CMD_SET_COOP_REJECT` | 10 | World-rendered | 2018-own (nearer 2019) | right (World shape checked where exercised) | - |
| `CMD_SET_COOP_ROOM_GUEST` | 0 | result only | none to read | right | - |
| `CMD_SET_COOP_ROOM_OPTION` | 0 | result only | none to read | right | - |
| `CMD_SET_COOP_ROOM_TO_MATCHING` | 0 | result only | none to read | right | - |
| `CMD_SET_CURRENTPLAYER` | 30 | fields: band_probi, camera_probi, chat_probi, check_game_ping_max, check_lobbygame_ping_diff, curr -> current_player_id, player_id, playerid unread | 2017=2019 | fixed | - |
| `CMD_SET_DMM_NOTIFICATION_READ` | 0 | result only | none to read | right | - |
| `CMD_SET_GAMEENV` | 0 | result only | none to read | right | - |
| `CMD_SET_GAMEMEMBER` | 0 | result only | none to read | right | - |
| `CMD_SET_GAMEMEMBERENV` | 0 | result only | none to read | right | - |
| `CMD_SET_GAMEPLAN` | 0 | result only | none to read | right | - |
| `CMD_SET_GAMEPLAYER_PLAYTIME` | 0 | result only | none to read | right | - |
| `CMD_SET_GAMERELAY_CHECK_RES` | 0 | result only | none to read | right | - |
| `CMD_SET_GAMERELAY_ERROR` | 0 | result only | none to read | right | - |
| `CMD_SET_GAMERELAY_MATCH_QUALITY` | 0 | result only | none to read | right | - |
| `CMD_SET_GAMERELAY_QUALITY` | 0 | result only | none to read | right | - |
| `CMD_SET_GAMETEAM` | 0 | result only | none to read | right | - |
| `CMD_SET_GP_ACHIEVEMENT` | 2 (all_achievement_bit_array, all_gp) | result only -> all_gp, all_achievement_bit_array | 2017=2019 | fixed: bits merged and kept, GP 0 | - |
| `CMD_SET_GUEST` | 0 | World-rendered | none to read | right | - |
| `CMD_SET_KONAMIID_EULA_AGREEMENT` | 0 | HTTP, JSON (asset service) | none to read | right | - |
| `CMD_SET_LANGUAGE` | 0 | result only | none to read | right | - |
| `CMD_SET_MATCHREJECTPID` | 0 | World-rendered | none to read | right | - |
| `CMD_SET_MYCLUB_ACHIEVEMENT` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_CLOUD_SQUAD` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_COOP_MEMBER_LIST` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_HOMETOWN` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_MAIN_SQUAD` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_PLAYER_NUMBER_FIXATION` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_PROTECTED_DISABLE` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_PROTECTED_ENABLE` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_SQUAD_COACH` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_SQUAD_GAMEPLAN` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_SQUAD_GAMEPLAYER` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_SQUAD_NAME` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_TEAM_BASE` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_TEAM_NAME` | 0 | result only | none to read | right | - |
| `CMD_SET_MYCLUB_VSCOM_GAMERESULT` | 28 | result only -> card catalogue (Gen::Pes2018) | 2018-own (nearer 2017) | fixed | - |
| `CMD_SET_MYCLUB_WISHLIST_AT_TOP` | 0 | result only | none to read | right | - |
| `CMD_SET_MYPES` | 0 | result only | none to read | right | - |
| `CMD_SET_PLATFORM_SESSION` | 0 | result only | none to read | right | - |
| `CMD_SET_PLAYERPROFILE` | 3 (error_favorite_player, error_favorite_team, error_intro) | World-rendered | 2017=2019 | right (World shape checked where exercised) | - |
| `CMD_SET_POSITION_RATING` | 0 | result only | none to read | right | - |
| `CMD_SET_QUICKMATCHOPTION` | 0 | result only | none to read | right | - |
| `CMD_SET_ROLE_RATING` | 0 | result only | none to read | right | - |
| `CMD_SET_ROOM_OPTION` | 0 | World-rendered | none to read | right | - |
| `CMD_SET_XSESSION` | 0 | CONSOLE, not sent on PC: Xbox Live session; console only | none to read | not a PC server command | - |
| `CMD_START_COOP_GROUP_MATCHING` | 0 | result only | none to read | right | - |
| `CMD_START_COOP_MATCHING` | 0 | result only | none to read | right | - |
| `CMD_START_COOP_VSCOM_OPPONENT` | 0 | result only | none to read | right | - |
| `CMD_START_MATCHING` | 0 | World-rendered | none to read | right | - |
| `CMD_START_STEAM_STORE` | 1 (orderid) | HTTP, JSON (asset service) | 2017=2019 | right | - |
| `CMD_START_STORE_TRANSACTION` | 1 (transaction_id) | result only -> typed fields | 2017=2019 | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_SYNC_COMPEV_PROGRESS` | 0 | result only | none to read | right | - |
| `CMD_TENDER_MYCLUB_AUCTION_SCOUT` | 23 | result only -> ERR_INSUFFICIENT_GP / _TENDER_GP | 2018-own (nearer 2017) | right: refused for want of funds, no wallet is hosted (the refusal is the client's own result for a short balance) | - |
| `CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION` | 23 | result only -> ERR_INSUFFICIENT_GP / _TENDER_GP | 2018-own (nearer 2019) | right: refused for want of funds, no wallet is hosted (the refusal is the client's own result for a short balance) | - |
| `CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION_CANCEL` | 24 | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_UPDATE_MYCLUB_COACH_CONTRACT` | 2 (contract_term, next_norma) | result only | 2017=2019 | reused | pes2017_myclub_market (PES 2017 flat agents; needs [myclub] pes2018_game_dir) |
| `CMD_USE_MYCLUB_ADAPTABILITY_RATE_ITEM` | 31 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_USE_MYCLUB_AGENT` | 68 | result only | 2018-own (nearer 2017) | reused | pes2017_myclub_market (PES 2017 flat agents; needs [myclub] pes2018_game_dir) |
| `CMD_USE_MYCLUB_ITEM_RECOVERY` | 1 (pes_point) | result only -> ERR_INSUFFICIENT_GP / _TENDER_GP | 2017=2019 | right: refused for want of funds, no wallet is hosted (the refusal is the client's own result for a short balance) | - |
| `CMD_USE_MYCLUB_MANAGEMENT_ITEM` | 31 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_USE_MYCLUB_SPECIAL_TRAINING_COACH_ITEM` | 38 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_USE_MYCLUB_STAFF` | 38 | result only -> typed fields | 2018-own (nearer 2019) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_USE_MYCLUB_TACTICAL_TRAINING` | 47 | result only -> typed fields | 2018-own (nearer 2017) | fixed: every top-level field in its type, 0 and empty where the feature is not hosted | - |
| `CMD_WATCH_BREAKUP_COOP_ROOM` | 0 | result only | none to read | right | - |
| `CMD_WATCH_CHECK_ALIVE_PLAYER` | 0 | result only | none to read | right | - |
| `CMD_WATCH_COMPLG_ABORT` | 0 | result only | none to read | right | - |
| `CMD_WATCH_COMPLG_END` | 3 (end_kind, is_disqualified, my_last_result) | result only -> typed fields | 2017=2019 | fixed: typed fields; a server push or subscription nothing here triggers (INFERRED: the client never sends it as a request) | - |
| `CMD_WATCH_COMPLG_END_MATCH` | 5 (end_kind, is_degradeNum, is_draw, is_pk, win_pid) | result only -> typed fields | 2017=2019 | fixed: typed fields; a server push or subscription nothing here triggers (INFERRED: the client never sends it as a request) | - |
| `CMD_WATCH_COMPLG_END_PRE` | 1 (is_pre_end) | result only -> typed fields | 2017=2019 | fixed: typed fields; a server push or subscription nothing here triggers (INFERRED: the client never sends it as a request) | - |
| `CMD_WATCH_COMPLG_MATCH_START` | 2 (is_match_start, time_limit) | result only -> typed fields | 2017=2019 | fixed: typed fields; a server push or subscription nothing here triggers (INFERRED: the client never sends it as a request) | - |
| `CMD_WATCH_COMPLG_MATCH_START_TIME` | 2 (is_waiting_time, match_start_time) | result only -> typed fields | 2017=2019 | fixed: typed fields; a server push or subscription nothing here triggers (INFERRED: the client never sends it as a request) | - |
| `CMD_WATCH_COOP_GROUP_MATCHING` | 71 | result only | 2018-own (nearer 2019) | reused, push rendered through the PES 2018 profile in tests/pes2018_reuse.rs | World push, shared pes2021_world/pes2021_coop |
| `CMD_WATCH_COOP_MATCHING` | 74 | result only | 2018-own (nearer 2019) | reused, push rendered through the PES 2018 profile in tests/pes2018_reuse.rs | World push, shared pes2021_world/pes2021_coop |
| `CMD_WATCH_COOP_MATCHING_CONDITION` | 6 | result only -> typed fields | 2019 | fixed: typed fields; a server push or subscription nothing here triggers (INFERRED: the client never sends it as a request) | - |
| `CMD_WATCH_COOP_ROOM_OPTION` | 34 | result only | 2018-own (nearer 2019) | reused, push rendered through the PES 2018 profile in tests/pes2018_reuse.rs | World push, shared pes2021_world/pes2021_coop |
| `CMD_WATCH_COOP_ROOM_TO_MATCHING_MEMBER` | 1 (player_index_list) | result only | 2019 | reused, push; not exercised here | World push, shared pes2021_world/pes2021_coop |
| `CMD_WATCH_COOP_VSCOM_OPPONENT` | 38 | result only | 2018-own (nearer 2019) | reused, push; not exercised here | World push, shared pes2021_world/pes2021_coop |
| `CMD_WATCH_DECIDE_GAMEENV` | 9 | result only | 2017=2019 | reused, push; not exercised here | World push, shared pes2021_world/pes2021_coop |
| `CMD_WATCH_ENTRY_GAME` | 5 (entryNum, entry_count, entrygame, gameNum, pid) | World-rendered | 2017=2019 | right (exercised) | - |
| `CMD_WATCH_ERROR_COOP_ROOM_TO_MATCHING` | 2 (error_kind, is_error) | result only -> typed fields | 2018-own (nearer neither) | fixed: typed fields; a server push or subscription nothing here triggers (INFERRED: the client never sends it as a request) | - |
| `CMD_WATCH_GAMEADDPOINT` | 29 | result only | 2018-own (nearer 2017) | reused, push rendered through the PES 2018 profile in tests/pes2018_reuse.rs | World push, shared pes2021_world/pes2021_coop |
| `CMD_WATCH_GAMERELAY_CHECK_RES` | 1 (error_code) | result only | 2017=2019 | reused, push rendered through the PES 2018 profile in tests/pes2018_reuse.rs | World push, shared pes2021_world/pes2021_coop |
| `CMD_WATCH_MATCHING` | 67 | World-rendered -> is_entry_weekly_myclub unread; is_same_group_match unread; skill_rank unread; weekly_point unread | 2018-own (nearer 2017) | fixed | - |
| `CMD_WATCH_MATCHING_CONDITION` | 4 (manner_max, manner_min, rating_max, rating_min) | result only -> typed fields | 2017=2019 | fixed: typed fields; a server push or subscription nothing here triggers (INFERRED: the client never sends it as a request) | - |
| `CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL` | 12 | result only -> typed fields | 2019 | fixed: typed fields; a server push or subscription nothing here triggers (INFERRED: the client never sends it as a request) | - |
| `CMD_WATCH_NOTICE` | 1 (data) | result only | 2017=2019 | reused, push rendered through the PES 2018 profile in tests/pes2018_reuse.rs | World push, shared pes2021_world/pes2021_coop |
| `CMD_WATCH_ROOMSTATE` | 4 (event, owner_pid, password, state) | result only | 2017=2019 | reused, push; not exercised here | World push, shared pes2021_world/pes2021_coop |
| `CMD_WATCH_SERVERMATCHEND` | 1 (limit_time) | result only -> typed fields | 2017=2019 | fixed: typed fields; a server push or subscription nothing here triggers (INFERRED: the client never sends it as a request) | - |
| `CMD_WATCH_SYSTEM_NOTICE` | 1 (data) | result only | 2017=2019 | reused, push rendered through the PES 2018 profile in tests/pes2018_reuse.rs | World push, shared pes2021_world/pes2021_coop |
| `CMD_WATCH_TEXTCHAT` | 4 (channel, from_pid, name, statement) | World-rendered | 2017=2019 | right (exercised) | - |

## Counts

380 commands in PES 2018's schema: 2 are not PC server commands. Of the 138 once marked `open: defaults`, 40 are served by a
neighbour's handler on the shared code and 98 keep the acknowledgement. The earlier label came from a run with no
schedule, no card catalogue and no saved settings; those handlers were already answering PES 2018 once configured.

Reused (40), by group, with the test that runs it through the PES 2018 profile:

| Group | Commands | Handler | Test |
|---|---|---|---|
| Card market, agents, managers | 12 | `pes2017_myclub_market` | `tests/pes2017_myclub_market.rs` (Gen::Pes2018 added) |
| myClub squads and store flag | 5 | `pes2021_myclub` | `tests/pes2018_myclub.rs` |
| Events and eFootball League | 9 | `pes2021_events` | `tests/pes2018_reuse.rs` |
| Saved settings read back | 3 | `pes2021_settings` | `tests/pes2018_reuse.rs` |
| World pushes | 11 (7 rendered in tests) | `pes2021_world`, `pes2021_coop` | `tests/pes2018_reuse.rs` |

Code changed for this: PES 2018's market agents were built in PES 2019's shape (nested tile, no buy command), but its
schema lists `CMD_BUY_MYCLUB_MARKET_AGENT`, flat tiles and a `gameplayer` reply to the use command (READ), which is PES
2017's, so `Gen::flat_agents` now covers both. `CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE` (`is_get`) is answered from the
market list and the held managers. `CMD_GET_PESLEAGUE_MAINMENU_INFO` answers `division` and `new_result` for PES 2018,
whose schema reads the same names as PES 2020 and PES 2021 (INFERRED semantics, as there).

The 98 left at the acknowledgement, after `crates/pes-era-keyvalue/src/pes2018_features.rs`: none. Every one of them reads
fields, so none is "reads nothing", and none is a command the client is known never to send as a request except the
pushes below. By outcome:

| Outcome | Commands | Where |
|---|---|---|
| Typed reply: every top-level field the decoder reads, 0 and empty where the feature is not hosted | 88 | `pes2018_features::SHAPES` |
| Refused for want of funds (no wallet hosted), as the myClub handler already did | 6 | `pes2021_myclub::spend_refusal_of` |
| Typed reply for a server push that nothing here triggers (`CMD_WATCH_*`; INFERRED, the client does not send these as requests) | 10 (counted in the 88) | same |
| Player data kept: `CMD_GET_QUICKMATCHOPTION` (the six filters `CMD_SET_QUICKMATCHOPTION` sent), `CMD_SET_GP_ACHIEVEMENT` (bits merged and kept, GP 0) | 2 | `pes2018_features`, `pes2021_settings` |
| Served by an existing handler that has nothing to send until configured: `CMD_GET_INFOBODY` (announcements), `CMD_GET_DMM_ONLINE_NEWS` (`online_news`) | 2 | `pes2021_news`, `pes2021_menu` |

Of the typed replies, what is INFERRED: which of a decoder's names sit at the top level and which inside a record or list
element (the extractor lists a container first and its members after), and every default value (CHOSEN). Real content
would need: the myClub economy and market (PES 2021's wallet and catalogue send PES 2021 cards, so the wallet-spending
commands stay refused and the lists empty), the auction house and scouts (PES 2021 only), competition rooms of the PES
2013 kind (`CMD_GET_COMPLG_*`, `CMD_WATCH_COMPLG_*`), PES League rewards and qualification, and per-player statistics
(`CMD_GET_HEROSTATS`, the position and role ratings, `CMD_GET_OFTEN_USED_TEAM_LIST`), which the World does not tally for
this title yet.

Earlier count, before this change: 221 right and 19 fixed (`CMD_SET_CURRENTPLAYER`, `CMD_GET_SERVER_ENV`,
`CMD_REQWATCHL_ROOMLIST`, `CMD_REQWATCHL_ROOMPLAYERLIST_NTL`, `CMD_WATCH_MATCHING`, the two co-op settings reads, and
twelve myClub commands from the card catalogue). Of the 221, 140 read nothing beyond the envelope, 24 are HTTP commands
answered as JSON, and 57 read fields and are answered from the World or with a typed reply.
