#!/usr/bin/env python3
"""Turn a memory dump of a 32-bit PE back into a file a PE loader will accept.

A dump taken from a running process holds each section at its **virtual**
address, while the section headers still describe where the section sat in the
original **file**. Every tool that reads PEs therefore reads the wrong bytes for
everything past `.text`, so the usual fallback is to load the dump as a flat
blob - which throws away the section table and leaves the whole image looking
like one anonymous region of bytes.

That fallback is expensive. Without sections there is no way to say which bytes
are code, so Ghidra either disassembles all 24 MB including the 8.7 MB that is
data, or, told not to analyse, produces function bodies from seeds that swallow
megabytes and are useless for saying which function called what.

None of that is necessary: the headers survive the dump intact and say exactly
where each section is. Pointing each section's file offset at its virtual offset
makes the dump self-consistent, and then the PE loader does the work.

Sections the dump does not cover are marked empty rather than left pointing past
the end of the file. A dump is usually a window - this one stops before `.tls`
and `.rsrc` - and a section whose raw data runs off the end makes a loader
reject the whole file.

Usage: pe32-unmap.py <dump> <out.exe>
"""
import struct
import sys


def main():
    if len(sys.argv) != 3:
        raise SystemExit(__doc__.strip().splitlines()[-1])
    data = bytearray(open(sys.argv[1], "rb").read())

    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[pe : pe + 4] != b"PE\0\0":
        raise SystemExit("no PE signature; is this a dump of a PE image?")
    count = struct.unpack_from("<H", data, pe + 6)[0]
    opt_size = struct.unpack_from("<H", data, pe + 20)[0]

    # The file is now laid out exactly like memory, so the two alignments agree.
    section_alignment = struct.unpack_from("<I", data, pe + 24 + 32)[0]
    struct.pack_into("<I", data, pe + 24 + 36, section_alignment)

    table = pe + 24 + opt_size
    for i in range(count):
        entry = table + i * 40
        name = data[entry : entry + 8].rstrip(b"\0").decode("latin1")
        vsize, va, _raw_size, _raw_ptr = struct.unpack_from("<IIII", data, entry + 8)

        available = max(0, len(data) - va)
        rounded = (vsize + section_alignment - 1) // section_alignment * section_alignment
        size = min(rounded, available)
        if size == 0:
            # Outside the dumped window. Keep the header, drop the content.
            struct.pack_into("<II", data, entry + 16, 0, 0)
            print(f"  {name:<9} not in the dump, marked empty")
            continue
        struct.pack_into("<II", data, entry + 16, size, va)
        print(f"  {name:<9} file offset -> {va:#010x}, {size:#x} bytes")

    open(sys.argv[2], "wb").write(data)
    print(f"wrote {sys.argv[2]}")


if __name__ == "__main__":
    main()
