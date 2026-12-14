#!/usr/bin/env python3
"""List every function entry of a dumped 64-bit PE from its .pdata table.

An x64 image carries a RUNTIME_FUNCTION table (data directory 3) with one
12-byte record per non-leaf function: begin RVA, end RVA, unwind RVA. Unlike
the call-target scan of `seed-functions.py`, which is loose and 32-bit, this is
the compiler's own list of function starts and ends, so the seeds are exact.
It misses leaf functions that need no unwind info, which a `call rel32` scan
would find; `--calls` adds those targets that fall in a covered code range.

Usage: seed-pdata.py <dump> [--calls] > seeds.txt
The `#` comments on the output give the code extent for SEED_TEXT_LO/HI.
"""
import re
import struct
import sys


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    if len(args) != 1:
        raise SystemExit(__doc__.strip().splitlines()[-1])
    data = open(args[0], "rb").read()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    opt = pe + 24
    if struct.unpack_from("<H", data, opt)[0] != 0x20B:
        raise SystemExit("not PE32+; use seed-functions.py")
    base = struct.unpack_from("<Q", data, opt + 24)[0]
    rva, size = struct.unpack_from("<II", data, opt + 112 + 3 * 8)
    starts = set()
    lo, hi = None, 0
    for i in range(size // 12):
        b, e, _ = struct.unpack_from("<III", data, rva + i * 12)
        if b == 0:
            continue
        starts.add(base + b)
        lo = b if lo is None else min(lo, b)
        hi = max(hi, e)
    if "--calls" in sys.argv:
        # Dump is flat: file offset == RVA.
        for m in re.finditer(rb"\xe8(....)", data[lo:hi], re.DOTALL):
            site = lo + m.start()
            t = site + 5 + struct.unpack("<i", m.group(1))[0]
            if lo <= t < hi:
                starts.add(base + t)
    print(f"# function entry seeds from .pdata of {args[0]}")
    print(f"# code extent {base + lo:#x}-{base + hi:#x}; see tools/ghidra/README.md")
    for s in sorted(starts):
        print(f"{s:#x}")


if __name__ == "__main__":
    main()
