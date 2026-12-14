"""Find code references to an address range in a 32-bit PE.

A 32-bit image addresses data with absolute immediates, so a cross-reference is
the target's virtual address written little-endian somewhere in a code section.
That is findable without a disassembler, and it is not true of the 64-bit
images this project has otherwise had to read.

Usage: xref-pe32.py [--file|--image] <exe> <hex address> [hex span]

A dump of a running process (a local client-run script) is laid out by
virtual address, not by the section headers' file offsets, so there the
address is the image base plus the offset; reading such a dump through the
section table put PES 2013's .text references 0xc00 too high. The layout is
chosen from the file: a memory image runs past the end of its last section's
raw data. `--file` or `--image` forces it, and the choice is printed on
stderr.

Written for PES 2017, where four guesses at an HTTP reply shape failed in a row
and the answer was in the code that consumes it.

A string that nothing references directly is usually reached through a table.
Scanning a window around it finds the table and whatever points at the table.
"""
import struct
import subprocess
import sys

args = sys.argv[1:]
layout = None
if args and args[0] in ("--file", "--image"):
    layout = args.pop(0)[2:]
exe = args[0]
centre = int(args[1], 16)
span = int(args[2], 16) if len(args) > 2 else 0x80

sections = []
for line in subprocess.run(["objdump", "-h", exe], capture_output=True, text=True, errors="replace").stdout.splitlines():
    parts = line.split()
    if len(parts) >= 6 and parts[0].isdigit():
        sections.append((parts[1], int(parts[2], 16), int(parts[3], 16), int(parts[5], 16)))

data = open(exe, "rb").read()
pe = struct.unpack_from("<I", data, 0x3C)[0]
image_base = struct.unpack_from("<I", data, pe + 0x34)[0]
raw_end = max(o + size for _, size, _, o in sections)
if layout is None:
    layout = "image" if len(data) > raw_end + 0x1000 else "file"
print(f"layout: {layout} (file 0x{len(data):x} bytes, raw sections end at 0x{raw_end:x})", file=sys.stderr)


def to_va(off):
    if layout == "image":
        return image_base + off if off >= 0x1000 else None
    for _, size, vma, o in sections:
        if o <= off < o + size:
            return vma + (off - o)
    return None


wanted = {struct.pack("<I", va): va for va in range(centre - span, centre + span)}
found = {}
for off in range(0, len(data) - 4):
    va = wanted.get(data[off : off + 4])
    if va is not None:
        src = to_va(off)
        if src is not None:
            found.setdefault(va, []).append((src, off))

for target in sorted(found):
    for src, off in found[target][:6]:
        print(f"0x{target:x} referenced from va 0x{src:x} (file 0x{off:x})")
