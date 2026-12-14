# PES 2019: the myClub VS COM entry path

Reference for why PES 2019 exited when VS COM was selected, and the flow the
client follows on that path. Resolved: the cause was the avatar reply (below).
Tags: READ (decompiled from `pes2019.dump`, image base `0x140000000`), OBSERVED
(gate log or client), INFERRED.

## The flow, READ from the flow scripts

The scripts are in `dt16_x64.cpk` (`common/script/flow/Online/...`, extracted
with `tools/cpk-list.py` extract mode on the `flow/Online/CpuMatch` and `flow/Online/MyClub` entries).
Edges that matter:

| Node | Event | Next node |
|---|---|---|
| `MyClub/MenuMain` | VS COM | `MyClub/ProcessCheckMatchSquadVsCom` |
| `MyClub/ProcessCheckMatchSquadVsCom` | `proceed` | `CpuMatch/ProcessMaintenanceInfo` |
| `CpuMatch/ProcessMaintenanceInfo` | `proceed`, `0_proceed_myclub` | `CpuMatch/ProcessCheckEnteringComplg` |
| `CpuMatch/ProcessCheckEnteringComplg` | `proceed` | `CpuMatch/MenuSearching` |
| `CpuMatch/MenuSearching` | `proceed` | `CpuMatch/ProcessMatchInit` |
| `CpuMatch/ProcessMatchInit` | `proceed` | `CpuMatch/MenuSideSelectVsCom` |

So the observed pair of requests is `ProcessMaintenanceInfo` then
`ProcessCheckEnteringComplg`, and the next thing the client does is open
`MenuSearching`. `CMD_GET_MYCLUB_VSCOM_OPPONENT` is sent by that menu, not by a
process node.

## How the cause was found

Tags: READ (decompiled from `pes2019.dump`, image base `0x140000000`),
OBSERVED (gate log or client under gdb).

- The client sent `CMD_GET_MAINTENANCE_INFO` and `CMD_GET_COMPLG_MYENTRY_COMPEID`
  (`is_myclub` YES, answered `compe_id` 0), then exited with no dialog and no
  `CMD_GET_MYCLUB_VSCOM_OPPONENT`. Those two replies are correct: `compe_id` 0
  takes the `proceed` edge for a player in no competition.
- Breakpoints on the VS COM flow nodes were never hit. Breakpoints on ntdll
  `NtTerminateProcess` showed the exit is `0xC0000005`, an unhandled access
  violation, from the HTTP worker thread (`0x14e878fa0`, log string
  `NclHttpThread start.`), not the flow thread.
- A SIGSEGV catch showed `ucrtbase` `memmove` with source `0xfffffffffffffffe`,
  length 1, called from `0x144ef8823`, which is `std::string::assign` in
  `0x144ef8720-0x144ef884d`. The call comes from the reply decoder `0x14e86e910`.

## The fault explained: the avatar reply `{}` is read as MessagePack (2026-10-21)

**Cause.** The crash is not in the MYENTRY reply and not in any VS COM data.
Right after the MYENTRY reply the client requests `/avatar/service/AVATAR`
(OBSERVED in the gate log, all three runs at 10:09, 10:14 and 10:19, 0.6 s
before the client closes its connection). This server answers a player with
no avatar `HttpResponse::json(200, "{}")` (`avatar()` and the
advertised-endpoint fallback in `crates/pes-service-gate/src/assets.rs`). PES
2019 reads every HTTP reply as MessagePack, and `{` is `0x7b`, a positive
fixint, so the body decodes as the integer 123 followed by one extra byte.

**READ (dump, Ghidra):**

- The return address `0x144ef8823` is inside `0x144ef8720-0x144ef884d`,
  `std::string::assign(const char*, size_t)`, reached through the jump thunk
  `0x1404b95c0`. Its `memmove` source is the pointer argument, so the string
  was assigned from `{ptr=-2, len=1}`.
- The two format globals `0x1431058e0` and `0x1431058e4` (read by
  `0x14e873dc0`, `0x14e874be0`; set by `0x1416f7e00`, `0x1416f7e20`) are both
  set to 1 at start-up by the init at `0x1493ba210` (call sites `0x1493ba25b`,
  `0x1493ba265`). `0x14e86be00` (the body parser called from the response
  handler `0x14e87ade0`) takes format 1 to be MessagePack and copies the body
  into the result object before calling its decoder.
- The decoder is `0x14e86e910` (msgid, rqid, result keys at `0x142607778`,
  `0x142607780`, `0x142607788`; sibling `0x14e86e520`). It unpacks the body
  with `0x141a14b20` and then walks `size * 0x30` bytes of "map entries" from
  the root object's pointer field **without checking that the root is a map**.
  `0x141a14b20` writes its output object only when the unpack returns
  success or extra-bytes, so with a non-map root the walker follows whatever
  the object's pointer word holds.
- Frame match: the destination `0x302efb80` is `rsp+0xd0` of the caller, which
  is exactly the `lea rcx,[rbp+7]` string at the call `0x14e86e9d1` in
  `0x14e86e910` (frame `0x128` below the entry rsp).

**OBSERVED, confirming the body:** the trace stack words
`0x6fff00000002, 0x7b, 0x302efc60` are a `msgpack_object` (type 2 =
positive integer, value `0x7b`, third word a stack address). The walker
therefore ran 123 entries of 0x30 bytes over the thread's own stack, found a
stale `size 1` / `0xfffffffffffffffe` (the EH state sentinel every function
stores in its frame) pair, and used it as a key string.

**Fix (OBSERVED outcome).** PES 2019 and PES 2020 (`msgpack_older_generation`
in `crates/pes-service-gate/src/assets.rs`) answer an empty HTTP reply with the
single byte `0x80`, MessagePack's empty map, as `application/octet-stream`.
The two bytes of `{}` must not be sent: PES 2019 reads every HTTP reply as
MessagePack. A full `NOERR` reply with `avatar_data_size` 0 is not the answer;
PES 2017 exits on that. After the change VS COM reaches the opponent request,
side select, both line-ups and a match in play (`docs/titles.md` PES 2019,
`docs/coverage.md`).
