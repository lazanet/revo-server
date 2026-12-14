# PES 2019 bring-up

Installed through Steam (app 770240, build 1.06.00), dumped once with no hook,
read statically, served as `Title::Pes2019`, and since launched against this
server: the launches are recorded below, and the title is retail-tested and
`Support::Verified` (see the PES 2019 section of `docs/titles.md` and
`docs/coverage.md`). Tags: READ (from code or data in the image),
INFERRED (from the image plus a sibling title, nothing run), CHOSEN (this
project's value). Every address is a virtual address in the image (base
`0x140000000`). The method and tooling are those of `docs/pes2018-bringup.md`;
this file records what differs.

## The dump

OBSERVED: `PES2019.exe` is 64-bit, image base `0x140000000`, size `0x11f58000`,
with copy-protection sections (`.sbss` is the code and read-only data at
0x140001000-0x142149000, `.reloc` and `.arch` hold the RTTI and vtables up to
`.pdata` at 0x14345e000, and the 232 MB `.xpdata` at 0x14367f000 holds the
functions the protection moved). A dump with no hook, 150 s after launch, wrote 73,560
pages and 0 unreadable (`DUMP_EXE=PES2019.exe DUMP_WAIT=150 DUMP_FIND=600
DUMP_RANGE=0x140000000,0x151f58000 a local client-run script ...
a local client-run script). `.pdata` lists 142,918 functions. The Ghidra project
imported with the PES 2018 recipe (`PROCESSOR=x86:LE:64:default PE_LOADER=1`,
seeds from `tools/ghidra/seed-pdata.py`).

One new trap, READ: the vtable slots of the command classes do not hold the
codec functions. They hold 5-byte `jmp rel32` thunks in the code section
(`CmdGetMatchidOption`'s first slot, 0x141a110d0, is `jmp 0x14faa83f0`), and
`.pdata` lists the real function and not the thunk. PES 2018's extractor found
a function for only 171 of 796 classes. `tools/pes2019-command-schema.py`
rewrites each thunked slot to its final target first, and then finds 382
commands. The same applies when reading by hand: an address taken from a
vtable or a call site may be a thunk, and `tools/ghidra/pdata-func.py` reports
"not in a pdata function" for it.

## Read from the dump, against PES 2018

| Question | PES 2019 | PES 2018 | Tag |
|---|---|---|---|
| Gate host | `pes19-x64-gate.cs.konami.net` (0x14244d1f0, pointer table 0x142f5a080) | `pes18-pc-gate...` | READ |
| Gate port | TCP 10000, getter 0x1494f2d50 returns 0x2710 unless the QA-file check 0x14103b9b0 is true | 10000 | READ |
| QA override files | the same six (`QACheckGate.bin` ... `OnlineModeCheck.bin`, 0x14244d260) | same | READ |
| TLS on the gate | none: `NclMio`, own encryption | none | READ (no TLS reference), as PES 2018 |
| STUN host | `pes19-x64-stun.cs.konami.net` (0x14244d240) | `pes18-pc-stun...` | READ |
| STUN port | UDP 3478 | 3478 | INFERRED. `mov eax,0xd96` occurs once, at 0x1493b0da4 inside protection-merged code whose caller was not read |
| XOR key | `5b 9f 2e 64` at 0x142f7f394, index `(i + 0x18) & 3` over the payload, `i & 3` over the header | same | READ (receive function 0x14e87ba00 region, `frame.c`) |
| Header | 8 bytes, payload length at most 0x410, MD5 digest after it | same | READ (0x410 limit and 0x18 offsets in `frame.c`) |
| Blowfish key | 56 bytes at 0x142f59ff0, byte-identical to PES 2018's | same | READ (compared) |
| AES path | same classes (`NclEnhancedMio`, `DivBufForEasyEncryptionVer`, `apiLevel`, BCrypt `AES` with `ChainingModeCBC` as UTF-16 at 0x1426089f8); `CMD_SET_CURRENTPLAYER` still replies `key` and `key_size` | `docs/pes2018-aes.md` | INFERRED same ids (0x1060, 0x1070-72), SHA-256 digest and key delivery; the classifier was not decompiled here |
| Gate body | MessagePack | MessagePack | INFERRED (same library; the global that selects it was not re-read) |
| HTTP body | JSON (the parser's "A valid JSON document must be either an array or an object value" at 0x142195810; `NclHttpThread`, `PostCommand`) | JSON | INFERRED same dispatch as PES 2018 |
| Info URL | `http://info.service.konami.net/XME996-E1/info/` (0x14244d210) | `XME998-E1` | READ |
| `GateInfo.php` | ten URLs at 0x14261e408 (two internal hosts, http and https forms of `ntl`, `ntljp`, `ntleu`, `ntlus`), request carries `titleCode`, `locale`, `version`, `extra`, `apiLevel` (0x14261dba2) | same | READ |
| Build | `1.06.00` (0x14252b098), source path `f:\soccer\patch10600\pes19\...` | 1.05.02 | READ |
| Server list names | `GATE`, `ACCOUNT` (and `MENU`) | same | READ (strings) |
| Trial host | `pes18-trial.cs.konami.net` still present, with `get_trial_url_list.php` | `pes18-trial` | READ |

### New in PES 2019: a STUN address over HTTP

READ (`get-stun-addr.c`). Before the gate
connection the client does an HTTP GET to
`http://pes19-x64-gate.cs.konami.net/pes19_x64/stun/get_stun_addr.php`
(0x14244d490; there are also a staging host and an internal one at
0x14244d440 and 0x14244d400, unused at retail). The object is named
`utilgetstunaddr` (0x142471630), built at 0x149636900. Its query is
`platform=<name>&region=<REGION_EU|REGION_US|REGION_JP|REGION_ASIA>` (strings
at 0x1424716a0 and 0x1424716b0, builder 0x149637490). The request is a GET
whose body is written into a 0x200-byte buffer in the object (+0x7c, at most
0x1ff bytes, 0x149637c00), checked non-empty ("STUN ADDR empty." otherwise,
0x149636a90), and stored verbatim as a `std::string` in a client config object
(+0x1e8, 0x1494f1730). That string goes out as the new `stun_addr` field of
`CMD_SET_CURRENTPLAYER`, with `stun_time`, `nation_code_ip` and
`nation_code_select`. Failure only logs ("Start Get Stun Addr Error!!").

What is not read: the body's format (a host, an `ip:port`, one line or more),
and whether the client dials that address instead of resolving the STUN host.
CHOSEN: the asset service answers the path (`crates/pes-service-gate/src/assets.rs`)
with this server's bare host, as plain text. The hook must therefore also move
port 80 of the gate host to the asset service's HTTP port
(`tools/pes19/pes-dnshook.toml.example`).

### The command table

`corpus/pes2019/reference/command-names.txt`: 459 `CMD_` names and no `MSG_`
name. `command-schema.txt`: 382 commands (`tools/pes2019-command-schema.py`),
and `http-urltypes.txt` (25 HTTP commands). Against PES 2018:

- 407 names are shared; 52 are new, of which 31 are the client's own
  statistics labels (`CMD_LATENCY_*`, `CMD_DEQUEUE_HZ_RATE_*`,
  `CMD_ACTIVE_CURSOR`) that are not commands.
- 21 new commands: the nation list (`CMD_GET_EULA_NATION_LIST`,
  `CMD_GET_EULA_NATION_CODE`, which PES 2018 lacks), the myClub weekly ranking
  (`CMD_GET_MYCLUB_WEEKLY_RANKING`, `_BYID`, `_BASIC_INFO`,
  `CMD_GET_MYCLUB_WEEKLYPOINT_RESULT`, `CMD_ENTRY_MYCLUB_WEEKLY_RANKING`), the
  agent and scout set (`CMD_GET_MYCLUB_AGENT_BOX_INFO`,
  `CMD_RESET_MYCLUB_AGENT_BOX`, `CMD_GET_MYCLUB_AGENT_DRAW_RATE`,
  `CMD_USE_MYCLUB_SCOUT`, `CMD_GET_MYCLUB_SCOUTLIST`,
  `CMD_GET_MYCLUB_FEATURE_PLAYER_LIST`,
  `CMD_GET_MYCLUB_LEGEND_GAMEPLAYERLIST`,
  `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_RARITY`,
  `CMD_USE_MYCLUB_ADD_SKILL_ITEM`, `CMD_USE_MYCLUB_ADD_POSITION_APTITUDE_ITEM`,
  `CMD_TRADE_MYCLUB_GAMEPLAYER`), `CMD_GET_IS_JOIN_COOP_ROOM`,
  `CMD_GET_EVENT_CATEGORY_LIST`, `CMD_GET_OFFMODE_PLAYER_PARAMETERLIST`,
  `CMD_SET_DMM_NOTIFICATION_ACTION` and `CMD_GET_AGING_REVISION`.
- 24 PES 2018 commands are gone, among them `CMD_AUTH_ONLINEPASS`,
  `CMD_SET_MYPES`, `CMD_GET_ROLE_RATING`, `CMD_SET_ROLE_RATING`,
  `CMD_SET_XSESSION`, `CMD_GET_AVATAR`, the `_CLIENT` HTTP ranking spellings
  (PES 2019's HTTP commands use the plain names) and several myClub
  market and coach commands.
- Player identity moved to PES 2021's shape: 71 commands carry `is_deleted`
  (PES 2018: 0), 36 carry `gameplayer_unique_id` (PES 2018: 0), and the console
  id fields (`xuid`, `npid`, `handler`, `opt` records) are gone. 219 of the 344
  commands PES 2019 shares with PES 2021 have identical field names against 191
  of 358 shared with PES 2018.
- The lobby vocabulary stays PES 2018's: no `RELOAD` list action, `ADD`/`DEL`/
  `UPDATE`, `RESULTWAIT` (0x142688560) and `AppointOwner` (0x1426d0fa0), and the
  `COMPLG`, `CMD_GET_PLAYERLIST`, `CMD_GET_GAMEPLAN` and `CMD_SET_GAMEPLAN`
  commands that PES 2021 dropped.
- HTTP kinds: PES 2018's plus `EULA_PRIVACY_POLICY`, `MYCLUB_WEEKLY_RANKING`
  and `GET_GAMERELAY` (0x14246d55c); no `GET_TURN_SERVER_LIST`. The URL list this
  server serves (`generation_urls`) is a superset.
- `CMD_SET_CURRENTPLAYER` is PES 2018's request plus `nation_code_ip`,
  `nation_code_select`, `stun_addr`, `stun_time`, and without the console
  fields. Its reply fields are unchanged, `key` and `key_size` included.
- `CMD_GET_SVRVERSION` reads `eula_privacy_notice_version` and
  `eula_privacy_policy_version` beside PES 2018's fields.

## What was added

- `Title::Pes2019` (`crates/pes-proto/src/title.rs`): spec id `pes2019`, gate
  port 10000, PES 2017's framing and roles, `Support::Hypothesised` with a
  caveat that says nothing has run. `is_2017_dialect()` is true, because the
  lobby, room, pairing and list-merge vocabulary is PES 2018's.
- Everything PES 2018 is routed through, PES 2019 is routed through: the body
  format, the gate and menu chain, `generation_urls` under `/pes2017`, the room,
  pairing, division and news handlers, the myClub engine (own keys,
  `pes2019.myclub.*`), the settings handler (own keys `pes2019.gameplan.*`) and
  the reply type conformance of `pes2018_reply.rs` (INFERRED: the same code
  generator; PES 2019's decoders were not read).
- Clans, co-op and follows: PES 2021's handlers with no PES 2018 field aliases,
  because PES 2019's requests carry PES 2021's player-id record (`account_id`,
  `is_deleted`, `name`, `pname`, `owner_id`, `target_id`).
- `tools/pes2019-command-schema.py`, `corpus/pes2019/reference/` (names,
  schema, HTTP kinds, decompiled frame and STUN code, gap report), the
  schema registered in `schema.rs`, `Versions::pes2019()` (1.06.00 READ; data
  pack 0.00 CHOSEN, and the handler echoes the client's own values when it
  sends them), the client config names (`pes19-x64-gate`, `pes19-x64-stun`,
  `PES2019.exe`), the hook example `tools/pes19/pes-dnshook.toml.example`, the
  `revoserver.toml` entry (`own_ports = { gate = 22000 }`, CHOSEN, after 20000
  and 21000), the STUN-address route, and `tests/pes2019_gap_report.rs`.

### The gap report

`corpus/pes2019/reference/gap-report.txt` is generated by
`crates/pes-era-keyvalue/tests/pes2019_gap_report.rs` (regenerate with
`PES2019_GAP_WRITE=<path> cargo test --test pes2019_gap_report -- --ignored
write_the_report`; the guard test fails on a stale file and on any command
nothing answers). All 459 names are classified: 25 HTTP, 26 relay records, 31
client statistics labels, 4 internal markers, 5 console-only, and 368 server
commands, of which 139 are answered by a handler PES 2017 and PES 2021 share,
48 by PES 2021's, 23 by PES 2017's and 158 by the catalog or the schema (result
alone, fields defaulted). Twelve have no schema entry (the six below, and
`CMD_GET_BEGINNERRATING`, `CMD_GET_DMM_ONLINE_NEWS`, `CMD_GET_MATCHID`,
`CMD_SEND_LOG`, `CMD_SET_TRACKRECORD`, `CMD_WATCHEND_LOBBY_MATCH_LIST`, whose
classes use the network-sync layout the extractor does not follow).

New commands, how they are answered, and what that is worth:

- Answered with `NOERR` and nothing else (the schema handler, or the catalog):
  every new command in the list above except the nation list. The myClub ones
  are INFERRED to be tolerated by an empty reply; the agent box, scout and
  weekly ranking screens will show nothing.
- `CMD_GET_EULA_NATION_LIST` and `_CODE`: answered by the gate handler, shared
  with PES 2021; the reply's field set matches 2 of the 5 fields the client
  reads for the list.
- Six commands the extractor could not resolve (`PES2019_UNREAD` in
  `schema.rs`: `CMD_GET_AGING_REVISION`, `CMD_GET_MYCLUB_GAMEPLAYER_NEED_EXPERIENCELIST`,
  `CMD_GET_MYCLUB_WEEKLY_RANKING_BYID`, `CMD_LOGIN_KONAMIID`,
  `CMD_SET_KONAMIID_CREATE`, `CMD_SET_KONAMIID_PASSWORD_REMINDER`) get `NOERR`.

## First networked launch, 2026-10-20 (OBSERVED)

Setup: the 64-bit hook built 2026-10-20 03:36 as `dinput8.dll`, the example
config with `to = "192.168.0.149"` and no dump options, the server rebuilt with `pes2019` (gate on
22000; `curl` of `/pes19_x64/stun/get_stun_addr.php` answered `192.168.0.149`), launched with a local client-run script. Keyboard: Return is A, Escape B, `e` RB
(changes the top tab); `s` does nothing at the top menu, so Y is not `s` on this title.

1. Title screen: Version 1.06.00, Data Pack 6.00.
2. Hook: lookups of pes19-x64-gate, pes19-x64-stun (repeated), ntl.service and info redirected;
   connects to 192.168.0.149:22000 and :5001 seen.
3. `GateInfo.php`: title_code PES2019, locale US, version 1.06.00. `CMD_GET_SVRVERSION`: the client
   reports patch 1.06.00, dlc 6.00 (the handler echoes them).
4. Gate frames accepted with no digest error. First session: `CMD_GET_SVRLIST`, `CMD_GET_URLLIST`,
   `CMD_GET_SVRVERSION`, `CMD_GET_SVRTIME`, `CMD_GET_EULA_NATION_CODE` (answered `nation_code` GB),
   `CMD_GET_EULA_NATION_LIST`, `CMD_DISCONNECT`; then `CMD_GET_URLLIST`, `CMD_GET_GLOBALINFOTITLELIST`,
   `CMD_DISCONNECT`. All NOERR. `get_stun_addr.php` was not requested in this run.
5. Screens: In-Game Text, controls, brightness, auto-save notice, then "Please select a
   Country/Region" (the list is the server's `nation_list`, here PES 2021's record shape: `name`,
   `nation_code`, `has_area`, `privacy_kind`; PES 2019's schema reads `nation_list_num` and
   `is_gdpr`). The choice ("cannot be changed later") was not sent to the server, and the next login
   asked for it again: open.
6. Terms of Use / Privacy Policy: each document opens in Steam's web overlay (the server served
   `/eula/pes`); "I agree" unlocks only after all three were opened. Accept led to a heartbeat
   (gate log: `svrtype="NotImplement"`, "unknown svrtype") and `POST /auth/steam` (fields msgid,
   rqid, urltype, ticket, steamid, package_type; SteamID accepted).
7. 130 ms later the client closed its gate connection and PES2019.exe exited, with no dialog
   captured and nothing in the launch log. The reply's body and why the client exited are not
   established: the next step is to read from the dump what follows the `CMD_AUTH_STEAM` reply
   (format, keys, and what ends the process), not to relaunch.

## Read after the first launch (from the dump)

1. **The HTTP body is MessagePack, not JSON (READ).** PES 2018's HTTP body handler passed a constant 0 to the
   reply parser (JSON). PES 2019's handler (0x14e87ade0) passes the value of a global, `0x1431058e4`, to the
   same parser (0x14e86be00: 0 is JSON, 1 is MessagePack, 2 means the gate default). The global is 1 in the
   dump, and a start-up routine (0x1493ba210) sets both it and the gate's default (`0x1431058e0`) to 1 through
   their setters. So `CMD_AUTH_STEAM` was answered with JSON (the `/pes2017` branch of `command_reply`:
   `{"msgid":..,"rqid":1,"result":"NOERR"}`, confirmed from the code) and the client parsed it as MessagePack,
   where `{` (0x7b) is a lone integer and not a map. That is the established mismatch. That the failed parse
   is what ended the process is INFERRED: the failure paths of the login task were not traced, and no
   `ExitProcess` caller was identified.
   Fixed: PES 2019 now gets its own url prefix, `/pes2019` (`PES2019_URL_PREFIX`), which keeps the
   older-generation treatment (no live data) but answers HTTP commands with MessagePack
   (`AssetService::command_reply`, `tests` in `assets.rs`). Rankings under that prefix use PES 2021's dialect
   (INFERRED from `is_deleted` in the reads). The EULA documents and other plain endpoints are unchanged.
2. **After a successful auth (INFERRED).** Nothing PES 2019-specific was found; the vocabulary is PES 2018's,
   whose same step went on to `CMD_GET_CHALLENGECODE`, `CMD_LOGIN`, `CMD_SEND_PSID`, `CMD_GET_PLAYERLIST`,
   `CMD_SET_LANGUAGE` and the main menu. The login task's classes are `onlinelogin::TaskLoginManager`,
   `menu::OnlineFlowLogin` and `onlinesystem::CommandObjectCmdAuthSteam` (vtable 0x142472670, whose handler
   sets flags on message ids 0x1030005 and 0x1030007).
3. **The heartbeat.** `NotImplement` is a client string (0x1422d33d8 and others), not an error. The
   "unknown svrtype" line is a log-only warning in `warn_on_context_mismatch`; the command is answered
   (`NOERR`, the schema reads only `msgid`, `rqid`, `result`). Nothing there ends a session. Tested.
4. **Nation list.** The decoder (0x150077c90) walks the entries as key/text pairs and reads `nation_code`,
   `is_gdpr` and `name`, each as text. PES 2021's record (`has_area`, `privacy_kind`) lacked `is_gdpr`; PES
   2019 now gets `{name, nation_code, is_gdpr:"NO"}` (the flag's values are CHOSEN: only a text value is safe
   if the decoder reads numbers from integers alone). No command sends the choice to the server, so a server
   reply cannot make the client skip the prompt. The client keeps it locally (`Country.bin`... `Country6.bin`
   at 0x1424790d0, INFERRED as the store) and reports it in `CMD_SET_CURRENTPLAYER` as `nation_code_select`
   next to `nation_code_ip`. The prompt came back because the process exited before that save, which is
   INFERRED, not read.

## Second networked launch, 2026-10-20 22:20 (OBSERVED)

With e538afd9 (HTTP replies MessagePack under `/pes2019`; `curl` of `/pes2019/auth/steam` answered a
MessagePack map `83 a5 6d 73 ...`): the Country/Region prompt came again (the first run exited before
saving it), the Terms were accepted, and the client stayed up after `/auth/steam`, so the JSON body
was the cause of the first run's exit. Then, all NOERR: `CMD_GET_CHALLENGECODE`, `CMD_LOGIN`,
`CMD_SEND_PSID`, `CMD_GET_PLAYERLIST`, `CMD_SET_LANGUAGE`, `CMD_DISCONNECT`; a second connection with
`CMD_LOGIN`, `CMD_SET_CURRENTPLAYER`, `CMD_GET_PLAYERINFO`, `CMD_GET_GP_ACHIEVEMENT`,
`CMD_GET_STORE_PRODUCT_LIST`, `CMD_SET_GP_ACHIEVEMENT`, `CMD_GET_STORE_TRANSACTION_STATE`, the
`LiveDataSetFlow` fetch ("There are currently no updates via Live Update.") and `CMD_SEND_LOG`. The
online main menu opened (: CO-OP Room List, GP 0, coins 0).

Quick Match: Live Update notice again, then `CMD_JOIN_ONLINE_MODE`, `CMD_SEND_IPANDPORT_NTL`,
`CMD_GET_GAME_TEAM_LIST`, `CMD_CHECK_CHEAT`, `CMD_GET_SERVER_ENV`, `CMD_GET_MATCH_ANALYZE_ENV`,
`CMD_GET_MANNER_WARN`, `CMD_GET_PRIVATEINFOTITLELIST`; Select Team (AaB), `CMD_GET_QUICKMATCHOPTION`,
Matchmaking Settings, `CMD_GET_MAINTENANCE_INFO`, `CMD_START_MATCHING`, and "Matchmaking: Searching for
an Opponent". No request was refused in the whole run.

Open: Cancel > Yes sends `CMD_CANCEL_MATCHING` (NOERR) but the client stays on the searching screen
(30 s and more), so it waits for something after the cancel (a push, as PES 2021's matching watch);
read it from the dump. A match needs a second client with its own Steam id.

## Cancel on "Searching for an Opponent" (READ, 2026-10-20)

`TaskQuickMatching` (vtable 0x142434640, update 0x14928b670) is the same state machine as PES 2021's
(`docs/pes2021-matching-sequence.md`). Its searching wait, state 5 (0x149286c60), has a 300 s guard and
polls the matching status in the shared context: status 0 or 1 (searching) keeps it waiting, 2 (found)
builds the member list, anything else takes the fail path (0x140ff8eb0, states 0x1a and 0x1c). When the
user confirms Cancel, the task creates the `CmdCancelMatching` command object (a 17-character class name at
0x142432f58) and goes on waiting. The cancel command's own completion does not change the status (its
handlers, 0x148fd49a0 and 0x1494d44c0, only fill the request and set two error flags), and its reply
decoder reads `msgid`, `rqid` and `result` only. The status leaves searching through the
`CMD_WATCH_MATCHING` handler, whose `matching_state` `CANCEL` (and `TIMEOUT`, `FAILED`) sets an error
status and ends the task (2021 table, same enum). So the server's NOERR to the cancel was right and not
enough: the player also needs a `CMD_WATCH_MATCHING` push with `matching_state="CANCEL"`. That the client
shows the idle search for the full 300 s without it is INFERRED from that wait, not observed to the end.

Fixed for PES 2018 and PES 2019 (`Pes2021World::render_world`): the World's `QuickMatchCancelled` message is
rendered as `{msg: CMD_WATCH_MATCHING, result: NOERR, player_num: 0, matching_state: CANCEL}`
(`pairing::watch_matching_cancelled`). PES 2017 and PES 2021 are untouched (they share the state machine
by the doc above, so their cancel is likely affected the same way; not changed without a run). A
tested silence guard: `a_cancelled_search_is_ended_on_the_matching_watch_for_pes_2018_and_2019`.

Next run: Cancel > Yes should leave the searching screen within a second, back to Select Team or the
Quick Match menu. If it does not, break at 0x149286c60 and read the status the loop compares.

## What the pairing push must carry for PES 2019

`CMD_WATCH_MATCHING`'s reply schema (49 fields) equals PES 2021's except that PES 2019 lacks
`is_same_group_match` and `join_compe_rating`; it has `is_deleted`, `is_entry_weekly_myclub`, `skill_rank`
and `weekly_point` per member, as PES 2021 does, and none of PES 2018's console id records. So the PES 2021
pairing push applies unchanged (`docs/pes2021-matching-sequence.md`, "the minimal pairing push":
`matching_state="FOUND"`, `result="NOERR"`, `player_num=2`, a two-element `member[]` with exactly one
`is_owner="YES"`, `pid`, `ntl_nat_type`, the `host_addr`, `reflexive_addr` and `relayed_addr` records,
sides `HOME`/`AWAY`, per recipient), with the extra fields simply absent. The follow-on commands
(`CMD_GET_GAMERELAY`, `CMD_SEND_MATCHING_RESULT`, `CMD_SET_GAMEMEMBER`/`ENV`, the sync notices) were not
compared field by field for PES 2019; `gap-report.txt` lists who answers each. Since the 2019 schema has no
`CMD_GET_TURN_SERVER_LIST`, no relay list is fetched.

## Third launch, 2026-10-20 23:08 (OBSERVED)

The Country/Region choice was kept this time (saved by the second run's
login). Quick Match > Go to Matchmaking > Cancel > Yes: `CMD_CANCEL_MATCHING` NOERR, then the
`CMD_WATCH_MATCHING` push with `matching_state` CANCEL (3b985ab1), and the client went straight back to
Matchmaking Settings.

## myClub cards (2026-10-21)

OBSERVED on a retail client: Online > myClub sent `CMD_JOIN_ONLINE_MODE`,
`CMD_SET_MYCLUB_VSCOM_GAMERESULT`, `CMD_GET_MYCLUB_SERVER_ENV`,
`CMD_GET_MYCLUB_USER_INFO` (team ANDERLECHT, gp 0), the procurable and feature
player lists, `CMD_GET_MYCLUB_GAMEPLAYERLIST` and `_COACHLIST` (bare `NOERR`)
and `_SQUADLIST` (`squad_list` empty), then `CMD_LEAVE_ONLINE_MODE` on its
own, back at the top menu. PES 2017 and PES 2021 open myClub with a starter
squad; PES 2019 had no card source.

What the client requires is INFERRED, not read. The three lists the client
asked for last were the empty ones and it left right after the last, so the
gate is one of: a card list with no card, a manager list with no manager, or
a squad list with no squad (and no `main_squad_id`). The consumer of the
squad list result was not found: its decoder is `0x150087d34` (in the merged
code the `.text` thunks jump to; the `squad_list` literal at `0x1426b8b18` is
referenced only from there) and the code after it is flow-obfuscated, so the
menu's own check was not isolated. The server therefore makes all three
non-empty, with a main squad and a cloud squad id. The retail check below
says which of the three it was only if it is run with one removed, which is
not worth a run.

Field shapes, READ from `corpus/pes2019/reference/command-schema.txt`
(extractor names only, no types; types are carried from PES 2021's same-named
fields, INFERRED):

- Card (`gameplayer_list[]`): PES 2017's card plus `gameplayer_unique_id`,
  `default_overall` and `default_rarity`, and without its `injury`. The
  schema also has `team_id`, `parameters` and `player_level_need_exp`;
  they are not sent.
- Manager (`coach_list[]`): `coach_unique_id` beside `coach_id`, no
  `adaptability`.
- Squad (`squad_list[]`, `squad`): `member_list[]` of `gameplayer_unique_id`,
  `gameplayer_id`, `uniform_number`, `player_level`, `parameters`,
  `default_rarity`; `coach_id_list` and `coach_unique_id_list`.
- `CMD_GET_MYCLUB_USER_INFO` has no `scout_agent_max` (PES 2017's field the
  vs COM gate needed), so it is not sent.
- Rarity spellings: the same five `PLAYER_RARITY_*` strings as PES 2021
  (`0x14268a0e8` to `0x14268a160`), READ.

Where the data comes from, READ from the install
(`Data/dt10_x64.cpk`, `common/etc/pesdb/`, then `download/dt80_*_x64.cpk`
update packs as for PES 2017 and PES 2021; `pes_gamedata::pes2019`):

| File | Record | Fields |
|---|---|---|
| `Player.bin` | 188 bytes, 13,805 | id `+0x04` (unique; all 13,637 assigned players among them), printed name `+0x8c` |
| `PlayerAssignment.bin` | 16 | player `+0x04`, team `+0x08`, u16 `+0x0c`: number low 7 bits, squad order from bit 10 |
| `Team.bin` | 1,468, 529 teams | id `+0x08`, name `+0xea`, three letters `+0x2ec`, manager id `+0x00` |
| `Coach.bin` | 100, 529 | id `+0x00`, name `+0x36` |

PES 2019 is not PES 2021's 312/1,532 layout and not PES 2017's 192/1,400.
PES 2020 is PES 2021's layout exactly (`pes_gamedata::pes2020`; 312, 1,532,
100, ids at the same offsets).

What is served, all CHOSEN where not stated (`crates/pes-era-keyvalue/src/pes2017_myclub.rs`,
`Gen::Pes2019` and `Gen::Pes2020`; the module is PES 2017's, with the record
shapes above):

- A club's first eighteen players and its manager, from the club the player's
  id picks, as the starter squad, once, on the first myClub read of a club
  that exists. It becomes the main and Cloud Match squad.
- `gameplayer_unique_id` is the player's id (one card per player).
  `default_rarity` is `PLAYER_RARITY_WHITE`. `default_overall` is 70: the
  abilities of PES 2019's player records are not decoded. No `parameters` are
  sent, so the client shows its own database's abilities, as PES 2021's
  client does for a card that sends none (READ there, `0x14101d600`).
- vs COM opponent, results, Last 20 strip: PES 2017's, with unique ids in
  the opponent's members. The Records page (`CMD_GET_GAMERESULTS`) keeps the
  handling it had.
- Storage under `pes2019.myclub.cards` and `.record` (PES 2020: `pes2020.`),
  beside the existing `pes2019.myclub.squads`.
- Config: `[myclub] pes2019_game_dir = "/path/to/PRO EVOLUTION SOCCER 2019"`
  (and `pes2020_game_dir`). Empty serves no cards, as before. The directory
  is the install root, the one holding `Data/` and `download/`.

Retail check: with the line set and the server restarted, Online > myClub
should open its main menu with the club ANDERLECHT (or the base club named
in user info; PES 2019's `Team.bin` holds Anderlecht), and Squad Management
should show eighteen players and a manager. The Records strip and vs COM
should work if the PES 2017 flow carries over; that is not established.
If the client still leaves myClub, the next candidates are `team_id` on each
card, the 108 `parameters`, and `player_level_need_exp`, in that order, and
`CMD_GET_MYCLUB_SERVER_ENV` (its `special_coach_list` and `market_scout_list`
are empty).

## Results from last 20 online matches: "NotImplement" team names (READ, 2026-10-22)

`CMD_GET_GAMERESULTS` is the one reply behind the screen (command objects
`CommandObjectCmdGetGameresults*`, vtables `0x1424037d8` and `0x1424038b8`, reply
handler slot 9 `0x140f6f970`, decoder `0x14fbbc8c0`). Its rows have no team name
field. READ: a row's `rlist` record holds `date`, `player` (0x170-byte records:
`pid`, the `pname` name record, `side`, `is_com`, `cpu_level`, `is_beginner`,
`is_follow`, `is_guest`), `team` (an array of numbers), `score`,
`match_category` and `gameend_reason`. The handler turns `team[0]` and `team[1]`
into a side's packed team id as `value << 14`, and the name and emblem come
from the client's own team table, not from the server.

- READ (`0x14136fbe0`, the team-record lookup): the id is `packed >> 14` (18
  bits). An id of 0, an id of `0x3ffff` (the client's "no team", which it sends as
  `home_team_id` in an abnormal end, OBSERVED 262143) and the range around it
  return a fixed default record (`db + 0x9531ec`) and no table record. That is
  INFERRED to be the record whose name text reads "NotImplement"; the string is the
  client's own default text for an unset string (the image holds 1,172 copies).
- READ: this server sends `team` from the match record (`team()` in
  `crates/pes-era-keyvalue/src/match_records.rs`), 0 for a side whose team was
  never reported. `crates/pes-era-keyvalue/src/pes2013_match.rs` `teams()` drops any
  number above 65535, so the `0x3ffff` an abnormal end reports is stored as "no
  team" and goes out as 0.
- INFERRED cause of the observed rows: all four rows read 0 - 0 and Draw with the
  same emblem on both sides, which is what rows of matches with no reported team
  (abandoned or no-contest endings, id 0) look like. PES 2021 shows real names
  ("ANDERLECHT") from the same code when a played match carries its team ids
  (OBSERVED).
- OBSERVED (gate log 2026-10-22): a played PES 2019 match reports
  `CMD_SEND_GAME_RESULT` carries `home_team_id` 101 and `away_team_id` 108 from both
  clients of a played match (262143 for both in an abnormal end), so a played match
  stores real ids.

No server change is made: nothing in the reply can carry a name, and an unknown
team has no value that makes the client look one up. What a client run must show:
play one Quick Match to full time and open Extras > Statistics > Results from
last 20 online matches. A row of that match naming the two teams confirms the
reading above; a row that still reads "NotImplement" with a real id means the
lookup at `0x14136fbe0` (mode word at `db + 0x145ff74`, key compare at
`0x14136c280`, which needs the full 32-bit key including the low 14 bits that
`value << 14` leaves at zero) does not find the team, and the next step is a
breakpoint at `0x14136fbe0` printing `rdx` and the returned record.

### The lookup key, read again (2026-10-30)

READ (decompiled `0x14136fbe0` and its search `0x14136c280`): the lookup takes
the 32-bit key `team << 14` that the results handler builds from `team[i]`
(the handler clears the low 14 bits, `& 0xffffc000`). After the checks above:

- the key's low 14 bits are a record index only when the data mode word
  (`db + 0x145ff74`) is 2, and then the record is `db + 0x7724f4 + index *
  0x5ec` for an index below `0x28b`. With the low bits cleared that is record 0,
  which is a real team, so the "NotImplement" rows are not that mode;
- in the other mode the table is searched for a record whose first dword equals
  the key exactly, both the low 14 bits and the high 18. A team whose stored key
  has non-zero low bits can never be found from a `team[i]` value, because the
  handler zeroes them. Whether any 2019 team has such a key is not in the image
  (the team table is filled at run time and is absent from the title-screen
  dump), so it stays INFERRED that a played match's ids resolve.

The server sends the ids the client reported (`home_team_id`, `away_team_id`),
which the client itself computes as `key >> 14`, so the round trip is exact when
the low bits are zero. Nothing in the reply can name a team, so there is no
server change. Client checklist, in order:

1. Play one Quick Match to full time; open Extras > Statistics > Results from
   last 20 online matches. Both teams named: the ids resolve and the earlier
   rows were matches with no team. Still "NotImplement" on the new row with
   real ids in the gate log: the lookup does not find them, the cause is a key
   with non-zero low bits, and the next step is a breakpoint at `0x14136fbe0`
   printing `rdx` and the returned record.
2. Open the older rows: they should still read "NotImplement" (ids 0).


### Client run on played matches (OBSERVED, 2026-10-30)

Two clients played two Quick Matches to full time (0-0, Anderlecht against Cercle Brugge). The match store held
team 174 (Anderlecht) and 2009 (Cercle Brugge) for the two sides, the ids the clients picked in team select, and
`CMD_GET_GAMERESULTS` carried them in `team`. The results list showed both matches with the right emblems and the
text "NotImplement" for both names, the same as the rows of matches with no team.

A breakpoint on the client's team lookup (`0x14136fbe0`) while the list opened showed it called with keys
`0x2b8000` (174 `<< 14`) and `0x1f64000` (2009 `<< 14`) from two callers, `0x148475765` and `0x1482f34b2`. Both build
an emblem file name from `key >> 14` (an id printed with a format string, then a path). The record returned for key
`0x1f64000` holds the ASCII name `CERCLE BRUGGE` at offset 4 and a short name `CER` further on. So the ids are right
and the lookup finds the teams; the name text the row shows is not read through this lookup. The earlier statements
here that the rows were matches with no team, and that no server change can matter, are superseded: the second is not
established either way, because the path that produces the name text was not found. Next step: find the reader of the
per-player entries (0x40 bytes, packed team key at offset 0x30) that the handler `0x148eeaf60` builds, for example by
a read watchpoint on a live entry after the list opens. A debugger stopped for a few seconds drops the online session,
so set the watchpoint before opening the list and continue at once.


### The name text is the player name, from `pname` (OBSERVED, 2026-10-31)

The two "NotImplement" strings in each row were the players' names, not team names; the rows name no team. A
breakpoint on the entry builder `0x1491aa240` (called from the handler `0x148eeaf60` at `0x148eeb6a9` with the player
record's name string, `rdx`) showed `rdx` already holding "NotImplement" in both of the `pname` record's text fields
when the decoder handed the record over, and the 0x40-byte entry built from it carried the same text and its hash
(`0x7457986c`). Write watchpoints on the handler's two stack team objects showed the text arriving only by the
objects' copy-assignment from those entries (`0x148885d90`); the lookup branch in the list push (`0x148d644b9`) never
ran because the entry's id field is not -1. So nothing in the team table is involved in the text. The decoder reads
`pname` (`name`, `xuid_one`, `psn_user_id`, `is_deleted`) under each `player`; the PES 2017-shaped reply sent `name`
only.

FIXED: `match_records::game_results_2019` adds the `pname` record (`pairing::player_name`) to each player. Client run,
one client, two stored matches: both rows read "SteamIdA" and "Bruno" with the Anderlecht and Cercle Brugge emblems
. The other "NotImplement" the client shows (the default room name "Room
NotImplement") is not explained by this and stays open.
