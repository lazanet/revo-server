# Locating the code that refuses to go online, in PES 2017

> **Resolved, 2026-09-15. The client was never refusing.** It was resolving its
> gate through `gethostbyname`, which `PES2017.exe` imports **by ordinal**, and
> this project's DNS hook matched imports by name only. The lookup went to the
> real resolver, `pes17-pc-gate.cs.konami.net` no longer exists, and the
> connection was left holding `INADDR_NONE` - which the client reports as its
> online service having been retired in 2018.
>
> With the hook matching on the bound address instead, PES 2017 resolves its
> gate, connects, and completes a full gate session against this server:
> `corpus/pes2017/reference/gate-session.txt`. Everything below is the trail
> that led there, kept because several of its conclusions were wrong in
> instructive ways.

Static analysis had run out: the strings naming this code have **no absolute
references anywhere in the binary**, so no cross-reference tool can find their
callers. What worked instead was a debugger on the running client. All of this
is observed. The method below transfers to any title whose refusal has no
string references.

## Getting a debugger onto the client process

a gdb session. Three things each fail differently if left out:

- **`set auto-solib-add off`, before attaching.** Otherwise gdb walks the
  process's module list and segfaults outright. It did, twice.
- **The runtime's signals passed through.** It drives thread suspension with
  `SIGUSR1` and memory with `SIGSEGV`. A gdb that stops on those stops on
  housekeeping forever. The first run caught a `SIGUSR1` inside a `winhttp`
  thread and printed a confident backtrace that had nothing to do with the
  watchpoint - worth knowing, because it looks like a result.
- **32-bit registers.** PES 2017 is a 32-bit process on a 64-bit host, so it is
  `eip` and `esp`; `rip` returns "Invalid register".

The executable loads at its preferred base `0x400000` and is not relocated, so
runtime addresses are the same numbers the PE headers give.

## What a watchpoint on the message caught

A read watchpoint on the message's copy in the loaded string table fires during
**rendering**, not deciding. The stack is a widget tree walk: a recursive
layout function at `0x3843e4e` calling itself, then virtual dispatch loops at
`0x3e0c8e9` and `0x3de6e68`, out to a thread entry. Disassembling those frames
shows generic engine machinery - iterate children, call a virtual method -
and one of the arguments is an RTTI descriptor for `game::HidMan`.

So the decision happens on an earlier tick and is gone from the stack by the
time the text is read. Worth stating, because the stack looks like an answer.

## Two anchors that turned out to be dead

- **The task's state names.** `OnlineLoginGateWarningDLC` sits at a fixed
  address, `0x208f55c`. A read watchpoint on it never fired, through a full
  trigger of the dialog. These strings are compiled-in metadata that nothing
  reads, which is also why they have no references.
- **The flow layer.** None of the 2081 flow nodes is a warning or termination
  node, and the only `dialog` values any of them use are the five generic ones.
  The refusal is entirely native.

## What did work: RTTI to the class

MSVC leaves type descriptors in the binary, and the class names itself:

    .?AVTaskConnectGate@onlinelogin@@

From there the standard walk, all confirmed in this binary:

| Step | Address |
|---|---|
| Type descriptor name | `0x24fb294` |
| Type descriptor | `0x24fb28c` |
| Complete object locator | `0x23212b8` |
| **vtable for `onlinelogin::TaskConnectGate`** | **`0x208fd00`** |

Its six virtual functions:

    [0] 0x345b2d4   [1] 0x3459db8   [2] 0x3459e18
    [3] 0x3454507   [4] 0x384352c   [5] 0x2e992f7

`0x3454507` is recognisably a destructor, releasing members at `+0x64`,
`+0x68`, `+0x6c` through virtual calls. `0x3459e18` is a small accessor
comparing a field at `+0x64`. Entry `[4]` at `0x384352c` sits in the same code
region as the layout frames the watchpoint caught, which is consistent with
this class driving the screen the warning appears on.

No instance was live when the process was searched for objects carrying that
vtable, which is expected: the dialog had been dismissed and the task torn
down. The locate is static and the addresses are stable.
