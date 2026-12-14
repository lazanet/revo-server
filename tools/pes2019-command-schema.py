#!/usr/bin/env python3
"""Extract every command's request and reply field names from PES 2019.

Same extraction as `tools/pes2018-command-schema.py` (which wraps the PES 2021
one), with one addition that this build needs. PES 2019's vtable slots do not
point at the codec functions; they point at 5-byte `jmp rel32` thunks in the
code section (`e9 xx xx xx xx`), and the real function sits tens of megabytes
away in the merged the executable protection section. The `.pdata` table lists the real function
and not the thunk, so the PES 2021 walk finds no function for 585 of the 796
classes. This wrapper rewrites each vtable slot that holds such a thunk to its
final target before the walk (READ: CmdGetMatchidOption's first slot is
0x141a110d0, `jmp 0x14faa83f0`).

Input is the unmapped dump with section flags widened, exactly as for PES 2018
(`tools/pe32-unmap.py`, then OR 0x60000020 into every section's flags).

Usage: pes2019-command-schema.py <unmapped.exe> [command-substring | --urltypes]
"""
import importlib.util
import os
import struct
import sys

here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("p18", os.path.join(here, "pes2018-command-schema.py"))
p18 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(p18)
p21 = p18.p21

_inner = p21.vtable_functions


def follow(img, q):
    """Final target of a chain of `jmp rel32` thunks starting at absolute q."""
    for _ in range(4):
        off = img.off(q - img.base)
        if off is None or img.data[off] != 0xE9:
            break
        rel = struct.unpack_from("<i", img.data, off + 1)[0]
        q = q + 5 + rel
    return q


def vtable_functions(img, vts):
    if not isinstance(img.data, bytearray):
        img.data = bytearray(img.data)
    for addrs in vts.values():
        for vt in addrs:
            off = img.off(vt)
            if off is None:
                continue
            for slot in range(64):
                at = off + slot * 8
                q = struct.unpack_from("<Q", img.data, at)[0]
                if not img.base <= q < img.base + 0x1000000000:
                    break
                final = follow(img, q)
                if final != q:
                    struct.pack_into("<Q", img.data, at, final)
    return _inner(img, vts)


p21.vtable_functions = vtable_functions


if __name__ == "__main__":
    p18.main()
