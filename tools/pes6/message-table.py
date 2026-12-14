#!/usr/bin/env python3
"""Every packet id a PES6 client sends and every one it parses, read from a dump.

Usage: tools/pes6/message-table.py <pes6-dump.bin> > corpus/pes6/reference/message-table.txt

The dump is the running client's memory laid out at its virtual addresses from
0x400000 (`tools/dnshook`'s `dump_image`, or a local client-run script).
The executable on disk is packed, so nothing here works on it.

Three readings, all static, all from the client's own network layer
(`.text` 0xb60000-0xb7d000 in the 2013 Shollym patch build):

- send: every call to the packet-header setter (0xb79230). Each sender pushes
  its command id as an immediate right before the call
  (`push $id; push %ecx; call 0xb79230`), so the id is a literal.
- recv, parser: every per-command parser opens by comparing the packet's id
  word with its own literal and returns -0x46 when it differs
  (`cmpl $id,(%reg)` ... `mov $0xffffffba,%eax`).
- recv, dispatch: the reply dispatchers switch on the id through compare
  trees and jump tables. Each is run here symbolically for every 16-bit value,
  and an id that lands anywhere but the dispatcher's default is one it routes.
  A landing that more than 70 ids share is a range fallback, not a case, and
  is left out.

The two recv readings overlap and each finds ids the other misses (a reply the
client takes only a status word from has a dispatcher case and no parser), so
both are kept and the union is the table.

Needs objdump (binutils). Takes about a minute.
"""
import collections
import re
import struct
import subprocess
import sys

BASE = 0x400000
TEXT = (0x401000, 0xb7d000)
HEADER_SETTER = 0xb79230
# Functions that switch on a received packet's id word. Found as the entry
# points in the network layer whose first branch is on a word loaded from the
# packet (`mov (%esi),%eax` and its siblings) and that end in jump tables.
DISPATCHERS = [0xb655b0, 0xb659f0, 0xb663b0, 0xb668f0, 0xb669b0,
               0xb67240, 0xb67640, 0xb68270, 0xb68930, 0xb690e0]
RANGE_FALLBACK = 70

dump = sys.argv[1]
mem = open(dump, "rb").read()


def rd(va, n):
    return mem[va - BASE:va - BASE + n]


asm = subprocess.run(
    ["objdump", "-D", "-b", "binary", "-m", "i386", f"--adjust-vma={BASE:#x}",
     f"--start-address={TEXT[0]:#x}", f"--stop-address={TEXT[1]:#x}", dump],
    capture_output=True, text=True, check=True).stdout

INS, NEXT, ORDER = {}, {}, []
prev = None
for line in asm.splitlines():
    m = re.match(r"\s+([0-9a-f]+):\t((?:[0-9a-f]{2} )+)\s*\t?(.*)$", line)
    if not m:
        continue
    a = int(m.group(1), 16)
    INS[a] = m.group(3).strip()
    ORDER.append(a)
    if prev is not None:
        NEXT[prev] = a
    prev = a
POS = {a: i for i, a in enumerate(ORDER)}


def function_start(a):
    """The first instruction after the padding or return before `a`."""
    i = POS[a]
    while i > 0:
        p = INS[ORDER[i - 1]]
        if p.startswith(("int3", "ret", "nop", "jmp    0x")):
            return ORDER[i]
        i -= 1
    return ORDER[0]


sends, parsers = collections.defaultdict(set), collections.defaultdict(set)
for i, a in enumerate(ORDER):
    t = INS[a]
    if t == f"call   {HEADER_SETTER:#x}":
        for j in range(i - 1, max(i - 6, 0), -1):
            m = re.match(r"push\s+\$0x([0-9a-f]+)$", INS[ORDER[j]])
            if m:
                sends[int(m.group(1), 16)].add(function_start(a))
                break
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

print("# PES6 client message table, read from a dump of the running client")
print("# (2013 Shollym patch build) by tools/pes6/message-table.py.")
print("#")
print("# send <id> <sender function>        the client builds this packet")
print("# recv <id> parser=<fn> dispatch=<fn> the client reads this packet")
print("#")
print("# READ: every row is a literal in the client's own code; see the tool's")
print("# header for the three patterns. A recv row says the client routes the id,")
print("# not what it does with the body.")
for v in sorted(sends):
    print(f"send {v:#06x} " + ",".join(f"{f:#x}" for f in sorted(sends[v])))
for v in sorted(set(parsers) | set(routed)):
    p = ",".join(f"{f:#x}" for f in sorted(parsers.get(v, ()))) or "-"
    d = ",".join(f"{f:#x}" for f in sorted(routed.get(v, ()))) or "-"
    print(f"recv {v:#06x} parser={p} dispatch={d}")
