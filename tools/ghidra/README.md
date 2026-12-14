# Reading a PES client with Ghidra, headless

The commands. For the method behind them - what to look for, in what order, and
which conclusions turned out to be wrong - see
`docs/reverse-engineering-method.md`.

The client is the only authority on its own protocol. Recorded traffic
is evidence of what a client *tolerates*, never of
what it *reads*. This is the pipeline that reads the client instead.

## Why it is not just "run Ghidra"

`pes2013.exe` on disk is packed: `.text` entropy 8.00, `.rdata` 5.91. Nothing
static can be read off the file, so everything here starts from a dump of the
*running* process.

Two things then get in the way, and both are solved:

1. **Taking the dump.** With Yama `ptrace_scope` at 1, so
   `/proc/<pid>/mem` is readable only by an ancestor of the target. A client
   launched from a shell that has since exited is nobody's descendant.
   a dumper must launch the game itself and read the
   `pes2013.exe` process that appears beneath it.
2. **Analysing it.** Run `tools/pe32-unmap.py` on the dump first. A dump holds
   each section at its virtual address while the headers still describe file
   offsets, so a PE loader reads the wrong bytes, and the usual fallback is to
   load the dump as a flat blob - which throws away the section table. That one
   omission is what costs the hour: with nothing to say which bytes are code,
   Ghidra either disassembles all 24 MB including the 8.7 MB that is data, or,
   told not to analyse, builds function bodies from seeds that swallow megabytes
   and cannot say which function called what. Pointing each section's file offset
   at its virtual offset makes the dump self-consistent, and the PE loader takes
   it from there with the real section table.

   The seeded path is the fallback for a dump whose headers are gone:
   `seed-functions.py` recovers ~102k entries from direct call targets and
   `.text` pointers held in data, and `SeedAndDecompile.java` creates them with
   `-noanalysis`. **Its function bounds are guesses** - the largest spans 14 MB -
   so they are fine for decompiling a known address and useless for
   attributing a table to a caller.

Ghidra 12 wants JDK 21 and the host has 25, so the JDK comes from
`eclipse-temurin:21-jdk` in Docker and Ghidra is bind-mounted from
`$GHIDRA_HOME` (default `~/ghidra_12.1.3_PUBLIC`).

## The pipeline

    a local client-run script <dump> <launcher>          # once per client build
    tools/pe32-unmap.py <dump> image.exe                    # make it a real PE
    analyzeHeadless <proj> p13 -import image.exe            # once, full analysis
    tools/ghidra/decompile.sh <proj> p13 image.exe out.c 0x...   # per question

The project is the expensive artifact and it is reusable: once imported, any
address is one `decompile.sh` away.

## Finding what to decompile

Field names are `.rdata` literals pushed as `push imm32` right before the
accessor call that uses them. Scanning the dump for that pattern gives ~7.8k
literals across ~8.2k sites, and the call target immediately after each push is
the accessor. A dozen targets cover the bulk, which is what makes a systematic
sweep bounded rather than open-ended.

That is the anchor for a full extraction: for each accessor, take its callers,
decompile them, and read the key and type straight out of the decompiled C.
Constant propagation comes free from the decompiler, which is the whole reason
to use it over the string-pool scans in `tools/pes2013-*.py` - those attribute
by proximity, which is why 38 of 75 commands come out sharing one `reads:` set.

## What is already decompiled

The functions read so far were kept as decompiler output, each with the address
it came from in a comment. They are the accessors and the transport, not yet
the per-command handlers. That output is Konami's code as a decompiler renders
it, so it is not part of the published source: the docs and code comments name
the files (for example `frame.c`) as the place a fact was read, and the
published tree carries the facts themselves (constants, layouts, field names).

## Naming the command a table belongs to

Static reading gives the field tables. Which command each one serves took three
wrong answers to get right, and the wrong answers are worth keeping because each
looked convincing.

There is no lookup: no (command, handler) pair anywhere in the client's data, and
no handler address is ever pushed beside a command literal. That much is true.
The conclusion drawn from it - that the binding is made at run time and is not
in the binary - was **wrong**. A stack read at a live codec hit shows an
ordinary chain of direct calls, shared by every table in the gate sequence:

    0x130e303 -> 0x57c063 -> 0x55cd05 -> 0x57ca21 -> 0x73422a -> 0x47dd35

Static code that a cross-reference scan should have found. Two things hid it: a
scan that covered `push imm32` and `mov r32,imm32` and missed `lea` and
register-computed targets, and seeded function bounds that split real functions
and produced a function with no references anywhere, which is impossible and
should have been read as "the boundary is wrong" rather than "nothing calls it".

Both are fixed by unmapping the dump and letting the PE loader give real
bounds. Use `tools/xref-pe32.py` for the references rather than a fresh scan. On a dump it maps
addresses as the image base plus the file offset, which is how this project's
Ghidra import loads the same file; it says on stderr which layout it chose.

What is readable is the moment the codec runs. `tools/pes2013-trace-codec.py` is
a gdb script that breaks on both codecs and logs the descriptor array together
with the reply text, which carries `msg="CMD_X"`. Every reply the client parses
names its own table. a local client-run script drives a session under it.

gdb has to be an ancestor of the client, same `ptrace_scope` rule as the dumper,
so the runner launches the game and then becomes gdb. The pad daemon has to be
serving before the game starts, because a game binds the pads it can see at
startup and never looks again.
