# Konami's NTL library, and what PES 2017's network test actually does

All of this is **observed**, from a retail PES 2017 client talking to this
project's own STUN server. The client's own log is the source, read out of its
memory with a local client-run script; the raw sessions are in
`corpus/pes2017/reference/ntl-stun-session.txt`.

## The client logs its own work, and the log can be read

`GateInfo.php` returns `LOG_ACTIVE` and `PUT_LOG_URL`. Those turn on NTL's own
logging and say where to upload it. The upload has never been observed, but the
log is written to a heap buffer either way, so it can be read straight out of
the process. That is what a local client-run script does.

This matters more than any single finding in this file. A client that silently
rejects a reply is the failure mode this protocol family cannot diagnose (see
CONTRIBUTING.md), and NTL is the one component that describes its own reasoning. It
prints every message it sends, every message it receives, which NAT-behaviour
test each belongs to, and every attribute it parsed:

    ${"SendStunMsg":"[ REQUEST ][ BINDING ] to [ <SERVER>:3478 ][ 12 bytes ]","tid":"...","act":"MappingTestIA"}
    ${"RecvStunMsg":"[ SUCCESS_RESP ][ BINDING ] from [ <SERVER>:3478 ][ 88 bytes ]","tid":"..."}
        |->> [ MAPPED_ADDRESS ][ <SERVER>:40016 ]
        |->> [ XOR_MAPPED_ADDRESS ][ <SERVER>:40016 ]
        |->> [ SOURCE_ADDRESS ][ <SERVER>:3478 ]
        |->> [ RESPONSE_ORIGIN ][ <SERVER>:3478 ]
        |->> [ CHANGED_ADDRESS ][ <SERVER>:3479 ]
        |->> [ OTHER_ADDRESS ][ <SERVER>:3479 ]
        |->> [ SOFTWARE ][ pes-server ]

The library is `NTL 1.8.4c-Windows`, named in the binary's string table.

## The test sequence

Four messages, in this order:

| Act | Sent to | Carries |
|---|---|---|
| `MappingTestIA` | primary | the vendor extension, 12 bytes |
| `MappingTestII` | the `OTHER-ADDRESS` address, **primary port** | nothing |
| `MappingTestIII` | the `OTHER-ADDRESS` address and port | nothing |
| `FilteringTestII` | primary | `CHANGE_ADDRESS` with value 2 |

Then `KeepAlive` against the primary every twenty seconds, indefinitely.

Two things follow from this, and both were wrong in this project before.

**The mapping tests are RFC 5780, not RFC 3489.** They carry no
`CHANGE-REQUEST` at all; they are plain binding requests sent to the address
the first response named. An earlier note here read the absence of
`CHANGE-REQUEST` as evidence that the NAT-behaviour tests were never starting.
They were starting and had nowhere to go, because this server announced no
alternate address. Tests II and III were sent into a void, and the log is what
made that visible.

**`FilteringTestII` does use `CHANGE-REQUEST`**, with the change-port bit. So
the library speaks both RFCs, and a server has to answer both.

## The vendor attribute is Konami's, and it decodes

`0xf000` is not opaque. The client's log unpacks its own copy:

        |->> [ ATTR_EXTENSION ]
        |	|->> [ O573_ID ][ 0x0573 ]
        |	|->> [ O573_REV ][ 0x0000 ]
        |	|->> [ O573_CRD_REQ ][ 2 ]

So `0xf000` is a container of sub-attributes, tagged `O573`. Konami's own
numbering: 573 is the company's long-standing self-reference. The `0x9090` and
`0x9091` attributes seen in the second request belong to the same family; the
library's own names for its other attribute types are in the binary and include
`RP_P2P_HEADER` (carrying `TO` and `FROM`), `RP_RELIABILITY`, `CHANNEL`,
`XPEERADDR`, `INTEGRITY`, `TRANSPORT`, `SIGN`, `SEQ` and `O573_*` variants for
channel request, response and revision.

The `KeepAlive` messages carry `RP_P2P_HEADER` with `TO` `0x1000` and `FROM`
`0x0001`, which is peer addressing, not STUN.

## What this changed, and what it did not

Historical: written while `VMEO324` was open; PES 2017 is now verified (`docs/pes2017-locating-the-refusal.md`).

Announcing an alternate address moved the client from two STUN requests to a
completed probe: every one of the four tests now gets an answer, and the client
settles into its keepalive. That is the NAT test passing, confirmed from the
client's own log rather than inferred.

**It did not clear `VMEO324`.** The dialog still appears, with every test
succeeding. So whatever raises it is downstream of the network test, and the
network test can be struck off the list of candidates - which is the first time
anything has been struck off it with evidence rather than by elimination.

Note also that the code is **`VMEO324`**, not `VME0324`: four letters then
three digits, the same shape as `FDDN539`, which is what the client shows when
STUN does not answer at all. Earlier files here had the letter O as a zero.
`VMEO` is also the prefix PES 2021 uses for `VMEO_0006`, which in that
generation turned out to be the server-status check, so the prefix looks like a
subsystem tag shared across generations.

## A deployment constraint worth knowing

The alternate address has to be reachable *from the client's socket*, and that
is stricter than "reachable from the host". Announcing a second address on a
different local interface produced no response to tests II and III at all,
while a plain probe from a host process to the same address answered fine. The
NTL socket does not follow a route to another local interface. An alternate on
the same address and a different port works, and is what a single-address
operator should configure; two addresses on the same interface is the correct
answer for a real deployment and has not been tested.
