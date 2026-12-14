#!/usr/bin/env python3
"""Pair every command with its reply's field table, through the state machine.

A service drives its commands through one function that dispatches on a state
held at object offset `0x18`:

    mov  eax,[esi+0x18]
    cmp  eax,0x12  /  ja default
    jmp  DWORD PTR [eax*4+0x590f80]      state -> address, indexed directly

and each command's send state ends the same way every time:

    call 0x5896f0     name the command, from the literal pushed before it
    push 0x4          the state to go to, as the argument to the goto below
    call 0x57cd70     go there

So the reply table for a command is whatever the state it hands over to builds.
`jmp [reg*4+table]` gives state -> address exactly, the `push` around the naming
call gives command -> state exactly, and neither depends on how a decompiler
chose to render a branch.

That last point is the reason this reads instructions. In decompiled C the same
edge appears as a literal argument, a variable, a `goto` label or a shared tail,
and regex over those found 2 pairs out of 197.

Usage: pes2013-state-tables.py <dump> <fbounds.txt> <statemachines.txt>
"""
import bisect
import re
import struct
import sys
from collections import OrderedDict

BASE = 0x400000
SET_COMMAND = 0x5896F0
GOTO_STATE = 0x57CD70
READ_CODEC = 0xCE5BC0
WRITE_CODEC = 0xCE58E0

# `jmp DWORD PTR [reg*4 + imm32]`, for the two register encodings MSVC emits.
JUMP_TABLE = re.compile(rb"\xff\x24(?:\x85|\x8d)(....)", re.S)


def main():
    if len(sys.argv) != 4:
        raise SystemExit(__doc__.strip().splitlines()[-1])
    data = open(sys.argv[1], "rb").read()

    bounds = {}
    for line in open(sys.argv[2]):
        p = line.rstrip("\n").split("\t")
        if len(p) >= 3:
            try:
                bounds[int(p[0], 16)] = (int(p[1], 16), int(p[2], 16))
            except ValueError:
                pass
    starts = sorted(bounds)
    lows = [bounds[s][0] for s in starts]

    def containing(addr):
        i = bisect.bisect_right(lows, addr) - 1
        if i >= 0 and bounds[starts[i]][0] <= addr <= bounds[starts[i]][1]:
            return starts[i]
        return None

    commands = {}
    for m in re.finditer(rb"[\x20-\x7e]{4,64}\x00", data):
        text = m.group()[:-1].decode()
        if text.startswith(("CMD_", "MSG_")) and re.fullmatch(r"[A-Z0-9_]+", text):
            commands[BASE + m.start()] = text

    def direction(fn):
        """Whether a function reads a reply or builds a request, or neither."""
        span = bounds.get(fn)
        if not span:
            return None
        lo, hi = span
        body, off = data[lo - BASE : hi - BASE], 0
        seen = set()
        while True:
            i = body.find(b"\xe8", off)
            if i < 0 or i + 5 > len(body):
                break
            seen.add((lo + i + 5 + struct.unpack_from("<i", body, i + 1)[0]) & 0xFFFFFFFF)
            off = i + 1
        if READ_CODEC in seen:
            return "reads"
        if WRITE_CODEC in seen:
            return "sends"
        return None

    kinds = {fn: k for fn in bounds if (k := direction(fn))}

    paired = OrderedDict()
    machines = [int(x, 16) for x in open(sys.argv[3]).read().split()]
    for machine in machines:
        span = bounds.get(machine)
        if not span:
            continue
        lo, hi = span
        body = data[lo - BASE : hi - BASE]

        jump = JUMP_TABLE.search(body)
        if not jump:
            continue
        table = struct.unpack("<I", jump.group(1))[0]
        # Entries run until one leaves the function; the bound check above the
        # jump says how many there are, but reading until it stops is enough.
        state_at = {}
        for n in range(256):
            off = table + n * 4 - BASE
            if off + 4 > len(data):
                break
            target = struct.unpack_from("<I", data, off)[0]
            if not lo <= target <= hi:
                break
            state_at[n] = target
        if not state_at:
            continue
        blocks = sorted(set(state_at.values()))

        def block_of(addr):
            i = bisect.bisect_right(blocks, addr) - 1
            return blocks[i] if i >= 0 else None

        # command -> the state it hands over to
        goes_to = {}
        off = 0
        while True:
            i = body.find(b"\xe8", off)
            if i < 0 or i + 5 > len(body):
                break
            site = lo + i
            target = (site + 5 + struct.unpack_from("<i", body, i + 1)[0]) & 0xFFFFFFFF
            if target == SET_COMMAND:
                name = None
                for k in range(max(0, i - 48), i):
                    if body[k] == 0x68:
                        v = struct.unpack_from("<I", body, k + 1)[0]
                        if v in commands:
                            name = commands[v]
                nxt = None
                for k in range(i + 5, min(len(body) - 1, i + 24)):
                    if body[k] == 0x6A:
                        nxt = body[k + 1]
                        break
                    if body[k] == 0x68:
                        nxt = struct.unpack_from("<I", body, k + 1)[0]
                        break
                if name and nxt is not None:
                    goes_to[name] = nxt
            off = i + 1

        # every table builder call, and which state's block it sits in
        in_block = {}
        off = 0
        while True:
            i = body.find(b"\xe8", off)
            if i < 0 or i + 5 > len(body):
                break
            site = lo + i
            target = (site + 5 + struct.unpack_from("<i", body, i + 1)[0]) & 0xFFFFFFFF
            if target in kinds:
                start = block_of(site)
                if start is not None:
                    in_block.setdefault(start, []).append((target, kinds[target]))
            off = i + 1

        for name, state in goes_to.items():
            start = state_at.get(state)
            if start is None:
                continue
            for fn, kind in in_block.get(start, []):
                entry = paired.setdefault(name, {"reads": set(), "sends": set()})
                entry[kind].add(fn)

    print("# PES 2013 commands paired with their field tables, via the state")
    print("# machine's own jump table. Generated by tools/pes2013-state-tables.py.")
    print(f"# {len(paired)} commands paired.")
    for name in sorted(paired):
        entry = paired[name]
        parts = [
            f"{k}={' '.join(hex(x) for x in sorted(v))}"
            for k, v in entry.items()
            if v
        ]
        print(f"{name}\t{'  '.join(parts)}")


if __name__ == "__main__":
    main()
