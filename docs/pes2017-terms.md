# PES 2017 terms document

PES 2017 passes the Terms of Use screen, login, rooms, quick match and Team
Play against this server (`docs/titles.md`). This file keeps what was read from
the client about the terms fetch. The debugging narrative that led here is
gone; the facts below were observed or read from `PES2017.exe`.

## What the client fetches

After the gate phase the client fetches `EULA_PES` from the URL list it was
given. A caller that names itself `WinningEleven/` gets plain text terminated
by one NUL byte from `crates/pes-service-gate/src/assets.rs`; other callers get
HTML. The `require_terms` setting (`crates/pes-server/src/config.rs`) controls
the version advertised for each terms document.

## Codec findings

- **The body is read as a C string.** An ESYS container begins with a NUL
  byte, so the client reads it as empty, and an empty body raises `CODE:ICWP154`
  at the fetch task. The document must be non-empty plain text with a trailing
  NUL, no interior NUL, under 64 KiB.
- **The ESYS format is real but is not what this endpoint serves.** Layout: two
  version bytes, a flag byte whose bit 0 selects zlib and bit 1 an XOR
  descrambler, the literal `WESYS`, compressed size at `0x08`, decompressed
  size at `0x0c`, payload at `+0x10`. The client's reader is at `0x38506a4`
  (magic and minimum length), `0x3850754` (zlib flag), `0x3850744` (XOR flag,
  descrambler at `0x3844afe` seeded with `0x3ade68b1`, `0x297c9cb4`,
  `0x25822e49`) and `0x3850734` (payload). Only `0x3844958` and `0x4100ddc` call
  those accessors, and neither is in the HTTP transaction's code.
- **Error numbers are literals at the failure site.** The fetch task has four
  failure sites pushing `0x76` (118, no transaction), `0x81` (129, allocation
  null), `0x9a` (154, transfer succeeded and the body equals `""`) and `0xa1`
  (161, the poll returned `-1`). The `ICWP154` code is the `0x9a` site, so a
  code's number can be searched for as a `push` immediate.
- **The agreement screen needs at least twelve wrapped lines.** The screen
  `MenuAgreement@onlinelogin` fills twelve rows (literal `0xc` at `0x3457305`)
  from a vector of 28-byte wrapped lines (produced at `0x33d746f` by
  `FontStrAnalyze@menucomponent`) and the first draw at `0x3456e9a` does not
  check the vector holds twelve entries. A short notice reads past the end of
  the vector and writes a std::string of whatever length it finds there, which
  was bytes of the served document (`0x72700000` bytes requested, allocation
  fails, null write at `0x02bed24d`).
- **Newlines do not make lines.** The analyser takes the document as one C
  string (`0x33d9d09`) and wraps on width alone, with no comparison against
  `\n`. The server pads a short document with spaces up to a minimum byte
  count (`MIN_DOCUMENT_BYTES`), which carry width and show as nothing.
- **The left stick accepts the terms**, not the d-pad.

## What follows acceptance

The client POSTs `/auth/steam` (form-encoded `msgid`, `rqid`, `urltype`,
`ticket`, `steamid`, `package_type`). The reply is JSON with three fields and
no more, `{"msgid":"CMD_AUTH_STEAM","rqid":0,"result":"NOERR"}`: `NclHttpThread`
splits at `\r\n\r\n` after checking status `0xc8`, and `NclHttpCodec` with
selector zero NUL-terminates the body and hands it to a JSON parser. The only
error the binary names for the command is `ERR_INVALID_TICKET`. A failed
comparison of `result` with `NOERR` at `0x35b21e9` raises `CODE:QIMJ685_200`
(`push 0x2ad` at `0x34555b9`; the `_200` is the HTTP status). Login is in
`docs/pes2017-login.md`.

## Telling the generations apart

The game's `/auth/steam` request carries no `User-Agent`, `Host` or `Accept`
and spells the path with a double slash over HTTP/1.0, so the reply shape
cannot be chosen from the request. The URL list carries it instead: each title
gets its own path prefix (PES 2017 under `/pes2017`), and
`AssetService::route` strips the prefix before dispatching. PES 2017 shares the
2021 generation's framing, gate, ports and command vocabulary and differs in how
it reads an HTTP body; `crates/pes-era-keyvalue/tests/generation_titles.rs`
asserts the two stay identical everywhere else. A PES 2017 served the older
record forms reports `CODE:IDGG2`, several screens later.
