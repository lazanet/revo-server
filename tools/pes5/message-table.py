#!/usr/bin/env python3
"""Every packet id a PES5 client sends and every one it parses, read from its executable.

Usage: tools/pes5/message-table.py <pes5.exe> > corpus/pes5/reference/message-table.txt

The PES5 executable is not packed (.text entropy 6.78 on the "Original Season
v8" patch build), and its .text, .rdata and .data sit in the file at
VA - 0x400000, so the file itself is read as if it were a memory image.

Same three readings as tools/pes6/message-table.py, which this follows:

- send: every call to the packet-header setter (0x846a80, which stores the id
  at +0, zeroes the 0x400-byte body at +0x24 and the length). Each sender
  pushes its id as an immediate right before the call. A sender that passes
  the id in a register is listed as `send ?` with its call site.
- recv, parser: per-command parsers that compare the packet's id word with a
  literal and return -0x46 when it differs.
- recv, dispatch: the six receive dispatchers, called in a row from 0x8450e0.
  Each reads the id of one receive slot (`mov 0x3af8(%reg)` then the slot at
  +0, +0x440, +0x880, +0xcc0, +0x1100, +0x1540) and switches on it through a
  compare tree. Each is run symbolically for every 16-bit value; an id that
  lands anywhere but the default is one it routes, and a landing more than 70
  ids share is a range fallback and is left out.

The dispatchers are disassembled from their own entry points, because a
linear sweep of the whole .text desynchronises on inline jump tables (it
misses 0x8427d0's first instruction).

Needs objdump (binutils). Takes about a minute.
"""
import collections
import re
import struct
import subprocess
import sys

BASE = 0x400000
TEXT = (0x401000, 0xace000)
HEADER_SETTER = 0x846a80
DISPATCHERS = [0x841230, 0x841360, 0x8417a0, 0x8427d0, 0x843950, 0x844b70]
DISPATCHER_SPAN = 0x1400
RANGE_FALLBACK = 70

exe = sys.argv[1]
mem = open(exe, "rb").read()


def rd(va, n):
    return mem[va - BASE:va - BASE + n]


def disassemble(lo, hi):
    out = subprocess.run(
        ["objdump", "-D", "-b", "binary", "-m", "i386", f"--adjust-vma={BASE:#x}",
         f"--start-address={lo:#x}", f"--stop-address={hi:#x}", exe],
        capture_output=True, text=True, check=True).stdout
    rows = []
    for line in out.splitlines():
        m = re.match(r"\s+([0-9a-f]+):\t((?:[0-9a-f]{2} )+)\s*\t?(.*)$", line)
        if m:
            rows.append((int(m.group(1), 16), m.group(3).strip()))
    return rows


INS, NEXT, ORDER = {}, {}, []
prev = None
for a, t in disassemble(*TEXT):
    INS[a] = t
    ORDER.append(a)
    if prev is not None:
        NEXT[prev] = a
    prev = a
POS = {a: i for i, a in enumerate(ORDER)}
# Re-decode each dispatcher from its own entry; these rows override the sweep.
for entry in DISPATCHERS:
    rows = disassemble(entry, entry + DISPATCHER_SPAN)
    for (a, t), (b, _) in zip(rows, rows[1:]):
        INS[a], NEXT[a] = t, b


def function_start(a):
    """The first instruction after the padding or return before `a`."""
    i = POS[a]
    while i > 0:
        p = INS[ORDER[i - 1]]
        if p.startswith(("int3", "ret", "nop", "jmp    0x")):
            return ORDER[i]
        i -= 1
    return ORDER[0]


sends, parsers, unresolved = collections.defaultdict(set), collections.defaultdict(set), []
for i, a in enumerate(ORDER):
    t = INS[a]
    if t == f"call   {HEADER_SETTER:#x}":
        for j in range(i - 1, max(i - 6, 0), -1):
            m = re.match(r"push\s+\$0x([0-9a-f]+)$", INS[ORDER[j]])
            if m:
                sends[int(m.group(1), 16)].add(function_start(a))
                break
        else:
            unresolved.append(a)
    m = re.match(r"cmpl\s+\$0x([0-9a-f]+),\(%e..\)$", t)
    if m:
        v = int(m.group(1), 16)
        if 0x2000 <= v < 0x10000 or v < 0x10:
            for j in range(i + 1, min(i + 8, len(ORDER))):
                if INS[ORDER[j]] == "mov    $0xffffffba,%eax":
                    parsers[v].add(function_start(a))
                    break


def s32(x):
    x &= 0xffffffff
    return x - 0x100000000 if x & 0x80000000 else x


def route(entry, idv):
    """Where a dispatcher sends packet id `idv`: the first instruction past its
    compare tree."""
    regs, idreg, flags, a = {}, None, None, entry
    for _ in range(400):
        t = INS.get(a)
        if t is None:
            return a
        m = re.match(r"(cmp|sub|add)\s+\$0x([0-9a-f]+),%(e..)$", t)
        if m:
            op, imm, r = m.group(1), int(m.group(2), 16), m.group(3)
            if r not in regs:
                # The first compare, or a large subtract or a negative add (a
                # rebase), names the register holding the id. Any other
                # arithmetic before that is pointer setup.
                if idreg is None and (op == "cmp" or imm >= 0x80000000 or (op == "sub" and imm >= 0x2000)):
                    regs[r], idreg = idv, r
                else:
                    a = NEXT[a]
                    continue
            v = regs[r]
            if op == "cmp":
                flags = (v, imm)
            elif op == "sub":
                flags, regs[r] = (v, imm), (v - imm) & 0xffffffff
            else:
                regs[r] = (v + imm) & 0xffffffff
                flags = (regs[r], 0)
            a = NEXT[a]
            continue
        m = re.match(r"lea\s+(-?)0x([0-9a-f]+)\(%(e..)\),%(e..)$", t)
        if m and (m.group(3) in regs or idreg is None):
            r = m.group(3)
            if r not in regs:
                regs[r], idreg = idv, r
            off = int(m.group(2), 16) * (-1 if m.group(1) else 1)
            regs[m.group(4)] = (regs[r] + off) & 0xffffffff
            a = NEXT[a]
            continue
        m = re.match(r"(dec|inc)\s+%(e..)$", t)
        if m and m.group(2) in regs:
            nv = (regs[m.group(2)] + (-1 if m.group(1) == "dec" else 1)) & 0xffffffff
            regs[m.group(2)], flags = nv, (nv, 0)
            a = NEXT[a]
            continue
        m = re.match(r"movzbl\s+0x([0-9a-f]+)\(%(e..)\),%(e..)$", t)
        if m and m.group(2) in regs:
            regs[m.group(3)] = rd(int(m.group(1), 16) + regs[m.group(2)], 1)[0]
            a = NEXT[a]
            continue
        m = re.match(r"jmp\s+\*0x([0-9a-f]+)\(,%(e..),4\)$", t)
        if m and m.group(2) in regs:
            a = struct.unpack("<I", rd(int(m.group(1), 16) + 4 * regs[m.group(2)], 4))[0]
            continue
        m = re.match(r"(j[a-z]+)\s+0x([0-9a-f]+)$", t)
        if m and flags is not None:
            x, y = flags
            taken = {
                "je": x == y, "jne": x != y, "jg": s32(x) > s32(y), "jge": s32(x) >= s32(y),
                "jl": s32(x) < s32(y), "jle": s32(x) <= s32(y), "ja": x > y, "jae": x >= y,
                "jb": x < y, "jbe": x <= y, "jmp": True,
            }.get(m.group(1))
            if taken is None:
                return a
            a = int(m.group(2), 16) if taken else NEXT[a]
            continue
        m = re.match(r"mov\s+%(e..),%(e..)$", t)
        if m and m.group(1) in regs:
            regs[m.group(2)] = regs[m.group(1)]
            a = NEXT[a]
            continue
        if idreg is None and t.startswith(("push", "xor", "mov", "add", "pop", "lea")):
            a = NEXT[a]
            continue
        if idreg is not None and t.startswith(("push", "xor", "pop")) and not any(
                ("%" + r) in t.split(",")[-1] for r in regs):
            a = NEXT[a]
            continue
        return a
    return a


routed = collections.defaultdict(set)
for entry in DISPATCHERS:
    land = collections.defaultdict(list)
    for v in range(0x10000):
        land[route(entry, v)].append(v)
    default = max(land, key=lambda k: len(land[k]))
    for target, ids in land.items():
        if target == default or len(ids) > RANGE_FALLBACK:
            continue
        for v in ids:
            routed[v].add(entry)

print("# PES5 client message table, read from pes5.exe (\"Original Season v8\"")
print("# patch build, not packed) by tools/pes5/message-table.py.")
print("#")
print("# send <id> <sender function>        the client builds this packet")
print("# send ? <call site>                 id passed in a register, not resolved")
print("# recv <id> parser=<fn> dispatch=<fn> the client reads this packet")
print("#")
print("# READ: every row is a literal in the client's own code; see the tool's")
print("# header for the three patterns. A recv row says the client routes the id,")
print("# not what it does with the body.")
for v in sorted(sends):
    print(f"send {v:#06x} " + ",".join(f"{f:#x}" for f in sorted(sends[v])))
for a in unresolved:
    print(f"send ? {a:#x}")
for v in sorted(set(parsers) | set(routed)):
    p = ",".join(f"{f:#x}" for f in sorted(parsers.get(v, ()))) or "-"
    d = ",".join(f"{f:#x}" for f in sorted(routed.get(v, ()))) or "-"
    print(f"recv {v:#06x} parser={p} dispatch={d}")
