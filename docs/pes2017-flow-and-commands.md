# PES 2017: the flow scripts and the command vocabulary

Two things came out of reading PES 2017's own data files, and both are
**observed** - read out of the shipped archives, not inferred from any
decompile or recorded session.

## The flow scripts are UI state machines, not the protocol

`common/script/flow/**.json` holds 2081 files in PES 2017. Each is a node in a
state machine: a set of named events, each naming the node to go `to`, a
direction (`forward` / `backward`), a fade, and a background id. That is the
whole schema. A representative node, `TopMenu/TopMenuModeInit`, offers six
events, one of which (`1_mode_online`) is the only route into the online
section:

    0_exhibition     -> Exhibition/ExhibiFlowInit
    1_mode_online    -> Online/Login/LoginFlow
    2_mode_offline_new   -> Common/CmnOffModeGateNew
    ...

There is no protocol in these files. The only `dialog` values used anywhere
across all 2081 nodes are `PROCEED_DIALOG`, `RETURN_DIALOG`,
`AGREEMENT_DIALOG`, `SELECT_DIALOG` and `MESSAGE_DIALOG` - five generic UI
dialogs, and no error codes. So the `CODE: VMEO324` dialog is raised by native
code, not by the flow layer, which is why it cannot be found by reading these.

This is worth stating plainly because the engine is often described as
"Lua-scripted": Fox Engine does embed Lua 5.1.5 and binds it through
`ScriptBind`, but the flow layer that drives the menus is this declarative
JSON, and the network protocol is native code below both. A reverse
engineering workflow built on a disassembler alone would never have needed to
touch Lua, which matches what other efforts have reported.

Where they live: `Data/dt16_win.cpk` (2081 nodes, of which 1073 under
`Online/`) and `Data/dt00_win.cpk` (two `Intro/` nodes, loaded before the main
archives mount).

## What the flow names do give: the online feature surface

Node names encode the command each screen issues, in the engine's own casing:
`LobbyCmdGetLobbyList`, `LobbyCmdJoinRoomNtl`, `MOMLobbyCmdGetGamerelay`,
`InformationCmdGetDlcFileList`, `LoginCmdSetPlayerprofile`,
`SettingCmdGetPlayerinfo`. 65 nodes are named this way. They are a map from
screen to command, which is the thing a server needs in order to know what a
given menu will ask for.

The node list is in `corpus/pes2017/reference/flow-online-nodes.txt`.

## PES 2017 speaks the same command vocabulary as the key-value era

`PES2017.exe` contains 314 distinct `CMD_*` string literals
(`corpus/pes2017/reference/command-vocabulary.txt`). 79 of them are commands
this project already implements for the 2010-2013 and 2021 handlers. The
session-critical ones are all present and spelled the same:

    CMD_AUTH_STEAM           CMD_GET_CHALLENGECODE    CMD_LOGIN
    CMD_SET_CURRENTPLAYER    CMD_GET_SERVER_ENV       CMD_GET_SVRVERSION
    CMD_SET_PLAYERPROFILE    CMD_CREATE_PLAYER        CMD_DISCONNECT
    CMD_SEND_AUTHORIZATION_CODE

So the key-value handler stack applies to PES 2017 in substance. Two
differences matter:

- **`CMD_GET_PLAYER_DATA` does not exist in PES 2017.** That command, and the
  four-field reply shape this project fought to get right, are specific to
  2021. PES 2017 uses `CMD_GET_PLAYERINFO` and `CMD_SET_CURRENTPLAYER`
  instead.
- **PES 2017 has the `_NTL` variants** (`CMD_JOIN_ROOM_NTL`,
  `CMD_SEND_IPANDPORT_NTL`, `CMD_GET_IPANDPORT_NTL`,
  `CMD_REQWATCHL_ROOMPLAYERLIST_NTL`), naming Konami's NAT traversal library
  in the command itself. The 2010-2013 handlers use the un-suffixed spellings.

None of this says the *framing* is shared - that is a separate question, and
PES 2017's framing was observed later, from a real client (`docs/pes2017-login.md`). What it does establish is that
the command layer above the framing is the same family, and that the handler
work is reusable rather than starting over.

## The VMEO324 dialog

`VMEO324` was raised before any gate connection because the client's gate hostname was never resolved (resolved by this project's DNS hook, see `docs/pes2017-locating-the-refusal.md`). The dialog builder is `CommandErrDialog` / `CommandErrDilagManager` (Konami's typo), whose string literals sit at VA `0x20e073d` alongside the `_%d` format that appends the number. The string does not appear in the binary in either encoding, so it is composed at runtime from parts.

## Quick Match after pairing: the relay reply

Two retail clients paired by this server both received `CMD_WATCH_MATCHING`
`matching_state="FINISH"`, both sent `CMD_GET_GAMERELAY` over TCP, both got a
bare `{msgid, rqid, result:"NOERR"}`, and both processes died a few seconds
later with no dialog. The relay reply was not the cause. The code is in
the PES 2017 decompile: `gamerelay-reply.c`,
`task-quick-matching.c`, `match-session-crash.c`, `watch-matching-decoder.c`.

### What killed the clients: `proto_opt` (OBSERVED)

The crashed client's log has the fault:
`EXCEPTION_ACCESS_VIOLATION` at `0x02b7db92`, a read of `0x5`, `ecx=1`. The SEH
chain names every frame above it: `TaskMatchSession::Update` (`0x355fbd0`)
state 6 (`0x355f101`) -> session config (`0x35afaeb`) -> `0x35addaa` ->
`0x3591e0d` -> jsoncpp `Value::operator[](const char*)` (`0x2b7f8ff`) -> the
map lookup (`0x2b7db8f`), which dereferences the root Value's map pointer, and
that pointer was 1.

The JSON document being indexed is `onlinesystem::Parameter`'s (`0x356c790`,
holder at `[+0x1c]+8`, root at `+8`, "parsed" flag at `+0x18`). It is filled
by the `CMD_GET_SERVER_ENV` reply handler (`0x35eb7ac`), which passes the
reply's **`proto_opt`** string to `Json::Reader::parse` (`0x35eb686` ->
`0x2b84315`). This server sends PES 2017 `proto_opt` as the text `"1"`.
That parses as an integer root, the flag is set, and the first lookup,
`root["P2P"]` for a P2P session, treats the integer 1 as a map pointer.
`0x2b7f8ff` converts only a null root into an object and has no type assert.

So `proto_opt` in PES 2017 is a JSON object of session parameters, not a
number. The keys the client reads from it (`0x35addaa`, `0x35ad6fb`): the
sections `P2P`, `P2P_HIGH_LEVEL`, `P2P_LOW_LEVEL`,
`P2P_GIVE_UP_QUICKLY_LEVEL`, `CS`, `CS_HIGH_LEVEL`, `CS_LOW_LEVEL`,
`CS_GIVE_UP_QUICKLY_LEVEL`, and inside them `OnlineSystem` with
`MultiplaySessionThreadSignalWaitHzCoefficient`, `MultiplaySession*TimeoutUs`,
`AccessLineTester*`, `VoiceChatEnable`. Every one is optional: a missing
section returns false and the built-in defaults (`0x35aee9c`) are used.
`proto_opt` must therefore be `"{}"` (a parsed empty object, every lookup
null) or text that does not parse (the flag stays 0 and the document is never
indexed). `"{}"` is the choice that does not depend on how this jsoncpp build
treats an empty document (CHOSEN). The recorded session PES 2021 was captured against
sends the number 1 (`corpus/pes2021/reference/online-menu-session.txt`);
whether PES 2021 parses the field as JSON was not checked, and nothing here
says what Konami put in it for PES 2017.

### The relay reply itself (OBSERVED)

`CmdGetGamerelayResult` decode `0x3f9d20e` reads a top-level map:

| key | type | stored |
|---|---|---|
| `msgid`, `result` | str | |
| `rqid` | int | |
| `gamerelay` | one record, serialized into the value's bytes like `member` elements, unpacked by `0x40032b2` | `gamerelay_index` int, `ip_addr` str, `port` int, `sg_identifier` str, `grid` int |
| `game_sycom` | str | |

`gamerelay` is a single record, not a list, and is embedded in the result
object, not a pointer: every key is optional and a bare reply decodes to
defaults. The handler (`CommandObjectCmdGetGamerelayForMatching` slot 9,
`0x3514fa5`) sets the relay flag to `game_sycom == "SC"`; the enum table
(`0x46bcbb0`) is 0 `P2P`, 1 `SC`. The relay fields are copied but used only
for `SC` (TaskQuickMatching state 0xb and TaskMatchSession state 0 read them
only in their `SC` branches).
The bare reply was read as P2P, and TaskQuickMatching went on (state 10 ->
0xb) to create `TaskMatchSession`, which is where it crashed.

### What follows the reply for a P2P 1v1 (OBSERVED from the state machine, INFERRED order on the wire)

`TaskQuickMatching` (`0x355c050`) matches PES 2021's in shape: 9
`CmdGetGamerelayForMatching`, 10 wait, 0xb build the opponent list from every
member whose `pid` is not the player's own (bounded by the member vector, so a
short list cannot overrun) and create `TaskMatchSession`, 0xc wait, 0xf
`CMD_SET_GAMERELAY_CHECK_RES`, 0x12 `CMD_SEND_MATCHING_RESULT`, 0x15
`CMD_SET_GAMEMEMBER`, 0x17 `CMD_SET_GAMEMEMBERENV`, 0x19 `TaskSyncManager`;
0x1b `CMD_LEAVE_ROOM` + `PrepareNtl` on retry, 0x1f `CMD_CANCEL_MATCHING` /
`CMD_LEAVE_ROOM` on giving up. State 1 and 3 arm `CMD_WATCH_GAMERELAY_CHECK_RES`
and `CMD_WATCH_ROOMSTATE` (`CmdWatchRoomstateForMatching`) besides the
matching watches.

`TaskMatchSession` (`0x355fbd0`) differs from PES 2021's: its update creates
no command. It configures the peers (state 0, `0x355f3f4`), creates the
multiplay session (3-6) and polls its backend (7: 4 connected, above 4
failed). PES 2017 has no `CMD_SEND_SYNC_NOTICE`/`CMD_WATCH_SYNC_NOTICE` and no
`CMD_START_SEND_GAME_SEQUENCE_DATA` at all. Where `CMD_GET_MATCHID` is sent was
not traced.

### Other reply shapes on this path (OBSERVED, decoders)

- `CMD_GET_MATCHID` (`0x3ed49b7`): `msgid`, `rqid`, `result`, `match_id` str.
  No `upload`.
- `CMD_SET_GAMERELAY_CHECK_RES` (`0x3f9b317`): `msgid`, `rqid`, `result`.
- `CMD_WATCH_GAMERELAY_CHECK_RES` push (`0x3f99bdb`): `msgid`, `rqid`,
  `result`, `error_code` str.
- `CMD_WATCH_ROOMSTATE` push (`0x3f9c1b7`): `event` str, `owner_pid` int,
  `state` str, `password` str.
- `CMD_WATCH_MATCHING` (`0x405eb8e`): the list-of-serialized-records shape this
  server sends decodes (the client reached state 9). Two member fields differ
  from PES 2021: `pname` is text (the player name), not the nested
  `{is_deleted, name, psn_user_id, xuid_one}` record, whose serialized bytes
  would be taken as the name (INFERRED from the helper taking the value's
  bytes whatever its type); `guest_info` is `{name, is_platform_guest,
  guest_xuid, guest_xuid_one}`. PES 2017 also reads `xuid`, `xuid_one`,
  `npid`, `xnaddr`, `xsession_info`, `ml_team_name`, `ml_base_team_id`,
  `region`, `league`, `team_power`, `game_result_wdl`, all optional, and
  ignores `is_entry_weekly_myclub`, `skill_rank`, `weekly_point`. Full list in
  `watch-matching-decoder.c`.

## The executable is not packed where the game code is (OBSERVED, 2026-09-27)

An in-process dump of a running client (`tools/dnshook` `dump_image`, 150 s
after start) compared section by section with `PES2017.exe` on disk: `.text`
(0x1dceab4 bytes of game code), `.text1`, `.xcode`, `.xdata` and `.data1` are
byte-identical, so the disk file is a valid source for the game's code and
addresses. Only runtime data differs (`.bss`, `.rdata`, `.idata`). `.sdata`
(0x2795cce bytes) and `.code` are high-entropy (8.00 and 7.90) on disk **and**
in memory: a protector's payload that is not decrypted in place, so a dump does
not open it either. The entry point is a 0x22-byte stub in a section named
`.tls a`. Unlike PES 2013 (`.text` entropy 8.00 on disk), PES 2017 does not need
a dump before static analysis.

## Quick Match after pairing: why the peer check fails

With `proto_opt` fixed, both clients survive the relay reply and loop instead:
`CMD_SET_GAMERELAY_CHECK_RES error_code="ER_MATCHING_RETRY" failed_reason=2`,
`CMD_SEND_MATCHING_RESULT error_code="EYRH1707"`, `CMD_LEAVE_ROOM`, a new NTL
prepare and a new search. All 132 rounds in the capture are identical
(OBSERVED). The code is in
`match-session-peer-check.c`.

### What the three values mean (OBSERVED)

- **`EYRH1707` and `ER_MATCHING_RETRY` are one site.** TaskQuickMatching state
  `0xc` (`0x35594a3`) runs when TaskMatchSession has ended. It asks the
  `OnlineModeMultiPlay` object (global `0x2628330`) whether its session is
  connected (`0x3576b0a`, backend state 4). The object is absent or not
  connected, so it sets the relay status to 5 and logs line `0x6ab` = 1707.
  The check-result builder (`0x3514516`) maps status 5 to `ER_MATCHING_RETRY`
  (3 `NOERR`, 2 `ER_CONNECT`, 4 `ER_PING`, anything else `ER_SERVER_GONE`).
- **`failed_reason` is a progress marker, not a field the server sent.** The
  builder copies the global `0x2628334` (`0x35147b2`). TaskMatchSession state 0
  writes 2 (`0x355fc49`). The `OnlineModeMultiPlay` constructor writes 0
  (`0x348bbcc`), and that object is only created by TaskMatchSession state 7
  after the multiplay backend reports connected. The values 1 and 3 to 8 are
  written by code that runs on that object. So 2 means the session was started
  and never connected, and nothing after it ran. It is the same value PES 2021
  sent when its pairing push had no addresses, but here it cannot tell a bad
  address from any other early failure.

### The addresses are read correctly (OBSERVED)

- The member decoder (`0x405eb8e`) unpacks each of `host_addr`,
  `reflexive_addr` and `relayed_addr` as a map serialized into the value's
  bytes. `address_family` is an integer. `sa_data` is taken as bytes without a
  type check, so MessagePack `bin` (this server) and `str` (what the client
  sends) both work. It is base64-decoded (`0x3b8c391`, standard alphabet) into
  NTL's 20-byte address `{int family; char sa_data[14]; pad}`.
- TaskMatchSession's P2P setup (`0x355f3f4`) turns the opponent's second
  address into strings: `sa_data[4..7]` as `%d.%d.%d.%d`, `ntohs(sa_data[0..1])`
  as `%d`. So the layout is port big-endian, two zero bytes, IPv4, zeros, which
  is what the client itself sends in `CMD_SEND_IPANDPORT_NTL`. INFERRED: the
  first address is `host_addr` and the second `reflexive_addr` (the NTL
  manager registers them with types 0x100 and 0x200, `0x356eb7f`). In this
  capture they are equal.
- What this server pushed, decompressed from the capture: `host_addr` as `bin8`
  holding `{address_family:1, sa_data:"STMAAMCoAJUAAAAAAAA="}`, port `0x4933`
  on 192.168.0.149, the opponent's own report, unchanged. The opponent entry
  that state `0xb` builds carries only the pid, the two addresses and one more
  dword, so INFERRED: `xnaddr`, `npid` and `xsession_info` are decoded when
  present and play no part in the P2P setup.

### The session fails before any network traffic (OBSERVED)

- A UDP capture of all interfaces (`pes-tcpdump`, `udp-73.pcap`) over the
  session windows shows **no datagram** between the two clients' NTL ports and
  none to the STUN server, from the relay reply to the check report, about
  280 ms. The capture clock was aligned to the TCP capture by the STUN tests
  of the retry's `PrepareNtl`, which each complete normally.
- The full TCP capture (all 23 connections) contains **no
  `CMD_SEND_SYSTEM_NOTICE`**. In this client the NTL manager's peer connect
  (`0x3572ca1`, run by the NTL thread `0x3572d90` when `NtlManager+0xf4` is 3)
  starts with `0x357195a("START")`, which creates `CmdSendSystemNotice` and
  waits for it before it touches a socket.
- The STUN side is working: every prepare runs `MappingTestIA`, `II`, `III`
  and `FilteringTestII` against `192.168.0.149:3478/3479` and gets answers.

So the failure is local to the client and earlier than the NTL connect.
INFERRED from the code, it is one of: TaskMatchSession state 6
(`0x355f101` -> `0x3580be1` -> `0x3580747`, session config and access-line
test, -> `0x35e47c0`, session creation); the P2pFullMesh strategy start
(`0x35f21e8`) before it asks the NTL manager to connect (`0x356d93c` at
`0x35f25ca`); or `0x356d93c` finding the NTL manager in a state other than 2 or
4. The strategy update (`0x35f20bc`) marks the session failed as soon as the
manager reads 2 (`0x356d95c`), and the backend then reports 6 (`0x3599b42`),
which matches the observed 280 ms. Which check fails was not established
statically, and no server field is implicated by what was read.

The 2021 fix does not carry over: the addresses were the missing input there,
and here they are present and decoded.

### Not the cause, but wrong (OBSERVED)

`POST /ntl/api/GateInfo.php`, which PES 2017's NTL prepare sends before every
retry, is answered `501` with "the PES 2013 gate response format is not
known" (`crates/pes-service-gate/src/gate.rs`, `respond`). The client carries
on and its prepare completes, so this does not block the session start. The
reply its consumer reads is described in `docs/pes2017-boot-sequence.md`
(`STATUS`, `API_STATUS`, `LOG_ACTIVE`, `SERVER_TIME`, `PUT_LOG_URL`).

### The measurement that settles it

One traced client is enough, because the failure is local and both clients
fail the same way. a gdb session with this spec; the first stage
that prints 0, or that never prints, is the failing check:

    0x355fdb9 "[TMS6] state 6 result=%d\n", $al
    0x3580c1b "[MP] controller=%x\n", *(int*)($esi+8)
    0x3580c78 "[MP] config+line test (0x3580747)=%d\n", $al
    0x3580c85 "[MP] create session (0x35e47c0)=%d\n", $al
    0x35f21e8 "[STRAT] start local=%d peers=%d\n", (*(int*)(*(int*)($esp+4)+0x18)-*(int*)(*(int*)($esp+4)+0x14))/0x38, (*(int*)(*(int*)($esp+4)+0x28)-*(int*)(*(int*)($esp+4)+0x24))/0x38
    0x356d93c "[NTLM] P2P start requested, NtlManager state=%d\n", *(int*)($ecx+0xf4)
    0x3572ca1 "[NTLM] connect peers=%d\n", *(int*)($ecx+0xf0)
    0x3572d08 "[NTLM] connected\n"
    0x3572d1b "[NTLM] connect failed\n"
    0x355fe56 "[TMS7] backend=%d\n", $eax
    0x355963b "[TQM] line 1707, OnlineModeMultiPlay=%x\n", *(int*)0x2628330

What each outcome would mean: `[TMS6]` 0 with `[MP]` config 0 puts it in the
config or access-line test; `[MP]` create 0 in session creation; `[STRAT]`
with local not 1 or peers not 1 in the setup lists; `[NTLM]` state other than
2 or 4 in the NTL manager's lifecycle; `[NTLM] connect` printing at all would
contradict the capture above and mean the system-notice command is created but
never sent.

## Quick Match after pairing: the failing check, found by tracing (OBSERVED, 2026-09-27)

A traced client (a gdb session, breakpoints stage by stage) showed
the session creation `0x35e47c0` failing in its init check `0x359ad3c`, whose
first step `0x35eef5c` calls the P2P full-mesh strategy start `0x35f21e8`.
That returns 0 at its second check: `0x356db22` with the argument 46 from the
session config, which is NTL control 4 (`0x3c0a54a` -> `0x3602a02` ->
`0x3b8c8ea`): set the socket's DSCP to 46 (Expedited Forwarding) by reading
`IP_TOS` with `getsockopt` (level 0, option 3) and writing it back shifted.
On some platforms the `getsockopt` fails with 10038 (`WSAENOTSOCK`), so the control
returns -1, the session is never created, and the client reports
`ER_MATCHING_RETRY` / `failed_reason=2` / `EYRH1707` without sending a packet.

Nothing the server sends is involved. `tools/dnshook` now answers an
`IP_TOS` get or set that fails as if it had succeeded (see
`src/sockopt_hooks.rs`), which is what Windows does on a UDP socket. With it,
two clients pass the peer check (`ok: true` from both), go through team
select and the match menu, and kick off.

## The competition menus with no competition (READ, 2026-10-02)

PES 2017 reaches the competition league's vocabulary (`CMD_*_COMPLG*`) from
its `Online/Compe` flow and from myClub
(`CommandObjectCmdGetComplgMyentryCompeIdForMyClub`). Each command is a
`CommandObjectCmd*` whose vtable (found with `tools/rtti-pe32.py`) has the
reply handler in slot 9 and the error handler in slot 10; the generated
decoders behind them are map readers that keep defaults and check nothing.

| Command | Reply handler | What it does with the reply |
|---|---|---|
| `CMD_GET_COMPLG_LIST` | `0x353cbde` | walks `compe_list`; `compe_num` 0 leaves on `nodata`, otherwise `proceed`; the error slot `0x353d425` leaves on `return` |
| `CMD_GET_COMPLG_MYENTRY_COMPEID` | `0x355452f` (myClub `0x3515163`, manager `0x3515311`) | stores `compe_id` as the current competition and proceeds |
| `CMD_JOIN_COMPLG_MODE` | `0x3541fe5` | reads nothing, `proceed`; the error slot `0x35420b2` leaves on `return` |

So a server with no competition answers the list with `compe_num` 0 and the
player's own entry (0 for none), and the client shows its own "no
competition" branch. That is what `crates/pes-era-keyvalue/src/competition.rs`
sends. A competition's own reads (`_INFO`, `_TEAM_DATA`, `_TOURNAMENT`,
`_PLAYOFF_*`, `_COMMENDATION_DATA`) are a seam until PES 2013's competition
league (`crate::pes2013_compe`) is wired for this title.
