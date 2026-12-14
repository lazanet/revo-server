#!/usr/bin/env python3
"""Print the .pdata function (begin, end) containing each given address.

Usage: pdata-func.py <dump> <hex VA>...
A cross-reference reports the instruction that uses a value; the function that
owns it is what to decompile, and Ghidra without analysis may not have made it.
"""
import bisect
import struct
import sys

data = open(sys.argv[1], "rb").read()
pe = struct.unpack_from("<I", data, 0x3C)[0]
opt = pe + 24
base = struct.unpack_from("<Q", data, opt + 24)[0]
rva, size = struct.unpack_from("<II", data, opt + 112 + 24)
fs = sorted(struct.unpack_from("<II", data, rva + i * 12) for i in range(size // 12))
starts = [f[0] for f in fs]
for a in sys.argv[2:]:
    r = int(a, 16) - base
    i = bisect.bisect_right(starts, r) - 1
    b, e = fs[i]
    print(f"{a} in {base + b:#x}-{base + e:#x}" if b <= r < e else f"{a} not in a pdata function (nearest {base + b:#x}-{base + e:#x})")
