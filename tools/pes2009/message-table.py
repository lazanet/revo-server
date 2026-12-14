#!/usr/bin/env python3
"""Every packet id a PES 2009 client sends and every one it reads, from its executable.

Usage: tools/pes2009/message-table.py <pes2009.exe> > corpus/pes2009/reference/message-table.txt

The retail pes2009.exe is wrapped in SecuROM; the executable this reads is the
one whose code sections are already decrypted on disk (.text entropy 6.66),
whose .text sits in the file at VA - 0x400000, so the file is read as if it
were a memory image. Its network layer is .text 0xd05000-0xd30000 (READ: every
packet-id literal in .text falls there, bar two unrelated constants).

The same three readings as tools/pes6/message-table.py and
tools/pes5/message-table.py, adjusted to how this build writes them:

- send: two forms. Some senders call the packet-header setter (0xceae10,
  which stores the id at +0, zeroes the 0x400-byte body at +0x20 and the length
  fields at +0x430..+0x438) with the id pushed as an immediate right before
  the call. The rest write the id into the packet buffer themselves
  (`movw $id,(%esi)`, or `movw $id,0x4(%esp)` for a buffer on the stack) and
  fill the same length fields in the same function; a `movw` of a literal into
  memory in such a function is a send, except into the length fields
  themselves.
- recv, parser: a per-command parser opens by comparing the packet's id word
  with a literal and returns -0x46 when it differs (`cmpw $id,(%reg)` ...
  `mov $0xffffffba,%eax`, or `lea -0x46(%reg),%eax` off a zeroed register),
  as PES6's do.
- recv, dispatch: functions that switch on a received id through compare
  trees. Found as every function in the network layer holding at least eight
  compares or subtractions of an id-sized literal against a register; each is
  run symbolically for every 16-bit value, and an id that lands anywhere but
  the function's default is one it routes. A landing more than 70 ids share is
  a range fallback and is left out. Routers that check their arguments before
  they load the id (the reply router 0xd191c0 does, `movzwl (%eax),%eax` at
  0xd1920b) are also run from that load: every `movzwl (%reg),%reg` whose next
  instruction compares the same register with an id-sized literal starts a
  tree.

Needs objdump (binutils). Takes a minute or two.
"""
import collections
import re
import struct
import subprocess
import sys

BASE = 0x400000
NET = (0xd05000, 0xd30000)
HEADER_SETTER = 0xceae10
RANGE_FALLBACK = 70
MIN_COMPARES = 8


exe = sys.argv[1]
mem = open(exe, "rb").read()


def rd(va, n):
    return mem[va - BASE:va - BASE + n]


asm = subprocess.run(
    ["objdump", "-D", "-b", "binary", "-m", "i386", f"--adjust-vma={BASE:#x}",
     f"--start-address={NET[0]:#x}", f"--stop-address={NET[1]:#x}", exe],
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
        if p.startswith(("int3", "ret", "nop")):
            return ORDER[i]
        i -= 1
    return ORDER[0]


def is_id(v):
    return 0x2000 <= v < 0x8000 or 0 < v < 0x10


def is_sent_id(v):
    # Below 0x2000 only the two keep-alive ids PES6 sends; a small literal
    # stored into a packet buffer is otherwise a length or a count.
    return 0x2000 <= v < 0x8000 or v in (0x0003, 0x0005)


# Instructions per function, for the send rule.
functions = collections.defaultdict(list)
for a in ORDER:
    functions[function_start(a)].append(a)

sends, parsers = collections.defaultdict(set), collections.defaultdict(set)
for f, body in functions.items():
    texts = [INS[a] for a in body]
    fills_buffer = any(re.search(r"0x43[48c]\(%e..", t) for t in texts)
    for i, a in enumerate(body):
        t = INS[a]
        m = re.match(r"movw\s+\$0x([0-9a-f]+),(0x[0-9a-f]+)?\(%e..\)$", t)
        if m and fills_buffer and not (m.group(2) or "").startswith("0x43"):
            v = int(m.group(1), 16)
            if is_sent_id(v):
                sends[v].add(f)
        if t == f"call   {HEADER_SETTER:#x}":
            for j in range(i - 1, max(i - 17, -1), -1):
                m = re.match(r"push\s+\$0x([0-9a-f]+)$", INS[body[j]])
                if m:
                    v = int(m.group(1), 16)
                    if is_sent_id(v):
                        sends[v].add(f)
                    break
        m = re.match(r"cmpw\s+\$0x([0-9a-f]+),\(%e..\)$", t)
        if m:
            v = int(m.group(1), 16)
            if is_id(v):
                for j in range(i + 1, min(i + 8, len(body))):
                    if INS[body[j]] in ("mov    $0xffffffba,%eax", "lea    -0x46(%ebx),%eax",
                                        "lea    -0x46(%edi),%eax", "lea    -0x46(%esi),%eax",
                                        "lea    -0x46(%ebp),%eax", "lea    -0x46(%ecx),%eax",
                                        "lea    -0x46(%edx),%eax"):
                        parsers[v].add(f)
                        break


def s32(x):
    x &= 0xffffffff
    return x - 0x100000000 if x & 0x80000000 else x


def route(entry, idv):
    """Where a dispatcher sends packet id `idv`: the first instruction past its
    compare tree. tools/pes6/message-table.py's evaluator."""
    regs, idreg, flags, a = {}, None, None, entry
    for _ in range(400):
        t = INS.get(a)
        if t is None:
            return a
        m = re.match(r"(cmp|sub|add)\s+\$0x([0-9a-f]+),%(e..)$", t)
        if m:
            op, imm, r = m.group(1), int(m.group(2), 16), m.group(3)
            if r not in regs:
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
        m = re.match(r"movzwl\s+(?:0x[0-9a-f]+)?\(%e..\),%(e..)$", t)
        if m and idreg is None:
            regs[m.group(1)], idreg = idv, m.group(1)
            a = NEXT[a]
            continue
        if idreg is None and t.startswith(("push", "xor", "mov", "add", "pop", "lea", "test", "je", "jne")):
            if t.startswith(("je", "jne")):
                return a
            a = NEXT[a]
            continue
        if idreg is not None and t.startswith(("push", "xor", "pop")) and not any(
                ("%" + r) in t.split(",")[-1] for r in regs):
            a = NEXT[a]
            continue
        return a
    return a


dispatchers = []
for f, body in functions.items():
    n = 0
    for a in body:
        m = re.match(r"(cmp|sub)\s+\$0x([0-9a-f]+),%e..$", INS[a])
        if m and 0x2000 <= int(m.group(2), 16) < 0x8000:
            n += 1
    if n >= MIN_COMPARES:
        dispatchers.append(f)

TREE_ENTRIES = []
for a in ORDER:
    m = re.match(r"movzwl\s+(?:0x[0-9a-f]+)?\(%e..\),%(e..)$", INS[a])
    if m and a in NEXT:
        n = re.match(r"cmp\s+\$0x([0-9a-f]+),%(e..)$", INS[NEXT[a]])
        if n and n.group(2) == m.group(1) and 0x2000 <= int(n.group(1), 16) < 0x8000:
            TREE_ENTRIES.append(a)

routed = collections.defaultdict(set)
for entry in sorted(dispatchers) + TREE_ENTRIES:
    land = collections.defaultdict(list)
    for v in range(0x10000):
        land[route(entry, v)].append(v)
    default = max(land, key=lambda k: len(land[k]))
    for target, ids in land.items():
        if target == default or len(ids) > RANGE_FALLBACK:
            continue
        for v in ids:
            if is_id(v):
                routed[v].add(entry)

print("# PES 2009 client message table, read from pes2009.exe (the build whose")
print("# code sections are decrypted on disk) by tools/pes2009/message-table.py.")
print("#")
print("# send <id> <sender function>        the client builds this packet")
print("# recv <id> parser=<fn> dispatch=<fn> the client reads this packet")
print("#")
print("# READ: every row is a literal in the client's own code; see the tool's")
print("# header for the three patterns. A recv row says the client routes the id,")
print("# not what it does with the body.")
print("# dispatchers: " + ",".join(f"{f:#x}" for f in sorted(dispatchers) + TREE_ENTRIES))
for v in sorted(sends):
    print(f"send {v:#06x} " + ",".join(f"{f:#x}" for f in sorted(sends[v])))
for v in sorted(set(parsers) | set(routed)):
    p = ",".join(f"{f:#x}" for f in sorted(parsers.get(v, ()))) or "-"
    d = ",".join(f"{f:#x}" for f in sorted(routed.get(v, ()))) or "-"
    print(f"recv {v:#06x} parser={p} dispatch={d}")
