#!/usr/bin/env python3
"""List every function entry in a dumped PES image, for Ghidra to seed from.

A memory dump imported as a raw binary has no function table. Ghidra's default
analysis therefore scans every byte, including the 8.7 MB of `.rdata` and
`.data` in this image that is not code, which is where the hour goes and where
every "Unable to read bytes" warning comes from.

The dump keeps the PE headers, so the real `.text` extent is known, and two
things point at function entries with no analysis at all:

  * the target of every direct `call rel32`, which is a function by definition
  * every pointer into `.text` stored in `.rdata`, which is a vtable slot or a
    jump table entry

Seeding those into Ghidra and skipping auto-analysis gets the same
decompilation for the parts that matter, in minutes. The list is deliberately
loose - a bad seed fails to disassemble and is skipped - because a missed
function is a hole in the answer and a wrong one costs nothing.

Usage: seed-functions.py <dump> [base] > seeds.txt
"""
import re
import struct
import sys


def sections(data):
    """`(name, virtual address, size)` for each PE section in the dump."""
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    table = pe + 24 + struct.unpack_from("<H", data, pe + 20)[0]
    out = []
    for i in range(struct.unpack_from("<H", data, pe + 6)[0]):
        entry = table + i * 40
        name = data[entry : entry + 8].rstrip(b"\0").decode("ascii", "replace")
        size, va, raw_size, _raw = struct.unpack_from("<IIII", data, entry + 8)
        out.append((name, va, max(size, raw_size)))
    return out


def main():
    if len(sys.argv) not in (2, 3):
        raise SystemExit(__doc__.strip().splitlines()[-1])
    base = int(sys.argv[2], 0) if len(sys.argv) == 3 else 0x400000
    data = open(sys.argv[1], "rb").read()

    secs = sections(data)
    named = next((s for s in secs if s[0] == ".text"), None)
    if named is not None:
        text = named
    else:
        # A packer can overwrite a section's name while leaving the table's
        # addresses and order intact (observed on a PES6 dump, 2026-09-30:
        # nine sections, all with garbage names, but the entry point still
        # falls inside the first one). The section containing the PE
        # entry point is `.text` by construction, named or not.
        pe = struct.unpack_from("<I", data, 0x3C)[0]
        opt = pe + 24
        entry_rva = struct.unpack_from("<I", data, opt + 16)[0]
        text = next(s for s in secs if s[1] <= entry_rva < s[1] + s[2])
    lo, hi = base + text[1], base + text[1] + text[2]

    seeds = set()
    # Direct calls. The dump is loaded flat, so a file offset is a virtual
    # address minus the base and the relative target needs no fixups.
    for m in re.finditer(rb"\xe8(....)", data, re.DOTALL):
        site = base + m.start()
        if not lo <= site < hi:
            continue
        target = (site + 5 + struct.unpack("<i", m.group(1))[0]) & 0xFFFFFFFF
        if lo <= target < hi:
            seeds.add(target)

    # Pointers into `.text` held in read-only data: vtables and jump tables.
    for name, va, size in sections(data):
        if name == ".text":
            continue
        start = va
        for off in range(start, start + size - 4, 4):
            if off + 4 > len(data):
                break
            value = struct.unpack_from("<I", data, off)[0]
            if lo <= value < hi:
                seeds.add(value)

    print(f"# function entry seeds for {sys.argv[1]}")
    print(f"# .text {lo:#x}-{hi:#x}; see tools/ghidra/README.md")
    for seed in sorted(seeds):
        print(f"{seed:#x}")


if __name__ == "__main__":
    main()
