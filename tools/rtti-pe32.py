#!/usr/bin/env python3
"""Find a class's vtable in a 32-bit PE from its MSVC RTTI name.

MSVC leaves a type descriptor for every polymorphic class, and the chain from
it to the vtable is fixed: the descriptor's name sits 8 bytes into the
descriptor, a complete object locator points at the descriptor from its
`pTypeDescriptor` field at +0x0c, and the vtable's first entry follows the
slot holding that locator.

Worth having as a tool because it is the one thing that worked on PES 2017
after cross-referencing failed: the strings naming the interesting code have
no absolute references at all, but every polymorphic class names itself.

    rtti-pe32.py <exe> <substring>
"""
import re
import struct
import sys


def sections(data):
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    count = struct.unpack_from("<H", data, pe + 6)[0]
    opt = struct.unpack_from("<H", data, pe + 20)[0]
    base = struct.unpack_from("<I", data, pe + 24 + 28)[0]
    at = pe + 24 + opt
    out = []
    for i in range(count):
        entry = at + i * 40
        name = data[entry : entry + 8].rstrip(b"\0").decode("ascii", "replace")
        vsize, va, rsize, raw = struct.unpack_from("<IIII", data, entry + 8)
        out.append((name, base + va, vsize, raw, rsize))
    return out


def main():
    data = open(sys.argv[1], "rb").read()
    wanted = sys.argv[2].encode()
    secs = sections(data)

    def to_va(off):
        for _, va, _, raw, rsize in secs:
            if raw <= off < raw + rsize:
                return va + off - raw

    def section_of(va):
        for name, start, vsize, _, _ in secs:
            if start <= va < start + vsize:
                return name
        return "?"

    for match in re.finditer(rb"\.\?AV[A-Za-z0-9_@?]*" + re.escape(wanted) + rb"[A-Za-z0-9_@?]*\x00", data):
        name = match.group()[:-1].decode()
        name_va = to_va(match.start())
        if name_va is None:
            continue
        descriptor = name_va - 8
        print(f"{name}\n  type descriptor {descriptor:#x}")
        for locator_ref in re.finditer(re.escape(struct.pack("<I", descriptor)), data):
            ref_va = to_va(locator_ref.start())
            if ref_va is None:
                continue
            locator = ref_va - 0x0C
            for vt_ref in re.finditer(re.escape(struct.pack("<I", locator)), data):
                slot = to_va(vt_ref.start())
                if slot is None:
                    continue
                vtable = slot + 4
                print(f"  vtable {vtable:#x} (section {section_of(vtable)})")
                off = None
                for _, va, _, raw, rsize in secs:
                    if va <= vtable < va + rsize:
                        off = raw + vtable - va
                if off is None:
                    continue
                for i in range(8):
                    fn = struct.unpack_from("<I", data, off + i * 4)[0]
                    where = section_of(fn)
                    if where not in (".text", ".text1", ".code", ".xcode"):
                        break
                    print(f"    [{i}] {fn:#010x}")
        print()


if __name__ == "__main__":
    main()
