# PES 2021 co-op: can a server fill the peer addresses?

Status: how co-op is served today (through the game relay, matches played to
full time) is in `docs/titles.md`. This document is the earlier reading of why
the peer addresses could not be filled.

Read from the PES 2021 image (flat dump, base `0x140000000`, headless Ghidra
12.1.3 plus objdump) as a follow-up to `docs/konami-game-relay.md`, which
showed that the co-op mesh deadlocks because the opponent entries of the relay
record (`R+0x60`) are zero and turn into `"[0.0.0.0]:0"`. Labels: READ is
client code, OBSERVED is a running client, INFERRED is a reading nothing has
checked. Nothing here was run.

## The answer

No. Every code path that creates or copies the co-op group member records
(`0x68` bytes, the source of `R+0x60`) writes zero into the address words
`+0x3c..+0x60`, and nothing the co-op tasks request or receive writes them
later (READ). The co-op tasks never create a command that returns addresses,
and the commands that do (`CMD_WATCH_MATCHING`, `CMD_GET_IPANDPORT_NTL`,
`CMD_REQWATCHL_ROOMPLAYERLIST_NTL`, `CMD_JOIN_ROOM_NTL`,
`CMD_WATCH_PUNCHING_DATA`) are either armed only by other modes or write
somewhere the co-op relay builder never reads (READ). `SetConfig` and the
strategies have no fallback for a zero opponent (READ). So with this client
binary unmodified, no server message can make the co-op mesh pick an active
side. The addresses the server already sends in the co-op pushes are decoded
and then dropped by the client; the only fix found is on the client side
(see "What would work").

## The record and what reads it (READ)

`ctx = *(0x140ff3ec0() + 0x30)`. The own group is `ctx+0x58`, the opponent
group `ctx+0x90`, each with a vector of `0x68`-byte member records at
`group+0x18`.

| member offset | contents |
|---|---|
| `+0x00..+0x2f` | name object (vtable, name string at `+0x8`, pid at `+0x28`, deleted flag at `+0x2c`); built by `0x140ffb5a0`, copied by `0x140ffb710` |
| `+0x30..+0x33` | guest, platform guest, is_follow, and one more flag byte |
| `+0x34`, `+0x38` | side or level int, `coop_manner` |
| `+0x3c..+0x4f` | first address block |
| `+0x50..+0x63` | second address block |
| `+0x64` | `ntl_nat_type`, default 1 |

The relay builder `0x141139660` copies `+0x3c..+0x64` of every member of both
groups whose pid is not the player's own into a `0x30`-byte opponent entry at
`R+0x60` (entry `+0` pid, `+0x4..+0x2b` member `+0x3c..+0x63`, `+0x2c`
member `+0x64`). It compares pids only, so another player's local guest, which
carries that player's pid, also becomes an opponent entry.

`SetConfig` (`0x1411497d0`) in mode 1 formats each opponent from entry
`+0x18..+0x2b`, that is member `+0x50..+0x63`: the port is the byte-swapped
short at member `+0x54` and the host is the int at member `+0x58`
(`0x1411d0ab0`, `0x1411d0990`). Entry `+0x10`/`+0x14` are loaded into locals
and never used.

The quick-match `FOUND` handler (`0x141105840`) shows what the two blocks
are. It copies two 18-byte addresses out of the decoded `member` (stride
`0x380`) from `+0xd8`/`+0xdc`/`+0xe4`/`+0xe8` and `+0xf0`/`+0xf4`/`+0xfc`/
`+0x100`, and one int from `+0x120`. With `sa_data` laid out as the project
already sends it (port big-endian, two zero bytes, IPv4 address), the second
block starting at member `+0x50` puts the port at `+0x54` and the address at
`+0x58`, which is exactly what `SetConfig` reads. So the mesh's opponent
address is the second block, most likely `reflexive_addr`, and the first is
`host_addr` (INFERRED from the layout match and the field order of the
`member` record in `corpus/pes2021/reference/command-schema.txt`).

## 1. Every writer of the member records (READ)

The vectors at `ctx+0x70` and `ctx+0xa8` are appended to only through
`0x141039780` (append while the group has fewer than three entries) and the
vector append `0x140d8ef80`. Their callers, found by scanning every `call`
in `.text`:

| writer | caller of | what it does with `+0x3c..+0x64` |
|---|---|---|
| `CMD_WATCH_COOP_GROUP_MATCHING` OnReceive `0x141114150` | `0x141039780` at `0x141114520` | zeroes them and sets `+0x64 = 1` before the converter, then copies the zeroed local into the pushed record |
| `CMD_WATCH_COOP_MATCHING` OnReceive `0x141114960` | `0x140d8ef80` at `0x14111529d` | same: zeroed at `0x141114e2e..0x141114e42`, copied unchanged at `0x14111523d..0x14111525c`; between those two points the only stores into the local record are `+0x30`, `+0x34`, `+0x38` |
| own group from the local player and guests, `0x141039800` | `0x141039780` at `0x1410399e6`, `0x141039b49` | zeroed at `0x14103989a..0x1410398ba` and `0x141039ab8..0x141039ad8` |
| co-op room to group, `0x1413a41c0` | `0x140d8ef80` at `0x1413a46b3` | zeroed at `0x1413a4584..0x1413a4598` |
| `0x140d8d3d0` (a screen's copy) | `0x140d8ef80` | copies **from** `ctx` into the screen's own vectors; not a writer of `ctx` |

The converter `0x14105d420`, called by both pushes, only fills the name string
at `+0x8` and the flag at `+0x2c` (it replaces a deleted user's name). It
touches nothing from `+0x30` on.

Both pushes have the address fields: the member record they decode is the
quick-match `member` plus four co-op fields (stride `0x3e8`), and the handler
reads pid, name and `is_owner` at the same offsets as the quick-match handler
(`+0x28`, `+0x30`, `+0x8`). They read `side`, `guest_kind`, `is_follow`,
`coop_level` and `coop_manner` from it, and never read the addresses.

In-place writes were looked for in two ways, both empty for this record:

- the 96 functions that divide by `0x68` (the constant `0x4ec4ec4ec4ec4ec5`),
  for 32-bit stores at displacements `+0x3c..+0x60` through any register but
  `rsp`/`rbp`. The one hit, `0x14113a780`, writes a `0x58`-byte static table.
- the co-op functions among the 2 539 callers of `0x140ff3ec0`. Every hit was
  a `ctx` field (`ctx+0x5c`, the matching status words), not a member record.

The relay entries themselves (`R+0x60`) are appended only through
`0x141123640`/`0x141123710`, whose callers are the co-op builder
`0x141139660`, the quick-match builder `0x14111f500` (`TaskQuickMatching`),
and `TaskLobbyConnectMatchSession*` (`0x1421b00b0`, `0x1421b0aa0`). Nothing
on the co-op path rewrites them after `0x141139660` runs.

## 2. Commands that return addresses, and who issues them (READ)

Commands are created by name: `0x140ffb200(owner, &name, &arg)` for game
commands and `0x141172ff0(owner, &name, arg)` for `onlinesystem` ones, each
backed by a registry of `CommandObject*` classes (`CreateObject` entries near
`0x1434e1000`). A command can be created only where its name appears as a
literal, or by a data-driven process that names it. The command-name literals
in each co-op task's code:

| task | command and task names it creates |
|---|---|
| `TaskCoopMatchingManager` (`0x14107d000..0x14107e600`) | `CmdGetMyclubConfirmCoopSquad`, `TaskSyncTeamData`, `TaskCoopGroupMatching`, `TaskCoopMatchdaySPElectedPlayer`, `TaskCoopMatching`, `TaskCoopMyClubElectedSquadPlayer`, `TaskCoopSession`, `TaskCoopStartGame`, `TaskCoopVSComOpponent` |
| `TaskCoopGroupMatching` | `CmdStartCoopGroupMatching`, `CmdWatchCoopGroupMatching`, `CmdCancelCoopGroupMatching` |
| `TaskCoopMatching` | `CmdStartCoopMatching`, `CmdWatchCoopMatching`, `CmdCancelCoopMatching` |
| `TaskCoopSession` (`0x1411384f0..0x141139fc0`) | `CmdGetGamerelayForMatching`, `CmdWatchGamerelayCheckRes`, `TaskMatchSession`, `CmdSetGamerelayCheckRes`, `CmdSendMatchingResult`, `CmdLeaveRoom` |
| `TaskMatchSession` | `CmdGetMatchid`, `CmdStartSendGameSequenceData`, `CmdGetServerEnv`, `CmdGetTurnServerList`, `CmdSendSyncNotice` |
| `TaskCoopStartGame` | `CmdSetGameteam`, `CmdGetMatchid`, `CmdGetCoopMatchData`, `CmdSetGamemember`, `CmdSetGamememberenv`, `TaskSyncManager` |

None of them returns an address. The address-carrying commands and their
only creators:

| command | created by | its reply or push writes |
|---|---|---|
| `CMD_WATCH_MATCHING` | `TaskQuickMatching` state 1 (`0x1411229c0`, literal at `0x141122b85`). `TaskQuickMatching` is built only by `0x1411231e0` <- `0x1410396c0` <- `OnlineQuickStartSearching` (`0x141374420`) | the quick-match member list at `0x14100f540(*(root+0x18))` through `0x141105840`, not `ctx` |
| `CMD_REQWATCHL_ROOMPLAYERLIST_NTL` | `0x14112d4c0` (literal at `0x14112d557`), called by `OnlineLobbyFreePostJoinRoom` and `OnlineLobbyFreePostCreateJoinRoom` | the lobby room's list |
| `CMD_JOIN_ROOM_NTL` (`...Free`, `...ForLobbyMulti`) | registered under the lobby processes (`Online/Lobby/LobbyCmdJoinRoomNtl`, `CreateObjectMOMLobbyCmdJoinRoomNtl`); no literal in the co-op tasks | the lobby room |
| `CMD_GET_IPANDPORT_NTL` | no code literal anywhere: its name string `0x142829f18` has no reference, and only the registry entry `0x1434e1990` points at the other copy | reply slot `0x1410dfae0` copies 0x14 bytes of the result into `*(*(0x140ff3ec0()+0x20)+0x20) + 0x28..+0x3b` (`0x141050b90`), the object whose `+0x24` the request sent as `pid` (`0x1410dfa30`). Not a group record |
| `CMD_WATCH_PUNCHING_DATA` (`host_addr`, `reflexive_addr`, `ntl_nat_type`) | no creator: its name appears only inside the factory `0x141172ff0` (`0x141173350`), and its second copy at `0x1428a36e8` is unreferenced | OnReceive `0x141217f70` writes a `0x104`-byte block into `(0x14114f390()+0x10)+0x164` and zeroes `+0x268`; not a group record |
| `CMD_SEND_IPANDPORT_NTL` (sends, returns `result` only) | `TaskUtilNtlPrepare` (`0x14114a450`), built by `TaskQuickMatching` state `0x18`, `TaskQualityCheckList`, `OnlineLobbyModeInitFree` and `OnlineQuickStartSearching` | nothing |

So `TaskCoopSession` and the co-op manager never send one of these, and no
reply on the co-op path switches to a path that would. The only reply that
branches `TaskCoopSession` is `CMD_GET_GAMERELAY`'s: `NOERR` builds the
record (`0x141139660`); `ERR_NOTFOUND`, `ERR_GAMERELAY_NOTENOUGH`,
`ERR_DATABASE` and `ERR_RETRY_LIMIT` give failure results and states 8 or `0xd`
(`0x141138d70`).

## 3. Using quick matching or a room instead (READ)

- **Vs-COM co-op.** Manager state 4 creates `TaskCoopVSComOpponent`
  (`0x14107ded0` -> `0x14113e7b0`), whose success goes to state 9,
  `TaskCoopSession`. It never creates `TaskQuickMatching`, so
  `CMD_WATCH_MATCHING` is never armed. A teammate on another client is still
  a zero entry in `R+0x60`.
- **A `CMD_WATCH_MATCHING` push during co-op.** No `CmdWatchMatching` object
  exists then (INFERRED: the push is dropped). If one did, its handler writes
  the quick-match list at `root+0x18`, which `0x141139660` does not read.
- **Co-op rooms.** Room members are `CMD_REQWATCHL_COOP_ROOM_MEMBER` records
  (`0x14107baf0`, no address fields in the schema), and the room becomes a
  group through `0x1413a41c0`, which zeroes the addresses.
  `CMD_REQWATCHL_ROOMPLAYERLIST_NTL` and `CMD_JOIN_ROOM_NTL` belong to the
  free lobby processes only.
- **Config mode 3** (`R+0 == 3`, `SetConfig` compare at `0x141149f1b`) builds
  `MultiplaySessionStrategyObserve` (`0x1412331e0`), a spectator strategy, not
  a way to play.

An aside, not co-op: the quick-match `member` record has `has_guestplayer`,
so two clients each with a local guest through Quick Match would reach a
2-on-2 over the path that carries addresses. Whether Quick Match lets a
second local player in was not read (INFERRED from the field alone).

## 4. No other source in SetConfig or the strategies (READ)

- `SetConfig` mode 1 loops over `R+0x60` (`0x141149c29`, `0x141149c4e`) with
  no zero check and no fallback; the own entry comes from
  `0x14114f390()+0x10` (`0x1411734d0`).
- Every mode-1 strategy hands the same peer strings to the same mesh. Plain
  `P2pFullMesh` start `0x1412322b0`, `...TurnOnly` start `0x141233590` and
  `...WithTurn` start `0x141234e60` all build the session wrapper with
  `0x14124b9c0` on `config+0x160` from the strings at `config+0x188`, and
  `0x141ffde30` orders the members by sorting those strings. `TurnOnly` adds
  the peer to `TurnNetworkIo` (`0x14124fc70`) by the same string. So
  `turn_mode` 1 changes the transport, not the role decision.
- The peer's TURN relayed address (`CMD_WATCH_TURN_ADDRESS_DATA`, `0x1412182b0`)
  goes into the TURN parameter object at `(0x14114f390()+0x78)+0xb8`, used by
  the TURN I/O only.
- `CMD_GET_SERVER_ENV` has a `proto_opt` text field (decoder `0x141e4f4b0`).
  What the client does with it was not read. `turn_mode` (`0x142896818`) and
  `direct_online_turn_mode` (`0x1428967e0`) are named variables read through
  `0x141b39fd0`; even if a server could set them, they choose among the
  strategies above.

## What would work

A client-side patch, since the server already sends the addresses and the
client decodes them. In the `CMD_WATCH_COOP_MATCHING` OnReceive, `r15` is the
decoded member at `0x141114e49` (stride `0x3e8`) and the local record is at
`rbp+0` until it is appended at `0x14111529d`. Copying the decoded
`host_addr` and `reflexive_addr` (member `+0xd8` and `+0xf0`, 0x18 bytes
each, INFERRED from `0x141105840`) into the record's `+0x3c` and `+0x50`,
and the decoded `ntl_nat_type` (`+0x120`, INFERRED) into `+0x64`, before
`0x141115215`, would give `R+0x60` real addresses. `tools/dnshook` is already
loaded into the process and patches code, so it is the place for this. For
the group push, the same fields sit at member `+0xd8`/`+0xf0` of its decoded
list (stride 1000; the handler's pointer `rbx` is member `+0x380`,
so the decoded member is `rbx-0x380` at the converter call `0x141114312`;
appended at `0x141114520`). The role rule in `docs/konami-game-relay.md` still applies:
each client's own string and the other's copy of it must order the same way
on both machines, which holds if the server sends each player the address
that player formats for itself.

## The one debugger run

a gdb session, two clients, a co-op pairing with this server
sending real `host_addr`/`reflexive_addr` in every `CMD_WATCH_COOP_MATCHING`
member. Address breakpoints, auto-continue.

| break at | print | prediction |
|---|---|---|
| `0x141114e49` (per decoded member) | `dword [r15+0x28]`; 0x50 bytes at `r15+0xd8` | the pid; the two addresses the server sent at `+0xd8` and `+0xf0`, `ntl_nat_type` at `+0x120` |
| `0x1411152a2` (record appended) | 0x2c bytes at `rbp+0x3c` | all zero, `+0x64` = 1 |
| `0x141139660` (relay builder entry) | `ctx = *(0x140ff3ec0()+0x30)`; for each record at `*(ctx+0x70)` and `*(ctx+0xa8)` (stride 0x68), `+0x28` and 0x2c bytes at `+0x3c` | all address words zero |
| `0x141105840`, `0x1410dfae0`, `0x141217f70` | hit count | never hit during co-op |

What each outcome proves:

- Addresses present at `r15+0xd8`/`+0xf0` and zero in every record: the
  client drops them, no server change can help, and the patch above has its
  exact source and destination offsets. If the addresses are at different
  offsets, the dump at `r15` gives the right ones.
- A non-zero address word in any record at `0x141139660`: a writer this
  reading missed exists. Rerun with a hardware write watch on that record's
  `+0x54` and `+0x58` set at `0x1411152a2`; the hit names it.
- Any hit on the last row: that command is armed in co-op after all, and its
  creator is the path to follow.
