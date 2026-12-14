# PES 2017 Friendly Match room entry: `CODE:VZLN127`

> **Status.** The Friendly Match Lobby room is now OBSERVED working on two
> retail clients (create, list on the other client, join, team select, full
> match recorded; `docs/coverage.md`, PES 2017). The readings below are the
> causes found and the fixes made on the way; the pending client runs once
> listed here were superseded by that result.

Read from the retail `PES2017.exe` on disk (PE32, not packed, image base
`0x400000`). The earlier readings were made from the file alone. Addresses
are file/image VAs, confirmed with `objdump -d --start-address` and Ghidra
headless decompiles against the existing `ghidra-p17r` project (see
`tools/ghidra/README.md`). Repo references are as of `39e6d36`.

## The symptom (OBSERVED 2026-09-30, retail client against this server)

Creating a room in the Friendly Match Lobby fails with "An unexpected problem
has occurred while communicating with the PES2017 server. CODE:VZLN127",
followed by the client sending `CMD_LEAVE_ROOM error_code="VZLN127"`. The
captured wire sequence (this server's replies) up to the failure:
`CMD_CREATEJOIN_ROOM` -> `NOERR`, `CMD_SET_GAMEENV` -> `NOERR`,
`CMD_REQWATCHL_ROOMPLAYERLIST_NTL` -> `NOERR` with `list_type="RELOAD"` and a
single `roomplayer_list` entry for the caller's own `pid=141458799`, then a
pushed `CMD_WATCH_ENTRY_GAME entry_count=0`, then the client leaves with
`VZLN127`.

`127` (`0x7f`) is the source line number passed to the error logger from
`Online/Lobby/Free/ProcessOnlineLobbyFreePostCreateJoinRoom.cpp`, at
`0x378afe9`. Decompiling its caller (`0x378afd2`, INFERRED):

```
cVar1 = func_0x03496e82();      // "is my own pid visible in the room player table yet?"
if (cVar1 == '\0') {
    if (func_0x03583076() != 0) {  // gated further; true in this run
        ... raises the line-127 error, which is CODE:VZLN127 ...
    }
} else {
    ... sends CMD_ENTRY_GAME (func_0x0349704b) and proceeds ...
}
```

So the client is waiting for its own `pid` to show up in an internal table
before it will send `CMD_ENTRY_GAME`, exactly as the earlier scratch notes on
this bug described. What follows corrects and extends that earlier reading.

## The table is two nested maps, not one flat table (INFERRED)

`FUN_03496e82` (`0x3496e82`):

```c
bool FUN_03496e82(pid_a, pid_b) {
    mgr = manager();                          // 0x3460f4d: global singleton at ds:0x26269a0
    if (mgr == 0) return false;
    M = *(int*)(*(int*)(*(int*)(mgr+0x10)+4)+0x18);
    if (M == 0) return false;
    if (!FUN_03496b54(M, pid_a, pid_b)) return false;
    return FUN_03495575(pid_b) != 0;
}
```

`FUN_03496b54(M, pid, out)` does the actual lookup (`0x3496b54`):

```c
mgr = manager();
if (mgr == 0 || M == 0) return;
out->pid_field = pid;                          // +0x20
container = [[mgr+0x10]+0x10];                 // 0x30d260d twice: a fixed getter, "*(ecx+0x10)"
found = std_map_find(container, /*key*/ M, &tmp);   // 0x34a0cf8
if (found) { ...copy tmp into *out...; return true-ish; }
```

`0x30d260d` is a two-instruction accessor (`mov eax,[ecx+0x10]; ret`), reused
for several unrelated fields; here applied twice starting from the manager
gives a **fixed** map object, `container = [[manager+0x10]+0x10]`, independent
of `M`.

`FUN_034a0cf8` (`0x34a0cf8`, decompiled) is a `std::map<K,V>::find` (red-black
tree walk keyed by a 4-byte int at node+0xc, matching the identical tree-walk
shape at `0x349f973`/`0x3eb75ef`). Its key is `M`, not the pid. Once the node
for `M` is found, `0x34a0a3d` copies the node's value out, and **inside that
value, a second `std::map` lookup runs keyed by the pid**
(`func_0x03eb75ef`, same tree-walk template instantiated for a different key
type). Only if *both* lookups succeed does `FUN_03496b54` return true.

So the earlier note's "table T" is actually two levels: an outer
`map<M, map<pid, PlayerNtlInfo>>` at a **fixed** location
(`[[manager+0x10]+0x10]`), and `M` (`[[[manager+0x10]+4]+0x18]`) is itself only
the **key** into the outer map for the current room-watch context, not the map.
`0x3496bd4`'s live trace (`al=0`, own `pid=141458799`) tells us the combined
lookup failed; it does not by itself say which of the two levels missed.

## Where entries are inserted (INFERRED)

`CMD_REQWATCHL_ROOMPLAYERLIST_NTL`'s RTTI gives three related vtables
(`tools/rtti-pe32.py PES2017.exe ReqwatchlRoomplayerlistNtl`):
`CommandObjectCmdReqwatchlRoomplayerlistNtlBase` (shared base, slot 27 is a
no-op dtor-shaped stub), `...Ntl` (the MOM/Multi lobby's command object, slot
27 = `0x3518d2e`), and `...NtlForRoomInfo` (the Free lobby's, slot 27 =
`0x3519155`) - naming matches `key-value-exits.md`'s and the prior scratch
notes' "Free" vs "Multi" split for this era's lobby code.

`FUN_03519155` (Free lobby's reply hook, decompiled) clears the current
room-context's inner map first (`func_0x0349fa5b` on the tree's root, then
resets its head/size fields), then iterates every entry in the decoded
reply's `roomplayer_list` array and calls `func_0x03496565(&pid)` per entry -
a find-or-insert into the inner, pid-keyed map, writing the entry's decoded
`ntl_nat_type`/name/flags into the node. This runs unconditionally over every
array element regardless of the `list_type` string ("RELOAD" in this
capture) - the hook does not branch on it, so `list_type="RELOAD"` with one
element should still insert that one element. `FUN_03518d2e` (the plain
`Ntl`/Multi variant) has the same per-entry loop shape but was not traced
through to its own insert call in this pass.

**This is inconclusive on why the lookup still misses.** The insert path, as
read, should place `pid=141458799` into the inner map for whichever `M` was
current when the reply was processed. The one thing this reading does not
settle is whether the `M` used by the insert (whatever room-context object
`CmdReqwatchlRoomplayerlistNtlForRoomInfo` is attached to when its slot-27
hook runs) is the *same* `M` computed by `FUN_03496e82` at the point
`ProcessOnlineLobbyFreePostCreateJoinRoom` polls it. If a second room-info
object exists by then (a stale one from `CMD_CREATEJOIN_ROOM`'s own setup, or
a fresh one created between the reply arriving and the post-create-join-room
check running), the insert and the lookup could disagree on `M` while never
disagreeing on `pid`. Nothing in this pass located the store site(s) for `M`
itself (`[mgr+0x10]+4]+0x18`'s assignment); the second reading below found
the actual cause.

## Second reading: what fills the table, and the fix

Read from `PES2017.exe` with a live trace (member-list reply reaches
`0x3518d2e`, the `ForRoomInfo` hook `0x3519155` does not). Where this section
disagrees with the one above, this one wins: the Free lobby uses the plain
`...Ntl` command object, not `ForRoomInfo`, and the table `0x3496b54` reads is
filled by the room list, not by the member list.

### The create-join process is a switch on `[obj+0x90]` (INFERRED, decompile of `0x378ae44`)

- State 0 stores the current time at `[obj+0x98]`.
- State 1 waits until `[[mgr+0x18]+0xb8]` (a 64-bit time) is later than that.
  `0x3518d2e` writes it as its last act, so this state waits for the
  `CMD_REQWATCHL_ROOMPLAYERLIST_NTL` reply.
- State 2 calls `0x3496e82` (own pid). Zero raises line 127 (`VZLN127`); nonzero
  sends `CMD_ENTRY_GAME` and moves on. There is no wait between states 1 and
  2, so anything the check needs must already have arrived.

### What `0x3496e82` needs (INFERRED, decompiles and disassembly)

1. `0x3496b54` -> `0x34a0cf8(R, M, pid, out)` with `R = [[mgr+0x10]+0x10]`:
   `M` (the room id, 3 in the trace) must be a key of the map at `R+0xc`; that
   room's value is copied and its player map at `[value+0x98]` searched for the
   pid. Found copies three dwords out and returns 1. No sequence check is made
   here. The failure of the trace (`al=0` at `0x3496bd4`) is this lookup.
2. `0x34968a9` (the `R+0x48` player-info map) is not required: a miss there
   still returns 1 from `0x3496b54`.
3. `0x3495575` needs the pid in `[mgr+0x18]`'s map, which the member-list
   reply (`0x3518d2e`) fills, and does in the trace.

### What fills the map at `R+0xc` (INFERRED)

Only the `CMD_REQWATCHL_ROOMLIST` handler. `0x351a7a3` is slot 27 of
`CommandObjectCmdReqwatchlRoomlist` (vtable `0x20b5f54`; the lobby-multi variant
is `0x351b68d`). It clears the map, then for each decoded room with a nonzero
`room_id` does `map[room_id] = {...}` through `0x34a3232`/`0x34a0a3d`. The
room's player map comes from the room entry's `gamer` list: each `gamer` item
contributes its `pid` (via `0x34a03f9`), with `is_room_owner` compared against
`YES`. Nothing else in the image inserts into `R+0xc` (the two callers of
`0x34a3232` are this handler and `0x34a37a5`'s lookup).

`0x34a37a5` (called from state `0x378a3ef`, one of a family of states at
`0x378a...` that appears to be a room-list refresh; which process owns it was not
established) is a check,
not an insert: it fails when the room is not in the map, when the map's
sequence `[room+0x9c]` differs from `[R+0x50]`, or when a listed player is
absent from the `R+0x48` info map; on success it queues each player into the
vector at `R+0x58`. That is why none of its insert sites fired in the trace: the
room was never there to walk.

### Cause (INFERRED from the two facts above, plus the OBSERVED wire)

This server tells a room's own occupants nothing about the room: the World's
room announcement (`World::on_announce_room`) leaves the room's occupants out,
as the PES 2013 clients want. So the creator, which watches the room list, never
receives room 3, `R+0xc` has no key 3, and `0x34a0cf8` fails. The member list
it does receive fills `[mgr+0x18]`, which is a different table.

### Change

For PES 2017 only, `CMD_CREATEJOIN_ROOM`, `CMD_JOIN_ROOM_NTL` and
`CMD_SET_ROOM_OPTION` announce the room to the whole lobby, the room's occupants
included (`Command::AnnounceRoomToAll`), and a room a connection has not been
shown is sent as `ADD`, then `UPDATE`, then `DEL` (per-connection list kept in
the rooms view). The entry is the existing `room_entry`, whose `gamer` list
carries the creator's `pid` and `is_room_owner="YES"`. It is sent right after
the `CMD_CREATEJOIN_ROOM` answer, so it arrives before the client's
member-list request, and therefore before state 2.

`ADD` versus `UPDATE` is CHOSEN, not established: the string comparison at
`0x35b58b2..0x35b592e` treats `DEL`, `ADD` and `UPDATE` alike by key, and
PES 2021's merge (`rooms-onreceive.c`)
inserts on both. `ADD` is the reading that cannot be wrong for an unknown key.

## Third reading: the member-list decoder cannot produce zero from this reply

State after the room-list fix (OBSERVED, live gdb trace, retail PES 2017, 2026-09-30):
the room lookup succeeds, then `0x3518d2e` (slot 27 of
`CommandObjectCmdReqwatchlRoomplayerlistNtl`) runs **once**, clears the pid list
(`0x3493154` at `0x3518da6`, list `0x17d740e0`) and reads the decoded count
`[esi+0x198]` at `0x3518dab` as 0. `ml_insert` never fires, so the check at
`0x34955f5` misses and the client raises VZLN127.

This section reads the decoder that is supposed to have filled that count and
finds that no field of this server's reply can make it 0. It ships no server
change, because none is supported by the code.

### Where the decoder is (INFERRED, Ghidra of `PES2017.exe`)

- `esi` at `0x3518dab` is `[cmd+0x264]` (`0x3589fea`), the command object's
  `CmdReqwatchlRoomplayerlistNtlResult`. Its constructor is `0x3faf105`; it is
  allocated (`0x1a8` bytes) and handed to the command object by `0x35185c4`
  (slot 22, the request/result factory) and `0x35b2e56` (slot 25, which stores
  it at `+0x264`) when the request is made.
- The result is a chain of small bases. The decoding sub-object sits at
  `Result+0xc8` (vtable `0x2222b08`, slot 2 = decode = `0x3fac752`), which is why
  the decoder writes its list at `this+0xd0`/`this+0xd8` and the handler reads it
  at `0x198`/`0x1a0`: the same fields, `0xc8` apart. Element stride `0x210`.
- Decode is a single pass over the top-level map (the whole body unpacked with
  `0x40032b2`, which is `msgpack_unpack`): `msgid`, `rqid`, `result`,
  `list_type`, `list_num` (stored at `+0xb0`), `list_key_name`, `list_data`. Any
  other key is skipped.

### What `list_data` does (INFERRED, `0x3fac752`, annotated decompile)

For the `list_data` key the decoder frees the existing array, sets its size to 0,
then for **each** array element:

1. constructs a default element (`0x3fabba9`);
2. unpacks the element's bytes as their own map (`0x40032b2` on the array
   object's `ptr`/`size`), and walks its key/value pairs, matching each key by
   exact string compare; an unknown key matches nothing and is skipped, and there
   is no error path anywhere in the element loop;
3. appends the element (`0x3fab6ef` grows to `size+2` when the capacity, 0 after
   the free, is exceeded; then `0x3fabda3` copies it and the size is
   incremented).

So the count is the number of `list_data` elements present in the body. A field
of the reply cannot reduce it:

- Keys read per element, with the type each takes (all others ignored):
  `host_addr`, `reflexive_addr`, `relayed_addr` (each unpacked as its own map;
  `address_family` integer, `sa_data` string bytes, then base64-decoded with
  `0x3b846e3`), `ntl_nat_type`, `pid` (integer type 2 only, otherwise 0),
  `room_player_id`, `room_entry_no`, `game_entry_no`, `name`, `lang`, `is_owner`,
  `side`, `xnaddr`, `npid`, `xuid`, `xuid_one`, `is_quality_bad`, `has_guest`,
  `guest_info` (its own map: `name`, `is_platform_guest`, `guest_xuid`,
  `guest_xuid_one`). A mistyped value falls back to a default and is not an
  error.
- `pname`, at the element level and inside `guest_info`, is not read. Sending it
  as a record is harmless here (it is skipped), which is unlike
  `CMD_WATCH_MATCHING`, whose decoder does read `pname`.
- Each element and each nested record must be a `bin` or `str` holding a
  serialized MessagePack map (`0x40032b2` takes `ptr`/`size` of the value).
  `pes-proto`'s `kv2021` writes every record and every list element that way,
  which is the shape the accepted `CMD_WATCH_MATCHING` push and the accepted
  room-list push already use.

### The reply this server builds (OBSERVED, dumped from the encoder)

For one member the reply is: a top-level map with `list_data` (one `bin16` of
530 bytes), `list_key_name="pid"`, `list_num=1`, `list_type="RELOAD"`, `msg`,
`result="NOERR"`, `rqid`. The element is a 14-key map: `guest_info`, `has_guest`,
`host_addr`, `is_owner`, `is_quality_bad`, `name`, `ntl_nat_type` (uint32),
`pid` (uint32), `pname`, `reflexive_addr`, `relayed_addr`, `room_entry_no`,
`room_player_id`, `side`. Each address is a `bin` holding
`{address_family: 1, sa_data: <20-char base64 str>}`. Every one of those is a
shape the decoder above accepts and counts.

### Consequence

The decoder is not where the element is lost, so the fix is not a field in
`member_entry`. Something else produced count 0. What the code leaves open, in
order of how well the code supports it:

1. **The handler ran before the reply was decoded into this result.** The wait
   hook `0x35b3432` (state 3, vtable `+0x38`) does not look at the list. It
   proceeds when `Result+0x14c` (the length of the string at `Result+0x13c`) is
   non-zero and equal to the command's name, then on its next tick (sub-state 1,
   `0x3551f82` is a constant true) calls slot 27. Nothing in that path waits for
   the decode to have finished. `0x3518d2e` also runs only once in the trace and
   nothing runs after it, so a decode that lands after the handler is never
   observed by it.
2. **The decoded result is not the one in `[cmd+0x264]`.** The result is created
   at request time by `0x35185c4`; if the reply is decoded into a different
   `Result` (for example one created for the reply), `[cmd+0x264]` stays the
   empty default.
3. The body reached the decoder but the top-level unpack failed
   (`0x40032b2` leaves its output untouched on a parse error), which zeroes every
   field, not only the list. This server's body decodes cleanly with the same
   `kv2021` reader the accepted pushes use, so it is the least likely.

## Fourth reading: the decoder is given an empty list the server did not send (OBSERVED)

One traced run of a retail client against current `main` (2026-09-30), with
the breakpoints from the section above:

- The room-list push works: the `CMD_REQWATCHL_ROOMLIST` handler `0x351a7a3`
  fires for the pushed `ADD`, and the room lookup at `0x3496bd4` returns 1.
- `CmdReqwatchlRoomplayerlistNtlResult` is constructed once (`0x3faf105`,
  called from `0x3518669`), handed to the command object by slot 25, and its
  decode `0x3fac752` runs on that same object before the handler
  `0x3518d2e` reads it (`esi` at `0x3518dab` equals the decode's `ecx-0xc8`).
  Causes 1 and 2 above are ruled out.
- At the unpack call `0x3fac7af` (`ecx` = data, `eax` = size) the decoder is
  given 117 bytes, which dump as this exact MessagePack map:
  `list_data=[]` (`0x90`), `list_key_name="pid"`, `list_num=0`,
  `list_type="RELOAD"`, `msgid="CMD_REQWATCHL_ROOMPLAYERLIST_NTL"`,
  `result="NOERR"`, `rqid=57`.
- The server's reply to that request on the wire (capture, same run,
  `rqid=57`) is 416 bytes framed and carries one member and `list_num=1`.

So the handler's zero count is faithful to its input. The input is not the
server's reply: the client builds or substitutes an empty result with the
request's `rqid` somewhere between the frame arriving and slot 2's decode.
Candidates, to read in that order: the code that fills `[decoder+8]` and
`[decoder+4]` before `0x3fac752` runs (a write watchpoint on
`0x1b9059e0+4`-style addresses in the run gives the writer); whether a reply
over some size is routed differently (this reply is the largest the room
flow receives); and whether an `NTL` precondition (the peer-connect state
`CMD_GET_GAMERELAY`/`CMD_SEND_IPANDPORT_NTL` sets up in Quick Match) makes
the client fill the result itself. Nothing here supports a server change yet.

## Fifth reading: the list merge has no RELOAD (INFERRED from the client, consistent with the OBSERVED 117 bytes)

The 117-byte map is not the server's reply. The server encodes a 32-character
string as `str8` (`d9 20`, rmpv, checked with a test); the 117 bytes carry it as
`str16` (`da 00 20`) and `list_data` as a fixarray, which is the client's own
MessagePack writer. The client rewrites every list-watch message before the
typed decoder sees it.

The rewriter is `0x35b444f` (its JSON twin is `0x35b569b`; string tables at
`0x20dfbf8..0x20dfd28`). Decompiled, for a message whose flag `[this+0xf0]` is 0:

1. It unpacks the body (`0x40032b2`) and finds `list_key_name`, `list_type` and
   `list_data`.
2. For each `list_data` element it reads the field `list_key_name` names (an
   integer only if MessagePack type 2, else 0) and erases the cache entry with
   that key from the map at `this+200`, whatever `list_type` is.
3. It compares `list_type` with `DEL` (`0x20dfd0c`), `ADD` (`0x20dfd10`) and
   `UPDATE` (`0x20dfd14`). Only `ADD` and `UPDATE` insert the element.
4. It writes a new body with the original keys, `list_data` rebuilt from the
   cache and `list_num` set to the cache size.

The image holds no `RELOAD` string outside unrelated `TEP_RELOAD...` names, so
`RELOAD` is an unknown type: the element is erased and not inserted, and the
result is `list_data=[]`, `list_num=0`, `list_type` copied. That is the observed
117 bytes. The decoder, the handler `0x3518d2e` and the VZLN127 check then
behave faithfully on an empty list. PES 2021's merge (`0x1411c5dd0`) does clear
and add on `RELOAD`; PES 2017's does not, and this server had assumed it did.

### Change

For PES 2017 (`crates/pes-era-keyvalue/src/pes2021_rooms.rs`, `list_for`): the
member list and the initial room list are sent as `ADD`; keys the client was
shown that the new list lacks are sent first as a `DEL` push carrying only the
key (`shown_members` and `listed`, per connection). `DEL` with only the key is
CHOSEN, since step 2 reads only the key field. PES 2021 is unchanged. The quick
match path also sends its member list as `ADD` now, which makes that list live
for the first time on PES 2017; that flow has not been re-run.

## Sixth reading: the Match Room List drops a room whose `limitTime` is `NOSET` (INFERRED from the client's disassembly)

Symptom (OBSERVED 2026-10-01, two retail clients): client A sits in its room,
client B in the same Free lobby sees "No. of Rooms 0", although the reply to B's
`CMD_REQWATCHL_ROOMLIST` carries the room as `list_type="ADD"` and A's own lookup
of it succeeds.

### The path from reply to screen

- The decoder (`0x3fb0db6`) is lenient: integers are read when MessagePack type
  2 and left 0 otherwise, strings are copied. It does not drop an element.
- The handler (`0x351a7a3`, slot 27) clears the room map and inserts every
  decoded room with a nonzero `room_id`. Strings become table indices by
  comparing against the client's string tables, and an unmatched string becomes
  index 0. The tables are filled by initializers that call `0x3ed3680(index,
  name, ...)`, which assigns `table[index] = name`: status `0x26dd5b8` (`NA,
  WAITING, SETENV, GAME, RESULT, DISCONWAIT, RESULTWAIT, FORFEITEDGAME,
  RESULTRETURNWAIT`), game_phase `0x26dc620` (`DATASYNC, TEAMSELECT, MATCHMENU,
  GAMELOAD, ENTRY, 1ST, ... PK, END`), cpuLevel `0x26df850` (`VERYEASY ...
  HARDEST`) and limitTime `0x26dfaf0` (`NOSET, SHORT, MIDDLE, LONG`, filled at
  `0x46c4ca4`).
- The stored room is 0xcc bytes. Offsets read off the handler's frame (the value
  is built at `ebp-0xf8` and handed to `0x34a3232` / `0x34a0a3d`): `+0x00`
  room_id, `+0x04` name, `+0x20` room_number, `+0x40` gamer_num, `+0x44`
  max_players, `+0x4c` in-game flag from `0x34950f2`, `+0x50` status index,
  `+0x54` game_phase index, `+0x58` is_passwd, `+0x59` is_invite_limit, `+0x78`
  cpuLevel index, `+0x90` **limitTime index** (stored from `[ebp-0x108]`, which
  the second small-table loop at `0x351b087` sets and `0x351adae` zeroes),
  `+0x94..` the per-room gamer map, whose size is at `+0x9c`.
- The Free lobby's Match Room List menu (`OnlineLobbyRoomSelect`, vtable
  `0x1fe0b1c`, override `0x321f7cc`) builds its rows with `0x34a3a01`. That
  function walks the room map, copies each room with `0x34a0b6d`, and adds it to
  the row vector (`0x34a334e`) only if all of these hold (`0x34a3a8b`-`0x34a3b12`):
  - `+0x59` is_invite_limit is not set;
  - `+0x90` limitTime index is not 0 (`cmp [ebp-0x4c],ebx / je` at `0x34a3a97`);
  - `+0x9c` gamer map size is not 0 (`0x34a3a9f`);
  - the refine-search options in the manager object (`[mgr+0x10]` at `+0x24`,
    `+0x28`, `+0x2c`), which are not set in a default run: full or in-game rooms
    only when `+0x24`, no-password or password-only when `+0x28` is 1 or 2, and
    a room-number test through `0x34977b5` when `+0x2c`.
  The row count ("No. of Rooms") is the vector size, stored at `[map+8]`.
  The menu polls the map's update stamp (`0x321e9a4`, `0x321ea64`) and rebuilds
  when it is newer.

### Cause

The server sent `limitTime="NOSET"` in every room's `gameenv`. `NOSET` is index 0
of the client's table, so the stored limitTime index was 0 and the row builder
skipped the room. Room creation, the member list and A's own lookup do not go
through this builder, which is why only the list was empty. The `NOSET` had been
copied from PES 2013's defaults and PES 2021's list, neither of which has this
filter in the code read here.

### Change

`room_entry` and `gameenv` in `crates/pes-era-keyvalue/src/pes2021_rooms.rs` take
the title; PES 2017 sends `limitTime="MIDDLE"`, PES 2021 stays `NOSET`. The
creator's real value is not kept by the World, so `MIDDLE` is CHOSEN (it is what
a captured PES 2013 room reported). Test:
`pes2017_lists_a_room_with_a_time_limit_the_client_does_not_filter_out`.

### Values still invented

Other values the server still invents for PES 2017 and that this reading did not
show to matter: `vs_com` is sent as `NO` where the client's own create request
carries `PL_VS_PL`; `owner_pname` is the PES 2021 record where the client's
decoder reads `name`, `npid{...}`, `xuid` and `xuid_one`; `owner_lang` and
`game_rating_limit` are absent (the handler maps an unmatched `owner_lang` to
index 0 without filtering). `CMD_REQWATCH_ROOM_XUIDONE_LIST` (Free and Multi
command objects exist) is not handled by this server and was not traced.
