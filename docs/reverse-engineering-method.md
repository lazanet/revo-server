# Reading a PES client's protocol out of its binary

What worked for PES 2013, written up when PES 2013 was done and kept as a retrospective: PES 2017 to PES 2021 have since been brought up with it.
`docs/pes2013-bringup.md` is the chronological account with every wrong turn in
it; this is the distilled method, the structural findings that are likely to
carry across titles, and the traps that cost the most time.

Read `tools/ghidra/README.md` alongside this: it holds the pipeline's commands
and the 2013-specific addresses. This file is about *why* each step is there and
what to expect when the title changes.

## The rule the whole method rests on

**The client is the only authority on its own protocol.** A recorded session is evidence of what a client
*tolerates*, never of what it *reads*. That distinction is not pedantry; it was
measured. Of 268 distinct reply field names read out of the PES 2013 binary, 162
were never present in the session this project had recorded. In the other
direction that session carried `md5`, `present`, `block_player_list`, `list` and
`legends_player_num`, none of which appear anywhere in the client's image, so
the client cannot read any of them.

Both errors are invisible on the wire. A client that ignores a field you should
not have sent looks exactly like a client that wanted it.

## Step 1: get a file a PE loader will accept

Retail PES executables are packed - `pes2013.exe` has `.text` entropy 8.00 -
so nothing static can be read off the file on disk. Everything starts from a
dump of the running process.

Two obstacles, both solved in `tools/`:

1. **Yama.** `ptrace_scope=1` (the Ubuntu default) means `/proc/<pid>/mem` is
   readable only by an *ancestor* of the target. A game launched from a shell
   that has since exited is nobody's descendant.
   a local client-run script launches the game itself and dumps the child
   that appears beneath it - six processes down.
   The same rule governs gdb later, which is why the tracer has to launch the
   game rather than attach to it.

2. **The dump is not a PE.** This is the one that costs an hour if missed. A
   dump holds each section at its **virtual** address while the section headers
   still describe **file** offsets, so every PE reader reads the wrong bytes for
   everything past `.text`. The usual fallback - load it as a flat blob -
   throws away the section table, and with nothing to say which bytes are code
   Ghidra either disassembles all 24 MB including the 8.7 MB that is data, or,
   told not to analyse, builds function bodies from seeds that swallow megabytes.

   `tools/pe32-unmap.py` points each section's file offset at its virtual offset
   and marks sections outside the dumped window empty. The headers survive the
   dump intact and say exactly where everything is; after that the PE loader does
   the work and function bounds are real.

**Do this before anything else.** Most of the wrong answers below trace back to
working on an image whose function boundaries were guesses.

## Step 2: analyse, but not exhaustively

`tools/ghidra/FastAnalysis.java` turns off Decompiler Parameter ID, Decompiler
Switch Analysis, Call Convention ID, Create Address Tables and Embedded Media.
On the 2013 image that is six minutes and 47,321 functions with a median body of
113 bytes, against a full analysis that does not finish in a useful time.

The Ghidra project is the expensive artifact and it is reusable. Once imported,
any address is one `decompile.sh` away, and every question below is a
decompile-and-read rather than a re-analysis.

## Step 3: find the shape before reading any fields

The thing that made PES 2013 tractable was discovering it is **table-driven**.
There are not ~200 hand-written parsers. There is one read codec, one write
codec, and ~93 descriptor arrays.

    read codec   0xce5bc0     16-byte descriptors
    write codec  0xce58e0     20-byte stride

    descriptor: [ name*, type, dest, size ]     NULL name terminates

    type codes: 0 i8   1 u8   2 i16  3 u16  4 i32
                5 u32  6 i64  7 f32
                8 text (fixed buffer)   9 text (std::string)

There is no bool type; a flag is text `"0"`/`"1"` or `"YES"`/`"NO"`. Every
reader defaults to `0x7b` on failure, which is a useful signature when reading
decompiled C.

**Look for this shape first in any new title.** The payoff is that one extractor
over the descriptor arrays yields the whole vocabulary - for 2013, 93 structs
and 564 typed fields - instead of 200 separate reading sessions. The specific
addresses will not carry to 2017+, but the *pattern* is a Konami house style and
is worth half a day of looking for before falling back to per-command reading.

Where the encoding differs, expect the table to survive and the type system to
change: PES 2017 reads JSON and PES 2021 MessagePack where 2013 reads ASCII
`key=value`, but 2017's `CmdGetServerEnvResult::decode` is still a run of typed
accessor calls keyed by literal field names.

## Step 4: the anchor for a systematic sweep

Field names are `.rdata` literals pushed as `push imm32` immediately before the
accessor call that consumes them. Scanning for that pattern found ~7.8k literals
across ~8.2k sites, and a dozen call targets cover the bulk.

That bounds the work: for each accessor, take its callers, decompile them, read
the key and the type out of the decompiled C. Constant propagation comes free
from the decompiler, which is the entire reason to decompile rather than scan
strings.

**Scanning strings is not a substitute.** `tools/pes2013-*.py` attribute a field
to a command by proximity in the string pool, and that is why 38 of 75 commands
came out sharing one `reads:` set. See the next section.

## Step 5: know which attributions are real

This is the single most important discipline, and the one that produces
confident nonsense if skipped.

Of the 72 PES 2013 commands with a reply block in
`corpus/pes2013/reference/command-schema.txt`, **46 share that block with other
commands**. One parser function serves many messages, so the extractor attributes
the whole function's field set to every command that reaches it. Those blocks are
supersets and say nothing about any individual command. `CMD_GET_SVRVERSION` and
`CMD_GET_URLLIST` come out with identical `reads:` sets, both claiming `svrlist`,
which neither reply carries.

Only the **26 with an exclusive block** could be implemented honestly. Implement
those; leave the rest alone and say so. `drop_shared_attributions()` in
`crates/pes-era-keyvalue/tests/pes2013_schema.rs` is the filter.

The same caution applies to a field's *shape*. The extraction records which
reader a field goes through, and a field read through a nested reader belongs
inside a record, not at the top of a reply. That guard
(`no_pes2013_reply_contradicts_the_clients_own_field_types`) caught five fields
this project had just added flat - `fairplay_num` and the four
`CMD_WATCH_MATCHING_CONDITION` bounds - which would each have cost a client run
to find.

## Step 6: list spellings are per-list, and must be read

This era writes a list in two different ways and the difference is fatal:

    indexed   bklist[0].name=...      one literal key per entry field
    nested    ulist=[{...},{...}]     one key holding a document

A client builds one or the other per list. The client's image contains `bklist[`
and `ilist[` and never the bare names, so those are indexed and a nested reply is
simply not read. Grep the image for `name[` versus `name` and decide **per
list**; `tools/pes2013-indexed-keys.py` does this and writes
`corpus/pes2013/reference/indexed-keys.txt`.

Getting this wrong produces a reply that decodes, logs clean, and silently does
nothing.

## Step 7: what to do when static reading runs out

Naming which command a descriptor table serves is where static analysis stopped,
and it is worth recording exactly why, because eight approaches converged on the
same eleven commands before the reason was understood.

**There is no lookup.** No (command, handler) pair exists anywhere in the data,
and no handler address is ever pushed beside a command literal. The command name
lives at `this+0x6c` on the command object (written by `0x5896f0`), the state at
`this+0x18`, the result buffer pointer at `this+0x64`; dispatch is a state
machine `FUN_0057c020` on `this+0x136` making virtual calls through vtable
offsets `+0x10` (send) and `+0x14` (receive). The parse code never touches
`+0x6c`. **The pairing only exists for a live object.**

So the answer is dynamic. `tools/pes2013-trace-codec.py` breaks on both codecs
and logs the descriptor array together with the reply text, which carries
`msg="CMD_X"`. Every reply the client parses names its own table.
a local client-run script drives a session under it.

Practicalities that cost a run each:

- gdb must be an **ancestor** of the client (same Yama rule as the dumper), so
  the runner launches the game and then becomes gdb.
- The runtime's signals must be passed through or gdb detaches at once:
  `handle SIGUSR1 SIGUSR2 SIGSEGV SIGPIPE SIG33 SIG34 nostop noprint pass`.
  Passing `SIGSEGV` more than doubled the captured traffic, 9.8 KB to 24.7 KB.
- Attach **before** the conversation you want. A tracer that attached 38 seconds
  late missed the entire gate sequence.
- The pad daemon must be serving before the game starts: a game binds the pads
  it can see at start-up and never looks again.

## Traps, each of which cost real time

**Vtable contiguity.** Merging adjacent function pointers into one vtable is
wrong and broke three separate attempts at pairing. What looked like a 104-slot
vtable was several classes, with the same method appearing at index 40 and at 92.
Find vtable *starts* from constructor references - `c7 /0 imm32`, `b8+r imm32`,
`68 imm32` - not from runs of plausible pointers. `tools/pes2013-vtable-starts.py`.

**"Nothing references this function."** That is impossible, and it means the
boundary is wrong or the cross-reference scan is too narrow. A scan that covered
`push imm32` and `mov r32,imm32` but missed `lea` and register-computed targets
produced exactly that, and the conclusion drawn from it - that the binding was
made at run time and was not in the binary - was wrong.

**`tools/xref-pe32.py` cannot see a call.** It finds the target's virtual
address written little-endian, which is how a 32-bit image addresses *data*, and
a `call rel32` encodes a displacement instead. So it finds vtable slots and
misses call sites, and a directly-called function looks unreferenced. Asking it
about `CMD_GET_PLAYERINFO`'s constructor returned nothing; Ghidra, which
resolved the relative calls during analysis, returned fourteen callers.

Use the byte scan for data references and `tools/ghidra/Xrefs.java` for code
ones. The two answer different questions and neither subsumes the other.

**A correct decompile producing fewer results.** The codec-table extractor
accepted only pointer operands as field names and silently dropped string
literals, so a *better* input produced zero tables and every earlier number had
come from the worse one. When a fix reduces output, check the extractor before
believing the data.

**Size checks on variable-length types.** The same extractor had a minimum size
for every type, which truncated each table at its first type-9 field, because
type 9 is a `std::string` and carries no buffer size.

**Counting lines instead of records.** "151 commands with request fields" was
151 field *lines* across 62 commands. Count the thing you are reporting.

**Reaching the class and calling it the command.** A vtable walk that reaches the
class serving a command has not named the command; one class serves many.

## Step 8: turn the findings into guards, not notes

Everything above decays. The defence that worked is tests that read the corpus
rather than repeat it:

- `every_command_the_pes2013_client_can_send_is_in_the_catalog` reads
  `command-requests.txt`. A name the client can send and the server does not know
  gets refused, whatever the command means - which is how `CMD_GET_SERVER_ENV`
  stopped a retail client dead at an error dialog.
- `each_reply_matches_the_clients_own_field_table` reads `command-schema.txt` and
  fails if a reply omits a field the client reads.
- `no_pes2013_reply_invents_a_field_name` fails on a name absent from the image.
- `no_pes2013_reply_contradicts_the_clients_own_field_types` fails on a type or
  nesting disagreement.
- `report_lists_sent_nested_under_an_index_only_name` reports the spelling trap.

A corpus file that nothing reads is a file that goes stale. Every extraction
committed under `corpus/<title>/reference/` should have a test that consumes it.

## What moving to 2017+ looked like (retrospective)

Carried over:

- Packing, so the dump-and-unmap path is the same.
- The table-driven decode shape, with a different type system underneath.
- Field names as literals beside their accessor, so the sweep anchor holds.
- The shared-parser attribution trap, which is a property of how the client is
  written rather than of the encoding.
- The class-not-command ceiling, and therefore the need for a live trace to
  name tables.

Different:

- Encoding. 2017 reads its HTTP replies as JSON, 2021 as MessagePack, both
  against 2013's ASCII `key=value`. `pes_proto::title` already keeps these apart
  and a client will not tolerate the other.
- Reply shapes are not subsets of each other. PES 2017's `CMD_GET_PLAYERINFO` is
  a handful of scalars plus five nested records; 2013's is 45 flat fields with
  indexed keys like `desired_position[0]`. Sending 2017 the 2013 shape faults it
  inside msgpack.
- Numbers arriving as text. PES 2017 runs several `CMD_GET_SERVER_ENV` fields
  through a `strtol` helper, so they must be sent as strings. That is only
  visible by disassembling the decoder - the schema extractor's own scan missed
  `useable_team_id` and `key`. See `SERVER_ENV_AS_TEXT` in
  `crates/pes-era-keyvalue/src/pes2021_menu.rs`.
- Existing work. `docs/pes2017-*.md` already record that generation's boot
  sequence, login, terms and the located refusal; start there rather than here.

## The debugging loop that actually converged

Read the client's own verdict first - it names the failure on screen - then the
server log, then the decoded capture, and only then change code. One change per
cycle, verified once.

Worked examples from the 2013 bring-up, each one cycle:

| Symptom | Cause |
|---|---|
| "Unable to send or receive Data." | port 5001 not published |
| Stuck on "Establishing communications" | client opened TLS to a plain HTTP asset port; `tools/tls-front/` |
| "An unexpected problem has occurred..." | `CMD_GET_SERVER_ENV` absent from the catalog, so nothing answered it |
| Same dialog, four screens later | `CMD_SET_PLAYERPROFILE` arrives on `MENU`, implemented only on `ACCOUNT` |

The last two are the same underlying failure: a command the client sends that
the server does not know about is refused, and a refusal stops the client. That
is worth checking before anything subtle.

`PES_DISCOVERY=1` acknowledges every unmapped mutation and logs each one loudly,
which maps a batch of commands per run instead of one per four-minute boot. It
tells the client things that are not true, so it is for mapping only.

## Enumerate the whole surface before describing any of it

The single most expensive habit on PES 2013 was finding one dispatch mechanism,
calling it *the* mechanism, and then discovering a second that covered more
ground. Each cycle cost a session and the conclusions from it had to be
withdrawn.

What ended it: take the union of callers of every message primitive, decompile
all of them in one batch, classify the whole set, and report every count with
its denominator. On PES 2013 that was 833 functions and eleven shapes, with
nothing left over - see `docs/pes2013-protocol-shapes.md` and
`tools/ghidra/protocol-surface.sh`, which is the reusable form.

Two things fall straight out of doing it that way and are worth expecting on
2017+:

- A **switch on a command id may simply not exist.** PES 2013 has five switch
  statements in 833 protocol functions. Replies dispatch through slot 0 of the
  issuing request object's vtable, and the command name lives on that live
  object where no parser reads it.
- Therefore **attribute a reply parser through the send builder that shares its
  vtable**, never by searching the parser for a constant. A parser that names
  nothing is the normal case, not a failure of the tooling.

## Reading what the client puts on screen

An error dialog is the client's own verdict, and the text is evidence. It is
not in the executable: PES 2013's UI strings live in `img/dt05_<lang>.img`, and
`tools/pes-text.py` reads them. Its header records the format.

Two things that cost a detour on PES 2013 and will cost one again:

- **`dt00_e.img` is English commentary, not English text.** The `dt00_*`,
  `dt01`, `dt02` and `dt11` archives hold entries beginning `80 00`, which is
  CRI ADX audio. Searching them for a dialog string finds nothing and looks
  like the string is absent.
- **A search that finds nothing must be controlled before it is believed.**
  Searching for a phrase that was on screen a minute earlier is the control. It
  is what showed that this repo's `find-text-in-cpk.py` does not apply to these
  files at all - they are AFS, not the ESYS container it scans for - rather
  than that the phrase was missing.

**A string's position in a table says nothing about which code raises it.**
Storage order is storage order. PES 2013's "Unable to connect." sits in a
section named `Xbl4W`, next to "Connection lost." - and a retail *PC* client
raised it, along with a message from `Nm2W`, minutes apart in one session. A
section name, a neighbour, or a plausible-looking block is not evidence about a
branch, and more than one branch can reach the same message.

What the text does give is a precise name for the message: the pair (section
id, record id) - `(1113, 3)` for "Unable to connect.". Searching for 1113
alone is a dead end: 23 unaligned coincidences inside instructions, the only
clean one being a `%-24s(%04d)` logger emitting source line 1113.

**The id is packed, and that is what to search for.** `FUN_0077d620(dest, fmt,
id, arg)` takes `(section << 16) | record`, so "Unable to connect." is
`0x04590003`. That does appear - six times, all as data, in two tables. The
one at `0x14100a0` maps client error codes to message ids, and
`FUN_00556760(errorName)` is the strcmp lookup over it.

So the dialog has **five** branches, not one: `ERR_CLIENT_CANTCONNECT`,
`ERR_CLIENT_SVRDISCONNECT`, `ERR_CLIENT_SVRADDR`, `ERR_CLIENT_SVRFORMAT` and
`ERR_CLIENT_TIMEOUT` all render it, and only `ERR_CLIENT_SENDFAIL` gets its
own. Reading the dialog identifies nothing; breaking on `FUN_00556760` and
printing its argument identifies everything. See
`corpus/pes2013/reference/dialog-errors.txt` and
a local client-run script.

The route there is worth repeating on the next title, because none of the
static steps reached it alone: find the string in the live process, put a
**hardware read watchpoint** on it, and catch whoever reads it. gdb cannot
unwind this image - no symbols, no frame pointers, and the ebp chain is empty
because the CRT routines that touch the string keep esp-based frames - so take
the caller from `[esp]` at a **function entry**, where it is the return address
by definition. That gave `FUN_0077d620` and with it the id format, which gave
the table, which gave the five branches.
