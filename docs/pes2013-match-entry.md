<!-- Read statically from a dump of the running PES 2013 client (base 0x400000), 2026-09-26. Decompiles referenced by name (p2p-*.c, ms*.c, su*.c) were scratch output of tools/ghidra/decompile and are not kept; every address can be decompiled again. -->
# PES 2013 match start after CMD_ENTRY_GAME, read from the client

Source: `pes13-online.bin` (running-client dump, base 0x400000). OBSERVED = read from code at
the named address. INFERRED = follows from code, one link not read end to end.
Live traffic: decoded with `target/release/decode-capture`.

## 1. What "Establishing communications" waits for

### The entry scene (class vtable 0x1422178, base 0x14220a8, ctor 0x5db640, factory 0x5dbb30)
Update 0x5db910 switches on byte `+0x139` (jump table 0x5dba9c, index bytes 0x5dbac8). OBSERVED:

| state | code | does |
|---|---|---|
| 0 | 0x5db930 | 0x5db760/0x5db7c0 checks -> 1 (or 6) |
| 1 | 0x5db956 | **clears `[0x16ea004]+8` (all-entered flag) to 0**, 0x57abb0 -> 2 (or 0x66) |
| 2 | 0x5db994 | runs unit `+0x188` (vtable 0x142f99c, update 0x61ee00) = `CMD_ENTRY_GAME entry=TRUE side=HOME/AWAY`; via 0x57c100: NOERR -> 3, error -> 0x66 |
| 3 | 0x5db9b1 | **waits**: if `0x61ec80()` -> 0x57ab80, state 5; else if cancel (`+0x490`, set by 0x5db8a0 on event 0x400003f / 4) -> 4 |
| 4 | 0x5db9fe | if `0x61ec80()` -> 5, else runs unit `+0x308` (vtable 0x142f954, update 0x61eb00 = `CMD_ENTRY_GAME entry=FALSE side=HOME`) -> 0x65 |
| 5 | 0x5dba2a | posts 0x400003e, 0x535d70(3), posts 0x5000050, state 0x64 -> scene returns 2 (proceed to match) |
| 0x64/0x65/0x66 | | return 2 / 3 (cancelled) / 4 (error) |

State 3 is the only waiting state after the ENTRY_GAME reply; INFERRED that it is the
"Establishing communications" spinner (no text in the exe to prove it).

### The gate, 0x61ec80 -> 0x5c90a0 (OBSERVED)
True only if all of:
- `0x16ea004 != 0` and **byte `[0x16ea004]+8 != 0`** (all-entered flag);
- `0x19e8648 != 0` and `FUN_010d9a90(1) != 0` on it (player slot 1 exists; INFERRED: own slot);
- `0x16e9fa8 != 0` and `[0x16e9fa8]+0x1fc` is 1 or 2 = room `state` WAITING or SETENV
  (enum 0x55, see CMD_WATCH_ROOMSTATE below). Joining a room sets it to 1 (0x63c820).

No UDP message and no other TCP message is read by this gate.

### Who sets the all-entered flag: CMD_WATCH_ENTRY_GAME handler 0x6228d0 (OBSERVED, asm)
Called from the room session machine 0x622b00 state 2 (vtable 0x142fd70, ctor 0x622650, member
of room scene 0x1422838, ctor 0x5dd9c0) when the WATCH_ENTRY_GAME handle (`+0xf8`) has a
message. 0x589bf0 first requires `result="NOERR"`; otherwise the machine goes to its error
state. Then:
```
get int entry_count (key 0x142fcf8, getter 0xce5700)       fail -> return, no flag
n = 0
for i in 0 .. entry_count-1:
    get int "entrygame[" i "].gameNum" (0x142fd10 / 0x142fd04)
    if got && value == -1: break        (0x622a2d)
    if got: n++                          (missing/unparsable gameNum: not counted)
if n == entry_count && n >= 2 && 0x16ea004 != 0:  byte [0x16ea004]+8 = 1   (0x622acc)
```
`pid` inside entrygame is not read here. So the push that was sent
(`entry_count=4`, all `gameNum=-1`) counts 0 and never sets the flag.

What the server must push (to every member, `rqid=0`), after the last member has entered and
after (or with) the CMD_ENTRY_GAME reply, because state 1 clears the flag before the request:
```
CMD_WATCH_ENTRY_GAME result="NOERR",entry_count=2,entrygame=[{gameNum=0,pid=1},{gameNum=0,pid=900}]
```
`gameNum` only has to be present, an integer and not -1; the value 0 and the `pid` field are
INFERRED (not read by the client here). Do not push `WATCH_ROOMSTATE state="GAME"` (3) before
this: the gate requires state 1 or 2.

### Other things observed on the way
- `CMD_WATCH_DECIDE_GAMEPLAYER` and `CMD_WATCH_DECIDE_GAMEPLAYERENV` do not occur anywhere
  in the image (string search). The client has no handle for them; they are dropped.
- `CMD_START_SESSION`, `CMD_READY_START_SESSION`, `CMD_WATCH_START_SESSION`,
  `CMD_WATCH_READY_START_SESSION`, `CMD_WATCH_ROOMSTATE_SESSION` have no code reference except
  the kinds table, error tables (0x141298c, 0x14114c8) and the id->name table 0x5567c0 (ids
  8,0xa,0xd,0xe,0xb) of a generic session module 0x558b90 (object vtable 0x140cc58, creates all
  19 command objects at 0x558c9a..0x558fca). Not on the room path read here; fields not read.
- The room session machine also sends a 2-byte P2P state every 2 s (0x6225d0 -> 0x622240:
  `FUN_010dd3a0(0xfe, {entered*2 | 0x57e9e0()}, 2)`) only while `0x16ea184 != 0`; it updates
  per-slot UI flags (0x5847a0) and is not read by the gate. Not determined what sets 0x16ea184.
- After state 5 the next scene was not read; which requests follow is not determined.

## 2. CMD_SEND_NOTICE / CMD_WATCH_NOTICE: the room peer barrier

Owner: CMD_REQWATCHL_ROOMPLAYERLIST_NTL unit (vtable 0x1439de0, ctor 0x6846b0), which holds a
notice sender at `+0x180` (vtable 0x143d5c0, ctor 0x6a6a70, update 0x6a6dc0) and a notice
watcher at `+0x304` (vtable 0x143d558, ctor 0x6a6880, update 0x6a6560). Its peer state machine
0x6848a0 (state `+0x4b0`) is ticked by the room-list unit 0x63c820. OBSERVED:

- state 0 -> 1: when the member list is non-empty and 0x10f8f40 succeeds: each member other
  than self gets status 1 and is added to the NTL peer list (0x467b80); 0x10f8bf0 starts the
  UDP hole punch (op 0x10e3160, done flag ctx+0x104, result ctx+0x108); sender and watcher are
  reset (0x6a66e0 copies the peer pid strings from `[0x19e8634]+0x68` into the watcher's
  expected list `+0x188`, count `+0x18c`).
- state 1: every tick: watcher update; if the hole punch is done (0x10f87d0) with result 0,
  sender update; when **the sender has a reply and the watcher is done**,
  `+0x4b0 = 2 + watcher.isError()` and every other member's status = that value
  (2 = connected, 3 = failed). Result != 0 -> 3.

Sender 0x6a6dc0 / builder 0x6a6b10: `pid_list_num` (int), `pid_list` (text `[900,]`, trailing
comma), `data` = string at `[0x19e8634]+0x14`, which 0x591080 writes as `sprintf("%d", own pid)`
(0x54cd90, fmt 0x140b9d8). So `data="1"` is the sender's own pid. After each NOERR reply it
waits 1000 ms and sends again, until the owner leaves state 1. Matches the capture
(`rqid=32,...,pid_list_num=1,pid_list=[900,],data="1"`), which starts right after
ROOMPLAYERLIST_NTL and SEND_P2PSTATUS, before Start Match.

Watcher 0x6a6560: registers `CMD_WATCH_NOTICE` (WATCH kind, no rqid check) on its first tick.
For each message: skipped unless `result="NOERR"` (0x6a6603, and a non-NOERR message is not
consumed, so it blocks the queue); then 0x6a6390 reads `data` as text (type 9, key 0x143d550)
and appends it to the received list `+0x194` if not already there. Done when received count
`+0x198` == expected count `+0x18c`. Data values are not matched against pids, only
de-duplicated. Timeout 60,000 ms from registration (0xea60, 0x6a65c2) -> error -> owner state 3.

What the server must do (INFERRED from the above): on `CMD_SEND_NOTICE` from pid P, reply
`result="NOERR"` with its rqid (done), and push to each pid in `pid_list`:
`CMD_WATCH_NOTICE result="NOERR",data="<P's data>"`. The phantom must be made to "send" one
too: push to pid 1 `CMD_WATCH_NOTICE result="NOERR",data="900"` once, after the client's first
SEND_NOTICE (the watcher is registered before the sender transmits, same tick, watcher first).
A push before registration is offered to no handle and lost.

This barrier is not read by the entry gate (section 1); what reads member status 2/3 was not
found. It is a separate requirement for the room's peer state.

## 3. Descriptors as parsed

| message | field | type | read at |
|---|---|---|---|
| CMD_WATCH_ENTRY_GAME | result | text, must be NOERR | 0x589bf0 |
| | entry_count | int32 (0xce5700, quoted accepted) | 0x62296e |
| | entrygame[i].gameNum | int32, != -1 | 0x6229f5 |
| | entrygame[i].pid | not read | |
| CMD_WATCH_NOTICE | result | text, must be NOERR | 0x6a6603 |
| | data | text (type 9) | 0x6a6390 |
| CMD_WATCH_ROOMSTATE (0x5c2030 -> 0x58f460 into 0x16e9fa8) | event | text enum 0x56: OwnerChanged 0, AppointOwner 1, Kicked 2, StateChanged 3 -> +0x1f4 | |
| | owner_pid | int -> +0x1f8 | |
| | state | text enum 0x55: NA 0, WAITING 1, SETENV 2, GAME 3, RESULT 4, DISCONWAIT 5, RESULTWAIT 6, FORFEITEDGAME 7, RESULTRETURNWAIT 8 -> +0x1fc | |
| | (applied only if the handle's message serial > +0x200) | | 0x58f460 |
| CMD_WATCH_DECIDE_GAMEPLAYER(ENV) | absent from the image | | |
| CMD_WATCH_START_SESSION, CMD_WATCH_READY_START_SESSION | no reader found | | |

0x622b00 also reacts to WATCH_ROOMSTATE: event 0/1 -> `+0x318=1`, 0x16ea188 = owner_pid;
event 2 (Kicked) -> `+0x319=1`. WATCH_FORCELEAVEROOM -> error 0x200005d, machine ends.
WATCH_ALIVE -> sends CMD_SEND_ALIVE.

Enum tables (OBSERVED at runtime arrays 0x1501a58 counts / 0x16908f8 pointers): 2 = FALSE/TRUE,
0x22 = HOME/AWAY.

## 4. Peer UDP

Nothing in the entry gate reads a peer message. The only UDP precondition found is that the NTL
hole punch (0x10f8bf0 op) finishes with result 0 before the notice sender runs; the live client
reaching repeated SEND_NOTICE shows that already happened. RP_* methods were not found on this
path.

## 5. The session's match screen is not the lobby room (read 2026-10-02)

Sections 1 to 4 are the lobby room path. A community session (the R3 overlay, "Join a 1 VS 1
Session") reaches its match through a different scene, and the gate in section 1 is not on it.
Read from `pes13-online.bin` with the headless Ghidra project; OBSERVED unless marked.

Live, before this reading (two retail clients, gate at 606a5c9): after
`CMD_WATCH_READY_START_SESSION` both clients showed "Community Match / 1 Matches" with HOME v AWAY,
both pressed Start Match, each sent `CMD_ENTRY_GAME entry=TRUE side=HOME|AWAY` and was answered
`NOERR`, the server pushed the room path's `CMD_REQWATCHL_ROOMPLAYERLIST_NTL` and
`CMD_WATCH_ENTRY_GAME entry_count=2`, and both sat at "Establishing communications" with the
opponent's portrait spinning and nothing further but heartbeats.

### Which scene

- The session state machine's last step (`0x5382f0` sub-state 10) posts event `0xb` with the
  room id and puts the network state object `[0x16e98c8]` in state 8 (`0x538c40(8)`; state 8's
  handler `0x538ba0` keeps polling the session module). The scene base `0x732bc0` turns event
  `0xb` into message `0x400004d`, and the network scene rebuilds its scene path with
  `0x53c5b0(0x12)`: `0x9511`, `0x11`, `0x117`.
- Scene id `0x117` is built by the factory `0x5c5aa0` (the scene-id switch at `0x5c5b10`, walked
  for every id; `0x114` is `0x5c59c0`, the room-side scene that creates `[0x16ea004]`): ctor
  `0x5d76e0`, class `0x1420d40`, update `0x5d7850`, message handler `0x5d6820`. This is the
  session scene. It fetches `CMD_GET_COMMU_MEMBERSRESULTS_VS` for the opponent (`0x61be90`, the
  "1 Matches" record), keeps its member list from the session's
  `CMD_REQWATCHL_ROOMPLAYERLIST_SESSION` (`0x5d6ae0` -> `0x537700`, records of `0x9c` bytes), and
  owns the session's game object `[0x16ea170]` (`0x5d7db0` -> ctor `0x61c6b0`).
- Neither the lobby room scene (class `0x1422838`, whose machine `0x622b00` is the only place
  `CMD_WATCH_ENTRY_GAME` is registered, at `0x622b77`) nor the scene that creates `[0x16ea004]`
  (`0x5d2920` for id `0x114`, `0x5e3700`) is on this path. With `[0x16ea004]` absent the gate
  `0x61ec80` cannot pass, and no `CMD_WATCH_ENTRY_GAME` is ever read. The room path's
  `CMD_REQWATCHL_ROOMPLAYERLIST_NTL` is also unread: its handle exists only once the lobby's
  room-list unit `0x63c820` has sent the request, which it does when the current room id
  `[0x16e99e0]+0x173f4` changes, and only `CMD_JOIN_ROOM` (`0x6241ec` -> `0x623970`) or a created
  room (`0x5df635`) writes that.

### What the session scene does (update `0x5d7850`, state `+0x139`)

- State 5 is the screen. Each tick `0x5d6ae0` refreshes the members; a member list shorter than
  two sets `+0x19b` (the opponent left), an owner change sets `+0x19a`.
- Start Match: the panel (`+0x1d0`) reports decision 0 (`0x5d64a0`), and the scene sends
  `CMD_ENTRY_GAME` through the game object (`0x61bc50`: `entry` `TRUE`/`FALSE`, `side` from the
  member's own record `+0x8c`, enum `0x22`), then state 4 sub-state 1 waits for its reply
  (`0x61bcf0` -> `0x61ba60`: `result` must be `NOERR`, else error `0x61ba00`). After it, state 3
  redraws the panel and returns to 5. Nothing in this is a gate on other players.
- In state 5, `0x535000` reads the session state `[0x16e98c8]+0x1c8` (only while the network
  state is 3..10). **When it is 2 (`SETENV`), `0x5d6130` creates the match launcher** (child
  `+0x1bc`, `0x5d7d40` -> ctor `0x61b420`, class `0x142f298`) and moves to state 6. Nothing else
  leaves state 5 for the match.
- The state is written by the network state machine in state 8 (`0x536940`) from
  `CMD_WATCH_ROOMSTATE_SESSION` (`0x557390`: `result`, `event` enum `0x56`; `event=StateChanged`
  (3) reads `state`, enum `0x5e`: `SESSION_MENU_WAITING` 0, `ROOM_MENU_WAITING` 1, `SETENV` 2,
  `GAME` 3, ...). `event=AppointOwner` (1) there moves the network state to 5, so it must not be
  sent at this point.
- `0x61ca30` (called from the scene's refresh while the state is unset or `ROOM_MENU_WAITING`)
  starts a 30 s timer (`0x10fc5a0(30000)`) when the member's own record has something other than
  -1 at `+0x78` and enters by itself when it runs out (`+0x1a9`). INFERRED: `+0x78` is
  `game_entry_no` (the record's offsets were not tied to the codec's field order). This server
  sends -1.

So "Establishing communications" on this screen is state 5 after an entry, waiting for
`SETENV`. What the server owes, INFERRED from the above (the client cannot say when Konami's
server sent it; this server chooses "once every member has entered"):

```
CMD_WATCH_ROOMSTATE_SESSION result="NOERR",event="StateChanged",state="SETENV"   (rqid 0, to every member)
```

### After SETENV (read in part)

The launcher `0x142f298` (update `0x61b780`) state 1 sets `[0x16e98c4]` to `0xb + session kind`
(`0x61b4b0`; `0xb` for `FREE_MATCH_1VS1`) and creates its child `0x683500` (class `0x1439c38`,
update `0x683cd0`), which holds the widget-matching machine (`0x6a5c90`, `CMD_START_WIDGET_MATCHING`
for a team-rank session only, `[0x16e98c4]==0xd`) and the forfeit machine (`0x6a2a50`); both have
their own NTL hole punch (`0x6a5672`, `0x6a1485`). The launcher then (state 3) creates scene `0x84`
(`0x5f7d10`, the match container) and in state 4 starts the Multiplayer session as host or client
(`[0x19e8648]+0x1a8 == 7` -> `0x10dc060`, else `0x10dc120(0)`). Which list the 1 VS 1 path takes
its peers from, and which requests follow, was not read; the next live run answers it.

### Back from the match (read 2026-10-02, after a live run that played to full time)

When the launcher ends, the session scene's child handler (`0x5d6320` -> `0x5d6280`) sends
`CMD_LEAVE_GAME pid=<own>` through the session game object (`0x61c340`; reply `0x61c3a0` ->
`0x61ba60`, `result` only), then goes through state 2 (the versus record again) and state 3 back to
state 5. The session state at `[0x16e98c8]+0x1c8` has one writer, the push handler (`0x536a91`), so
it is still `SETENV` from the match just played and state 5 starts the launcher again at once, alone.
That is what the run showed: one client at "Establishing communications" on a blank screen, the
other, whose forfeit machine had lost its peer and sent `CMD_SET_FORFEITEDGAMEEND`, on the session
screen with "This Match will be abandoned as communications with other users have been lost."

The server owes each member, by its `CMD_LEAVE_GAME`, a state other than `SETENV`. This server
pushes `CMD_WATCH_ROOMSTATE_SESSION result="NOERR",event="StateChanged",state="ROOM_MENU_WAITING"`
to the member that left the game (CHOSEN: `0x61ca30` treats an unset state and `ROOM_MENU_WAITING`
alike; nothing found reads `SESSION_MENU_WAITING` on this screen). A rematch then needs every
member's Start Match again, and `SETENV` is pushed once all have entered.

`CMD_WATCH_GAMEADDPOINT player_count=0` for this match is what the room path sends for any
unranked match (a Friendly Match room's too): the World records it without a rating change, so
there are no `player_list` lines, and the parser (`0x5c4080`) reads a count of 0 as none.
