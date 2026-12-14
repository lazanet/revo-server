# PES 2017 Team Play Lobby: what follows CMD_GET_GAMERELAY

OBSERVED (live client): `CMD_CHECK_STRING`, `CMD_CREATEJOIN_ROOM` (`match_type=MULTI`)
NOERR `room_id=1`, `CMD_GET_GAMERELAY` answered `game_sycom=P2P`, then
`CMD_LEAVE_ROOM error_code=""` and "You were unable to join the Session."

What the client's flow and code establish (static, INFERRED; no server change
shipped, because the deciding value was not read):

- Flow nodes (`dt16_win.cpk`, `Online/MOMLobby/`): `MOMLobbyCmdGetGamerelay`
  proceed -> `MOMLobbyProcessConnectMatchRelay`. That process has three exits:
  `proceed` -> `MOMLobbyCmdSetGameEnv`; `return` -> `MOMLobbyCmdGetGamerelayError`
  (which retries `CmdGetGamerelay`); `0_cliant_safe_error` ->
  `MOMLobbyPrcLeaveRoomErrorCreateDlg` (LeaveRoom, then the create-room error
  dialog). The observed LEAVE_ROOM with no retry and no SET_GAMEENV matches the
  third exit. The numbering of exits (0 return, 1 proceed, 2 safe error) is
  inferred from the Free lobby's post-create process, where success returns 1.
- The process is `OnlineLobbyMultiConnectGamerelay`, step function `0x3783b77`.
  State 0 builds a `TaskConnectMatchSession` (`0x3566f03`, update `0x356732f`)
  when the room's sycom field `[room+0x5c]` is 0 or 1. State 1 waits for it.
  Result 2 (state 4) is taken when the task finished with its second flag
  (`[task+0x55]`) set and the first (`[task+0x54]`) clear, or after more than
  ten attempts (`[room+0x110]`).
- The task creates a sub-task by name (`0x355f277`, name at `0x20d3334`), waits
  for it, and after the sub-task is gone succeeds only if
  `[0x2628330]->+0x234` is non-null and `0x3576b0a()` is true; otherwise both
  flags are set (0x0101). Sub-task flag `[sub+0x4d]` set gives `[task+0x55]=1`
  with `[task+0x54]=0`.
- Team Play also uses the plain member-list command object (`0x3518d2e`), so the
  list-merge finding in `pes2017-friendly-room-entry.md` (fifth reading) applies
  to it too; the member list is now sent as `ADD`.

## Sixth reading: the sub-task, and what the Team Play process connects to (static)

Decompiled this session (`0x3576b0a`, `0x355f277`, `0x3566f03`, `0x356732f`,
`0x355fbd0`, `0x355f3f4`, `0x352066d`, `0x3783b77`; Ghidra project `p17r`).

OBSERVED in the code:

- The sub-task is **`TaskMatchSession`**, the Quick Match task. `0x355f277`
  builds it by the name at `0x20d3334`, which is the string `TaskMatchSession`
  (vtable `0x20ccf9c`, update `0x355fbd0`). `TaskConnectMatchSession` is only
  its parent. `0x3576b0a` is `[obj] != 0 && backend_state(obj) == 4`
  (`0x35d98f1`), the same "multiplay session connected" test Quick Match uses.
  `[0x2628330]` is the `OnlineModeMultiPlay` object and `0x3488c24` returns it.
- The lobby handler for `CMD_GET_GAMERELAY` (`0x352066d`, command object
  `CmdGetGamerelay`, not the `ForMatching` one) takes **`gamerelay_index`,
  `ip_addr`, `port`, `sg_identifier`** from the reply and stores them in the
  room object (`0x35205cb`: `[room+0x1c]` index, `[room+0x20]` ip string,
  `[room+0x3c]` port, `[room+0x40]` sg_identifier). Unlike the Quick Match
  handler it does not test `game_sycom == SC` first, and the room's sycom
  (`[room+0x5c]`) only decides whether the connect task is built (0 and 1 build
  it, anything else skips straight to success, step 0x3783b77 state 2).
- `TaskConnectMatchSession` (ctor `0x3566f03`) is given the room's ip string and
  port. Its state 1 (`0x3567068`) takes the session struct
  `[[0x26269a0]+0x30]`, resets it (`0x34dbcd2`), writes **mode = 2**
  (`[struct] = 2`; Quick Match leaves mode 1 with a peer list), builds the text
  `ip:port` from `[task+0x58]` and `[task+0x5c]` and stores it at
  `[struct+0x10]`, then creates `TaskMatchSession`.
- `TaskMatchSession` state 0 calls `0x355f3f4`. In mode 2 it takes
  `[struct+0x10]`, finds `:`, and adds one peer from the text before it (host)
  and after it (port) (`0x35f158e`); in mode 1 it adds one peer per member of the
  pairing list. It sets `[task+0x60]` to 1 for mode 1 and 0 for mode 2. Next
  state is 3 (create the multiplay session) when `[task+0x60]` is set, state 1
  when it is clear: Team Play is the **client-server** shape, the
  `CS`/`CS_*` sections of `proto_opt`, and the connect target is the relay
  address from `CMD_GET_GAMERELAY`.
- `TaskMatchSession` has two failure flavours. State `0xb` sets `[+0x4c]` and
  `[+0x4d]` (word `0x101`), state `0xc` sets only `[+0x4d]`. The parent
  (`0x356732f` state 2) maps `[+0x4c]` set to state 4 (both parent flags, the
  retry exit) and `[+0x4d]` alone to state 5 (`[task+0x55]=1`, the safe error).
  The observed "unable to join" with no retry is therefore a **hard failure,
  state `0xc`**, not a connect that was tried and lost (that is `0xb`, reached
  from state 8 only after two attempts in mode 2).
- State `0xc` is entered from exactly these places in `0x355fbd0`:
  1. the check run on **every** update before the switch (`0x355fbfc` to
     `0x355fc1a`): NTL manager `[0x2636ae8]` is null, or `0x3572f7c(2)` is false
     (`[mgr+0x50]` exists, its `[+0x48] == 1` and the `0x30`-byte entry 2 at
     `[[+0x58]+0x58+2*0x30]` has its flag set), and `[+0x4d]` is clear;
  2. state 0 when `0x355f3f4` returns zero in `al` (`0x355fc58`, jump to
     `0x355fc7f`); that function returns `-1` in `eax` on a missing `:`, and
     `al` is otherwise whatever its last call left, so this is not a clean bool;
  3. state 6 when `0x355f101` (session config, `0x3581081`) returns false;
  4. state 7 when the connection-info holder is null (`0x355fdff`, `0x355fe48`);
  5. state 9 when `0x355f021` returns false.

INFERRED, and the reason nothing was shipped then (the seventh reading below
answers it): this server's reply has no
`gamerelay` record, so the client's CS target is the text `:0` (empty host, port
0). That cannot be a working connect target, and it is the one input the Team
Play path reads that Quick Match does not (Quick Match reads it only for `SC`).
But the code does not say which of the five sites above raised the hard failure,
and what a correct `ip_addr:port` would be is not established: it is the address
of a host that speaks Konami's multiplay protocol to up to 22 clients, which
this project has no implementation or capture of. Sending an address of this
server without knowing what the client then does would be a guess. The member
lists share the Friendly lobby's code (`0x3518d2e` command object, the shared
merge), already `ADD`, and the room list's `limitTime` is already `MIDDLE`, so
there is nothing further to carry over to MULTI rooms.

### The next measurement, one traced run, addresses only

Use a gdb session (comma between the format string and arguments,
breakpoints on addresses). Reach Team Play, create the room, stop at the error.
`$esi` is the `TaskMatchSession` object in all `0x355fbd0` sites below.

| Address | Print |
|---|---|
| `0x3566f03` (entry) | the C string at `[esp+8]` and the int `[esp+0xc]`: the ip text and port the room holds (zero-length text and 0 means the reply carried no relay) |
| `0x3567246` | `eax`: the sub-task pointer (0 means creation failed and the parent goes to state 5 here) |
| `0x355fc01` | `eax`: NTL manager `[0x2636ae8]` |
| `0x355fc10` | `al`: `0x3572f7c(2)` result; and `[$edi+0x50]`, `[[$edi+0x50]+0x48]` |
| `0x355fc1a` | `[$esi+0x48]` (the state being overridden): site 1 above |
| `0x355fc58` | `al`, `eax`: `0x355f3f4` result; and the string at `[[[0x26269a0]+0x30]+0x10]` (the `ip:port` text, 16-byte SSO or heap pointer) |
| `0x355fc7f` | marks site 2 |
| `0x355fdb9` | `al`: `0x355f101` result (site 3) |
| `0x355fdff`, `0x355fe48` | mark site 4 |
| `0x355ffa8` | `[$esi+0x48]`, the `[+0x4c]` word: the state 0xc handler; the last site hit before it is the cause |
| `0x3567029` | `[$esi+0x50]` is the finished sub-task; print its `+0x4c` and `+0x4d` bytes (parent state 2) |

Outcomes: if `0x3566f03` shows an empty ip and `0x355fc1a` or `0x355fc7f` fires,
the relay record is the missing input and the next step is to find what the
client speaks to that address. If `0x355fc1a` fires with `[0x2636ae8] != 0` and
`0x3572f7c(2)` false, the cause is the NTL manager's readiness (no
`PrepareNtl`/`CMD_SEND_IPANDPORT_NTL` before the lobby), independent of the
relay reply. Site 3 or 4 points at the session config or connection info.

## Seventh reading: the relay the session connects to, and what is built

READ 2026-10-02 (addresses in `docs/konami-game-relay.md`, section "PES
2017"). The host Team Play connects to speaks Konami's client-server game
link, the one this server already terminates for PES 2021
(`crates/pes-server/src/game_relay/`): the same `kps` libraries, every
layer reading the same, with one constant of its own, the CS link key
(builder `0x35af18e`, mode 0, which Team Play's mode-2 session passes). The
"which address" question of the sixth reading is therefore answered: the
`ip_addr:port` of a relay port of this server.

The reply (READ, decoder `0x3f9d20e`, lobby handler `0x352066d` ->
`0x35205cb`): top-level `game_sycom` and a `gamerelay` record, one
MessagePack map carried as a binary value, with `gamerelay_index` (number,
to `[room+0x1c]`), `ip_addr` (text, `[room+0x20]`), `port` (number,
`[room+0x3c]`) and `sg_identifier` (text, `[room+0x40]`); `grid` is decoded
and not stored by this handler.

Built:

- `CMD_GET_GAMERELAY` from a PES 2017 player in a lobby room
  (`pes2021_rooms::lobby_room_of_player`) is answered `game_sycom` `SC` and
  `gamerelay` `{gamerelay_index: 1, ip_addr, port, grid: 1}` when
  `[game_relay]` is on (`pes2021_menu::TeamPlayRelay`). INFERRED that only
  Team Play sends it from a lobby room: of the flow nodes only
  `Online/MOMLobby/` has `CmdGetGamerelay`, and a quick match's room is not
  a lobby room. Everything else stays `P2P`.
- The port is the room's: match key `1 << 40 | room_id` (CHOSEN, apart from
  PES 2021's match keys), so every member of the room gets the same port
  and is counted among the members the hub waits for.
- The hub opens a link under whichever client's CS key its key exchange
  checksums under, and answers under that key.

Not established, and what the first run must show: whether the room's
member list should wait for the room (the hub sends it once every player
who has asked for the port is connected, so at first to the creator alone,
and again to everyone as members arrive), which match ports PES 2017
opens and in which modes (the hub uses PES 2021's, INFERRED), and what the
room needs on the link after the list before `MOMLobbyCmdSetGameEnv`.

### The two-client live check

Configuration: `[game_relay] enabled = true`, `mode = "terminate"`, `host`
an address the clients' LAN interface reaches, the PES 2017 listener as
now; `RUST_LOG=info,game_relay=debug`. Confirm the build first
(`docker logs pes-gate` shows `game relay on` at start-up).

1. Client A: Online, Team Play Lobby, create a room. Gate log:
   `team play room given its game relay pid=<A> key=<1099511627776 +
   room_id> port=<p>`, then the reply to A has `game_sycom` `SC`.
2. Relay log on port p, the measurement for the key: `key exchange
   answered, new link ... client="PES 2017"`. If instead the 7-byte
   datagrams log `datagram opens under neither the session nor the link
   key`, the key is wrong: trace `0x35af18e` (its `[ebp+0xc]` mode) and
   `0x423bc15` (the key bytes it is given). No datagram at all: trace
   `0x3566f03` (`[esp+8]` ip text, `[esp+0xc]` port) and the TaskMatchSession
   sites of the sixth reading.
3. Then `port open (SYN) ... msp_port=5` and at once (A is the only player
   who has asked for the port) `member list sent list=00c1` to A. A's verdict, read off the screen: the room screen
   with no "You were unable to join the Session", and in the gate log the
   next command after `CMD_GET_GAMERELAY` (`MOMLobbyCmdSetGameEnv`'s
   command, or a `CMD_LEAVE_ROOM`).
4. Client B: Team Play Lobby, join A's room. Gate log: the same port for B;
   relay: B's link node 2 (`client="PES 2017"`), lists `00c182` to A and
   `00c281` to B, then the ports each opens (`port open (SYN)`) and the
   first data on them. B's verdict off the screen, as for A.

### One client, run 2026-10-06 (OBSERVED)

Steps 1 to 3 held as written: the room was given port 41000, the key
exchange answered under PES 2017's key (`client="PES 2017"`), port 5 opened
and `member list sent ... list=00c1` was acknowledged, then ports 14 and 15
opened and the next command was `CMD_SET_GAMEENV`. The room screen stayed
up with no error for over a minute, and leaving closed ports 15 and 5 and
the link with FIN before `CMD_LEAVE_ROOM`. Step 4 needs a second client.

### Two clients, run 2026-10-06 (OBSERVED)

Two retail clients, the gate's game relay on. Step 4 held as written: B's room entry
gave B the same port 41000, the relay answered B's key exchange
(`node=2`, `client="PES 2017"`), sent `list=00c182` to A and `list=00c281`
to B, both acknowledged, and B opened ports 5, 14 and 15; the first data
on 14 and 15 was relayed between the two nodes at once. Both room screens
then read "Number of People 2/4" and "You can now start the match".

Start Match on A ("Please wait for your opponent to select [Start
Match]"), then on B, led to Select Sides on both, each seeing the other's
pad on its side, then "Establishing communications", the team select with
each side's choice mirrored on the other screen, the pre-match menu, Select
Position and kickoff. The gate saw `CMD_ENTRY_GAME`, `CMD_SET_GAMEMEMBER`,
`CMD_SET_GAMEMEMBERENV`, `CMD_SET_GAMETEAM` from both, `CMD_GET_MATCHID`
from both (answered with two different ids, the known seam in
`crate::matchmaking::MatchQueue::allocate_match_id`), then
`CMD_CHANGE_GAMEPHASE`, `CMD_SEND_MATCH_TEAM_INFO` and heartbeats; during
play the relay carried ports 9 to 15 both ways. Both screens showed the
same scoreline and clock throughout.

The first match ended 45 seconds in on both clients at once:
`CMD_SEND_ABNORMALEND` with `reason` `NO_OPERATION` and `error_code`
`VIXT1489_0x1a000000` from both, the relay ports closed with FIN, then
`CMD_SEND_GAME_RESULT` with `gameend_reason` `DISCONN` and both clients
back on the room list. Neither pad had been touched since kickoff. A second
match with both pads moving the players every second ran past that point
with a goal on both screens (INFERRED: `NO_OPERATION` is the client's own
idle check, not the relay).

### Two clients, run 2026-10-07 (OBSERVED)

The host set Match Time to 5 minutes. `CMD_SET_GAMEENV` arrived as
`game_env` `{ball_type: 18, cpuLevel: NORMAL, exGame: NO, gametime: 5,
injury: YES, limitTime: MIDDLE, pkOnOff: NO, substitution: 3}`; the server
now sets the room's length from it and pushes `CMD_WATCH_DECIDE_GAMEENV`
to the room. The guest's Match Room Details showed 5 min., and the match
ran at the 5-minute pace on both. `CMD_GET_MATCHID` was answered `1` for
both players.

After "Time Up" the guest still showed "Your connection attempt timed out"
and left, with Next pressed on both 23 s after the host's
`MOMROOM_START_COUNTDOWN` (sent at Time Up, `count_zero` 30 s ahead). The
post-match sequence is the same on both clients and takes about a minute
from that notice: stats and `CMD_SEND_GAME_RESULT` 44 s after it (the relay
ports closed with FIN), then `CMD_SET_GAMERELAY_MATCH_QUALITY`,
`CMD_LEAVE_GAME` and `CMD_GET_ENTRY_GAME` (answered `entry_count` 0) 58 s
after it. The guest then sent `CMD_LEAVE_ROOM` 3.7 s later without opening
a relay link; the host opened a new link (node 3) 16 s later and stayed in
the room ("Waiting final result"). So returning before `count_zero` is not
possible in this flow, and pressing Next sooner does not change the
outcome.

READ, the post-game process `OnlineMOMLobbyPostGameFlow` (update
`0x3790afb`): it runs `CmdSetGamerelayMatchQuality`, `CmdLeaveGame` and
`CmdGetEntryGame` in turn; with the last one succeeding and a room object
(`[0x262a918]`) present it leaves on `return_room` when its byte `+0x68` is
set and on `return` (`MOMLobbyProcessLeaveRoom`) when it is clear. The byte
is cleared when the object at `[[0x26269a0]+0x20]` has its byte `+8` set and
`+0xc == 4` (`0x3790dd8`-`0x3790df2`). What that object is was not read;
the values were not read live. The
client also builds `MOMROOM_REQ_RESULT_TIMEOUT`, `MOMROOM_RESULT_TIMEOUT`
(`from_pid`, `timeout`, builder `0x34dd3e1`) and `MOMROOM_SEND_XSESSION_INFO`
(`from_pid`, `roomid`, builder `0x34dd10f`) notices, none of which was sent
in this run.

### Three more two-client runs, 2026-10-07 (OBSERVED)

**Run 2, guest traced** (a gdb session). The guest's
`OnlineMOMLobbyPostGameFlow` reached state `0xb` and left on
`return_room`: byte `+0x68` was set and `ParameterGameEnd` (the object at
`[[0x26269a0]+0x20]`, RTTI `onlinemode::ParameterGameEnd`) had its game-end
flag `+8` clear. So the post-game flow takes the guest back to the room;
the timeout is raised after it. Both clients then opened new relay links
from new source ports, numbered 3 (guest) and 4 (host). The host's first
item on port 14 was addressed `0x86` where before the match it was `0x84`
(to node 2); the guest sent nothing on 14, closed its link 8 s later and
showed the timeout. INFERRED: that first byte is a member mask the host
kept from before the match, so a returning member must keep a node number
the host knows. The relay now gives a new link the lowest node no open
link holds, so a room whose members all closed their links is numbered 1,
2 again (`game_relay::hub`, CHOSEN; a test covers it).

**Runs 3 and 4, that build.** The host, back in the room alone, opened its
new link as node 1 and the guest rejoined from the room list as node 2;
a second match in the same room started and played, both told
`match_id` 2. In both runs the guest did not get as far as the rejoin: it
stayed on the post-match screens (Highlights, its Next not taken) and gave
up there.

**The deadline.** In runs 1, 3 and 4 the guest closed its link and showed
the timeout 62 s after the host's `MOMROOM_START_COUNTDOWN`, that is 32 s
after its `count_zero` (11:43:13 to 11:44:15, 12:44:53 to 12:45:55,
12:57:55 to 12:58:57), whatever the pads did. The host on its room screen
shows "Waiting final result" with its own countdown. INFERRED: the guest
waits for something from the host (or the server) by `count_zero` plus
about 30 s; `CMD_WATCH_GAMEADDPOINT` is pushed to both at Time Up, so it is
not that. The message is in the game's text table (`dt20_use_win.cpk`,
"Your connection attempt timed out."); its id and raising site are not
read. Next: read the guest's room-screen process after `return_room` for
the timer that fires at `count_zero` plus 30 s, and what clears it
(candidates in the image: the `MOMROOM_REQ_RESULT_TIMEOUT`,
`MOMROOM_RESULT_TIMEOUT` and `MOMROOM_SEND_XSESSION_INFO` notices, built at
`0x34dd3e1` and `0x34dd10f`, none of which either client sent).

## The post-match timeout, read (2026-10-07)

READ, static (Ghidra project `p17r`, the room task `TaskMOMLobbyRoomMain`,
vtable `0x20a241c`):

- The room's notices are parsed by `0x34de54d` (`MOMROOM_START_COUNTDOWN`:
  `from_pid`, `reason`, `count_zero` as a 64-bit time), `0x34de78a`
  (`MOMROOM_REQ_RESULT_TIMEOUT`: `from_pid`, `roomid`) and `0x34de9a7`
  (`MOMROOM_RESULT_TIMEOUT`: `from_pid`, `timeout`), all from the room
  task's notice handler `0x34be633`. A countdown is taken only while the task
  is not suspended (`[task+0x90] == 0`); it sets the room's countdown
  (`[room+0xc0]`, `count_zero` at `[room+0xc8]`).
- The task's update `0x34beaad`, also only while `[task+0x90] == 0`: the
  owner (`0x34a8e5f`, the member record's owner flag) starts a countdown with
  reason 1 when its own member record has its entry flag set (`0x34bb4f4`),
  or reason 2 on a member count (`0x34be254`), and cancels a reason-1
  countdown when the flag clears. At `count_zero` it raises the room's
  start events; from then, more than 30 s (`cmp [ebp-4], 0x1e` at
  `0x34bebaf`) with the countdown still set raises error `0x2c0018`
  (`0x346103f`) and the task's failure event. That is the guest's "Your
  connection attempt timed out".
- `[task+0x90]` is set from `CMD_WATCH_ROOMSTATE`'s `state` (`0x34bce5f`):
  0 for `WAITING`, 2 for any other state. The client's state table (filled
  at `0x46bfd63`) is 1 `WAITING`, 2 `SETENV`, 3 `GAME`, 4 `RESULT`, 5
  `DISCONWAIT`, 6 `RESULTWAIT`, 7 `FORFEITEDGAME`, 8 `RESULTRETURNWAIT`. The
  Free lobby's room task (`0x34a540b`) has a path for `RESULTWAIT` followed
  by `WAITING`, the return from a match.
- A member record's entry flag is whether the last entry list named it:
  `CMD_WATCH_ENTRY_GAME` (`0x351840e`), `CMD_GET_ENTRY_GAME` (`0x351ecdc`)
  and the member list (`0x351950a`) all call `0x349ab0d`, which sets each
  member's flag to whether the list holds its pid.

What this server did: at the result (Time Up, `CMD_WATCH_GAMEADDPOINT`) it put
the room back to waiting and pushed `StateChanged` `WAITING`. The owner's
task resumed with its own entry flag still set from before the match and
started a countdown at once (the `MOMROOM_START_COUNTDOWN` seen at Time Up in
every run), and the guest, on its post-match screens until well past
`count_zero` + 30 s, timed out. The owner did not, INFERRED because it
cancels its own reason-1 countdown when its `CMD_GET_ENTRY_GAME` clears its
flag.

Changed: a match the owner started from the room (`BeginRoomMatch`) keeps
the room out of waiting after its result until each of its players is back;
PES 2017 is shown `RESULTWAIT` in between, then `WAITING`
(`MatchState::returning`, CHOSEN where it waits; the states READ).

### Two-client runs of that change, 2026-10-07 (OBSERVED)

First build: back meant `CMD_LEAVE_GAME`, and an empty
`CMD_WATCH_ENTRY_GAME` was pushed before `WAITING`. At Time Up both clients
were shown `RESULTWAIT` and no countdown came; they exchanged
`MOMROOM_REQ_RESULT_TIMEOUT` (`from_pid`, `roomid`) and
`MOMROOM_RESULT_TIMEOUT` (`from_pid`, `timeout`) notices, which no earlier
run had sent, and both came back to the room screen, the guest for the first
time. `WAITING` came with their `CMD_LEAVE_GAME`; 30 s later (the room task's
own wait before it reconnects, `0x34bb23b`, READ) both opened new relay links
as nodes 1 and 2, and the owner sent `MOMROOM_START_COUNTDOWN` reason 1 at
once. At `count_zero` the guest entered by itself (`CMD_ENTRY_GAME`, `entry`
`TRUE`), the owner did not, and 33 s later the guest showed the timeout
again.

The owner traced (same build, a gdb session; the countdown check
`0x34beb05`, the flag setter `0x349ab0d` and its callers): before the match
the owner's own `CMD_ENTRY_GAME` set its flag and started the countdown, as
read. After it, the client handled `StateChanged` `WAITING` and started the
countdown with its flag still set from the match; only the answer to its own
`CMD_GET_ENTRY_GAME`, sent after `CMD_LEAVE_GAME`, cleared the flags
(`0x351ecdc`, list of 0). The empty `CMD_WATCH_ENTRY_GAME` pushes never
reached the push handler `0x351840e`; the two calls it had after `WAITING`
were the non-empty pushes sent before it.

Second build: a player is back when, having left the game, it asks for the
room's entries (`CMD_GET_ENTRY_GAME`, `RequestPeerAddresses` in the World),
and the room is shown waiting after that answer. Run 3: the owner again
counted down, 30 s after `WAITING`. Run 4, the owner traced (the room task's
event dispatcher `0x34bedc5` added): it handled `WAITING` and decided the
countdown (`[CD] reason1`) before it handled the answer to its
`CMD_GET_ENTRY_GAME`, and before the two entry lists pushed ahead of both,
although the server sent the answer before `WAITING`. The client dispatches
pushes and replies on paths of its own, so wire order does not decide what it
handles first. The countdown notice itself goes out 30 s later because the
room task first runs its 30 s relay reconnect step (event `0x1071217`, step
`0x34bb23b`) and queues the countdown's step (`0x107120f`) behind it.

Third build: the room waits again 2 s (CHOSEN) after the last player is
back, on the World's one-second tick; the last player stays in
`MatchState::returning` until then so the room is still shown `RESULTWAIT`.

Run 5, third build, owner traced (OBSERVED): at Time Up both clients were
shown `RESULTWAIT`. After both had left the game and asked for the entries,
the owner handled its `CMD_GET_ENTRY_GAME` answer (list of 0) and then
`WAITING`, and decided no countdown. Both opened new relay links as nodes 1
and 2 and stayed on the room screen, "You can now start the match", for over
two minutes with no `MOMROOM_START_COUNTDOWN` and no timeout. Start Match on
the owner, then the guest, took both to the next match's team select.
