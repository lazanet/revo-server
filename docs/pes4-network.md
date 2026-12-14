# PES4: the network mode, read from the client

Pro Evolution Soccer 4 (PC) was read statically on 2026-10-05 from the install
at `~/Desktop/PES4/Pro Evolution Soccer 4`, with `objdump` and the headless
Ghidra pipeline (`tools/ghidra/`). The game has since been run: two clients were played to a match end through the seat page (OBSERVED, `docs/coverage.md`). Every
address is a virtual address in this `PES4.exe` (image base 0x400000, not
relocatable). Labels: **READ** is read from the code at the address given,
**INFERRED** is concluded from what was read with no run to check it,
**CHOSEN** is this project's decision.

## The executable

- **Version 1.10** (READ). The window title string at 0x9a54b8 is
  `Pro Evolution Soccer 4 Ver 1.10`, the PE timestamp is 2004-11-25, and
  `dat\patch1_10\para_we8.bin` and `pd_data_license.bin` (2004-11-26) are
  present, which is the file the recorded session tested for. Window class
  `{C1B99C5F-9B3F-42d3-A0BF-FF1AD185A485}` at 0x9a5490.
- **Not packed** (READ): `.text` 0x401000-0x9a5000, entropy 6.78, so the file
  on disk is readable directly; no dump is needed.
- **The entry point may be patched by a third-party loader** (READ).
  `AddressOfEntryPoint` 0x9a4fe0 pushes a library name, calls `LoadLibraryA`
  and jumps to the original CRT entry at 0x8ed506. Only the entry stub changed,
  so code and data addresses are those of the retail 1.10 executable
  (INFERRED).
- **One instance per install** (READ, 0x401865-0x4018e8).
  `CreateMutexA(NULL, TRUE, "0B2D6CCA-94DA-456e-84FB-33571DD4FDAE")`; on
  `ERROR_ALREADY_EXISTS` the game refuses to start while a window titled
  `Settings` exists, otherwise finds the running game's window by its class
  and title, restores it and exits. Two clients on one computer therefore need
  separate installs, or a hook that renames the mutex.

## Registry

`PES4.exe` reads one key, `HKEY_LOCAL_MACHINE\SOFTWARE\KONAMI\PES4` (READ,
`RegOpenKeyExA` at 0x4022c8 and 0x40234d, `KEY_READ`):

| Value | Type | Read at | What the game does with it |
|-|-|-|-|
| `installdir` | REG_SZ | 0x402f20 | `SetCurrentDirectoryA` to it (trailing `\` or `/` removed), and the settings path is `installdir + "settings.dat"` with no separator added. Missing key: the executable's folder plus `\`. |
| `lang_e`, `lang_f`, `lang_g`, `lang_i`, `lang_s` | REG_DWORD | 0x4023b0 | Index 0-4; a language is available when the value exists and is not zero. |

The other registry calls are library code, not configuration: D3DX reads
`SOFTWARE\Microsoft\Direct3D` (0x90d026-0x90d27b), and DirectShow's base-class
debug code opens `SOFTWARE\Debug\<module>` for `TIMING`/`TIMEOUT` (0x43b470,
0x43bb10).

`PES_04_Registry_Fix.reg` writes the key under `Wow6432Node` with
`installdir` and `installfrom` both `..\Pro Evolution Soccer 4` and the five
`lang_*` values 1. No executable in the install contains the string
`installfrom` (READ, strings of `PES4.exe` and `settings.exe`), so
nothing reads it. The relative `installdir` without a trailing backslash puts
`settings.dat` in the install's parent folder as `Pro Evolution Soccer
4settings.dat` (INFERRED from the path handling at 0x402f20 and 0x403280).
`tools/pes4/pes-dnshook.toml.example` answers the key from the hook, with
`installdir = "%GAME_DIR%"`, which carries the trailing backslash.

`settings.exe` (the separate options program) imports `DINPUT8` too, reads
the same key and `installdir`, and edits `settings.dat`, including a field
labelled `UDP Port (default : %d)` (READ, its strings).

## What the network mode is

One mode, peer to peer over **UDP only**, two players: one hosts, one joins.
There is no server, lobby, account or ranking anywhere in the client.

- **UDP only** (READ). The `WS2_32` imports, all by ordinal, are `bind` (2),
  `WSACleanup` (116), `setsockopt` (21), `inet_addr` (11), `recvfrom` (17),
  `ioctlsocket` (10), `socket` (23), `inet_ntoa` (12), `gethostname` (57),
  `gethostbyname` (52), `WSAStartup` (115), `sendto` (20), `htons` (9) and
  `closesocket` (3), IAT 0x9a5360-0x9a5394. No `connect`, `listen`, `accept`,
  `send` or `recv`; no `wsock32`, no DirectPlay (`dplayx`/`dpnet`), and no
  `GetProcAddress` route to either was found among the strings. Every socket is
  `socket(AF_INET, SOCK_DGRAM, 0)` (0x8c9ae0, 0x8c9bd0).
- **Two players** (READ). The session's player table at 0x232c6a8 has two
  entries of 0x6c bytes; a third join is answered "Member full" (0x452d00).
- **The joiner's screen** (READ, state machine 0x40d9a0) lists hosts found on
  the LAN (a search is started by a button, 0x40d230 case 8, which runs the
  discovery thread 0x414740), and a second button opens the Direct IP editor
  (state 0x28, 0x40c5e0). Either way the target becomes a dotted string at
  0x202e768 (from a list entry at 0x40d680, or from `inet_ntoa` of the
  editor's value at 0x40d700), and the join starts at state 2.
- **Gate** (READ, 0x603642 -> 0x4147d0). Before entering the mode the menu
  calls `InternetGetConnectedState`: a modem connection is refused with
  message 300, no connection with message 200, a LAN or proxy connection
  passes. This is the only `WININET` import; nothing in the image opens a URL.
  What the platform's `wininet` answers is for the first run to show.
- A second, developer-flavoured path exists (`network_select.c`, `SERVER` /
  `CLIENT`, default address `133.221.000.000`, 0x92ac60, called from
  0x56f509). Whether a retail player can reach it is not established.

### Ports and sockets

| Socket | Where | Bound | Port | Used for |
|-|-|-|-|-|
| Host game socket | 0x8c63f0 -> 0x8c9bd0, handle at 0xac8ecc | `INADDR_ANY` | the game port | every host send and receive, discovery replies, join replies from the game socket |
| Joiner game socket | 0x8c66e0 -> 0x8c9ae0, kept at 0xac8ecc after the join | not bound (ephemeral) | n/a | join requests, then all joiner traffic, always to `host:game port` |
| Discovery socket | 0x8c6530 | not bound | n/a | one broadcast and two seconds of replies |
| Accept / decline socket | 0x40e220, 0x40e2d0 | not bound | n/a | the host's answer to a queued join, sent once and closed |

All are non-blocking (`ioctlsocket(FIONBIO, 1)`), polled from the main loop
(0x8c7340, called from 0x56e970).

**The game port** (READ). The u16 at 0xac8ec8 starts as 4567 in `.data` and is
overwritten once at startup (0x4019d0, `FUN_008c6340` at 0x401ac8) from
`settings.dat` offset 0x30c, whose default is **5739** (0x166b, written by the
defaults routine at 0x402757). It is read only at startup, so changing it while
the game runs means writing 0xac8ec8. Only the host binds it; a joiner never
binds, so two clients do not collide on the port (INFERRED).
PES6's clients were also seen on UDP 5739/5740 (`STATUS.md`), and the recorded session's
own file transfer used TCP 5739 (`docs/pes4-network.md`); the numbers
coincide, the transports do not.

**Broadcast** (READ, 0x8c6530). LAN discovery sets `SO_BROADCAST` (the only
`setsockopt` in the image, 0x8c65c2) and sends one 24-byte request to
`255.255.255.255:<game port>` (`inet_addr` of the string at 0x9de39c), then
keeps every 136-byte reply that arrives within 2000 ms. A reply whose source
address equals the machine's own (`gethostname` then the last address of
`gethostbyname`, 0x414610) is dropped as "my ip found. skip!" (0x414670), so a
host on the same computer as the joiner never appears in its LAN list
(INFERRED); Direct IP to 127.0.0.1 reaches it.

**No host names** (READ). The join target is always a dotted string;
`0x8c9ab0` tries `inet_addr` and only falls back to `gethostbyname` for a name,
which the menus never produce. `tools/dnshook`'s name redirection has nothing
to act on in PES4.

### The packet

Every datagram except two raw replies starts with a 16-byte header
(little-endian, READ from the builder 0x8c6aa0 and the join request 0x8c66e0):

| Offset | Size | Field |
|-|-|-|
| 0 | u16 | destination: 999 the host, 0xffff every player (host only), else a player id |
| 2 | u16 | source player id (0 before a join is accepted) |
| 4 | u32 | sequence, incremented per message, 0 skipped |
| 8 | i16 | sum of the payload bytes as signed chars (computed before ciphering) |
| 10 | u16 | flags: 1 reliable (acked, resent), 2 acknowledgement, 4 enciphered in 8-byte blocks with a key from game text resource 0x389002f, 8 compressed |
| 12 | u32 | payload length |
| 16 | | payload, starting with a u16 message type |

The receiver (0x8c6c40, buffer 0x800) deciphers and decompresses in place.
Reliable messages are kept in a 32-slot queue (0x232d7a8) and resent every
3000 ms; after the fourth send the player is treated as lost (0x8c70e0). An
acknowledgement is the header alone with flag 2 and the ids swapped (0x8c6bc0).

**Who a packet is accepted from** (READ, 0x8c6cf0). The checksum must match.
Types 0-4 are accepted from anyone. Types 5 and up must come from a player in
the table, and the datagram's **source IPv4** must equal that player's
recorded address; the port is not compared. On the joiner the host's entry
(id 1) is forced to the address the joiner dialled (0x232c69c) before the
comparison, so **every host packet must arrive from the IP the joiner typed**.
On the host, the joiner's recorded address is the source of its join request.

Message types are dispatched through a 38-entry table at 0xa05920 (handler
0x454aa0). The session-level ones, read:

| Type | Direction | Handler / sender | Body |
|-|-|-|-|
| 0 | joiner -> broadcast | 0x8c6530 / 0x4529b0 | discovery: u16 0, u16 0, u32 version 2; the host answers only while hosting and while no join waits for its player's answer (0x232c660, set to 1 at 0x40f1c4) |
| 1 | host -> all, every 5000 ms, reliable | 0x8c7250 | keepalive; echoed back as type 2 with the sender's id |
| 2 | joiner -> host | 0x452a40 / 0x452ac0 | keepalive answer, carries the original time for a latency figure |
| 3 | joiner -> host | 0x8c66e0 / 0x452d00 | join request, below |
| 4 | host -> joiner, raw | 0x452d00, 0x40e220, 0x40e2d0 | join reply, below |
| 5 | host -> all | 0x8c6f50 / 0x452f30 | the member list: two 32-byte names, two u32 IPv4 addresses, two ids, two ready bytes |
| 6, 7 | joiner -> host -> joiner | 0x452e70 | leave and its answer |
| 8 | either | 0x8c6d80 | chat, 512 characters |
| 9 | host -> joiner | 0x452fe0 | match settings |
| 0x0a-0x25 | | table at 0xa05920 | match traffic, not read |

**Discovery reply** (READ, 0x4529b0): 136 bytes with no header, sent from the
host's game socket. The first 128 bytes are the host's name (0x232da28, set
from the player name when hosting); the joiner writes the reply's source
address over bytes 128-131 itself (0x8c6530) and lists it.

**Join request** (READ, 0x8c66e0): 64 bytes, header to 999 with a 48-byte
payload: u16 3, u16 0, u32 0, u32 version 2 (0x40b620 returns 2), u32 queue
flag, 32-byte name. Sent every 3000 ms; 3 attempts when the flag is 0, 99
(about five minutes) from the menu, which sets the flag to 1.

**Join reply** (READ, 0x452d00): 84 bytes with no header: u16 4, u16 result,
i32 the joiner's id, two 32-byte names, **two u32 IPv4 addresses**, two i16
ids. Results: 1 accepted, 2 already joined (the joiner treats 1 and 2 alike),
4 bad version, 6 declined. A join with the queue flag set is not answered at
once: the host stores its source address and body (0x452c40, kept at
0x223fd3c), copies them out at 0x40f1b8 and asks its player (INFERRED that
this is a prompt; the screen was not read). Accepting (0x40e220) registers the joiner with
that address and sends 4/1; declining (0x40e2d0) sends 4/6 and stops hosting.
**Both are sent from a new, unbound socket** (0x8c9ae0), so the source port
is not the game port. The joiner reads the reply on its own socket without
checking where it came from.

### Addresses inside payloads

Two payloads carry IPv4 addresses: the join reply (type 4) and the member list
(type 5). Each lists both players: the host as 0xffffffff (0x8c64a0) and the
joiner as the source address the host saw. The joiner copies the list into
its table (0x452f30), and the only reader of a table address found is the
source check above, which replaces the host's with the dialled address
(READ for both functions). So a relay that keeps each side's view of the other
constant does not need to rewrite payloads (INFERRED; types 0x0a-0x25 were not
read, and the first run should confirm no other reader exists).

### Timing

READ, 0x8c7290 and 0x8c7010: the host sends a keepalive every 5000 ms. A
joiner that hears nothing for 10 s marks the link as interrupted, and at
20 s disconnects. The host marks a player lost 10 s after its last answer.
Reliable messages give up after four sends 3000 ms apart. How the match
itself tolerates internet latency is not read.

Observed 2026-10-07, through the relay: with the joiner's process killed in
a match, the host played on alone and showed "Disconnected from opponent."
30 to 40 s later, then returned to Mode select with no result. The joiner,
started again with the same launch line, was handed the same relay end, but
its new game socket sends from a new ephemeral port (table above), and the
relay dropped it (`rejected` rose) because the joiner's side was still
latched to the dead socket; the host's punches kept the pair from being
reclaimed. `pes-relay` now lets a side with an expected address relatch to
a new source once the latched one has been quiet for 15 s
(`DEFAULT_RELATCH_AFTER`, CHOSEN: three keepalive periods). The host binds
5739 again when it hosts again, so its side needs no relatch. Checked the
same day: a joiner killed mid-match and started again with its launch line
was relatched (`relay side relatched` in the gate log) and played a new
match with the host after it challenged again.

A declined challenge (observed): the joiner shows "Your challenge was
refused."; the host's hook rerouted the `result 6` reply, the host closed its
game socket, bound 5739 again and went on waiting for a challenge.

## Direct IP target, player name and port: `settings.dat` and memory

`settings.dat` is read whole at startup (0x403280) and must be exactly 0x390
(912) bytes with a valid checksum, or the defaults (0x4025f0) are used. It is
written back when the Direct IP editor is confirmed (0x40c5e0 case 3 ->
0x4033c0). READ throughout:

| Offset | Size | Field | Default |
|-|-|-|-|
| 0x000 | u16 | format, 2 | 2 |
| 0x002 | u16 | checksum: the sum of bytes 0x004-0x38f as unsigned bytes, modulo 0x10000 (0x401f30) | |
| 0x2cc | u32 | Direct IP address, first octet in the lowest byte (network order) | 128.128.128.128 |
| 0x30c | u32 | game UDP port; the low 16 bits are used | 5739 |
| 0x310 | 64 bytes | player name, NUL-ended | `GetUserNameA` (16-byte buffer), else `GetComputerNameA`, else `unknown`; any byte with the top bit set becomes `?` |
| 0x350 | 64 bytes | font name | `MS UI Gothic` |

The name reaches the wire as 31 characters (`strncpy` with 0x1f into the
player table, 0x8c64a0 and 0x8c6240); a host whose name is empty is
`HOSTUSER`, a joiner's `CLIENTUSER`.

This settles the recorded session's open points (`docs/pes4-network.md`): the
checksum's range is bytes 4 to the end, and a patch by byte differences is
exactly right for it.

Memory, this executable (READ):

| Address | What |
|-|-|
| 0x00c1ada8 | the `settings.dat` image (0x390 bytes) |
| 0x00c1b074 | its Direct IP field (image + 0x2cc); the editor loads from it (0x40c230) and saves to it (0x4025c0) |
| 0x00c1b0b4 | its port field (image + 0x30c), read once at startup |
| 0x00c1b0b8 | its name field (image + 0x310) |
| 0x020242a8 | the Direct IP editor's working value, formatted with `%3d.%3d.%3d.%3d` |
| 0x0202e768 | the join target as a dotted string, handed to the session start |
| 0x00ac8ec8 | the live game port (u16) |
| 0x0232c69c | the host address a joiner resolved and sends to |
| 0x0202f0e0 | the host's own name in the session (written at 0x40e120) |
| 0x0202efc0, 0x0202efa0 | on the host, the queued joiner's name and source address, used by the accept at 0x40e220 |

0x00c1b074 and 0x020242a8 are exactly the two addresses the recorded session wrote for
1.10, and their roles are now read: the saved setting and the editor's working
value. Writing 0x00c1b074 before the player opens the Direct IP editor is
enough; the editor starts from it. The names the recorded session read at 0x0202f0e0
and 0x0202efc0 are the two players' network names, host first (READ for the
host's; the joiner's is the name the accept registers).

## What this means for the hook and the relay

The audit's plan (`docs/coverage.md`, PES4) holds, and is smaller
than feared: plain Winsock, UDP, one port, no DirectPlay, and no address in
any payload that needs rewriting (INFERRED as above). Concretely, for
`tools/dnshook` (all `WS2_32` imports are by ordinal, which `hook.rs` already
patches, as it does for PES 2017):

- `bind` (ordinal 2): the host's game socket is the one bound to the game
  port; remember it.
- `sendto` (ordinal 20): a destination in the virtual range is replaced with
  the peer's real endpoint (direct, or a relay socket). A datagram to a
  virtual peer from **any other socket** (the accept and decline replies at
  0x40e220 and 0x40e2d0) is sent through the game socket instead, so the peer
  and the relay see one source. A broadcast to `255.255.255.255:<game port>`
  is the virtual LAN's hook, if one is wanted.
- `recvfrom` (ordinal 17): a source that is a mapped real endpoint is
  reported as the peer's virtual address and the game port, which keeps the
  source check (0x8c6cf0) satisfied on both sides; control datagrams (STUN
  answers, hole-punch probes) are consumed and never returned to the game.
- `socket` (23) and `closesocket` (3): track which socket is the game's (on a
  joiner, the one whose first datagram goes to the virtual host).
- The Direct IP target: write the virtual address into `settings.dat` 0x2cc
  before start (checksum at 2 recomputed), or into 0x00c1b074 at run time.

Two simpler steps are available before that:

- **Relay only, no virtual addresses.** The joiner types (or the hook writes)
  the relay's address, and its port moves to the relay socket's with the
  existing `ports` support in `ports_hooks.rs` or by writing 0xac8ec8 /
  `settings.dat` 0x30c (which a joiner only uses to dial). The joiner then
  needs no new hook code. The host's hook sends one datagram from the game
  socket to the relay's host-side socket, which latches the host's NAT mapping
  in `pes-relay` and opens the host's NAT, and reroutes the accept reply
  through the game socket as above; without that reroute `pes-relay` drops the
  reply, because it comes from a port the relay did not latch.
- **Two instances**, the first live run: separate installs,
  Direct IP 127.0.0.1, no hook needed.

## Step one, built: relay only (2026-10-05, since run on retail clients)

The design is CHOSEN; every address it relies on is READ above.

**Server: a pairing service with a relay of its own** (`[pes4]` in the server
config, `crates/pes-relay/src/rendezvous.rs`). One UDP port answers a
one-datagram text protocol: `PAIR1 host <code>` or `PAIR1 join <code>`, answered
`PAIR1 wait` until both sides of a code have asked, then `PAIR1 relay
<ip>:<port>`, each side its own end of one `pes-relay` pair (the host the end
it sees the joiner at, the joiner the end it dials). The pair is allocated
expecting each side from the address it asked from (`expect_source`, on by
default). A paired code answers the same ends while the pair lives, refuses
any other address, and pairs afresh once the relay reclaims the pair. Codes
are the smallest agreement that works before a lobby exists; the lobby on
the panel (step two, below) hands them out. Chosen over the web panel's
HTTP because the hook already speaks UDP and the panel's routes are
synchronous and session-bound; chosen over the gate because PES4 has none.

**Hook** (`tools/dnshook/src/pes4.rs`, `pes4_hooks.rs`, `[pes4]` in
`pes-dnshook.toml`, `tools/pes4/pes-dnshook.toml.example`). Applies to
`PES4.exe` only (`settings.exe` imports DINPUT8 too). `DNSHOOK_PES4_ROLE` and
`DNSHOOK_PES4_CODE` win over the file. A thread asks the pairing service
every 2 s until paired and every 15 s after.

- Join: from `DllMain`, before the game reads `settings.dat` (0x403280), the
  Direct IP at 0x2cc is set to `direct_ip` (default: the pairing service's
  address) and the checksum at 2 recomputed. A file that is missing or not
  912 bytes is left alone and logged. `sendto` to `direct_ip:game_port` goes
  to the joiner end once paired; `recvfrom` reports the joiner end as
  `direct_ip:game_port`, so the source check at 0x8c6cf0 holds whatever the
  relay's address is. `direct_ip` can therefore be any IPv4, and an
  unroutable one proves the relay carried the traffic.
- Host: `bind` remembers the socket bound to `game_port`; `closesocket`
  forgets it. The thread sends a 12-byte punch (`PES4 PUNCH\0\0`, shorter than
  any game datagram) from that socket to the host end whenever the game
  socket has been quiet for 10 s, which latches the host in the relay and
  keeps its NAT open; the game's own 5 s keepalive stops it once a joiner is
  connected. A `sendto` to the host end from any other socket (the accept
  and decline replies, 0x40e220 and 0x40e2d0) is sent through the game socket.
- Both: `recvfrom` drops a punch (the relay forwards one to a latched joiner).
  The four hooks are patched into the game's modules only and fall through
  to the `ports` moves for everything else.

**Tests.** `pes4.rs` (the `settings.dat` writer and checksum, the joiner's
address map, the table and its environment overrides), `rendezvous.rs`
(protocol and pairing states), `crates/pes-relay/tests/pes4_pairing.rs` (two
simulated clients paired through the service with the hook's own encoder,
the join request through the relay, the accept from a fresh socket dropped
and then delivered through the game socket, the joiner seeing the host at the
dialled IPv4), `pes-server/tests/startup.rs` (the service binds and pairs).

**Not known until a run:** whether the platform passes the environment through
(it does for `DNSHOOK_STEAM_ID`), whether the host asks its player before
accepting (INFERRED), whether match traffic 0x0a-0x25 reads any address,
and how the match tolerates relay latency. The live plan is in `STATUS.md`.

## Step two, built: the lobby on the panel (2026-10-05)

The design is CHOSEN; nothing in it is read from the client. Code:
`crates/pes-server/src/web_pes4.rs`, the routes in `web.rs`'s `route`, and
a local client-run script.

The pairing service needs both players to name one code. The panel hands the
codes out, so nobody types one: it reuses the panel's accounts and sessions,
and is served only when `[pes4]` is enabled (404 otherwise).

| Route | Who | What |
|-|-|-|
| `GET /pes4` | signed in | your match (role, code, opponent, Leave), the hosted matches waiting for a joiner with a Join button each, or Host when you hold no seat; and a folded-away block with your seat address |
| `POST /pes4/host` | signed in, CSRF | host a match with a fresh 16-hex-digit code |
| `POST /pes4/join` | signed in, CSRF | take the free seat in match `match` |
| `POST /pes4/leave` | signed in, CSRF | a host leaving ends the match; a joiner leaving frees the seat and the match gets a new code |
| `GET /pes4/seat/<ticket>` | anyone with the ticket, no session | `role=`, `code=`, `server=`, `opponent=` lines; 404 for an unknown ticket or no seat |

One seat per account. A hosted match nobody joins is dropped after 30
minutes, a full one 3 hours after the join; at most 512 at once. The matches
are in memory and a restart empties the lobby; each account's ticket is kept
in the account table (`pes4_ticket`), so the seat address in a downloaded toml survives a restart.
A host waiting for a joiner has the page load itself again every ten
seconds. The ticket is per account and stable, so the seat address in a
downloaded toml serves every match. The pairing service is unchanged: a
panel code is just a code, and hand-typed codes still pair.

**The player's flow, end to end (step three, 2026-10-08):**

1. Once: the "PES4" download button on the account page. The zip's root
   holds `dinput8.dll`, a `README.txt` and a
   `pes-dnshook.toml` whose `[pes4]` table is
   `seat = "http://<panel>/pes4/seat/<ticket>"`, `game_port` and `direct_ip`
   (the pairing service's IPv4 address), written per account by
   `game_files.rs`. Extract it next to `PES4.exe`. Download again after
   resetting the seat.
2. One player presses Host on `/pes4`. The other sees the host's name under
   "Waiting to play" and presses Join. Both pages show the role and the code.
3. Each starts PES4 as usual. At start the hook reads the seat for the role,
   code and pairing service (the table may name them too; the environment
   variables `DNSHOOK_PES4_ROLE`, `_CODE`, `_SERVER` and `_SEAT` win over the
   table). A seat that answers 404 (no match yet) does not stop the game: the
   hook logs `no match on the panel for this player yet (404)` and asks again
   every 2 s until a match exists. The joiner's `settings.dat` Direct IP is
   written from the table's `direct_ip` before the game reads the file, for
   either role since the role may not be known yet.
4. In the game: the host enters the network mode and hosts; the joiner opens
   Direct IP, confirms the address, and joins. From here it is step one: the
   hooks pair at the service and the relay carries the match.
5. Leave on the page when done, or let the match expire. When the joiner
   leaves and someone else joins, the match gets a new code; the hook reads the
   seat every 15 s once it has all three values, and a host whose game is
   running follows the new code.

Developers working from a checkout can use a local client-run script <seat-url> a|b`,
which passes the seat in the environment to `run-hooked.sh`.

**Checked on retail clients, 2026-10-08** (observed, two PES4 1.10 instances, a copy of the install each with the downloaded zip's PES4 folder
extracted over it, no environment variable set). The first game was started
before any match: its hook log read `no match on the panel for this player yet
(404); the game runs`, and after Host was pressed on the panel `the panel's
seat names the host role`, the pairing service, and the code, then `waiting for
the other player`. The second game's hook read the join role and the same code
from its own seat and both were paired by the service (relay ends 41120 and
41055). When the joiner left on the panel the host's hook followed the
match's new code within 15 s. The menus of the game were not driven in this
run; the match itself is unchanged from the 2026-10-07 run below.

**Tests.** `web_pes4.rs` (seats, joins, leaving, expiry, tickets, the
launcher's text), `web.rs` (the page only with `[pes4]`, sign-in and CSRF
required, two accounts meeting on the page and their seats' role and code
pairing at a `Rendezvous`, the seat address in a copy field, the zip's PES4 toml). Checked on a
running server binary (debug build, own ports, 2026-10-05): two accounts
registered, hosted and joined over HTTP, both tickets answered the same code,
`play.sh -n` printed the two commands, and the two `PAIR1` requests with that
code were paired by the service.

**Run with two retail clients, 2026-10-07** (observed). Two new accounts
registered and signed in over HTTP; one pressed Host, the other Join, and
both pages showed code `c421ddccf429c43d`. Each game was started with its
own launch line (`play.sh <seat-url> a`, `... b`); the toml's `[pes4]` table
held only `direct_ip`, so the code and the pairing service reached the hook
from the launch line alone (`DNSHOOK_PES4_SERVER` included). The hooks
paired, the joiner's Direct IP showed 192.0.2.1, the host accepted the
challenge, and the two clients played a five-minute match to its end in
sync: 0-0 after extra time, Greece won the shootout 1-0 on both screens.
6.2 MB host to joiner and 1.6 MB back through the relay, `rejected=0`.
"Play again with the same teams" started a second match in sync on the same
pair. Session chat (F10) carried messages both ways. Found on the way: the
launch line overflowed its card (now a copy field) and the page said "1
matches".

