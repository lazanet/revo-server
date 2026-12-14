#!/usr/bin/env python3
"""Every command a PES 2011 client builds, with the keys it writes, and every
command name its code otherwise refers to, from its executable.

Usage: tools/pes2011/message-table.py <pes2011.exe> > corpus/pes2011/reference/message-table.txt

pes2011.exe is the disc's replacement executable, not packed, a normal PE: the
sections are mapped from the section table (virtual address to file offset),
not as a flat image the way PES 2010's is.

Two readings, both of literals in the client's own code (READ). Unlike PES
2010, whose builder takes the name last in one call that also sends, PES 2011's
request object (a key-value writer at +0x6c) is filled in steps:

- 0x541f60 clears it and writes `svrtype` (0x538ac0); 0x541f30 stores the
  command name (the pushed `.rdata` literal) and writes `client`
  (0x538d00); the caller then hands the object to its state machine
  (0x521760). So every command carries `client` and `svrtype`, and a command's
  keys are the setter calls between the clear and the name.
- the setters are 0x541f80 and 0x541fa0 (text; 0x5380b0 quotes it), 0x541fc0
  and 0x541fe0 (a number), 0x542000 and 0x542020 (a number with a second
  argument), 0x542040 (a string appended as is). Each key is the literal
  pushed in front of the call.
- ref: every other code reference to a `CMD_` or `MSG_` literal.

Needs objdump (binutils). Takes a few minutes.
"""
import collections
import re
import struct
import subprocess
import sys

SECTIONS = [  # (virtual address, size, file offset), from objdump -h
    (0x401000, 0xEBCD14, 0x400),
    (0x12C0000, 0x20BA24, 0xEBF200),
    (0x14CC000, 0x145000, 0x10CAE00),
]
TEXT = (0x401000, 0x12BDD14)
CLEAR = 0x541F60
NAME = 0x541F30
SETTERS = {
    0x541F80: "text",
    0x541FA0: "text",
    0x541FC0: "number",
    0x541FE0: "number",
    0x542000: "number2",
    0x542020: "number2",
    0x542040: "raw",
}
FIXED = ["client:text", "svrtype:text"]

exe = sys.argv[1]
mem = open(exe, "rb").read()


def string_at(va):
    for base, size, off in SECTIONS[1:]:
        if base <= va < base + size:
            o = off + va - base
            end = mem.find(b"\0", o)
            raw = mem[o:end]
            if 1 <= len(raw) < 80 and all(32 <= c < 127 for c in raw):
                return raw.decode()
            return None
    return None


asm = subprocess.run(
    ["objdump", "-d", "-m", "i386", f"--start-address={TEXT[0]:#x}", f"--stop-address={TEXT[1]:#x}", exe],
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
    if call_target(INS[a]) != NAME:
        continue
    name = None
    for j in range(i - 1, max(i - 4, 0), -1):
        s = pushed_string(INS[ORDER[j]])
        if s and (s.startswith("CMD_") or s.startswith("MSG_")):
            name = s
            send_sites.add(ORDER[j])
            break
    if not name:
        continue
    keys = []
    j = i - 1
    while j > 0 and i - j < 900:
        ins = INS[ORDER[j]]
        if ins.startswith("ret") or ins == "int3" or call_target(ins) in (CLEAR, NAME):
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
        j -= 1
    sends[name].append((a, FIXED + list(reversed(keys))))

refs = collections.defaultdict(list)
for a in ORDER:
    if a in send_sites:
        continue
    for imm in re.findall(r"\$0x([0-9a-f]+)", INS[a]):
        s = string_at(int(imm, 16))
        if s and re.fullmatch(r"(CMD|MSG)_[A-Z0-9_]+", s):
            refs[s].append(a)

print("# PES 2011 client message table, read from pes2011.exe (the disc's replacement")
print("# executable, not packed) by tools/pes2011/message-table.py.")
print("#")
print("# send <name> <site> <key:shape>...   the client builds this command")
print("# ref  <name> <site>...               any other code reference to the name")
print("#")
print("# READ: every row is a literal in the client's own code; see the tool's")
print("# header for what a send row's keys are and what a ref row is not.")
for name in sorted(sends):
    for site, keys in sends[name]:
        print(f"send {name} {site:#x} {' '.join(keys)}".rstrip())
for name in sorted(refs):
    print(f"ref  {name} {','.join(f'{a:#x}' for a in sorted(set(refs[name])))}")
