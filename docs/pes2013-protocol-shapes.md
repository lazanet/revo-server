# PES 2013: every shape that moves a request or a reply

This is the complete static picture of the client's protocol layer, not a
sample of it. Earlier work in this repo repeatedly found one mechanism, called
it *the* mechanism, and then tripped over a second one that covered more
ground. The way out was to stop generalising from whatever was in front of us
and instead enumerate the whole surface first, classify all of it, and only
then describe anything.

Every number below carries its denominator. **All 833 functions are
classified; none are unexplained.**

## How the surface was enumerated

Twenty-three functions are the protocol's primitives: the two codecs, the five
typed field accessors, the command-name setter, the request-object helpers, and
the generic request driver. Any function that touches the wire calls at least
one of them. Taking the union of their callers from Ghidra's reference model
(`tools/ghidra/xrefs.sh`, which sees `call rel32`; the byte scan in
`tools/xref-pe32.py` cannot) gives **833 functions**. Their addresses are
tracked in `corpus/pes2013/reference/protocol-functions.txt`;
`tools/ghidra/protocol-surface.sh` regenerates both the list and the ~2.2 MB of
decompiled C, which is deliberately not tracked.

All of this is OBSERVED from a dump of the running client. `pes2013.exe` on
disk is packed, so nothing here could have come from the file.

## The shapes

Percentages are of 833 and overlap freely - a send builder normally also
names a command and calls an accessor.

| n | % | shape |
|---|---|---|
| 496 | 59.5% | **G.** request-object helper (`+0x40`/`+0x44`/`+0x48`) |
| 259 | 31.1% | **C.** named-field accessor (`0xce5b10`, `0xce5700`, `0xce5660`, `0xce5180`, `0xce5b80`) |
| 211 | 25.3% | **H.** scene/service state machine on `this+0x18` |
| 192 | 23.0% | **E.** poll a pending reply, dispatch through the request's own vtable slot 0 |
| 155 | 18.6% | **I.** installs a vtable |
| 151 | 18.1% | **A.** names a command - `FUN_005896f0("CMD_X")`, the send builders |
| 102 | 12.2% | **B.** descriptor-table codec call (`0xce5bc0` read, `0xce58e0` write) |
| 44 | 5.3% | **J.** virtual dispatch through a vtable slot |
| 10 | 1.2% | **F.** generic request driver (`FUN_0057c020`, state at `+0x136`) |
| 5 | 0.6% | **D.** indexed-key builder (`ilist[`) |
| 5 | 0.6% | **K.** switch / jump table |
| 0 | 0.0% | unexplained |

## What actually carries a command, end to end

The request object is the unit. Its layout, read out of the helpers:

| offset | meaning |
|---|---|
| `+0x00` | vtable. Slot 0 = reply-arrived callback; slot `+0x10` = send; slot `+0x14` = receive |
| `+0x3c` | handle of the in-flight reply, `-1` when none |
| `+0x40` | status of the reply that arrived, latched by `FUN_010f9eb0(handle)` |
| `+0x44` | last value of `+0x40` the caller acknowledged (`FUN_0058f030` latches, `FUN_0058f040` reports a change) |
| `+0x64` | where the parsed reply goes; every template builder points it at `this+0xf8` |
| `+0x48` | `std::string`, the command name |
| `+0x136` | the generic driver's own step, 0..4 |
| `+0x18` | the *scene's* step, for the inline template below |

`FUN_0057c020` drives one through five steps: optional wait-spinner, call
`vtbl+0x10` to send (a false return sets the global failure flag
`DAT_016e9990` and aborts), call `vtbl+0x14` to receive, poll `FUN_0057bf40`
until the reply lands, then reset and report completion. Ten functions call
it, and they are the scene-layer entry points.

`FUN_0058f060` is the poll. If the reply handle is live and
`FUN_010f9f60(handle)` says the reply arrived, it calls **virtual slot 0** and
clears the handle.

**That indirect call is the whole reason reply parsers looked statically
unattributable.** A reply is not dispatched by a switch on a command id. It is
dispatched through the vtable of the object that issued the request, and the
command name sits at `+0x48` on that live object, which the parse code never
reads. Nothing in the parser names the command it parses. This is a property of
the design, not a gap in the tooling, and it is why 5 switch statements in 833
functions is the correct count rather than a sign that a jump table was missed.

The practical consequence: to attribute a reply parser to a command, pair it
with its send builder through the vtable they share, not by looking for a
constant inside the parser.

## The generic error test

`FUN_00589550(key, literal)` compares a named reply field against a string
literal. `FUN_00589650()` is exactly `strcmp(result, "NOERR") != 0` - the
generic "did this reply carry an error" predicate, called from 155 of the 833. Every
reply this client accepts therefore carries `result`, and `NOERR` is the only
spelling it treats as success.

## What this corrects in this repo's own notes

- The jump table at `0x590f80` recorded in `pes2013-bringup.md` is real, but it
  sequences **one session's own steps** (shape H) - it does not route replies
  by command id, and nothing else does either. There are 5 switch statements in
  the entire 833. Any future note that reaches for "the dispatch table" should
  say which object's steps it sequences.
- "Only 26 of 72 reply blocks are statically attributable" was stated as a
  property of the binary. It is a property of the vtable indirection described
  above, and the pairing route through the send builder was available the whole
  time.

## The two shapes a command is issued in

These two cover **151 of 151** send builders, so a command is issued one of
exactly these ways.

### 1. The inline template - 56 builders, 57 commands

The most common single function shape in the client. `FUN_0057cef0`
(`CMD_JOIN_COMMU_MODE`) and `FUN_0057d120` (`CMD_LEAVE_COMMU_MODE`) are
character-for-character identical apart from the command name:

    state 0        -> 1
    state 1        FUN_00589720(); FUN_005896f0("CMD_X");
                   this+0x64 = this+0xf8;          // where the reply lands
                   -> 2
    state 2        if (FUN_00588e40(req)) {        // a reply arrived
                       FUN_00589650();             // result != "NOERR"?
                       -> 0x1869e
                   }
    state 0x1869e  return 0x18601                  // "done" to the caller

A zero low byte in the return means "still running", `0x18601` means complete.

`0x1869e` is **not an error state**, though `pes2013-bringup.md` labels it one
for the gate session. 72 functions assign it and 50 compare against it; it is
the generic "this step machine has finished" sentinel, reached here on the
success path. Whether the step succeeded is a separate question answered by the
`NOERR` test.

### 2. No reply wait - 95 builders, 85 commands

90 of these 95 never call the wait primitive at all. Two sub-cases:

- Nothing comes back. `CMD_SEND_*` and the `CMD_WATCH_*` family, where the
  builder registers a subscription rather than asking a question. Eight
  builders name more than one command for this reason - `FUN_00622b00` sets up
  `CMD_SEND_ALIVE`, `CMD_WATCH_ENTRY_GAME`, `CMD_WATCH_FORCELEAVEROOM` and
  `CMD_WATCH_ALIVE` together.
- The reply is asynchronous. 44 of the 95 leave it to `FUN_0058f060`, which
  dispatches through vtable slot 0 when it lands.

The commu and Master League families are almost entirely in this second shape,
which is worth knowing before implementing them: a blocking reply is not what
the client is waiting for.

## Worked example: CMD_GET_PLAYERINFO

`FUN_005a9a60` is the template with `this+0x180` as the argument source.
`FUN_005a8970` is its reply consumer, and reading it gives the exact field set
the client parses - 49 names, including two indexed sub-records `compe_list[`
and `teamLog[`. This is how to get a command's true field list: not from the
string pool by proximity, but from the consumer the template hands the reply to.
