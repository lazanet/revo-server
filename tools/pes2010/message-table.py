#!/usr/bin/env python3
"""Every command a PES 2010 client sends, with the keys it writes, and every
command name its code otherwise refers to, from its executable.

Usage: tools/pes2010/message-table.py <pes2010.exe> > corpus/pes2010/reference/message-table.txt

pes2010.exe is not packed: .text, .rdata and .data sit in the file
at VA - 0x400000, so the file is read as a memory image.

Two readings, both of literals in the client's own code (READ):

- send: the request builder's send call, 0x768e50 (`this`, command name,
  flag), which takes the name as a pushed `.rdata` literal. The keys are the
  pushed literals in front of the builder's setter calls between that send
  and the previous one in the same function: 0x768ea0 and 0x768ec0 (text),
  0x768ee0, 0x768f00 and 0x768f40 (number), 0x768fa0 (a string appended as
  is), 0x768e80 (`client` and `svrtype`, written by the callee itself) and
  0x768e90 (`pid` and `lang`, likewise). The setter's address is kept with
  each key; `text` and `number` are the encoders' own shape (0x766950 writes
  `key=value`, the text setters quote), which is what a server needs.
- ref: every other code reference to a `CMD_` or `MSG_` literal. These are
  the network layer's reply routers (a `repz cmpsb` or byte loop against the
  literal), its error tables and the request constructors that store a name
  for later; a ref row says the name is in the client's vocabulary, not which
  of those it is.

Needs objdump (binutils). Takes a minute.
"""
import collections
import re
import struct
import subprocess
import sys

BASE = 0x400000
TEXT = (0x401000, 0x1117000)
SEND = 0x768E50
SETTERS = {
    0x768EA0: "text",
    0x768EC0: "text",
    0x768EE0: "number",
    0x768F00: "number",
    0x768F40: "number",
    0x768FA0: "raw",
}
# Setters that write fixed keys of their own (READ: 0x767150 pushes
# `svrtype` after `client`, 0x7671f0 pushes `pid` and `lang`), called through
# the builder's wrappers 0x768e80 and 0x768e90 or directly.
FIXED = {
    0x768E80: ["client:text", "svrtype:text"],
    0x767150: ["client:text", "svrtype:text"],
    0x768E90: ["pid:number", "lang:text"],
    0x7671F0: ["pid:number", "lang:text"],
}

exe = sys.argv[1]
mem = open(exe, "rb").read()


def string_at(va):
    off = va - BASE
    if not 0xD17000 <= off < 0xE8B000 + 0x3D4000:
        return None
    end = mem.find(b"\0", off)
    raw = mem[off:end]
    if 1 <= len(raw) < 80 and all(32 <= c < 127 for c in raw):
        return raw.decode()
    return None


asm = subprocess.run(
    ["objdump", "-D", "-b", "binary", "-m", "i386", f"--adjust-vma={BASE:#x}",
     f"--start-address={TEXT[0]:#x}", f"--stop-address={TEXT[1]:#x}", exe],
    capture_output=True, text=True, check=True).stdout

ORDER = []
INS = {}
for line in asm.splitlines():
    m = re.match(r"\s+([0-9a-f]+):\t(?:[0-9a-f]{2} )+\s*\t?(.*)$", line)
    if not m:
        continue
    a = int(m.group(1), 16)
    INS[a] = m.group(2).strip()
    ORDER.append(a)


def call_target(ins):
    m = re.match(r"call\s+0x([0-9a-f]+)$", ins)
    return int(m.group(1), 16) if m else None


def pushed_string(ins):
    m = re.match(r"(?:push|mov)\s+\$0x([0-9a-f]+)", ins)
    return string_at(int(m.group(1), 16)) if m else None


sends = collections.defaultdict(list)
send_sites = set()
for i, a in enumerate(ORDER):
    if call_target(INS[a]) != SEND:
        continue
    name = None
    for j in range(i - 1, max(i - 6, 0), -1):
        s = pushed_string(INS[ORDER[j]])
        if s and (s.startswith("CMD_") or s.startswith("MSG_")):
            name = s
            send_sites.add(ORDER[j])
            break
    if not name:
        continue
    keys = []
    j = i - 1
    while j > 0 and i - j < 600:
        ins = INS[ORDER[j]]
        if ins.startswith("ret") or ins == "int3" or call_target(ins) == SEND:
            break
        target = call_target(ins)
        if target in SETTERS:
            for k in range(j - 1, max(j - 8, 0), -1):
                s = pushed_string(INS[ORDER[k]])
                if s is not None:
                    keys.append(f"{s}:{SETTERS[target]}")
                    break
                if call_target(INS[ORDER[k]]) is not None:
                    break
        elif target in FIXED:
            keys.extend(reversed(FIXED[target]))
        j -= 1
    sends[name].append((a, list(reversed(keys))))

refs = collections.defaultdict(list)
for a in ORDER:
    if a in send_sites:
        continue
    for imm in re.findall(r"\$0x([0-9a-f]+)", INS[a]):
        s = string_at(int(imm, 16))
        if s and re.fullmatch(r"(CMD|MSG)_[A-Z0-9_]+", s):
            refs[s].append(a)
print("# PES 2010 client message table, read from pes2010.exe (not packed)")
print("# by tools/pes2010/message-table.py.")
print("# not packed) by tools/pes2010/message-table.py.")
print("#")
print("# send <name> <site> <key:shape>...   the client builds and sends this command")
print("# ref  <name> <site>...               any other code reference to the name")
print("#")
print("# READ: every row is a literal in the client's own code; see the tool's")
print("# header for what a send row's keys are and what a ref row is not.")
for name in sorted(sends):
    for site, keys in sends[name]:
        print(f"send {name} {site:#x} {' '.join(keys)}".rstrip())
for name in sorted(refs):
    print(f"ref  {name} {','.join(f'{a:#x}' for a in sorted(set(refs[name])))}")
