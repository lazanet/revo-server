# Konami's game relay ("SC") and the PES 2021 peer link

What the PES 2021 client does with a game relay address, read from its image
(`pes21-dump.bin`, base `0x140000000`, Ghidra 12.1.3) and from the one live
observation that started this note. Labels follow the project's rules:
OBSERVED is a capture or a run, READ is taken from client code, INFERRED is a
reading with nothing to check it against, CHOSEN is a value this project
picked.

Status: the relay protocol is read and, since 2026-10-01, implemented as a
terminating relay (`[game_relay]`, `mode = "terminate"`, the default; section
"The terminating relay"). Every datagram of the first live run through the
forwarding relay decrypts and checksums with constants read out of the image
(section "The SC wire protocol"): the link cipher, the frame, the key
exchange, and Npmp, lltcp and clltcp above them, down to the single byte that
ends each attempt. Nothing in it is per-match secret material. The forwarding
relay cannot work by design: each client is a connecting client and needs a
listening server, and two connecting clients reset each other within a few
milliseconds. The terminating relay is that listening server. It has not run
against a retail client yet; the one layer still inferred is the lltcp stream
the msp member list travels on, which it takes as a setting
(`member_list_stream`, CHOSEN 5) and logs enough to settle in one run ("What
the first terminating run must look at"). `[relay_probe]` stays a logger.

## The observation

OBSERVED 2026-10-01. With `/gamerelay` answering `game_sycom` `SC`,
`gamerelay_index` 1, `ip_addr` and `port` of the probe and `grid` 1, both
clients send a 7-byte UDP datagram to that address once a second from their
game sockets and get no answer. Both then fail `CMD_SET_GAMERELAY_CHECK_RES`
with `ER_CONNECT`, `failed_reason` 2. Bytes 1 to 6 of the datagrams repeat
across sends while byte 0 changes; a single-byte XOR relates every distinct
set of bytes 1 to 6 within one stretch of sends. Byte 0 is always `0xc0` to
`0xff`. All of this is the link cipher of "Layer 1" over a key-exchange
request: byte 0 is the frame's flag byte (bit 7 set, bit 6 clear, six random
bits) XORed with `0xea` and the first keystream byte of the CS link key, and
the chaining on ciphertext turns a one-byte plaintext change into a constant
XOR over the rest of the datagram.

## Which code path emits them

READ. `0x1411497d0` (`SetConfig`, called from `TaskMatchSession` state `0xb`)
reads the relay record `R` and writes a session config at `session+0xa8`:

| `R+0` (from `game_sycom`) | config mode (`+0xa8`) | what else |
|---|---|---|
| 1 (`P2P`) | 1 | `R+0x60` opponents become host strings in a vector at `+0xb8` |
| 2 (`SC`) | 0 | `R+0x10` (`"ip:port"`) is split at `:` by `0x14114bfa0` into `+0xd0` |
| 3 | 3 | a string from `R+0x10` of its own |

The session factory `0x1411af8a0` builds the strategy from the mode. Mode 0
constructs `MultiplaySessionStrategyCsClient` (`0x141231740`, vtable
`0x1428bccd0`), which owns `onlinesystem::CsClientSession` (vtable
`0x1428c15e8`, Update `0x141246ad0`). Mode 1 constructs one of the peer-to-peer
strategies (below). So the datagrams come from the client-server strategy, not
from NTL, STUN or TURN. They carry no STUN header (no magic cookie at bytes 4
to 7) and no TURN ChannelData header.

`CsClientSession` creates a `kps::msp::CsClientSession` (vtable `0x142bcd428`;
connect `0x141ff83d0`, Update `0x141ff9e90`, receive `0x141ff9240`) over a
transport object from a factory registry (`0x142007130`, keyed by a type id;
the registered implementations are not yet identified).

## The libraries underneath (READ from RTTI and code)

The image carries Konami's `kps` network libraries, by RTTI. `LlDomain`
(vtable `0x142bcfb18`, constructor `0x1420081e0`) stacks them, and the names
next to its vtable spell the order: `Socket`, `Npmp`, `Dlcp`, `Lltcp`, with
`Clltcp` and `msp` above.

- `kps::dlcp`: `LinkController` (send `0x142044f60`, receive `0x142044e20`)
  with states `Idle` (vtable `0x142bd47a0`), `KeyExchangeActive`
  (`0x142bd6070`), `KeyExchangePassive` (`0x142bd6258`), `Secure`
  (`0x142bd6368`), `Closed` (`0x142bd60a8`); `SimpleExchangeKeyExchanger`
  (vtable `0x142bd6f40`); `ArcfourEncryptor`/`ArcfourDecryptor` (vtables
  `0x142bd63c8`, `0x142bd6410`).
- `Npmp`: a per-peer sequence header (`0x142025890` send, `0x142025540`
  receive).
- `kps::lltcp`: reliable streams with acknowledgements over the datagrams
  (`0x142039430` send, `0x142038fb0` receive).
- `Clltcp`: a TCP-like connection handshake (states and flags below).
- `kps::msp`: `CsClientSession` (vtable `0x142bcd428`), `CsSession` (its
  abstract base, no server class exists in the client), `P2pFullMeshSession`.

Send path in `LlDomain` (`0x142009ea0`): lltcp builds the payload
(`0x14202f870`), Npmp wraps it (`0x142026a50`), DLCP frames and encrypts it
(`0x142032150` -> `0x142044f60` -> state send). Receive path (`0x142009cc0`):
DLCP decrypts and unframes (`0x142031f90`), Npmp unwraps (`0x1420269b0`),
lltcp takes the rest (`0x14202f0b0`).

## The SC wire protocol

READ for every layout below, and OBSERVED in the sense that matters: a decoder
written from these readings decrypts all 64 logged datagrams of the first live
run (`relay-sc-2026-10-01.txt`, four attempts, both senders), and every frame
passes its checksum. A wrong key or layout fails the 16-bit checksum on every
frame, so this is a measurement that could have come out differently.

### Constants (READ)

- Link key for CS: 256 bytes, built on the stack by `0x1411a3470` when its
  mode argument is 0. The mode names come from `0x1411a32b0`: 0 `CS`, 1 `P2P`,
  2 `P2P_ADHOC`, each with its own 256-byte key. The CS key, as bytes:

      1b26dcdc9350001523a305b9809180633db3383d2f35311a85d5a72a4143c8a6
      aebda9f851c62b527977837af0fe42d5c2ea648208774f16cbe2ce34f33c6608
      41f38fa781302bc4713e528ab7baf27566819314f8691a3a60a8eb7b635f960f
      656969b251e87bdba4c38370ee3cf6f26956087ef1e229cf1b67d3136d0f4227
      abc59483dd32d263dda74341f5906685c5bb860f24892d08caa2657c0c72512d
      a33e870504e08caca30f3058a1fa8e34929cc3b2f19fa8c56966f555123fba1a
      c453637b38db8c6506dee87a67b0f19ff6ab0e52e395732b898e82265b453e43
      b2702d25b0869177e53ac82678f06f6be988628b2bccb251288b7930d0d81a59

  The same function sets the session key length N to 0x100. `0x1411a32b0`
  can override these options from named settings (`CS`, `CS_HIGH_LEVEL`,
  `CS_LOW_LEVEL`, `CS_GIVE_UP_QUICKLY_LEVEL`); this server supplies none, and
  the run shows the default key in use.
- Key-exchange key `K`: 16 bytes at `0x142bd6dd0`,
  `a977d392db0e55b99d1641c2d4f82739`, copied by the exchanger's default config
  `0x14205c250`.
- Cipher IV byte `0xea`, set by both Arcfour constructors (`0x142054ee0`,
  `0x1420552c0`, `mov word [rbx+9],0xeaea`).

### Layer 1: the datagram cipher (READ, OBSERVED)

Every UDP datagram is one DLCP frame run through RC4 with ciphertext feedback.
Encrypt `0x142054fc0`, decrypt `0x1420553a0`, key setup `0x1420550f0` (plain
RC4 KSA), per-datagram reset `0x142055580` (restores the saved S-box and sets
the feedback byte back to the IV):

    S = RC4_KSA(key); i = j = 0; fb = 0xea          # fresh for every datagram
    for each byte p:  ks = RC4_next(S, i, j)
                      c  = p ^ fb ^ ks;  fb = c      # encrypt
    for each byte c:  p  = c ^ fb ^ ks;  fb = c      # decrypt

The key is the CS link key until the key exchange completes, then the 256-byte
session key, one per link (`0x142044cc0`/`0x142044d70` build the link cipher
from the config, `0x142044ba0`/`0x142044c30` the session cipher from an
explicit key). This explains the earlier observations: a byte change at
position k shows up as a constant XOR from k to the end of the datagram, and
two clients on the same link produce the same keystream.

### Layer 2: the DLCP frame (READ `0x14205b900`/`0x14205b5c0`, OBSERVED)

    byte 0   bit 7: message flag (1 on key-exchange messages, 0 on data)
             bit 6: bytes 1.. are zlib (compress2 level 9, header 78 da)
             bits 0-5: random (time-seeded xorshift)
    byte 1-2 checksum, big-endian: ~(ones-complement sum of big-endian 16-bit
             words over the uncompressed frame with bytes 1-2 zero, an odd
             last byte as the high half), folded twice (0x14205b870)
    byte 3.. payload

Compression is used only when it does not grow the frame; when bit 6 is set,
bytes 1.. inflate to the checksum and the payload, and the checksum is over
byte 0 with bit 6 cleared plus that output. The decoder accepts uncompressed
frames, so a server need never compress. A header-only frame (3 bytes) is
valid. Header size 3 is `_DAT_143539090`.

### Layer 3: the key exchange (READ `0x14205cc40`, `0x14205c3e0`, `0x14205c960`, `0x14205cb40`; OBSERVED)

- Request, active side, 7 bytes on the wire: DLCP payload is a 4-byte nonce
  XORed with plain RC4(`K`) (no feedback), byte 0 bit 7 set. Retransmitted
  about once a second with the same nonce, newly framed: new random bits in
  byte 0 and a new checksum. Because the checksum's high byte moves by the
  opposite amount and the cipher chains on ciphertext, bytes 1-6 of a
  retransmit often come out identical on the wire, which is the repetition
  the first observation saw.
- Answer, passive side, 259 bytes on the wire: DLCP payload is the 256-byte
  session key XORed with plain RC4(`K`) (`0x1420554a0`), byte 0 bit 7 set.
  The passive side derives the key from the nonce and its own clock through
  xorshift, but the active side (`0x14205cb40`) only checks that at least N
  bytes arrived and stores them; it never recomputes anything from its nonce.
  So any 256 bytes the passive side picks become the key.
- Both directions then switch to Arcfour with the session key (state
  `Secure`, constructor `0x142054520`).

`Idle` receive (`0x142051be0`) accepts a request and turns passive only when
the config's role field is 1 or 2; one client of the run did answer the other
(OBSERVED, 25886 sent the 259-byte answers), so the CS role permits it.

### Layer 4: Npmp (READ `0x14203d8b0`/`0x14203d6f0`, OBSERVED)

    u32 BE   sequence, per sender, starting at 0 on a new link and +1 per datagram
    u8       flags: 0x80 = acknowledge this datagram, 0x40 = an acknowledgement follows
    [if 0x40: u32 BE sequence acknowledged, u8 time it was held]
    payload  (lltcp)

Maximum header 10 (`_DAT_143539040`).

Flag 0x80 (READ `0x141263d70`, `0x14203c7b0`, `0x14203c6d0`, `0x14203c530`)
is a round-trip probe. The sender sets it on a datagram at a limited rate
(OBSERVED: about every 0.5 s once a link is up). The receiver stores that
sequence with its arrival time, and its next datagram sets 0x40 and carries
the sequence and the time held as a byte; a time that does not fit a byte is
not acknowledged. The requester subtracts the held time from the elapsed time
and keeps the result as its RTT.

### Layer 5: lltcp units (READ `0x1420514f0`, `0x1420507b0`, `0x14204f0f0`, `0x1420574d0`, `0x1420559b0`; OBSERVED)

The payload is a list of units, one per stream (stream ids 0-15):

    u8       stream << 4
    u8       (type << 4) | 0x02 if data items follow | 0x01 if part B follows
             (type is a separate field, OBSERVED equal to the stream id)
    u32 BE   acknowledgement: the next message sequence expected from the
             peer on this stream (OBSERVED: 0 before anything arrived, 1 after
             a one-message item 0, 15 after a 15-message item 0)
    [0x02: u8 item_count - 1, then per item:
             u32 BE sequence of the item's first message; each message
                    takes one (OBSERVED, ninth run: a client resent its
                    15-message item 0 as an item at 1 with messages 2-15)
             u16 BE item_length - 1
             item: a list of messages, each u8 length + bytes]
    [0x01: part B, `0x142058380`, never seen in the run, unread]

### Layer 6: Clltcp (READ `0x142045f20`, `0x142033510`, state dispatch `0x142032e50`/`0x142032f80`, handlers `0x142045930`-`0x142045d80`)

A control message is one byte of flags. Encoding (`0x142045f20`):

| flag | bit on the wire | meaning (from the state machine) |
|---|---|---|
| 0 | 0x80 | SYN |
| 1 | 0x40 | FIN |
| 2 | 0x20 | not handled by any state read here (RST-like) |
| 3 | 0x10 | ACK |
| 4 | 0x08 | keepalive request (counts `KeepAliveRequest*`) |
| 5 | 0x04 | keepalive response |

States (`+0x18`, `0x1420334b0`): 1 listen, 2 SYN sent, 3 SYN received, 4 and
5 established (active, passive), 6-8 closing. Transitions:

- listen (`0x142045970`): SYN -> send SYN|ACK (`0x90`), state 3; anything else
  -> state 0.
- SYN sent (`0x142045a90`): SYN|ACK -> send ACK (`0x10`), state 4; **anything
  else, a bare SYN included, -> state 0 (closed)**.
- SYN received (`0x142045b80`): ACK -> state 5; else state 0.
- established (`0x142055660`): keepalive request -> answer keepalive response;
  FIN -> FIN|ACK, state 7.

In the run, both clients' first data item is `01 80`: one message of length 1,
flags SYN. Stream 0 carries it; stream 1 is present in every datagram with no
data and ack 0.

### Layer 6b: ports on stream 1 (READ `0x142043364`, `0x14203b0a0`, `0x142051770`, `0x14203aba0`; OBSERVED)

Once the clltcp connection is up, the domain update (`0x142043364`) runs a
port controller (`+0x188`) over lltcp stream 1: receive `0x142040cf0` ->
`0x14203b0a0`, send `0x142040e90` -> `0x14203b4c0`. A port is the lltcp
stream of the same number (`0x142042ff0` sends a port's data through the
lltcp send `0x14202f7b0` with the port as the stream id). Each message is
two bytes, a flag byte and the port (encoder `0x142051770`, flag indices 0-3
written as 0x80, 0x40, 0x20, 0x10):

| byte | meaning (handler) |
|---|---|
| `80` SYN | open; on a passive side creates the port in state 1 (`0x14203b1b0`) |
| `40` FIN | close; a passive side answers `50` FIN|ACK (`0x14203af30` -> `0x14203b2f0`) |
| `20` RST | sent on a protocol error (`0x14203b5c0`) |
| `10` ACK | with SYN, an opening port goes from state 0 to 2, open (`0x14203aea0`); with FIN, a closing port is removed |

`0x14203aba0` rejects SYN with FIN or RST, FIN with RST, and RST with
anything. A received RST erases the port with no answer (`0x14203bb60`); the
controller sends RST itself (`0x14203b5c0`, erasing its own entry) when a
SYN|ACK, FIN|ACK or bare ACK finds the port missing or in the wrong state,
when a FIN finds it already closing, and when a SYN finds an entry already
there. The passive accept (`0x14203ab30`, from the domain's accept
`0x142041d50`) answers a port in state 1 with SYN|ACK and moves it to 2. The
active open (`0x14203ad50`, from the domain's connect `0x1420423d0`) sends
SYN only when the port has neither a domain object nor a controller entry,
and creates the entry in state 0.

Above the domain, the msp CS session (`CsClientSession`, vtable
`0x142bcd428`) keeps the ports the game asked for (`+0x90`, filled by slot 8
`0x141ff8f30`) and the connections it holds (`+0x60`). Each update it drops
every connection whose state is 5, gone (`0x141ff8260`), and connects again
every requested port that has no connection (`0x141ff8f70`). Port 5 is read
on every update and each message parsed as a member list; a parse failure
closes the session (`0x141ff9a10`). A connection's state comes from
`0x142020240`: connecting 2, open 3, closing 4, gone 5. Port states map to open (2) and closing (3, 4) through
`0x14203ae30`. OBSERVED (first terminating run): each client sends `80 05`
on stream 1 in the same datagram as its clltcp ACK, waits about 20 s with no
answer, sends `40 05`, and tears the link down. The answer it waits for is
`90 05`.

OBSERVED (second terminating run, build `1d795a3`): `90 05` was taken (the
client's units gained `s5`) and the member list on stream 5 was
acknowledged. Each client then sent one item `[800e 800f]`; both were
answered and the client's units gained `s14` and `s15`. About 110 ms later,
with the server silent on the link the whole time, each client sent `800f`
again; its second answer drew `200f` and `s15` left the client's units. About
20 s later each sent `400e` and `4005` and a clltcp FIN. No data item ever
came on 5, 14 or 15. The second `800f` means the session saw port 15's
connection as gone and connected it again (`0x141ff8260`, `0x141ff8f70`);
why the port went away, and why the second `90 0f` met an entry in a state
other than 0, is not read. INFERRED: a port times out on silence from the
peer (the per-port Clltcp settings include `ReceiveIdleTime`, RTTI), which
fits a 110 ms silence before 15 went and 20 s before 5 and 14 closed.

### Layer 7: msp CS (READ `0x141ff83d0`, `0x141ff9a10`, `0x141ff9240`, `0x142005710`, `0x1420051e0`)

- `CsClientSession` opens its connection on port 5 (`0x141ff7030` ->
  `0x142004410`, `mov al,5`; `0x142004420` accepts ports 5-15).
- Once that connection is established (`0x142004010` state 3), every Update
  reads one message of up to 0x800 bytes (`0x1420040b0`) and parses it as a
  member list (`0x141ff9240`). A parse failure closes the session
  (`0x141ff8ec0`, state 5).
- Member list (`0x142005710`): one byte per member, at least one
  (`_DAT_143539028` = 1 in the dump):

      bit 7   0 = this entry is the receiving client itself, 1 = someone else
      bit 6   with bit 7 set: this entry is the server
      bits 0-4 node id (0-31), unique in the list

  `0x141ff9240` requires a self entry (stored at `+0x38/+0x39`) and a server
  entry (bit 7 and bit 6, stored at `+0xa0/+0xa1`), consistent with any earlier
  list; the remaining bit-7 entries are registered as members. Then the
  session is connected (`0x141ff9e90` -> state 3).
- msp data messages (`0x1420051e0`/`0x142005390`): u16 BE header, bit 15 =
  source present (bits 9-13 source node), bit 14 = destination present (bits
  4-8 destination node), then a non-empty payload (minimum message 2 bytes,
  `_DAT_143539020`).

### One attempt of the run, decoded (OBSERVED)

| datagram | layer content |
|---|---|
| 7 bytes, both, ~1/s | key-exchange request, nonce under RC4(`K`) |
| 259 bytes, 25886 | key-exchange answer to 1816's request |
| 17 bytes, both | Npmp seq 0; stream 0 ack 0; stream 1 ack 0 |
| 24-28 bytes, both | Npmp seq 1-2; stream 0 item 0 = clltcp SYN (`01 80`), zlib-compressed on the wire |
| 20 bytes, ~7 each | Npmp seq +1; stream 0 ack 1; stream 1 ack 0 (acknowledgements, no data) |
| silence ~1 s, then 7 bytes | the link is torn down and a new key exchange starts |

Why each attempt ends: both clients are in clltcp state "SYN sent" and each
receives the other's SYN, which `0x142045a90` answers by going to state 0.
The acknowledgements that follow are lltcp's, then the link is closed and
`LlDomain` starts over. After about 30 s the session gives up and both send
`CMD_SET_GAMERELAY_CHECK_RES` `ER_CONNECT`, `failed_reason` 2 (OBSERVED). The
retry loop needs no relay-originated timer to explain it; a listening peer is
what is missing.

## What a relay has to answer

Everything below is from the readings above. Per client source address, the
relay keeps one link (it terminates each client's link and does not forward
datagrams between clients):

1. Key exchange. On a datagram that decrypts under the CS link key into a
   valid DLCP frame with byte 0 bit 7 set and a 4-byte payload, pick 256
   random bytes as this link's session key (CHOSEN: the server's choice is
   what the client accepts, READ `0x14205cb40`) and answer with
   `encrypt(link_key, frame(0x80 | rand6, rc4(K, session_key)))`. Re-answer a
   retransmitted request with the same key until a frame arrives under the
   session key (CHOSEN; a datagram that fails the checksum under one key is
   tried under the other).
2. From then on, decrypt and encrypt this client's datagrams with its session
   key, frame byte 0 bit 7 clear, no compression.
3. Npmp: own sequence starting at 0, +1 per datagram; answer a datagram
   flagged 0x80 with 0x40, its sequence and the time held (Layer 4).
4. lltcp: acknowledge every stream the client uses with the next expected item
   sequence; send items with the relay's own per-stream sequence from 0.
5. Clltcp: answer the client's SYN (`80`) on stream 0 with one item holding
   the message `01 90` (SYN|ACK); expect `01 10` (ACK) back. Answer `08`
   (keepalive request) with `04`.
6. Ports: answer `80 05` on stream 1 with `90 05` (Layer 6b), `40 05` with
   `50 05`.
7. msp: send the member list on stream 5 once the client has opened port 5.
   For client A node 1 and client B node 2 (CHOSEN numbering): to A
   `00 c1 82`, to B `00 c2 81`, the server entry being the receiving
   client's own node and the self entry an unused node 0 (see "The slot
   records and the clients' numbering"). Then relay msp data messages between clients by
   their destination node.

Steps 1-6 are READ; the one inference in them is that the SYN|ACK goes back
on stream 0 because the SYN came on it, and the first run confirmed the
client takes it. Step 7's stream is READ; what msp needs after the list is
open (see "Open" 3).

Layers 1 and 2 in Python; the same functions, run backwards, decrypt and
verify all 64 datagrams of the run:

    def rc4_stream(key, n): ...                     # plain RC4 keystream
    def crypt(key, data, enc):                      # layer 1
        ks, fb, out = rc4_stream(key, len(data)), 0xea, bytearray()
        for k, b in zip(ks, data):
            x = b ^ fb ^ k
            out.append(x); fb = x if enc else b
        return bytes(out)
    def checksum(frame):                            # layer 2
        f = bytearray(frame); f[1] = f[2] = 0
        if len(f) % 2: f.append(0)
        s = sum(f[i] << 8 | f[i + 1] for i in range(0, len(f), 2))
        s = (s >> 16) + (s & 0xffff); s = (s >> 16) + (s & 0xffff)
        return ~s & 0xffff
    def frame(b0, payload):
        f = bytes([b0, 0, 0]) + payload
        c = checksum(f)
        return bytes([b0, c >> 8, c & 0xff]) + payload

## Nothing here is per-match secret

READ: the CS link key, `K`, the IV, and N are constants in the image; the
session key is the passive side's choice; node ids are the server's choice.
Nothing from `CMD_GET_GAMERELAY` reaches the crypto: `SetConfig`
(`0x1411497d0`) passes only `ip:port` to the CS strategy, and no read
function of this stack takes `gamerelay_index` or `grid`. A server needs no
Konami material and no new field in `/gamerelay`.

## PES 2017: the same link under another CS key

READ from `PES2017.exe` (32-bit PE, image base `0x400000`, Ghidra project
`p17r`), 2026-10-02. PES 2017's Team Play lobby connects to the
`ip_addr:port` of `CMD_GET_GAMERELAY` with this link
(`docs/pes2017-team-play-lobby.md`). The `kps` RTTI of both clients names
the same 109 classes (`dlcp`, `lltcp`, `clltcp`, `msp`, `domain`); PES 2017
carries `NTL 1.8.4c`, PES 2021 `NTL 1.11.11`, and the `kps` code below them
reads the same layer by layer.

| Layer | PES 2017 (READ) | Same as PES 2021 |
|---|---|---|
| CS link key | builder `0x35af18e`, mode 0: 256 bytes stored at `[ebp-0x110]` from `0x35af567`, beginning `f1c6b5b6b08b5603`; mode 1 (`P2P`) from `0x35af2ab`; N `0x100` at `[ebp-0x12c]` | **no** |
| Mode names | `0x35a42e5`: mode 0 reads the `CS` / `CS_*_LEVEL` sections of `proto_opt`, mode 1 `P2P` (no `P2P_ADHOC` in this build) | yes, less one mode |
| Exchange key `K` | `0x22995a0` (16 bytes, `a977d392...`), copied by `0x4243313` | yes |
| Cipher | Arcfour ctors `0x423bd8b`, `0x423c01a` (`mov word [esi+5],0xeaea`); encrypt `0x423bf34` (`c = p ^ fb ^ ks`, `fb = c`); RC4 step `0x423be5b`, KSA `0x423bc15` | yes |
| DLCP frame | decode `0x4242844`, encode `0x42423aa`: bit 7 message, bit 6 zlib (only when smaller), six random bits, checksum `0x4241f3d` (big-endian words, odd byte high, folded twice, inverted) over the frame with bytes 1-2 zero, header 3 (`0x2598d7c`) | yes |
| Key exchange | request `0x4243058` (4-byte nonce under plain RC4(`K`)); passive `0x4243435`; active `0x424369c` takes the N-byte answer, and requires **exactly** N bytes (PES 2021: at least N) | yes for a server that sends 256 |
| Npmp | encode `0x422be48`, decode `0x422c054`: u32 BE sequence, flags `0x80`/`0x40`, then u32 sequence and u8 held | yes |
| lltcp | unit `0x4235a68`/`0x4236030` (`kind << 4 \| 2 \| 1`, u32 BE ack), items `0x423c2b2` (count - 1, u32 BE sequence, u16 BE length - 1, messages), part B `0x423dba0` | yes |
| Clltcp | flag byte encode `0x4238d6f`, decode `0x4238e3f`: `80 40 20 10 08 04` | yes |
| msp CS | `CsClientSession` vtable `0x2298b00`, Update `0x41e3c3d`; port 5 (`0x41e8cc7`, `mov al,5`), ports 5-15 (`0x41e8cd7`); read `0x41e348c` (0x800 bytes) -> list parse `0x41e1f1b` -> entry decoder `0x41e97b2` (bit 7 other, bit 6 server, bits 0-4 node); self at `+0x30/+0x31`, server at `+0x90/+0x91`; port requests slot 8 `0x41e178d` (port -> mode at `+0x80`) | yes |
| msp data header | encode `0x41e8f5e`, decode `0x41e922e`: bit 15 + bits 9-13, bit 14 + bits 4-8 | yes |

Which key Team Play uses (READ): `TaskMatchSession` state 6 passes its
config at `+0x60` (`0x355fdae`), whose first word is 0 for the one `ip:port`
peer of mode 2 and 1 for Quick Match's peer list (`0x355f3f4`), through
`0x355f101` -> `0x3581081` -> `0x3580be1` -> `0x35e47c0` -> `0x35e454d`
(copies mode and level to the session config's words 6 and 7) ->
`0x359bb48` -> `0x35affc4(mode, level)` -> `0x35af90a` -> `0x35af18e`. So
Team Play keys its link with the mode-0 key. PES 2021's image holds its own
CS key as immediate stores (`mov dword [rbp+0xb0], 0xdcdc261b`) and no copy
of PES 2017's, and PES 2017's holds no copy of PES 2021's.

Not read, INFERRED the same from the identical class set: the port
controller on stream 1 (its encoder and validator were not located in
`0x41b0000`-`0x4270000`), and which ports the match layer opens in which
mode (PES 2017 has `match::Online`, `OnlineCommandController`,
`match::registry::CursorInfoRef` and the `MultiplayCommand` classes, the
names PES 2021's ports 9-15 were traced to).

Built: the hub tries each of `kps::LINK_KEYS` (PES 2021's, PES 2017's, then PES 2019's, READ from `0x141042291` and OBSERVED to open five datagrams of two PES 2019 clients, 2026-10-22)
on a datagram no session key opens, answers the key exchange under the key
it opened under, and keeps that key for the link
(`hub::Settings::link_keys`). One relay therefore serves both titles, and
the log line `key exchange answered, new link` names the client. Tests:
`kps::tests::a_request_opens_only_under_its_own_clients_link_key` (the
observed PES 2021 requests do not open under PES 2017's key and the reverse),
`hub::tests::two_pes2017_clients_get_member_lists_and_reach_each_other`,
`hub::tests::each_link_is_answered_under_its_own_clients_key`.

## TURN, the other relay, is the peer-to-peer fallback

READ. `CMD_GET_TURN_SERVER_LIST` (HTTP, url kind `GET_TURN_SERVER_LIST`,
request fields `pid`, `turn_account_param`, `turn_time_limit`; decoder
`0x141e571b0`) returns `turn_server_list[]` of `{zone, address, port,
tls_port, id, pw, origin}` plus `server_certificate` (base64) and
`server_certificate_data_size`.

Consumers:

- `ConnectTurnTask` (Action `0x1411e76e0`, a singleton `0x14370cbf8`) is
  created by `0x141148f30` for config mode 1 only. States: 1 `0x1411e7980`,
  2 `0x1411e77b0` (fetches the list by creating `CmdGetTurnServerList` through
  `0x141172ff0`, requires `NOERR`, retries up to four times ten seconds apart
  through `0x1411e79d0`, and ends at state 5 with nothing done when the list
  is empty), 3 `0x1411e7a60` (sends the client's allocated relay address as
  `CMD_SEND_TURN_ADDRESS_DATA`, `address` base64 and `address_data_size`,
  and waits for `NOERR`).
- The strategy choice in `0x1411af8a0` for mode 1: the list itself
  (online system `+0x78`, vector of `0x48`-byte entries) being empty selects
  plain `MultiplaySessionStrategyP2pFullMesh` (direct UDP only, `0x141232050`).
  A non-empty list selects by the variable `turn_mode` (`0x142896818`,
  default 0): 0 `...WithTurn` (`0x141234b10`, direct first, TURN as fallback),
  1 `...TurnOnly` (`0x1412333e0`), 2 WithTurn, 3 plain, other WithTurn. The
  variable `direct_online_turn_mode` (`0x1428967e0`) plays the same part when
  the client's `+0xf0` setting is 2.

This server answers `CMD_GET_TURN_SERVER_LIST` with `result` alone, so every
P2P session today runs as plain `P2pFullMesh`: addresses from the member
records or nothing.

## Co-op group members carry no addresses on the client

READ, and OBSERVED by gdb (`coop3`, break at `0x141139a5b`: the teammate's
relay record `rec0 25e4c2a 0 0 0 0 0 0 0 0 0 0 1`, every address word zero).

The relay builder `0x141139660` copies the opponents' addresses out of the
group member records (`0x68` bytes each). Those records are built by the two
co-op push handlers, `CMD_WATCH_COOP_GROUP_MATCHING` (`0x141114150`) and
`CMD_WATCH_COOP_MATCHING` (`0x141114960`), through the converter `0x14105d420`.
The converter and the loops around it copy `pid`, the name record, the owner
and guest flags, `matching_order`, and the side or power level; they never
copy `host_addr`, `reflexive_addr` or `relayed_addr`, although the decoders
(`0x141dcde30`, `0x141dd2170`) do decode them. This is independent of what the
server sends. The quick match `FOUND` push uses a different, larger record
(`0xe0` bytes, handler `0x141105840`).

So a co-op member's address in `R+0x60` is always zero, and the plain
`P2pFullMesh` strategy has nothing to connect to. This matches the
`ER_CONNECT`, `failed_reason` 2 seen in P2P mode.

## Which path co-op can take

| path | needs | client support | cost here |
|---|---|---|---|
| P2P, no TURN (today) | member addresses | co-op never supplies them | cannot work |
| P2P with a TURN list (`WithTurn` or `TurnOnly`) | a TURN server, credentials in the list, `CMD_SEND_TURN_ADDRESS_DATA` relayed to peers as `CMD_WATCH_TURN_ADDRESS_DATA` | present for mode 1 | RFC 5766 server, plus the address push; whether `WithTurn` takes the TURN branch for a peer with a zero address is not read yet |
| SC relay | the server end of DLCP, Npmp, lltcp, clltcp and msp (constants all in the image) | present for mode 0 | built (`[game_relay]`, terminating); layers 1-6 read and checked against a capture, the msp stream a setting until a live run settles it |

## The terminating relay, `[game_relay]` (built, run three times live)

Code: `crates/pes-server/src/game_relay/` (`kps.rs` the wire layers, `hub.rs`
the per-port state, `mod.rs` the sockets and the per-match ports described
under "The forwarding relay" below, which are unchanged). One `Hub` per match
port keeps one link per client source address and does steps 1-6 of "What a
relay has to answer":

- **Key exchange**: a datagram that opens under the CS link key as a 4-byte
  exchange request gets a 259-byte answer carrying 256 random bytes as the
  session key. The same nonce again before the link is secure gets the same
  key; a new nonce starts a new link (the client's own restart). A datagram is
  tried under the link's session key first, then under the link key.
- **Frames**: bit 7 clear, six random bits, never compressed; the client's
  compressed frames are inflated (OBSERVED: its SYN and some acknowledgement
  datagrams are compressed).
- **Heartbeat**: every established link gets a datagram at least every
  20 ms (CHOSEN, the client's own cadence is about 19 ms), with a unit for
  every open port's stream. Unacknowledged items go again only after 200 ms.
- **Npmp**: own sequence from 0 per link. A client datagram with flag 0x80
  is answered at once, and that answer carries 0x40 with the sequence and
  the milliseconds it was held (CHOSEN unit; the answer goes out within the
  same receive, so the value is about 0 in any unit).
- **lltcp**: one unit per stream for streams 0 and 1 always (as the client
  sends them), plus any stream the client used or the server has items on;
  `kind` mirrors the stream id (OBSERVED, the client's own units). Items are
  accepted in sequence only (a duplicate or an item past a gap is
  acknowledged with the next expected sequence and dropped). Every
  unacknowledged server item rides in each datagram to that client and is
  sent again every 200 ms until acknowledged (CHOSEN). One message per item
  (CHOSEN). A datagram carrying items is answered at once; one carrying only
  acknowledgements is answered when the server has been silent on that link
  for 100 ms (CHOSEN), so the two ends never acknowledge each other's
  acknowledgements.
- **Clltcp on stream 0**: SYN -> SYN|ACK (`90`), ACK -> established, keepalive
  request (`08`) -> response (`04`), FIN -> FIN|ACK (`50`), `20` -> closed.
- **Ports on stream 1**: `80 p` -> `90 p` and port p open; a SYN for a port
  already open is not answered (the client resets a port that gets a second
  SYN|ACK, traced); `40 p` -> `50 p` and closed; `20 p` closes with
  no answer; a message the client's own check would reject is logged and
  ignored. A port's stream is sent only while the port is open.
- **Clltcp close**: the client's ACK after the server's FIN|ACK closes the
  connection.
- **Member list**: sent as one item on port and stream `member_list_stream`
  (5, READ) to a member whose connection is up and who has opened that port,
  once as many members are ready as players asked `CMD_GET_GAMERELAY` for
  the match, or 5 s after the first one is (CHOSEN). Members are nodes 1,
  2, ... in order of first key exchange (CHOSEN); each member's list gives
  its own node as the server entry and 0 as its self entry, so every client
  numbers the match alike. A member ready later, or
  one whose link restarted, gets the list, and everyone whose list changed
  gets the new one. The list is retransmitted until acknowledged.
- **Data ports** (streams past 1 other than the member-list port, while
  open): each item is relayed verbatim, as one item, on the same stream, to
  every other member (CHOSEN: the bytes carry no node address, see "Data on
  the ports"). Bytes a client puts on the member-list port are logged and
  not relayed, since the peer parses every message there as a member list.
  Data for a member whose port is not open yet is held until it is.
  The source node is overwritten with the sender's. A message addressed to
  node 0 is logged and dropped.

`mode = "forward"` keeps the first experiment below for capture runs.

Tests (`cargo test -p revoserver --bin pes-server game_relay`): the observed
run's key-exchange requests, the answer and its session key, a compressed
and an uncompressed secure datagram and both SYNs decrypt, inflate, checksum
and parse, and re-encode byte for byte where the client did not compress;
two simulated clients built from the same encoder go through key exchange,
SYN/SYN|ACK/ACK, member lists, a relayed data message both ways and a
keepalive, against the hub directly and over real UDP through a match port;
retransmission, the member-list grace and key-exchange retransmits each have
a test. Two tests replay the first terminating run's sequence: SYN, then
ACK and `80 05` together, answered with `90 05` on stream 1 and the member
list on stream 5, then an Npmp acknowledgement request answered with its
sequence, then `40 05` answered `50 05`; and a client that has not opened
port 5 gets nothing on stream 5.

The runs below, through "The slot records and the clients' numbering", are a chronological log of the bring-up. The final state is in the sections after it (the forwarding relay, the PES 2019 co-op runs played to full time, "Limits and failure modes") and in `docs/coverage.md`.

### The first terminating run (OBSERVED 2026-10-01, build `9a6ec72`)

Two retail clients, co-op Casual Match vs COM. Per client, repeating: key
exchange answered, link secure, SYN answered `90`, clltcp established, then
`80 05` on stream 1 in the datagram that carried the ACK. Once both were
ready the member lists (`01 c0 82`, `02 c0 81`) went out on stream 5 and were
retransmitted, never acknowledged; the client never sent a unit for stream 5.
Npmp flag 0x80 arrived about every 0.5 s. About 20 s after `80 05` the
client sent `40 05` and started a new key exchange. Both clients stayed on
"Checking Connection Status"; the World pushed `CMD_WATCH_GAMERELAY_CHECK_RES`
`ER_MATCHING_RETRY`. Steps 1 and 2 of the checklist below passed; step 3
showed the port open on stream 1, which this build did not answer. The port
controller and the Npmp probe above were read from the client after this run
and are now answered.

### Data on the ports (OBSERVED, third terminating run, build `1932aba`)

With the heartbeat, ports 14 and 15 stayed up and each client sent one item
on port 15: 15 lltcp messages of at most 16 bytes. The first starts `40 dd`,
the next thirteen `8f`, the last `8c`; after those headers the data is 14 +
13 x 15 + 12 = 221 bytes, and 221 is 0xdd. So a record is framed as a u16
of 0x4000 plus its length, then continuation messages of 0x80 plus the bytes
each carries (INFERRED from these bytes; the code that builds it, under the
port send `0x142042ff0` in the lltcp stream write `0x142039340`, is not
read). The 221 bytes are zlib, and inflate to a MessagePack map:
`msgid` `CMD_REVISION_CHECK`, `rqid` 15, the sender's `pid`, `name`,
`revision` `unknown/unknown`, `param_check_sum`, `entry_check_sum`,
`is_request` 1. Both clients sent the same request with the same check sums.
No msp node header appears: `40 dd` read as one would name node 13, which
no member list gave out.

The relay of build `1932aba` took `40dd` for an msp header, overwrote the
first two bytes of every message with a node header, and relayed each 16-byte
message as an item of its own, so the peer received a broken record. About
100 ms later each client reopened port 15, reset it, and 20 s later closed
5 and 14 and the connection. The client then reported
`CMD_SET_GAMERELAY_CHECK_RES` with `cmd_err`
`CMD_SET_GAMERELAY_CHECK_RES:ERR_CLIENT_SENDFAIL` and `abnormal_disocn`
`YES`. Where the client raises `ERR_CLIENT_SENDFAIL` is not read.
INFERRED: each client waits for the peer's answer to its
`CMD_REVISION_CHECK` (`is_request` 0) on port 15. The relay now forwards
items verbatim (`kps::port_records` and `record_msgid` only decode them for
the log).

### The port-15 reset, settled by a trace (OBSERVED, run 8, build `07e295d`)

Client A under a gdb session with breakpoints on its port
controller for port 15 (spec in the session scratchpad, `relay-run5.spec`).
The client connected port 15 once (`0x14203ad50`, from `0x142042472`), took
the relay's `90 0f` (`0x14203aea0`, flags SYN|ACK: state 0 to 2), and sent
the 221-byte `CMD_REVISION_CHECK` on stream 15 (fifteen lltcp sends from
`0x1420430dd`). Then a second SYN|ACK for port 15 arrived; with the port in
state 2 the client sent RST (`0x14203b5c0` from `0x14203b2cf`), erased the
entry (`0x14203bb60`), reported the port gone, msp dropped the connection
(`0x141ff82fb`), closed it (`0x14203bdb3` -> `0x142042162`) and connected
again. The relay's log for the same moment shows where the second SYN|ACK
came from: the client's stream-1 item 1 `[800e 800f]` was answered `#1[900e]
#2[900f]` and acknowledged, and about 230 ms later the client's item 2
carried `800f` again, with no `[CONNECT15]` behind it on the client. The relay
answered that `#3[900f]`. No relay retransmission was involved. The relay
now leaves a SYN for a port it already holds open unanswered. Why the client
puts the same SYN on the wire twice is not read (INFERRED: its stream-1 send
loop `0x142040e90` keeps a message buffered and sends it again when the
lltcp send returns 0). The ~100 ms reopen of runs 2-4 is the same event.

### Sequence numbers count messages (OBSERVED, run 9, build `a82c9bb`)

With the duplicate SYN ignored, port 15 stayed open, and each client kept
resending its record: item 0 (15 messages) was followed by items at 1
(messages 2-15), 2 (3-8), 3 (4-10), 4 (5-10), and so on, all relayed again.
The relay was counting one sequence number per item, so it acknowledged 1
after a 15-message item, and the client resent from message 2. The client's
own acknowledgement of the relay's 15-message item was 15 (and 8 while it
had taken only 8). The relay now counts one sequence number per message on
both sides: it takes only the messages that continue a stream, relays only
those, acknowledges the next message, and resends its own unacknowledged
messages from the client's acknowledgement on.

### Run 10 (OBSERVED, build `9e7812b`) and what the client does with port data (READ)

Each client's record went out once. Client A's arrived before B had opened
port 15; the relay held it, then threw it away when B's SYN for 15 arrived
(it started the stream over), so B never received it (B's units stayed at
`s15 ack 0`). B's record reached A (`ack 15`). Neither client sent anything
more. At 60 s after the ports opened both sent FIN for 14, 15 and 5 and a
clltcp FIN, then `CMD_SET_GAMERELAY_CHECK_RES` `ER_CONNECT`,
`failed_reason` 6 (earlier runs: 2). The relay now keeps data held for a
port when the port opens.

READ from the client, to place the record:

- `CMD_REVISION_CHECK` is a multiplay command (`multiplaycommandautomake::
  CmdRevisionCheckSend` / `CmdRevisionCheckReceive`, vtables `0x14281f940`,
  `0x142897b80`). The handler (`0x141005c80`) takes a received check whose
  sender node is in the session's member array; when `is_request` is set and
  the sender is not itself, it answers the sender with `is_request` 0
  (`0x141006600(this, 0, sender)`), then records the sender's result
  (`0x141000200`). A send goes to one node (`0x1411564d0`) or to all
  (`0x1411564c0`, which also loops the command back to the sender itself).
- Received bytes are attributed per port by the node the msp session read
  returns (`0x1411ed9b0`, ports 14 and 15 only, reading through `0x1411b3940`);
  bytes from a node not in the member map are logged and dropped.
- The msp CS session gives each port one of two modes (from the game's open
  request, slot 8 `0x141ff8f30`). Mode 0, raw: a send is allowed only to the
  client's own node, and a read reports the client's own node as the source
  (`0x141ff97a0`). Mode 1: each message carries the u16 msp header; a send to
  a member sets bit 15 and the member's node (bits 9-13), and a read requires
  bit 14 and takes the source node from bits 4-8 (`0x141ff9b10`,
  `0x141ff97a0`, header `0x1420051e0`).
- The record on port 15 has no msp header, so port 15 is a raw port. Bytes
  the relay puts on a raw port are attributed to the receiving client itself.
  The relayed peer request therefore reads to the receiver as its own (no
  answer is owed to itself), which fits run 10.

Not read: which mode each port has (14 and 15), what the client waits for
before the check succeeds, and what `failed_reason` 6 means. The debugger
spec `relay-run11.spec` (session scratchpad) prints the port modes, every
msp CS send with its destination node and port, every multiplay broadcast
and to-node send, every received command with the node it is attributed
to, and the revision check's reply, already-have and record calls. No
server answer to the check is built until that run says who it must come
from and on which port.

### Run 11, traced (OBSERVED, build `3dccf74`)

Client A under the debugger (`relay-run11.spec`): the game opens port 14 in
mode 1 and port 15 in mode 2 (`0x141ff8f30`, the stored mode). Its revision
check goes out as a broadcast (`0x141006600` is_request 1, dest -1, then
`0x1411564c0`); no `0x141ff9b10` send was hit, so mode-2 sends do not pass
the msp CS send. The only received command was its own loop-back
(`0x1411ec740` from `0x1411ee0c8`, the loop-back queue, sender 0); the peer's
record, relayed verbatim, was never dispatched. Both records crossed (each
link `s15 ack 15`). The session ended 60 s after the ports opened with
`ER_MATCHING_RETRY` and `GNCX_0004`.

READ (`0x141ff97a0`): every port not in mode 0 is read through the msp
header, which must have bit 14 and gives the source node in bits 4-8. The
relayed record began `78 da`, which reads as bit 14 with node 13. The relay
now delivers each record of ports 14 and 15 with the header `0x4000 |
source << 4` in front of it and frames the result the way the client frames
records (`kps::frame_record`, which rebuilds the client's own 15 messages
byte for byte from its 221-byte record). On port 15 (mode 2) a record goes to
every other member; on port 14 (mode 1) a record must start with the bit-15
header naming its destination member (READ `0x141ff9b10`), which is
stripped. Not read: whether the multiplay layer's member map is keyed by the
msp node numbers of the member list (its loop-back sender was 0, while the
list gives the client node 1).

### Run 12, traced (OBSERVED, build `b3955b8`)

The relay delivered each record as one framed message sequence with the
source header inside the first piece (`40 df 40 10 78 da ...`). The traced
client read port 15 one lltcp message at a time and took the first two bytes
of that message as the msp header: `[PORTREAD] src=13 port=15 len=14`,
`[NOMEMBER] src=13`. So on a framed port every lltcp message is one msp
message, header first, and the `40 dd` / `8f` piece bytes the client sends
are its multiplay layer's own framing inside the payload. The relay now puts
the source header in front of every message and otherwise forwards the
sender's messages unchanged (port 15: to every other member; port 14: the
bit-15 destination header replaced by the source header). The section above
that describes delivery as one reframed record is superseded.

### Run 13 (OBSERVED, build `fd26fc2`): the revision check passes

With the source header on every message, the traced client read the peer's
port-15 messages as node 2, answered its `CMD_REVISION_CHECK` and recorded
it; both clients went on to exchange `CMD_READY_FLAG`, `CMD_ALLREADY_FLAG`,
`CMD_USER_DATA_SYNC`, team data and `CMD_MATCH_MENU_STADIUM_LIST` on port
15, the relay check reported `NOERR`, and both reached the co-op pre-match
screen and Kick Off. While the match loaded each client opened ports 9-13
(trace: 9, 11, 13 mode 0; 10 and 12 mode 2). Node 2 sent one 8-message item
on port 10 (first message `7a000000cc000000...`) and node 1 one 4-byte
message (`04000000`); the relay forwarded them verbatim, so each receiver
read their first two bytes as the header (node 16) and dropped them. Both
clients then reported `LOAD_TIMEOUT` (`MMGC_0002_0_262143`) about 60 s later.
Ports 10 and 12 are now treated like 15 (source header on every message);
mode-0 ports stay verbatim.

### Run 14 (OBSERVED, builds `d064169` + `40fb2be`): into the stadium

With real teams named and ports 10 and 12 behind the source header, both
clients loaded into the stadium. Port 10 carried the load-time transfer
(node 2 sent about 680 messages from 21:55:00 to 21:55:06; node 1 answered
`04000000` items). Then, on the mode-0 ports opened at 21:55:00:

- 21:55:22 node 2 sent one 16-message item on port 11 (`00013136365dc002
  000173c100cbe5cb ...`), forwarded verbatim; node 1 acknowledged all 16 and
  sent nothing on port 11 at any time.
- 21:55:33 each client sent `80` on port 9; each acknowledged the other's.
- Nothing more on 9, 11, 13 for 60 s. 21:56:33 each sent `fb` on port 9 and
  three bytes on port 13 (`0fa090`, `148090`), then closed every port and the
  connection. The clients reported `OUTPLAY_LONG`, `VIXT2215_0x14000000`.

READ: on a mode-0 port the msp CS read reports the reading client's own
node as the source (`0x141ff97a0`), and a mode-0 send may only name the
sender's own node (`0x141ff9b10` -> `0x141ff9e00`). Which in-match code
reads ports 9, 11 and 13, and what it does with bytes reported as its own,
is not read; `OUTPLAY_LONG` is one of the abnormal-end reasons in the
string tables at `0x142adfc20`/`0x142adfde0`, raiser not found. No relay
change is made for these ports until that is read: the debugger spec
`relay-run15.spec` (session scratchpad) prints every port open with its
mode, every send on 9, 11 and 13 with destination node, length, first bytes
and caller, and every raw read with port, length, first bytes and the caller
of `onlinesystem::CsClientSession::Recv`.

### Run 15, traced (OBSERVED): the raw in-match ports

Client A (node 1): every port is opened from `0x1411fd834` (9, 11, 13 mode
0; 10, 12 mode 2). A read B's `80` on port 9 (one byte, reported as its own
node) and then sent its own `80`; 60 s later it sent `fb`; at the end it read
B's three bytes on port 13 (`159090`) and sent its own (`12b070`). A never
read anything on port 11 and never sent on it, although its lltcp
acknowledged B's 16-message item there (sent 22 s after the ports opened).
Both clients again ended with `OUTPLAY_LONG`.

READ, the match-network layer around these ports (`0x141244xxx`, session
facade `0x1411b3940` read / `0x1411b3a30` send to a node / `0x1411b3af0`
send to all): the port-9 reader (`0x141244740`) switches on a session role
(`0x1411b3700` -> `0x141162470`, field `+0x758`); in roles 0 and 3 it keeps
a message only when its source equals the node `0x1411b3630` returns, which
is the session's own node list (`0x141ff8ac0`, the member list's self entry).
A raw read reports the client's own node, so that check passes for relayed
bytes. Readers exist for ports 13 (`0x141244cf0`), 10 (`0x141244d30`), 12
(`0x141244e50`) and 6-8; the port-11 reader is not found. What `80`, `fb`
and the port-11 item mean, and what each role waits for, is not read. The
spec `relay-run16.spec` prints the port-9 reader's role and the source it
kept or dropped, every send on 9, 11 and 13 with destination and caller,
and every raw read with its caller.

### Run 16, traced, and the in-match ports read (READ)

Client A (node 2 this run) sent the port-11 item: 16 messages of 16 bytes
and one `ff`, each to its own node (`0x1411b3a30`, dest 2, from the port-11
sender `0x141245400` called by `0x14214d4a0`); then read B's `80` on port 9
and kept it (`0x141244740` path D, role 0, src 2 == want 2), sent its own
`80`, and 60 s later `fb`.

What the code says (MatchOnlineSession, `MatchOnlineSession.cpp`):

- The session role (`0x1411b3700`, `+0x758`) decides where every in-match
  send goes: role 0 sends to the node `0x1411b3630` gives (the client's own
  node, i.e. through the CS session to the server), roles 1 and 2 send to all
  (`0x1411b3af0`), role 3 sends nothing (`0x141244eb0`, `0x1412451b0`,
  `0x141245400`). The clients run in role 0: everything goes to the server.
- Port 11 (`0x14214d4a0`) is a one-shot blob: a player/command table built
  from match state, encoded (`0x142176780`) and cut into 16-byte messages.
- Port 9 is the per-frame command stream. The sender (`0x142177b80`) takes,
  for each player in the per-node player list (`MatchOnlineSession+0x7d0`,
  entries of node id, count and player indices), the commands of the players
  this node controls, sets one mask bit per list position (0x80 first), and
  sends mask and commands (`0x14214d450`); `fb` (`0x1421782a0`) and `e1`
  (`0x1421782e0`) are single-byte specials. Each command starts with a byte
  whose low 7 bits pick its length from a table (`0x140a66340`), bit 7 a
  flag, `fc` a prefix, and values from `f8` up special (`0x142179d30`).
- The receiver (`0x142177340`) looks up the player list of the node the read
  reports and assigns the commands to that list's players by the mask. In
  role 0 the read reports the client's own node, so a relayed packet is
  applied to the client's own list as if it were the server's merged frame.

INFERRED: in SC mode Konami's server was the hub of this lockstep stream:
it took each client's per-frame command packet and returned one packet per
frame with every player's commands under one mask. Forwarding a peer's
packet unchanged cannot produce that. Not read yet: the mask framing on the
wire (`0x14125b4b0` / `0x14125b3a0` / `0x14125b180`), how the player list is
built in SC mode (which players sit in the own node's list), and frame
pacing. `relay-run17.spec` prints the receiver's view (mask, src, own node,
the player-list table) and the sender's packets.

### Run 17, traced (OBSERVED), and port 9 framed by the relay

The only hit on the traced client in the whole match: `[TX9] len=1 mask=80
first=80`, and no `[RX9]`: nothing reached the command receiver. READ: the
role-0 port-9 reader (`0x141244740`, paths A and D) passes every message
through the frame parser (`0x14125b180`) and keeps it only as a frame; the
frame's node selects the player list the commands are applied to. The
serialiser (`0x14125b3a0`) writes one byte `node << 3 | mask >> 5` and then
the command bytes. A client's own sends go out unframed because its frame
table is empty (`0x141244e80` clears the mask), so the server is the one
that frames them. The relay now delivers each port-9 message as
`[sender's node << 3 | 0x80 >> 5] + message` (node 1: `0c`, node 2: `14`),
to every member including the sender (INFERRED: the receiver's
`src == own` branch counts the client's own bytes, and the client waited
after its first packet). CHOSEN: mask 0x80 (list position 0, what the
client used for its own packet). The parser (`0x14125b200`) is the serialiser's
inverse: node = first byte >> 3, mask = first byte << 5, commands = the rest,
which must not be empty. Not read: whether the player list for a node in
the SC role puts that node's player at the position the mask names.

### Run 18, traced (OBSERVED): frames reach the receiver

On traced client A (node 1): `[RX9] mask=80 src=1 own=0 entry=0
entries=2` (its own echo, framed as node 1, no player list),
`[RX9] mask=80 src=2 own=0 entry=<non-zero> entries=2` (the peer's frame
found its list), and `fb` under node 1 again without a list. The
receiver's own node (`0x14214bf60`, through `0x14125af90` to the msp
session's `+0xa1`) is the node the member list marks as the server, 0. The
relay now frames a client's own echo under the server's node and the peer's
packets under the peer's node. The table's node ids themselves are still to
be printed (the run-17 spec put three breakpoints on one address, and gdb runs
only the first one's commands; `relay-run19.spec` moves them apart). The
abnormal-end code `OLXH_0005` that appeared in this run is not a string in
the image.

### Run 19, traced (OBSERVED): the lockstep stream runs, play does not start

Player lists on traced A: `[TAB0] node=0 count=1 players=1`, `[TAB1]
node=2 count=1 players=0`. Both frames resolve (own echo as node 0, peer as
node 2), and port 9 ran from 23:17:02 to 23:18:03 at about 13 packets per
second per client: almost every packet `fa`, some `80`, `e8`, and `fb`
(alone or with `fa`). Port 13 carried one 3-byte message from each client
about every 0.25 s; port 11 one item from node 2. The session still ended
60 s after port 9 started with `OUTPLAY_LONG` and `VIXT2215`, as in runs
14-17 where the stream never started, and the gate saw no game phase after
`GAMELOAD`.

READ about the stream: `fa` is the "same as the previous frame" marker
(`0x142179c80` replaces a frame identical to the last one with `fa`); `fb`
is sent by `0x1421782a0`; `e8` is built by `0x142178050`, one per local
player whose state `0x14214e8c0` reports set; a command's low 7 bits select
its length (`0x140a66340`), and the receiver acts on ids `0x61`, `0x63`
(`0x1421528a0`) and `0x67`. The frame advance (`0x142170220` with
`0x1421771a0`) waits until every active player slot has commands for the
frame. Port 13 is parsed as a list of value pairs by a different module
(`0x141222590`, state `+0x134 == 1`) and looks like latency or clock data.
No reader of port 11 exists in the match-network layer: in role 0 it is
sent to the server only. What starts play after the intro, and what the 60 s
limit waits for, is not read; `relay-run20.spec` prints who sends `fb`, `e8`
and `e1`, every command `0x63` received, and the port-11 sender.

### Runs 20 and 21 (OBSERVED): kickoff reached, the states diverge

Both clients reach the lined-up kickoff screen (clock 0:00, a countdown),
then show "connection quality has deteriorated significantly" and abandon
the match. Run 21 (no debugger): `SYNC_FAILED`, `RMYN393_0x12000001`.

The sync check is on port 12 (mode 2, relayed with the source header):
once a second each client sends 8 bytes, a little-endian u32 that grows by
216 each second (a frame counter) and a u32 checksum. Both clients sent the
same values from frame 216 through frame 3672 (23:39:01-23:39:17); at frame
3888 they differ (node 2 `525a`, node 1 `aca9`) and each then sends
`01000000`. Between those two checks node 2 sent the first port-9 frame
carrying a real input (`d200007f0000000000ff0a`, 23:39:18.52); every frame
before it was `fa`, `80`, `e8` or `fb`. So the lockstep stays in step while
no input is carried and diverges with the first input. Not settled: whether
the two clients store that input at different frame indices or for
different players. `relay-run22.spec` prints, for every command the
receiver stores, the frame's node, the player, that player's frame index and
the command id; one run traced on each client shows where the two
sequences part.

### Run 22a, traced (OBSERVED): the commands arrive identically

On traced client A (node 1, player 1) every received port-9 frame was
stored at the next index of its player's ring, for both players, with the
same sequence the gate log shows each client sending: indices 0-2 `80`,
`e8`, `80`; then `fa` (decoded as `e7`); node 2's input (`d2...ff09`,
message 921) at player 0's index 920 and its following `80` at 921 (one
`fb` earlier is not stored); both rings end at index 1300. B's own frames
reach B in the same order under node 0. So what the relay delivers is the
same on both clients; the sync check (port 12) still fails a few seconds
after node 2's input.

READ, the command store (`0x142176ef0`, constructed by `0x142176b60`): a
player's command for frame k sits in a ring of N slots at k mod N; `e7`
returns the player's previous command, ids 0x63 and 0x68 a default; the game
asks for frame k without checking the ring's count. The receive loop
(`0x142170220`) asks `0x1421771a0` whether every active player has a command
for the frame and stops reading early otherwise, but a per-player flag lets
a player's missing command be passed over. If one client plays frame k
before the peer's input for k arrives, it plays the stale slot, and the two
states part on the first real input: the observed pattern.
`relay-run23.spec` prints every "not yet" or "ahead" answer of that check
with the frame, the delay and both players' counts and flags, beside the
stores.

### Run 23, traced (OBSERVED): the client waits for every input

On A, the frame check answered "not yet" until player 0's command for the
frame was stored (frames 916-924 around B's input at index 920), and A
played frame 920 only after it. Frames are not played on stale input. The
divergence is in what the input does.

READ, where the player table comes from (`0x14216e6c0`, state 1): for each
of the 24 player slots of the match setup the record's byte +2 names the
node controlling it and +3 says it is a human slot; the table at
`MatchOnlineSession+0x7d0` groups slots by that node, with the client's own
node (`+0x7d0` itself) set from the caller. A's table put A (its own node 0)
on slot 1 and B (node 2) on slot 0. Where the slot records' node bytes are
filled is not read, and B's table cannot be traced. If B also took slot 1
for itself, B's input moves slot 1 on B and slot 0 on A: the observed
pattern. `relay-run24.spec` prints every active slot record on the traced
client.

### The slot records and the clients' numbering (READ, not settled)

The 24 slot records the lockstep table is built from are the match
registry's `CursorInfo` (`match::registry::CursorInfoRef`, vtable
`0x1425a0638`, 0x74 bytes each; held at `match::Online+0x1a0`, its `+0x20`).
Byte +0 is the side (0, 1, 2), +1 the slot index, +2 the controlling node
(0xff when free, set by the record initializer `0x140a56010`), +3 marks a
human cursor, +4/+5 per-side flags, +0x14 a user id. Readers: the table build (`0x14216e6c0`, called through
`OnlineCommandController` slot 42 from `match::Online` `0x142146c40` with
the own node from `0x1421465b0`), `0x142146b60` (is any own cursor set) and a
copy into save data (`0x14215e310`). The pre-match writer of +2 is not found.

At load the clients exchange the records (READ). `0x142168910` snapshots
the registry into a 0x1ec10-byte blob (byte 0 = own node, records at +4),
and the state machine `0x142168030` sends all 24 records as multiplay
command 1 (`0x142154e20`, each record MessagePack-encoded by `0x142156a50`,
node byte verbatim), then merges what arrives in `0x1421689c0`: for every
received message, a record is copied into the local blob only when its +2
equals the sender id the receive layer attached to that message (message
+0x20, set when the message object is created in `0x1421515a0`). After the
remaining exchanges `0x142155480` writes the blob back into the registry;
records whose node is not the blob owner's get +0x10 reset to -1. So a
client's cursor reaches its peer only if the node it writes into its own
records is the id its peer knows it by. Through this relay a client's own
node is 0 (the member list's server entry) while its peer knows it as 1 or
2, so a record written with the writer's own node is never adopted.

OBSERVED (run 24, A traced, `[SLOT]` and `[ADOPT]`): A's table had slot 0
node 2 (B's human), slot 1 node 0 (A), slots 2-4 node 2 side 2 (the COM
players, owned by B). A's own loopback copy came from sender 0 with A's
slot as 0 and the rest as 2. B's records came from sender 2 with B's slot
0 and the COM slots 2-4 as node 0 and A's slot 1 as node 1. Each client
writes itself as node 0 and its peer under the peer's relay node; A
rejected every record B owns, and B, by the same rule, A's. Both agree
that B owns the COM slots.

The relay now gives each client a member list whose server entry is that
client's own node (A: 1, B: 2) and whose self entry is 0, which no member
has; port-9 frames to the sender and to its peers carry the sender's node,
and the port 10/12/14/15 source headers already did. Each client then
writes `[2, 1, 2, 2, 2]` for slots 0-4 and adopts every record its peer
owns (test `both_clients_number_the_match_alike_and_adopt_each_others_slots`
models the exchange with the run-24 values).

Numbering: a client's own node in the match layer is the member list's
server entry (`0x1421465b0` -> `0x14214bf60` -> `0x141ff8890`, `+0xa1`), 0
for both clients, while a peer is known by the source node the relay puts on
its messages. So A numbers the match {A: 0, B: 2} and B numbers it
{B: 0, A: 1}. Each table is consistent in itself; if anything in the
cursor assignment orders or compares node ids, the two clients assign
cursors differently, which would produce exactly the observed split (a
peer's input moves one cursor on one client and another on the other).
Run 24 showed the difference does matter, through the record exchange
above; the relay change is described there.

## The forwarding relay, `[game_relay]` `mode = "forward"` (built, run once)

The hypothesis it tests: the relay's job is mostly forwarding, and the `kps`
key exchange (`dlcp`) runs end to end between the two clients, so a server
that passes each client's datagrams to the others of its match lets the
active side's 7-byte request reach a passive side that answers it. Whether
either client takes the passive role when it is told `SC` is not read, so this
is a measurement, not an implementation.

Code: `crates/pes-server/src/game_relay/`, wired in `main.rs`; the answer is
in `crates/pes-service-gate/src/assets.rs` (`match_service`, `GameRelay`).

- **One UDP port per match**, from `port_first..=port_last` (CHOSEN default
  41000-41099), bound when the first player of the match asks
  `CMD_GET_GAMERELAY` and handed to every later asker of the same match.
- **The match key** is the World's room id for the match, looked up by the
  request's `pid` (`pes2021_world::match_of_player`, which reads the map
  `CMD_GET_MATCHID` already answers from). `coop_pair` opens one room for both
  groups and quick match one for both players, so every player of a match
  gets the same key. CHOSEN as the simplest reliable key: `CMD_GET_GAMERELAY`
  carries only `msgid`, `rqid`, `urltype` and `pid` (OBSERVED), so a pid set
  cannot be read from the request, and this map is written when the pairing
  push is rendered, which precedes the client's `CMD_GET_GAMERELAY`.
- **Forwarding**: every source address that sends to the port is remembered
  (up to 8, CHOSEN: six co-op players and room for a source port that
  changes), and each datagram is sent verbatim, from the match's port, to
  every other remembered source. Nothing is answered, decrypted or parsed;
  a datagram that arrives while its sender is alone on the port is dropped.
  Sources are not checked against the match's players (a seam: binding them
  to the players' TCP addresses would be the first step for a public
  deployment).
- **Release**: a port with no datagram for `idle_secs` (CHOSEN default 120,
  above the client's 30-second relay check) is closed and its match
  forgotten. A later `CMD_GET_GAMERELAY` for the same match binds a new port.
- **Who is told `SC`**: a PES 2021 player in a co-op group or room
  (`pes2021_coop::in_coop`) whose pairing has been rendered, and with
  `quick_match = true` any paired player. Everyone else, and a player with no
  match (logged at warn), falls through to `[relay_probe]` if it is on, then
  to `P2P`. With `[game_relay]` off nothing changes.
- **The reply**: `game_sycom` `SC`, `ip_addr` the configured `host` (empty
  means `advertise_ip`), `port` the match's port, and `gamerelay_index` 1 and
  `grid` 1, both CHOSEN with nothing to say what Konami's values meant.
- **Logs** (target `game_relay`): info when a match is given a port, on each
  new source (length, first 64 bytes in hex, the source list), at 10, 100,
  1000... datagrams per source, per-source totals at release, and the
  release. Debug: the full hex of the first 32 datagrams of each source
  (CHOSEN count). Run with `RUST_LOG=info,game_relay=debug` to get them.
- **PES 2017 Team Play** is not wired. It asks `CMD_GET_GAMERELAY` over TCP
  in the lobby, reads the relay from a nested `gamerelay` record
  (`docs/pes2017-flow-and-commands.md`), and its room-to-match grouping is a
  different path; the relay service itself is title-blind, so the seam is
  answering that command with a port from the same `GameRelay`.

Enable:

    [game_relay]
    enabled = true
    host = "192.168.1.10"   # LAN address the clients' game sockets reach
    bind = ""               # every interface
    port_first = 41000
    port_last = 41099
    idle_secs = 120
    quick_match = false     # true also relays quick matches
    mode = "terminate"      # or "forward", the experiment below
    member_list_stream = 5  # the lltcp stream for the msp member list and data
    link_idle_secs = 20     # an established link silent this long is forgotten
    half_open_secs = 10     # the same for a link that never finished, or closed
    links_per_ip = 8        # links one source address may hold on a match's port; 0 = no limit
    link_rate = 400         # datagrams a second one link may send; 0 = no limit
    stray_rate = 50         # datagrams a second one address may send outside any link; 0 = no limit

The ports are UDP and must be reachable from the clients, so a container
needs them published (or host networking).

### What a live run must look at

Two PES 2021 clients, a co-op pairing (vs COM is the shortest), the server at
`RUST_LOG=info,game_relay=debug`.

1. **Was `SC` issued, to both, with the same port?** `game relay issued` with
   each pid, then one `match given a relay port`. Two different ports for one
   match means the key is wrong; `game relay asked for by a player with no
   match` means the pairing was not rendered first.
2. **Does each client's traffic reach the relay?** One `first datagram from a
   new sender` per client, the source being the client's game socket. One
   source only means the other client never sent; check its own
   `CMD_SET_GAMERELAY_CHECK_RES`.
3. **Does each client receive the other's datagrams?** `sender count` lines
   with `forwarded` rising for both sources, and no `forward failed`. To
   confirm on the client side, a capture on the client host for UDP from the
   relay port.
4. **Does the conversation change?** The debug hex: if the datagrams stay 7
   bytes once a second, neither client is answering the other's request (both
   active, or the forwarded frame is rejected). A reply of a different length
   from the other source, then longer frames, means the key exchange ran
   between the clients through the relay; save that hex, it is the evidence
   for the layer still marked unread above.
5. **The client's verdict.** Each client's `CMD_SET_GAMERELAY_CHECK_RES`
   (`error_code`, `failed_reason`; before this, `ER_CONNECT` with
   `failed_reason` 2), and the `CMD_WATCH_GAMERELAY_CHECK_RES` this server
   pushes back. A changed `failed_reason` is progress; the same value with
   traffic forwarded both ways says forwarding is not enough.
6. **On screen**: whether the session leaves "Checking Connection Status"
   and what code, if any, the dialog shows. Screenshot it; do not infer it.

The run below answered these: 3 held, 4 showed the key exchange running
between the clients, and 5 stayed `ER_CONNECT` 2.

### The first live run (OBSERVED 2026-10-01)

Two retail clients, co-op vs COM. `/gamerelay` answered `game_sycom` `SC`,
`gamerelay_index` 1, `grid` 1, `ip_addr` 192.168.0.149, port 41000, the same
port for both. Both sources reached the port and every datagram was forwarded.
The conversation changed from the probe's: the key exchange ran between the
clients (25886 answered 1816's request), both links reached `Secure`, both
sent a clltcp SYN, and each attempt ended about 150 ms later and restarted a
second after that (decoded in "One attempt of the run"). After 30 s both sent
`CMD_SET_GAMERELAY_CHECK_RES` `ER_CONNECT`, `failed_reason` 2, `game_sycom`
`SC`, then `CMD_SEND_MATCHING_RESULT` `MXNV_0013`
(`OnlineModeTaskMatchSession.cpp`, 13). Forwarding is not enough, for the
reason the clltcp state machine gives.

## PES 2019 co-op abandons at about 25 s: OQST330 (READ, 2026-10-22)

OBSERVED (gate log, 16:31:07 and 16:31:08, the two PES 2019 players): each sent
`CMD_SEND_GAME_RESULT` with `abnormalend_reason` `DISCONN_SC`, `error_code`
`OQST330_0/1/` (the client appends `_0x20000000` in the abnormal-end report) and
`home_team_id`/`away_team_id` 262143 (the client's "no team", 18 bits set). The
PES 2021 run at 16:58 (pids 141458799 and 39734314) ended the same way with
`OQST341_0/1/`, so the code is shared and only its line number differs by build.

What the code is, READ from `PES2019.exe` (image base `0x140000000`, dump
`PES2019/pes2019.dump`, Ghidra project `PES2019/ghidra`):

- The four letters are the file hash of the logged source path
  (`docs/pes2021-matching-sequence.md`, the error-code convention): `OQST` is
  `...\pes\game\online\onlinesystem\multiplay\OnlineSystemMultiplaySession.h`
  (string at `0x142454160`; the only code reference to it is `0x149513535`).
  `330` is the line argument `0x14a`, the whole code is `OQST330` plus the
  function-name text `0/1/`.
- The raiser is `0x1495133d0` (thunk `0x14104dc90`). It walks two timer objects
  (stride `0x50`, at `+0x100` and `+0x150` of a `MultiplaySessionThread`), asks
  each `expired?` (`0x1410bd1c0` -> `0x1496813c0`: the timer is running and
  `now - last_touch >= threshold`, threshold the first qword of the timer),
  appends each expired index followed by `/` to a string and logs it through
  `0x1410242b0`. `0/1/` means both timers had expired.
- `MultiplaySessionThread` (RTTI `onlinesystem::MultiplaySession::MultiplaySessionThread`,
  vtable `0x142454128`, run function `0x149513c80`, constructor `0x149508690`)
  is a watchdog. At start it starts both timers (`0x1410bd2d0`, thunk to
  `0x149682060`), then loops once per `1000 / fps` ms: while neither timer has
  expired it keeps waiting; when one has, it logs the code above and calls the
  session's abnormal-end notification (`0x14025c220`, which is where
  `DISCONN_SC` is reported). It also polls the link state of the session's
  members (`0x14104e9a0`: a member whose state is 4 gets a flag and a
  timestamp), which touches no timer.
- Both timers get the same threshold in the constructor: the qword at `+0x10`
  of the session object, which is `+0x10` of the config that
  `TaskMatchSession` state 9 (`0x14921fbb0`, `MXNV222`) passes as `task+0x90`
  to `0x140fee070` -> `0x1495d1390` -> `0x1494ac650` (`CreateMultiplay`). The
  second qword of the copied pair is two thirds of it (unused by the expiry
  test, so INFERRED a warning level). The value itself was not read: it is
  built in the matching task from data not yet traced.
- Only two calls refresh a timer (`0x1410bd230`, thunk to `0x1496817e0`, which
  sets `last_touch = now` if the timer runs):
  - timer 0, `0x149613cc0` (via `0x14109d5b0`), at the end of every
    `Update` of the session object (`0x1494b2110`, via `0x14102d2e0`). `Update`
    is called by a worker thread (`0x1494b0310`) each time a 1000 ms wait on
    its stop event times out, so at least once a second.
  - timer 1, `0x149613800` (via `0x14109d110`), at the end of the session's
    `Poll` (`0x1494b2520`, via `0x14102d6a0`), which the game's task update
    calls (`0x1493b9800`, once per frame of the online task).

So OQST330 is READ to be a local liveness watchdog and not a network timeout:
no datagram, relay keepalive, ack or server notice refreshes either timer. It
fires when neither the update worker nor the game's task update has completed a
pass for the threshold, which is what a client that is stalled as a whole looks
like: both clients stalled (the PES 2021 run that
produced `OQST341` was explained the same way), and both fired within a second
of each other, as two processes stalled by the same memory pressure would.
That the stall was the cause is INFERRED, not read: the code cannot tell a
stalled process from a pass that is blocked (for example on the session lock at
`+0x70`, which `CreateMultiplay` holds while it builds the session).

Consequences for the relay and the handlers:

- READ: nothing the relay or the gate can send refreshes these timers, so no
  relay keepalive or server-side notice is missing; there is no fix to build.
  The relay's own idle release (`idle_secs`, 120 s) is not involved.
- The port-10 silence 20 s before the abort is the same stall seen from the
  wire (INFERRED): a client that is not running its task loop sends nothing.
- PES 2020 and 2021 carry the same classes (INFERRED from PES 2021's `OQST341`
  and the shared `OnlineSystem` library); a 2020 co-op that ran about a minute
  is a run that did not stall for the threshold.

Open, and what settles it (needs a retail client, under normal
memory): the threshold and which timer stops first. Break at `0x1496817e0` (the
touch) and `0x1496813c0` (the test) under a gdb session, printing
the timer's first qword and `rcx`; a stall shows as the touches stopping while
the clock runs on. A run with both clients under no memory pressure, and
one with only one client, say whether the abort is load-dependent.

## PES 2019 co-op, four more runs: the aborts are not one fault (OBSERVED 2026-10-25)

Two PES 2019 clients, Online Co-op > Casual Match > 3 vs COM, through the match relay (`[game_relay]`), driven by pad. The
relay linked both every time ("link secure", member list sent, ports 9 to 15 opened, port 10 and 15 traffic both ways).

- READ at run time (breakpoint on the `MultiplaySessionThread` constructor `0x149508690`): the config it is built from carries
  `+0x10` = 5000000, so both watchdog timers expire after 5000000 clock units without a touch (the unit was not read; if the
  clock is in microseconds that is 5 s). The second qword is 0 here, not two thirds of it.
- The four runs ended four ways: no abort for the first minutes and then the idle call-off `NO_OPERATION` (`VIXT1672`) when
  nobody drove the match; `DISCONN_SC` `OQST330_0/1/` 25 s in on a client run under gdb; `SLOWDOWN` (`JCND540`) on one client
  and `CMD_LACK` (`VIXT996`) on the other 20 to 30 s after kick-off in a run with no debugger. The relay's per-second datagram
  count rose to about 500 per second at kick-off and fell to zero in the stalled run, as the clients stopped sending.
- The host was heavily loaded in that last run: load average above 30 and swap in use, with leftover processes from earlier client runs still spinning (one at 88% CPU). The clients' own aborts (`SLOWDOWN` is the client
  noticing its frame loop running slow; `CMD_LACK` waiting for the peer's commands) point at a client that did not get its
  frames, not at a missing server reply. INFERRED, not shown: a clean-machine run was not obtained.
- Nothing in the server's answers differed between a run that played and a run that aborted. No server change was made. The
  co-op match to full time and the follow offer after it therefore stay at their last observed grade.

## PES 2019 co-op, played to full time (OBSERVED 2026-10-27)

Two clients, Online Co-op > Casual Match > 3 vs COM, same relay and server as the four runs above, pad input every 3.5 s on both for the whole match.

- Run 1 (load average 20 to 34, two clients only): played from kick-off into the second half, ended at about the 83rd match minute with `CMD_SEND_ABNORMALEND` `NO_OPERATION` (`VIXT1672_0x1a000000`) from one client, because the input script stopped 80 s earlier. No `OQST330`, `SLOWDOWN` or `CMD_LACK` in about 19 minutes.
- Run 2 (load average 22 to 41): input never stopped; `Period` FirstHalf and SecondHalf reported, `Ended` Normal, `MatchResult` Normal to both (0-6), then the co-op profile and the Follow screen. `CMD_FOLLOW_USER` from both, and the Following List listed the other player on both.
- Match Time is 10 min per half in General Settings and not editable by a client.
- The earlier aborts are therefore not reproduced; the cause was not isolated (load is the inferred one, but two clients alone give load above 20 here).

## CPU cost and capacity (OBSERVED, 2026-10-27)

Measured with `crates/pes-server/src/game_relay/load.rs`: synthetic clients
speaking the observed link (key exchange under the CS link key, clltcp,
ports 9, 12 and 13 opened, then steady traffic) against the real hub, on a
16-core desktop CPU. Each room is one hub and one UDP port; every command a
player sends on port 9 goes to every member including the sender, so a room
of N sends N datagrams per command plus one acknowledgement.

Rates. The observed profile is OBSERVED (run 19): a datagram about every
19 ms per client (53 a second), one in four carrying a port-9 command (13 a
second), the port-13 clock values about 4 a second and the port-12 sync
check once a second. The pessimistic profile is CHOSEN: 60 datagrams a
second per client, every one carrying a command (a 60 Hz simulation step).

Run both reports with `cargo test --release -p pes-server --bin revoserver
-- --ignored --nocapture hub_load_report udp_load_report`.

Hub only (virtual clock, only the hub's own calls timed, so this is the
relay's logic and encryption without the socket). CPU is milliseconds of one
core per second of play.

| Profile | Rooms x players | Datagrams in/s | Datagrams out/s | CPU ms/s before | CPU ms/s after | Allocations per datagram in, before / after |
|---|---|---|---|---|---|---|
| observed | 1 x 2 | 106 | 168 | 0.3 | 0.2 | 28.7 / 12.1 |
| observed | 1 x 8 | 421 | 1530 | 2.1 | 1.5 | 59.2 / 20.2 |
| observed | 1 x 22 | 1158 | 9566 | 13.4 | 9.3 | 129.9 / 39.3 |
| observed | 10 x 4 | 2110 | 4816 | 7.1 | 5.2 | 38.8 / 14.6 |
| pessimistic | 1 x 8 | 480 | 4645 | 5.3 | 3.5 | 158.9 / 53.4 |
| pessimistic | 1 x 22 | 1320 | 33040 | 41.0 | 26.0 | 392.2 / 117.9 |
| pessimistic | 2 x 4 | 480 | 2539 | 3.1 | 2.1 | 92.3 / 35.1 |
| pessimistic | 10 x 4 | 2400 | 12696 | 15.4 | 10.2 | 92.3 / 35.1 |

Service time of one received datagram at 22 players, pessimistic: p50 26.7
us before, 16.0 us after; p99 123.8 us before, 111.4 us after (the p99 is a
command fanned out to 22 members).

Whole relay over loopback UDP (the real `GameRelay` on one worker thread,
clients on other threads; CPU is that thread's scheduled time, which on the
loopback includes the kernel's delivery to the receiving sockets). Latency is
from a client's send of a stamped command to a member's receipt of the
relayed copy, in microseconds, after the change.

| Profile | Rooms x players | In/s | Out/s | Server CPU ms/s before | Server CPU ms/s after | Latency p50 / p99 / max (us) after | Commands missing |
|---|---|---|---|---|---|---|---|
| observed | 1 x 2 | 105 | 163 | 5.1 | 2.7 | 56 / 128 / 149 | 0 |
| observed | 1 x 8 | 420 | 1507 | 11.6 | 7.7 | 54 / 161 / 188 | 0 |
| observed | 1 x 22 | 1154 | 9476 | 39.3 | 29.9 | 100 / 314 / 538 | 0 |
| observed | 2 x 4 | 420 | 924 | 9.5 | 6.4 | 43 / 151 / 160 | 0 |
| observed | 10 x 4 | 2099 | 4529 | 31.6 | 21.8 | 53 / 170 / 277 | 0 |
| pessimistic | 1 x 8 | 479 | 4637 | 16.7 | 15.0 | 47 / 146 / 264 | 0 |
| pessimistic | 1 x 22 | 1315 | 32923 | 103.8 | 81.9 | 110 / 448 / 1199 | 0 |
| pessimistic | 2 x 4 | 479 | 2535 | 11.2 | 9.6 | 35 / 119 / 168 | 0 |
| pessimistic | 10 x 4 | 2392 | 12652 | 51.7 | 40.0 | 52 / 160 / 307 | 0 |

So an 11 vs 11 room at the pessimistic rate costs about 8% of one core and
ten four-player rooms about 4%; at the observed rate they cost 3% and 2%.
The relay is single-threaded per room (one task per port), so a room is
bounded by one core, and rooms spread over the runtime's workers.

## Limits and failure modes

Tests: `crates/pes-server/src/game_relay/limits.rs` (hub on a virtual clock and
the real socket loop on loopback) and the soak in `load.rs`. All defaults below
are CHOSEN; nothing in the client says what a server should tolerate. Config
keys are under `[game_relay]` (see "Enable").

| Limit | Key | Default | Effect |
|---|---|---|---|
| Established link silent | `link_idle_secs` | 20 | link, node and queued items forgotten |
| Half-open or closed link silent | `half_open_secs` | 10 | the same |
| Links per source address on one port | `links_per_ip` | 8 | further key exchanges unanswered; 0 = no limit |
| Datagrams a second per open link | `link_rate` | 400 | excess dropped (a client sends 53 to 60); 0 = no limit |
| Datagrams a second per source address outside any link | `stray_rate` | 50 | excess dropped before any decryption; 0 = no limit |
| Datagram size | none | 2048 bytes | longer dropped unread |

Also: a full node table evicts the oldest half-open link instead of refusing a
player; a key-exchange request whose nonce the source already used (a replay
or late retransmission) is ignored and never restarts a link; a port is kept
alive only by datagrams a link accepted, so a flood of refused ones cannot hold
it open.

What the tests found (all fixed):

- A client that vanished mid-match kept its link, node and heartbeat for as
  long as the port lived, since nothing expired a link. Now swept every second.
- Any datagram, valid or not, reset the port's idle timer, so one source
  sending garbage held a port (and its socket) forever. Now only accepted
  datagrams do.
- A replayed key exchange on an established link restarted it under a new
  session key, cutting the client off. Now ignored.
- One address could take every one of the 31 nodes with half-open links and
  lock real players out. Now capped per address, and the oldest half-open link
  gives way when the table is full.
- Not a bug, measured: a member that never acknowledges while another sends
  at 60 Hz did not grow memory beyond 1.1 MB over an hour of play before the
  link expired; 30000 malformed frames under a live session key (random,
  truncated, bit-flipped) caused no panic and no growth.

Results (OBSERVED, release build, loopback):

- 20000 create/abandon cycles of four players (two connected, two half-open)
  through one hub: links, nodes and queued bytes zero after each; live heap
  grew less than 64 KB past the warm-up (test `abandoned_rooms_long`).
- Ports opened and never used, half-open, or abandoned after connecting: all
  30 ports and all links freed after the idle time, ports rebindable.
- Garbage from one address: under 5 us and under 0.2 allocations per refused
  datagram with the default limits; under 30 us per datagram with
  `stray_rate = 0` (every datagram tried against every key). Asserted in
  release builds only.
- Soak, 10 rooms of 4 at the observed rate, 60 s run: 40 sessions and 10 ports
  throughout, 126400 of 126400 relayed commands received, heap flat
  (2.30 MB then 2.24 MB), latency p50/p99 48/144 us in the first window and
  32/128 us in the last, server about 20 ms of CPU a second. The 10-minute
  run is the same test with its default length; it was not run at that length.

Run: `cargo test --release -p pes-server --bin revoserver -- --ignored
--nocapture abandoned_rooms_long relay_soak` (`RELAY_SOAK_SECS`, default 600).

Not covered: source-address spoofing. The link keys are in the client binaries,
so anyone can send a well-formed key exchange; a spoofer can still restart an
established link by sending a request with a fresh nonce from its address.

What the cost was. Per datagram sent the hub built three or four buffers of
the datagram's bytes before encrypting a fourth (the units, the Npmp wrapper,
the frame, the cipher output), cloned every message once more into an item,
and copied the received datagram twice on opening. About 12 allocations per
datagram sent. After the change a datagram is written once into one buffer
(Npmp header, units, frame header), checksummed and encrypted in place, and a
received one is decrypted in place and its payload is the same buffer
(`kps::frame_buffer`, `kps::seal_buffer`, `Cipher::encrypt_in_place`,
`Cipher::decrypt_in_place`, `kps::open_frame_owned`). The frame checksum
sums 16-bit words in chunks. The per-link RC4 key schedule was already built
once per link (only the 258-byte state is copied per datagram), and no map is
locked on the packet path. The datagrams one event produces are handed to
`sendmmsg` together (at most 64 per call) instead of one `send_to` each. The
bytes sent are unchanged: the load run's digest of every outgoing datagram is
identical before and after, and `PINNED_DIGEST` in `load.rs` keeps it so.
What is left at 22 players is mostly the kernel: the loopback delivery of 33
thousand datagrams a second to the receiving sockets is charged to the
sending thread.

A tick's heartbeats now go out in node order (before, in hash-map order), so
a run's output does not depend on the hash seed.

Regression guard: `relaying_stays_inside_its_allocation_and_time_budget`
runs 8 players at the pessimistic rate for 2 virtual seconds and fails if the
output digest moves, if allocations per received datagram exceed 106 (53
measured), or, in a release build only, if the hub spends more than 180 us per
received datagram (7 measured). Allocations are counted per thread, so the
figure does not depend on the machine or on other tests.

## Open

1. **Part B of an lltcp segment** (`0x142058380`/`0x142057f20`). Not seen in a captured run so far. (Npmp flag 0x80 is read, Layer 4.)
2. **A match across two networks, one behind CGNAT, through the relay.** BUILT, not run (`docs/coverage.md`, cross-cutting items; `docs/operations.md`).
3. **PES 2014 Team Play with sustained pad input.** Team Play was played to full time with two and three players, but only with short taps, and 2 of 4 matches ended in `SYNC_FAILED` (`docs/titles.md`, PES 2014).

## PES 2015 and PES 2016: the same link under their own CS keys

READ 2026-10-27 from `PES2015.exe` and `PES2016.exe` (32-bit, image base `0x400000`). Both images carry the `kps` layers PES 2017 does (`CsClientSession`, `P2pFullMeshSession`, `SimpleExchange`) and the same exchange key `K` (`PES2015.exe` file offset `0x1eae8c0`, `PES2016.exe` `0x1f50020`). The link key builder has PES 2017's shape: N `0x100` stored at `[ebp-0x12c]`, mode 1 (`P2P`) stored first and mode 0 (`CS`) taken when the mode is zero (`PES2015.exe` `0xc0f739` to the key stores at `0xc0f9d6`; `PES2016.exe` the stores at `0xd13006`). The CS keys begin `0c9aba5f413c60bc` (PES 2015) and `1f9ce8fe21426a03` (PES 2016) and are in `kps::LINK_KEYS`. INFERRED: the Team Play lobby of these titles keys its link with mode 0 as PES 2017's does. PES 2014's image has no copy of `K`: its DLCP layer is an older design, section "PES 2014" below.

OBSERVED 2026-10-27, two retail clients each: PES 2016's Team Play link opened under its CS key and the match was relayed to full time. PES 2015's did not: all its datagrams failed the frame checksum under every key, because its DLCP frame is narrower (READ `PES2015.exe` decode `0x19f5d90`, checksum `0x19f5790`): byte 0 bit 0 zlib, bit 1 message flag, bits 2 to 7 random; byte 1 the complement of the byte-wise ones'-complement sum (carry folded after every byte) of the frame with that byte zero; payload from byte 2, so the key exchange request is 6 bytes. Decrypted under the key read from the image, the observed requests had exactly this layout, and with `FrameFormat::Narrow` for PES 2015 the hub linked both clients and relayed the match to full time (the wide layout stays for every other client). The session key's datagrams use the same layout as the link key's.

## PES 2014: an older DLCP layer under the same stack

READ 2026-10-28 from `PES2014.exe` (32-bit, image base `0x400000`, a dump of the running image, decompiled). The stack is the same set of libraries with the same layer names (`dlcp`, `Npmp`, `lltcp`, `Clltcp`, `CsClientSession`), but the RTTI has no `kps` namespace and the DLCP layer is a different design. Source paths in the image: `Dlcp\DirectLinkControl\Detail\LinkController\LinkControllerState\LinkControllerState{Idle,KeyExchangeActive,KeyExchangePassive,Secure}.cpp`, `...\SessionKey\SessionKeyHeader.cpp`, `...\Signature\Signature.cpp`, `...\ProtocolHeader\DlcpHeader.cpp`. The hub speaks it as `kps::FrameFormat::Signed` and `kps::Exchange::Xor`; `kps::LINK_KEYS` lists it as "PES 2014".

| Part | PES 2014 (READ unless marked) | Later clients |
|---|---|---|
| Link cipher | Arcfour with ciphertext feedback, IV `0xea` (the word `0xeaea` at `+4`), reset per datagram: encrypt `0xe8a220` (`c = p ^ fb ^ ks`, `fb = c`), decrypt `0xe8a230` (`fb = c`), KSA `0xe89540`, PRGA `0xe89c40`, reset `0xe89c90` | same |
| Link key | 10 bytes, `90fed75b368f7d5c5969`, at `0x1c95310`. The protocol option constructor `0xe8abc0` (reached from `0xe8acb0`, the client's configuration) copies it into the configuration's second vector (`0xe8ac86`-`0xe8ac8b`); `0xe8a650` copies the configuration into the link controller, where the vector is at `+0x20`. `0xe8a390` builds the link encryptor from it, `0xe8a470` the decryptor, `0xe8a730` the exchange XOR. No other copy of the bytes is in the image, and none of the later clients' `CS` / `P2P` option names | 256 bytes per client and mode |
| Exchange key | none: the link key is the XOR key | 16-byte `K`, plain RC4 |
| Signature key | 10 bytes, `1db4d88fe351a416bbf9`, at `0x1c95304` (the configuration's first vector, the link controller's `+0x0c`). `0xe8a320` takes the signature of it; before a session key exists every frame carries that signature | none |
| Signature | `0xea1f70`: XOR all bytes of the key to one byte `x`, then the byte `((x >> 4) ^ (x & 15)) << 4`. Of the link signature key `0xbc` gives `0x70` | none |
| DLCP frame | one header byte, no checksum: bit 0 zlib over the payload that follows (`0xeaeb10` inflates from byte 1, the header stays outside), bit 1 message flag (`0xeae550` sets it, `0xeaecf0` reads it), bits 2-3 a random number below 3 (`0xea1d80`: xorshift of the clock modulo 3), bits 4-7 the signature. The decoder (`0xea1ea0`) clears bits 0-3 and compares the nibble with its own link's (`0xea1e60`); minimum size 1 (`_DAT_0203ddd0`). The encoder compresses only when smaller (`0xeae920`, `0xeae5d0` is `compress2` at level 9) | 3 bytes (PES 2016 and later) or 2 (PES 2015) with a 16-bit or 8-bit checksum |
| Key exchange request | Idle active send `0xe9f270` -> Active send `0xe9ff70`: payload = 4 random bytes XOR the link key repeated (`0xe8a730` with `0xe89710`: `out[i] = key[i mod 10] ^ nonce[i]`); message flag set, link signature. 5 bytes on the wire. Retransmitted with the same nonce (`0xe9fa00` keeps the request vector, times out on `+4` of the configuration) | 4-byte nonce under plain RC4 of `K` |
| Key exchange answer | Idle receive `0xe9f6e0` (role word 1 or 2; the client's is 2) -> passive state constructor `0xea1060` -> `0xe8af20`: the passive side derives its session key from the nonce and the clock (`0xe8a870`, `0xe9ed70`: xorshift, 16 bytes) and answers `u8 n`, `n` bytes of random signature key (`n` is the configuration's word at `+0x30`, `0x10` by `0xe8acb0`; the length field is 8 bits, `0xea18a0` refuses more than 255), then the session key XOR the link key repeated (`0xe8a870`, `0xe89710`). Message flag set, link signature. The active side (`0xea02e0`, `0xea1b40`, `0xe8b450`, `0xe8aa80`) parses `[n][signature key][rest]`, undoes the XOR on `rest` and keeps both; it checks only that neither is empty, so the lengths are the passive side's to choose. A session key is not recomputed from the nonce on the active side | the 256-byte key under RC4 of `K` |
| Session | `0xea0ba0`: encryptor and decryptor from the session key (`0xe89f50`, `0xe8a020`), signature taken from the signature key by `0xea0af0`. Data frames carry no message flag (`0xea0970` ignores one that does). The passive state turns secure on the first data frame that decrypts and passes the signature (`0xea1610`) | the same, with a checksum |
| Npmp | `0xea3fd0` encode, `0xea4270` decode: `u32` big-endian sequence, flags `0x80` (acknowledge this) and `0x40` (an acknowledgement follows: `u32` sequence, `u8` held time), maximum header 10 (`_DAT_0203db00`) | same |
| lltcp unit | `0xead220`: first byte `stream << 4`, then `0xeab910`: byte `(type << 4) \| flags` with `0x02` items and `0x01` part B, then a big-endian `u32` | same |
| CS session | `CsClientSession` (`net::cobra::multiplaysession`, vtable `0x1c8f348`): ports 5 to 15 only (`0xe6aab0`), the self entry at `+0x38`/`+0x39`, the server entry at `+0x98`/`+0x99`, state 3 when connected (`0xe64de0`) | same, offsets differ |
| `CMD_GET_GAMERELAY` | reply stored by `0x1628710`: `gamerelay`, `gamerelay_index`, `ip_addr`, `port`, `sg_identifier`, `game_sycom` (`SC` or `P2P`); the client reads no `grid` | `grid` read by PES 2017 |

The hub's tests build each datagram by hand from this layout (`kps` tests `pes2014_signature_is_the_xor_of_the_key_folded_to_a_nibble`, `pes2014_request_is_five_bytes_by_the_read_layout`, `pes2014_requests_carry_the_link_signature_and_nothing_else_opens`, `pes2014_answer_gives_both_ends_the_same_session`, `signed_frames_round_trip_compressed_or_not`; hub tests `two_pes2014_clients_get_member_lists_and_reach_each_other`, `a_pes2014_request_retransmitted_gets_the_same_session`). They prove the hub agrees with the reading, not that the client does.

CHOSEN: the session key and the signature key are 16 bytes each (the configuration's two `0x10` words; which one sets which length is INFERRED, and the active side accepts any non-empty lengths); a datagram of exactly 5 bytes on a PES 2014 link is judged a retransmitted request before it is tried as a data frame (a data frame needs more, and the 4-bit signature alone would let one retransmission in sixteen pass as noise under the session key); a PES 2014 frame is never compressed on send.

INFERRED, not read: that PES 2014's Team Play (`OnlineLobbyMultiConnectGamerelay`) builds its link from the default configuration `0xe8acb0` (the only configuration builder in the image; `proto_opt`, which later clients read the `CS` / `P2P` options from, was not followed into this client, and this server sends none); that every layer above the ones in the table (the Clltcp flags, the port controller on stream 1, the member list entry byte, the msp data header, port 15's lockstep stream) is the layer PES 2017 has. The unit header, Npmp and the port range agree. The image has `Cp\Connection` and `Clltcp\TransmissionControl` sources where later clients name `Clltcp` alone, so the connection layer was reorganized at least in name.

What one traced client run must confirm, with the relay on and a Team Play Lobby room of two (the room's `CMD_GET_GAMERELAY` answers `SC`):

1. The link key and the signature key actually in use: break at `0xe8a390` and read the vector at `[ecx+0x20]` (the key, 10 bytes) and at `0xe8a320` the vector at `[ecx+0x0c]` (the signature key). If they differ from the two above the default configuration is not the one used, and `proto_opt` (or another configuration builder) is the next thing to read.
2. The request: break after `0xe8a730` returns and read the 4-byte nonce and the 4 bytes written; the hub logs `key exchange answered, new link` with `client="PES 2014"` on the first request. If the log shows `datagram opens under neither the session nor the link key` with 5-byte datagrams instead, the keys or the signature are wrong; the first byte of a request decrypted under the link key should be `0x70 | random << 2 | 2`.
3. The answer: `0xe8b450` returning 1 on the active side, then the hub's `link secure: a frame arrived under the session key`. A failure here with the request answered means the answer layout (`[n][signature key][key XOR]`) or the secure-state signature is wrong; `0xea0970` rejecting frames (log text `Unknown communication` or no output) separates the two.
4. Above DLCP: whether the client sends `80 05` on stream 1 and takes the member list (the PES 2017 sequence the hub answers), the first place the INFERRED layers could differ.

### PES 2014: the room layer is on port 11

OBSERVED 2026-10-28, two retail clients through the relay: key exchange, `link secure`, clltcp, stream 1 `8005` to port 5, the member list sent and acknowledged, `800a` and `800b` opening ports 10 and 11, both clients in side select with `CMD_ENTRY_GAME` sent. Then the only client data was on port 11: each client sent `00 2d` and `{"flag":0,"msgid":"CMD_READY_FLAG","rqid":0}` and a newline (47 bytes) about once a second without end, once `00 40` and `{"msgid":"CMD_SELECT_SIDE","pid":<own pid>,"rqid":13,"side":2}` and a newline. The first two bytes are the document length in bytes including the newline (`0x2d` = 45, `0x40` = 64), big endian; no msp header, no MessagePack, no zlib. Nothing was sent on ports 10, 14 or 15; the client opens only 5, 10 and 11. The hub relayed port 11 verbatim, as it does a mode 0 port.

READ (`PES2014.exe`):

- Command objects: `multiplaycommandautomake::CmdReadyFlagSend`/`Receive` (vtables `0x1becc3c`, `0x1becc60`) and `CmdAllreadyFlagSend`/`Receive` (`0x1becdd0`, `0x1becdf4`). The send serializer `0xabd170` writes `msgid`, `rqid` and `flag`; the receive parser `0xabd290` reads the same three. `CMD_READY_FLAG` has no `pid` field, so a receiver can only learn who sent it from the transport.
- Each command is appended to a stream buffer by `0xad6370` (rejects a total past `0xffff`), the source of the `u16` length prefix. The readiness object (`0xa0cc60` sends `CMD_READY_FLAG` and stores the client's own flag in a map keyed by member node; `0xa0cd80` sends `CMD_ALLREADY_FLAG`; `0xa0bfc0` clears a stage bit in every member's entry) keeps one flag word per member node. Both commands go through the generic command send `0xab1900`, which is also what 20 other call sites use.
- The msp header codec: encode `0xe6bdd0`, decode `0xe6c0a0`. Bit 15 set: a destination in bits 9-13; bit 14 set: a source in bits 4-8; the same layout PES 2017 has.
- The domain controller's vtable (`0x1bfc5c4`): slot 7 `0xaec7d0` sends to a node, slot 8 `0xaec7b0` broadcasts, slot 10 `0xaec810` reads. Send to a node: the channel's stored mode 0 sends the bytes raw and only to the client itself (any other destination logs "Destination unreachable (to, mode)"); mode 1 puts an msp header, with the destination if one is named, in front; any other mode logs "Unknown mode". Broadcast: only mode 2 or 3 is accepted (log "The mode is not broadcast or multicast"), and the bytes go raw. Read: mode 0 returns the bytes raw and reports the client's own node as the source; every other mode parses the msp header and accepts the message only with a source and no destination, reporting that source.
- Ports 5 to 15 are the valid range (`0xe66030`); the image has no reader or writer tied to ports 14 and 15. PES 2014 puts the room layer where PES 2017 has 14 and 15 on ports 10 and 11 (what travels on 10 is not read: nothing was sent on it).

READ afterward (section "PES 2014: the port modes" below): port 11 is opened in mode 2. The first run's reasoning about the send and read paths, which led to that change, is kept in the next paragraphs.

BUILT, from that reading: for a PES 2014 link the hub treats port 11 as a shared port (`kps::port_mode_for`): each message is delivered to every other member behind the msp header naming its sender (bit 14, source in bits 4-8), the client's own bytes (length, document) unchanged after it, no echo to the sender. Every other port, and port 11 on every other title's link, is exactly as before. The hub does not answer the room-layer commands itself; the clients exchange them as PES 2017's do. Tests: `pes2014_room_documents_on_port_11_arrive_behind_the_source_header` (the two observed documents, both directions) and `port_11_stays_verbatim_for_other_clients`.

What stops the resending, INFERRED: a client resends `CMD_READY_FLAG` until its readiness object has the same flag from every member; before this change the peer's message arrived with no source and was dropped by the read path above (`00 2d` has neither msp bit), so the map never filled. Side select moves on when the objects agree and `CMD_ALLREADY_FLAG` is exchanged; not read further.

What one client rerun must show (two clients, Team Play room, `[game_relay]` on, hub log at trace):

1. Both clients still reach side select with the hub's `client data on a port ... stream=11` lines for `CMD_READY_FLAG` and `CMD_SELECT_SIDE`, now followed by `messages delivered behind their source node ... stream=11` (before: `data items relayed`).
2. The resending stops: the count of `CMD_READY_FLAG` items on stream 11 stays small (a handful per stage, not one a second), and a `CMD_ALLREADY_FLAG` (`{"flag":...,"msgid":"CMD_ALLREADY_FLAG","rqid":...}`) appears on stream 11 from one or both clients.
3. Each client shows the other's side choice (`CMD_SELECT_SIDE` carries the `pid`) and the screen leaves "Place the cursor on your preferred side".
4. Settled afterward: port 11 is opened in mode 2 (section "PES 2014: the port modes").
5. Whether anything appears on streams 10, 14 or 15 once past side select (the in-match ports of this client are not read; the hub treats 9 to 15 as PES 2017's).

### PES 2014: the port modes

READ (`PES2014.exe`). The port table is not static data: the code that opens ports hands each one a channel spec whose first dword is the mode (0 to 3), through `0xad0d80` (builds the spec) and `0xae5860` (opens the channel; it ends in the domain controller's open `0xaed410`, vtable `0x1bfc5b4` slot 5, which switches on the mode 0 to 3). Each opener branches on the session type, 0 being `CS` and 1 being `P2P` (strings `0x1befedc`, `0x1befee4`). `game_sycom` `SC` is the `CS` branch.

| Port | Opened by | `CS` mode | Meaning in the client | Hub delivery |
|---|---|---|---|---|
| 5 | session control | - | member list | member list |
| 10 | Team Play room `0xad8bd9` | 1 | send to a node behind an msp header naming the destination | addressed (bit 15 header replaced by the source header) |
| 11 | Team Play room `0xad8bd9` | 2 | broadcast, raw | source header, to every other member |
| 7 | match `0xae9626` | 0 | raw, to the server only; read as the client's own | verbatim |
| 8 | match `0xae9626` | 2 | broadcast, raw | source header |
| 9 | match `0xae9626` | 2 | broadcast, raw (not PES 2017's server-built lockstep stream) | source header, no echo |
| 13 | match `0xae9626` | 0 | raw, to the server only | verbatim |

The `P2P` branches (ports 7, 8, 9 and 14, and 10 and 11, all mode 0) are not used with the relay. What each mode does is READ in `0xaec7d0` (send to a node), `0xaec7b0` (broadcast; mode 2 or 3 only) and `0xaec810` (read; mode 0 raw and attributed to the client itself, other modes through the msp header, which must carry a source).

OBSERVED (run 2, `p14tp-relay-run2`): with port 11 delivered behind the source header both clients left side select, saw each other's choice, played through team select and Select Position (`CMD_SET_GAMETEAM`, `CMD_SET_GAMEMEMBERENV`) and reached "Now Loading" with ports 7, 8, 9 and 13 opened. Then node 2 sent four items on port 8 (the first message 100 bytes `34010000 0100a201 01000000 ba880000 ...`, pairs of `01000000` and a value, the last items ending in `fe260000` repeated) and node 1 one 4-byte `04000000`; the hub had port 8 as an unknown port and delivered nothing, and both clients stayed on Now Loading. Port 8 is the same exchange as PES 2017's port 10 at load (a table from one node, `04000000` from the other); the table is a load-time list, not read further.

INFERRED: that the hub needs to do nothing beyond source headers on 8, 9 and 11 (PES 2017's loopback of the lockstep stream to its sender is specific to its mode 0 port 9). Not read: what port 7 and port 13 carry, what port 9 carries (commands, as in PES 2017, is assumed), the Addressed use of port 10, and whether anything starts play after the load beyond these exchanges.

What the next rerun must show (two clients, Team Play room, hub at trace):

1. After "Now Loading" begins, the hub logs `messages delivered behind their source node ... stream=8` for node 2's four items and node 1's `04000000`, and the clients leave Now Loading for the kick-off (a countdown, clock running on both).
2. Port 9 traffic appears (`stream=9` delivered behind the source header, both directions) once play starts; port 13 and port 7 items, if any, are relayed verbatim (`data items relayed`). Record the item rate on 9.
3. Kick-off to full time: play advances on both clients, with no "connection quality has deteriorated" or `SYNC_FAILED` dialog. If one appears, record which port's traffic stopped first.
4. If a client stays on Now Loading after port 8 is delivered: break at `0xaec810` and read the port and `[entry+0x18]` of each read to see which port it is waiting on, and check whether it expects its own port 8 items back (mode 2 would not echo).
5. At full time, the result report (`CMD_SEND_...` on the key-value service) and the return to the lobby.

#### PES 2014: the match waits on ports 7 and 13 (OBSERVED and READ, 2026-10-28, build 091c3b8c)

OBSERVED, three runs of two clients (Team Play room, 11 VS 11, 5 minutes, hub at trace). With ports 8, 9 and 11 delivered behind the source header, both clients got past what stalled them before: the hub logged `messages delivered behind their source node ... stream=8` 1300 to 1400 times a run (the load-time exchange, a few hundred items each way), both clients left Now Loading, and the stadium intro came up with the players on the pitch. Neither client reached a kick-off (no clock, no countdown): the picture stayed on the intro for minutes in every run.

OBSERVED, hub: node 1 sent `02 01 02` once on port 13 (three bytes: 2 then the two node numbers, INFERRED as a participant list, "to the server only"); each node then sent single-byte messages on port 7, `80` almost always and `fb` twice, about five a second for roughly six seconds, 32 items each, then none. Nothing is sent to either client on port 7 or 13; the hub carries them as unknown ports (`port_mode_for` returns `None` for both) and logs them, which is silence.

READ, traced client (`0xaec810`, the domain controller's read, breakpoint arguments `[esp+8]` port, `[esp+12]` buffer, `[esp+16]` size; the generic wrapper returns to `0xae4c0c`): the client reads ports 10 and 11 (buffer 65535), then 8 (102400), 7 (2048) and 9 (20). It never reads port 13. Port 7 is entry mode 0 (`[entry+0x18]` 0), so the read is the raw branch of `0xe64b90`: the bytes come back as the server sent them and the reported source is the client's own node (`[this+0x39]`). The port 7 read is called from `0xae8d6d` and, one level up, from `0x17eec44`, which is the return address of the call `0x17ec890(source_out=0x22e7160, data=0x22e7161, size=0x80)` in the match's packet decoder (`0x17eebc0`, the function that holds the input-ring write `0x17eec56` of `docs/pes2014-bringup.md`, "Where a key press enters the input ring"). The decoder looks the reported source byte up in a pad table (24 entries of `0x68` bytes at `[[Online+0x3778]+0x48]`: a dword id at `+0` and a used byte at `+4`). With the match up the table held id 1 (used), id 2 (used) and the rest `-1` (unused): the match-layer ids are the hub's node numbers. A source that is not in the table is allocated a new pad slot by the next loop (`0x17eed3f`). Data bytes `0xf8` and above are control bytes (`0xfb`, `0xfc`, `0xfe`, `0xff` handled in `0x17eedac` to `0x17eee06`), anything below is an event byte (`& 0x7f`). Port 8's reader is `0xae83a6` from `0x17f2412` (the load-time exchange, which the hub now serves) and port 9's is `0xae8496` from `0x17f2e69` with a 20-byte buffer; nothing is ever sent on port 9, and the reader polls it about 30 times a second.

What this shows (READ plus OBSERVED): the client's own commands leave on port 7 as one-byte messages (`80` is the "no event" byte) and the decoder is fed from port 7 only; with no reply the peer's pad never receives a record, and the strict-lockstep step (`0x17edf90` answering 0 until every pad has its record) cannot advance past frame 0. The senders stop after 32 messages because the input lead is used up. So ports 7 and 13 are waited on, and the hub has to answer: the server of this mode builds the in-match command stream, as the relay already does on PES 2017's port 9 (`kps::lockstep_frame`). Not read: the byte layout the client's decoder expects from the server on a mode 0 port (whether each message carries a leading node byte as PES 2017's does, where a peer's records get their source if every raw read reports the client's own node; the queue branch of `0xe64b90` returns a stored source `[entry+0x1c]` and is fed by `0xae5e60`, which has not been followed), what port 13's three bytes make the server do, and whether anything on port 9 is expected. The next step is the decoder's byte handling from `0x17eecc5` on, plus a trace of `0xae5e60`, before building the frame: a guessed layout would cost a client run and could not be told from a layout the client simply ignores.


#### PES 2014: port 7 is the server-built command stream (READ 2026-10-28, `PES2014.exe`; BUILT)

READ (decompiled from the running image; names are the decompiler's): the match's packet decoder `FUN_017eebc0` calls the receive function `FUN_017ec890(source_out, data, 0x80)` in a loop until it returns 0. That function has three paths. A local pending queue (`FUN_00ae4660`, session vtable slot 7) is not fed by the network. The `P2P` session type (type 1) reads port 7 directly. The `CS` session type (type 0) reads one message from port 7 (a mode 0 raw read, whose reported source is the client's own node), requires that source to equal one byte kept by the channel object (`FUN_00ae47a0`), and then parses the message with `FUN_00aeeed0`: the first byte `>> 3` is the source node, the rest are the commands (at least one byte; the total must reach a minimum held in `_DAT_020113c0`). A message that does not parse is dropped. The first byte's low three bits are not read, so PES 2017's mask bits (`lockstep_frame`) are accepted and ignored. This is the same frame layout as PES 2017's port 9.

READ (decoder, `0x17eecc5` on): the parsed source byte is looked up among the 24 pad entries (`id` dword, `used` byte); an id not in the table takes a free pad slot. Each frame's command bytes are appended to that pad's partial record: a byte `0xfe` is replaced by a stored constant (`0xee`) and `0xff` by `0xef`; `0xfb` and `0xfc` are skipped; a byte `0xf8` or above is an event of type 0, anything else `byte & 0x7f` is the event type. The event type gives the record length (`FUN_008103f0`), a record is complete when that many bytes have arrived and is then pushed to the input ring of the pads owned by that source. So the stream is a plain byte stream per source: a command may be split over frames and one frame may hold several. The one-byte `80` and `fb` messages the clients send are complete events, so the server forwards each message's bytes unchanged under the sender's node.

What the hub does (BUILT, `kps::port_mode_for`): for PES 2014 links port 7 is `PortMode::Lockstep`, the same builder as PES 2017's port 9. Every message a member sends on port 7 goes to every member including the sender as `[node << 3 | 4] + message`, `node` being the sender's hub node number (the pad ids 1 and 2 OBSERVED in the pad table are the hub's node numbers). The sender needs its own echo because its own pad is filled from the same stream. Test: `pes2014_port_7_is_the_server_built_command_stream` (the observed `80` and `fb` messages). PES 2015 to PES 2021 are unchanged (`PINNED_DIGEST`).

Port 13: the traced client never reads port 13 (the read list is 10, 11, 8, 7, 9), so no answer is owed on the evidence read. Node 1's three bytes `02 01 02` stay INFERRED as a participant list sent to the server only. The hub keeps carrying port 13 verbatim to the other member, as it does on PES 2017 (where the clients' three-byte messages on 13 were also never answered). Not read: whether a later phase (start, pause, full time) reads port 13.

INFERRED, the largest remaining risk: the check in the `CS` path that the raw read's source equals the channel's stored byte (`FUN_00ae47a0`, filled through session vtable slot 9, not followed). It holds if that byte is the client's own node, which is what the raw read reports. If the clients still wait after the stream is delivered, this comparison is where to look.

What the next rerun must show (two clients, Team Play room, 11 VS 11, 5 minutes, hub at trace):

1. Both clients reach the stadium intro as before. The hub logs `messages delivered behind their source node ... stream=7` for each client's `80`, to both members (the sender and the peer).
2. The intro ends and a kick-off follows: the match clock runs on both clients (the strict lockstep step passes once both pads have records). The senders no longer stop after 32 messages: port 7 traffic continues for the whole match at the frame rate, with `stream=7` counts growing in both directions.
3. During play, input on one client (a pad button) shows on the other client's screen. Record any `fb` or `fc` bytes the hub sees in the port 7 log.
4. If the clients stay on the intro: break at `FUN_00aeeed0` (parse) and at the comparison in `FUN_017ec890` (raw source against the stored byte, `FUN_00ae47a0`) to see which check drops the message; print the source byte, the stored byte and the first bytes of the frame.
5. If play starts and then a "connection quality has deteriorated" or `SYNC_FAILED` appears, record which port's traffic stopped first (7, 8, 9, 10 or 12) and whether port 13 carries anything after the kick-off.
6. Half time: the menus appear and resume on both clients.
7. Full time (5 minutes): both clients show the result, `CMD_SEND_...` reports reach the key-value service and the match is stored, and both return to the lobby (the Team Play room) without a dialog.

Three members (2026-10-29): the same builder serves any number of nodes, and the tests pin one identical stream for all three. The trace target `game_relay_sync` (debug) records per state record the port 7 counts sent, queued and unacknowledged per member; see `docs/pes2014-bringup.md`, "Three clients: is the port 7 stream the same for all".

**Rerun 2026-10-28 on d23d4170 (OBSERVED), against the checklist above.** Two clients, Match > Team Play Lobby > Lobby 1, an 11 VS 11 room at 5 min, `[game_relay]` and `[turn]` on, hub at trace.

1. Both clients reached the stadium intro. The hub logged `messages delivered behind their source node ... stream=7` for each client's `80`, to both members.
2. The intro ended and the match started on both. Port 7 traffic continued for the whole match (8192 deliveries to a client by kick-off and still growing), in both directions. The clients' port 9 items (about two a second per node) also continued.
3. Pad input on one client and the same scene on the other: the two clients showed the same play at the same match clock in the hero shot (, 51:30 on both). The port 7 items the hub logged (the first 1024 a node) were one-byte `80` (87) and `fb` (9) messages only; no `fc` was logged.
4. Not needed (the intro ended), so no breakpoint at `FUN_00aeeed0` or `FUN_017ec890` was run.
5. Two of three matches ended with `CMD_SEND_ABNORMALEND` `SYNC_FAILED` from both clients, while the harness held directions on both pads: the first 4.5 minutes in after a goal (first half), the second a minute into the second half. In both, the last traffic before the failure was the nodes' port 9 items; all ports then closed with FIN. Port 13 carried one message per node (`020102` and `020201`) and nothing after kick-off. The third match, with the same input harness, ran to full time. The state check is the one in `docs/pes2014-bringup.md` ("Where SYNC_FAILED comes from"); what differs between the runs is not explained by the relay: the port 9 records (sent by one node only, by the client's own rule) were consecutive, 30 frames apart and delivered once in order, and port 7 gives both members one sequence (`docs/pes2014-bringup.md`, same section).
6. Half time: the Interval menu (Begin Second Half) appeared on both and play resumed after Return on both (`CMD_CHANGE_GAMEPHASE` BREAK1, then 2ND). The second half has to be selected before Return, as on PES 2013.
7. Full time: Team Stats and Player Ratings were the same on both (1 - 1), `CMD_CHANGE_GAMEPHASE` `END` arrived from both, the World stored the match (`MatchCompleted`, reason Normal), and both clients went through Ratings by position and back to the room (`CMD_LEAVE_GAME`) with no dialog. The room then listed "2/0" users on both (its capacity text after the match was not looked into).


## Why the TURN mesh sends nothing for a zero-address peer (READ, INFERRED where marked)

Read from the PES 2021 image. Labels: READ is client code, OBSERVED is what a running client did, INFERRED is a reading nothing has checked yet. Two retail clients allocated on this server's TURN, exchanged relayed addresses, bound channels, and then sent no peer data. This is why the game relay carries co-op instead.

The peer-to-peer session decides which side opens each link by comparing
address strings, and with co-op's zero member addresses both clients decide
to wait for the other. Each client builds its member list from its own
address (`"[a.b.c.d]:port"`, real) and the opponent's address from the relay
record (`"[0.0.0.0]:0"`, because the record is zero), sorts the list
lexicographically, numbers the members by position, and only the member with
the lower number connects actively. `"[0.0.0.0]:0"` sorts first on both
machines, so each client gets number 1 for itself and number 0 for the peer,
and both register a passive listener (READ, `0x141ffe0ec`). Nothing is ever
queued for sending, so nothing reaches the TURN layer, which is why the
captures show no ChannelData, no Send indication and no direct packet
(OBSERVED). After the session's link deadline (default 10 000 000 clock units,
INFERRED to be 10 s) it gives up. No TURN message from the server can change
this. What has to change is the opponent address the client puts into its
session config, and no address can do it while that address is zero: a zero
peer sorts before or equal to any own address the client can form (READ).
