# PES 2010 to PES 2012: communities, competition leagues and Master League

Which `COMMU_*`, `COMPLG_*` and `ML_*` commands each earlier client has, set
against PES 2013's, and which of them the PES 2013 handlers now serve.

## Evidence and its limit

READ: each client's command names and request keys, from
`corpus/pes2010/reference/message-table.txt`, `corpus/pes2011/reference/message-table.txt`
and `corpus/pes2012/reference/message-table.txt` (every send site's literal keys), and for PES 2012 the
names-only list in `corpus/pes2012/reference/command-names.txt`. PES 2013's side is
`corpus/pes2013/reference/command-schema.txt`.

NOT READ: any earlier title's reply parser. Only requests can be compared. A reply the
PES 2013 handlers send to these clients is PES 2013's shape and is INFERRED to be accepted,
so the commands are reported `Partial` and need a client run to settle. The 2013 schema file
itself lists request fields as the literal keys of the send site, so a command whose record
is built by a helper (for example `CMD_SET_COMPLG_TEAM`, which shows no keys in any title) cannot
be compared and is left out.

## Classes

- identical: same keys, same shapes as PES 2013's request.
- subset: the title sends fewer keys than PES 2013 and nothing else. Enabled only where the
  handler never reads the missing key (`UNREAD_2013_ONLY` in
  `crates/pes-era-keyvalue/src/pes2010_2012_community.rs`, which a test checks).
- differs: the title sends a key PES 2013 does not, or a key with another shape. Not enabled.
- absent in 2013: PES 2013 has no such command (the earlier titles' community leagues, versus
  views, topic comments and the like), or PES 2013 uses another name. Not enabled.
- unread: the name is in the image and nothing reads its keys.

The title's own COMMU commands that are absent or differ show the real gap: PES 2010 to 2012
have community leagues (`CMD_*_COMMU_LEAGUE*`), community-versus matches and topic boards that
PES 2013 removed, and PES 2013's home city, contribution and ranking commands are not in them.
Serving those needs the earlier clients' reply parsers read first.

## What is served

`Pes2013Commu::enabled_for(title, ..)` and `Pes2013Compe::enabled_for(title)` bind the
handlers for PES 2010, 2011 and 2012 with a per-title allow list
(`crates/pes-era-keyvalue/src/pes2010_2012_community.rs`). Every other command of those
handlers is left alone for these titles and keeps the catalog default. The Master League
handler was already bound for all four titles and reads its request fields by name, so it
needs no list. Its replies are PES 2013's, unread for PES 2011 and 2012 (PES 2010 has no
Master League).

Tests: `pes2010_2012_community::tests` (unit) check each listed command's request against
PES 2013's schema, that the handlers take it, and that unlisted commands are untouched.
`tests/pes2010_2012_community.rs` runs the kind list, competition list, join, own entry and
leave, and the joined-community list, through the whole lobby chain and a World for each
title, with requests built from that title's message table.

## Client acceptance

`docs/titles.md` marks communities and Master League as tested on a retail client for PES 2011 and PES 2012 and Master League as tested for PES 2010; communities and cups are n/a for PES 2010 there. `docs/coverage.md` has the per-feature rows.

## PES 2010

| Group | Commands | Identical | Subset | Differs | Absent in 2013 | Unread |
|---|---|---|---|---|---|---|
| COMMU | 43 | 9 | 1 | 4 | 29 | 0 |
| COMPLG | 23 | 17 | 4 | 0 | 2 | 0 |
| ML | 0 | 0 | 0 | 0 | 0 | 0 |

| Command | Class | Request fields (title vs 2013) | Served |
|---|---|---|---|
| CMD_APPLY_COMMU_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_CANCEL_COMMU_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_CREATE_COMMU | differs | only 2010: invite_only. only 2013: commu_card_open_level. | catalog default |
| CMD_CREATE_COMMU_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_DEL_COMMU | identical | no fields | catalog default |
| CMD_DEL_COMMU_LEAGUEMEMBER | absent in 2013 | 2013 has no such command | catalog default |
| CMD_DEL_COMMU_MEMBER | differs | only 2010: commu_id. | catalog default |
| CMD_END_COMMU_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_ENTRY_COMMU_LEAGUECELL | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_ASSISTRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_COMPERANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_COMPERESULT | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_GOALRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_INFO | identical | commu_id | enabled (Partial) |
| CMD_GET_COMMU_LEAGUEENTRYCELLINFO | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_LEAGUELIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_MEMBERRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_MEMBERSRESULTS | identical | pid | catalog default |
| CMD_GET_COMMU_MEMBERSRESULTS_VS | differs | only 2010: base_pid. only 2013: pid. | catalog default |
| CMD_GET_COMMU_PASTLEAGUELIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_PASTLEAGUERESULT | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAM | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAMLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAMRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAMRESULTS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAMRESULTS_VS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMPLG_ASSISTRANKING | identical | compe_id, get_count, get_pid, start_rank | enabled (Partial) |
| CMD_GET_COMPLG_COMMENDATION_DATA | identical | compe_id | enabled (Partial) |
| CMD_GET_COMPLG_GOALRANKING | identical | compe_id, get_count, get_pid, start_rank | enabled (Partial) |
| CMD_GET_COMPLG_INFO | identical | compe_id | enabled (Partial) |
| CMD_GET_COMPLG_KIND_LIST | subset | only 2013: compe_mode. | enabled (Partial) |
| CMD_GET_COMPLG_LIST | subset | only 2013: compe_mode. | enabled (Partial) |
| CMD_GET_COMPLG_MYENTRY_COMPEID | identical | no fields | enabled (Partial) |
| CMD_GET_COMPLG_MYRESULTS | identical | no fields | enabled (Partial) |
| CMD_GET_COMPLG_PLAYOFF_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMPLG_PLAYOFF_PLAY_OK | identical | has_guestplayer | catalog default |
| CMD_GET_COMPLG_PLAYOFF_RESULTS | identical | compe_id | enabled (Partial) |
| CMD_GET_COMPLG_PRE_RESULTS | identical | compe_id, get_cl_pid, get_count, get_pid, start_rank | enabled (Partial) |
| CMD_GET_COMPLG_TEAM_DATA | identical | pid | enabled (Partial) |
| CMD_GET_COMPLG_TITLEHOLDER | subset | only 2013: is_ml_compe. | enabled (Partial) |
| CMD_GET_COMPLG_TOURNAMENT | identical | compe_id | enabled (Partial) |
| CMD_GET_JOINEDCOMMULIST | identical | no fields | enabled (Partial) |
| CMD_JOIN_COMMU | identical | commu_id, password | enabled (Partial) |
| CMD_JOIN_COMMU_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_JOIN_COMPLG | subset | only 2013: is_entry. | enabled (Partial) |
| CMD_LEAVE_COMMU_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_LEAVE_COMPLG | identical | no fields | enabled (Partial) |
| CMD_REPLY_COMMU_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_RESET_CURRENT_COMMU | identical | no fields | enabled (Partial) |
| CMD_SEARCH_COMMU | subset | only 2013: commu_division, commu_rank, index, sort_kind, sort_order. | catalog default |
| CMD_SET_COMMU_MATCHINFO | identical | possession_average_a, possession_average_h, shot_a, shot_h, suffer_shot_a, suffer_shot_h | catalog default |
| CMD_SET_COMMU_OPTION | differs | only 2010: commu_name, invite_only. only 2013: commu_card_open_level, commu_id. | catalog default |
| CMD_SET_COMMU_TEAM | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SET_COMPLG_TEAM | identical | no fields | catalog default |
| CMD_SET_CURRENT_COMMU | identical | commu_id | enabled (Partial) |
| CMD_WATCH_COMMU_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMMU_MATCHLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMMU_MATCH_WAITING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMMU_MEMBERLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMMU_PLAYABLEMATCHLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMPLG_END | identical | no fields | catalog default |
| CMD_WATCH_COMPLG_END_MATCH | identical | no fields | catalog default |
| CMD_WATCH_COMPLG_MATCHLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMPLG_MATCHNOTICE | identical | no fields | catalog default |
| CMD_WATCH_COMPLG_MATCH_START | identical | no fields | catalog default |
| CMD_WITHDRAW_COMMU | identical | commu_id | catalog default |

## PES 2011

| Group | Commands | Identical | Subset | Differs | Absent in 2013 | Unread |
|---|---|---|---|---|---|---|
| COMMU | 45 | 9 | 0 | 5 | 31 | 0 |
| COMPLG | 28 | 22 | 4 | 0 | 2 | 0 |
| ML | 43 | 7 | 16 | 2 | 18 | 0 |

| Command | Class | Request fields (title vs 2013) | Served |
|---|---|---|---|
| CMD_ACK_ML_MARKET_PRICE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_ADD_ML_MARKET_CHECKLIST | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_APPLY_COMMU_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_BUY_ML_MARKET_GAMEPLAYER | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_CANCEL_COMMU_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_CREATE_COMMU | differs | only 2011: end_time, invite_only, start_time, week. only 2013: commu_card_open_level. | catalog default |
| CMD_CREATE_COMMU_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_CREATE_ML_MYTEAM | differs | only 2011: stadium_id. only 2013: pid. | ML handler (all four titles) |
| CMD_DELETE_ML_MARKET_CHECKLIST | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_DEL_COMMU | identical | no fields | catalog default |
| CMD_DEL_COMMU_LEAGUEMEMBER | absent in 2013 | 2013 has no such command | catalog default |
| CMD_DEL_COMMU_MEMBER | differs | only 2011: commu_id. | catalog default |
| CMD_END_COMMU_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_ENTRY_COMMU_LEAGUECELL | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_ASSISTRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_COMPERANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_COMPERESULT | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_GOALRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_INFO | identical | commu_id | enabled (Partial) |
| CMD_GET_COMMU_LEAGUEENTRYCELLINFO | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_LEAGUELIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_MEMBERRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_MEMBERSRESULTS | identical | pid | catalog default |
| CMD_GET_COMMU_MEMBERSRESULTS_VS | differs | only 2011: base_pid. only 2013: pid. | catalog default |
| CMD_GET_COMMU_PASTLEAGUELIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_PASTLEAGUERESULT | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAM | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAMLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAMRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAMRESULTS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAMRESULTS_VS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMPLG_ASSISTRANKING | identical | compe_id, get_count, get_pid, start_rank | enabled (Partial) |
| CMD_GET_COMPLG_COMMENDATION_DATA | subset | only 2013: compe_id. | catalog default |
| CMD_GET_COMPLG_DIGESTLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMPLG_GOALRANKING | identical | compe_id, get_count, get_pid, start_rank | enabled (Partial) |
| CMD_GET_COMPLG_INFO | identical | compe_id | enabled (Partial) |
| CMD_GET_COMPLG_KIND_LIST | subset | only 2013: compe_mode. | enabled (Partial) |
| CMD_GET_COMPLG_LIST | identical | compe_kind, compe_list_kind, compe_mode | enabled (Partial) |
| CMD_GET_COMPLG_MATCH_START_TIME | subset | only 2013: compe_id. | enabled (Partial) |
| CMD_GET_COMPLG_MYENTRY_COMPEID | identical | no fields | enabled (Partial) |
| CMD_GET_COMPLG_MYRESULTS | identical | no fields | enabled (Partial) |
| CMD_GET_COMPLG_PLAYOFF_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMPLG_PLAYOFF_PLAY_OK | identical | has_guestplayer | catalog default |
| CMD_GET_COMPLG_PLAYOFF_RESULTS | identical | compe_id | enabled (Partial) |
| CMD_GET_COMPLG_PRE_RESULTS | identical | compe_id, get_cl_pid, get_count, get_pid, start_rank | enabled (Partial) |
| CMD_GET_COMPLG_TEAMRANKING | identical | compe_id | enabled (Partial) |
| CMD_GET_COMPLG_TEAM_DATA | identical | pid | enabled (Partial) |
| CMD_GET_COMPLG_TITLEHOLDER | identical | is_ml_compe | enabled (Partial) |
| CMD_GET_COMPLG_TOURNAMENT | identical | compe_id | enabled (Partial) |
| CMD_GET_JOINEDCOMMULIST | identical | no fields | enabled (Partial) |
| CMD_GET_ML_COMPE_PRIZE | identical | no fields | ML handler (all four titles) |
| CMD_GET_ML_DIVISION | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_DIVISIONRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_DIVISIONRANKING_BYID | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_DIVISIONUPDATE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_EVENTLIST | identical | lang, pid | ML handler (all four titles) |
| CMD_GET_ML_GAMEPLAN | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_GAMERESULTS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_MARKET_CHECKLIST | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_ML_MARKET_GAINRANKING | identical | no fields | catalog default |
| CMD_GET_ML_MARKET_GAMEPLAYERPRICEHISTORY | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_MARKET_POPULARRANKING | identical | no fields | catalog default |
| CMD_GET_ML_MARKET_PRICERANKING | identical | no fields | catalog default |
| CMD_GET_ML_MATCHEXPENSE | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_ML_MATCHINCOME_INFO | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_ML_MATCHRECORD | identical | pid | ML handler (all four titles) |
| CMD_GET_ML_MYRANKING | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_ML_MYTEAM | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_ML_MYTEAM_GAMEPLAYERLIST | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_ML_MYTEAM_GAMEPLAYERLIST_OLD | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_MYTEAM_HISTORY | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_NEWS_LIST | subset | only 2013: news_type. | ML handler (all four titles) |
| CMD_GET_ML_RANKING | subset | only 2013: pid. | catalog default |
| CMD_GET_ML_RANKING_BYID | identical | pid, rankall_kind | catalog default |
| CMD_GET_ML_REGULAREVENTLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_TRADEHISTORY | absent in 2013 | 2013 has no such command | catalog default |
| CMD_JOIN_COMMU | identical | commu_id, password | enabled (Partial) |
| CMD_JOIN_COMMU_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_JOIN_COMPLG | subset | only 2013: is_entry. | enabled (Partial) |
| CMD_LEAVE_COMMU_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_LEAVE_COMPLG | identical | no fields | enabled (Partial) |
| CMD_REPLY_COMMU_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCHL_COMMU_COMPEMEMBERLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCHL_COMMU_MATCHLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCHL_COMMU_MEMBERLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCHL_COMPLG_MATCHLIST | identical | no fields | enabled (Partial) |
| CMD_REQWATCH_COMPLG_PLAYERNUM | identical | no fields | enabled (Partial) |
| CMD_REQWATCH_ML_MARKET_PRICE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_RESET_CURRENT_COMMU | identical | no fields | enabled (Partial) |
| CMD_RESET_ML_MYTEAM | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_SEARCH_COMMU | differs | only 2011: active_time, week. only 2013: commu_division, commu_rank, sort_kind, sort_order. | catalog default |
| CMD_SEARCH_COMMU_BYRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SEARCH_ML_ALL | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SEARCH_ML_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SEARCH_ML_NATIONAL | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SELL_ML_MARKET_GAMEPLAYER | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_SEND_ML_GAMEPLAYERS | differs | only 2013: pid, possession_average_a, possession_average_h, shot_a, shot_h, suffer_shot_a, suffer_shot_h. type differs: gameplayer_id_list. | ML handler (all four titles) |
| CMD_SET_COMMU_MATCHINFO | identical | possession_average_a, possession_average_h, shot_a, shot_h, suffer_shot_a, suffer_shot_h | catalog default |
| CMD_SET_COMMU_OPTION | differs | only 2011: commu_name, end_time, invite_only, start_time, week. only 2013: commu_card_open_level, commu_id. | catalog default |
| CMD_SET_COMMU_TEAM | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SET_COMPLG_TEAM | identical | no fields | catalog default |
| CMD_SET_CURRENT_COMMU | identical | commu_id | enabled (Partial) |
| CMD_SET_ML_GAMEPLAN | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SET_ML_MYTEAM_BASE | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_SET_ML_MYTEAM_NAME | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_SET_ML_MYTEAM_UNIFORMNUMBER | subset | only 2013: gameplayer_id, pid, uniform_number. | ML handler (all four titles) |
| CMD_SET_ML_NEWS_COMMENT | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMMU_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMMU_MATCH_WAITING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMPLG_END | identical | no fields | catalog default |
| CMD_WATCH_COMPLG_END_MATCH | identical | no fields | catalog default |
| CMD_WATCH_COMPLG_MATCHNOTICE | identical | no fields | catalog default |
| CMD_WATCH_COMPLG_MATCH_START | identical | no fields | catalog default |
| CMD_WATCH_COMPLG_MATCH_START_TIME | identical | no fields | catalog default |
| CMD_WITHDRAW_COMMU | identical | commu_id | catalog default |

## PES 2012

| Group | Commands | Identical | Subset | Differs | Absent in 2013 | Unread |
|---|---|---|---|---|---|---|
| COMMU | 76 | 12 | 0 | 7 | 57 | 0 |
| COMPLG | 34 | 27 | 1 | 0 | 6 | 0 |
| ML | 58 | 9 | 19 | 2 | 28 | 0 |

| Command | Class | Request fields (title vs 2013) | Served |
|---|---|---|---|
| CMD_ACK_ML_MARKET_PRICE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_ADD_COMMU_TOPIC_COMMENT | absent in 2013 | 2013 has no such command | catalog default |
| CMD_ADD_COMPLG_RESULTS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_ADD_ML_EVENT_COMPE_TEST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_ADD_ML_MARKET_CHECKLIST | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_APPLY_COMMU_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_APPLY_COMMU_VERSUSMATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_BUY_ML_MARKET_GAMEPLAYER | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_CANCEL_COMMU_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_CANCEL_COMMU_VERSUSMATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_CREATE_COMMU | differs | only 2012: end_time, invite_only, start_time, week. only 2013: commu_card_open_level. | catalog default |
| CMD_CREATE_COMMU_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_CREATE_COMMU_TOPIC | absent in 2013 | 2013 has no such command | catalog default |
| CMD_CREATE_COMPLG | absent in 2013 | 2013 has no such command | catalog default |
| CMD_CREATE_ML_MYTEAM | differs | only 2012: stadium_id. only 2013: pid. | ML handler (all four titles) |
| CMD_DECIDE_ML_MYTEAM_PLAYER | absent in 2013 | 2013 has no such command | catalog default |
| CMD_DELETE_ML_MARKET_CHECKLIST | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_DELETE_ML_MYTEAM | absent in 2013 | 2013 has no such command | catalog default |
| CMD_DEL_COMMU | identical | no fields | catalog default |
| CMD_DEL_COMMU_LEAGUEMEMBER | absent in 2013 | 2013 has no such command | catalog default |
| CMD_DEL_COMMU_MEMBER | differs | only 2012: commu_id. | catalog default |
| CMD_DEL_COMMU_TOPIC | absent in 2013 | 2013 has no such command | catalog default |
| CMD_DEL_COMMU_TOPIC_COMMENT | absent in 2013 | 2013 has no such command | catalog default |
| CMD_END_COMMU_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_ENTRY_COMMU_LEAGUECELL | absent in 2013 | 2013 has no such command | catalog default |
| CMD_EXTEND_ML_MARKET_GAMEPLAYER | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_COMMU_ASSISTRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_CARD | differs | only 2012: pid. only 2013: plist. | catalog default |
| CMD_GET_COMMU_CARDLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_COMPERANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_COMPERESULT | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_GOALRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_INDUCEMENT | identical | no fields | catalog default |
| CMD_GET_COMMU_INFO | identical | commu_id | enabled (Partial) |
| CMD_GET_COMMU_LEAGUEENTRYCELLINFO | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_LEAGUELIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_LEAGUE_MEMBER_COUNT | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_MEMBERLIST | identical | commu_id, index | enabled (Partial) |
| CMD_GET_COMMU_MEMBERRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_MEMBERSRESULTS | identical | pid | catalog default |
| CMD_GET_COMMU_MEMBERSRESULTS_VS | differs | only 2012: base_pid. only 2013: pid. | catalog default |
| CMD_GET_COMMU_MODE_COUNT_INFO | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_PASTLEAGUELIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_PASTLEAGUERESULT | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_RANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAM | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAMLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAMRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAMRESULTS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TEAMRESULTS_VS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TOPIC_COMMENT | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_TOPIC_LIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_VERSUSCOMMU_HISTORY | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_VERSUSRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_VERSUSRESULTS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_VERSUSRESULTS_VS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMMU_VERSUS_CURRENTCOMMURANK | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMPLG_ASSISTRANKING | identical | compe_id, get_count, get_pid, start_rank | enabled (Partial) |
| CMD_GET_COMPLG_COMMENDATION_DATA | identical | compe_id | enabled (Partial) |
| CMD_GET_COMPLG_DIGESTLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMPLG_GOALRANKING | identical | compe_id, get_count, get_pid, start_rank | enabled (Partial) |
| CMD_GET_COMPLG_INFO | identical | compe_id | enabled (Partial) |
| CMD_GET_COMPLG_KIND_LIST | identical | compe_mode | enabled (Partial) |
| CMD_GET_COMPLG_LIST | identical | compe_kind, compe_list_kind, compe_mode | enabled (Partial) |
| CMD_GET_COMPLG_MATCH_START_TIME | identical | compe_id | enabled (Partial) |
| CMD_GET_COMPLG_MYENTRY_COMPEID | identical | no fields | enabled (Partial) |
| CMD_GET_COMPLG_MYRESULTS | identical | no fields | enabled (Partial) |
| CMD_GET_COMPLG_PLAYOFF_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_COMPLG_PLAYOFF_PLAY_OK | identical | has_guestplayer | catalog default |
| CMD_GET_COMPLG_PLAYOFF_RESULTS | identical | compe_id | enabled (Partial) |
| CMD_GET_COMPLG_PRE_RESULTS | identical | compe_id, get_cl_pid, get_count, get_pid, start_rank | enabled (Partial) |
| CMD_GET_COMPLG_TEAMRANKING | identical | compe_id | enabled (Partial) |
| CMD_GET_COMPLG_TEAM_DATA | identical | pid | enabled (Partial) |
| CMD_GET_COMPLG_TITLEHOLDER | identical | is_ml_compe | enabled (Partial) |
| CMD_GET_COMPLG_TOURNAMENT | identical | compe_id | enabled (Partial) |
| CMD_GET_JOINEDCOMMULIST | identical | no fields | enabled (Partial) |
| CMD_GET_ML_COMPE_GAMEPLAYERLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_COMPE_PRIZE | identical | no fields | ML handler (all four titles) |
| CMD_GET_ML_DIVISION | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_DIVISIONRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_DIVISIONRANKING_BYID | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_DIVISIONUPDATE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_EVENTLIST | identical | lang, pid | ML handler (all four titles) |
| CMD_GET_ML_GAMERESULTS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_MARKET_CHECKLIST | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_ML_MARKET_ENV | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_MARKET_GAINRANKING | identical | no fields | catalog default |
| CMD_GET_ML_MARKET_GAMEPLAYERHISTORY | identical | gameplayer_id | catalog default |
| CMD_GET_ML_MARKET_POPULARRANKING | identical | no fields | catalog default |
| CMD_GET_ML_MARKET_PRICERANKING | identical | no fields | catalog default |
| CMD_GET_ML_MATCHEXPENSE | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_ML_MATCHINCOME_INFO | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_ML_MATCHRECORD | identical | pid | ML handler (all four titles) |
| CMD_GET_ML_MYRANKING | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_ML_MYTEAM | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_ML_MYTEAM_EVENTLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_MYTEAM_GAMEPLAYERLIST | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_GET_ML_MYTEAM_GAMEPLAYERLIST_OLD | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_MYTEAM_HISTORY | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_NEWS_LIST | identical | lang, news_type | ML handler (all four titles) |
| CMD_GET_ML_PLAYERPARAMSIZE | subset | only 2013: pid. | catalog default |
| CMD_GET_ML_RANKING | subset | only 2013: pid. | catalog default |
| CMD_GET_ML_RANKING_BYID | identical | pid, rankall_kind | catalog default |
| CMD_GET_ML_REGULAREVENTLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_TEAM_TYPE_REVISION | absent in 2013 | 2013 has no such command | catalog default |
| CMD_GET_ML_TRADEHISTORY | absent in 2013 | 2013 has no such command | catalog default |
| CMD_JOIN_COMMU | differs | only 2012: via. | catalog default |
| CMD_JOIN_COMMU_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_JOIN_COMMU_MODE | identical | no fields | catalog default |
| CMD_JOIN_COMMU_VERSUS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_JOIN_COMPLG | identical | compe_id, is_entry | enabled (Partial) |
| CMD_JOIN_COMPLG_MODE | subset | only 2013: jdlc_type. | catalog default |
| CMD_JOIN_ML_MODE | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_LEAVE_COMMU_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_LEAVE_COMMU_MODE | identical | no fields | catalog default |
| CMD_LEAVE_COMMU_VERSUS | absent in 2013 | 2013 has no such command | catalog default |
| CMD_LEAVE_COMPLG | identical | no fields | enabled (Partial) |
| CMD_LEAVE_COMPLG_MODE | identical | no fields | catalog default |
| CMD_LEAVE_ML_MODE | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_QUIT_COMPLG | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REPLY_COMMU_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REPLY_COMMU_VERSUSMATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCHL_COMMU_COMPEMEMBERLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCHL_COMMU_MATCHLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCHL_COMMU_PLAYABLEMATCHLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCHL_COMMU_PLAYABLEVERSUSMATCHLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCHL_COMMU_ROOMLIST | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCHL_COMPLG_MATCHLIST | identical | no fields | enabled (Partial) |
| CMD_REQWATCH_COMMU_LEAGUE_REMOVAL | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCH_COMMU_REMOVAL | absent in 2013 | 2013 has no such command | catalog default |
| CMD_REQWATCH_COMPLG_PLAYERNUM | identical | no fields | enabled (Partial) |
| CMD_REQWATCH_ML_MARKET_PRICE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_RESET_CURRENT_COMMU | identical | no fields | enabled (Partial) |
| CMD_RESET_ML_MYTEAM | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_SEARCH_COMMU | differs | only 2012: active_time, week. only 2013: commu_division, commu_rank. | catalog default |
| CMD_SEARCH_COMMU_BYRANKING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SEARCH_ML_ALL | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SEARCH_ML_LEAGUE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SEARCH_ML_NATIONAL | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SELL_ML_MARKET_GAMEPLAYER | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_SEND_ML_GAMEPLAYERS | differs | only 2013: possession_average_a, possession_average_h, shot_a, shot_h, suffer_shot_a, suffer_shot_h. type differs: gameplayer_id_list. | ML handler (all four titles) |
| CMD_SET_COMMU_LEAGUE_OPTION | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SET_COMMU_MATCHINFO | identical | possession_average_a, possession_average_h, shot_a, shot_h, suffer_shot_a, suffer_shot_h | catalog default |
| CMD_SET_COMMU_OPTION | differs | only 2012: commu_name, end_time, invite_only, start_time, week. only 2013: commu_card_open_level, commu_id. | catalog default |
| CMD_SET_COMMU_TEAM | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SET_COMPLG_TEAM | identical | no fields | catalog default |
| CMD_SET_CURRENT_COMMU | identical | commu_id | enabled (Partial) |
| CMD_SET_HOME_COMMU | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SET_ML_MYTEAM_BASE | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_SET_ML_MYTEAM_NAME | subset | only 2013: pid. | ML handler (all four titles) |
| CMD_SET_ML_MYTEAM_TYPE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SET_ML_MYTEAM_UNIFORMNUMBER | subset | only 2013: gameplayer_id, pid, uniform_number. | ML handler (all four titles) |
| CMD_SET_ML_NEWS_COMMENT | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SET_ML_NEWS_COMMENT_BUY | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SET_ML_NEWS_COMMENT_COMPE_CHAMP | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SET_ML_NEWS_COMMENT_SELL | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SET_ML_NEWS_COMMENT_TEAM_CREATE | absent in 2013 | 2013 has no such command | catalog default |
| CMD_SET_ML_NEWS_COMMENT_TEAM_RESET | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMMU_MATCH | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMMU_MATCH_WAITING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMMU_VERSUSMATCH_WAITING | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMPLG_END | identical | no fields | catalog default |
| CMD_WATCH_COMPLG_END_MATCH | identical | no fields | catalog default |
| CMD_WATCH_COMPLG_GAMEDATA | absent in 2013 | 2013 has no such command | catalog default |
| CMD_WATCH_COMPLG_MATCHNOTICE | identical | no fields | catalog default |
| CMD_WATCH_COMPLG_MATCH_START | identical | no fields | catalog default |
| CMD_WATCH_COMPLG_MATCH_START_TIME | identical | no fields | catalog default |
| CMD_WITHDRAW_COMMU | identical | commu_id | catalog default |

## Master League market and rankings, PES 2011 and PES 2012 (READ from the clients, 2026-10)

Transport. PES 2011 has no HTTP command kind (`CMD_COMMON_HTTP` is absent from its image, and
its url kind enum has no `ML_*` entry), so every market and ranking command is a lobby command.
PES 2012's `CMD_COMMON_HTTP` holds exactly: `CMD_GET_ML_RANKING`, `_RANKING_BYID`,
`_DIVISIONRANKING`, `_DIVISIONRANKING_BYID`, `CMD_GET_ML_MARKET_PRICERANKING`, `_GAINRANKING`,
`_POPULARRANKING`, `CMD_GET_ML_MARKET_GAMEPLAYERHISTORY` (plus RSS, TOPMENU and the community
versus ranking). Its other ML commands are lobby commands. PES 2012's HTTP replies are served
from `/pes2012/ml/` (`pes2012_urls` remaps the kinds and adds `ML_RANKING_BYID`).

Required reply keys (an entry missing any key is dropped by these readers unless noted):

| Command | PES 2011 | PES 2012 |
| --- | --- | --- |
| market list (checklist, `CMD_SEARCH_ML*`) | `gameplayer_list_num`, entries: `gameplayer_id`, `market_price`, `_old`, `_max`, `_min`, `overall`, `trade_rate`, `is_trade_stop` (YES adds `trade_stop_date`, `trade_stop_term`); `total_gameplayer_num` | same, with `contract_price`, `condition_rhythm`, `owner_num` instead of `trade_rate` |
| squad for the sell screen | the above plus `buy_price`, `uniform_number`, `goal`, `assist`, `games`, `injury.*` | same without `trade_rate`, plus `condition_rhythm`, `contract_term`, card counts |
| buy / sell | `market_price`, `trade_rate`, `enable_buy_num`, `team_funds`; refusals `ERR_TRADE_STOP`, `ERR_INSUFFICIENT_FUNDS` | `market_price`, `contract_price` (buy), `enable_buy_num`, `team_funds`; also `ERR_COMPE_ENTRY` |
| price watch | `price` | `price`, `contract_price[0..3]` |
| price history | `owner_num`, `price_history_num`, `price_history[i]` | `owner_num`, `history_num`, `price_history[i]`, `condition_rhythm[i]`, `market_price`, `_max`, `_min` |
| market rankings | `rank_list_num`, `rank_list[i].gameplayer_id` + `market_price` / `market_price_this_week`, `_last_week` / `owner_num` | same, plus `date` |
| trade history | `trade_history_num`, `trade_history[i].date`, `gameplayer_id`, `trade_type`, `gameplayer_sell_price`, `gameplayer_buy_price` (all required) | same keys |
| rankings | `date`, `rank_list_num`, `total_rank_num`, rows `pid`, `rank`, `base_team_id`, `division` (text), `team_power` or `team_resource`, `name`, `team_name`; all optional | rows also `division_point`, `match_rec.*`, `con_win`; kinds add `THISWEEK_/LASTWEEK_DIVISION_POINT` |
| division rankings | `date`, `rank_up`, `rank_down`, `rank_list_num`, `total_rank_num`, `team_division`, rows with `division_point`, `match_rec.*`; all optional | same |
| team summary | `division` (text), `team_resource` | same |

`trade_rate` is a percentage the client adds to a purchase and takes off a sale, so 0 keeps the
price shown equal to the price paid. PES 2011 has no contract field at all, so a signing there
costs the price alone. `team_resource` is read as the club's total assets (the returning-club
summary's "Total Assets" showed 0 because it was 0); this is INFERRED from the name.

Seams: the market search (`CMD_SEARCH_ML`) cannot filter by name, position, age or rating (no player database; PES 2012's Sign Player list is the file above and is filtered by the client);
the my-team history chart and the match results list are empty (no series or per-match records
are kept); price history is empty (prices never move); no weekly points exist, so the week
kinds rank by league points. `CMD_GET_ML_MARKET_ENV` is named in both images but no send site
exists, so no reader.

### PES 2012: the player parameter file behind Sign Player (READ from the dump, 2026-10-20)

Transfer Market > Sign Player > Show All Players showed "No players meet the search conditions"
and the client sent no search command (OBSERVED). The list is not a server search. The market
scene's download task (`0x65d300`) asks `CMD_GET_ML_PLAYERPARAMSIZE {pid}` (lobby command, reply
must have `result="NOERR"`, `file_size`, `uncompressed_file_size`; handler `0x65d090`), and with a
nonzero `file_size` downloads that many bytes from the url the url list gives for kind
`ML_MARKET_PLAYER_PARAM` (enumerator 0x21; 20 second limit). When the two sizes differ the body is
a zlib stream (zlib 1.2.3 `inflate`, `Z_FINISH`) inflated into a buffer of twice the larger size;
equal sizes, or an uncompressed size of 0, use the body as text directly (`0x65d710`). The text is
split at `\n` by `strchr` (so it ends at a NUL, and the buffer is not cleared) and each line is
seven decimal integers with one discarded separator between them (`0x65d530`):
`gameplayer_id, market_price, trade stop end, condition_rhythm (u16), tradable, owner_num,
contract_price`. A line with id 0 or without the seventh field is dropped.

The client then resolves every id in its own player database on a worker thread ("PREPARE MLO
PLAYER SEARCH", `0x6b3760`: database lookup, club by walking the rosters, a flag from the
database), and builds the same search entry it builds from a `CMD_SEARCH_ML` reply. Overall
rating, position, name and club therefore come from the client's data; the file supplies the
price, rhythm, owner count and contract price. Fields 3 and 5 are INFERRED from where they land
in the entry (trade stop end, and "not stopped").

The id lookup (READ, 2026-10-20: `0x4314d0`, the manager's virtual slot +0x10; the same logic as
`0x119c7b0`) is: id 0 gives the placeholder record (the table's first record, id 0); bit 20 set
gives edit-player slot `(id & ~bit20) + 12000`; bit 24 set gives the placeholder; otherwise a
binary search by id (`0x119b640`) of the base database, which is dt04.img AFS entry 0x1a: 7308
records of 0xe4 bytes, u32 id first, UTF-8 name at +4, Latin name at +0x32, rating data at +0x78
(`corpus/pes2012/reference/player-db-ids.txt` lists the 7307 ids). Not found gives the
placeholder. The list builder (`0x65f710`) turns an entry into a row only when its record starts
with a nonzero id, so the placeholder never becomes a row. The rows are sorted by the Latin name
(`0x6b4170` compares the string taken from record +0x32 as 16-bit units), so a record with an
empty name sorts to the top. `rosters.tsv` holds 7467 distinct ids: 7307 database ids and 160
with bit 20 set (the edit teams 1709 to 1713, 32 slots each). The 160 resolve to the player's
own edit slots, which are nameless and nonzero, so they are the blank rows with the placeholder
info pane (Nation Free, Age 17, 180 cm, Overall 54) that sort first. This is INFERRED from the
lookup and the sort, not yet seen: the previous run showed the top of the list.

The group lists behind the other checks in the reader: kinds 9 and 10 of the category object
(`0x1192750`; kind n is the vector at object +0x44+0x10n) drop a line whose id is in kind 9, or
is in kind 10; they are filled from a pack (resource 0xf000726) that is not on the disc, so
they are empty here. Not a cause. The base database load (`0x1194760`) places records by
position in kind 8 only when the data version (`0x119d720`, from an update pack) is nonzero;
with no update pack it copies the whole table.

Built: `crates/pes-era-keyvalue/src/ml_player_params.rs` serves every distinct base-database
player id of PES 2012's rosters (7307, without the 160 edit-slot ids) at the market's price (`pes2013_ml::PRICE`, contract price,
rhythm 2, one owner, tradable), zlib-compressed, from `/pes2012/ml/playerparam` (a `binary_documents`
route in the asset service), and the size reply carries its two sizes. No configuration and no
install files are read: only ids, which `rosters.tsv` already holds. PES 2011's image has no
`PLAYERPARAM` string (no such command); PES 2013 asks for the size over HTTP (urltype
`ML_MARKET_PLAYER_PARAM_SIZE`) and is served too: see `docs/pes2013-ml-player-params.md`.

## Community leagues, rankings, boards and match results, PES 2011 and PES 2012 (READ from the clients, 2026-10-19)

The request tables above compare keys only. These replies were read from the two clients' parsers
(PES 2011 `pes2011.exe`, PES 2012 a dump of the running image): every reply is a set of 16-byte
slot tables `{name, type, destination, size}` read by `0xc7ae50` (2011) and `0xd3a680` (2012), in
which every key is required, so a reply missing one key, or carrying an enum text that is not in
the client's table, drops the whole reply. Types: 0 and 1 are 8-bit, 2 and 3 are 16-bit, 4 is
signed and 5 unsigned 32-bit, 9 is text.

What each sends and reads (most = the count the parser accepts):

| Command | Sends | Reads | Most |
| --- | --- | --- | --- |
| `CMD_GET_COMMU_LEAGUELIST` | | `compe_num`, `compe_list[]` | 3 (2011), 5 (2012) |
| `CMD_GET_COMMU_PASTLEAGUELIST` | | `list_num`, `rlist[]` | 20 |
| `CMD_GET_COMMU_PASTLEAGUERESULT`, `CMD_GET_COMMU_COMPERANKING` | `compe_id` (past only) | `info_num`, `ilist[]` / (`date`, `i_list[]`) | 20 |
| `CMD_GET_COMMU_LEAGUEENTRYCELLINFO` | | `cell_info_num`, `clist[]` | 20 |
| `CMD_GET_COMMU_COMPERESULT` | | `info_num`, `mlist[]` | 380 (20 cells, 19 opponents) |
| `CMD_GET_COMMU_GOALRANKING`, `ASSISTRANKING` | `compe_id` | `data_num`, `date`, `goal_ranking[]` / `assist_ranking[]` | 20 |
| `CMD_JOIN_COMMU_LEAGUE` | `compe_id` | `is_registered` | |
| `CMD_CREATE_COMMU_LEAGUE`, `CMD_SET_COMMU_LEAGUE_OPTION` (2012) | settings (2012 nested in `env_setting`) | `result` | |
| `CMD_LEAVE_COMMU_LEAGUE`, `CMD_END_COMMU_LEAGUE` (`compe_id`), `CMD_DEL_COMMU_LEAGUEMEMBER` (`pid`), `CMD_ENTRY_COMMU_LEAGUECELL` (`cell_id`) | | `result` | |
| `CMD_GET_COMMU_LEAGUE_MEMBER_COUNT` (2012) | `compe_id` | `entry_member_count`, `login_member_count` | |
| `CMD_SET_COMMU_TEAM`, `CMD_GET_COMMU_TEAM` | `team_id`, `member_num`, `member[]` / `cell_id` | `result` / `team_id`, `cell_id`, `member_num`, `member[]` | 16 |
| `CMD_GET_COMMU_MEMBERRANKING` | `ranking_type` (+ `index` in 2012) | `data_num`, `date`, `ranking_list[]` (`disp_rank`, `value`, `member_info`) | 32 |
| `CMD_GET_COMMU_TEAMRANKING` | `ranking_type` | `data_num`, `date`, `ranking_list[]` (`team_id`, `disp_rank`, `value`) | 20 |
| `CMD_GET_COMMU_MEMBERSRESULTS`, `TEAMRESULTS` | `pid` / `team_id` | `stats[]` (14 counts, eight `{total_count, average}` lists) | 1 |
| `CMD_GET_COMMU_MEMBERSRESULTS_VS`, `TEAMRESULTS_VS` | `base_pid`, `oppo_pid` (`team_id`s) | `stats[]` (6 counts, four lists) | 1 |
| `CMD_CREATE_COMMU_TOPIC` (2012) | `title`, `comment` | `topic_id` | |
| `CMD_GET_COMMU_TOPIC_LIST` (2012) | `index` | `topic_count`, `topic_total_count`, `topic_list[]` | 100 |
| `CMD_GET_COMMU_TOPIC_COMMENT` (2012) | `topic_id`, `commu_id`, `index` | `comment_list_num`, `total_comment_num`, `comment_list[]` | |
| `CMD_ADD_COMMU_TOPIC_COMMENT` (2012) | `topic_id`, `comment` | `index` | |
| `CMD_DEL_COMMU_TOPIC_COMMENT`, `CMD_DEL_COMMU_TOPIC` (2012) | `index`, `topic_id` / `topic_id` | `result` | |

Elements. A league: `compe_id`, `opening_date`, `entered_cell_count`, `finished_match_count`,
`total_match_count`, `compe_chairman_info[1]`, `entry_info[entered_cell_count]`, `env_setting[1]`.
A cell: `cell_id`, `team_id`, `entry_user_count`, `entry_user_info[]` (player records). A standing:
`team_rank_disp`, `_point`, `_win`, `_draw`, `_lose`, `_score`, `_lost`, `_scorediff`,
`entry_info[1]`. A fixture: `played` (NO/YES), `home_id`, `home_pts`, `away_id`, `away_pts`.
`env_setting` in PES 2011 carries `match_time` (index into `TIME_5 TIME_10 TIME_15`), `injury` and
`home_and_away` (0 or 1) as numbers, in PES 2012 as the enum text, plus `tiredness` and
`new_entry`; both have `compe_name`, `ball_type` (number) and `comment`.

Not sent by anything read, or sent and not answerable here: `CMD_GET_COMMU_TEAMLIST` (a 400-entry
array reply whose reader was not found), `CMD_WATCH_COMMU_MATCH` and `CMD_WATCH_COMMU_MATCH_WAITING`
(watch registrations; the push `CMD_WATCH_COMMU_MATCH` carries `compe_id`, `match_id`, `from_pid`
and `room_id`, and the World has no push to a named member outside a room).

What the server does with them is in the module notes of `pes2011_commu_league.rs`,
`pes2011_commu_ranks.rs`, `pes2011_commu_team.rs`, `pes2011_commu_versus.rs` and
`pes2012_commu_topics.rs`: leagues, joins, cells, teams, results, topics and comments are kept in
player records (one record per module, merged on read), a result is booked when two members of
one league finish a match in the community, and the challenge flow (`APPLY`, `REPLY`) is refused
with the client's own `ERR_COMMUMATCHREFUSED` and `ERR_COMMUMATCHCANCELED`.

Update 2026-10-19: the challenge flow is now live (`pes2011_commu_challenge.rs`, with the World's
`member_challenge.rs`): the apply is held until the challenged member answers, the push
`CMD_WATCH_COMMU_MATCH` reaches that member wherever they are connected, and cancel, timeout and a
disconnect settle it. The client-by-client table and the state machine are in the module notes.
