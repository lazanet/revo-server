# PES 2018: the AES ("enhanced") packet path

Read from the 64-bit dump (`PES2018.exe`, image base 0x140000000), decompiled with
the 64-bit Ghidra path. No client was run. Labels: READ is taken from the client's
code or data, INFERRED follows from READ facts but was not seen to execute, CHOSEN
is a value this project picked because nothing establishes Konami's own. The
implementation is `crates/pes-proto/src/enhanced.rs`.

## Which packets (READ)

The id classifier is `FUN_1415da0b0`. It XORs the first two wire bytes with
`5b 9f` and accepts the result when it is one of 0x10, 0x20, 0x21, 0x22, 0x60,
0x70, 0x71, 0x72 (the plain frame). Otherwise it reads the two bytes as a raw
big-endian id and accepts exactly four: **0x1060, 0x1070, 0x1071, 0x1072**. Any
other value ends the receive loop. These are the command envelope (0x60) and the
three chunk ids (0x70/0x71/0x72) with bit 0x1000 set. No other id has an AES form.

The receive loop (`FUN_1415d7840`, `gate-receive-loop.c`)
tests `id & 0x1000` per packet. Plain goes to `FUN_1415d9970`, enhanced to
`FUN_1415dad50`. The decision is per packet, in both directions, so a connection
can interleave the two.

## Which direction uses it (READ)

Sending: `FUN_140fafe20` calls the send routine `FUN_1415d7e70` with a third
argument computed at 0x140fb0036 as `(global + 0x144) > 0`, where the global is
the network-library object at `_DAT_142f6b2b8`. So the client sends every command
in the enhanced form once it holds a session key, and in the plain form before.
Receiving: whichever form the packet's id says (the cipher for that form must
exist, or the packet is dropped, `FUN_1415db8d0`). INFERRED: a server may answer an
enhanced request with a plain reply; the receive side never compares the two.

## Where the key comes from (READ)

The key is sent by the server. The decoder `FUN_141a521a0` is the reply decoder of
`CMD_SET_CURRENTPLAYER` (it reads the `green_ping` ... `max_input_delay_frames`
fields and ends with the two below). Field `key` (string at 0x14259687c) is decoded
as standard base64 (`FUN_1415dc6e0`, alphabet A-Z a-z 0-9 + /, CR and LF skipped,
`=` padding) into config bytes at config+0x2e0; field `key_size` (0x142596b28, a
number) goes to config+0x31c. After the reply (code at 0x140ed45e7):

- `key_size == 0x20`: `FUN_1415d4900` stores the 32 bytes as the AES session key
  (`_DAT_142f6b2b8 + 0x124`, length at +0x144).
- any other nonzero `key_size`: `FUN_1415d4930` stores the bytes as a new
  Blowfish key instead (`+0xe8`, length at +0x120, at least 8). The retail
  Blowfish key at 0x142dc7910 (0x38 bytes) is loaded by `FUN_140f3fa40` while
  that length is still 0.
- `key_size == 0` or absent: nothing changes; the client stays plain.

No key or IV is a constant in the binary. The `KeyExchange*` and
`SessionKey*Algorithm` strings (0x1422e40f0 to 0x1422e4210) belong to the
peer-to-peer link controller configuration (`dlcp`/`kps`), not to the gate.

## Cipher (READ)

`FUN_1415db820(kind)` builds the cipher: kind 0 is Blowfish, kind 1 is the AES
wrapper (`FUN_1415d8930`, vtable 0x1424ce498) over Windows CNG. Provider name
`AES` (0x1424ce0a0), property `ChainingMode` set to `ChainingModeCBC`
(0x1424cdf68; the ECB value at 0x1424cdf20 is used by the unused sibling slot),
key length 32 (AES-256), no padding flag, block size 16 (`FUN_1415da740(obj,
cipher, 0x10)`). The IV is 16 bytes from the packet header (below).

## Frame (READ, `FUN_1415dad50` receive, `FUN_14a6feb50` send)

```
 0   2  id, big-endian                     clear, not XORed
 2   2  len, big-endian, 1..=0x410         clear, the padded payload length
 4  16  IV                                 clear
20   4  counter, big-endian                 encrypted
24  32  SHA-256 digest                      encrypted
56 len  payload, padded                     encrypted
```

Encrypted part: bytes 20 to the end, one AES-256-CBC message under the session
key and the header IV, no cipher padding. The receiver decrypts `len + 0x24`
bytes in place (`FUN_1415dac20`), so `len + 36` must be a multiple of 16 or the
tail is garbage; the sender encrypts `round_up(len + 0x24, 16)` bytes.

Digest: `FUN_1415dc600` initialises 0x6a09e667 0xbb67ae85 ... (`FUN_1411ef1f0`) and
writes 0x20 bytes, so plain SHA-256, **no key**. Input: the first 24 header bytes
as they are after decryption (id, len, IV, counter) followed by the padded payload
of `len` bytes. Compared over 32 bytes with the decrypted digest field.

Padding: after the digest check the receiver looks at the last byte `b`; when
`b <= 0x10` and the last `b` bytes all equal `b` it drops them (PKCS#7). Total
packet size is `0x38 + len`; the length check is `len <= 0x410`, `len != 0`.

Chunk limits: the sender splits a message above 0x3d7 bytes (0x3f7 for the plain
form), with 0x3d3 (0x3f3) bytes in the first slice (`FUN_1415d7e70`).

## What this server does

CHOSEN: padding is always 1 to 16 bytes (a full block when already aligned); the
IV is any 16 bytes, fresh per frame (the client draws 16 random bytes per message,
`FUN_1415d7730`); the counter is sequential. The module encodes and decodes the
frame and the key field and has unit tests for: the AES-256-CBC primitive against
the published vector, SHA-256, the layout, tampering, length rules, classification.
There is no client-derived known-answer vector, because key and IV are runtime
values.

Not wired into a connection yet, on purpose. The server's default is correct as it
is: it never sends `key`/`key_size`, so a PES 2018 client keeps using the plain
frame and Blowfish and never emits an id with bit 0x1000. To use AES a handler
would reply to `CMD_SET_CURRENTPLAYER` with `key = SessionKey::to_field()` and
`key_size = 32`, keep the key per connection, route a first byte pair through
`enhanced::classify`, and answer enhanced requests with `enhanced::encode`.

## What a run would have to read

Nothing is missing to implement it. To verify it against a retail client, break at the return of `FUN_1415dac20` (called from
`FUN_1415dad50`) and read the 0x38 header bytes at `param_1 + 0x488` of the
frame object (decrypted id, len, IV, counter, digest) and compare with the packet; and
break at `FUN_1415d4900` (0x1415d4900), reading 32 bytes at `rdx`, to see the key
as stored, confirming the base64 decode. Open: whether the client accepts a plain
reply to an enhanced request (INFERRED yes), and the exact padding the client's own
sender uses (the receiver's strip rule is READ, the sender's pad site is not).
