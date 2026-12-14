# PES 2020 bring-up

Installed through Steam (app 996470, build 1.08.01), dumped once with no hook,
read statically, served as `Title::Pes2020` by PES 2021's handlers. It has
since been launched against this server and is `Support::Verified`; what was
observed is in the PES 2020 section of `docs/titles.md`. Tags: READ (from code
or data in the image), INFERRED (from the image plus a sibling title, nothing
run), CHOSEN (this project's value). Every address is a virtual address in the
image (base `0x140000000`). The method and tooling are those of
`docs/pes2019-bringup.md`; this file records what PES 2020 reads and where it
differs from PES 2021, which is the reason for the title: PES 2021 is a season
update of PES 2020 and the two speak the same protocol with a small set of
differences listed below.

## The dump

OBSERVED: `PES2020.exe` is 64-bit, image base `0x140000000`, size
`0x18ffd000`, copy-protected. A dump with no hook, 150 s after launch
(`DUMP_EXE=PES2020.exe DUMP_WAIT=150 DUMP_FIND=600
DUMP_RANGE=0x140000000,0x158ffd000 a local client-run script ...
a local client-run script), wrote 102,397 pages and 0 unreadable. `.pdata` lists
157,514 functions (code extent 0x140001000-0x158f5515a). The Ghidra project
imported with the PES 2019 recipe (`PROCESSOR=x86:LE:64:default PE_LOADER=1`,
seeds from `tools/ghidra/seed-pdata.py`, `tools/pe32-unmap.py` with the
section flags widened). `tools/pes2019-command-schema.py` (the wrapper that
follows `jmp` thunks in the vtables) works unchanged and finds 392 commands.

## Read from the dump, against PES 2021 and PES 2019

| Question | PES 2020 | Compared | Tag |
|---|---|---|---|
| Gate host | `pes20-x64-gate.cs.konami.net` (0x142829b68, table slot 0x143465060); the host getter 0x14c3e8140 falls back to it | PES 2019: `pes19-x64-gate`; PES 2021: `pes21-x64-gate` | READ |
| Gate port | TCP 10000: the getter 0x14c3e8b50 returns 10000 unless the QA-file lookup 0x14115f390 finds an override | same constant in PES 2018, 2019 and 2021 | READ |
| QA override files | the same six (`QACheckGate.bin` ... `OnlineModeCheck.bin`, table 0x1434650c0, six 24-byte entries) | same | READ |
| TLS on the gate | none: `NclMio` and `NclEnhancedMio`, own encryption (no TLS reference) | same | READ (strings), INFERRED (no reference found) |
| STUN host | `pes20-x64-stun.cs.konami.net` (0x142829bb8) | PES 2019: `pes19-x64-stun` | READ |
| STUN port | UDP 3478: 0xd96 is stored as the port beside a host-name buffer in 0x1411c2f70 | PES 2019: INFERRED the same | READ for the constant, INFERRED that the host is the STUN host |
| XOR key | `5b 9f 2e 64` at 0x1434a4bcc (one occurrence), key index `(i-2..i+1) & 3`, payload offset 0x18 | PES 2019: same key, same code shape | READ (`frame.c`) |
| Header | payload length at most 0x410 (compared as `< 0x411`), 0x18-byte header region | same | READ |
| Blowfish key | the 56-byte key at 0x143464fa0 (one occurrence), byte-identical to `BLOWFISH_PES2013` in `crates/pes-proto/src/crypt.rs` | PES 2019: same | READ |
| AES path | same classes (`NclEnhancedMio`, `DivBufForEasyEncryptionVer`, `apiLevel`, BCrypt `AES` and `ChainingModeCBC` as UTF-16 at 0x1429f322e); `CMD_SET_CURRENTPLAYER` still reads `key` and `key_size` | PES 2019 and 2021: same | READ (strings, schema); the classifier was not decompiled |
| Gate body | MessagePack | PES 2021: MessagePack | READ: the gate default selector 0x143705660 is 1 |
| HTTP body | MessagePack: the reply handler 0x14182f790 passes the getter 0x14182e0e0 (the global 0x143705664, 1 in the dump) to the parser 0x14182ba80, where 0 is JSON, 1 MessagePack, 2 the gate default | PES 2021: MessagePack. PES 2019 has the identical code (0x14e87ade0, 0x1431058e4) | READ (`http-body-and-port.c`) |
| HTTP kinds | 28 commands carry `urltype` (`corpus/pes2020/reference/http-urltypes.txt`) | PES 2021 has 34 (the difference is the four commands below plus the Konami ID and EFP ones) | READ |
| Pre-gate HTTP | `GET http://pes20-x64-gate.cs.konami.net/pes20_x64/stun/get_stun_addr.php` with `platform=` and `region=REGION_EU/US/JP/ASIA` (0x142829e60, builder 0x1411f0e30, body check 0x1411f0ce0 "STUN ADDR empty.", failure only logs) | PES 2019: the same call at `/pes19_x64/` | READ |
| Info URL | `http://info.service.konami.net/XME995-E1/info/` (0x142829b88) | PES 2019 `XME996-E1` | READ |
| `GateInfo.php` | ten URLs at 0x142a09268 (two internal hosts, http and https forms of `ntl`, `ntljp`, `ntleu`, `ntlus`); the request carries `apiLevel` (0x142a08a0d) | PES 2019: identical | READ |
| Build | `1.08.01` (0x142913d98), source path `f:\pes2020\patch10801\pes20\...` | PES 2021 server answers `1.07.02`; PES 2019 is 1.06.00 | READ |
| Server list names | `GATE`, `ACCOUNT`, `MENU` | same | READ (strings) |
| Trial host | `pes18-trial.cs.konami.net` and `get_trial_url_list.php` still present | PES 2019: same | READ |

CHOSEN: nothing in the table is a project value except the data pack
fallback below. The data pack version PES 2020 reports on its title screen was
not read: `Versions::pes2020()` uses `0.00` as PES 2019 does, and the handler
echoes the client's own `patch_version` and `dlc_version` (OBSERVED for PES
2019 on its launch: the client reported 1.06.00 and 6.00 and was told the same).

## The command table

`corpus/pes2020/reference/command-names.txt`: 440 `CMD_` names and 3 `MSG_`
names (`MSG_HEADER_LEN`, `MSG_BODY_LEN`, `MSG_ENHANCED_HEADER_LEN`).
`command-schema.txt`: 392 commands (`tools/pes2019-command-schema.py`, no
types), and `http-urltypes.txt` (28 HTTP commands).

Against PES 2021 (`corpus/pes2021/reference/command-schema.txt`, 399):

- 391 of PES 2020's names are in PES 2021's schema. 8 PES 2021 names are absent
  from the image: the eFootball Point commands (`CMD_GET_E_FOOTBALL_POINT`,
  `CMD_EXCHANGE_E_FOOTBALL_POINT`, `CMD_GET_EFP_MOST_RECENTLY_EXPIRED_POINTS`,
  `CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST`), `CMD_GET_EULA_AREA_LIST`,
  `CMD_GET_KONAMIID_LINK_URL`, `CMD_GET_STEAM_REPAYMENT` and
  `CMD_CHECK_MYCLUB_BUY_COIN`. PES 2020 has `CMD_GET_IS_KONAMIID_REGISTRATION_AGE`
  and `CMD_SET_KONAMIID_EULA_AGREEMENT` (Konami ID commands, HTTP) that PES
  2021's schema lacks.
- Of the 390 commands in both schemas, 361 have identical request and reply
  field names. The 29 that differ are: `team_id` read by PES 2021 in 16
  myClub, matchday and league replies (absent in 2020); the nation list (2020
  reads `is_gdpr`, 2021 reads `has_area` and `privacy_kind`; 2020's
  `CMD_GET_EULA_NATION_CODE` has no `area_code`); `CMD_SET_CURRENTPLAYER` (2021
  adds `area_code_ip`, `area_code_select`, `lang` to the request and five
  `*_server`/`is_select_code_changed` fields to the reply); `CMD_GET_SVRVERSION`
  (2021 reads two more `eula_privacy_policy_*` versions); the Konami ID
  cooperation commands (2021's e-Football Point flags); and the relay, TURN and
  myClub-present commands below.
- Identity is PES 2021's: 67 commands carry `is_deleted` (PES 2021: 67; PES
  2019: 71), 34 carry `gameplayer_unique_id` (PES 2021: 34), no console ids.
- The lobby vocabulary is PES 2021's, not PES 2019's: no `CMD_GET_PLAYERLIST`,
  `CMD_GET_GAMEPLAN`, `CMD_SET_GAMEPLAN` or `COMPLG` family in the image, and
  the list actions include `RELOAD` (0x14283a96c) beside `UPDATE`,
  `RESULTWAIT` and `AppointOwner`. So `Title::is_2017_dialect()` is false.
- `CMD_GET_GAMERELAY`, `CMD_GET_GAMERELAY_QUALITYCHECKLIST`,
  `CMD_GET_TURN_SERVER_LIST` and `CMD_RECV_MYCLUB_PRESENT` are gate (TCP)
  commands in this build: their request classes send `svrtype` and `client`
  and no `urltype`, and no bare `GET_GAMERELAY` or `GET_TURN_SERVER_LIST` kind
  string exists in the image. PES 2021 posts all four over HTTP. The
  server answers them on the gate with the schema's `NOERR` alone, so the
  relay and TURN list are unavailable to PES 2020 clients until a gate-side
  handler is written (SEAM, below).
- Matchday commands (`CMD_GET_MATCHDAY_*`, `CMD_JOIN_MATCHDAY*`, ...) are
  present, as in PES 2021 and not in PES 2019.

### The gap report

`corpus/pes2020/reference/gap-report.txt` is generated by
`crates/pes-era-keyvalue/tests/pes2020_gap_report.rs` (regenerate with
`PES2020_GAP_WRITE=<path> cargo test --test pes2020_gap_report -- --ignored
write_the_report`; the guard test fails on a stale file and on any command
nothing answers). All 443 names are classified: 28 HTTP, 24 relay records, 7
internal markers, 4 console-only, 3 not sent, and the rest server commands, of
which 194 are answered by a handler PES 2019 and PES 2021 share, 27 by PES
2021's, and 156 by the catalog or the schema (result alone, fields defaulted).
Seven have no schema class and are acknowledged with `NOERR`
(`PES2020_UNREAD` in `schema.rs`): `CMD_ADD_MYCLUB_SUBSCRIPTION_GAMEPLAYER`,
`CMD_GET_AGING_REVISION`, `CMD_GET_MYCLUB_GAMEPLAYER_NEED_EXPERIENCELIST`,
`CMD_GET_MYCLUB_SUBSCRIPTION_MY_GAMEPLAYERLIST`, `CMD_LOGIN_KONAMIID`,
`CMD_SET_KONAMIID_CREATE`, `CMD_SET_KONAMIID_PASSWORD_REMINDER`.

### The 13 NO SCHEMA commands (READ, 2026-10-22)

Method: find each name string in the unmapped image, then every RIP-relative
`lea` that loads it (a class constructor or decoder references its name; a
catalog or error-table entry does not).

- Catalog name only, one string and no code reference, so no request or reply
  class exists and the client cannot send or decode the command:
  `CMD_GET_AGING_REVISION`, `CMD_GET_BEGINNERRATING`,
  `CMD_GET_COMPLG_MYENTRY_COMPEID`,
  `CMD_GET_MYCLUB_GAMEPLAYER_NEED_EXPERIENCELIST`,
  `CMD_GET_MYCLUB_SUBSCRIPTION_MY_GAMEPLAYERLIST`, `CMD_SET_TRACKRECORD`,
  `CMD_WATCHEND_LOBBY_MATCH_LIST`.
- `CMD_ADD_MYCLUB_SUBSCRIPTION_GAMEPLAYER`: four strings, all in the command
  error table (0x284d1b8 and on, pairs such as `ERR_WISH_LIST_MAX`,
  `ERR_ENABLE_BUY_NUM`, `ERR_DATABASE`, `ERR_COMMAND_BLOCKED`), none loaded by
  code. The table exists; the codec does not. NOERR is never asked.
- `CMD_LOGIN_KONAMIID`, `CMD_SET_KONAMIID_CREATE`,
  `CMD_SET_KONAMIID_PASSWORD_REMINDER`: Online Settings script requests over
  `KONAMIID_API` as in PES 2018 (`docs/pes2018-reply-audit.md`); the service
  answers `ERR_KONAMIID_MAINTENANCE`.
- `CMD_GET_MATCHID` (code references 0x1b78a39, 0x1b78b19) and `CMD_SEND_LOG`
  (0x238b99e, 0x238baf9): referenced by code, answered by the shared menu
  handlers. Their reply types were not decompiled for PES 2020; INFERRED from
  PES 2018, where `match_id` is a string.

## What was added

- `Title::Pes2020` (`crates/pes-proto/src/title.rs`): spec id `pes2020`, gate
  port 10000, PES 2021's framing and roles (`..Title::Pes2021.spec()`),
  `Support::Verified`; the observed modes are listed in the PES 2020 section of `docs/titles.md`.
- Served by PES 2021's handlers everywhere a command matches: the body format,
  the gate and menu chain, `generation_urls` under PES 2021's empty prefix
  (the HTTP body format is the same, so there is no `/pes2020` prefix), rooms,
  pairing, division, news, clan, co-op and follow handlers, the settings
  handler (own gameplan keys `pes2020.*`), the myClub engine (own keys
  `pes2020.myclub.*`; PES 2021's economy catalogue is not attached, because
  PES 2020's card records were not compared), and the World's cancel push.
- Gate: PES 2020 reads PES 2019's nation record (`is_gdpr`), so it takes
  `nations_2019`; PES 2021's reply is unchanged (tested). `Versions::pes2020()`
  (1.08.01 READ; data pack 0.00 CHOSEN, echoed from the client when it sends
  it).
- Not applied to PES 2020: `pes2018_reply::conform` (PES 2018 and 2019 decoder
  types), the PES 2017 server-env-as-text rule and the Team Play relay.
- The STUN-address route `/pes20_x64/stun/get_stun_addr.php` in the asset
  service (body: this server's bare host, CHOSEN as for PES 2019).
- `tools/pes20/pes-dnshook.toml.example`, the client-config names
  (`pes20-x64-gate`, `pes20-x64-stun`, `PES2020.exe`), the 64-bit hook bundle
  entry, the `revoserver.toml` entry (`own_ports = { gate = 23000 }`, CHOSEN,
  after 20000, 21000 and 22000), `corpus/pes2020/reference/`,
  `tests/pes2020_gate.rs` and `tests/pes2020_gap_report.rs`.

## Not read, and open

1. The data pack version and the title-screen text PES 2020 shows (the first
   launch records it).
2. The AES classifier: ids and key delivery were not decompiled. The server
   sends no `key`, as for PES 2019 and PES 2021 (which work without), so no
   AES frame is expected; a frame id with bit 0x1000 would mean otherwise.
3. The gate-side `CMD_GET_GAMERELAY`, `CMD_GET_TURN_SERVER_LIST` and
   `CMD_RECV_MYCLUB_PRESENT` (SEAM: `NOERR` alone; the relay logic lives in
   the asset service for PES 2021's HTTP form).
4. The type of every reply field PES 2020's decoders read; the extractor
   reports names only. PES 2021's replies are used as they are.
5. Whether `get_stun_addr.php` is requested at all and what its body must be.
6. PES 2020's own `CMD_GET_EULA_NATION_LIST` request (`lang`) and whether the
   choice is kept locally, as for PES 2019 (`Country*.bin`).

## Checklist for the first networked launch

Setup: the 64-bit hook as `dinput8.dll` beside `PES2020.exe`;
`tools/pes20/pes-dnshook.toml.example` as `pes-dnshook.toml` with `to` set to
the server's LAN address (STUN is UDP: not loopback); a server with the
`pes2020` block of `revoserver.toml` (gate 23000 via the hook; the asset HTTP
port reachable from the client on 80 and 443); a recording `pes-proxy --raw` in
front of 23000 and the asset port if a capture is wanted; Steam running and
signed in; a local client-run script. No `DUMP_` options and no second client.

1. Confirm the server build first (`curl` the asset port, check the container
   was rebuilt; `curl /pes20_x64/stun/get_stun_addr.php` answers the host),
   then read `pes-dnshook.log`: which names are looked up and in what order.
   Expected: `pes20-x64-stun` (repeated), the `ntl*` names, `info`,
   `pes20-x64-gate`.
2. Whether `GET /pes20_x64/stun/get_stun_addr.php?platform=...&region=...`
   arrives on the asset port, and what `platform` is. If it never arrives the
   hook's port 80 rule is not in force; if it arrives and the client then
   errors, the body format is wrong: attach and read the string it stores
   (a gdb session, as for PES 2019).
3. `GateInfo.php`: which of the ten URLs, the `version` (expected 1.08.01) and
   `apiLevel`.
4. The first gate frame: its id (bit 0x1000 would mean the AES path), the first
   command (expected `CMD_GET_SVRLIST`, `svrtype=GATE`), and the XOR/MD5
   validating without a digest error in the server log.
5. `CMD_GET_SVRVERSION`: the `patch_version` and `dlc_version` reported. Record
   the real data pack version and set `Versions::pes2020()`.
6. `CMD_GET_URLLIST`, `CMD_GET_EULA_NATION_CODE`, `CMD_GET_EULA_NATION_LIST`:
   the Country/Region screen (entries have `name`, `nation_code`, `is_gdpr`),
   then the Terms of Use. Confirm the HTTP replies are accepted as MessagePack
   at `/auth/steam`: the client must stay up 130 ms past the reply (the PES
   2019 failure mode).
7. `CMD_AUTH_STEAM` on HTTP, `CMD_LOGIN`, `CMD_SET_CURRENTPLAYER` (note
   `stun_addr`, `nation_code_ip`, `nation_code_select`), `CMD_GET_PLAYERINFO`,
   the main menu. Screenshot each screen and record any on-screen code; an
   error code is a literal pushed at its failure site.
8. Quick Match: the Live Update notice (PES 2021's live-data handler answers
   "no updates"), `CMD_GET_QUICKMATCHOPTION`, the searching screen, and Cancel
   (the `CANCEL` push on the matching watch should return it to the settings).
9. Only then the online modes, one at a time, with the gap report open.

## First networked launches, 2026-10-21 (OBSERVED)

Hook installed (64-bit `dinput8.dll`, the example config with `to = "192.168.0.149"`), server with the
`pes2020` block (gate on 23000). The first launch exited within a minute, before any lookup (the hook log
ends at a Steam registry read); a launch without the hook ran to the title screen (1.08.01, Data Pack
8.00), and the next launch with the hook ran normally, so the first exit was not reproduced.

1. GateInfo, then on the gate `CMD_GET_SVRLIST`, `CMD_GET_URLLIST`, `CMD_GET_SVRVERSION` (the client
   reports patch 1.08.01, dlc 8.00), `CMD_GET_SVRTIME`, `CMD_GET_EULA_NATION_LIST`,
   `CMD_GET_EULA_NATION_CODE`, `CMD_DISCONNECT`; the Country/Region list with the `is_gdpr` records;
   the Terms (each opens in Steam's overlay; "I agree" unlocks after all three).
2. `/auth/steam` (MessagePack) accepted; `CMD_GET_CHALLENGECODE`, `CMD_LOGIN`, `CMD_SEND_PSID`,
   `CMD_GET_PLAYER_DATA`, `CMD_SET_LANGUAGE`, a second `CMD_LOGIN`, `CMD_SET_CURRENTPLAYER`, store and
   achievement commands, all NOERR.
3. On the first run the root-path `LiveDataSetFlow` offered PES 2021's live-data package and the
   client started downloading it ("Downloading new data assets", 29%); the game was stopped. Fixed
   with a `/pes2020` prefix that gets PES 2019's treatment (1c7364a2): "No new Live Update available."
4. The online top menu (Kick Off, eFootball, ...), then eFootball > Quick Match: `CMD_JOIN_ONLINE_MODE`
   and the rest of PES 2021's sequence, Select Team, `CMD_GET_QUICKMATCHOPTION`, Matchmaking Settings,
   `CMD_START_MATCHING`, "Searching for an opponent"; Cancel > Yes gets the CANCEL push and returns to
   Matchmaking Settings. No request refused.

Open: a match (a second client, another Steam id and prefix); the partial PES 2021 live-data download
of the first run may have left files in the client's cache (not checked).

## Quick Match pairing: the 41 s timeout was `pid` 0, 2026-10-21

OBSERVED (two retail clients, accounts 2233764731 and 2400500286, gate log 16:44-16:50): both clients are paired
(`CMD_WATCH_MATCHING` FINISH), call `CMD_GET_GAMERELAY` (answered `P2P`), then send the in-room notices, and
about 41 s after pairing both send `CMD_SET_GAMERELAY_CHECK_RES` `ER_MATCHING_RETRY` `failed_reason` 2 and
fall back to a stale "Searching" screen. Twice, identical.

Compared with the passing PES 2019 run (same P2P answer, checked ok within 2 s), the only difference in the
traffic is the notices the clients send:

- PES 2019: `CMD_SEND_SYNC_NOTICE`/`CMD_SEND_SYSTEM_NOTICE` carry `pid_list` naming the opponent, the opponent
  receives `START`/`END`, the check passes.
- PES 2020: `CMD_SEND_SYNC_NOTICE` carries `pid_list [0, 0]` (`data` `"0,0,"`) and `CMD_SEND_SYSTEM_NOTICE`
  `START` carries an empty `pid_list` (`pid_list_num` 0). The `START` is sent about 11 s after pairing, after
  `CMD_GET_SERVER_ENV` and `CMD_GET_TURN_SERVER_LIST`. The opponent never receives it. The client gives up
  30 s later (the `failed_reason` 2 wait).

Cause (READ from the reply, consistent with the rule already recorded in `pes2021_clan.rs`: a negative integer
reads as 0 in this client's decoders): the `member[].pid` of `CMD_WATCH_MATCHING` was written from the signed
32-bit `ProfileId`. Both PES 2020 accounts are above 2^31, so the pids went out as -2061202565 and
-1894467010, the client read both as 0, and it had no opponent to address. The PES 2019 accounts (below 2^31)
and PES 2021's Steam-low-bits ids never hit it. The addresses (`host_addr`, `reflexive_addr`, `relayed_addr`,
`ntl_nat_type`), the `CMD_GET_GAMERELAY` reply, `CMD_GET_SERVER_ENV` and `CMD_GET_MATCHID` were equal in kind to
the passing runs; the TURN list reply is an empty acknowledgment in all of them.

Fix: the pairing and the result's player records write `pid` as the unsigned id
(`pes2021_world.rs`, test `a_pairing_lists_an_account_id_above_two_to_the_31_unsigned`), and the result-line
lookup in `pairing.rs` compares unsigned. Not verified on a client. Retail check: two PES 2020 clients,
eFootball > Quick Match, 5 minute match; expected: the sync notice carries both pids in the gate log, the check
returns `NOERR`, the match starts.

Not read from the client: what exactly `failed_reason` 2 waits on. The 30 s after `START` fits a missing START
notice from the opponent; the Ghidra pass was not run because the traffic pinned the cause.

## Quick Match after the pid fix: the peer link never forms, 2026-10-21

OBSERVED (gate log 17:13-17:20, three runs): with the unsigned pids the notices now name the right opponent
(`CMD_SEND_SYNC_NOTICE` `pid_list [opponent]`, `START` delivered to the other client), both get
`CMD_GET_GAMERELAY` `P2P`, an empty `CMD_GET_TURN_SERVER_LIST` (twice each), and 30 s later both send
`CMD_SET_GAMERELAY_CHECK_RES` `ER_MATCHING_RETRY` `failed_reason` 2. `END` is never sent by either client.

What the member records and env replies show (nothing server-side wrong in them):

- `host_addr` and `reflexive_addr` are equal, `relayed_addr` family 0. `sa_data` is base64 of fourteen bytes:
  port big-endian, two zero bytes, IPv4, zeros (`92ff0000c0a80095...` is 192.168.0.149 port 37631). The record
  is the sender's `CMD_SEND_IPANDPORT_NTL` unchanged. `ntl_nat_type` is 271581233 (0x10300031) in every
  passing and failing run, sent by the client, so it is not a value to correct.
- Each client re-sends `CMD_SEND_IPANDPORT_NTL` with a new port after every failed attempt (its NTL socket is
  rebuilt: the STUN mapped port 25874 in the agent log equals the port of the 17:20:39 send). The first
  reproduction paired on ports sent 1.5 and 2 minutes earlier, so staleness is not the cause there. The
  17:20:04 pairing did use one stale port (client two's last send was 17:14:22), a separate hazard.
- The STUN agent log (`mapping and filtering tests succeed against 192.168.0.149:3478/3479`, keepalives with
  the `RP_P2P_HEADER` attribute) was read after the next search had rebuilt NTL, so it says nothing about the
  failed attempt.

What `failed_reason` 2 is (READ, PES 2021's `TaskMatchSession`, `task-match-session.c`, state `0xb`, global written just before `SetConfig`): the stage the match session had
reached, "peer link being configured". Any later failure, including the 30 s wait for the link, reports it.
So it says the link was never up, not why.

Cause (INFERRED from three observations, not read from a failing trace): the room path has no relay offer, and peer to peer between two clients was not established in testing for any title here:

1. PES 2019's pass is not a link. Its flow sends no `CMD_SEND_SYNC_NOTICE` or TURN request, and `START` and
   `END` arrive 0.3 s apart (14:06).
2. PES 2021's pass at 16:08:59 used the terminating game relay: the HTTP `/gamerelay` was answered `SC` with
   `192.168.0.149:41000` and both clients linked to the relay (`game_relay: link secure`, `member list sent`).
   Its `CMD_GET_GAMERELAY` never reaches the gate log because it is an HTTP command.
3. PES 2020 asks for the relay over the gate, and the gate handler answered `P2P` unless the player was in a
   PES 2017 Team Play room. The configured `[game_relay] quick_match = true` was therefore never applied to it.

PES 2020's client has the same client-server strategy and link as PES 2021 (RTTI `MultiplaySessionStrategyCsClient`,
`CsClientSession`, the key-exchange constant at `0x142b69cd0`). The CS link key built inline at `0x14118b2e0`
(64 dwords stored from `0x14118b79e`) equals PES 2021's `LINK_KEY_CS` byte for byte (checked by parsing the
stores), so the terminating relay opens its key exchange. The reply decoder `0x141c0c520` reads `game_sycom`
at the top level and a nested `gamerelay` record with `gamerelay_index`, `ip_addr`, `port`, `grid`, the shape
the gate handler already builds for PES 2017.

Fix: `Pes2021MenuHandler::match_relay` (`pes2021_menu.rs`, `MatchRelay`), set for PES 2020 only and fed from the
same selection as the HTTP route (`main.rs`: quick match, co-op, Team Play, whatever the `[game_relay]`
settings allow). Test `a_match_relay_is_named_for_the_player_it_applies_to`. Needs `[game_relay] enabled` and
`quick_match = true`, as for PES 2021; a server restart picks it up.

Not verified on a client. A P2P test between two networks (no relay) is the only way to learn whether the mesh forms; the relay path is the one expected to pass. Retail check: restart the server with the
game relay on, two PES 2020 clients, eFootball > Quick Match, 5 minute match. Expected in the gate log:
`game relay issued pid=... port=410xx` for the gate's `CMD_GET_GAMERELAY` reply, `game_relay: link secure` for
both clients, `CMD_SET_GAMERELAY_CHECK_RES` `NOERR`. If the clients do not link, read what the relay logs for a
PES 2020 key exchange; a `no key opens` line would mean the exchange differs from PES 2021's despite the equal key.

## Friendly Match Lobby: the client has no relay path for the room, 2026-10-21

OBSERVED (gate log 19:56-19:58, players 2400500286 host and 2233764731 guest): room create, list, preview and `CMD_JOIN_ROOM_NTL` work, both
clients then run the match-session commands (`CMD_GET_MATCHID`, `CMD_SEND_SYNC_NOTICE` naming the other pid, `CMD_GET_SERVER_ENV`,
`CMD_GET_TURN_SERVER_LIST`, `CMD_SEND_SYSTEM_NOTICE` `START`), nothing follows, and 30 s later both send `CMD_LEAVE_ROOM` with
`error_code` `MXNV_0013` ("Unable to connect."). Neither sends `CMD_GET_GAMERELAY` or an HTTP relay request.

Where the decision is made (READ, decompile in `lobby-connect-match-session.c`): the room's connect task
`TaskLobbyConnectMatchSession`, update `0x1421591e0`, created by the flow process `OnlineLobbyConnectMatchSessionFree` (update `0x14136c1a0`,
the Team Play twin is `...Multi`). It has two concrete classes with the same update function and different virtual slots:

| | Free lobby (Friendly Match Lobby), vtable `0x142b9e080` | MOM lobby (Team Play), vtable `0x142b9e018` |
|---|---|---|
| slot 10, +0x50, state 0, "peer to peer first" | `0x141df7880`, returns 1 | `0x141fd58c0`, returns 0 |
| slot 11, +0x58, state 3, "ask for the game relay" | `0x141fd58c0`, returns 0 | `0x141df7880`, returns 1 |

The task writes the room's members into the relay record `R` as type 1 (peer to peer) and starts `TaskMatchSession`; when that link does not
come up it takes state 3, and for the Free lobby the relay test is false, so it ends in state 8 (failure) without sending anything to the
server. The `CmdGetGamerelayFreeLobby` object exists (slot 7) and is never built for this lobby. Team Play skips state 1 and goes straight to
`CMD_GET_GAMERELAY` (type 2, client-server, `ip_addr:port` from the reply), as PES 2017's does. No reply field (`CMD_JOIN_ROOM_NTL`,
`CMD_CREATEJOIN_ROOM`, `CMD_GET_SERVER_ENV`, the lobby list's `gamerelay_index`, `CMD_JOIN_LOBBY`'s `gamerelay_web_url`) is read on this path:
the command schema has none, and the two booleans above are constants. So there is no value that makes the Friendly Match Lobby use the
relay, and nothing was changed on the server for it. INFERRED, not read: PES 2021 has the same task shape, so its Friendly lobby is peer to peer too.

The only other server-side lever on that link is TURN: `P2pFullMeshWithTurn` allocates from the list `CMD_GET_TURN_SERVER_LIST` returns (an
empty acknowledgment today for PES 2020, which asks over the gate where PES 2021 asks over HTTP; the reply also carries `turn_account`).
`docs/konami-turn.md` records that the TURN path did not carry peer data for PES 2021 co-op, so it is not offered here as a fix.

Room-path pids, audited after e32e3088: `room_owner`, `list_data` (`pid`, `room_player_id`), `CMD_WATCH_ROOMSTATE` `owner_pid`, the entry list
and the `PeerAddresses` render all go through `pes_world::ids::wire_pid` and the 19:57-19:58 log shows them unsigned (2400500286,
2233764731). The World's own `ProfileId(-1894467010)` log lines are internal. No signed pid remains on the room path.

Open: why the direct link does not form between two PES 2020 clients (the same failure Quick Match had before it was given the
relay). Not read. Retail check that would separate "needs two networks" from "a PES 2020 client bug": two PES 2020 clients on two
networks, Kick Off > Friendly Match Lobby, 5 minute room, expected `END`/kick-off with no `MXNV_0013`.


## Friendly Match Lobby: the room match runs through TURN, 2026-10-25

The client never asks for a relay on this path (READ above; OBSERVED again: no `CMD_GET_GAMERELAY` and no HTTP relay request in
the room attempt), so a relay offer cannot reach it. What can is the TURN list.

OBSERVED, two retail clients, a 5 minute room, server without a TURN list:

- No UDP between the two clients at all (a capture of every UDP datagram except name resolution: only each client's STUN keepalive
  every 5 s). Both clients' addresses were in the room's member records (`host_addr` with the LAN address and the STUN socket's
  port).
- A trace of the multiplay session's state query (`0x14c4fa3d0`, thunk `0x141198ac0`) showed the strategy chooser called with
  config mode 1, the plain mesh strategy built (`0x14120c8b0`, READ: with an empty TURN list and `+0x30` of `0x143692818` not 2 the
  chooser at `0x141197160` takes it) and its cached state 1 for the whole attempt, both I/O objects with the same flags. The state
  never reached 4, nothing was sent, and about 30 s after the START notices both clients sent `CMD_LEAVE_ROOM` `MXNV_0013`
  ("Unable to connect."). Why the plain mesh does not send was not read.
- `CMD_GET_TURN_SERVER_LIST` over the gate was answered with `result` alone, and the client asked again 0.2 s later.

READ: the reply decoder (`0x141e23750`) reads `turn_server_list` (each entry `zone`, `address`, `port`, `tls_port`) and
`turn_account` at the top level; the login (`id`, `pw`, `origin`, `server_certificate`, `server_certificate_data_size`) is read
from children of `turn_account` (the stores at `+0xc8`, `+0xe8`, `+0x108`, `+0x92c`). With a non-empty list the chooser takes the
TURN-first mesh (`0x14120f380`) unless the client variable `turn_mode` says otherwise.

Change: `Pes2021MenuHandler` answers `CMD_GET_TURN_SERVER_LIST` for PES 2020 from the same `[turn]` server and logins the HTTP route
uses, with the login under `turn_account` and again at the top level. Test `a_turn_offer_is_carried_in_the_server_list_reply`.

OBSERVED after it: both clients allocated on the TURN server (TLS, then DTLS), sent `CMD_SEND_TURN_ADDRESS_DATA`, each received the
other's address, linked, and reached team select and kick-off. Three runs:

1. Ended with `CMD_SEND_ABNORMALEND` `DISCONN_P2P` `GNCX_0003` on both clients 315 s after the allocations (`communication_time`
   314507 ms). The TURN server let a permission lapse after 300 s (RFC 5766) and the clients sent no new `CreatePermission` or
   `ChannelBind` in that time. Permissions now last as long as their allocation and are extended on `Refresh`
   (`permission_until`, CHOSEN; test `a_permission_lasts_as_long_as_its_allocation`).
2. Ended with `SLOWDOWN` (`JCND623`) about 80 s in on one client and "Not enough users" on the other.
3. Ended with `DISCONN_P2P` `OQST342_0/1/` on both, 98 s in: the client's session watchdog, the same family as PES 2019's
   `OQST330` (`docs/konami-game-relay.md`). Cause not read.

A fourth run played the match to Full Time: 0-0, `communication_time` 514987 ms, `CMD_SEND_GAME_RESULT` `abnormalend_reason` `NOERR`,
`MatchResult` reason Normal, both clients back in their rooms. The clients' own
Refresh of the 10 minute allocation was not read, so a match that outlasts one is untested.

Retail check: `[turn] enabled = true` with a `host` the client's interface reaches and `tls_port` equal to `port`; two clients,
Kick Off > Friendly Match Lobby, a 5 minute room; expected `turn allocation` lines in the server log for both, then kick-off and
Full Time.
