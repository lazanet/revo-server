# Reading PES 2017's whole command vocabulary at once

Finding one field at a time from a client that crashes costs about four minutes
a field, and a wrong field type does not fail politely: it faults in msgpack
reading a type byte through a null pointer, or in the C runtime on
`strtol(NULL)`. Four of this project's PES 2017 bugs were exactly that, found
one client run at a time.

They did not have to be. **The codecs in this binary are generated** - the
classes live in a namespace called `commandautomake` - so every command leaves
the same three artefacts, and all of them can be read statically.

## The vocabulary blocks

Each command has a run of strings in `.text1` laid out the same way:

    CMD_NAME, <defaults>, msgid, rqid, svrtype, client, <request fields>,
    <markers>, msgid, rqid, result, <reply fields>, <nested record fields>

The second `msgid` divides them: before it is what the client sends, after it is
what it reads back. `NotImplement` is the codec's placeholder for a value it has
no name for. `tools/pes2017-command-schema.py` walks these and prints **302
commands** with their field names.

## The types

Names are not enough - `manner` is a name this server already sent, as a number,
and the client unpacks it as a document. The type is in the decoder, and the
decoders are uniform: each field is a comparison of the key against a known
routine, then one helper call per type.

| Helper | What the client does | What the server must send |
|---|---|---|
| `0x2bf0f8f` | takes the string and calls `strtol` | text |
| `0x40032b2` | unpacks the value's bytes as its own document | a record or list |
| anything else | reads the value as it arrives | a plain scalar |

Both were identified from fields this project had already established the hard
way, which is what makes the classification trustworthy rather than a guess:
`max_division` is known text and `player_data` and `manner` are known documents,
and the scan recovers all three without being told.

That gives **219 typed fields** across the image, including every one that has
cost a client run so far.

## Reading the types per decoder, which is the trustworthy way

The scan above has a limited window: it looks for a key push followed by a type
helper within a fixed number of bytes, and a helper further away than that is
missed. A field it misses is indistinguishable from a field with no conversion
at all, which makes "unannotated" mean "unknown" rather than "plain scalar".
That is not a theoretical gap. `CMD_SET_CURRENTPLAYER` has two converting
fields, `useable_team_id` and `key`, and the windowed scan found neither.

`tools/pes2017-decoder-types.py` does it the other way round: for each
generated `Cmd<Name>Result` it walks MSVC RTTI to the class's vtables,
disassembles every code slot, and classifies every key compared inside those
functions. Slower, and the answer means what it says. It reproduces every type
this project established the hard way - `max_division` and `proto_opt` text,
`manner` and `player_data` documents, `useable_team_id` and `key` text - without
being told any of them.

**281 classes and 4001 converted fields**, in
`corpus/pes2017/reference/decoder-types.txt`. Three commands convert nothing at
all.

Use that file when a field's type matters. Use the schema above for names and
for which fields exist.

## Auditing what this server actually sends

`tools/pes2017-audit-replies.py` takes that schema and a decoded capture and
reports, per command, any field sent in a shape the client does not read, any
field the client reads that is absent, and any field sent that it has no name
for. Run against a session this server had already driven to the online menu it
found, with the game not running:

- `CMD_GET_STORE_TRANSACTION_STATE` sends `state` as a number and the client
  reads it as text. A crash that had not happened yet.
- `CMD_SET_CURRENTPLAYER` is missing about thirty fields, and they are the
  matchmaking configuration: `green_ping`, `yellow_ping`, `red_ping`,
  `green_delay`, `delay_frame_2players`, `delay_frame_4players`,
  `max_input_delay_frames`, `p2ptimeout`, `useable_team_id`, `useable_team_size`,
  `key`, `key_size`.

Neither needed the game to be running, and the second is the surface the online
mode sits on.

## What this does not give

The field **values**. A schema says `max_division` is text, not that it should
read `D12`. It says `key` and `key_size` exist, not what key. Those still come
from a capture of a recorded session, from the code that consumes the value, or from
a deployment's own choice, and the distinction between the three is what the
comments in this project are for.

## Does this port to the other titles?

Checked against the binaries actually read rather than assumed.

**PES 2021 - same codec family, and now extracted.** Its executable carries the
same `Cmd<Name>Result` classes, but not PES 2017's string layout: the whole
image holds two vocabulary-shaped blocks rather than three hundred, so reading
runs of strings finds nothing. The route that works is the one the classes
offer, and `tools/pes2021-command-schema.py` takes it: RTTI to each class's
vtable, `.pdata` for the function's real bounds, and `objdump` for the
`lea r64,[rip+disp32]` operands the x64 build uses where PES 2017 pushes an
immediate.

**399 commands, 3209 request fields and 5488 reply fields**, in
`corpus/pes2021/reference/command-schema.txt`.

Three things that tool had to get right, each of which is a way to be silently
wrong rather than obviously wrong:

- **Function bounds come from `.pdata`, and fragments merge only when the unwind
  info sets `UNW_FLAG_CHAININFO`.** Merging on adjacency instead fuses a
  command's encoder onto its decoder and reports one field list for both halves.
  Not merging at all finds one field of thirty for `CMD_SET_CURRENTPLAYER`.
- **The `lea` operands must come from a real disassembly.** Searching the bytes
  for the encoding matches inside other instructions and invents references.
- **The linker folds identical codecs**, so a function reached from many classes
  is one command's codec shared with others whose field lists are identical.

Verified against the live captures rather than asserted: the quickmatch session
accounts for **35 of 35** fields with **15 of 15** types agreeing with the wire,
and the online-menu session for **258 of 267** fields with **134 of 152** types
agreeing. The reply types are a documented heuristic at 88%, not a fact, and the
tool prints that number rather than claiming correctness.

It also disagrees with PES 2017 in a way worth keeping: `max_division` and three
of its neighbours are `std::string` members in PES 2021's own result class, yet
the live capture shows a server sending them as integers and the client
accepting them. **A member's type is not the wire type**, and this project's
position - that PES 2021 wants numbers there and PES 2017 wants text - rests on
traffic, which outranks a member declaration.

**PES 2013 - the code is packed, which is the whole story.** An earlier version
of this note said this title had "no generated codecs" and concluded that names
were extractable and types were not. That was the wrong conclusion drawn from
the right observation. Of course it has a codec; every client does. What it does
not have is a *readable* one:

    .text entropy 8.00        the maximum; encrypted or compressed
    entry point 0x13f7de0     outside .text, in a stub

Nothing in the file's code section is readable, so every technique that worked
on PES 2017 finds nothing - not because the structure is absent but because
there is no code in the file to look at. The `.rdata` strings survive, which is
why the command names and the command/error table can still be read
(`tools/pes2013-command-errors.py`, **227 commands and 572 error tokens** in
`corpus/pes2013/reference/command-errors.txt`), and why field names have no
cross-references at all: the code that would reference them does not exist until
the stub has run.

**The unpacked code exists in exactly one place: the process.**
`tools/dump-packed-image.py` reads it back out of `/proc/<pid>/mem` while the
game runs, at the addresses the game itself uses, so an address read out of the
dump is an address a breakpoint can be set at. Validated against a running PES
2017, which comes back with its `MZ` header at `0x400000` as it should.

That turns PES 2013 from "names only" into the same problem PES 2017 already
is, one step later: dump, then read the decoders out of the dump.

That last one is immediately useful. This server has exactly one refusal,
`ERR_REFUSED`, for every command and every reason. The token itself is real -
PES 2013 names it, for four commands - but the client has a specific vocabulary
per command and this server never uses it. PES 2017 showed what a refusal the
client did not expect costs: `CMD_SET_GP_ACHIEVEMENT` answered `ERR_REFUSED`
produced `CODE:KJHD145` and stopped the session.

**PES5, PES6, WE9, MGO2 - not this technique at all.** That generation's wire
format is fixed-offset binary with no field names in it, so there is no
vocabulary to extract; the equivalent artefact is a struct layout, which is a
different job. None of those binaries were read either.

## Is the protocol incremental across the titles?

A reasonable assumption, and the vocabularies say otherwise. Counting the
command names in each client:

| | commands |
|---|---|
| PES 2013 | 368 |
| PES 2017 | 302 |
| in both | **93** |
| PES 2013 only | 275 |
| PES 2017 only | 209 |

Not a superset in either direction. What it is, is **a shared core with two large
divergent halves**. The core is the part a server has to get right first:
`CMD_GET_SVRLIST`, `CMD_GET_URLLIST`, `CMD_LOGIN`, `CMD_GET_PLAYERLIST`,
`CMD_SET_CURRENTPLAYER`, `CMD_GET_SERVER_ENV`, `CMD_GET_QUICKMATCHOPTION` and
`CMD_GET_MATCHID` are all in both. The divergence starts where the features do,
and it starts early: `CMD_START_MATCHING` and `CMD_JOIN_ONLINE_MODE` are PES
2017's, while PES 2013 enters a match through `CMD_START_QUICKMATCH`.

**A shared name is not a shared reply.** This is the part that makes an
incremental implementation misleading rather than merely incomplete. Both titles
send `CMD_GET_SERVER_ENV` and `CMD_GET_PLAYERLIST`, and in both cases the reply
differs by field:

| Field | PES 2013 / PES 2021 | PES 2017 |
|---|---|---|
| `max_division` | a number (observed from a live 2021 server) | text, converted with `strtol` |
| `player_data` | a list of records (observed from the PES 2013 reference) | one record |
| `manner` | a number | a document, unpacked |

So the work is incremental in the sense that the session path is built once and
serves every title, and not incremental in the sense that a command answered for
one title is answered for all of them. What carries over is the sequence; what
does not is the shape of each reply, and that is exactly what the schema
extraction is for.

## Two traps in these files, both found the expensive way

**`decoder-types.txt` merges the request encoder with the reply decoder.** Each
`Cmd<Name>Result` entry lists every converted field the class touches, and the
class touches the fields it *sends* as well as the ones it *reads*. That is why
`rqid`, `svrtype`, `client` and `pid` appear as text in nearly every entry while
a recorded session demonstrably answers `rqid` as a number, and why
`CmdGetMatchidResult` lists `score`, `goal_player_list` and `injury_data`, none
of which come back from that command. The file is still the authority on *which
type* a field converts with; it is not an authority on *which fields a reply
contains*.

The reliable rule: a field belongs in a reply only if the schema's `reads:` line
names it, and its type is what `decoder-types.txt` says. Intersect the two.

**`record` in the schema means "nested document" and nothing finer.** One helper
in the binary unpacks a value's bytes as their own document, so a list of
records and a single record are one label. `svrlist` settles it: verified byte
for byte against a recorded session as a list, and typed `record` here
all the same. Reading `record` as "a single record" would break every list this
protocol has.

Where the two generations' `reads:` lists agree, **PES 2021's schema is the
better source**: it types every field, while the PES 2017 one annotates only
sporadically and missed all six `CMD_GET_QUICKMATCHOPTION` filters.

**A third trap: `decoder-types.txt`'s scan window can overshoot into the next
class.** `pes2017-decoder-types.py` disassembles a fixed 0x3000 bytes from each
decoder's start rather than finding where the function actually ends, so a
short decoder's window runs into whatever comes right after it in the binary.
`CmdGetGameresultsResult`'s entry lists `squad_list` and `coach_id`, which read
like a MyClub field bleeding into a match-results reply - and it is exactly
that: its decoder (`0x3f77194`) really ends at `0x3f7a00f`, 0x185 bytes inside
the window, which is where `CmdGetMyclubSquadlistResult`'s own decoder starts.
Ghidra decompiling the real function boundary settled it (`0x3f77194` to
`0x3f7a00f`, `game-results-decoder.c`):
the last key `CmdGetGameresultsResult` actually compares is `gameend_reason`.
The rule this adds to the one above: a field from this file that looks
thematically unrelated to the command it is filed under is worth checking
against the real function, not just against `reads:`.

## PES 2013, from the dump

`tools/pes2013-command-schema.py` does for PES 2013 what the two tools above do
for the other titles, and it runs in under a second. It needs the memory dump,
because the file on disk is packed and has no code to cross-reference.

The method follows the binary's shape rather than a class hierarchy, because
this generation has no generated codec classes to walk. Every command name is a
string in `.rdata`; the codec that handles it references that string; and the
same function references its field names, each followed by a call to one of two
setters - `0x589740` for text and `0x589780` for a number. So: find the
reference, walk out to the enclosing function, and collect the other `.rdata`
identifiers it references.

**177 commands and 752 fields**, 497 of them typed and 126 split by direction,
in `corpus/pes2013/reference/command-schema-from-dump.txt`.

The direction and the type both come from which helper the name is handed to,
and every one of those helpers was read from its own decompiled body rather
than inferred from the fields that reach it. `0x589740`, `0x589760` and
`0x589780` are thin wrappers that write into `[this+0x6c]`, the message being
built, so the client *sends* those. `0x00ce5140` and nine siblings all wrap one
lookup, `FUN_00ce4e30(*(this+8), name)`, which finds a name in a received
document; each sibling then parses the value differently, and that is the type:
two string readers, six integer readers of different widths and signs, and a
float. `0x00ce5bc0` walks a descriptor table and dispatches on a type code, and
its switch is the whole code map - 0 through 7 numeric, 8 and 9 text.

Three things the tool has to get right, each a way to be quietly wrong:

- **A field belongs to the nearest command reference in its function.** Several
  commands are built in one function, and attributing the union to all of them
  gave `CMD_SET_CURRENTPLAYER` fields belonging to its neighbours.
- **Both encodings have to be read.** `push imm32` is the obvious one; the
  `mov r/m32, imm32` that fills a descriptor array on the stack is the other,
  and its displacement size has to be decoded rather than assumed or the
  immediate is read from the wrong offset and invents references.
- **Function bounds come from the `int3` padding**, checked as a run of three,
  and a function larger than 16 KiB is treated as a dispatcher and skipped.

Validated against facts this project had already established the expensive way,
which is what makes it trustworthy rather than plausible: it recovers all seven
`CMD_AUTH_GAMEID` fields with `gameid_url_num` numeric and the rest text, found
earlier by disassembling `0x6331a2` by hand; and it recovers
`CMD_SET_CURRENTPLAYER`'s `lang`, `pcspec`, `region`, `name` and `bias`, with
`bias` numeric, which is exactly what a retail client was observed sending.

A decoder names no command, so it is attributed through the call graph: if
everything that calls it, directly or one step further out, is about exactly one
command, its fields belong to that command. Anything more ambiguous is left out,
because a field attached to the wrong command is worse than a missing one.

### What it does not give

**The reply half is still much thinner than the request half** - 33 commands
with `reads` against 93 with `sends`. Two reasons, both known:

- A reply parsed through a descriptor table built on the stack gets a side but
  no type, because the publish table carries no type code; the writer it is
  handed to implies it. `MSG_REQAUTH` is the clearest case: all ten of its
  fields come back, with the spellings a retail client was observed sending, and
  none of them typed.
- A decoder whose callers are about more than one command is dropped rather than
  guessed at.

**Which commands are missing entirely.** 177 of the 368 names in the image have
fields here. The rest are either handled in functions over 16 KiB, which the
tool treats as dispatchers, or reached only through a vtable, where a static
scan has nothing to follow. Ghidra is the right tool for that remainder,
because it has real function bounds and a reference graph; this scan is the
cheap 80%.
