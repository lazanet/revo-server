#!/usr/bin/env python3
"""The text enumerations a PES 2011 client parses reply fields against.

Usage: tools/pes2011/enums.py <pes2011.exe> > corpus/pes2011/reference/enums.txt

READ: the lookup at 0x100bdd0 (an enum index and a value index to the value's
text) and the matching search just above it (0x100bd60..) take the count from
the u32 table at 0x13bf2a8 and the string-pointer array from the pointer
table at 0x1583e78, both indexed by the enum, and accept indexes 0..0x4c.
A reply field whose reader passes its text through this search has to be one of
the values listed. PES 2010's table (tools/pes2010/enums.py) has 55 enums
and starts at FALSE/TRUE; this one has 77 and starts at HOUR_NONE.. so every
index is shifted, which is why a PES 2010 index never carries over.

pes2011.exe is a normal PE; the sections are read through the section table.
"""
import struct
import sys

SECTIONS = [(0x401000, 0xEBCD14, 0x400), (0x12C0000, 0x20BA24, 0xEBF200), (0x14CC000, 0x145000, 0x10CAE00)]
mem = open(sys.argv[1], "rb").read()


def off(va):
    for base, size, file_off in SECTIONS:
        if base <= va < base + size:
            return file_off + va - base
    raise ValueError(hex(va))


def u32(va):
    return struct.unpack_from("<I", mem, off(va))[0]


def text(va):
    o = off(va)
    return mem[o:mem.find(b"\0", o)].decode("latin1")


print("# PES 2011 text enumerations, read from pes2011.exe by tools/pes2011/enums.py.")
print("# <index> <count>: <values in order>; see the tool's header.")
for index in range(0x4D):
    count, table = u32(0x13BF2A8 + 4 * index), u32(0x1583E78 + 4 * index)
    values = [text(u32(table + 4 * k)) for k in range(count)]
    print(f"{index:#04x} {count}: {' '.join(values)}")
