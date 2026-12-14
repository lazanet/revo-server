#!/usr/bin/env python3
"""Every command a PES 2012 client builds, with the keys it writes, from a
`dump_image` of the running client (tools/dnshook, flat: byte 0 is 0x400000).

Usage: tools/pes2012/message-table.py <pes2012.dump> > corpus/pes2012/reference/message-table.txt

Unlike PES 2011's executable, this one is packed, so the code is read from the
dump. The request writer is the object whose methods the code calls on the
object at [esi+0x288]: one call stores the command name (the pushed `CMD_` or
`MSG_` literal, the only argument), and the calls before it, back to the
previous name or the end of the previous function, are the key setters, each
called with the key literal pushed last (first argument). A setter is named by
its address; Setter addresses map to a shape in SETTERS.

READ: every row is a literal in the client's own code. A `ref` row is any other
code reference to a command name.
"""
import collections
import re
import subprocess
import sys

BASE = 0x400000
dump = sys.argv[1]
mem = open(dump, "rb").read()
# Writer methods on the request (their bodies add 0x6c to this and forward to
# the key-value writer): two take (key, value, flag) and store text, the c-string
# and the std::string forms (0x545f10, 0x545f30); two take (key, value) and store
# a number (0x545f50, 0x545f70); 0x545fd0 stores a string as is. READ from their
# code and from CMD_GET_SVRLIST, whose timeout is a number and svrtype and lang
# are text; whether 0x545f50 and 0x545f70 differ in width is not read.
SETTERS = {0x545f10: "text", 0x545f30: "text", 0x545f50: "number", 0x545f70: "number", 0x545fd0: "raw"}
TEXT_START, TEXT_END = 0x401000, 0x1411000
RDATA = (0x1418000, 0x1600000)


def string_at(va):
    if not RDATA[0] <= va < RDATA[1]:
        return None
    o = va - BASE
    end = mem.find(b"\0", o)
    raw = mem[o:end]
    if 1 <= len(raw) < 80 and all(32 <= c < 127 for c in raw):
        return raw.decode()
    return None


open("/tmp/p12-text.bin", "wb").write(mem[TEXT_START - BASE:TEXT_END - BASE])
asm = subprocess.run(
    ["objdump", "-D", "-b", "binary", "-m", "i386", "-M", "intel", f"--adjust-vma={TEXT_START:#x}", "/tmp/p12-text.bin"],
    capture_output=True, text=True, check=True).stdout
ORDER, INS = [], {}
for line in asm.splitlines():
    m = re.match(r"\s+([0-9a-f]+):\t(?:[0-9a-f]{2} )+\s*\t?(.*)$", line)
    if m:
        a = int(m.group(1), 16)
        INS[a] = m.group(2).strip()
        ORDER.append(a)


def call_target(ins):
    m = re.match(r"call\s+0x([0-9a-f]+)$", ins)
    return int(m.group(1), 16) if m else None


def pushed(ins):
    m = re.match(r"push\s+0x([0-9a-f]+)$", ins)
    return int(m.group(1), 16) if m else None


def pushed_string(ins):
    v = pushed(ins)
    return string_at(v) if v is not None else None


# The name-storing function: the callee right after `push <CMD literal>`
# (with `mov ecx, reg` between), the most common one.
cands = collections.Counter()
for i, a in enumerate(ORDER):
    s = pushed_string(INS[a])
    if s and re.fullmatch(r"(CMD|MSG)_[A-Z0-9_]+", s):
        for j in range(i + 1, min(i + 4, len(ORDER))):
            t = call_target(INS[ORDER[j]])
            if t:
                cands[t] += 1
                break
NAME = cands.most_common(1)[0][0]
print(f"# name-storing function {NAME:#x} ({cands[NAME]} sites)", file=sys.stderr)

sends = collections.defaultdict(list)
send_sites = set()
for i, a in enumerate(ORDER):
    s = pushed_string(INS[a])
    if not (s and re.fullmatch(r"(CMD|MSG)_[A-Z0-9_]+", s)):
        continue
    k = None
    for j in range(i + 1, min(i + 4, len(ORDER))):
        if call_target(INS[ORDER[j]]):
            k = j
            break
    if k is None or call_target(INS[ORDER[k]]) != NAME:
        continue
    send_sites.add(a)
    keys = []
    j = i - 1
    while j > 0 and i - j < 300:
        ins = INS[ORDER[j]]
        if ins.startswith("ret") or ins == "int3" or call_target(ins) == NAME:
            break
        t = call_target(ins)
        if t:
            # arguments are pushed right to left; the key is the last push
            # before `mov ecx, edi` / `lea ecx`, so scan back for a string push.
            args = []
            for q in range(j - 1, max(j - 8, 0), -1):
                p = INS[ORDER[q]]
                if call_target(p) or p.startswith("ret"):
                    break
                v = pushed(p)
                if v is not None:
                    args.append(v)
            key = None
            for v in reversed(args):
                if string_at(v) is not None and not re.fullmatch(r"(CMD|MSG)_.*", string_at(v)):
                    key = string_at(v)
            if key and t in SETTERS and re.fullmatch(r"[A-Za-z0-9_]+", key):
                keys.append(f"{key}:{SETTERS[t]}")
        j -= 1
    sends[s].append((a, list(reversed(keys))))

refs = collections.defaultdict(list)
for a in ORDER:
    if a in send_sites:
        continue
    v = pushed(INS[a])
    if v is None:
        m = re.search(r"0x([0-9a-f]{7})", INS[a])
        v = int(m.group(1), 16) if m else None
    s = string_at(v) if v else None
    if s and re.fullmatch(r"(CMD|MSG)_[A-Z0-9_]+", s):
        refs[s].append(a)

print("# PES 2012 client message table, read from a dump_image of the running client")
print("# by tools/pes2012/message-table.py.")
print("#")
print("# send <name> <site> <key:shape>...   the client builds this command; `client` is added by")
print("#                                     the sender and is not listed")
print("# ref  <name> <site>...               any other code reference to the name")
print("#")
print("# READ: every row is a literal in the client's own code.")
for name in sorted(sends):
    for site, keys in sends[name]:
        print(f"send {name} {site:#x} {' '.join(keys)}".rstrip())
for name in sorted(refs):
    print(f"ref  {name} {','.join(f'{a:#x}' for a in sorted(set(refs[name])))}")
