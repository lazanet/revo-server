# Capture tooling

For getting a real PES 2021 client running and captured in the first place
(Steam/the compatibility layer setup, DNS redirect, `tcpdump` invocation), see
`docs/pes2021-gate-sequence.md`. This directory is what you feed the
resulting `.pcap` into once you have one.

| File | What it is |
|---|---|
| `unzip-lzma.py` | Extracts zip members compressed with LZMA (method 14), which `unzip` and `zipfile` both refuse |
| `pcap-to-corpus.py` | Lists TCP flows in a pcap (`--list`), or dumps one flow's payload bytes in order, per segment, as JSON |
| `proxy.py`, `parser.py` | **Not this project's code.** A PES6 MITM proxy from 2020, kept as evidence rather than as a dependency |

## What the proxy tells us

It is not used by anything here, and it is Python 2. It is kept because it
records two facts nothing else in this project had:

- **The PES6 gate hostname is `pes6gate-ec.winning-eleven.net`.** The proxy
  redirects it in the hosts file. That is the name the DNS hook in
  `docs/coverage.md` phase J has to intercept.
- **The full PES6 port list is 8190, 8191, 10881, 20200, 20201, 20202, 20203.**
  We knew the last five. 8190 and 8191 are new and are now in
  `pes_proto::ports`.

It also independently confirms the obfuscation key `a6 77 95 7c` and that the
XOR restarts at key index 0 for each packet rather than running across the
stream, which is a correction this project had already made for other reasons.
