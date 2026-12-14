# What PES 2017 does before it reaches a gate

Captured on 2026-09-15 with this project's own DNS hook and a recording HTTP
server, from a real PES 2017 client. Nothing had ever been observed from this
title before; every line below is from a running game.

The important finding is that **PES 2017 does not dial its gate first.** It
runs two checks before the gate is ever resolved, and each has its own error
code and its own dead hostname.

## The order

| Step | Hostname | Error when it fails |
|---|---|---|
| 1. STUN | `pes17-pc-stun.cs.konami.net` | `CODE:FDDN539`, "please make sure your network settings are configured correctly" |
| 2. Network connection test | `ntl.service.konami.net` | `CODE:FDDN535`, "unable to connect to server for network connection test" |
| 3. Gate | `pes17-pc-gate.cs.konami.net` | reached; gate sessions complete (`docs/pes2017-login.md`) |

Pointing STUN at this project's own STUN server moves the client from the first
error to the second, which is how the order was established.

## The network connection test

```
POST /ntl/api/GateInfo.php
Host: ntl.service.konami.net
User-Agent: NTL HttpModule/0.1
Content-Type: application/x-www-form-urlencoded; charset="utf-8"

req=7b227469746c65436f6465223a2250455332303137...
```

The body is a single form field whose value is **hex-encoded JSON**:

```json
{"titleCode":"PES2017","locale":"US","version":"1.04.01","extra":""}
```

The binary carries three URLs for this endpoint, one of them Konami's own
internal host:

- `http://ntl.service.konami.net/ntl/api/GateInfo.php`
- `http://resic06.konami/ntl/api/GateInfo.php`
- `http://172.28.123.65/ntl/api/GateInfo.php`

### The reply's shape, read out of the consumer

Found by tracing rather than guessing, which is what four failed candidate
replies should have prompted sooner. A 32-bit image addresses data with
absolute immediates, so a cross-reference is the string's virtual address
written little-endian in a code section - `tools/xref-pe32.py` does that.

The three URLs live in a table at VA `0x2550d6c`. The response keys sit in the
same string block as the request template and the `req=` field name:

```
PUT_LOG_URL  SERVER_TIME  LOG_ACTIVE  API_STATUS  STATUS  req=
{"titleCode":"%s","locale":"%s","version":"%s","extra":"%s"}
```

They are **upper snake**, not the camel case of the NTL library's own log
format, which is what the earlier guesses used and why all of them failed
identically.

**`STATUS` and `API_STATUS` are numbers.** The consumer at VA `0x3c11bd7` calls
a get-this-field helper and then `strtol(value, end, 10)` on the result, so a
string like `"OK"` parses as zero by accident rather than being compared as
text.

The candidates tried, in order, and what each produced:

| Reply | Result |
|---|---|
| hex of `{"result":0}` | `FDDN535` |
| hex of the camel-case log vocabulary | `FDDN535` |
| the same as plain JSON | `FDDN535` |
| the real keys with `STATUS:"OK"` | `VMEO324` |
| the real keys with `STATUS:1` | `VMEO324`, after a loading phase |

## The other reason FDDN535 would not clear

The client's STUN request never got an answer, and the reason was not the
server. The game sends from the machine's LAN address to whatever the gate
hostname resolves to, so pointing STUN at `127.0.0.1` produces a datagram with
source `192.168.0.149` and destination `127.0.0.1`. That is a martian and the
kernel drops it.

Pointed at the machine's own LAN address instead, the exchange completes:

```
0x0001 Binding Request   ->
0x0101 Binding Success   <-
```

**A deployment must give this client a routable address for STUN.** Loopback
works for the TCP gate and does not work here.

## PES 2017's STUN vendor attributes

The client sends **two** Binding Requests, with different vendor attributes.

The first, early in the boot:

```
00 01 00 0c              Binding Request, length 12
f0 00 00 08              attribute type 0xf000, length 8
05 73 00 00 00 00 00 02  value
```

The second, once the boot gets further:

```
00 01 00 2c              Binding Request, length 44
90 90 00 18              attribute type 0x9090, length 24
10 00 00 01 00 00 ...    24 bytes
90 91 00 0c              attribute type 0x9091, length 12
00 01 01 03 00 00 00 00 00 00 00 04    12 bytes, trailing counter
```

**This corrects an earlier claim in this file.** It first recorded only the
`0xf000` request and concluded that the vendor attributes are not constant
across the family, because a contributor on a public forum reports `0x9090` (24 bytes)
and `0x9091` (12 bytes) for PES 2018 and PES 2021. That conclusion came from a
capture that stopped before the second request was ever sent. With the boot
running further, PES 2017 sends **both**, and the `0x9090`/`0x9091` lengths
match what that contributor reports exactly, down to the counter in the tail of
`0x9091`.

So the vendor attributes **are** shared across at least three generations, and
they are a reasonable structural anchor after all. The lesson is the one this
project keeps relearning: a negative result from a capture that ended early is
not a negative result.

**Superseded by `docs/pes2017-ntl.md`.** Everything below in this section was
written before the client's own NTL log could be read, and two of its
conclusions were wrong.

Echoing the vendor attributes back does not help; that much still holds, and
`PES_STUN_ECHO_VENDOR` remains as the record of it. But the attributes are not
opaque: `0xf000` is `ATTR_EXTENSION`, a container of `O573_*` sub-attributes,
and the client unpacks its own copy in its log.

## Superseded

Superseded: PES 2017 now completes this sequence (see `docs/pes2017-login.md` and `docs/titles.md`).

## NTL is Konami's NAT traversal, not just a test

The same library carries `MappingTestI` through `MappingTestIII`,
`FilteringTestI`, `HairpingTest`, `STEP_UHP_CONNECT`, `RefreshPermission` and
the UPnP `WANIPConnection` service names. So "network connection test" means a
full NAT-behaviour probe, and the endpoint above is how the client is told
where to run it against.

This is the part PES 2021 reaches through `GET_TURN_SERVER_LIST` in its URL
list instead, which is one of the few places the two generations differ.


## Why PES 2021 never showed this

Tested directly: PES 2021 resolves `ntl.service.konami.net` at boot and then
posts nothing to it, going straight to its gate. PES 2017 posts `GateInfo.php`
at boot and stops there until the answer satisfies it.

Both binaries carry the same NTL client and the same endpoint URLs. The
difference is where in the boot each generation uses it, which is why this
never appeared in any PES 2021 work.
