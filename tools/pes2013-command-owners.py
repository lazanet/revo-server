#!/usr/bin/env python3
"""Name the command each codec table belongs to, by walking the real call graph.

The client does not dispatch replies through a string table: there is no
(command name, handler) pair anywhere in its data, and no handler address is
ever pushed beside a command literal. What it does instead is send a request
whose payload carries `msg="CMD_X"`, then parse the reply in the code that sent
it, so the command name and the table that reads its reply are related by the
call graph and not by any structure that can be looked up.

So the name is found by search: a table's own function first, then its callers,
breadth first, until a function mentions a command literal. The first level that
mentions any is taken and deeper levels are not, because a caller two frames up
is usually a dispatcher that mentions every command in its service.

Bounds come from `tools/ghidra/FunctionBounds.java` rather than from a seed
list. Seeds are a deliberate superset, so bisecting them splits real functions
and attributes a table to a neighbour that never built it.

Those bounds overlap. Seeding without auto-analysis means Ghidra disassembles
from a seed until it runs out of fall-through and calls the result a function,
so a bad seed produces a body that swallows megabytes - the worst here spans
14 MB and mentions every command in the image. The containing function is
therefore the **smallest** one that contains the address, and a body larger than
`MAX_BODY` is not a function at all.

Usage: pes2013-command-owners.py <fbounds.txt> <dump> <addr>... > owners.json
"""
import json
import re
import struct
import sys
from collections import defaultdict, deque

# How far up the call graph to look before giving up. Three frames is where the
# answers stop being specific to one command.
MAX_DEPTH = 3

# Bodies bigger than this are seeding artifacts, not functions. The largest
# genuine handler in this image is a few thousand bytes.
MAX_BODY = 0x8000

# A function mentioning more command literals than this is a dispatcher that
# names everything its service handles, which identifies nothing.
MAX_COMMANDS = 4


def main():
    if len(sys.argv) < 4:
        raise SystemExit(__doc__.strip().splitlines()[-1])
    bounds_path, dump_path = sys.argv[1], sys.argv[2]
    wanted = [a.lower() for a in sys.argv[3:]]

    data = open(dump_path, "rb").read()
    base = 0x400000

    commands = {}
    for m in re.finditer(rb"[\x20-\x7e]{4,64}\x00", data):
        text = m.group()[:-1].decode("ascii")
        if text.startswith(("CMD_", "MSG_")) and re.fullmatch(r"[A-Z0-9_]+", text):
            commands[base + m.start()] = text

    bodies, callers = {}, defaultdict(list)
    for line in open(bounds_path):
        parts = line.rstrip("\n").split("\t")
        if len(parts) < 3:
            continue
        entry, lo, hi = (int(p, 16) for p in parts[:3])
        if hi - lo > MAX_BODY:
            continue
        bodies[entry] = (lo, hi)
        if len(parts) > 3 and parts[3]:
            callers[entry] = [int(c, 16) for c in parts[3].split(",")]

    def mentions(entry):
        """Command literals pushed inside one function's real body."""
        span = bodies.get(entry)
        if not span:
            return set()
        lo, hi = span
        found = set()
        for m in re.finditer(rb"\x68(....)", data[lo - base : hi - base], re.DOTALL):
            name = commands.get(struct.unpack("<I", m.group(1))[0])
            if name:
                found.add(name)
        return found

    owners = {}
    for addr in wanted:
        entry = int(addr, 16)
        # The decompiler was asked about a call site, so the key may be inside a
        # function rather than at its entry.
        if entry not in bodies:
            want = int(addr, 16)
            containing = [
                (hi - lo, e) for e, (lo, hi) in bodies.items() if lo <= want <= hi
            ]
            entry = min(containing)[1] if containing else None
        if entry is None:
            owners[addr] = []
            continue
        seen, level = {entry}, [entry]
        found = set()
        for _ in range(MAX_DEPTH + 1):
            # The most specific answer at this level, not the union: one
            # caller naming two commands beats a sibling naming forty.
            named = [m for m in (mentions(f) for f in level) if 0 < len(m) <= MAX_COMMANDS]
            if named:
                found = min(named, key=len)
                break
            nxt = []
            for f in level:
                for c in callers.get(f, ()):
                    if c not in seen:
                        seen.add(c)
                        nxt.append(c)
            level = nxt
            if not level:
                break
        owners[addr] = sorted(found)

    json.dump(owners, sys.stdout, indent=0)


if __name__ == "__main__":
    main()
