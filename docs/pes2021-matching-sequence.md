# PES 2021 matching: from CMD_START_MATCHING to kickoff, read from the client

What a server must do after `CMD_START_MATCHING` so two clients pair and advance
toward a match, read out of `PES2021.exe` (PE32+, image base `0x140000000`).

Source and grading. Every address below is a virtual address in the retail
executable. The `.text` of the file on disk is byte-identical to a dump of the
running client (a page-by-page comparison found `.text`, `.pdata`, `.data`,
`.data2`, `.tls` identical; only `.text1`, `.debug$P` and a few scattered pages
differ), so static reading of `.text` is sound and `.pdata` is a valid
`RUNTIME_FUNCTION` table giving exact function bounds. **OBSERVED** here means
read from that code unless a passage says it was seen on a retail client. **INFERRED** means it
follows from the code with one link not traced end to end. Quick match, rooms,
Online Divisions and Co-op have been run on retail clients against this server
(see `docs/titles.md` and `docs/coverage.md`), and the sections that record a
run say so. The remaining statements are read from the code and have not been
checked against a wire capture of this command. The decompiles are not published; the field
table is `watch-matching-decoder.txt` and the state machine is
`task-quick-matching.c`.

The whole quick-match flow is one client-side state machine,
`onlinemode::TaskQuickMatching`, RTTI `.?AVTaskQuickMatching@onlinemode@@`,
vtable `0x14286eb78`, `Action` at `0x141122da0`, state byte at `+0x70`
(OBSERVED). Its per-state functions are the spine of everything below.

## 1. The push that pairs: CMD_WATCH_MATCHING

> Corrected by "Why the first pairing push was ignored" later in this
> document. `FINISH` is the value that advances (`FOUND` only records `ping`), and
> `SEARCHING` is the value that loads members. Read that section first.

### It is unsolicited; the watch is created by TaskQuickMatching state 1

The client keeps four global lists of live watches (a lock and list heads around
`0x14370ce48`; the receive dispatcher is `0x14121e3b0`, per-list matching is
`0x14121c350`/`0x14121c6e0`, all OBSERVED). A push is routed by its `msgid`
string only, matched with `memcmp`/`std::string::compare` against the registered
watches; there is no rqid on a watch. `CMD_WATCH_MATCHING`'s `OnReceive`
(`0x141105840`, vtable `0x142863028` slot 27) is what runs on arrival.

The watch is created by TaskQuickMatching state 1 (`0x1411229c0`), not armed at
login (see "Why the first pairing push was ignored" below). The server pushes
`CMD_WATCH_MATCHING` unsolicited and does not wait for a per-match
`CMD_REQWATCH*`. What TaskQuickMatching sends first is `CMD_START_MATCHING`
(state 0's builder path via `commandautomake` uses the `matching_type`,
`class_type`, `rating_level`, `ping_level` enums seen in the capture); the server
acknowledges that with `result="NOERR"` and then pushes `CMD_WATCH_MATCHING` when
it has paired the player. The server builds and sends it from
`crates/pes-era-keyvalue/src/pairing.rs` and `pes2021_menu.rs`.

### The decoder, field by field

`CmdWatchMatchingResult::decode` is `0x141d8b1c0` (vtable `0x142b2a160` slot 2).
It is a generated MessagePack map decoder: each key is compared with a literal
and its value stored; a nested record arrives as a `bin` whose bytes are parsed
again as a map (`msgpack_unpack_map`, `0x141c97b50`) and iterated; a list is a
loop over array elements. Nesting below is read from which loop encloses each
key's comparison (`watch-matching-decoder.txt`). Types: `str` = stored into a
`std::string`; `int` = msgpack integer/float64 converted inline (a **negative**
msgpack int decodes as 0 - the code takes the unsigned path only for tag `2`);
`bin` = a nested record. All OBSERVED.

```
CMD_WATCH_MATCHING (msgid) result
    msgid            str
    rqid             int      -> result+0x48   (rqid=0 for a push is fine; not checked)
    result           str      -> result+0x98
    player_num       int      -> result+0xb8   (counts member[])
    member           bin[]    list of member records (below), one per player
    matching_state   str      -> result+0xd0   THE arming field, see §1.4
    is_special_match str      -> result+0xf0
    special_match_rate int    -> result+0x110
    ping             int      -> result+0x114
    is_first_rookie_match  str -> result+0x118
    is_same_group_match    str -> result+0x138
```

Each `member[i]` is a `bin` holding a record with, in decoder order (OBSERVED):

```
member (record)
    matching_order   int
    is_owner         str     compared == "YES"  (see §3: owner hosts)
    pid              int
    pname            bin (record)
        name, xuid_one          str
        psn_user_id             bin (record) { account_id int, online_id str, is_valid_cache str }
        is_deleted              str
    host_addr        bin (record) { address_family int, sa_data str }
    reflexive_addr   bin (record) { address_family int, sa_data str }
    relayed_addr     bin (record) { address_family int, sa_data str }
    ntl_nat_type     int
    has_guestplayer  str
    rating           int
    manner           str
    team_power_lv    str
    division         str
    guest_info       bin (record)
        pname bin { name, xuid_one, psn_user_id{account_id,online_id,is_valid_cache}, is_deleted }
        is_platform_guest       str
    side             str
    retry_num        int
    base_team_id     int
    team_name        str
    hometown_info    bin (record) { nation_id int, label str, name str }
    game_result_wdl  bin[]  list of records { team_id int, game_result str }; "LOSE" is game_result's default
    is_pes_league_mode      str
    skill_rank       str
    is_entry_weekly_myclub  str
    weekly_point     int
    join_compe_rating int
```

Notes that matter for the encoder:
- `pname`, each `_addr`, `guest_info`, `hometown_info`, `game_result_wdl` and
  `psn_user_id` are each a **`bin` value carrying their own serialised
  MessagePack map** (the `0x141c97b50` re-parse), not inline maps - the same rule
  `crates/pes-proto/src/kv2021.rs` already enforces, and the same trio of
  `{address_family, sa_data}` sockaddr records PES 2013 uses. This matches the
  peer schema in `command-schema.txt`.
- `sa_data` is decoded by `0x1418538d0`, which base64-decodes it (the alphabet
  and `+`/`/` handling are in `0x14185c790`) into a raw `sockaddr`. So `sa_data`
  is base64 of the bytes after `address_family`, exactly as `CMD_SEND_IPANDPORT_NTL`
  delivers them (OBSERVED base64 decoder; that the wire form is base64 is the one
  strong inference here).
- `game_result_wdl` is a list of records, each `team_id` and `game_result`;
  `LOSE` (`0x142af39e0`) is the string `game_result` starts as when absent, not
  a key (READ in the same list of `CMD_GET_MYCLUB_MAINMENU_INFO`, decoder
  `0x141c14030`). `game_result` is one of `WIN`/`DRAW`/`LOSE` (table
  `0x143800eb8`). Sending it empty is safe. The push's handler (`0x141105840`)
  keeps each record in the member's entry as `team_id` and a mark: `WIN` 0,
  `DRAW` 1, anything else 2 (READ). With the myClub economy hosted, this
  server sends each member's kept myClub results there, newest first
  (`pes2021_myclub_economy::form_of`, CHOSEN); which screen shows them is not
  read.

### The enum-valued string fields, with every accepted value

The client stores these as strings but compares several against fixed name
tables. The tables are not on disk in readable form; each is filled at startup
by an initialiser and read here via the getter it is passed to. Values are
OBSERVED (indices are the integer the client maps each string to):

- **`matching_state`** - getter `0x141b9f8d0`, table `0x1438014e8`. In
  `CMD_WATCH_MATCHING`'s `OnReceive` only three are branched on (OBSERVED at
  `0x141105840`): index 1 `SEARCHING`, 2 `FOUND`, 3 `FINISH`. Also branched:
  4 `CANCEL`, 5 `TIMEOUT`, 6 `FAILED`. Full table index 0..: `CHECKALIVE`,
  `SEARCHING`, `FOUND`, `FINISH`, `CANCEL`, `TIMEOUT`, `FAILED`, `EVENT`, `COM`,
  `BLOCK`, `ROOM`, `TEAM`, `GAME_QUICK`, `TEAM_QUICK`, `COMPETITION`,
  `COMMUNITY`, ... What each does - §1.4.
- **`side`** - getter `0x141b9f760`, table `0x143801660`: 0 `HOME`, 1 `AWAY`,
  then `COOP`, `MYCLUB_COOP`, `PESLEAGUE`, ... For a 1v1 the pairing sets the
  owner's `side=HOME` and the other `side=AWAY`.
- **`division`, `team_power_lv`** - getter `0x141b9fb40`, table `0x1438010e8`:
  0 `TEAM_POWER_NONE`, 1..5 `TEAM_POWER_LV1`..`LV5`, 6 `TEAM_POWER_ANY`. (The
  same getter also serves language and other enums past index 6; only 0..6 are
  team-power values.)
- **`skill_rank`** - getter `0x141b9fb10`, table `0x143800c00`: 0
  `SKILL_RANK_NONE`, 1..12 `SKILL_RANK_12`..`SKILL_RANK_1` (index 1 is the
  *highest* rank), 13 `PENDING`, 14 `REQUEST`.
- **`is_owner`, `has_guestplayer`, `is_platform_guest`, `is_pes_league_mode`,
  `is_special_match`, `is_first_rookie_match`, `is_same_group_match`,
  `is_valid_cache`, `is_deleted`, `is_entry_weekly_myclub`** - the YES/NO getter
  `0x141b9fbd0`, table `0x143801cb8`: 0 `NO`, 1 `YES`. The client tests `== "YES"`.
- `manner` and `game_result` are stored as strings and not compared on this path;
  any value is accepted (INFERRED - no comparison found in `OnReceive`).

### What the client does per matching_state (OBSERVED, 0x141105840)

`OnReceive` reads `member[]` into the matching context regardless, then, on the
top-level `matching_state`:

- `SEARCHING` (1): call `0x141ecaf10` storing `member[...]+0x22c` - a UI update,
  stays searching. This is the "keep the spinner alive / update conditions" push.
- `FOUND` (2): read `result+0x22c` and call `0x141ecaf10` - records the offer.
  TaskQuickMatching leaves state 0 once the context reports a partner (state 0's
  gate `0x141120a10` needs the context and its member list populated), so `FOUND`
  carrying a full `member[]` is what advances the task off "Searching".
- `FINISH` (3): `match_status_set(1, ...)` at `0x1410383f0` - marks the matching
  phase done; the task proceeds to the connect states.
- `CANCEL` (4), `TIMEOUT` (5), `FAILED` (6): each sets an error status
  (`0x1410383f0` then `match_status_set` with a distinct line number - the error
  literals `ICWP`/`QIMJ`-style are the pushed line, e.g. `0x77`, `0x7d`, `0x83`,
  `0x89`) and the task ends via its fail path.

After the state switch, `OnReceive` also reads `member[recipient]`'s
`is_pes_league_mode`-adjacent flags into the online-system object (`+0x1e99`,
`+0x1e9c`), and sets two booleans on the matching object at `+0x190`/`+0x191`
from `has_guestplayer=="YES"`-style tests.

**So the minimal pairing push is:** `matching_state="FOUND"`, `result="NOERR"`,
`player_num=2`, and a two-element `member[]` in which exactly one member has
`is_owner="YES"`, both carry `pid`, `ntl_nat_type` and the three `_addr`
records, and sides are `HOME`/`AWAY`. A `SEARCHING` push beforehand is optional
and only updates the spinner. `FINISH` may follow, or `FOUND` alone may suffice
to advance - the task advances as soon as the context holds a partner (INFERRED
which of `FOUND`/`FINISH` is strictly required; both are handled). The push is
**per recipient**: the member marked `is_owner` is the same object for both, but
each recipient needs the *other* player's addresses to connect, so the two
pushes carry the same list.

## 2. Transport: it is Konami's NTL (STUN + TURN + raw UDP), not a new stack

OBSERVED from RTTI and strings, no new code needed to confirm:

- `.?AVINtlHelper@ntl@@`, source path `...\cobra\NatTraversal\NTL\ntl\NtlHelper.cpp` -
  the same NTL library family as PES 2013.
- Session strategies `OnlineSystemMultiplaySessionStrategyP2pFullMeshWithTurn`
  and `...P2pFullMeshTurnOnly` (source paths present) - peer-to-peer full mesh,
  with a TURN relay as fallback or as the only path.
- STUN/TURN throughout: `CHECK_STUN_RTT_COMPLETE`, `ERR_STUN_SYMMETRICNAT`,
  `ALLOC_TURN_PORT_COMPLETE`, `ALLOC_TURN_CHANNEL_BINDING_*`, `EDGE_TURN`,
  `ConnectTurnTask`, and the UDP hole-punch states `START_UDP_HOLE_PUNCHING_*` /
  `KEEP_UDP_HOLE_PUNCHING_*`.
- The three addresses per member (`host_addr`/`reflexive_addr`/`relayed_addr`)
  are the STUN/TURN candidate set, matching `crates/pes-stun`'s purpose and the
  PES 2013 model.

New relative to 2013: an explicit **game relay** server for larger modes. RTTI
`CmdGetGamerelayForMatching`, `CmdSetGamerelayCheckRes`,
`CmdWatchGamerelayCheckRes`, and `build_gamerelay_num_for_1vs1/3vs3/11vs11`
(enum-name constants). `game_sycom` is an enum, getter `0x141b9f730`, table
`0x143800738`: 0 `P2P`, 1 `SC` (server/relay). This is the client-side signal for
the expectation that 1v1 runs P2P, larger modes take a
relay, and the client chooses by `game_sycom`. All OBSERVED.

## 3. The ordered post-pairing sequence (TaskQuickMatching states, OBSERVED)

> The command names for states 1 to 8 below are wrong. See the corrected list in
> "Why the first pairing push was ignored": 1 creates the watches, 2 sends
> `CMD_START_MATCHING`, 4 is the "Searching" wait, 7 sends
> `CMD_GET_GAMERELAY_FOR_MATCHING`. States 9 onward, and where `CMD_GET_MATCHID`
> and the NTL connection really happen, are corrected in "After the pairing: the
> relay check and what follows".

`Action` `0x141122da0` runs these in order; each `+0x70` value is the state, each
function is in `task-quick-matching.c`. HTTP-style commands (`GET_*`) POST to a
URL from the URL list; the rest are the TCP `msg` commands. What the server owes
is a `result="NOERR"` reply to each request, plus the pushes noted.

| state | fn | client sends / waits | server owes |
|---|---|---|---|
| 0 | 0x141120a10 | (enters with matching context + `member[]` from WATCH_MATCHING) `CMD_START_MATCHING` was already sent | - |
| 1 | 0x1411229c0 | `CMD_WATCH_MATCHING` (arms/confirms) then `CMD_WATCH_GAMERELAY_CHECK_RES` | pushes as in §1 |
| 2 | 0x1411224b0 | `CMD_GET_MATCHID` (creates obj) | reply `match_id` (str), `upload` (str) |
| 3 | 0x141122810 | waits for GET_MATCHID reply; on it, `0x141b3a250` timestamp | - |
| 4 | 0x141120d10 | `CMD_SEND_ABNORMALEND` only if the owner set changed; 300 s guard | reply NOERR |
| 5 | 0x141120b70 | waits; 300 s timeout -> fail | - |
| 7 | 0x1411206a0 | `CMD_GET_GAMERELAY_QUALITYCHECKLIST` (url kind, +0xc0) | reply the quality list |
| 8 | 0x141120860 | waits for it; on done sets relay state 10 | - |
| 10 | 0x14111f960 | drives `TaskMatchSession` (see §4); on its end sets side via `match_status_set`, HOME/AWAY | - |
| 0xb | 0x14111f340 | PrepareNtl branch | - |
| 0xc | 0x1411222a0 | `CMD_SET_GAMERELAY_CHECK_RES` (obj +0xc8) - reports the chosen relay/quality, `game_sycom`, `error_code`, `is_special_match_confirm` | reply NOERR |
| 0xd | 0x141122450 | waits for it | - |
| 0xe | 0x141120570 | 30 s guard on relay-check states | - |
| 0xf | 0x141121720 | `CMD_WATCH_GAMERELAY_CHECK_RES` re-arm (+0xf8) | push `error_code` when relay ready |
| 0x10 | 0x141121830 | waits; branches on relay `game_sycom` (P2P vs SC), sets state 0x11/0x18/0x1a/0x1c | - |
| 0x11 | (inline) | `0x141153230`/`0x1411538a0`, then `CMD_GET_MATCHID` again via 0x141123280 owner scan | - |
| 0x12 | 0x141121970 | `CMD_SET_GAMEMEMBER` (+0xd8) | reply NOERR |
| 0x13 | 0x141121b30 | waits for SET_GAMEMEMBER | - |
| 0x15 | 0x141121cd0 | `CMD_SET_GAMEMEMBERENV` (+0xe0): per member `{pid, side HOME/AWAY, sideLeader YES/NO}`, `list_num`, `envlist` | reply NOERR |
| 0x16 | 0x141122100 | waits for SET_GAMEMEMBERENV | - |
| 0x18 | 0x141121080 | PrepareNtl: `CMD_SEND_IPANDPORT_NTL` again (+0xe8) then builds the NTL session task (`PrepareNtl`, +0xa8) | reply NOERR |
| 0x19 | 0x1411212f0 | waits for NTL prepare, then back to state 0 or on to session | - |
| 0x1b/0x1c | 0x141120240/0x141120290 | fail/leave: `CMD_CANCEL_MATCHING`, `CMD_LEAVE_ROOM_FORCE` | reply NOERR |

Which of the `HOME`/`AWAY` states run depends on `game_sycom`: a P2P match
(state 0x11 onward) does GET_MATCHID + SET_GAMEMEMBER(ENV) + SEND_IPANDPORT_NTL;
an SC/relay match takes the abnormalend/relay-check branch first. Exact ordering
is OBSERVED from the switch; the branch predicates are the relay flags read from
`0x141b3cbc0` (`this+0x10`) and `game_sycom`.

### TaskMatchSession (state 10 -> §4): the in-session command chain (OBSERVED)

`onlinemode::TaskMatchSession` update `0x141147b00` (vtable `0x142882890`) runs,
in order, each `msg` command with a NOERR reply owed and the noted pushes:

`CMD_GET_SERVER_ENV` -> `CMD_GET_TURN_SERVER_LIST` (url kind, reply the TURN
server list: `zone`, `address`, `port`, `id`, `pw`, `server_certificate`) ->
`CMD_SET_GAMEMEMBER` -> `CMD_START_SEND_GAME_SEQUENCE_DATA` -> the sync loop
`CMD_SEND_SYNC_NOTICE` / `CMD_WATCH_SYNC_NOTICE` (a revision/data-sync barrier:
the client sends each peer pid a `data` string and waits to receive one back
per expected peer, `data` de-duplicated by value - the same shape as PES 2013's
`CMD_SEND_NOTICE`/`CMD_WATCH_NOTICE` barrier) -> the multiplay session
(`CreateMultiplaySession`, `InitOnlineModeMultiplay`, then the NTL/TURN connect
and UDP hole punch). Its own state at `+0x70`, error state 0x17. Failure strings:
`Command error CMD_GET_SERVER_ENV`, `Command send error CMD_SEND_SYNC_NOTICE`,
`Revison check TIMEOUT`, `Other user disconnected`, `MultiplaySession backend is
NULL`, `Ping range over`, `DISCONNECT PES SERVER`.

## 4. Peer NTL handshake commands and their pushes (OBSERVED)

The NTL/relay commands the client sends and the pushes it waits for, by RTTI and
their creators:

- `CMD_SEND_IPANDPORT_NTL` (encoder `0x141d69c70`): sends the local candidate
  set `host_addr{address_family, sa_data}`, `reflexive_addr`, `relayed_addr`,
  `ntl_nat_type`, `file_hash_list`. Reply NOERR only. Already handled by this
  project's menu path (capture shows it at rqid 29).
- `CMD_SEND_TURN_ADDRESS_DATA` (task `0x1411e7a60`): sends `address` (base64
  blob), `address_data_size`. Waits for the push:
- `CMD_WATCH_TURN_ADDRESS_DATA` (OnReceive `0x141152bd0`; decoder reads
  `address` str, `address_data_size`): the relayed peer address.
- `CMD_WATCH_PUNCHING_DATA` (created by the multiplay session `0x141172ff0`;
  decoder reads `host_addr{address_family, sa_data}`, `reflexive_addr`,
  `ntl_nat_type`): the peer's punch target for the UDP hole punch.
- `CMD_GET_TURN_SERVER_LIST` (url kind): the TURN server credentials, above.
- `ConnectTurnTask` (`0x1411e76e0`) allocates the TURN port, permission and
  channel binding when a relay is needed.

The actual match media is raw UDP over the NTL "Multiplay" layer
(`OnlineModeMultiplay`, `MultiplaySession`), peer-to-peer full mesh for small
rooms and via the game relay for large ones, chosen by `game_sycom`.

## 5. What makes the client give up (OBSERVED timeouts and codes)

- `CMD_WATCH_MATCHING` `matching_state` of `CANCEL`/`TIMEOUT`/`FAILED` ends the
  task with `ERR_MATCHING_CANCELED` / `ERR_MATCHING_TIMEOUT` / `ERR_MATCHING_FAILED`
  (error-name enum near `0x142ae0e20`).
- State 4/5 (`0x141120d10`/`0x141120b70`): a 300000 ms (300 s) guard on the owner
  wait; exceeding it fails.
- State 0xe (`0x141120570`): 30000 ms guard on the relay-check states.
- State 0x19 (`0x1411212f0`): retry loop with a per-attempt timer; on exhaustion
  fails via `0x1411234f0`, which forces state 0x1a/0x1c (abnormalend/leave).
- TaskMatchSession: `Revison check TIMEOUT` on the sync barrier; `Ping range
  over` if measured ping is out of range; a 10000 ms guard on the sync notice
  (`0x14114a090`), and 15000 ms in the session connect wait.
- The generic silence trap applies: a push the client is waiting for that never
  comes leaves the task stalled in that state until its guard fires, then it
  ends with a matching error, not a protocol error.

## What is still unknown

- **The exact wire encoding of `sa_data`.** Read as base64 of a raw sockaddr
  (base64 decoder OBSERVED at `0x14185c790`); not confirmed against a capture of
  this command, and PES 2013's `sa_data` was raw text, so verify before trusting.
- Resolved: only `FINISH` advances (`FOUND` records `ping`), observed on a
  retail client; see "Why the first pairing push was ignored". The watch is
  created by TaskQuickMatching state 1, not at login.
- **`CMD_GET_MATCHID` reply fields beyond `match_id`/`upload`** and whether the
  client validates `match_id`'s shape.
- **Everything below the wire**: negative-int handling means integer fields must
  be sent as non-negative msgpack ints; the member-record `bin`-nesting rule is
  as in `kv2021.rs`; both are OBSERVED from the decoder but neither is checked
  against real bytes.
- The items above that are not marked resolved are read from the code and not
  checked against a wire capture.

## Files

- `watch-matching-onreceive.c` /
  `.s` - `CMD_WATCH_MATCHING` handler, decompile and annotated disassembly
  (the enum getter indices the decompiler drops are only in the `.s`).
- `watch-matching-decoder.txt` - the
  `CmdWatchMatchingResult` decoder's field tree, types and destination offsets.
- `task-quick-matching.c` - the whole
  TaskQuickMatching state machine and its per-state functions.
- `task-match-session.c` - TaskMatchSession
  and the sync-notice barrier.
- `command-routing.c` - how a push reaches a
  handler (dispatch by `msgid`) and the command object base send/receive.
- `gamerelay-check.c` - the relay path,
  `game_sycom` and the relay-check commands.
- `gamerelay-verdict.c` - the HTTP command
  path, the fail helper, the session-result mapping, and the builders and
  handlers of the commands between the relay fetch and the match.
- `gamerelay-decoders.txt` - the reply and
  push decoders on that path, field by field, and the enum tables.
- `error-code.c` - the error log and how a
  `CODE:` string is built.

## Why the first pairing push was ignored

What happened (OBSERVED on a retail client): the server answered
`CMD_START_MATCHING` (rqid 80) with `NOERR` and, in the same TCP write, pushed
`CMD_WATCH_MATCHING` with rqid 0, `result="NOERR"`, `matching_state="FOUND"`,
`player_num=2` and two `bin` member records (the recipient, `is_owner="YES"`,
`side="HOME"`; a phantom pid 900, `side="AWAY"`). The client stayed on
"Searching for an opponent", sent only `CMD_SEND_HEARTBEAT`, and raised no
dialog.

**The cause is the value `FOUND`.** In this client `FOUND` updates one integer
and nothing else. The state machine leaves "Searching" only on
`matching_state="FINISH"`. §1's per-state description above has `SEARCHING` and
`FOUND` backwards, and this section supersedes it. The push was delivered and
handled correctly. Delivery, rqid and field content play no part (all OBSERVED
in code; the addresses follow).

### What each matching_state does (OBSERVED, 0x141105840 with matching-status.s)

`OnReceive` works on the matching context `ctx` (`0x14100f540(matching+0x18)`).
Its status is the int at `ctx+0x10`, read by `0x141b3cbc0` and written by
`0x141038430(ctx, status, file, line)`. The result object's `matching_state` is at
`+0x1e8`: the decoder's `r13+0xd0` plus the base `0x118`.

| `matching_state` | what `OnReceive` does | `ctx+0x10` afterwards |
|---|---|---|
| `SEARCHING` | status := 1 (line `0x6a`), clear `ctx` members (`0x141038250`), load every `member[]` into `ctx` (`0x1410381d0`) | 1 |
| `FOUND` | `ctx+0x1c := result+0x22c` (`0x141ecaf10`). `+0x22c` is `ping` (decoder `r13+0x114`). Members are not read. | unchanged (0) |
| `FINISH` | `ctx+0x14 := 1` (`0x1410383f0`), status := 2 (line `0x77`), clear, load every `member[]` | **2** |
| `CANCEL` / `TIMEOUT` / `FAILED` | `ctx+0x14 := 1`, status := 8 / 10 / 12 | 8 / 10 / 12 |
| anything else | nothing | unchanged |

Then, for every value, `OnReceive` sets these flags. If `0x14101c620()`:
`is_special_match=="YES"` goes to online-system `+0x1e99`, and `+0x1e9c` gets
`special_match_rate`. Always: `ctx+0x190 := is_first_rookie_match=="YES"` and
`ctx+0x191 := is_same_group_match=="YES"`. §1 attributed these flags to other
fields.

### Where TaskQuickMatching waits, and on what (OBSERVED, task-quick-matching.c)

The state names in §3's table are wrong for states 1 to 8. The per-state
functions create these objects (string literals passed to the factory
`0x140ffb200`):

- **State 0** `0x141120a10`: needs the client's own matching context
  (`0x140ff3ec0`, error line `0x246` without it) and **resets** it
  (`0x141038200`: status 0, flags 0, members cleared). No server input.
- **State 1** `0x1411229c0`: creates the watches `CmdWatchMatching` (or
  `CmdWatchMatchdayPickupMatching` when `+0x97`) and `CmdWatchGamerelayCheckRes`.
  **This is where the `CMD_WATCH_MATCHING` watch comes into being.** It is not a
  standing login-time watch as §1 inferred.
- **State 2** `0x1411224b0`: creates `CmdStartMatching` **only if the status is 0**.
  Any other status fails at line `0x2a6`. `Action` runs states 1 and 2 in the same
  call (case 1 falls through), so the watch object is created before the request
  object.
- **State 3** `0x141122810`: waits for the `START_MATCHING` reply. A non-`NOERR`
  reply fails at line `0x2d0`. On success it stamps `+0x80 := now`.
- **State 4** `0x141120d10`: **the "Searching" wait.** If `now > +0x80 + 300000`,
  it fails at line `0x2fb`. Otherwise it switches on the status: **0, 1, 4 keep
  waiting**; **2 proceeds** (sets `ctx+0x14`, copies every member whose `pid`
  differs from the local player's (`0x141010b00`, INFERRED to be own pid) into
  `ctx+0x20` as the opponent, sets `ctx+0x15`); anything else fails at line
  `0x317`.
- **State 5** `0x141120b70`: waits for `ctx+0x14`, then requires status 2 (else
  line `0x34a`); the same 300 s guard (line `0x33c`).
- **State 6** is a passthrough to state 7. **State 7** `0x1411206a0` creates
  `CmdGetGamerelayForMatching`, and state 8 waits for it. After that come
  `TaskMatchSession` (state 9), `CmdSetGamerelayCheckRes` (0xc),
  `CmdSendMatchingResult` (0xf), `CmdSetGamemember` (0x12),
  `CmdSetGamememberenv` (0x15), `TaskSyncManager` (0x16), and
  `CmdLeaveRoomForce` + `PrepareNtl` (0x18).

With `FOUND` the status stays 0, so state 4 returns 0 on every tick. The client
sends nothing more than its heartbeat. After 300 s from the `START_MATCHING` reply
it should fail at line `0x2fb` (INFERRED prediction; the dialog code that line
maps to was not traced).

### Delivery: when a push is kept and when it is thrown away (OBSERVED, push-admission.c)

- **Admission.** The connection's inbound handler `0x14123ff00` appends a message
  to its queue (`conn+0x1e0`, 0x60-byte entries, capped at 256) **only if**
  `0x14121d1a0(msgid)` finds that msgid among the currently registered entries.
  Those are the in-flight requests `0x14370cf70` (searched by `0x1412198d0`), the
  watches `0x14370cf90` (`0x141219c00`) and two more lists (`0x14370cfc8`,
  `0x14370d000`). **A push whose msgid has no registered watch is discarded
  silently.** A reply whose request is not in flight is discarded the same way.
- **Requests** are matched on msgid **and** rqid (`0x14121c350` ->
  `0x14123f970`, rqid at entry `+0x40`). They time out with `ERR_CLIENT_TIMEOUT`.
- **Watches** are matched on msgid only (`0x14121c6e0` -> `0x14123fcb0`); **rqid is
  never compared**. A push is handed over (`0x141179380` decodes it into the
  result object) only when slot 21 (`0x141179070`) reports that the previous
  result has been consumed, meaning the `result` string is empty. Otherwise it
  stays queued for the next tick, so back-to-back pushes are not lost. The watch
  entry is never erased on delivery; the watch is persistent.
- **The watch's own gate** (slot 14, `0x1411ca640`): the decoded `result` must
  equal `"NOERR"` (global `0x14370ca10`, interned from the literal at
  `0x14289d034`). If it does, `OnReceive` runs on the next tick and `result` is
  cleared. If it does not, the command object takes its error exit and the watch
  ends. **One non-`NOERR` push kills the watch for the rest of the search.**
- **Registration timing.** A CommandObject reaches registration on its third tick
  (`0x14116b400`: state 0 posts event `0x1030004`; state 1 waits for `0x1030005`,
  which sets `+0x9b` via slot 2 `0x14116b920`; state 2 calls slot 13). The
  watch's slot 13 (`0x1411ca580` -> `0x14121bd30`) puts it straight onto the
  watch list. A request's slot 13 (`0x141178f60` -> `0x14121b4e0`) only puts it
  on the *pending* list `0x14370cf58`. The request goes on the wire later, in the
  net update (`0x14121ee60` -> `0x14121cac0`, pending -> in-flight). Both objects
  share slots 0, 2, 18 and 19 (RTTI vtables `0x142863028` and `0x1428622b0`).
  The watch is created first and inserted first among equal-priority children
  (`0x1414a5650`). So the watch is registered no later than the frame in which
  `START_MATCHING` is transmitted, and therefore before any reply or push to it
  can arrive (INFERRED: the tick order of the task's children and the thread that
  runs `0x14123ff00` were not traced end to end). **A push in the same write as
  the `START_MATCHING` reply is admitted.** Nothing in the observed run needs a
  delay to explain it.
- `0x14121e3b0` is not a receive dispatcher. It snapshots every live list into a
  backup set while the reconnect state `0x14370ce44` is 1, and `0x14121d900`
  restores them at state 3.

### Fields: nothing in the observed push is rejected (OBSERVED)

- `msgid` must be exactly `CMD_WATCH_MATCHING` (length and bytes;
  `0x142b29d98`, used by the constructors `0x141d896b0`/`0x141d89790`). `rqid` is
  free. `result` must be `NOERR`.
- `player_num` is decoded into `+0x1d0` and never read by `OnReceive`. The member
  count is the length of `member[]` (`+0x1d8`, records of 0x380 bytes at `+0x1e0`).
- `OnReceive` converts member fields and rejects none. Enum strings that match
  nothing fall back to index 0. That covers `division`, which is compared against
  `NONE`/`D12`..`D1` (getter `0x141b9f6e0`), not the `TEAM_POWER_*` table §1
  gives. It also covers `manner`, compared against `C`/`B`/`A`/`AA`/`AAA`
  (`0x141b9f800`), and `team_power_lv` (`TEAM_POWER_LV1`..`LV5` -> 1..5, else 0).
  `side` maps `HOME` 0, `AWAY` 1, anything else 2. `is_owner` is stored, not
  checked. The recipient may be the owner. `matching_order` is copied, not
  checked. `pid` is a 32-bit field (`+0x28`), so 141458799 fits.
- `sa_data` goes through the base64 decoder `0x14185c790`. An empty string decodes
  to 0 bytes without error, and a trailing group shorter than 4 characters decodes
  to 0 bytes, so real addresses must be padded base64. Empty addresses do not stop
  the pairing. They will matter at the NTL stage, not here.
- Omitting `join_compe_rating` and `game_result_wdl` is harmless. The decoder only
  stores the keys that are present.

### What the server must send

1. Reply to `CMD_START_MATCHING` with `result="NOERR"` (already done). Never
   push `CMD_WATCH_MATCHING` to a client that has not sent `START_MATCHING` in
   this search. Before state 1 there is no watch, and the push is discarded. A
   push that set a non-zero status before state 2 would also make state 2 fail at
   `0x2a6`.
2. Push `CMD_WATCH_MATCHING` with **`matching_state="FINISH"`**, `result="NOERR"`,
   any rqid (0 is fine), and the full `member[]`: one record per player, the
   recipient's own `pid` included, `side` `HOME`/`AWAY`. This is the push that
   moves the status to 2 and loads the members, and it alone releases state 4. It
   may go in the same write as the `START_MATCHING` reply or at any time within
   300 s of it.
3. `SEARCHING` (status 1, members loaded) and `FOUND` (sets `ctx+0x1c` from
   `ping`) are optional and cannot advance the task. If sent, each must carry
   `result="NOERR"`, and they must precede `FINISH`. A later `SEARCHING` would put
   the status back to 1 before state 4 sees 2 (INFERRED from the handler; whether
   state 4 has already consumed the 2 depends on tick timing).
4. Expect the client's next request to be **`CMD_GET_GAMERELAY_FOR_MATCHING`**
   (state 7), not `CMD_GET_MATCHID`.

Evidence: `push-admission.c` (admission,
matching, the CommandObject tick, the watch's `NOERR` gate, the base64 decoder)
and `matching-status.s` (the `ctx` status accessors, the `FOUND` setter, the
state-4 switch).

## After the pairing: the relay check and what follows

What happened (OBSERVED on a retail client against this server, capture
`75-pes21.jsonl`, decoded with `decode-capture`): after `CMD_START_MATCHING`
NOERR and the `FINISH` push, the client showed "Matchmaking - Checking
Connection Status." and sent `CMD_SET_GAMERELAY_CHECK_RES` with
`error_code="ER_MATCHING_RETRY"`, `game_sycom="P2P"`, `failed_reason=0`. Refused,
it showed `CODE:C_XRKX_0096`. Answered NOERR (later runs), it went on to
`CMD_SEND_MATCHING_RESULT` with `error_code="EYRH1050"` and `CMD_LEAVE_ROOM` with
the same code, then searched again.

**The client did send an HTTP request.** The same capture has, between the push
and the report, on port 5001:

    POST //gamerelay HTTP/1.0
    Content-Type: application/x-www-form-urlencoded

    msgid=CMD_GET_GAMERELAY&rqid=0&urltype=GET_GAMERELAY&pid=141458799

and this server answered `200` with `Content-Type: application/json` and the body
`{}`. That reply is the whole cause. Everything below is read from the code; the
addresses are in `gamerelay-verdict.c`, `gamerelay-check.c`,
`task-quick-matching.c`, `task-match-session.c`, `gamerelay-decoders.txt` and
`error-code.c` in the PES 2021 decompile.

### Why the client reported ER_MATCHING_RETRY (OBSERVED)

1. State 7 (`0x1411206a0`) creates `CmdGetGamerelayForMatching`. It is an HTTP
   command: its vtable `0x1428473e0` has the HTTP slots 13 and 14
   (`0x141178290`, `0x141178690`), the same two `CmdGetDlcFilelist` uses. Its
   option (`0x141c51530`) carries msgid `CMD_GET_GAMERELAY` and URL kind
   `GET_GAMERELAY`, which this server's URL list provides.
2. The reply body is decoded by `CmdGetGamerelayResult` (`0x141c51fd0`), which
   starts with `msgpack_unpack_map` (`0x141c97b50`). `{}` is not a MessagePack
   map (`0x7b` is a positive fixint), so no key is stored and `result` stays
   empty.
3. Slot 14 (`0x141178690`) compares `result` (result object `+0x1b0`) with
   `NOERR`. It is not equal, so `0x14116ba00(cmd, result, 1, ...)` sets the
   command's error byte `+0x98`.
4. State 8 (`0x141120860`) sees `+0x98 == 1`, sets the relay-check code to 10,
   logs line `0x41a` (1050) of `OnlineModeTaskQuickMatching.cpp` and calls
   `0x1411234f0`. That helper goes to state `0xc` when the matching context says
   a partner was found (`0x140a680e0`), otherwise to `0x1c`/`0x1a`.
5. State `0xc` (`0x1411222a0`) sends `CMD_SET_GAMERELAY_CHECK_RES`. Its builder
   (`0x1410e99b0`) maps the relay-check code to `error_code` (table below), and
   code 10 becomes `ER_MATCHING_RETRY`. `game_sycom` is `P2P` because the relay
   mode is not 2.

So the report was not about ping, peer addresses, the phantom's `ntl_nat_type`
or a field of the pairing push. The client never reached the connection test at
all: `TaskMatchSession` is created in state 9, after the relay fetch succeeds.
The `EYRH1050` the client sent afterwards names exactly this exit (see "The
error-code convention" below).

### The relay object and its check code (OBSERVED)

The matching object's `+0x58` points at a relay record `R`, reset by
`0x141095d60` in state 7 and filled by `CMD_GET_GAMERELAY`'s OnReceive
(`0x1410c1610` -> `0x141095dd0`):

| field | meaning |
|---|---|
| `R+0x00` | relay mode: 1 if `game_sycom=="P2P"`, 2 if `"SC"`, else 0. State 9 turns anything but 2 into 1. |
| `R+0x10` | `"ip:port"` string (SC only) |
| `R+0x30`, `R+0x38`, `R+0x58` | `gamerelay_index`, `ip_addr`, `port` (SC only) |
| `R+0x60` | the opponents: every member whose `pid` is not the player's own (state 9) |
| `R+0xb0` | the relay-check code |

Who writes `R+0xb0`, and the `error_code` the builder `0x1410e99b0` sends for it:

| code | written by | `error_code` sent |
|---|---|---|
| 0 | state 9, after creating `TaskMatchSession` | `ER_MATCHING_RETRY` |
| 3 | state 10 when the session ended well and the peer link is up; or `0x14114a000` for session result 1 | `NOERR` |
| 4 | `0x14114a000`, session result 2 (revision-check timeout, other user disconnected) | `ER_CONNECT` |
| 5 | `0x14114a000`, session result 3 (revision error, DATAPACK error, unknown) | `ER_SERVER_GONE` |
| 6 | `0x14114a000`, session result 4 ("Ping range over") | `ER_PING` |
| 7 / 8 | the `CMD_WATCH_GAMERELAY_CHECK_RES` push (below) | - |
| 9 | state 10, player cancelled (`+0x95`) | `ER_CANCEL` |
| 10 | relay fetch failed (state 8), no session (state 10), any other session failure (`0x14114a000`), 30 s without a verdict (state `0xe`), verdict `ER_SERVER_GONE` | `ER_MATCHING_RETRY` |

Values 1 and 2 are transient on the `+0x96` path (`0x14111f340`). The full
`error_code` enum (getter `0x141b9f780`, table `0x1438022e0`) is: 0 `NOERR`,
1 `ER_CONNECT`, 2 `ER_PING`, 3 `ER_CANCEL`, 4 `ER_MATCHING_RETRY`,
5 `ER_SERVER_GONE`, 6 `NO_DOWNLOAD`, 7 `NO_RETRY`, 8 `HAD_RETRY`, 9 `NOSET`,
10 `TEAMONLY`, 11 `GAMEONLY`, 12 `ROOMONNLY` (sic). This report only ever
carries the first six.

`failed_reason` (`+0x260`) is the global `0x14370bfe0`, a stage number written
by the multiplay layer: 2 by `TaskMatchSession` state `0xb`, 3 to 7 by
`0x1410057c0` and `0x141003950`. It was 0 here because no session was ever
configured (INFERRED meaning; the writers are OBSERVED). The keys `gamerelay`,
`gamerelay_index`, `ip_addr`, `port` and `grid` stay out of a P2P report.

### What CMD_GET_GAMERELAY must return (OBSERVED fields, INFERRED framing)

The reply is a MessagePack map in the HTTP body, the same framing as the
`CMD_GET_DLC_FILELIST` reply this server already serves and the client already
accepts through the same two HTTP slots. Decoder `0x141c51fd0`:

| key | type | use |
|---|---|---|
| `msgid` | str | `CMD_GET_GAMERELAY` |
| `rqid` | int | echo the form's `rqid` (0) |
| `result` | str | must be `NOERR` |
| `game_sycom` | str | `P2P` for a 1v1. Absent also ends up as P2P (state 9). |
| `gamerelay_index`, `ip_addr` (str), `port` (int), `grid` (int) | | only read for `SC` |

`corpus/pes2021/reference/command-schema.txt` lists `result:number`, `ip_addr:record` and
`game_sycom:record` for this command. All three are strings.

### Between the relay fetch and the report: TaskMatchSession (OBSERVED)

State 9 (`0x14111f500`) creates `TaskMatchSession` with the opponents' pids and
sets its ping limit `+0x88` from the matching context's `+0x1c` (`0x1410382c0`),
which is the `ping` of a `FOUND` push. State 10 (`0x14111f960`) waits for the
session to reach its end state `0x1a`. The session (`0x141147b00`), for P2P, in
order:

1. **`CMD_GET_MATCHID`** (states 1-2). Request carries only `client`/`svrtype`
   (`0x140ffa690`). Reply (`0x141ba0600`): `result`, `match_id` (str, stored by
   `0x140ffadf0`), `upload` (str). `upload=="YES"` makes this client the one that
   sends step 3 (`0x140ffb430`). A non-NOERR reply ends the session with result 5.
2. **`CMD_SEND_SYNC_NOTICE`** (P2P only, states 3-4). Builder `0x141216620`:
   `pid_list_num`, `pid_list` (the opponents' pids), `data` (built by
   `0x141149460` as each opponent pid followed by `,`). Reply NOERR, then the
   client waits for the push **`CMD_WATCH_SYNC_NOTICE`** `{result:"NOERR",
   data:str}`. That watch is standing, armed at login by `0x140fe9e60` ->
   `0x141152b00`, and its OnReceive `0x1412169c0` only queues `data`; the content
   is never compared. One queued item releases the wait (`0x14114a090` returns
   1). With none, the wait gives up after 10 000 ms and **the session carries on**
   (return -2 is treated like success in state 4).
3. **`CMD_START_SEND_GAME_SEQUENCE_DATA`** `{pid}` (states 5-6), only when
   `upload=="YES"`. Reply NOERR.
4. **`CMD_GET_SERVER_ENV`** (states 7-8). Reply NOERR; the fields it reads are
   in `gamerelay-decoders.txt` (`is_revision_check` and `is_check_myclub_level`
   compared with `YES`, `max_division`, ping thresholds, timeouts). A non-NOERR
   reply ends the session with result 5.
5. **HTTP `GET_TURN_SERVER_LIST`** (states 9-10, P2P only). State 10 does not
   test its error byte, so a failure here does not stop the session.
6. `SetConfig` (`0x1411497d0`): P2P mode 1, the opponents' addresses from
   `R+0x60` turned into host strings, ping check enabled when the limit is
   non-zero. Then `CreateMultiplaySession` (`0x141148f30`) and a poll of the
   backend state (`0x1411b1230`): 4 is connected, above 4 is failure (one retry
   after 15 000 ms), below 4 keeps polling. This is the NTL connection to the
   peer (STUN, TURN, hole punch; `CMD_SEND_TURN_ADDRESS_DATA`,
   `CMD_WATCH_TURN_ADDRESS_DATA` and `CMD_WATCH_PUNCHING_DATA` belong to this
   layer, not traced here).
7. `InitOnlineModeMultiplay` (`0x141148fc0`), then the revision check over the
   peer link (online-system `+0x5c4`: 1 ok, 2 timeout, 3 revision error,
   4 DATAPACK error, 5 other user disconnected), then the ping check
   (`0x141149050`) when enabled.

Success needs the session's result 1 **and** the online-system flag `+0x209`
(peer link up), checked in state 10. Nothing the server sends can stand in for
the second.

### The verdict: CMD_WATCH_GAMERELAY_CHECK_RES (OBSERVED)

- The `CMD_SET_GAMERELAY_CHECK_RES` reply decoder (`0x141d1b6b0`) reads `msgid`,
  `rqid`, `result` only. State `0xd` does not look at the result, yet the refused
  reply produced the `C_XRKX_0096` dialog (OBSERVED), so the command layer raises
  it on its own (INFERRED; the raising site was not read).
- State `0xe` (`0x141120570`): if the client's own code is already 7, 8 or 10 (it
  failed on its own), it does not wait. Otherwise it waits for the push, up to
  **30 000 ms** from the reply to `SET_GAMERELAY_CHECK_RES`, then sets 10.
- The push `CMD_WATCH_GAMERELAY_CHECK_RES` (decoder `0x141bd6cc0`): `msgid`,
  `rqid` (any), `result` (must be `NOERR`, or the watch dies), `error_code` (str).
  The watch is created in TaskQuickMatching state 1 and matched on msgid only.
  OnReceive `0x14109fe50`: `NOERR` -> 7, `ER_SERVER_GONE` -> 10, **any other
  value** -> 8.
- The push writes `R+0xb0` the moment it is handled. State 9 zeroes it when the
  session starts, and a push that lands while the session runs makes state 10
  abandon the session (`0x14111f960`, line `0x497`). **Send it only after the
  client's own `SET_GAMERELAY_CHECK_RES`.**
- The client reports only its own result and nothing in it combines two reports.
  The server is the only party that sees both, so the verdict has to be decided
  there: `NOERR` to both when both reported `NOERR`, otherwise the same
  non-`NOERR` value to both (INFERRED design; the client side is OBSERVED).

Then state `0xf` sends **`CMD_SEND_MATCHING_RESULT`** (builder `0x1410c8940`:
`game_sycom`, the player's own and first opponent's address records as
`member`/`vs_member`, `gamerelay_ip_addr`/`gamerelay_ip_port` for SC,
`quality_select_kind`, `quality_antenna`, and `error_code` = the newest logger
code, empty if nothing was logged). Reply NOERR (`msgid`, `rqid`, `result`).
State `0x10` (`0x141121830`) then branches on the code:

| code | state | what the client does |
|---|---|---|
| 7 (`NOERR`) | `0x11` | goes on to the match |
| 8 (any other) | `0x18` | retry: `CMD_LEAVE_ROOM` (`CmdLeaveRoomForce`, carrying `error_code`) when `0x14103c3f0()` is null, then the `PrepareNtl` task, then state 0, a new `CMD_START_MATCHING` (retry count `+0x90`, deadline `+0x88`) |
| 10 (`ER_SERVER_GONE`, timeout, own failure) | `0x1a` / `0x1c` | gives up: status 12; `0x1c` sends `CMD_CANCEL_MATCHING` if still searching, else `CMD_LEAVE_ROOM` with `error_code` |

The observed run took the last row (own failure, code 10), which is why
`CMD_LEAVE_ROOM error_code="EYRH1050"` followed.

### After a NOERR verdict (OBSERVED)

State `0x11` asks whether the player's own member record has `is_owner` set
(`0x141123280` returns record byte `+0xa8`, the `is_owner` flag). The owner goes
through **`CMD_SET_GAMEMEMBER`** (state `0x12`; builder `0x1410fed20`, no fields
besides `client`/`svrtype`) and **`CMD_SET_GAMEMEMBERENV`** (state `0x15`;
builder `0x1410ff130`: `list_num`, `envlist[]` of `{pid, side HOME|AWAY,
sideLeader YES|NO}`), each answered NOERR. Everyone then runs `TaskSyncManager`
(state `0x16`, `0x141131850`, matching status 6) and waits for it (state `0x17`,
status 7), then ends (`0x1b` -> `0x1d`). What `TaskSyncManager` exchanges was not
traced.

### Corrections to sections 3 and 4

- `CMD_GET_MATCHID` belongs to `TaskMatchSession`, before the report, not to
  TaskQuickMatching states 2-3.
- The NTL connection to the peer is made inside `TaskMatchSession`, **before**
  `CMD_SET_GAMERELAY_CHECK_RES`; the report is its verdict. `CMD_SET_GAMEMEMBER`
  and `CMD_SET_GAMEMEMBERENV` come after the server's verdict, owner only.
- TaskQuickMatching sends `CMD_SEND_IPANDPORT_NTL` only through `PrepareNtl` on
  the retry path (state `0x18`).
- `CMD_GET_GAMERELAY_QUALITYCHECKLIST` is not on the quick-match path: none of
  TaskQuickMatching's per-state functions names it.
- State `0xf` is `CMD_SEND_MATCHING_RESULT`, not a re-armed watch; the watch is
  the one created in state 1.

### The error-code convention (OBSERVED, one link INFERRED)

The client keeps a global error log (`0x141159210` -> `0x14370c8f8`). Every
failure site calls `0x141159370(log, func, file, line, number)`, which keeps the
file's basename. `0x141158ce0` turns the newest entry into the code:

- four letters from the file string: letter `k` is (the sum of the signed bytes
  at positions `i` with `i % 4 == k`) mod 26, plus `A`;
- then, when `number` is negative (`0x141159220` passes -1), the decimal line:
  `EYRH1050` is `OnlineModeTaskQuickMatching.cpp` line 1050 (`0x41a`), the
  state-8 exit above. `QIMJ` is `OnlineLoginTaskConnectAccount.cpp`, the login
  code seen earlier;
- otherwise `_` and the number padded to four digits, then `_` and `func` if it
  is not empty.

The dialog shows that string after `CODE:` (`0x140bec950`). Command failures
follow the same hash applied to the **msgid**, with the number being the index
of the result name in the table at `0x143802350` (0 `NOERR`, 8
`ERR_CLIENT_SVRFORMAT`, 96 `ERR_REFUSED`, 97 `ERR_PING_REFUSAL`, ...), a `C_`
prefix and, for HTTP, the status: `C_XRKX_0096` is `CMD_SET_GAMERELAY_CHECK_RES`
refused, `C_DQKP_0096` is `CMD_GET_CHALLENGECODE` refused, `C_GKCC_0008_200` is
`CMD_AUTH_STEAM` with `ERR_CLIENT_SVRFORMAT` over HTTP 200. The hash and the
table are OBSERVED and all three codes match; the site that writes the `C_`
prefix for command errors was not found (INFERRED). Tags for this path:
`QUTM` `CMD_GET_GAMERELAY`, `BYSX` `CMD_GET_MATCHID`, `GHQZ`
`CMD_SEND_SYNC_NOTICE`, `NSVA` `CMD_START_SEND_GAME_SEQUENCE_DATA`, `ETRH`
`CMD_GET_SERVER_ENV`, `LOAJ` `CMD_GET_TURN_SERVER_LIST`, `YHAK`
`CMD_SEND_MATCHING_RESULT`, `DYUN` `CMD_SET_GAMEMEMBER`, `LYLN`
`CMD_SET_GAMEMEMBERENV`, `FGHA` `CMD_LEAVE_ROOM`, `MXNV`
`OnlineModeTaskMatchSession.cpp`.

### What the server must send, P2P 1v1

1. `POST /gamerelay` (`CMD_GET_GAMERELAY`): HTTP 200, body a MessagePack map
   `{msgid:"CMD_GET_GAMERELAY", rqid:0, result:"NOERR", game_sycom:"P2P"}`,
   framed like the `CMD_GET_DLC_FILELIST` reply. Not JSON.
2. `CMD_GET_MATCHID`: NOERR, `match_id` (any string, the same for both players),
   `upload` `YES` for exactly one player (the owner is the natural choice) and
   `NO` for the other.
3. `CMD_SEND_SYNC_NOTICE`: NOERR. Push `CMD_WATCH_SYNC_NOTICE` `{result:"NOERR",
   data}` to each other player named in `pid_list`, carrying the sender's `data`.
   Optional; without it each client loses 10 s.
4. `CMD_START_SEND_GAME_SEQUENCE_DATA` (from the `upload=YES` player): NOERR.
5. `CMD_GET_SERVER_ENV`: NOERR. Fields are optional and absent ones read as 0
   or empty, which leaves `is_revision_check` unset; whether that skips the
   revision check in step 7 was not traced.
6. HTTP `GET_TURN_SERVER_LIST`: a MessagePack NOERR reply with a
   `turn_server_list` if TURN is to work; its failure does not stop the session.
7. The peers connect to each other over NTL. Nothing to send from the gate
   beyond the addresses already in the pairing push.
8. `CMD_SET_GAMERELAY_CHECK_RES`: NOERR. When both players have reported, push
   `CMD_WATCH_GAMERELAY_CHECK_RES` `{msgid, rqid:0, result:"NOERR",
   error_code:"NOERR"}` to both if both reported `NOERR`; otherwise push the same
   non-`NOERR` value (for example `ER_MATCHING_RETRY`) to both, which makes both
   retry. Within 30 s of each client's reply. `ER_SERVER_GONE` makes them give up
   instead of retrying.
9. `CMD_SEND_MATCHING_RESULT`: NOERR.
10. From the owner, `CMD_SET_GAMEMEMBER` and `CMD_SET_GAMEMEMBERENV`: NOERR.
11. On the failure and retry paths, `CMD_LEAVE_ROOM` and `CMD_CANCEL_MATCHING`:
    NOERR, or the refusal becomes its own dialog.

### What a phantom opponent can and cannot reach

With a phantom (a pid in the pairing push that has no client), fixing step 1
lets a single client reach `TaskMatchSession`: `CMD_GET_MATCHID`,
`CMD_SEND_SYNC_NOTICE` (the server can push the phantom's
`CMD_WATCH_SYNC_NOTICE` itself, or let the 10 s wait lapse),
`CMD_START_SEND_GAME_SEQUENCE_DATA`, `CMD_GET_SERVER_ENV`, the
`GET_TURN_SERVER_LIST` fetch, and the start of the NTL session. It cannot get a
peer link: the phantom's addresses are empty and nothing answers on the NTL side,
so the backend poll fails (after one 15 s retry, and however long the NTL layer
itself takes to give up), the session ends with a result that maps to code 10,
and the client reports `ER_MATCHING_RETRY` again, this time from
`TaskMatchSession`, and its `CMD_SEND_MATCHING_RESULT` will name the session's
failure site.

The verdict path is still reachable. The push's OnReceive writes the code
whenever the push is handled, whatever state the task is in, and state `0x10`
reads the code only after the `CMD_SEND_MATCHING_RESULT` round trip. A client
that reported failure does not wait in state `0xe`, but a verdict pushed in the
same write as the `CMD_SET_GAMERELAY_CHECK_RES` reply is handled before state
`0x10` reads the code and overrides it (INFERRED: that round trip takes at least
one more tick than the push's delivery). A non-`NOERR` verdict then drives the
retry (`CMD_LEAVE_ROOM`, `PrepareNtl`, a new `CMD_START_MATCHING`). A `NOERR`
verdict sends even a client with no peer link on to state `0x11`: as owner it
sends `CMD_SET_GAMEMEMBER` and `CMD_SET_GAMEMEMBERENV`, and `ActSubDataSync`
(`0x14111fcf0`) then needs the multiplay object (`0x141004670`), which the
failed session has torn down, so it should fail there (INFERRED). A verdict that
arrives after state `0x10` has read the code changes nothing. `TaskSyncManager`,
the match itself and kickoff need a real second client, or a phantom that
actually speaks NTL.

The same override is a hazard for a real pair: a verdict pushed to one client
before the other has reported would, with the timing above, decide that client's
outcome from a report it never made. The server must wait for both reports.

### What the phantom run showed (OBSERVED, 2026-09-26)

With `phantom_opponent` on and `/gamerelay` answered, one real client ran the
whole chain above in order, repeatedly:

    CMD_WATCH_MATCHING (FINISH)          pushed
    CMD_GET_MATCHID                      match_id, upload=YES
    CMD_SEND_SYNC_NOTICE  -> CMD_WATCH_SYNC_NOTICE (phantom's, pushed)
    CMD_START_SEND_GAME_SEQUENCE_DATA
    CMD_GET_SERVER_ENV
    POST /gamerelay, POST /ntl/turn/serverlist
    CMD_SEND_SYSTEM_NOTICE               data="START:pid=<own>;time=<unix>;"
    CMD_SET_GAMERELAY_CHECK_RES          error_code=ER_MATCHING_RETRY, failed_reason=2
    CMD_WATCH_GAMERELAY_CHECK_RES        NOERR (pushed with the reply)
    CMD_SEND_MATCHING_RESULT             error_code=MXNV_0013
    CMD_SET_GAMEMEMBER, CMD_SET_GAMEMEMBERENV (envlist=[], list_num=2)
    CMD_SEND_ABNORMALEND                 error_code=EYRH1530_0x20000000, reason=DEGRADE_SC

So the inference in the previous section holds: the forced `NOERR` verdict
overrides the client's own failed report and takes it to state `0x11`, and it
gives up right after, at line 1530 of `OnlineModeTaskQuickMatching.cpp`, because
there is no peer. The client then searches again on its own.

`CMD_SEND_SYSTEM_NOTICE` is new here. It has the sync notice's shape (the
binary's field table) and its own watch, `CMD_WATCH_SYSTEM_NOTICE`. A refusal
did not stop the client, so what the peer does with the `START` notice is not
established. The server now acknowledges it and relays it to the players it
names, the same way as the sync notice.

The `pid_list` in `CMD_SEND_SYNC_NOTICE` grew by one copy of the opponent per
attempt (15 copies of 900 on the fifteenth). The client does not clear its
member list between attempts. Delivery is unaffected, because the World
delivers once per named player.

### Two retail clients, end to end (OBSERVED, 2026-09-26)

With the World pairing them and each member carrying its player's reported
addresses, two clients ran the whole sequence:

    CMD_WATCH_MATCHING (FINISH) to both
    CMD_GET_MATCHID, CMD_SEND_SYNC_NOTICE -> CMD_WATCH_SYNC_NOTICE (each other's)
    CMD_START_SEND_GAME_SEQUENCE_DATA (owner), CMD_GET_SERVER_ENV, TURN list
    CMD_SEND_SYSTEM_NOTICE "START:..." then "END:..." -> CMD_WATCH_SYSTEM_NOTICE
    CMD_SET_GAMERELAY_CHECK_RES error_code NOERR from both
    CMD_WATCH_GAMERELAY_CHECK_RES NOERR to both, once both had reported
    CMD_SEND_MATCHING_RESULT error_code ""
    CMD_SET_GAMEMEMBER, CMD_SET_GAMEMEMBERENV, CMD_CHANGE_GAMEPHASE DATASYNC
    CMD_GET_PLAYER_PARAMETERLIST (player_list empty, is_equalization NO)
    CMD_SET_GAMETEAM, CMD_GET_MATCHID, phases TEAMSELECT, MATCHMENU
    pre-match screen, both countdowns in step
    phase GAMELOAD, CMD_SEND_MATCH_TEAM_INFO, phases ENTRY, 1ST, 1ST_15MIN

The peer addresses are what the relay check needed. `CMD_SEND_IPANDPORT_NTL`
carries `host_addr`, `reflexive_addr` and `relayed_addr` as MessagePack maps
serialized into `str` values (`0xda`), each `{address_family, sa_data}` with
`sa_data` base64 of fourteen bytes: port big-endian, two zero bytes, the IPv4
address, zeros. Sent back to the opponent unchanged inside the member record,
they were enough; with empty ones both clients reported `ER_MATCHING_RETRY`
with `failed_reason=2` and `CMD_SEND_MATCHING_RESULT` carried `MXNV_0013`.

A match in which neither player touches the pad is ended by the client:
`CMD_SEND_ABNORMALEND reason="NO_OPERATION"` (`VIXT2255_0x1a000000`), the dialog
"This match will be called off, as you stopped playing for some time", then
`CMD_REQ_GAMEADDPOINT`, `CMD_SEND_STATS_DATA` and `CMD_SEND_GAME_RESULT`.

With input on both pads the same pairing played the whole match: phases
`1ST`, `1ST_15MIN`, `1ST_30MIN`, `BREAK1`, `2ND`, `2ND_15MIN`, `2ND_30MIN`,
`CMD_SET_GAMEPLAYER_PLAYTIME` from both, and `END`, with the full-time screen
at 90:00 (OBSERVED). After `END`: one `CMD_SEND_ABNORMALEND
reason="DISCONN_P2P"` (`GNCX_0003`), `CMD_SEND_STATS_DATA` and
`CMD_SEND_GAME_RESULT` (`abnormalend_reason="NOERR"`, the score, both team
ids), and `CMD_REQ_GAMEADDPOINT`. One client then waited on a spinner. The
push that answers `CMD_REQ_GAMEADDPOINT`, `CMD_WATCH_GAMEADDPOINT`, is not
sent yet and is the next thing to read out of the client.

## After full time: the result and the rating push

What happened (OBSERVED on the wire, capture `c7.jsonl`, decoded with
`decode-capture`): both clients sent `CMD_CHANGE_GAMEPHASE phase="END"` within
15 ms. About 36 s later, 39734314 (the non-owner) sent `CMD_SEND_ABNORMALEND
reason="DISCONN_P2P" error_code="GNCX_0003_0x20000000"`. 58 ms after that,
141458799 (the owner) sent `CMD_SEND_STATS_DATA`, then a 7.6 KB request in
frames `0x0070`/`0x0071`/`0x0072`, then `CMD_SEND_GAME_RESULT`. 39734314 sent
`CMD_REQ_GAMEADDPOINT` 10.2 s after its `CMD_SEND_ABNORMALEND`. The server never
pushed `CMD_WATCH_GAMEADDPOINT`, and it answered the multi-frame request with
`{result:"ERR_REFUSED"}` without `msgid` or `rqid`.

Everything below is read from the client (OBSERVED) unless marked INFERRED.
Decompiles: `task-watch-game.c`, `watch-gameaddpoint-onreceive.c`,
`watch-gameaddpoint-decoder.c` and `.txt`, `online-match-end.c`,
`send-game-sequence.c` in the PES 2021 decompile.

### Two tasks run after END, and only one of them waits for the push

1. **`onlinemode::TaskWatchGame`** (vtable `0x14286f440`, update `0x1411253e0`,
   `OnlineModeTaskWatchGame.cpp`). TaskQuickMatching state `0x11` creates it
   right after the NOERR relay verdict (`0x141122fea` -> `0x14103c400` ->
   `TaskWatchGameManager` `0x14103bff0`). Its state 0 creates two watches,
   `CMD_WATCH_GAMEADDPOINT` and `CMD_WATCH_CHECK_ALIVE_PLAYER`. They stay
   registered for the whole match.
2. **`process::OnlineMatchEnd`** (the "Online/Match/ProcEnd" process, update
   `0x141386a20`). It runs when the player leaves the full-time screen, or when
   TaskWatchGame forces it (below). **Its state 1 destroys TaskWatchGameManager**
   (`0x14103c380` deletes the object at `0x14370c398`), and with it both
   watches. It then sends `CMD_SEND_STATS_DATA` (state 3) and
   `CMD_SEND_GAME_RESULT` (state 8), and later `CMD_LEAVE_ROOM` (state `0x10`).
   It never waits for the push. It only reads whether the push had already
   arrived.

So a `CMD_WATCH_GAMEADDPOINT` that arrives after the player has left the
full-time screen is discarded, because no watch is registered any more (see
"Delivery" above). **The push has to arrive between END and the moment each
player leaves the full-time screen.** The server cannot wait for
`CMD_SEND_GAME_RESULT`, because that command is sent only after the watch is
gone.

### The game-end object and TaskWatchGame's wait (OBSERVED, 0x1411253e0)

TaskWatchGame reads a game-end object `G = (0x140ff3ec0())+0x40`. Its reset
(`0x141056340`) clears it at the start of each match.

| field | meaning | written by |
|---|---|---|
| `G+0x9` | skip the wait | `0x1404e6180` |
| `G+0xa` | ProcEnd already requested | TaskWatchGame state 2, `0x14106d780`, `0x141126d60` |
| `G+0xc` | an abnormal-end reason is recorded | `0x1410fa9a0` (building `CMD_SEND_ABNORMALEND`), `0x14106d780` |
| `G+0xd` | the `CMD_SEND_ABNORMALEND` request finished | `CommandObjectCmdSendAbnormalend` slots 9/10, `0x1410fa980` |
| `G+0x10` | abnormal-end reason, reset to 25 `NOERR` | the same two writers as `G+0xc` |
| `G+0x18` | `CMD_WATCH_GAMEADDPOINT` received | OnReceive, `0x1410564b0` |
| `G+0x20..` | the push's contents | OnReceive, `0x1410564a0` |

`G+0x10` uses the abnormal-end reason table (getter `0x141b9f510`): 0 `CHEAT`,
1 `INJURY`, 2 `GIVEUP`, ..., 23 `DISCONN_P2P`, 24 `DEGRADE_P2P`, 25 `NOERR`.

State 1 runs every tick, in this order:

1. If `0x141157300()` and `G+0xc` is not set: fail at line `0x88`, then state 2.
2. The gameaddpoint watch took its error exit (a non-`NOERR` push): line `0x90`,
   then state 2. The check-alive watch did: line `0x98`, then state 2.
3. **Push received** (`G+0x18`): tell the multiplay layer the game is over
   (`0x1410067f0(mp, 0)`). If `gameend_reason` is `NORMAL_END` or `INJURY`
   **and** `G+0x10` is `NOERR` or `INJURY`, the task ends quietly (state 3).
   Otherwise it logs line `0xab` or `0xba` and goes to state 2.
4. **Push not received:** it keeps waiting, with no timer, unless all of these
   hold: `G+0xa` clear, `G+0xc` set, `G+0x10` not `INJURY`, `G+0xd` set. So the
   timer only runs **after the client itself has sent `CMD_SEND_ABNORMALEND` and
   had it answered.** Then, if `G+0x9` is set, it goes straight to state 2.
   Otherwise, at the first such tick it stamps `t0`. At `t0 + 10 000 ms` it sends
   `CMD_REQ_GAMEADDPOINT` once. The command object is not kept (the return of
   `0x140ffb200` is discarded), so the reply is never read. At
   `t0 + 20 000 ms` it goes to state 2.

State 2 sets `G+0xa`, posts the scene transition "Online/Match/ProcEnd" (event
type 6), drops both watches and ends. This is how a client that is still on the
full-time screen is forced into OnlineMatchEnd.

The observed 10.2 s between 39734314's `CMD_SEND_ABNORMALEND` and its
`CMD_REQ_GAMEADDPOINT` is this timer (OBSERVED on the wire, matches the code).
The phantom run's `NO_OPERATION` -> `CMD_REQ_GAMEADDPOINT` -> STATS -> GAME_RESULT
sequence is the same path to its end: 20 s, ProcEnd, OnlineMatchEnd.

**`CMD_REQ_GAMEADDPOINT` asks for the push, and nothing waits for its reply.**
The only thing that waits for the push is the 20 s window above, and on
timeout the client moves on by itself. A normal full time (no abnormal end)
never starts the timer and never sends `CMD_REQ_GAMEADDPOINT`. That explains
why 141458799 never sent one.

### What the push changes (OBSERVED)

- **It suppresses abnormal-end reporting.** `0x141005f40` queues an
  `AbnormalEnd` whose error code is `code | 0x20000000`, the shape of
  `GNCX_0003_0x20000000`. It returns without queueing when `G+0x18` or `G+0xc`
  is set. `0x14106d780` (which posts "Match/MatchEnd") has the same guard. So the
  `DISCONN_P2P` report would not have been sent if the push had already
  arrived. It came 58 ms before the owner's `CMD_SEND_STATS_DATA`, which fits
  the owner leaving the full-time screen: OnlineMatchEnd state 0 calls the
  multiplay shutdown path (`0x1410067f0(mp, 0)`, `0x141003f40`, `0x1410072e0`).
  INFERRED: that this is what the peer saw as `DISCONN_P2P`, and that the report
  went through `0x141005f40`. Its error-code shape matches, but the caller was
  not traced.
- **It decides the end-of-match dialog.** OnlineMatchEnd state 5 shows no
  dialog when the push arrived with `NORMAL_END` (`0x141386880`). Otherwise
  `0x141385fd0` picks a code. With the push, the code comes from
  `gameend_reason`: `DISCONN`, `SLOWDOWN`, `BUFFER_OVER`, `DEGRADE_SC` and
  `DISCONN_SC` get `0x1fa00de`/`0x4640086`/`0x4640088`, `OWNGOAL` `0x1fe0010/11`,
  `INJURY` `0x1fe0012/13`, `GIVEUP`/`EXIT` `0x2030040`/`0x4640086`, and so on.
  An unknown value gets `0x20f0057`. Without the push but with `G+0xc` set, the
  code comes from `G+0x10`. `DISCONN_P2P` gets `0x1fa00df`, the default is
  `0x20f0057`, and `NOERR` falls into that default. State 9 then waits for the
  dialog to be dismissed (event `0x1080005`).
- **It ends TaskWatchGame cleanly** (state 3, no forced transition) when it
  carries `NORMAL_END`.
- `winner_side` feeds a win/draw tally (`0x141105660` -> `0x141045ab0`), active
  only in modes whose per-mode record is enabled. The own record's `side` and
  the per-player values feed local bookkeeping (`0x141387420`, `0x1413876f0`).
  Rating screens (`OnlineMatchRatingPre` `0x141381250`) run only for mode
  categories 13, 19, 28 and 29. Quick match is mode `0x19`, category 14
  (`0x1414a4f10`, table `0x14350aa70`), so a quick match shows no rating screen
  (the category mapping is OBSERVED; which named modes those categories are is
  INFERRED).

### The decoder (OBSERVED, 0x141d87c40)

The field table, types and enum tables are in `watch-gameaddpoint-decoder.txt`.
The points that matter for the encoder:

- `result` must be `NOERR`. Anything else kills the watch, and TaskWatchGame
  fails at line `0x90`.
- `player_count` is required. OnReceive processes
  `min(player_count, len(player_list), 22)` records.
- `player_list` is an array whose elements are `bin` values, each holding a
  serialised map. `pes_pname`, and `psn_user_id` inside it, are nested the same
  way. This is the same rule as `CMD_WATCH_MATCHING`'s `member`: the decoder
  does not test the type before re-parsing, so an inline map is misread.
- Nesting: top level `{msgid, rqid, result, player_count, player_list,
  winner_side, gameend_reason, is_pk}`. Each player record: `{pid, pes_pname{name,
  xuid_one, psn_user_id{account_id, online_id, is_valid_cache}, is_deleted},
  rating_type, rating, oldrating, rating_boost_type, rating_boost_rate,
  rating_compe, team_id, side, contWin_num, skill_rank, is_rankup_skill_rank,
  is_first_skillrank}`.
- Integers: `pid`, `team_id`, `rating_boost_rate` and `account_id` must be
  non-negative. `rating`, `oldrating`, `rating_compe`, `contWin_num` and
  `player_count` accept negative msgpack ints. Nil values are skipped.
- `gameend_reason` must be exactly `NORMAL_END` for a clean end. An unknown
  string becomes index 28, which every consumer treats as abnormal. `winner_side`
  is `""`, `WINNER_HOME` or `WINNER_AWAY`. Anything else reads as `""`, which is
  counted as a draw.

### CMD_SEND_GAME_RESULT, CMD_SEND_STATS_DATA and CMD_SEND_GAME_SEQUENCE_DATA replies (OBSERVED)

- OnlineMatchEnd state 4 waits for `CMD_SEND_STATS_DATA` to finish, then moves
  on whatever the result. State 10 waits for `CMD_SEND_GAME_RESULT` through
  `0x141397120` (0 pending, 1 done, -1 done with error) and moves on either way.
  No field of either reply is read beyond the standard `NOERR` check. A bare
  `{msgid, rqid, result:"NOERR"}` is enough for both.
- The multi-frame request is **`CMD_SEND_GAME_SEQUENCE_DATA`** (OBSERVED on the
  wire, rqid 1090, from the `upload=YES` owner). Its first frame `0x0070` starts
  with a big-endian 4-byte total (7662), a 4-byte length for this frame (1011),
  a 4-byte uncompressed size (118 255) and a flag byte `01`, then zlib data.
  Each `0x0071` frame, and the final `0x0072`, starts with its own 4-byte length
  (1020 each for `0x0071`) and carries the next part of the zlib stream. Each
  frame is Blowfish-encrypted on its own. Concatenated and inflated, the body is
  the MessagePack map `{msgid:"CMD_SEND_GAME_SEQUENCE_DATA", rqid, svrtype,
  client, pid, match_id, game_seq_data:[{type, fromId, channelId,
  sequenceNumber, data (base64), data_len}, ...]}`. The client sent one during
  the session setup, before `CMD_SET_GAMERELAY_CHECK_RES` (rqid 1030, frames
  `0x0070` + `0x0072`), and one after full time. This offline decode inflates to
  the end of the stream, but the zlib Adler-32 does not verify and the last
  keys come out garbled (`data_len`, `game_seq_data_num`), so one detail of the
  frame split or of the per-frame decryption is still off. Settle it against the
  implementation before relying on the body.
- The server's `{result:"ERR_REFUSED"}` without `msgid` or `rqid` cannot be
  matched to the request, so the admission check drops it (see "Delivery"). The
  request stays in flight until the client's own request timeout. Its task,
  `SendGameSeqTask` (`0x1411e04b0`), waits for it and nothing else reads it. It
  is not what holds OnlineMatchEnd (INFERRED from the absence of any reference
  from OnlineMatchEnd to it).

### Which wait explains the spinner (INFERRED)

The owner, 141458799, got through OnlineMatchEnd state 8 (GAME_RESULT sent and
answered) and never sent the state-`0x10` `CMD_LEAVE_ROOM` in the 10 s the
capture still covered. For quick match, state `0xd` passes (category 14 is not
16), and `+0x8c` is 0, so `CMD_LEAVE_ROOM` is due. With no push and no abnormal
end of its own, `G+0xc` is 0 on the owner. That means no dialog, so state 9
passes. That leaves **state `0xf`**. It shows the busy indicator
(`0x140e724f0(1)`, the same call the constructor makes; that it is the spinner
is INFERRED) and waits until either the multiplay object exists or
`0x141005360` reports the peer session gone. `0x141005360` forces the session
closed after 20 s, so this state is expected to clear by itself. **The spinner
was not pinned to a state from traffic.** The run that decides it: after the
fixes below, check whether the owner sends `CMD_LEAVE_ROOM`, which is state
`0x10`. If it still does not, the wait is in state `0xf`, and its session object
(`0x141004710` -> `0x1410046d0` -> `0x141005640`) is the next thing to read.

The other client, 39734314, was still on the full-time screen with its
TaskWatchGame running. Per the code it forces ProcEnd 20 s after its
`CMD_SEND_ABNORMALEND` was answered, sends STATS and GAME_RESULT, and shows the
`DISCONN_P2P` dialog (`0x1fa00df`). The capture ends before that point.

### What the server must send after END, 1v1 quick match

1. **Push `CMD_WATCH_GAMEADDPOINT` to both players as soon as both have sent
   `CMD_CHANGE_GAMEPHASE phase="END"`** (or as soon as one has, if the other's
   connection is gone). It must arrive before either player leaves the
   full-time screen: the first to leave tears down the peer link, and the other
   then reports `DISCONN_P2P` unless it already has the push. Use
   `gameend_reason:"NORMAL_END"`. The scores are not known yet at that point
   (GAME_RESULT comes later), so `winner_side` can only come from what the
   server has already seen. In quick match it only feeds a tally that is off in
   this mode (INFERRED), so `""` (a draw) is acceptable.
2. **Answer `CMD_REQ_GAMEADDPOINT` with `NOERR` and push `CMD_WATCH_GAMEADDPOINT`
   to the requester** (INFERRED purpose: it is the client asking for a push it
   has not had, and it only asks after an abnormal end). If the other player
   has already dropped, the push may carry that player's reason (for example
   `DISCONN_P2P`) instead of `NORMAL_END`. It then produces the matching dialog.
3. Answer `CMD_SEND_STATS_DATA`, `CMD_SEND_GAME_RESULT`, `CMD_SEND_ABNORMALEND`
   and `CMD_LEAVE_ROOM` with `NOERR` (already done except `CMD_LEAVE_ROOM` on this
   path, which was never reached).
4. **Reassemble frames `0x0070`/`0x0071`/`0x0072`, inflate them, and answer
   `CMD_SEND_GAME_SEQUENCE_DATA` with `{msgid, rqid, result:"NOERR"}`.** Any
   refusal must at least carry `msgid` and `rqid`, or the client cannot match
   it.
