# PES 2009: what makes the client send 0x4410, 0x4420 and 0x43b0

Question: which player action makes the retail client send `0x4410` and
`0x4420`, which no two-client run has produced (room Player Settings, team
select, kick-off, 90 minutes, extra time, pause and Match Details all sent
neither), and what is `0x43b0`, which pausing does send.

Answer in one line: neither `0x4410` nor `0x4420` is sent by a player action.
Both are sent from the client's peer-to-peer layer when it sees a connectivity
event for another player during a match: a peer that has been silent for more
than 10 seconds, a peer that has been retried too often, or a peer joining.
The "demo chat" label is a guess from three source file names and does not fit
the code.

All addresses are in `pes2009.exe` (image base 0x400000). READ means taken from
the decompiled function; INFERRED means a reading of what READ code implies.

## The senders

READ:

- `0xd09050` builds `0x4410` (a byte and eight entries of a `u32` and four raw
  bytes, 65 bytes). Its only caller is `0xd266c0`, which calls the transport
  send `0xd13230`.
- `0xd08fd0` builds `0x4420` (a `u32`). Its only caller is `0xd264a0`, called
  only from `0xd37b50`.
- `0xd266c0` is called only from the facade `0xd3bee0`. `0xd3bee0` is called
  only from six scene event handlers (below).
- `0xd37b50` (the `0x4420` facade) is called from the same six handlers, always
  immediately before `0xd3bee0`.
- When the session byte at `+0x61025` is 1 (a quick match) the same functions
  send the `0x6101` and `0x6102` twins instead (`0xd263e0`, `0xd26560`).

## Who calls them

READ: six handlers, two scene classes with the same logic, selected by
`0xd4c060` (scene state at `+0x140`) and `0xd9c340` (state at `+0x144`),
themselves called from the scene event methods `0xd4c210` (vtable slot
`0x1007520`) and `0xd9c4e0` (slot `0x10018f8`):

| Handler | Scene state |
|---|---|
| `0xd4ad20` | 0x19 |
| `0xd4aec0` | 0x18 |
| `0xd4b540` | 0x17 |
| `0xd9b0a0`, `0xd9b230`, `0xd9ba00` | the same three states in the second class |

Each handler reacts to three scene events:

- `0x5000007` and `0x500000b`: if the online session object (`0x163f40c`) exists
  and the event's index bit (event word 4, below 32) is not yet set in the
  scene's `+0x138` mask, send `0x4420` with a `u32` taken from the event
  (`0x216fff0` result `+0x10`, or 0), then `0x4410` through `0xd3bee0`, then set
  the bit. One report per index per scene.
- `0x5000008` (itself produced from `0x500000e` by `0xd4c210`/`0xd9c4e0`): if
  the match-finished flag `0x163f3a5` is 0 and event word 4 is below 3, send
  `0x4420` with the `u32` in event word 6, then call `0xd3a810`, which sends
  `0x437b` (the room leave-style request) through `0xd25230`.

## Where those scene events come from

READ: `0xcf5930` drains the peer-to-peer event queue (`0xcf2680`) and maps a
queue event type to a scene event:

| Queue type | Scene event | Producer (READ) |
|---|---|---|
| 7 | `0x5000007` | `0xcf2be0`: a peer's last receive time is more than 10000 ms old, only when the network state at `+0x1a8` is 5 or higher. Also calls `0xcf40b0`. |
| 3 | `0x500000b` | `0xe72f00` (a peer-state message whose flag byte is non-zero) and `0xcf40b0` |
| 9 | `0x500000e` | `0xe72c60`: the slot holding role 1 (the host) is reported gone, with its id |
| 11 (0xb) | none in this map | `0xcf2ff0`: resend count to a peer exceeded |

Queue type 2 (flag byte zero in `0xe72f00`, a peer leaving) and the others map
to different scene events that these handlers do not act on.

INFERRED: the trigger is therefore a peer connectivity change reaching the
client during a match, not a button. The facade `0xd3bee0` supports this. It
builds the `0x4410` body from the peer table at `session + 0x4960` (slots 1 to
4, stride 0x138): for each peer whose last-heard time (`+0xfc`) is under 10001
ms it records the peer's id (`+0x60`) and a byte for which side it is on (bit
30 of `+0x11c`). That is a "who I can still hear" report. It is sent only if the
local role byte (`session + 0x48c0`) is 1 (host), or the host record is stale,
or neither side has a fresh peer, and `session + 0x61026` is not 1.
It also needs the mode word `session + 0x61038` in 0 to 2 and a live session
table at `+0x5f190`.

On a healthy two-client match no peer goes quiet, so none of these events
fire. That matches the observation.

## Trigger that was run

The reading above predicted (INFERRED) that a client stopped for more than 10
seconds would make the other client raise queue type 7 and send `0x4420` then
`0x4410`. The run falsified it (OBSERVED 2026-10-21, two clients, one frozen
for 25 s mid-match): both clients sent only the lag-out `0x437b`, which the
server acknowledged, and showed "Connection to player lost. Cancelling
match."; neither sent `0x4410` or `0x4420` (`docs/coverage.md`). A match played
to a stored draw also sent neither. What does raise them is not known.

There is no pad button, replay screen or quick-message key involved on this
path. The strings `olDemoChat`, `olDemoReady`, `olDemoChatPlayerStatus`,
`olFlowDemochatEdit.cpp` and `DDemoChat.cpp` exist in the image but have no
code or data references in the decompile project, so their link to these
senders is unproven. `olDemoChatPlayerStatus` plausibly names the `0x4410`
status report.

Consequence for the server (INFERRED): relaying the `0x4410` body to the
other room occupants as `0x4412` forwards a connectivity report that
describes the sender's view of the peers. Whether the receivers want it is
unknown; the client parser `0xd068c0` reads it as the same shape. Answering
`0x4411` and `0x4421` with a status is what the table shows the client reads.

## 0x43b0

READ: `0x43b0` has no body. `0xd259a0(id)` writes a header with the id and an
empty payload (flag word 2) and sends it. `0xd3c330` calls it with `0x43b0`
when the session byte at `+0x61025` is not 1, and with `0x60b3` for a quick
match. It requires the net object byte `+0x48c0` to be 1 (host or room owner)
and the session table at `+0x5f190`. Its only caller is the script native
`0xe741f0` (which also requires `0x163f40c`), reached from `0x9ebe70`. This is
the native the pause menu runs, which agrees with the observed `0x43b0` on
pausing.

READ: there is no `0x43b1` or `0x60b4` row in the client's receive table
(`corpus/pes2009/reference/message-table.txt`), so the client has no parser
for a reply.
INFERRED: the request needs no reply; the default status answer already sent
is harmless. Only the owner (role 1) sends it, so a non-owner pausing sends
nothing.
