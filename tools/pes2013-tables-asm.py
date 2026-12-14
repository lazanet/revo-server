#!/usr/bin/env python3
"""Recover PES 2013's per-command field tables from a disassembly.

Same job and same layouts as `tools/pes2013-tables.py`, which reads the two
shared codecs' structures directly out of the dump's bytes. That version misses
most tables because a slot is often filled from a register rather than with an
immediate, and a byte scan cannot see what the register held. This one walks a
real disassembly and carries a small constant table per register, which is what
makes the entries resolvable.

Feed it `objdump -D -b binary -m i386 -M intel --adjust-vma=0x400000` over
`.text`. See `tools/pes2013-tables.py` for what the two codecs do; nothing about
the layouts is repeated here.
"""
import re
import struct
import sys
from collections import defaultdict

BASE = 0x400000
READ_TYPES = {n: ("number" if n < 8 else "text") for n in range(10)}
READ_MIN_SIZE = {0: 1, 1: 1, 2: 2, 3: 2, 4: 4, 5: 4, 6: 8, 7: 4, 8: 1, 9: 1}
WRITE_TYPES = {0: "number", 1: "number", 2: "text", 3: "text"}

LINE = re.compile(r"^\s*([0-9a-f]+):\t([0-9a-f ]+)\t(\S+)\s*(.*)$")
SLOT = re.compile(r"^DWORD PTR \[(esp|ebp)([+-]0x[0-9a-f]+)?\],(.+)$")
CALLER_SAVED = {"eax", "ecx", "edx"}


def main(asm_path, dump_path, out_path):
    d = open(dump_path, "rb").read()

    def string_at(va, limit=48):
        o = va - BASE
        if not (0 <= o < len(d) - 1):
            return None
        end = d.find(b"\0", o)
        if end < 0 or end == o or end - o > limit:
            return None
        s = d[o:end]
        return s.decode("latin1") if all(0x20 <= c < 0x7F for c in s) else None

    ident_cache, cmd_cache = {}, {}

    def identifier(va):
        if va not in ident_cache:
            s = string_at(va, 32)
            ident_cache[va] = s if s and re.fullmatch(r"[a-z][a-z0-9_]{1,31}", s) else None
        return ident_cache[va]

    def command(va):
        if va not in cmd_cache:
            s = string_at(va, 48)
            cmd_cache[va] = s if s and re.fullmatch(r"(CMD|MSG)_[A-Z0-9_]+", s) else None
        return cmd_cache[va]

    functions = []          # (start, slots, commands, calls)
    slots, commands, calls = {}, set(), set()
    regs = {}
    int3_run = 0
    start = BASE

    def flush():
        if slots or commands:
            functions.append((start, slots, commands, calls))

    for line in open(asm_path, errors="ignore"):
        m = LINE.match(line)
        if not m:
            continue
        at, _, op, args = int(m.group(1), 16), m.group(2), m.group(3), m.group(4).strip()
        if op == "int3":
            int3_run += 1
            continue
        if int3_run >= 3:
            flush()
            slots, commands, calls, regs = {}, set(), set(), {}
            start = at
        int3_run = 0

        if op == "mov":
            s = SLOT.match(args)
            if s:
                disp = int(s.group(2), 16) if s.group(2) else 0
                src = s.group(3).strip()
                value = None
                if src.startswith("0x"):
                    value = int(src, 16)
                elif src in regs:
                    value = regs[src]
                if value is not None:
                    slots.setdefault((s.group(1), disp), value)
                continue
            dest, _, src = args.partition(",")
            dest, src = dest.strip(), src.strip()
            if re.fullmatch(r"e[a-z]{2}", dest):
                regs[dest] = int(src, 16) if src.startswith("0x") else regs.get(src)
                if regs[dest] is None:
                    regs.pop(dest, None)
            continue
        if op == "xor":
            dest, _, src = args.partition(",")
            if dest.strip() == src.strip() and re.fullmatch(r"e[a-z]{2}", dest.strip()):
                regs[dest.strip()] = 0
            continue
        if op == "push":
            if args.startswith("0x") and command(int(args, 16)):
                commands.add(command(int(args, 16)))
            continue
        if op == "call":
            target = args.split()[0]
            if re.fullmatch(r"0x[0-9a-f]+", target):
                calls.add(int(target, 16))
            for r in CALLER_SAVED:
                regs.pop(r, None)
            continue
        # Anything else that writes a register invalidates what was known.
        dest = args.partition(",")[0].strip()
        if re.fullmatch(r"e[a-z]{2}", dest):
            regs.pop(dest, None)
    flush()

    # A command name stored into a slot names the function just as a pushed one
    # does.
    for _, s, c, _ in functions:
        for value in s.values():
            if (name := command(value)):
                c.add(name)

    def runs(slots, stride, types, size_check):
        out = []
        for (base, disp), value in sorted(slots.items()):
            if not identifier(value):
                continue
            if (prev := slots.get((base, disp - stride))) is not None and identifier(prev):
                continue
            run, at = [], disp
            while True:
                name = slots.get((base, at))
                field = identifier(name) if name is not None else None
                code = slots.get((base, at + 4))
                if field is None or code not in types:
                    break
                if size_check and not size_check(code, slots.get((base, at + 12))):
                    break
                run.append((field, types[code]))
                at += stride
            if run:
                out.append(run)
        return out

    def read_size_ok(code, size):
        return size is not None and READ_MIN_SIZE[code] <= size <= 0x4000

    by_start = {f[0]: f for f in functions}
    callers = defaultdict(set)
    for fstart, _, _, cs in functions:
        for target in cs:
            callers[target].add(fstart)

    schema = defaultdict(lambda: {"sends": {}, "reads": {}})
    for fstart, s, cmds, _ in functions:
        reads = runs(s, 16, READ_TYPES, read_size_ok)
        sends = runs(s, 20, WRITE_TYPES, None)
        if not reads and not sends:
            continue
        owners = set(cmds)
        if not owners:
            # Commands share codecs by design, so a table-building helper's
            # fields go to every command that reaches it.
            for caller in callers.get(fstart, ()):
                owners |= by_start[caller][2] if caller in by_start else set()
        for owner in owners:
            for run in reads:
                for field, kind in run:
                    schema[owner]["reads"].setdefault(field, kind)
            for run in sends:
                for field, kind in run:
                    schema[owner]["sends"].setdefault(field, kind)

    with open(out_path, "w") as fh:
        fh.write("# PES 2013 field tables, recovered from the two shared codecs.\n")
        fh.write("# Generated by tools/pes2013-tables-asm.py.\n")
        for name in sorted(schema):
            fh.write(f"\n{name}\n")
            for side in ("sends", "reads"):
                if not schema[name][side]:
                    continue
                fh.write(f"  {side}:\n")
                for field in sorted(schema[name][side]):
                    fh.write(f"    {field}:{schema[name][side][field]}\n")
    sends = sum(len(v["sends"]) for v in schema.values())
    reads = sum(len(v["reads"]) for v in schema.values())
    print(f"{len(schema)} commands, {sends} sent fields, {reads} read fields -> {out_path}")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2], sys.argv[3])
