#!/usr/bin/env python3
"""Dump a running Windows game's unpacked image out of its own memory.

Some of these clients ship packed. `pes2013.exe` is one: its `.text` has an
entropy of 8.00, which is the maximum, and its entry point is a stub outside
that section. Nothing in the file's code section is readable, so every static
technique that worked on PES 2017 - cross-referencing a field name, finding
the routine that compares it, reading which helper converts the value - finds
exactly nothing, because there is no code in the file to find. The strings
survive in `.rdata` and the code does not.

The unpacked code exists in one place: the process, after the stub has run.
This reads it back out through `/proc/<pid>/mem`, guided by `/proc/<pid>/maps`,
and writes a flat image that can be disassembled at the addresses the process
itself uses.

the compatibility layer maps a PE at its preferred base, so an address read out of this dump is
the address the game runs at, and a breakpoint set from it lands where it
should.

    dump-packed-image.py <pid> <output> [start-va] [end-va]

Defaults cover a 32-bit PE loaded at 0x400000. Regions that cannot be read are
written as zeroes and reported, rather than shifting everything after them.
"""
import os
import sys


def regions(pid):
    """Readable mappings, as (start, end, path)."""
    out = []
    with open(f"/proc/{pid}/maps") as handle:
        for line in handle:
            bounds, perms = line.split()[:2]
            if "r" not in perms:
                continue
            low, high = (int(x, 16) for x in bounds.split("-"))
            path = line.split(None, 5)[5].strip() if len(line.split(None, 5)) > 5 else ""
            out.append((low, high, path))
    return out


def main():
    pid = int(sys.argv[1])
    target = sys.argv[2]
    start = int(sys.argv[3], 0) if len(sys.argv) > 3 else 0x400000
    end = int(sys.argv[4], 0) if len(sys.argv) > 4 else 0x1500000

    wanted = [r for r in regions(pid) if r[0] < end and r[1] > start]
    if not wanted:
        raise SystemExit(f"no readable mapping between {start:#x} and {end:#x} in pid {pid}")

    written, missing = 0, 0
    with open(f"/proc/{pid}/mem", "rb", 0) as memory, open(target, "wb") as sink:
        for page in range(start, end, 0x1000):
            sink.seek(page - start)
            if not any(low <= page < high for low, high, _ in wanted):
                sink.write(b"\0" * 0x1000)
                missing += 1
                continue
            try:
                memory.seek(page)
                sink.write(memory.read(0x1000))
                written += 1
            except (OSError, ValueError):
                sink.write(b"\0" * 0x1000)
                missing += 1

    print(f"wrote {written} pages, {missing} unreadable, base {start:#x} -> {target}")


if __name__ == "__main__":
    main()
