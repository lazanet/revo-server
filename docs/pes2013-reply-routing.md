# PES 2013: how a reply reaches the request that asked for it

Evidence: OBSERVED (static) from a dump of the running client, and OBSERVED
(live) with a local client-run script, which probes each step below. Every
address is the client's. This is the layer between "the bytes arrived" and "the
request finished". The 833-function survey in `pes2013-protocol-shapes.md` did not
cover it, and it is where the longest-running failure in this project turned out
to live.

## The chain

1. **Frame read** - `FUN_010ff8b0` polls up to four connection slots, reads a
   packet, and hands it to `FUN_010ff7c0`, which switches on the packet id
   (`0x10ff5e0`, table `0x10ff754`).
2. **Body** - `0x0060` goes to `FUN_010fd700`; a split transfer goes to
   `FUN_010fd340` (`0x0070`), `FUN_010fcb70` (`0x0071`) and `FUN_010fd580`
   (`0x0072`). Both paths finish the same way: `strcpy` into a message buffer
   sized from the header's total, NUL at the total. The chunk contract is in
   `crates/pes-era-keyvalue/src/envelope.rs` (`chunk_payload`).
3. **Receive callback** - `0x124da20`, installed at `library+0xdf20`. For
   `0x0060` and a finished `0x0072` it calls `library+0xdf28`.
4. **Router** - `0xca94c0`, installed at `library+0xdf28`. It parses the message
   into a record (`FUN_00ce5180`), reads `msg` (or `cmd`), then walks every
   outstanding handle and offers the message to each through its vtable slot
   `+0x10` (`FUN_010f9e10`).
5. **Handle** - decides whether the message is its answer. What it checks
   depends on its kind (below). An accepted message is queued on the handle,
   and the request's step machine sees it through `FUN_00588e40`.

A message that fails step 4's parse reaches no handle at all.

## The record grammar

The tokenizer `FUN_00ce49b0` takes quoted strings whole and `= { } [ ] ,` as
one-character tokens. The record builder `FUN_00ce4610`:

```text
record := field (',' field)*
field  := key '=' value          anything else after a key fails the WHOLE parse
value  := scalar | '{' record '}' | '[' (value (',' value)*)? ']'
```

Lists may hold records or bare scalars. Depth is capped at 100.

**There is no indexed key.** `teamLog[0]=0` is the key `teamLog` followed by
`[`, not `=`, and the parse fails. The bracketed names in the client's image,
`teamLog[`, `bklist[`, `ilist[`, `useable_team_id[`, `blockplayer_list[`, are
paths the getters build (`FUN_00ce5e20` joins `[` and `]`) to index into a list
that arrived as `name=[...]`. Reading them as wire keys cost a retail client its
`CMD_GET_PLAYERINFO` reply: it arrived, reassembled and complete, reached the
router, and was offered to nothing. `crates/pes-era-keyvalue/tests/grammar.rs`
ports both functions and holds every reply to them.

## Handle kinds

A request's kind comes from the client's own table at `0x15e12b8`, looked up by
command name when the request is named (`FUN_005af9e0`). The full table is
`corpus/pes2013/reference/command-kinds.txt`. A command in no group gets a
handle of its own name's kind (`CMD_LOGIN`, `CMD_DISCONNECT`, ...), created by
`FUN_010fa1c0`.

| kind | class vtable | accepts when | times out |
|---|---|---|---|
| `CMD_COMMON_SENDRECV` (277) | `0x1531280` | `rqid` equals the handle's (`+0x74`, `0x10e12e0`) **and** `msg` equals its name (`+0x110`, `0x12e3990`) | yes: slot 8 (`0x12e39f0`) builds `result="ERR_CLIENT_..."` itself |
| `CMD_COMMON_WATCH` (37) | `0x1531374` | `msg` equals its name (`+0xe8`, `0x12e13e0`); **no `rqid` check** | no timeout slot |
| `CMD_COMMON_REQWATCH` (4) | `0x15312f8` | a request, then pushes under the same name | |
| `CMD_COMMON_REQWATCHL` (12) | `0x15313d4` | a request, then a pushed list, described by the table's `extra` | |

What that means for a server:

- A `SENDRECV` reply must echo `rqid` and `msg`, and parse. Get any of the
  three wrong and the request ends in `ERR_CLIENT_TIMEOUT`, "Unable to connect."
  on screen, with a clean wire.
- A `WATCH` is registered and **never sent**. The client waits for the server
  to push a message with that `msg`, with any `rqid`. Nothing on the wire shows
  that it is waiting, and it does not time out, so a missing push hangs the
  scene rather than raising an error. `CMD_WATCH_ROOMSTATE` is registered on the
  menu connection before `CMD_SET_CURRENTPLAYER`.
- The `REQWATCHL` descriptors name each pushed list, its count field, and the
  field that identifies an entry. For example `CMD_REQWATCHL_BLOCKPLAYERLIST`:
  `listnum_name="blockplayer_list_num",list_name="blockplayer_list",listid_name="pid",list_max=100`.
  These are the client's own names, so they outrank any recorded session's.
