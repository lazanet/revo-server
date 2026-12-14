#!/usr/bin/env python3
"""Search a PES 2013 text archive for a string the client puts on screen.

Turns "the client says X" into "X exists, and here is what sits around it",
which is the first step in attributing a dialog to a subsystem. It is not a
full extractor: the archives nest further and this stops at the flat string
region, which is the part worth reading.

    pes-text.py <img/dt05_e.img> "Unable to connect."
    pes-text.py <img/dt05_e.img> "Unable to connect." --context 40

**Format facts, all OBSERVED by probing the retail files**, with the AFS and
ADX identifications confirmed against the sibling `pes-editing-studio`
project's own format notes (its code was not used):

- `img/dt*.img` are AFS: `"AFS\\0"`, a u32 entry count, then (offset, size)
  u32 pairs. AFS carries no filenames, so entries are addressed by index.
- `dt00_*`, `dt01`, `dt02`, `dt11` hold entries beginning `80 00` - CRI ADX
  audio, which is why searching them for UI text finds nothing. `dt00_e` is
  English *commentary*, not English text. Getting this wrong costs a long
  detour.
- `dt05_<lang>.img` are the localised text archives, 74 entries each, one file
  per language: `_e` is English.
- Each `dt05` entry is a zlib envelope whose **stream starts at +0x10**. The
  `+0x20` start used by the PES6-era `.str` envelope does not inflate here, and
  forcing it reports the archive as empty rather than failing loudly.

Inside an entry:

    +0x00  u32  header size (0x3c)
    +0x10  ..   section table, 12 bytes each: (nameOffset, offset, size).
                Names are 8 bytes, NUL padded: `Nm2W`, `Fd3W`, `Xbl4W`, `Cmt1T`.

Each section is its own little table:

    +0x00  u32  record count
    +0x04  u32  **section id** - a number, not an offset, and not a base for
                the record ids below. Sections are numbered across the archive
                (`Nm1T` 500, `Nm2W` 507, `Cmt1T` 700, `Xbl4W` 1113).
    +0x08  ..   records, 12 bytes each: (id, charCount, byteCount, offset),
                where offset is relative to the section. Record ids are sparse
                and do not restart from zero.

So a message is addressed by the pair (section id, record id), which is what to
quote when naming one. "Unable to connect." is (1113, 3) and "An unexpected
problem has occurred while communicating with the PES2013 server." is (507,
210), both OBSERVED on screen from a retail client in the same session.

**Neither number reaches the executable as a constant**, so this does not give
a cross-reference to the code that raises a dialog. Searching for 1113 finds 23
occurrences, all unaligned bytes inside instructions, and the one that
disassembles cleanly is `push $0x459` in a `%-24s(%04d)` logger - source line
1113 of `mrdUPnP_BG_main`, an unrelated coincidence. Attributing a dialog to a
branch needs the running client, not this file.

Several entries carry near-duplicate tables - platform or region variants of
the same text - so a phrase legitimately appears more than once. A section
named `Xbl*` is not an Xbox-only section: a retail PC client raised (1113, 3)
from `Xbl4W` and (507, 210) from `Nm2W` minutes apart, so neither the section
name nor a string's neighbours say anything about which code path shows it.
"""
import argparse
import mmap
import re
import struct
import sys
import zlib

# The stream offsets seen in these files, best first. A list rather than one
# constant because the first archive probed wanted 0x10 and the format notes
# for the older generation say 0x20; trying both costs nothing and silently
# picking wrong looks like an empty archive.
STREAM_STARTS = (0x10, 0x20, 0x0C)


def entries(mm):
    """Every (index, offset, size) in an AFS archive."""
    if mm[:4] != b"AFS\0":
        raise SystemExit("not an AFS archive")
    count = struct.unpack_from("<I", mm, 4)[0]
    for i in range(count):
        offset, size = struct.unpack_from("<II", mm, 8 + 8 * i)
        if size and offset + size <= len(mm):
            yield i, offset, size


def inflate(mm, offset, size):
    """The entry's decompressed bytes, or None if it is not a zlib envelope."""
    for start in STREAM_STARTS:
        try:
            out = zlib.decompressobj().decompress(mm[offset + start : offset + size])
        except zlib.error:
            continue
        if out:
            return out
    return None


def readable(blob, at, before, after):
    """The printable NUL-separated strings around `at`."""
    lo = blob.rfind(b"\x00", 0, max(0, at - before))
    for s in blob[lo + 1 : at + after].split(b"\x00"):
        if 2 <= len(s) < 300 and not re.search(rb"[\x00-\x08\x0e-\x1f]", s):
            yield s.decode("latin1")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("archive")
    ap.add_argument("phrase")
    ap.add_argument("--context", type=int, default=0, help="surrounding strings to print")
    args = ap.parse_args()

    needle = args.phrase.encode("latin1")
    with open(args.archive, "rb") as fh:
        mm = mmap.mmap(fh.fileno(), 0, access=mmap.ACCESS_READ)
        hits = 0
        for i, offset, size in entries(mm):
            blob = inflate(mm, offset, size)
            if not blob:
                continue
            for m in re.finditer(re.escape(needle), blob):
                hits += 1
                print(f"entry {i:3}  offset {m.start():7}  ({len(blob)} bytes decompressed)")
                if args.context:
                    span = args.context * 40
                    for s in readable(blob, m.start(), span, span):
                        mark = ">>" if s == args.phrase.rstrip("\x00") else "  "
                        print(f"   {mark} {s}")
        print(f"-- {hits} hits", file=sys.stderr)


if __name__ == "__main__":
    main()
