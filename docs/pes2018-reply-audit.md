# PES 2018: the replies from the main menu to Quick Match, held against the client's decoders

Labels: READ is taken from the decoder function in the PES 2018 image (base
0x140000000, dump `PES2018/pes2018.dump`, decompiled with `tools/ghidra`);
INFERRED follows from READ facts and was not seen to execute; CHOSEN is a value
this project picked because nothing establishes the real one. The type table is `crates/pes-era-keyvalue/src/pes2018_reply.rs`,
the guard is `crates/pes-era-keyvalue/tests/pes2018_reply_audit.rs`.

## Last audit run

The 2026-10-22 run went through the Terms of Use screen, login, the main menu with no error, and Quick Match up to "Searching for an Opponent". Cancel > Yes first sent no `CMD_CANCEL_MATCHING`; the cause was fixed 2026-10-23 (`docs/pes2018-bringup.md` "Cancelling a search"): the server pushes `CMD_WATCH_MATCHING` `SEARCHING` after the start reply, and the same dialog then sends the cancel and returns to Matchmaking Settings. The manager list showed 0 for every skill because the `CMD_GET_MYCLUB_DEFAULT_COACHLIST` record carried none of `overall`, `management`, `adaptability`, `adaptability_rate`; it now sends them (CHOSEN values). A SteamID64 not linked to an account in a linked-mode gate shows CODE:GKCC49_200. Later runs with two clients are listed in the PES 2018 section of `docs/titles.md`.

## Findings

Mismatches established from the client and fixed in this change (each is a
field the handlers wrote in the PES 2017 or PES 2021 type and the PES 2018
decoder reads as another):

| Command | Field | Handler wrote | PES 2018 reads | Effect before the fix |
|---|---|---|---|---|
| `CMD_SET_CURRENTPLAYER` | `useable_team_id` | text `"0"` | array of integers | the decoder walks one 24-byte element out of the string's bytes and the buffer after it |
| `CMD_SET_CURRENTPLAYER` | `key` | text `"0"` | base64 AES session key, with `key_size` | harmless unless `key_size` were sent; not sent now (plain frame kept) |
| `CMD_GET_MANNER_WARN` | `warn_kind` | number 0 | string | read as an empty string (length 0); any other number is a wild read |
| `CMD_GET_PLAYERINFO` | `disconnect_rate`, `favoriteTeam`, `favoritePlayer`, `regist_team_info.label` | numbers | strings | same as above, wild read for a nonzero number |
| `CMD_GET_MATCH_ANALYZE_ENV` | `posession`, `passtype`, `deffence`, `match_up`, `favorite_play` | numbers | arrays of integers | the number is walked as an array count |
| `CMD_GET_STORE_TRANSACTION_STATE` | `product_id`, `transaction_id`, `steam_order_id` | text | integers | read as 0 |

The fix is a conforming step on the way to the wire for PES 2018 only
(`ContextService::frames_for`, `pes2018_reply::conform`): a listed field is
turned into the type its decoder reads. Fields not listed pass through.

## Why the types matter (READ)

The gate body is MessagePack and every generated decoder walks the reply map
by member (48-byte key/value pairs of msgpack-c objects: type at +0x18, integer
or count at +0x20, pointer at +0x28 of the value). The four reads:

- Integer: taken only when the value type is 2 (positive) or, for most fields,
  3 (negative); otherwise 0. Some fields accept only type 2 (`pid`, `rqid`,
  `key_size`, `base_team_id`).
- String: `std::string::assign(pointer, length)` from the value's +0x28 and
  +0x20 with no type check (`FUN_1404a4a30`). A number is a length with a stale
  pointer: 0 is an empty string, anything else is a wild read.
- Array of integers: `count` elements of 24 bytes from the pointer.
- Nested record: `count` pairs of 48 bytes from the pointer, which is why a list
  of records where one record is wanted reads garbage.

HTTP replies (JSON) use the other path (`FUN_1415d2c50` format 0): each member
is looked up by name and checked with an `is_string` or `is_number` predicate
before it is read, so a mistyped HTTP field is skipped, never a wild read.

## The audit

Each row: the command, the decoder function (READ), the keys it reads, and the
verdict on what this server sends. "Absent" means the field is not sent and the
client keeps its constructor default, which is safe for a keyed member loop.

| Command | Decoder | Keys read | Verdict |
|---|---|---|---|
| `CMD_GET_PLAYERLIST` | 0x141a231e0 | `msgid`, `rqid`, `result`, `player_count`, `player_data` (one map: `pid`, `date`, `point`, `name`, `match_num`, `division`, `rating`) | READ: `player_data` is walked as a map of key/value pairs, so the single record the server sends is right and a list would be garbage. Integers `pid`/`date`/`point`/`match_num`/`rating`, strings `name`/`division`. Server matches (`write_player_record`). One profile only. |
| `CMD_SET_LANGUAGE` | 0x141a59c90 | `msgid`, `rqid`, `result` | READ: nothing else. Matches. |
| `CMD_SET_CURRENTPLAYER` | 0x141a521a0 | `useable_team_size`, `useable_team_id` (array), `mailcount`, `newmail`/`chat_probi`/`camera_probi`/`voice_probi`/`band_probi` (strings), `green/yellow/red_ping/band/loss/delay`, `p2ptimeout`, `lossframe_match`, `invite_num`, `check_lobbygame_ping_diff`, `check_game_ping_max`, `delay_frame_2players`, `delay_frame_4players`, `max_input_delay_frames` (integers), `key` (base64 string), `key_size` (type 2 only) | READ. Fixed: `useable_team_id` is an empty array, `key` is not sent. `current_player_id`, `player_id`, `playerid` are not read by this decoder and are ignored. With `key_size` absent the client stays on the Blowfish frame (`docs/pes2018-aes.md`). |
| `CMD_GET_SERVER_ENV` | 0x141b0f160 | integers: `normalend_all_rate_level`, `normalend_10_rate_level`, `ntl_allow_rtt_peak`, `ntl_allow_rtt_avg`, `teamlobby_game_rating_border_normal/hard`, `matching_retry_max`, `cheat_border_time`, `quality_check_wait_sec`, `trigger_keep_alive`, `matchrejectpid_max`, `match_client_timeout_*` (4), `log_update_level`; strings: `manner_warning_at_login/result`, `proto_opt`, `max_division`, `ps3_use_http_only`, `is_revision_check`, `is_check_myclub_level` | READ: the server's types already match (strings as text, rest numbers). The sent `lobby_ping_*`, `quick_ping_*`, `konamiid_api_retry_sec` are not read by this decoder and are ignored. |
| `CMD_GET_PLAYERINFO` | 0x141afde30 | `name`, `xuid`, `xuid_one`, `psn_user_id` (map), `online_id`, `is_valid_cache`, `manner` (map), `disconnect_rate`, `favoriteTeam`, `favoritePlayer`, `intro` (strings), `rankmatch_stats`/`myclub_stats`/`myclub_coach_stats` (maps: `division` string, nine integers), `rankmatch_teamLog` (array), `regist_team_info` (map: `base_team_id`, `team_name`, `hometown` map, `nation_id`, `label`, four squad integers), `compe_list`, `position_rating`, `role_rating`, `coop_profile_data` and more | READ for the keys sent. Fixed: the three strings and `label`. `manner`, `hometown`, `psn_user_id` stay absent (nested documents; absent is safe). Not read: the per-compe, rating and co-op sections, absent. |
| `CMD_GET_GLOBALINFOTITLELIST` | 0x1419b3df0 | `announce_info_list` (array of maps), `annnounce_info_list_num` | READ for the container. The server sends an empty list and 0. Entry keys not read in this pass. |
| `CMD_GET_PRIVATEINFOTITLELIST` | 0x1418dd380 | same shape as the global list | Same verdict. |
| `CMD_GET_INFOBODY` | 0x1419c60b0 | `announce_info` (map), `announce_basic_info` (map), `text_1`, `text_2`, `param_1`, `param_2`, `link_url` | The server sends `result` only: absent, safe. Only asked after a title is listed, and none is. |
| `CMD_GET_DMM_NOTIFICATION` | 0x14192d4d0 | `info_list` (array of maps), `info_list_num` and per-entry fields | `result` only, safe. |
| `CMD_GET_DMM_ONLINE_NEWS` | 0x14195aa10 | `news_info` (array), `text`, `category` | `result` only, safe. |
| `CMD_GET_MANNER_WARN` | 0x141a21450 | `warn_kind` (string) | Fixed: text `"0"`. |
| `CMD_GET_MATCH_ANALYZE_ENV` | 0x1418f91c0 | `posession`, `passtype`, `deffence`, `match_up`, `favorite_play` (arrays), `favorite_play_rate` (integer) | Fixed: empty arrays. The all-zero scalars were the PES 2017 shape. |
| `CMD_GET_STORE_PRODUCT_LIST` | 0x141b03ae0..0x141b040c0 | not resolved (the keys are in a helper) | UNREAD. Server sends `product_list` (empty list) and `product_list_num` 0. |
| `CMD_GET_STORE_TRANSACTION_STATE` | 0x141b059d0 | `state`, `live_transaction_id` (strings), `product_id`, `use_num`, `possession_num`, `transaction_id`, `steam_order_id` (integers; the last two 64-bit), `used_present_product_id_list` (array), `_num` | Fixed: the three ids are numbers. |
| `CMD_GET_GP_ACHIEVEMENT` | 0x1419bd0b0 | `all_gp`, `pes_point` (integers), `all_achievement_bit_array` (array) | Matches (empty array, zeros). |
| `CMD_GET_MYCLUB_MAINMENU_INFO` | 0x1419cbeb0 | 32 keys (counts, ranks, flags as strings, result lists) | `result` only, so every field defaults. INFERRED harmless for Quick Match; only the myClub tile reads it. |
| `CMD_SEND_HEARTBEAT`, `CMD_SEND_PSID`, `CMD_START_MATCHING`, `CMD_CANCEL_MATCHING`, `CMD_SEND_IPANDPORT_NTL`, `CMD_CREATE_PLAYER` | 0x141b0c560, 0x141a4be20, 0x141a626c0, 0x1419e6260, 0x141a48b10, 0x1419ea9e0 | `msgid`, `rqid`, `result` | READ: nothing else. Matches. |
| `CMD_GET_QUICKMATCHOPTION` | 0x141a246b0 | `is_pass_level`, `rating_level`, `ping_level`, `team_class`, `is_league`, `is_team_power_lv` (all strings) | Absent: the client's settings keep empty strings. What it does with an empty `ping_level` or `team_class` is not read; the values Konami's server sends are unknown (CHOSEN: not sent). The first suspect if the Quick Match menu misbehaves. |
| `CMD_GET_GAME_TEAM_LIST` | 0x1419a2670 | `team_list` (array of maps), `team_class`, `division_point`, `team_list_num` | Empty list and 0. Entry keys not read. |
| `CMD_GET_PLAYER_PARAMETERLIST` | 0x141a74b10 | `param_playerlist` | UNREAD type; `result` only is sent. |
| `CMD_SET_PLAYERPROFILE` | 0x141914d70 | `error_favorite_team`, `error_favorite_player`, `error_intro` (strings) | `result` only: no error text. Matches the success case. |
| `CMD_GET_MATCHID` | 0x1418c8c70 | `match_id` (string) | Server sends text. Matches. |
| `CMD_GET_POSITION_RATING` | 0x1418d3c00 | `pos_rating_list`, `game_count`, `total_position_rating`, `total_position_match_num` | `result` only. |
| `CMD_WATCH_MATCHING` | 0x141a6e990 | the pairing record: `player_num`, `member` (array of maps with `pid`, `pname`, `host_addr`, `reflexive_addr`, `relayed_addr`, `ntl_nat_type`, ratings, `guest_info`...), `side`, `retry_num`, `matching_state`, `ping`... | UNREAD against the server's push: needs two clients, after this launch's path. Types are listed in the decoder; compare when a pairing is attempted. |
| `CMD_GET_DLC_FILELIST` (HTTP, JSON) | 0x141a1b300 | `msgid`, `rqid`, `result`, `dlcfile_list_count`, `dlcfile_list` (`name`, `size`, `url`, `hash`, `dlc_version`, `required_program_version`) | READ: every member is type-checked, nothing here can fault. With no files it reads an empty list. The server's extra fields (`status`, `maintenance`, `no_update`, the variation lists) are not read by this decoder. Whether the flow step needs more than this decoder is the open question of the 2026-10-20 spinner. |
| `CMD_GET_KONAMIID_FUNCTIONAL_BLOCKADE` (HTTP) | 0x141ab4170 | `result`, `is_blocked` (string) | READ: `is_blocked` is a string; the server sends text. Not on the Quick Match path. |
| `CMD_GET_IS_KONAMIID_REGISTRATION_AGE`, `CMD_GET_IS_KONAMIID_COOPERATION` (HTTP) | not decompiled | `is_registration`, `is_eula_agreement`; `is_cooperation` | UNREAD. The service answers the cooperation read with text flags, and the registration-age read with `result` only. |

## The six `PES2018_UNREAD` commands (READ, 2026-10-22)

Found by scanning the image for RIP-relative references to each name string and
decompiling the referencing functions (0x14114b58f, 0x141151f9f, 0x1411581df).

| Command | Finding |
|---|---|
| `CMD_DELETE_MYCLUB_STAFF`, `CMD_GET_MYCLUB_FEATURED_AUCTION_SCOUT`, `CMD_GET_MYCLUB_GAMEPLAYER_NEED_EXPERIENCELIST` | One string each (the command catalog entry, 0x22f4188, 0x22f8680, 0x22f8720) and no code reference: no request or reply class exists in this build. The client cannot send or read them; NOERR is never asked. |
| `CMD_LOGIN_KONAMIID` | `KONAMIID_API` request from the Online Settings script (Lua bindings, the avs property client), not the gate. Sends `urltype`, `steam_id`, `platform`, `region`, `konamiid`, `password`. Reads `result`, `msgid`, `is_conflict`. Error table: `ERR_KONAMIID_MAINTENANCE`, `ERR_KONAMIID_INVALID_REQUEST`, `ERR_KONAMIID_ALREADY_LINK`. |
| `CMD_SET_KONAMIID_CREATE` | Same route. Sends `steam_id`, `platform`, `region`, `country`, `language`, `birthday_ymd`, `email_addr`. Errors add `ERR_KONAMIID_ALREADY_USE_ADDRESS`, `ERR_KONAMIID_UNDERAGE`. |
| `CMD_SET_KONAMIID_PASSWORD_REMINDER` | Same route. Sends `steam_id`, `platform`, `email_addr`. Errors: maintenance and invalid request. |

CHOSEN: the service answers all three `ERR_KONAMIID_MAINTENANCE`, as it does the
link URL; the Online Settings entry is hidden while the blockade flag is set, so
these are not reached on tonight's path. The AES path is unchanged and correct:
the reply never carries `key`, so the client sends no id with bit 0x1000.

## What is still unread

- The flow scripts (`Online/Quick/QuickMatchMenu`, `QuickMatchSettings`) are not in the installed archives, so the command order comes only from observed logs. Quick Match itself has since been OBSERVED to full time (`docs/titles.md`).
- The values `CMD_GET_QUICKMATCHOPTION` should carry.
- The keys of the list entries in the announcement, team-list and notification replies (all sent empty).
- `CMD_GET_STORE_PRODUCT_LIST`, `CMD_GET_PLAYER_PARAMETERLIST`, the two Konami ID reads (registration age, cooperation), the myClub main menu content.
- Whether the client sends `CMD_SET_QUICKMATCHOPTION` before `CMD_START_MATCHING` (the server acknowledges it).
