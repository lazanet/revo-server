#!/usr/bin/env python3
"""Recover PES 2013's per-command field tables from decompiled codec callers.

This is the client's own answer about its wire format, and it replaces guessing
from recorded traffic.

# How the client reads a reply

Nothing in this protocol is parsed by hand-written per-command code. There is one
read codec at `0xce5bc0` and one write codec at `0xce58e0`, and each command
hands the codec a descriptor array built on its own stack. The read codec walks
16-byte entries:

    [0] char*  field name, NULL terminates the array
    [1] u32    type code, 0-9, switched on to pick a reader
    [2] void*  destination
    [3] u32    destination size, checked against the type's minimum

The write codec walks 20-byte entries with the name in the same first slot.

The type codes are the switch arms of the read codec, each calling one typed
reader, and every reader writes `0x7b` when the field is absent or malformed:

    0 int8    1 uint8    2 int16   3 uint16  4 int32
    5 uint32  6 int64    7 float   8 text     9 text

Codes 8 and 9 are both text and differ only in where the value lands: 8 reads
into a fixed buffer of the size the entry gives, and 9 allocates, unquotes, and
calls `std::string::assign`. 9 was read as "bool" until a live trace showed
`svrtype`, `svraddr`, `url` and the four version fields all arriving under it;
`FUN_00ce5b10` settles it, and there is no boolean type in this codec.

# Why a decompiler and not a disassembler

`tools/pes2013-tables-asm.py` reads the same tables from a disassembly and
recovers 17 commands out of 197. The entries are built on the stack, slot by
slot, and a slot is often filled from a register whose value was computed
earlier. Tracking that is constant propagation, which is what a decompiler does
and what a regex over `objdump` output cannot.

Ghidra emits each slot as an assignment to a local named for its stack offset
(`uStack_30 = 0x140c470`), so the array is recoverable by sorting the offsets and
reading them four at a time. That is all this script does.

# What this does not give

The command each table belongs to. The client does not dispatch replies through
a string table - there is no (command name, handler) pair anywhere in its data
and no handler address is ever pushed beside a command literal - and walking
four levels of direct callers from a table reaches a command name for 8 tables
out of 128. The reply handler is reached through a function pointer, so the link
is made at runtime and is not in the image to be read.

Labelling by field-set overlap with captured traffic was tried and is not
trustworthy: it labels a two-field table `{ball_type, substitution}` as
`MSG_REQROOMLIST` because a small field set overlaps almost anything.

So the tables are emitted by the address of the function that builds them. The
fields and their types are what the client reads, which is the part that was
being guessed; which command carries them still has to be settled per table.

Usage: pes2013-codec-tables.py <sites.c> <dump> [owners.json] [base]
"""
import json
import re
import struct
import sys

READ_CODEC = "FUN_00ce5bc0"
WRITE_CODEC = "FUN_00ce58e0"

# The read codec's switch arms, in order, each naming the reader it calls.
READ_TYPES = {
    0: "int8", 1: "uint8", 2: "int16", 3: "uint16", 4: "int32",
    5: "uint32", 6: "int64", 7: "float", 8: "text", 9: "text",
}
# The destination size the codec demands before it will run each reader. A run of
# slots that fails this is not a descriptor array.
# Type 9 reads into a `std::string`, which the codec allocates, so its entry
# carries no buffer size and the switch arm has no size guard. Demanding one
# truncated every table at its first text field.
READ_MIN = {0: 1, 1: 1, 2: 2, 3: 2, 4: 4, 5: 4, 6: 8, 7: 4, 8: 1, 9: 0}
WRITE_TYPES = {0: "number", 1: "number", 2: "text", 3: "text"}

FUNC = re.compile(r"^// ==== (0x[0-9a-f]+)\s+(\S+)", re.M)
# `uStack_30`, `puStack_28`, `auStack_34`, `local_30` - the suffix is the offset.
LOCAL = re.compile(r"\b(?:[a-z]{0,3}Stack_|local_)([0-9a-f]+)\b")
ASSIGN = re.compile(r"^\s*((?:[a-z]{0,3}Stack_|local_)[0-9a-f]+)\s*=\s*([^;]+);")
NAME = re.compile(r"^[A-Za-z][A-Za-z0-9_\[\].]{1,40}$")


def literals(data, base):
    out = {}
    for m in re.finditer(rb"[\x20-\x7e]{1,64}\x00", data):
        out[base + m.start()] = m.group()[:-1].decode("ascii")
    return out


def offset_of(var):
    return int(LOCAL.search(var).group(1), 16)


def slots_of(body):
    """Stack offset -> the constant assigned to it, where one was."""
    out = {}
    for line in body.splitlines():
        m = ASSIGN.match(line)
        if not m:
            continue
        var, value = m.group(1), m.group(2).strip()
        if not LOCAL.search(var):
            continue
        if re.fullmatch(r"0x[0-9a-f]+", value):
            out[offset_of(var)] = int(value, 16)
        elif re.fullmatch(r"\d+", value):
            out[offset_of(var)] = int(value)
        elif (literal := re.fullmatch(r'"([^"]*)"', value)):
            # Analysed properly, the decompiler prints the field name itself
            # rather than the address of it. Seeded bounds gave the pointer, and
            # taking only pointers is why this found nothing on a good decompile.
            out[offset_of(var)] = literal.group(1)
        else:
            # A destination pointer or anything else the decompiler kept as an
            # expression. Present, but not a constant.
            out[offset_of(var)] = None
    return out


def entry_at(slots, off, lits, types, min_size):
    """One descriptor entry read downward from `off`, or None.

    The entry is `[name, type, dest, size]` at descending stack offsets. `dest`
    is skipped: it is a pointer the decompiler keeps as an expression, and
    nothing about the wire format depends on where the value lands.
    """
    name_ptr = slots.get(off)
    if isinstance(name_ptr, str):
        text = name_ptr
    elif isinstance(name_ptr, int) and name_ptr != 0:
        text = lits.get(name_ptr)
    else:
        return None
    if not text or not NAME.match(text):
        return None
    type_code = slots.get(off - 4)
    if type_code not in types:
        return None
    if min_size is not None:
        size = slots.get(off - 12)
        if not isinstance(size, int) or size < min_size[type_code]:
            return None
    return text, types[type_code]


def tables(slots, stride, lits, types, min_size):
    """Every descriptor run in one function's stack frame.

    The codec is `__thiscall` and takes the array in ECX, which the decompiler
    does not recover, so there is no call argument to start from. The runs are
    found in the frame instead: an entry whose predecessor one stride up is not
    also an entry starts a table, and the table ends where the next entry fails
    to parse. Requiring the type code and the destination size to agree is what
    keeps unrelated locals from reading as a table.
    """
    found = []
    for off in sorted(slots, reverse=True):
        if not entry_at(slots, off, lits, types, min_size):
            continue
        if entry_at(slots, off + stride, lits, types, min_size):
            continue  # mid-run
        run, at = [], off
        while True:
            entry = entry_at(slots, at, lits, types, min_size)
            if not entry or len(run) > 200:
                break
            run.append(entry)
            at -= stride
        found.extend(run)
    return found


def main():
    if len(sys.argv) < 3:
        raise SystemExit(__doc__.strip().splitlines()[-1])
    src, dump = sys.argv[1], sys.argv[2]
    rest = sys.argv[3:]
    owners_path = rest[0] if rest and not rest[0].startswith("0x") else None
    base = int(rest[-1], 0) if rest and rest[-1].startswith("0x") else 0x400000

    lits = literals(open(dump, "rb").read(), base)
    owners = json.load(open(owners_path)) if owners_path else {}

    text = open(src).read()
    bounds = [(m.group(1), m.start()) for m in FUNC.finditer(text)]
    by_function = {}
    for i, (addr, start) in enumerate(bounds):
        end = bounds[i + 1][1] if i + 1 < len(bounds) else len(text)
        body = text[start:end]
        slots = slots_of(body)
        # Which codec this function calls says which stride to look for, and
        # stops a frame being read as both kinds of table at once.
        reads, sends = [], []
        if READ_CODEC in body:
            reads = tables(slots, 16, lits, READ_TYPES, READ_MIN)
        if WRITE_CODEC in body:
            sends = tables(slots, 20, lits, WRITE_TYPES, None)
        if reads or sends:
            by_function[addr] = {"reads": reads, "sends": sends}

    schema = {}
    for addr, found in by_function.items():
        for command in owners.get(addr, []):
            entry = schema.setdefault(command, {"reads": {}, "sends": {}})
            for field, kind in found["reads"]:
                entry["reads"].setdefault(field, kind)
            for field, kind in found["sends"]:
                entry["sends"].setdefault(field, kind)

    total = sum(len(t["reads"]) + len(t["sends"]) for t in by_function.values())
    print("# PES 2013 field tables, read from the client's own codecs.")
    print("# Generated by tools/pes2013-codec-tables.py. See its docstring, which")
    print("# says what these are evidence of and what they are not.")
    print(f"# {len(by_function)} descriptor arrays, {total} typed fields.")
    print("#")
    print("# Keyed by the address of the function that builds the table, because")
    print("# the command it serves is not statically recoverable. Fields are in")
    print("# the order the codec reads them, which is the order they are declared")
    print("# and not necessarily the order they appear on the wire.")
    for addr in sorted(by_function, key=lambda a: int(a, 16)):
        found = by_function[addr]
        named = owners.get(addr)
        print(f"\n{addr}" + (f"  {' '.join(named)}" if named else ""))
        for section in ("sends", "reads"):
            if not found[section]:
                continue
            print(f"  {section}:")
            for field, kind in found[section]:
                print(f"    {field}:{kind}")


if __name__ == "__main__":
    main()
