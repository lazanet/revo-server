# Contributor guide

RevoServer is an open-source Rust reimplementation of Konami's PES online lobby
servers, aiming at every PES version that had online support, in one fast and
lean server. Read `STATUS.md` for the current state, `docs/titles.md` for each
title, and `docs/reverse-engineering-method.md` before working on a client's
protocol. `docs/setup.md` covers building and running.

## Licensing

Never copy code, comments, identifiers or file structure from other projects,
whatever their license.

Facts are not copyrightable, expression is. Protocol constants, header layouts,
command ids, ports and field offsets are facts about a Konami binary. A
particular handler implementation is expression. So:

- Read other projects, if at all, only for facts about the protocol; write
  everything from scratch.
- Prefer observing a client's bytes over reading anyone's source.
- Do not name other projects, sites or their files in this tree. Name the fact
  and its grade.

## Method: read the client, do not guess

When a client rejects what the server sends:

1. Read the logs: what the client sent and what the server answered, as bytes.
2. Find the code in the client. Error codes shown by the client are literals at
   the failure site. `tools/xref-pe32.py`, `tools/xref-pe64.py` and
   `tools/rtti-pe32.py` read a PE statically; `tools/ghidra/` is a headless
   decompilation pipeline (see its README).
3. Read what the parser expects, from the parser. If the code will not say,
   attach a debugger and read the value out of the running client.
4. Implement what it expects.
5. Verify once against the real client and read its own verdict (the exact
   error code or screen), not the server log.

Do not spend a client run on a hypothesis. Before a run, say what each outcome
would prove; a run that cannot come out differently is not a measurement. A
conclusion from a build you did not verify is worthless.

## Grading facts

Say in the comment or doc whether a fact is:

- OBSERVED: from a real capture or a retail client run;
- READ: from the client's binary or data files;
- INFERRED: concluded from the above with no direct check;
- CHOSEN: a value this project picked because nothing establishes the original.

Recorded traffic shows what a client tolerates, not what it reads.
Where the client has been read, the client wins.

## The seam rule

Work that is skipped leaves a named extension point with a stated, correct
default and a comment on what would have to be true to fill it in. Grep for
"seam" for examples. This is how "not yet implemented" coexists with "does not
hang a real client".

## Silence

A client that gets no reply neither errors nor logs; it hangs. Guard tests
exist for this: render every message through every profile
(`pes-era-fixedbinary/tests/silence.rs`) and start the real binary to check its
bound ports (`pes-server/tests/startup.rs`). Add a test that watches for
silence rather than reasoning that the code looks right.

## Tests and checks

- `cargo test --workspace` must pass. Judge it by its exit status.
- `tools/ci-local.sh` runs format, clippy, build and tests in the build
  container (see `tools/dnshook/Dockerfile`) and must exit 0 before a push.
- Wire captures are not tracked. Tests that read one skip with a message when
  it is absent. `corpus/<title>/reference/` holds what was read out of each
  client; each file's header says what it is evidence of.
- `*/tests/corpus.rs` replay captured traffic byte for byte when a capture is
  present.

## Style

- Plain declarative English. Answer what was asked; no preamble or filler.
- Comments explain why, never what. No comments about the current task or the
  issue that motivated a change; that belongs in the commit message.
- Single hyphens only, no em dashes. UI messages are capitalized.
- Update `STATUS.md`, `docs/coverage.md` and `docs/titles.md` in the same
  change as the behavior they describe, and `README.md` when what works or how
  it is configured changes.

## Layout

- `crates/` - the workspace: `pes-proto` (wire formats and codecs),
  `pes-world` (pure domain model, no I/O), `pes-runtime`,
  `pes-era-fixedbinary` (PES4 to PES6, WE9, WE2007), `pes-era-keyvalue`
  (PES 2008 and later), `pes-server` (the binary), `pes-relay`, `pes-stun`,
  `pes-turn`, `pes-service-gate`, `pes-storage*`, `pes-identity`, `pes-proxy`
  (recording proxy and probes), `pes-bench`.
- `corpus/` - evidence read out of each client.
- `docs/` - setup, admin, networking and per-title protocol write-ups.
- `tools/` - `dnshook` and `dnsshim` (client name redirection), `ghidra`,
  static PE readers, per-title extractors and `capture`.
- `deploy/` - container, reverse proxy and service examples.
- `fuzz/` - cargo-fuzz targets for the parsers.
