<!-- Read statically from a dump of the running PES 2013 client (base 0x400000), 2026-09-26. Decompiles referenced by name (p2p-*.c, ms*.c, su*.c) were scratch output of tools/ghidra/decompile and are not kept; every address can be decompiled again. -->
# PES 2013 match setup after the entry gate, read from the client

Source: `pes13-online.bin` (base 0x400000). OBSERVED = read from code at the named address.
INFERRED = follows from code, one link not read end to end. Decompiles: `su1.c` .. `su14.c`.

## Scene tree (OBSERVED)

- Room scene (vtable 0x1422838, update 0x5ddef0, handler 0x5dd760) runs child scene id 0x84.
- Scene 0x84 = match container, factory 0x5f7d10 (dispatcher 0x5c5b10, byte table 0x5c6734
  index 5), ctor 0x5f73f0, vtable 0x1427f10, second base at +0x188 (vtable 0x1427f00).
  enter 0x5f6d80, exit 0x5f6e20, update 0x5f7e10, handler 0x5f8110, slot 44 = 0x5f7570.
  Children: +0x864 = scene 0x841 (factory 0x601400), +0x868 = 0 (from 0x5f7d10),
  +0x86c = 0x842.
- Update 0x5f7e10 (+0x139): 0 run 0x841 (0x57bc10: child result 3 -> 1, 4 -> 4; on 4 and
  `[0x16e98f8] != 2` posts in-game event 7 = CMD_SEND_ABNORMALEND); 1 run +0x868 or skip;
  2 -> 3; 3 run 0x5f7a50 each tick; 4 wait <= 20 s; 5 -> 0x65.
- 0x5f7a50 case 0 creates the match object +0x858 (0x5f6be0 -> 0xb48a50, vtable 0x149def0,
  handler 0xb4a210) and goes to case 1; case 1 calls 0x5f77f0 and 0x5f7980 every tick.

## Q1. The 4.7 s between the gate and CMD_SET_GAMEMEMBERENV

Scene 0x841 (vtable 0x142a330, update 0x6015d0, handler 0x600c40). OBSERVED:
- state 0: `+0x52e0 = now`; 1: sub-unit 0x64fbe0 (CMD_GET_COMPLETEDWINTEAMLIST, string ref
  0x64ff91); 2: 0x600d60; 3: 0x600bd0; 4: 0x600bf0; 5/6/7: request units +0x5150, +0x1d0,
  +0x2c8 (CMD_GET_PLAYERINFO etc.); 7 starts child 0x6009f0 -> 0x64edf0; 0xc waits for
  handler message 3; **0xe waits until `now - +0x52e0 > 5000` ms**, then 100 = done.
- 0x600d60 copies the Multiplayer layer's slots (object `[0x19e8648]`, 8 slots, stride 0x398,
  slot id byte at slot+0xb8) into the player table 0x16e9a00 (9 x 0xa8, 0x5844e0):
  record+0x44 = 2 if the slot exists else 0, +0x10 = slot+0x60, +8 = index, name, flags.
  It also stores the slot count (0x10d9c50) via 0x5849c0.
- Handler 0x600c40: messages 0x5000007/8/9/d/e/10/58 abort to state 9; 0x500000a/b set
  +0x52d8 (restart at state 1).

So the gap is a fixed 5000 ms minimum from 0x841's start (GET_COMPLETEDWINTEAMLIST at
t0+0.9 -> t0+5.9). No peer message and no TCP push is awaited. INFERRED: the child at state 7
is the side/team display that completes without input.

Match start: match-object slot 26 = 0xb49ba0 (runs after `++[0x18c6c40] > 3`) posts in-game
event 10 (0x10d59a0 -> CMD_SET_GAMEMEMBERENV, envlist built by 0x5c51b0) and event 11
(0x10d59b0 -> CMD_SET_GAMEMEMBER) in the same call, sets `[0x16e98e2] = 1` (match
running), stores HOME/AWAY leader slots `+0x17b/+0x17c = 0x584ca0(0/1)` (a slot whose
0x16e9a00 record has +0x44 == 2 and the side), and counts Multiplayer slots into +0x186.
In-game machine 0x6460f0 queue (0x645340 push, 0x6453a0 pop, 50 x 0x190 at 0x16ea1f0):
case 10 sends ENV only if `+0x64a` (`[0x19e8648]+0x48f8 == 1`) and room state != 3.

## Q2. The abandon

Dialog: "This Match will be abandoned as communications with other users have been lost."
= message id **0x01fa0030** (section 506 `Mdsl1W`, record 48, dt05_e entry 1). OBSERVED.

Raiser: **0x5f7120(reason)** on the container, one-shot (latches +0x8b0/+0x8c0). Table on its
stack, (msg, kind) per reason: 0 0x20f0057/8, 1 0x1fa0030/2, 2 0x20f0057/4, 3 0x1fa0038/5,
4 -/6, 5 0x1fb00d2/7, 6 0x1fa0030/2, 7 0x1fa0039/3, 8 0x1fa0030/2, 9 0x1fa0039/2,
10 0x1fa0039/2, 11 0x1fa0030/2, 12 [0x16ea1e4], 13 0x1fa000d/9, 14 0x2030040/9,
15 0x1fe0012/5, 16 0x1fe0013/5. It posts 0x5000058 (dialog) and **broadcasts 0x500005c**
(0x5f7280), then kind 2 -> in-game event 8 (CMD_SET_FORFEITEDGAMEEND when `[0x16ef019]==0`).

The withdrawal is a consequence, OBSERVED chain: 0x500005c has one poster (0x5f7120); room
handler 0x5dd760 sets room+0xa00 (0x5dd84f); room update 0x5ddef0 then runs unit +0x844
(ctor 0x61e9a0 = CMD_ENTRY_GAME entry=FALSE side=HOME). Then event 11 SET_GAMEMEMBER got
ERR_REFUSED; machine state 2 (result != NOERR, 0x589650) -> state 3 sends
CMD_SEND_ABNORMALEND (0x647b11) -> state 4 -> 0x1869e. Event 8 is never reached.

0x1fa0030 limits the reason to 1, 6, 8 or 11. Call sites (OBSERVED):
- 11 from 0x5f7980 (ret 0x5f79ce): `+0x188+0x12` set and `[0x16e98e2] != 0`. +0x12 is set
  by 0x645060 (every 0x5f7e10 tick) after **5000 ms with fewer than 2 Multiplayer slots**
  (0x10d9c50 counts slots with id != 0 and slot+0xd8 == 0). 0x5f7980 latches +0x888 on the
  first observation even when the match is not running yet, so with the timer started at
  container entry it latches before 0xb49ba0 sets 0x16e98e2 (INFERRED: this path does not
  fire the 70 ms dialog, but the < 2 slot count is real).
- 11 from 0x5f8110 (ret 0x5f8428/0x5f8436) on **0x5000059** from the match object:
  0xb49f00 (a queued disconnected slot equals the HOME/AWAY leader slot and no replacement)
  or 0xb4a210 (after its state-1 child, a side's team 0xb478f0 == 0xffff -> 0x4000010 ->
  0x5000059 while +0x16d == 0).
- 6 from 0x5f7570: container +0x141 (message 0x500004d from room 0x5ddc50, room state 5,
  entered when room+0x4a0 is set by a new CMD_WATCH_ROOMSTATE with event OwnerChanged or
  AppointOwner, 0x622b00) and match running.
- 1: 0x5000006 with value 1, or a WATCH_GIVEUP/FORFEITED push (not in the traffic). 8:
  0x500000b for slot 1 (own host slot; 0x10dc3b0 excludes own slot).

One measurement separates them: stop at 0x5f7120, read [esp] and [esp+4].

## Q3. The peer at this stage

- The Multiplayer layer `[0x19e8648]` (log strings "MultiplayerThread", "mpSessionStart")
  is separate from NTL. States +0x1a8: host 7 (0x10dbe10, own slot 1), client 8.
  Watchdog 0x10dcfb0 (state > 4): a non-own slot with no packet for 10 s posts type 7
  (-> 0x5000007, 0x10dc3b0 -> type 3 = 0x500000b(slot)), and type 10 (0x5000008) with it.
- A peer slot's last-receive time (slot+0x104) is refreshed by 0x10dde50 for every valid game
  packet. Packet read at 0x10de070 (OBSERVED): +0 u16 BE length, +2 u16 flags (0x100
  encrypted, 0x200 compressed, 0x400 sequenced, 0x800, 0x1000 ack, 0x4000 raw payload),
  +4 u8 checksum (0x10d1430), +5 u8 sender slot, +6 u8 target slot (0xfe all, 0xff),
  +8 u32 BE sequence, +0xc u32 checked by 0x10d9a30, payload at +0x10 XORed with 0xd4.
  Send is 0x10daa00(type, buf, len, flags); type 0xfe carries u16 control codes, type 0x5b is
  the container's quit notice (0x6451c0). The carrier below 0x10daa00 and the join message
  that gives a peer a slot are not determined here.
- CMD_SET_GAMEMEMBER: sent with no fields (0x646720..0x646741); only `result` is read.
- CMD_GET_MATCHID: sent with no fields (0x644e70); on NOERR 0x644b60 reads `match_id`
  (key 0x143225c) through 0xce6140; its type was not established.

---

# Part 2: the match scene and its peer syncs

# PES 2013: what the match scene waits for once a peer has joined

Source: `pes13-online.bin` (base 0x400000). OBSERVED = read from code at the named address.
INFERRED = follows from code with one link not read end to end.
Live evidence: corpus/pes2013/raw/phantom-multiplayer-join-2026-09-26.jsonl.

## 0. Correction to multiplayer-findings.md: header byte +7 is the channel

Header byte +7 is a **channel id**, not a constant 0. OBSERVED:
- 0x10daa00(dst, buf, len, flags, channel) and 0x10dd3a0(dst, buf, len, flags, ?, channel, ?)
  write it; control messages use channel 0.
- Receive: a packet without 0x80 (control), 0x800 or 0x1000 reaches 0x10dde50, which calls
  0x10d9850: handler = `[mp + 0x450c + hdr[7]*4]` (hdr[7] < 0xfa), then
  `handler->vtbl[0](src_slot, payload, len)`. vtbl[0] is always 0x469740, which forwards to
  vtbl[1](src_slot, payload). Registration: 0x10d9980(handler, channel) (ecx = mp); removal
  0x10d9930(channel).
- The host's 0x0200 packets carry +7 = 0x5a (`001000024201fe5a...`).
- A non-control packet is delivered whether or not it has 0x400. Without 0x400 there is no
  sequence check and no ACK. Flags 0x0000 are enough: the payload is XORed with 0xd4 and not
  scrambled. `mp-codec.py` `build()` hard-codes +7 = 0, so it needs a channel argument.

Registered channels (push imm at each 0x10d9980 call site, OBSERVED):

| ch | registrar | receive (vtbl[1]) | what |
|---|---|---|---|
| 0x05 | 0x68a570 | 0x68a080 | room NTL unit (not read) |
| 0x0a | 0xb4d3db | 0xb4d790 | match object (not read) |
| 0x0f | 0x64f100 | **0x64f960** | scene 0x841 side/flags sync (sec. 1) |
| 0x2d | 0xb496c1 | 0xb47ff0 | match object, 0x26-byte settings (not read further) |
| 0x32 | 0xb49b5e | 0xb48410 | match object, match settings (not read further) |
| 0x3e | 0x66ca26 | 0x66ca90 | not read |
| 0x52 | 0x64e6c0 | **0x64e680** | "ONLINE DATA SYNC" task (sec. 3) |
| 0x5a | 0x622211/0x622339 | 0x6222c0 | room P2P state (sec. 2) |
| 0x5b | 0x64502c | 0x6451c0 | container quit notice |

## 1. What "Establishing communications" waits for

**The client is in scene 0x841 state 1, blocked in the 0x0f sync unit's phase A. It is waiting
for the peer to send three 4-byte channel-0x0f messages.** OBSERVED:

- Scene 0x841 update 0x6015d0, state 1: `0x64fbe0(this + 0x188)`. That object (U: vtable
  0x143382c, ctor 0x64f0a0, init 0x64f100 from 0x841's method 0x600a60) sets `U+0x10 = 1` (host
  slot) and `U+0x14 = (own slot == 1)` (0x10deb70), registers itself for channel 0x0f, and
  zeroes its flag bytes `U+0x2e..U+0x45`.
- 0x64fbe0: `U+0x20` = phase 0 (A), 1 (B), 2 (done). In each phase the steps i = 0, 1, 2 run in
  order (`U+0x24` for A, `U+0x28` for B).
  - Host phase A, 0x64f690(i). Sub-state 0 applies its own value locally through
    vtbl[1](own slot, &v). Sub-state 1 loops over slots s = 1..8 and waits while any slot
    exists (0x10d9a90), is not a spectator (bit 7 of `+0x124` clear), is not `U+0x10`, and has
    `U[0x2d + 8*i + s] == 0`. Nothing is sent in phase A.
  - Host phase B, 0x64f7b0(i): sends 4 bytes reliably to 0xfe, channel 0x0f
    (0x10daa00(0xfe, &v, 4, 0, 0xf)), then waits until every such slot has ACKed it
    (0x10d9ea0(slot, handle) = entry gone from the resend queue).
  - Guest phase A, 0x64f600(i): sends its value to slot `U+0x10` and waits for the ACK. Guest
    phase B, 0x64f180(i): waits for the host's broadcast flags.
- Without a peer, the loop finds no slot, so it passes at once. That matches the earlier run:
  `CMD_ENTRY_GAME` reply, then `CMD_GET_COMPLETEDWINTEAMLIST` immediately (cap73b.kv 2953-2954).
  In the latest run neither that nor anything after it was sent. States 2-4 return at once
  (0x600d60/0x600bd0/0x600bf0) and state 5 is the first TCP request, so state 1 is where it
  stops. The host's UDP traffic contains no channel 0x0f packet, which is what phase A predicts.
  (match-setup-findings.md was wrong to attribute COMPLETEDWINTEAMLIST to state 1.)

### Channel 0x0f message, 4 bytes: u32 BE `(code << 16) | value`, parsed by 0x64f960 (OBSERVED)

| code | sender | receiver effect | flag set | value meaning |
|---|---|---|---|---|
| 0x0011 | guest, step 0 | 0x64f3b0: slot[src].+0x124 bit30 = (value == 1) | `U+0x2d+src` | value = own slot's bit 30. 0x10dea90 (called by 0x10dec40) puts a slot with bit31 set into AWAY if bit30 is set, else HOME. So **1 = AWAY, 0 = HOME** (INFERRED name) |
| 0x0012 | host, broadcast | 0x64f420: bit30 for slots 1..8 from mask bit (s-1) | `U+0x2e..+0x35` | |
| 0x0021 | guest, step 1 | 0x64f480: slot[src].+0x124 bit9 = (value != 0) | `U+0x35+src` | value = byte `[0x1194980()+0x4f9e] != 0` (meaning not read) |
| 0x0022 | host, broadcast | 0x64f4e0: bit9 per slot from mask | `U+0x36..+0x3d` | |
| 0x0041 | guest, step 2 | 0x64f540: slot[src].+0x69 = v&1, +0x6a = (v>>1)&1 | `U+0x3d+src` | value = 1 if `[0x19e829c]+0x2498 != 0` |
| 0x0042 | host, broadcast | 0x64f590: +0x69/+0x6a per slot, 2 bits each | `U+0x3e..+0x45` | |

Value builders: 0x64f1d0 (guest steps) and 0x64f270 (host masks), both returned through
htonl (0x16d7050).

**What the phantom (slot 2) must send** (INFERRED sufficient: the flags are idempotent and are
reset only by 0x64f100 when 0x841 is entered). Send the three messages, repeating them every
~0.5 s from the ENTRY_GAME push until the host's 0x0042 broadcast arrives. A message that
arrives before 0x841 has registered channel 0x0f is dropped.

    flags 0x0000, src 2, dst 1, ch 0x0f, seq 0, pid 900, payload XOR 0xd4:
    step0 AWAY: 00120000bf02010f0000000084030000 d4c5d4d5   (00110001)
    step0 HOME: 00120000b802010f0000000084030000 d4c5d4d4   (00110000)
    step1 0:    001200005902010f0000000084030000 d4f5d4d4   (00210000)
    step2 0:    001200009c02010f0000000084030000 d495d4d4   (00410000)

Choose step 0's value opposite to the host's own side (the host's side = the side in its
CMD_ENTRY_GAME). Then **ACK every reliable packet from the host**, not just the first. Phase B
brings three: flags include 0x0400, channel 0x0f, payload `0012xxxx`, `0022xxxx`, `0042xxxx`,
with seq 2, 3, 4 continuing after the type 0x11 list (per-slot counter slot+0x58). The ACK is
flags 0x1080, seq = the acked seq, src 2, dst 1. Without it, phase B never completes, and
0x10dd790 resends and eventually drops the slot.

## 2. Control type 3 and the 0x0200 packets

### Type 3 = RTT ping, handler 0x10d0c90 (OBSERVED)
Payload (20 bytes, after the XOR): `+0 u16 BE 3`, `+2 u8 index (mod 10)`, `+3 u8 0=request/1=reply`,
`+4 u32 native sender clock (ms)`, `+8 u32 0`, `+0xc u32 BE` (a receiver stores
ntohl into the **sender's** slot+0xb4; the host sends 3), `+0x10 u32 LE sender pid` (reply target).
- A request (+3 == 0): set +3 = 1 and send the whole payload back (0x10da080 to the NTL peer of
  pid +0x10, or 0x10da1c0 to the address), flags 0x80, channel 0.
- A reply (+3 != 0): RTT = clock - [+4] (min 1) -> `mp+0x44 + (idx%10)*8`; 0x468a80 on the slot.
- Expected reply: echo with byte +3 = 1. Nothing found in the sync above reads this RTT.
  Replying is cheap and matches a real peer. Example, for the request
  `00030300be15a308000000000000000301000000`:
  `002280006b0201000000000084030000d4d7d7d56ac177dcd4d4d4d4d4d4d4d7d5d4d4d4`.

### 0x0200 packets = channel 0x5a room P2P state (OBSERVED)
Sender 0x6225d0 -> 0x622240: every 2000 ms while room state == 1 (WAITING) and
`0x16ea184 != 0`: `0x10dd3a0(0xfe, &u16, 2, 0, 0, 0x5a, 0)`. 0x10dd3a0 always scrambles
(0x200), and seq is the per-destination counter. Payload u16 BE =
`entered << 1 | (0x57e9e0() == 1)`, where entered = `[0x16ea004] != 0`. Receiver 0x6222c0:
`vtbl+0x10(src_slot, v >> 1, v & 1)` (per-slot UI) and 0x58e5f0(1). **No reply is expected.**
The entry gate and the 0x0f/0x52 syncs do not read it. The phantom may optionally send its own
value (0x0002 once entered).

## 3. After the 0x0f sync: the next barriers on the way to SET_GAMEMEMBERENV

0x841 states 5/6/7 are TCP (COMPLETEDWINTEAMLIST, PLAYERINFO, ...). State 7 then starts child
0x6009f0 -> ctor 0x64edf0, the **"ONLINE DATA SYNC"** task (name string at 0x14331f0; task
vtable 0x1433214, update 0x64eff0; channel handler at +0x54, vtable 0x1433204). 0x841 state
0xc waits for that child's message 3. OBSERVED:

- State 0 registers channel 0x52. The host copies its own blobs into its slot (0x64e5d0,
  0x64ded0) and goes to 4. A guest goes to 1: it sends its blobs to slot 1, then waits (2) for
  the host's.
- Host state 4 (0x64e570 -> 0x64dfe0) waits for every existing slot with slot+0xd8 == 0 to
  have both of these set:
  `T+0xabf2+s*2` (the 0x124c blob; pre-set to 1 when the ctor argument `T+0xac04` is 0) and
  `T+0xabf3+s*2` (the 800-byte blob).
  The ctor argument (0x841 0x6015d0 case 7) is 0 when `[0x16e98c4]` is null/0/4 and
  `[0x16e99f8]+6 == 0`, and 1 otherwise. Which applies here was not determined.
- Host state 3 (0x64eff0 case 3):
  - 0x10dec40 fills HOME/AWAY slot = `T+0xabd0/+0xabd1`.
  - It broadcasts, reliably on channel 0x52: type 3 twice (0x64e710), type 4 if `T+0xac05`
    (mode 0xe), type 1 for both sides (0x64ec30), and type 0 chunks if the ctor argument is set
    (0x64ea60).
  - Then 0x10dcbe0(0x14, 1) sets its own slot+0x128 bit 20 and broadcasts control type 0x13.
- Host state 5: **0x10d9d60(0x14)** waits until every non-spectator slot's `+0x128` has bit 20
  set (then clears it). State 6 finishes and calls vtbl+0x14.

Channel 0x52 message header, 12 bytes (parser 0x64e0c0, OBSERVED):
`+0 u16 BE type`, `+4 u32 BE total length`, `+8 u16 BE side index (0/1; >1 -> 0)`,
`+0xa u8 slot (>8 -> 1)`. The receiver files data by the **packet's source slot** (0x64e500
passes its src_slot argument), not by +0xa.
- Type 1 (0x64eae0, total 0x330): `+0xc` 400 x u16 BE (the 800-byte object from `0x1181030()`),
  `+0x32c u8` flag -> `T+0xabc7+slot`. Receiver 0x64e3c0 sets `T+0xabf3+slot*2`.
- Type 0 (0x64e8c0, total 0x314): `+0xc u32 LE offset`, `+0x10 u32 LE length`, `+0x14` data
  (<= 0x300). The 0x124c blob is `[0x19e829c]`: a leading u16 and 32 u32 already converted with
  htons/htonl by 0x64e120, plus the u16 at +0x1248. Chunks go at offsets 0, 0x300 .. 0x1200; the
  receiver 0x64e340 finalizes when offset == 0x1200.
- Types 3/4 go host -> guest only (0x64e450). Type 3's slot byte at +0xa for side +8 sets
  `T+0xabd0+side`.

Control type 0x13 = ready bits (sender 0x10dc6e0, handler 0x10cf250, OBSERVED): payload 16 bytes
`+0 u16 BE 0x13`, `+4 u8 slot`, `+8 u32 BE mask`, `+0xc u32 BE arg`. If arg < 32, bit `arg` of
slot+0x128 is cleared; otherwise the bits of `mask` are ORed into it. The handler has no state
check.

**Phantom, for this stage** (layouts OBSERVED, sufficiency INFERRED):
1. After the 0x0f sync (and after the host's TCP states 5-7), send channel 0x52 type 1 to slot 1:
   `0001 0000 00000330 0000 00 00` + 800 bytes + `00` + 3 pad (0x330 total). The content is
   unknown; zeros are untested. 0x64dda0 feeds the blobs of the HOME/AWAY slots to 0x585f20.
   If the ctor argument turns out to be 1, also send the 0x124c blob as seven type 0 chunks.
2. ACK every reliable packet from the host (channel 0x52 type 3/1/0/4, and the type 0x13).
3. Send control type 0x13 setting bit 20, flags 0x0080, src 2, dst 1, ch 0:
   `001e8000630201000000000084030000d4c7d4d4d6d4d4d4d4c4d4d42b2b2b2b`
   (= `0013 0000 02000000 00100000 ffffffff`). A robust rule: whenever the host broadcasts
   type 0x13 with arg 0xffffffff, answer with the same mask, slot = 2. The same bit mechanism
   is used later with bits 7, 0xa-0x10, 0x12, 0x13 and 0x1b (0x10d9d60 callers in the
   0xc4xxxx-0xc5xxxx match code), so mirroring covers those too (INFERRED).

After the child: state 0xe waits until 5000 ms after 0x841 started, then 100. Then the
container 0x5f7e10 creates the match object 0xb48a50, and 0xb49ba0 posts
SET_GAMEMEMBERENV/SET_GAMEMEMBER. The match object also registers channels 0x2d (0xb47ff0,
validates a 0x26-byte settings message), 0x32 (0xb48410) and 0x0a (0xb4d790). Whether it
waits on any of them before 0xb49ba0 was **not determined**.

## 4. Control types (dispatcher 0x10ddb30, `switch(type-1)`)

| type | handler | meaning / reply |
|---|---|---|
| 1 | 0x10cf3b0 (host state 7) | session search; replies type 2 |
| 2 | 0x10cf0e0 | search reply |
| 3 | 0x10d0c90 | RTT ping; request -> echo with +3=1 (sec. 2) |
| 4 | 0x10d54f0 | address/port table negotiation (0x1a244b4); echoes with +2 bit1, +4 state; not needed here |
| 5 | 0x10d0d80 | clock/RTT exchange; host may broadcast type 0x18 with a rate |
| 6 / 7 | 0x10d0780 / 0x10d0240 | join / join result |
| 8 | 0x10cf220 | clear slot flag 0x20 |
| 9 | 0x10d0360 (host) | spectator join |
| 0xa-0x12 | 0x10cf010, 0x10cffd0, 0x10cf5d0, 0x10cf510, 0x10cfc20, 0x10cfaa0, 0x10d00d0, 0x10cf7c0, 0x10cf2c0 | slot list maintenance (0xd left, 0xe joined, 0xf removed, 0x11 member list, 0x12 status; per multiplayer-findings.md) |
| **0x13** | 0x10cf250 | **ready bits** in slot+0x128 (sec. 3); the barrier the peer must answer |
| 0x14 | 0x10d05a0 (host state 7) | leave request (compares a 0x20-byte digest, removes the slot, broadcasts type 0xf) |
| 0x15 | 0x10cfe80 (state 5) | |
| 0x16 | 0x10cf760 (non-host) | host leaving |
| 0x17 | 0x10cf0a0 (state != 1) | host migration |
| 0x18 | 0x10cf1c0 (payload+2 != 0) | RTT/rate report |
| 0x19 | 0x10cfef0 | |

For match setup, the peer needs only type 0x13 (answer barriers) and type 3 replies (courtesy)
from this list. The rest of the setup traffic is non-control data on channels 0x0f and 0x52.

## Not determined
- Meaning of the step 1/step 2 values and which values the host needs, beyond admitting the
  slot. 0 is INFERRED safe for both.
- What sets slot+0x124 bit 31, the "is a side participant" test in 0x10dea90.
- The content of the 800-byte and 0x124c blobs, and the 0x6009f0 ctor argument in this mode.
- Whether the match object (channels 0x2d/0x32/0x0a) waits for the peer before 0xb49ba0.

---

# Part 3: the match object, its team check, and channel 0x32

# PES 2013 match object after SET_GAMEMEMBERENV: why it abandons, and channel 0x32

Source: `pes13-online.bin` (base 0x400000). OBSERVED = read from code at the named address.
INFERRED = follows from code with one link not read end to end, or not checked live.
Live evidence: corpus/pes2013/raw/phantom-match-setup-2026-09-26.jsonl.

## 1. Which abandon fired: the team check in 0xb4a210 (reason 11 via 0x5000059)

### The chain (OBSERVED)
1. 0xb49ba0 (match object vtbl slot 26) posts SET_GAMEMEMBERENV/SET_GAMEMEMBER, sets
   `[0x16e98e2]=1`, sets **state `+0x14c` = 1**, and creates a child task:
   `0xb4b6c0(this+0x190)` -> `new(0xb8)` -> ctor **0xb49a80** (task vtable 0x149dfa0, channel
   handler at task+0x54 with vtable 0x149df90 = {0x469740, **0xb48410**}).
   - ctor: task+0x64 = host only: `0x113ad70()->vtbl[2]()` (the RNG) = the random seed.
     task+0x68..+0x88 = 0xf0f0f0f0 fill, task+0x90..+0xb3 = copy of 9 u32 match settings
     (match+0x190). Guest only: registers task+0x54 on **channel 0x32** (0xb49b5e).
2. Task update **0xb4acc0**, byte task+0xb5:
   - 0: host -> **0xb49190** sends the 40-byte message once, reliably, to 0xfe on ch 0x32
     (`0x10daa00(0xfe, buf, 0x28, 0, 0x32)`); guest -> waits for task+0xb4 (set by the 0x32
     receiver), then unregisters 0x32. Then +0xb5 = 1.
   - 1 -> 2; 2 -> posts message **3** to the parent and ends (vtbl+0x14).
   - **The host waits for nothing from the peer here.** Send, one tick, done.
3. 0xb4a210 (match handler), message 3 from a child that is not +0x164, state 1 (su2.c,
   `sVar1 == 1`): copies task+0x64 (seed) to match+0x1b8 and task+0x68.. (9 u32) to match+0x1bc;
   a guest (0x10deb70()==0) applies them (0xb540b0, 0x51ae60); the host skips that. Then for
   side = 0, 1 (loop 0xb4a7a5, esi = side): `team = vtbl+0x90(side)` = **0xb478f0**;
   `if team == 0xffff` -> **0xb4a822**: `0x733460(0x4000010, this)` (posts to itself).
4. 0xb4a210 on 0x4000010 (0xb4ac20): if `+0x16d == 0`, posts **0x5000059** -> container
   0x5f8110 -> 0x5f7120(11) -> message 0x01fa0030, broadcast 0x500005c (see
   match-setup-findings.md) -> withdrawal.

This fires one tick after the host sends the 0x32 packet, which is what was observed: the
0x32 packet, then immediately ENTRY_GAME entry=FALSE and the dialog.

### What 0xb478f0 reads and when it returns 0xffff (OBSERVED)
- Candidate: `t = u16 [[0x19e8240] + 0x1e + side*2]` (+0x22 in modes 5/10;
  `[0x19e8240]+8` is a 0x22-byte match-setup struct, teams at struct+0x16/+0x18). If
  0x584f30() is false (a side has no leader) and our slot leads side 1, side 0's team is used.
  If match+0x170 != 0, it is match+0x1f0/+0x1f2 instead.
- Valid only if **0xb4da30(t, 1)** is true, else t = 0xffff:
  - `0x586080(this=[0x16e9f4c], t)`: t != 0xffff and t occurs in **list 0** (`[0x16e9f4c]+0`,
    400 u16) or **list 1** (`+0x320`, via 0x586040(1,t)). Otherwise false.
  - then the room rule, read from `[[0x16e98fc]+0x64]` bytes +4, +5, +6: if 0x118e1b0(t)
    (team flag bit 3) -> needs +6; else if 0x118e330(t)==1 (flag bit 1) -> needs +5; else
    needs +4. (Names INFERRED: +4 club, +5 national, +6 ML; they match the use_club /
    use_national / use_ml field names, which were not traced to these bytes.)
- Override: if `[0x16e99f8]+4 == 0 && +5 == 0 && +6 == 1`, t = 0x1000 + side (ML team), which
  0x118d000 accepts with no list check.
- If t is still 0xffff (or 0x118d000 rejects it), fallback **0xb4db50**: categories 0x21
  (if [0x16e99f8]+4) and 0x22 (if +5), or 0x20 and 0x22 in modes 5/10, lists from
  `[0x19e8274]` (0x1186450). It keeps the ids that pass **0x586080** (the same two lists) and
  picks one at random. **If none pass, it returns 0xffff** (0xb4dc85).

### What the two lists are (OBSERVED)
- `[0x16e9f4c]` + side*800 is filled by ONLINE DATA SYNC: 0x64dda0 calls
  `0x585f20(this=[0x16e9f4c], side, u16[400])` (verified: `mov ecx,ebp` with
  ebp=[0x16e9f4c] at 0x64de42) with the **channel 0x52 type 1 blob** of the HOME (0) and AWAY
  (1) slot. So list 0 = the HOME player's blob, list 1 = the AWAY player's.
- The blob a client sends is `[0x19e82a0]` (0x1181030), filled by **0x54d680** from the
  `CMD_SET_CURRENTPLAYER` reply field **`useable_team_id`** (bounded by `useable_team_size`;
  0x54d716 pushes the key string 0x140bdc8): initialised to 0xffff, one u16 team id per entry.
  0x585f90 is the matching "add team id to list[side]" (first 0xffff slot).
- 0x586080 excludes 0xffff, so an all-0xffff list admits nothing.
- **This server sends `useable_team_size=0` and no ids** (`SessionLimits::default()`,
  crates/pes-era-keyvalue/src/menu.rs:258-259; a recorded session's session also sends 0). Hence the
  host's HOME blob of 400 x 0xffff (observed), list 0 = empty.
- The phantom's all-zero blob makes list 1 = {0}.

### Verdict
The union of both lists is {0}. The host's own team fails 0xb4da30 unless it is team id 0,
and the fallback finds a candidate only if category 0x21/0x22 contains id 0. So `0xb478f0`
returns 0xffff, and the abandon is reason 11 via 0x4000010 -> 0x5000059.
**INFERRED** (every link read; the values at run time not read). Neither our zero blob nor
the host's 0xffff blob alone causes it. Both lists lack a valid team, and the root cause is
the empty `useable_team_id` from the server.

Other candidates are unlikely. 0xb49f00 needs a 0x500000b (slot drop) queued in +0x172.., and
the phantom was alive. 0x5f7980 latches before `[0x16e98e2]` is set (match-setup-findings).
0x5f7570 needs an owner change.

One measurement that settles it (no guess involved): break at **0xb4a822** (esi = side that
failed), and at **0xb479b1** read `di` (candidate team), `[[0x16e98fc]+0x64]+4..6`,
`[[0x16e99f8]]+4..6` (pointer at 0x16e99f8), and the first u16s of `[0x16e9f4c]`,
`[0x16e9f4c]+0x320`.

### Fix (INFERRED sufficient)
- Server: send real team ids in `useable_team_id` (+ matching `useable_team_size`) in
  CMD_SET_CURRENTPLAYER. The list is also the team-select filter (0xb4d000 disables category
  teams not in it; 0x57ea20). It must include the teams the host has selected.
- Phantom: send the ch 0x52 type 1 blob as u16 **BE** team ids padded with **0xffff**, not zeros
  (0x64e220 applies ntohs per u16). The simplest correct choice is to echo the host's own
  HOME type 1 list, or the same ids the server gives it.
- The room rule bytes must allow the team type (club/national). Where they are written was
  not found (no direct store to [0x16e99f8]+4..6; the struct ctor 0x584b20/reset 0x584500
  zeroes them).

## 2. Channel 0x32: the 40-byte settings/seed message (OBSERVED)

Sender 0xb49190 (host), receiver 0xb48410 (guest, into task+0x64..). Local stack buffer, sent
reliable (0x400) and scrambled, to 0xfe. Offsets, with the observed values:

| off | size | content | observed |
|---|---|---|---|
| 0x00 | u32 BE | random seed (task+0x64; RNG 0x113ad70 vtbl[2]). "RN" is just the seed's bytes | 524edf40 |
| 0x04 | 2 | never written (stack garbage) | f0f0 |
| 0x06 | u8 | 0x51a850([0x19e8240]+8) | 24 |
| 0x07 | u8 | [0x19e8240]+0xa | 02 |
| 0x08 | u8 | [0x19e8240]+9 | 03 |
| 0x09 | u8 | [0x19e8240]+0xb | 02 |
| 0x0a | u8 | 0x51a850([0x19e8240]+0x61f4c) | 24 |
| 0x0b | u8 | [0x19e8240]+0x61f4e | 00 |
| 0x0c | u8 | [0x19e8240]+0x61f4d | 00 |
| 0x0d | u8 | [0x19e8240]+0x61f4f | 01 |
| 0x0e | 2 | fill 0xf0 | f0f0 |
| 0x10 | u32 LE | settings[0]: 0,1,3 as is; 4,5 -> 4; else 2 | 2 |
| 0x14 | u32 LE | settings[1]: 1->0, 3->2, 4->3, 5->4, 6->5, else 1 | 1 |
| 0x18 | u8 (+3 fill) | settings[2] == 1 | 0 |
| 0x1c | u32 LE | settings[3] != 0 ? 0 : 3 | 3 |
| 0x20 | u8 | (u8)settings[4], 0 if 0x118bca0(v,0x10,1) rejects | 0 |
| 0x21 | u8 | settings[5] != 0 | 0 |
| 0x22 | u8 | settings[6] != 0 | 0 |
| 0x23 | u8 | min(settings[7], 6) | 3 |
| 0x24 | u8 | settings[8]: 1->0, 2->1, 3->2, else 1 | 1 |
| 0x25 | u8 | copy of +0x20, or 0x118bd80(0,0) when settings[4] == 0xff | 0 |
| 0x26 | 2 | fill 0xf0 | f0f0 |

(settings = the 9 u32 at match+0x190, mapped by 0xb488c0; meanings not named. The guest
applies +0x10.. via 0xb540b0 and +0x0a..+0x0d via 0x51ae60.)

**Reply: none.** The guest's receiver only stores the fields and sets task+0xb4. Nothing is
sent back on 0x32, and the host task ends one tick after sending (0xb4acc0). ACKing the
reliable packet (flags 0x1080, its seq) is all the peer owes, and the phantom already did it.
A guest must be in state 1 of the match object with 0x32 registered (ctor 0xb49a80) to accept it.

Channels 0x2d and 0x0a come later and belong to the team/match-settings screen. That is why
none of their traffic was seen.

## 3. After state 1 (partial; only what is on the path, not read end to end)
- State 1 success (host): 0xb47ef0, 0x51fb80(0), 0x520140, 0x57e400(mode); state -> 3 when
  match+0x170 == 0, else 0xb49540 directly. State 3 -> 4 on the next child message 3. State 4
  writes the team ids from the team objects (0x1195fa0/0x1195f60) back into [0x19e8240]+0x1e
  via vtbl+0x94 (0xb47a30), then **0xb49540**.
- 0xb49540 (state 0xd, team/settings menu, 0x512b20): registers **ch 0x2d** (receiver 0xb47ff0
  on match+0x138) and starts a periodic send `0x10d9830(0x2d, 400 ms, match+0x148)`.
  0x26-byte message, validator 0xb47ff0: +0 final (0/1; 1 stops accepting), +1 bits
  0/1/7 = sections present ((b&0x7f)<=3), +2 ready (0/1, stored per source slot at
  handler+0xaf+slot), +4/+5 (0/1), +6 1..0x59, +7<=2, +8<=3, +9<=2, +0xa 1..0x58, +0xb<=1,
  +0xc<=2, +0xd<=1, +0x10/+0x14/+0x23/+0x24 bounded by 0xb53c20/30/60/70, +0x18<=1, +0x1c
  per 0xb53c40, +0x20/+0x25 per 0xb53c80, +0x21/+0x22<=1. A message that fails any bound
  is dropped silently.
- **ch 0x0a** (registrar at 0xb4d3db, receiver 0xb4d790, periodic `0x10d9830(0xa, 500 ms,
  this+0x1d0)`): u16 BE type at +0; type 0 = per-side pick (+8 side <2, +4 u16 BE team id,
  0xffff allowed), type 1 = final (+4/+6 u16 BE, +8/+0xa bytes). Not read far enough to
  write a phantom answer.
- Keep-alive stays as before: any non-ACK packet every < 10 s (watchdog 0x10dcfb0), ACK every
  reliable packet, and answer control 0x13 barriers (bits 7, 0xa-0x10, 0x12, 0x13, 0x1b are
  used later by 0xc4xxxx-0xc5xxxx code).

## Not determined
- The host's candidate team ids at [0x19e8240]+0x1e/+0x20, and the room rule bytes at run
  time (one gdb stop at 0xb479b1 reads them).
- Where [0x16e99f8]+4..6 and [[0x16e98fc]+0x64]+4..6 are written.
- Team id semantics of category lists 0x20/0x21/0x22/0x13 (heap data, not in the dump).
- The full team-select exchange on 0x2d/0x0a.
