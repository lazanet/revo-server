#!/usr/bin/env python3
"""The text enumerations a PES 2010 client parses reply fields against.

Usage: tools/pes2010/enums.py <pes2010.exe> > corpus/pes2010/reference/enums.txt

READ: 0xbb0050 (called through 0xbb0110 with an enum index and a text value)
returns the value's position in enum <index>, or -1. It takes the count from
the u32 table at 0x1180ff0 and the string-pointer array from the pointer
table at 0x1571990, both indexed by the enum, and accepts indexes 0..0x36. A
value outside its enum is -1 to the caller, so a reply field whose reader
passes it through 0xbb0110 has to be one of the values listed here.
"""
import struct
import sys

BASE = 0x400000
mem = open(sys.argv[1], "rb").read()


def u32(va):
    return struct.unpack_from("<I", mem, va - BASE)[0]


def text(va):
    off = va - BASE
    return mem[off:mem.find(b"\0", off)].decode("latin1")


print("# PES 2010 text enumerations, read from pes2010.exe by tools/pes2010/enums.py.")
print("# <index> <count>: <values in order>; see the tool's header.")
for index in range(0x37):
    count, table = u32(0x1180FF0 + 4 * index), u32(0x1571990 + 4 * index)
    values = [text(u32(table + 4 * k)) for k in range(count)]
    print(f"{index:#04x} {count}: {' '.join(values)}")
