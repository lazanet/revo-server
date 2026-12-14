# PES 2018: client findings

What the PES 2018 install and its memory dump showed. The title is
retail-tested; see the PES 2018 section of `docs/titles.md`.

## Known (read off the install)

- Directory `PRO EVOLUTION SOCCER 2018`, `PES2018.exe` 213 MB, 64-bit, with
  protected sections (`.arch`, shuffled section names, a 154 MB encrypted
  `.data`). The file cannot be read statically; code exists only in a dump of
  the running process.
- Strings name `pes18-pc-gate`, `pes18-pc-stun` and `pes18-trial` under
  `.cs.konami.net`, `ntl*.service.konami.net`, `info.service.konami.net` and
  `ntp.eamuse.konami.com`.
- It imports `dinput8.dll`, so `tools/dnshook` installs as `dinput8.dll`,
  the 64-bit build as for PES 2021.

## Inferred (before the dump was read)

Superseded by "Read from the dump" below, which settles the framing, the gate
port and the body formats. Kept as the record of what was assumed.

The host naming matches PES 2017's (`pes17-pc-gate`, `pes17-pc-stun`), so the
title was INFERRED to be PES 2017's generation: the 2021 outer framing,
MessagePack bodies on the gate connection, a network connection test against
`ntl.service.konami.net` and a STUN check before the gate. The server serves
`pes2018` as PES 2017's sibling (`Title::Pes2018`, now `Support::Verified`).

## First dump, 2026-10-20

OBSERVED: `DUMP_EXE=PES2018.exe DUMP_WAIT=150 DUMP_FIND=600 DUMP_RANGE=0x140000000,0x14cf57000
a local client-run script ~/Desktop/PES2018/pes2018.dump a local client-run script, with no hook in the game
folder, wrote 53079 pages and 0 unreadable after 150 s. The game ran without complaint. The code
section reads as code (entropy 4.65 against 6.5 and up for packed data) and the strings are plain.

`corpus/pes2018/reference/command-names.txt`: 434 CMD_/MSG_ names; 297 of PES 2017's 302 and 324 of PES
2021's 399, with clans, co-op and myClub commands PES 2017 lacks. So the vocabulary is closer to PES 2021
than the host naming suggested (INFERRED); the framing is still to be read. 


## Read from the dump

Source: `~/Desktop/PES2018/pes2018.dump`, image base `0x140000000`, 0xcf57000
bytes, taken 150 s after launch with no hook. Every address below is a virtual
address in that image. Tags: READ (from code or data in the image), INFERRED
(from it plus a sibling title, nothing run), CHOSEN (this project's value).
The decompiled functions behind the READ items are in
the PES 2018 decompile; the command schema is
`corpus/pes2018/reference/command-schema.txt` and the HTTP kinds
`http-urltypes.txt`.

### The image

The executable's protection renames and shuffles the section table. `.idata` (0x140001000-0x141f94800)
is the code, with 121,567 of the 137,090 `.pdata` functions; 15,523 more sit in
the 162 MB `.data`, which mixes code and data. `.code` (0x141f95000) and `.xtls`
(0x142cea000) are the read-only data: strings, RTTI, vtables, the config tables.
`.pdata` (data directory 3, 0x1432ac000) is the compiler's own function table
and is the best seed list, because it gives each function's start and end.

### Tooling for a 64-bit dump

    python3 tools/pe32-unmap.py pes2018.dump pes2018.exe     # works on PE32+
    # then OR 0x60000020 into every section's characteristics (objdump and
    # the schema extractor only look at sections flagged as code)
    python3 tools/ghidra/seed-pdata.py pes2018.dump > seeds.txt        # 137,090 starts
    SEED_TEXT_LO=0x140001000 SEED_TEXT_HI=0x14ceff09e \
      PROCESSOR=x86:LE:64:default PE_LOADER=1 \
      tools/ghidra/import.sh \
      ~/Desktop/PES2018/ghidra p18 ~/Desktop/PES2018/pes2018.exe seeds.txt
    tools/ghidra/decompile.sh ~/Desktop/PES2018/ghidra p18 pes2018.exe out/x.c 0x...

`import.sh` takes `PROCESSOR` and `PE_LOADER`; with `PE_LOADER` it drops the flat
binary loader so Ghidra reads the section table. The seeded import made 33,087
functions (many seeds are cut short by thunks or overlap), so an address
inside a function Ghidra did not create decompiles as a one-instruction stub.
Always get the function start first: `tools/ghidra/pdata-func.py <dump> <va>`
prints the `.pdata` range containing an address, and `decompile.sh` on its start
works. `tools/xref-pe64.py <dump> <va>[,<va>...] [--call]` finds RIP-relative
references (`lea`, loads, `call`/`jmp rel32`) in one 17 s pass; a data pointer
table is found by scanning for the 8-byte absolute address. Heap is 3 GB.

### The gate: host, port, transport

- Host READ: `pes18-pc-gate.cs.konami.net`, at 0x1422de528, held in a pointer
  table at 0x142dc79a0 that also holds the info URL
  `http://info.service.konami.net/XME998-E1/info/` (+ `info_` lang `.txt`) and
  `pes18-pc-stun.cs.konami.net`.
- Port READ: **TCP 10000**. The port getter `FUN_140f42e70` (0x140f42e70)
  returns `10000` unless the override check `FUN_140f42ee0` finds one of six
  QA files (`QACheckGate.bin`, `QCGate.bin`, `RatingCheckGate.bin`,
  `EnzymeCheckGate.bin`, `ReviewCodeGate.bin`, `OnlineModeCheck.bin`) and then
  uses a Konami-internal address and port (16000, 18000, 21000, 10000, 25000
  in the table at 0x142dc7b30). None of these files ships, so retail is 10000.
- The connection is registered under the name `GATE` (0x1422eabd4, caller
  0x140f6d720). The server list names `GATE`, `ACCOUNT` and `MENU` (table at
  0x142dc7ae8), as in PES 2021.
- Plain TCP, no TLS: the transport is `fox::ncl::NclMio` with its own
  encryption; no TLS library is referenced by it. The HTTP side is a separate
  client (`NclHttpThread`, `Connect() OK`, `PostCommand`) that takes its URLs
  from `CMD_GET_URLLIST`; whether those are http or https is the server's
  choice, as in PES 2021.
- STUN: host `pes18-pc-stun.cs.konami.net`, **UDP 3478** READ (`mov eax,0xd96`
  right after the host getter's call at 0x140f28109). The vendor attributes are
  PES 2017's and PES 2021's (`0x9090`, `0x9091`; INFERRED, same library).
- NTP: `ntp.eamuse.konami.com` (string only).

### Framing: the same frame as PES 2017 and PES 2021 (READ)

| Layer | PES 2018 | Where |
|---|---|---|
| XOR key | `5b 9f 2e 64`, index `(i + 0x18) & 3` over the payload, `i & 3` over the header | 0x142de3b8c; receive `FUN_1415d9970`, send `FUN_14a6e63e0` |
| Header | 8 bytes: id (u16 BE), payload length (u16 BE, at most 0x410), u16, counter (u16 BE) | 0x1415d9970, 0x14a6e63e0 |
| Digest | 16 bytes at +8, MD5 (`NclDigestMd5`, vtable 0x142261d90) over header + payload; the receiver recomputes it and compares | same |
| Payload cipher | Blowfish, the 56-byte key of PES 2010-2013 and PES 2021, at 0x142dc7910, loaded by `FUN_140f3fa40` into the connection object | `d8 89 0a f0 ... da ae` |
| Compression | `NclCompressZlib` present | RTTI 0x142e8a538 |

The 24-byte (8 + 16) header, the XOR over header and payload, and the MD5 are
PES 2013's and PES 2021's, byte for byte in structure. The inner 9-byte header
(stored length, inflated length, flag) sits in the Blowfish-decrypted payload;
that layer is INFERRED identical (same classes, same key, same MD5 digest),
not read in this pass.

Two things are new relative to PES 2017, both shared with PES 2021 (the strings
`cryptKind`, `DivBufForEasyEncryptionVer`, `NclEnhancedMio` and `apiLevel`
exist in `PES2021.exe` and not in `PES2017.exe`):

- A packet whose id has bit 0x1000 set takes an AES-256-CBC path with a
  SHA-256 digest; the key is sent by the server in the `CMD_SET_CURRENTPLAYER`
  reply (`key`, `key_size`) and the client then sends everything that way. Read
  in full, and implemented in `crates/pes-proto/src/enhanced.rs`:
  `docs/pes2018-aes.md`. A server that never sends the key keeps the plain
  frame.
- Per-packet payload limits of 0x3dc and 0x3fc bytes with a `COMPOUND` marker
  (0x1415d7e70): large messages are split. PES 2021 does the same.

### Body: MessagePack on the gate, JSON on HTTP (READ)

`FUN_1415d2c50(message, buffer, format)` (0x1415d2c50) is the one place a reply
body is parsed. `format` 0 copies the body, NUL-terminates it and hands it to
the JSON parser (0x140425de0, the one carrying "A valid JSON document must be
either an array or an object value"); 1 appends it to a buffer and calls the
MessagePack reader; 2 takes the default from the global at 0x142f6b2d0.

- HTTP: `NclHttpThread`'s body handler (`FUN_1415d6730`) passes **0, JSON**.
  This is the same finding as PES 2017's (`docs/pes2017-terms.md`) and differs
  from PES 2021, which answers MessagePack.
- Gate TCP: the receive loop (`FUN_1415d7840`) passes 2, and the global at
  0x142f6b2d0 holds **1, MessagePack** in the running image.
- The encoder agrees: `CmdGetSvrlistOption`'s encoder (0x14bae03b0) writes a
  first byte of 0x88, a MessagePack fixmap of 8 entries, which are exactly the
  eight request fields (`msgid rqid svrtype client timeout lang patch_version
  dlc_version`). `msgid` is a field of the body, as in PES 2021.

So the server's existing wiring is right for the framing and body format: the
`BodyFormat::MessagePack` branch for `Pes2018`, and the PES 2017 URL prefix
(`/pes2017`), which is what makes the HTTP side answer JSON.

### Boot and login (INFERRED order, READ vocabulary)

The static pass does not give the order in which the client sends its first
commands; that needs a capture. What is READ:

- The NTL `GateInfo.php` check exists, as in PES 2017: ten URLs at 0x1424e33e8
  (two internal Konami hosts, then http and https forms of `ntl`, `ntljp`,
  `ntleu`, `ntlus` `.service.konami.net`). The request is `req=` plus hex of
  `{"titleCode":"%s","locale":"%s","version":"%s","extra":"%s","apiLevel":"%d"}`
  (0x1424e2be2). `apiLevel` is new relative to PES 2017's request. The reply
  keys are PES 2017's: `STATUS`, `API_STATUS`, `LOG_ACTIVE`, `SERVER_TIME`,
  `PUT_LOG_URL`.
- The game build is 1.05.02: the string `1.05.02` at 0x1423f09d0, next to
  `0.00`/`0.00.00` data-pack versions, and the source path
  `f:\pes2018\patch10502\pes18\...` at 0x1422ea010. `titleCode` is INFERRED
  `PES2018` (the string at 0x1422d6bf0).
- Vocabulary on the gate, with their fields in `command-schema.txt`:
  `CMD_GET_SVRLIST`, `CMD_GET_URLLIST`, `CMD_GET_SVRVERSION`,
  `CMD_GET_SVRTIME`, `CMD_DISCONNECT`, `CMD_GET_CHALLENGECODE`, `CMD_LOGIN`,
  `CMD_GET_SERVER_ENV`, `CMD_SET_CURRENTPLAYER`. The first four are the same
  shape as PES 2021's (GET_URLLIST sends `lang`, `region`; GET_SVRVERSION adds
  `livedata_version`).
- **There are no `CMD_GET_EULA_NATION_LIST` or `CMD_GET_EULA_NATION_CODE`
  commands**, nor `CMD_GET_EULA_AREA_LIST`. PES 2018 has no in-game region
  picker over the gate; it sends `region` in GET_URLLIST. It also lacks the
  `EULA_PRIVACY_POLICY` URL kind. Serving the nation commands anyway is
  harmless.
- Login over HTTP: `CMD_AUTH_STEAM` (urltype `AUTH_STEAM`; fields `msgid rqid
  urltype ticket steamid package_type`, as in PES 2021). `CMD_LOGIN` is
  PES 2021's intermediate: it keeps PES 2017's `another parabin player_hash
  entry_hash version registration_code check_heartbeat` and adds
  `np_account_id`, `pairwise_id`.
- Konami ID, new in this title relative to PES 2021's trimmed set:
  `CMD_GET_KONAMIID_FUNCTIONAL_BLOCKADE` (reply `is_blocked`),
  `CMD_GET_IS_KONAMIID_REGISTRATION_AGE` (reply `is_registration`,
  `is_eula_agreement`), `CMD_GET_IS_KONAMIID_COOPERATION` (reply
  `is_cooperation`), `CMD_SET_KONAMIID_EULA_AGREEMENT`; all HTTP, urltype
  `KONAMIID_API`. `CMD_LOGIN_KONAMIID`, `CMD_SET_KONAMIID_CREATE` and
  `CMD_SET_KONAMIID_PASSWORD_REMINDER` are in the command list but the schema
  extractor did not resolve their classes (see below), so their fields are
  unread. Trial commands (`CMD_LOGIN_TRIAL`, `TRIAL_*` kinds, the
  `pes18-trial` host) exist; INFERRED unused by the retail build.
- URL kinds the client's HTTP commands carry (24 HTTP commands, in
  `http-urltypes.txt`): `AUTH_STEAM`, `AVATAR`, `RANK`, `RANK_BYID`,
  `DIVISION_RANK(_BYID)`, `MYCLUB_RANKING(_BYID)`, `CLAN_RANKING(_BYID)`,
  `FLOW`, `STORELINK`, `STEAM_STORE_*`, `KONAMIID_API`, `WEB_API`, and `TRIAL_*`.
  Kinds PES 2021 has and this image does not contain at all: `GET_GAMERELAY`,
  `GET_GAMERELAY_QUALITYCHECKLIST`, `GET_TURN_SERVER_LIST`, `LOCAL_GAMERELAY`,
  `PLAYDATA_MATCH`, `RECV_MYCLUB_PRESENT`, `WEEKLY_INFO_BANNER`,
  `MYCLUB_WEEKLY_RANKING(_BYID)`, `EULA_PRIVACY_POLICY`. Kinds PES 2017 lacks
  and this image has: `CLAN_RANKING(_BYID)`, `KONAMIID_API`, `STORELINK`.
  The URL list this server serves PES 2018 (`generation_urls` under the
  `/pes2017` prefix) is a superset of what the client looks up; extra kinds are
  ignored.

### The command schema

`tools/pes2018-command-schema.py` wraps the PES 2021 extractor (same
`commandautomake` classes: 1,170 RTTI names) with this image's section roles
and a rule that an Option class's own encoder is the function its Result class
does not own. 380 commands; of the 434 names in `command-names.txt`, 51 were not
resolved (network sync commands such as `CMD_READY_FLAG`, `CMD_TEAM_DATA_SYNC`,
`CMD_SYNC_MATCHPLAN_DATA`, `CMD_LOGIN_KONAMIID`, `CMD_SET_KONAMIID_CREATE`,
`CMD_GET_MATCHID`, and others); they use a different class layout and are open.
Field types are not extracted: the PES 2021 type heuristics key on that build's
routine addresses.

Against PES 2021's schema (field names, ignoring types): of 320 commands in
both, 148 are identical and 172 differ; the usual differences are PES 2018's
`gameplayer_id` where PES 2021 has `gameplayer_unique_id`, PES 2021's clan
`is_deleted`/`name` where PES 2018 has `is_coop_beginner`, and the Xbox/PSN
fields in `CMD_FOLLOW_USER`. 60 commands are PES 2018 only and 79 PES 2021 only.
Against PES 2017: 274 in both, 106 PES 2018 only, 28 PES 2017 only.

### The verdict: PES 2017's server paths, PES 2021's library

| Question | Answer | Evidence |
|---|---|---|
| Outer frame, keys, digest | PES 2017 = PES 2021 = PES 2018 | READ |
| Gate body | MessagePack, like both | READ (0x88 fixmap, global = 1) |
| HTTP body | JSON, like PES 2017, unlike PES 2021 | READ (format 0) |
| Gate port | 10000, like both | READ |
| NTL library | PES 2021's (`apiLevel`, `cryptKind`, `NclEnhancedMio`) | READ |
| Region picker (nation list commands) | absent, like PES 2017 | READ (names) |
| CMD_LOGIN | between the two | READ |
| URL kinds | between the two; no relay or TURN list | READ |

`Title::Pes2018` therefore keeps PES 2017's spec: framing, MessagePack gate
body, JSON HTTP replies through the `/pes2017` prefix, and port 10000. The
server's `title == Pes2017` branches in `pes2021_world.rs`, `pes2021_settings.rs`,
`pes2021_myclub.rs`, `competition.rs`, `account.rs` choose between PES 2017 and
PES 2021 reply shapes for the commands after login; a PES 2018 client takes the
PES 2021 side of each, and which side is right is decided by the first run and
by `command-schema.txt`, not by this pass.

### What the coordinator configures for the first networked launch

1. Hook: the 64-bit `dinput8.dll` beside `PES2018.exe`, with
   `tools/pes18/pes-dnshook.toml.example` as `pes-dnshook.toml`. Set `to` of
   each `[[server]]` to the server's LAN address (not loopback: STUN is UDP and
   the client sends from its LAN address). The gate entry moves TCP 10000 to
   21000 (CHOSEN, matches `own_ports` below); the NTL entry now lists `ntl`,
   `ntljp`, `ntleu`, `ntlus` and `info`.
2. Server: the `pes2018` block of `revoserver.toml`
   (`ports = { gate = 0, ... }`, `own_ports = { gate = 21000 }`,
   `serve_server_list = true`), HTTP asset port 5000 reachable from the client
   for ports 80 and 443 (the hook strips TLS), and the STUN server on UDP 3478
   of the same address. `pes-proxy --raw` on 21000 and 5000 makes the capture.
3. What the first run settles, in order: the lookup order in
   `pes-dnshook.log`; whether `GateInfo.php` is posted (and which of the ten
   URLs); the first gate frame's id (bit 0x1000 set means the enhanced path);
   the first command (expected `CMD_GET_SVRLIST`, `svrtype=GATE`); the first
   on-screen error code, which is a literal at its failure site.
4. Open before that run, not changed here because they are not certain: the
   version strings this server answers `CMD_GET_SVRVERSION` with are PES 2021's
   (`1.07.02`, data pack `7.00`) while the client is a 1.05.02 build, so a
   newer-than-client claim may raise an update prompt (PES 2013 does this for
   the data pack); echoing the client's own `patch_version`/`dlc_version`, or
   `1.05.02`, is the likely fix. `titleCode`, `version` and `apiLevel` of
   `GateInfo.php` are logged by the existing parser, which ignores `apiLevel`.


## Routing PES 2018's 434 commands, 2026-10-20

`corpus/pes2018/reference/gap-report.txt` is generated by
`crates/pes-era-keyvalue/tests/pes2018_gap_report.rs` and held current by
`the_committed_report_is_current`; `no_pes2018_command_is_answered_by_nothing`
fails on a command no handler claims. A bare request (pid 1, no login) is asked
of the PES 2018 chain handler by handler.

Before (the schema not registered, PES 2021 routing for everything not gated on
`Pes2017`): 210 of 434 names were claimed by nothing, 49 acknowledged by the
catalog, 97 by handlers shared with both siblings, 6 by PES 2021 handlers and 2
by PES 2017's, plus 68 that are not server commands. After: 0 unanswered; 155
acknowledged from the schema or the catalog (result alone, fields defaulted),
137 shared, 46 PES 2021 handlers, 28 PES 2017's, and the same 68 classified
(26 relay records, 24 HTTP, 7 header sizes and markers, 6 console only, 5 never
sent on PC).

Choices, each INFERRED from `command-schema.txt` (no client has run them):

| Group | Side | Schema evidence |
|---|---|---|
| Player names (`pname`), pairing, game results, divisions, news, rooms' list merge, owner push, `limitTime`, `RESULTWAIT`, `GET_PLAYERLIST` as one record, `GET_PLAYERINFO` card | PES 2017 (`Title::is_2017_dialect`) | `pname` is followed by no `name`/`is_deleted` fields; no `gameplayer_unique_id`; image has `ADD`/`DEL`/`UPDATE`, `RESULTWAIT`, `AppointOwner` and no standalone `RELOAD` |
| myClub (91 commands) | PES 2017's engine, own keys (`pes2018.myclub.*`), no card catalogue | 46 commands have exactly PES 2017's fields, 15 PES 2021's |
| Clans, co-op rooms and matching, follows, co-op reject lists, co-op settings | PES 2021 handlers, `pname` rendered as text, request aliases `owner_pid`, `target_pid`, `follow_pid_list`, `unfollow_pid_list`, guest `name` | PES 2018's clan and follow requests carry bare pids; its guest lists carry `name` directly |
| Rankings (HTTP) | PES 2017 dialect (already: `/pes2017` prefix) | reads are 4 fields from PES 2017's and 10 from PES 2021's |
| Settings | `CMD_SET_GAMEPLAN` per mode (PES 2017) plus the co-op records (PES 2021); no squad or special-event game plans | those commands are in neither PES 2018 nor PES 2017's schema |

Seams: the 6 server commands the extractor could not resolve
(`PES2018_UNREAD` in `schema.rs`: `CMD_LOGIN_KONAMIID`, `CMD_SET_KONAMIID_CREATE`,
`CMD_SET_KONAMIID_PASSWORD_REMINDER`, `CMD_DELETE_MYCLUB_STAFF`,
`CMD_GET_MYCLUB_FEATURED_AUCTION_SCOUT`,
`CMD_GET_MYCLUB_GAMEPLAYER_NEED_EXPERIENCELIST`) get `NOERR` alone. Fields
absent from every reply (`is_coop_beginner` in lists, the platform ids of a
player record) default on the client. The co-op `CMD_SEND_NOTICE` barrier is
claimed by the World's room notice, as in PES 2017; PES 2018 co-op has not been
run. PES 2017's wallet is zero for PES 2018.

`CMD_GET_SVRVERSION`: the handler already echoes `patch_version` and
`dlc_version` from the request, so the 1.05.02 / 4.01 client was told its own
build. `Versions::pes2018()` (1.05.02 / 4.01) is now the fallback for a request
that names none, in place of PES 2021's 1.07.02 / 7.00; `tests/pes2018_versions.rs`.

## Cancelling a search

Why Cancel > Yes on "Searching for an Opponent" sent no `CMD_CANCEL_MATCHING`
(OBSERVED 2026-10-22), read from the dump `pes2018.dump` and confirmed on a
retail client 2026-10-23.

- READ: `TaskQuickMatching` (vtable 0x1422c0f08, update 0x140f045e0) states 0 to
  0x1f. State 4 (0x140f03e10) creates `CmdStartMatching`; state 5 (0x140f04010)
  waits for its completion and only stamps the time; state 6 (0x140f02760) is the
  search wait with a 300 000 ms guard, and polls the matching status in the
  shared context: 0, 1 and 5 keep waiting, 2 builds the member list, anything
  else takes the fail path (0x140f04fa0).
- READ: the Cancel > Yes dialog calls the cancel request at 0x140e27b70. It acts
  only while the status is below 2 and then splits on the status itself. At 1 it
  creates `CmdCancelMatching` (class name at 0x142260690). At 0 it does nothing
  once the task is past state 3, and sets status 6 locally before that. The
  task's own check of the user's cancel (the first lines of the update) is armed
  only when a modal object (singleton at 0x142ef5308) exists at state 0; on a
  retail client it did not (traced: the stored flag was 0, the object's
  constructor never ran), so that check never fires on this path.
- READ: nothing in `CmdStartMatching`'s completion sets status 1. PES 2021's
  `CMD_WATCH_MATCHING` handler sets it for `matching_state` `SEARCHING`; the PES
  2018 handler was not located, so that it does the same is INFERRED from the
  shared generator.
- OBSERVED: before the change the server pushed nothing after the start reply,
  the status stayed 0, and Cancel > Yes closed the dialog and sent nothing.
  After it pushes `{msg: CMD_WATCH_MATCHING, matching_state: SEARCHING, result:
  NOERR, player_num: 0}` right after the start reply, Cancel > Yes sends the
  cancel, the server's existing `CANCEL` push (`pairing::watch_matching_cancelled`)
  releases the wait, and the client is back on Matchmaking Settings.
 .

PES 2019 sends its cancel without this push (OBSERVED), so only PES 2018 gets
it (`Pes2021World::render_world`, test
`a_pes_2018_search_is_registered_on_the_matching_watch`).

## Manager skill values

The Hire New Managers list (`CMD_GET_MYCLUB_DEFAULT_COACHLIST`) showed 0 under
Management Skills, Leadership and Adaptability. READ: the PES 2018 decoder
(0x141a7bc80) takes, per manager, `coach_id`, `gp`, `pes_point`, `overall`, the
two main concepts, `formation_data`, `is_locked`, `management`, `adaptability`,
`adaptability_rate` and `is_use_variable_formation` as integers or text by key,
and the server sent only the first three and `is_locked`. OBSERVED after sending
`overall` 70, `management` 50, `adaptability_rate` 60000: Leadership 70 and
Management Skills 50, Adaptability still 0; after adding `adaptability` 50 the
column shows 50. So the three columns are `overall`, `management` and
`adaptability`; what `adaptability_rate` is drawn on was not seen. The numbers
are CHOSEN (`pes2017_myclub.rs`, `COACH_*`); the database holds none. A held
manager's record in `coach_list` carries the same four fields. The client's
`default_overall` and the manager's formation come from its own data. Other
titles that share `default_coach_list` through the PES 2021 economy
(PES 2019, 2020, 2021) are not changed: PES 2019's `adaptability` was not read.
.

## myClub VS COM entry

OBSERVED 2026-10-23: opening myClub > Match > VS COM ended the client with a page fault on read access to address 0x14 (thread 0250, `0x140df1be2`), three runs. READ: the faulting function (`0x140df15a0`) builds the match team info and, for each of three slots, calls `0x140dff4d0(team, slot)`, which returns 0 when the club object's coach slot (`+0x664 + 4*slot`, a 32-bit manager id) is 0 or names a record the database lacks, and then reads `+0x14` and `+0x190` of the result without a null test (after the first slot's test only). Traced in gdb: slot 0 held 100316 and slots 1 and 2 held 0. The slots are written by the squad decoder from `coach_id_list` (`0x1401e6944` and neighbours); this server sent one id. Fix: PES 2018's squads answer `coach_id_list` and `coach_unique_id_list` padded to three managers of the install's own database (CHOSEN: the next ids after the first). OBSERVED after: VS COM shows the opponent (side select), both line-ups, loads and the match is in play.

## Room match

OBSERVED 2026-10-23, two clients with their own linked Steam ids: Online Match
Lobby > Friendly Match Lobby > Lobby 1. The first client sets up a room (Match
Room Settings, General Match Settings with Match Time 5 min., the default is
10), the second sees it in the Match Room List (Owner, Capacity 1/4) and joins.
Sequence on the gate: `CMD_CREATEJOIN_ROOM`, `CMD_SET_GAMEENV` (`gametime` 5),
`CMD_JOIN_LOBBY`, `CMD_JOIN_ROOM_NTL`, `CMD_REQWATCHL_ROOMPLAYERLIST_NTL`,
`CMD_SEND_SYSTEM_NOTICE` (`START`/`END` per player), `CMD_SET_GAMEMEMBER`,
`CMD_ENTRY_GAME`, `CMD_CHANGE_GAMEPHASE` (DATASYNC, TEAMSELECT, MATCHMENU,
GAMELOAD), `CMD_SET_GAMEMEMBERENV`, `CMD_GET_PLAYER_PARAMETERLIST` (answered
`result` only; the player list was 32 ids and the line-ups showed), `CMD_SET_GAMETEAM`,
`CMD_GET_MATCHID`, `CMD_SEND_MATCH_TEAM_INFO`. Kick-off, half time, full time
0-0, then `CMD_SEND_STATS_DATA` and `CMD_SEND_GAME_RESULT` from both,
`CMD_WATCH_GAMEADDPOINT` `NORMAL_END`, the World's `MatchResult` to both, and
both clients back in the room reading "1 Match(es)". The two clients exchanged
peer datagrams directly (about 50 per second each way) and no relay was used.

When a client does not advance through GAMELOAD the pair abandons the match
about 40 s after the load starts; nine attempts ended that way before the
tenth completed. What the clients send then, READ from the image:

- `CMD_SEND_ABNORMALEND` `reason` `SLOWDOWN`, `error_code`
  `JCND491_0x16000000`. `JCND` is the file hash (`docs/pes2021-matching-sequence.md`,
  "The error-code convention") of `MatchOnlineObserverForPesServer.cpp`; the
  observer update (`0x141dc7850`) reports one of four states from the match
  online info (`+0xc` of the object at `+0xf8`) at source lines 486, 491, 496
  and 501; 491 is state 2 and ends the match with the abnormal-end id 0x19.
- `DISCONN_P2P`, `GNCX331_0x20000000`: `OnlineModeMultiplay.cpp` line 331,
  sent by the other client when its peer goes away; or `OQST313_0/1/_0x20000000`
  (`OnlineSystemMultiplaySession.h`), the session watchdog that
  `docs/konami-game-relay.md` describes for PES 2019 (here its timers carry a
  threshold of 5,000,000, unit INFERRED 100 ns, read at `0x140f55cfd`; both
  timers expire when neither the session update worker nor the game's task
  update has run).

These are the client's own liveness verdicts: no server reply selects them
(the gate answered every request of the match with NOERR), and the server needs
no change for the room match.
