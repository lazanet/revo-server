#!/usr/bin/env python3
"""Read PES 2021's string enumerations, and which converter compares which member against each.

A reply field the client stores as text is often not free text: after decoding,
a converter turns it into a number by comparing it against a table of names,
and a value missing from the table becomes the default (often "no value" or
index 0). So a server that fills an enumerated field has to use one of the
table's spellings, and this reads the tables out of the binary.

The tables are not in the file's data. Each is an array of eight-byte slots in
an uninitialised section that a static initializer fills at start-up, one slot
at a time:

    lea  rcx,[rip+name]      ; the name, in .idata
    call INTERN              ; returns an interned pointer
    mov  [rip+slot],rax

then registers the array with a count. So the table is recovered by finding
every such store and grouping consecutive slots; a `lea r8,[rip+slot]` (the
registration) marks where one table ends and the next begins. Index is slot
order, which is the enumeration's value.

Each table has a getter, `mov eax,ecx; lea rcx,[rip+table]; lea rax,[rcx+rax*8];
ret` (index to name), and a converter that loops over the getter to turn a
member back into its index. `--converters` lists every function that calls a
getter, the member it compared (the last `lea rdx,[reg+off]` before the loop),
and the table. Tie a member offset to a reply key with
`tools/pes2021-decoder-nesting.py`, which prints the offset each string key is
stored at; a converter's members are that decoder's offsets less the base of
the record the converter was handed.

    pes2021-enum-tables.py <PES2021.exe>
    pes2021-enum-tables.py <PES2021.exe> --converters

OBSERVED: the tables and their order, and which getter each converter calls on
which member. INFERRED, per field: that a converter serves a given command's
reply, which rests on the member offsets matching that command's decoder.
Getter calls with a YES/NO table are left out of `--converters`; there are
hundreds and they carry nothing a field name does not already say.
"""
import bisect
import importlib.util
import os
import re
import struct
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("schema21", os.path.join(HERE, "pes2021-command-schema.py"))
schema21 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(schema21)

# Returns the interned pointer each table slot holds. OBSERVED at every
# initializer read (for example 0x14021c844, which fills the online-mode table).
INTERN = 0x003D2990


def tables(img):
    """RVA of each table's first slot -> its names in index order."""
    _, va, _, raw, rs = img.section(".text")
    blob = img.data[raw : raw + rs]
    slots = {}
    store = re.compile(rb"\x48\x89\x05(....)", re.S)
    for m in re.finditer(rb"\x48\x8d\x0d(....)\xe8(....)", blob, re.S):
        i = m.start()
        name_rva = va + i + 7 + struct.unpack("<i", m.group(1))[0]
        if va + i + 12 + struct.unpack("<i", m.group(2))[0] != INTERN:
            continue
        # The first slot of a table is stored after the registration's
        # argument setup, so the store is not always the next instruction.
        mv = store.search(blob, m.end(), m.end() + 0x80)
        if not mv:
            continue
        slot = va + mv.end() + struct.unpack("<i", mv.group(1))[0]
        name = img.string(name_rva, 96)
        if name is not None:
            slots[slot] = name
    starts = set()
    for m in re.finditer(rb"\x4c\x8d\x05(....)", blob, re.S):
        t = va + m.end() + struct.unpack("<i", m.group(1))[0]
        if t in slots:
            starts.add(t)
    out = {}
    current = []
    for slot in sorted(slots):
        if current and (slot - current[-1] != 8 or slot in starts):
            out[current[0]] = [slots[s] for s in current]
            current = []
        current.append(slot)
    if current:
        out[current[0]] = [slots[s] for s in current]
    return {k: v for k, v in out.items() if len(v) >= 2}


def converters(img, tabs):
    """Function range -> [(call rva, member operand, table rva)]."""
    fns = schema21.functions(img)
    starts = [f[0] for f in fns]

    def containing(rva):
        i = bisect.bisect_right(starts, rva) - 1
        return fns[i] if i >= 0 and fns[i][0] <= rva < fns[i][1] else None

    _, va, _, raw, rs = img.section(".text")
    blob = img.data[raw : raw + rs]
    getters = {}
    for m in re.finditer(rb"\x8b\xc1\x48\x8d\x0d(....)", blob, re.S):
        table = va + m.start() + 9 + struct.unpack("<i", m.group(1))[0]
        if table in tabs:
            getters[va + m.start()] = table
    sites = {}
    for m in re.finditer(rb"\xe8(....)", blob, re.S):
        at = va + m.start()
        target = at + 5 + struct.unpack("<i", m.group(1))[0]
        if target in getters:
            f = containing(at)
            if f:
                sites.setdefault(f, {})[at] = getters[target]
    out = {}
    for f in sorted(sites):
        proc = subprocess.run(
            [
                "objdump", "-d", "-M", "intel", "--no-show-raw-insn",
                "--start-address=%#x" % (img.base + f[0]),
                "--stop-address=%#x" % (img.base + f[1]),
                img.path,
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        member = None
        rows = []
        for line in proc.stdout.splitlines():
            m = re.match(r"^\s*([0-9a-f]+):\t(\S+)\s*(.*)$", line)
            if not m:
                continue
            at = int(m.group(1), 16) - img.base
            mnem, ops = m.group(2), m.group(3)
            if mnem == "lea" and ops.startswith("rdx,[") and "rip" not in ops and "rsp" not in ops:
                member = ops[4:]
            if at in sites[f]:
                rows.append((at, member, sites[f][at]))
        out[f] = rows
    return out


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    img = schema21.Image(sys.argv[1])
    tabs = tables(img)
    if "--converters" not in sys.argv[2:]:
        for rva, names in sorted(tabs.items()):
            print(f"{img.base + rva:#x}  " + " ".join(f"{i}:{n}" for i, n in enumerate(names)))
        return
    for f, rows in converters(img, tabs).items():
        shown = [r for r in rows if tabs[r[2]][:2] != ["NO", "YES"]]
        if not shown:
            continue
        print(f"== converter {img.base + f[0]:#x}-{img.base + f[1]:#x}")
        seen = set()
        for at, member, table in shown:
            if (member, table) in seen:
                continue
            seen.add((member, table))
            names = tabs[table]
            listing = " ".join(f"{i}:{n}" for i, n in enumerate(names[:24]))
            more = f" (+{len(names) - 24})" if len(names) > 24 else ""
            print(f"  {img.base + at:#x}  member {member or '?':<14} table {img.base + table:#x}  {listing}{more}")


if __name__ == "__main__":
    main()
