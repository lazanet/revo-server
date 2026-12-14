#!/usr/bin/env python3
"""Read PES 2013's whole command vocabulary out of a memory dump.

The file on disk is packed - `.text` entropy 8.00 - so nothing in it can be
cross-referenced. A dump of the running process has the same `.rdata` strings
and real code, and there every field name has references. See
`docs/pes2017-command-schema.md` for the same job on the other two titles.

The method, which is the one the binary's own shape suggests:

  * every command name is a NUL-terminated string in `.rdata`;
  * the codec that handles a command pushes that name as an immediate;
  * the function containing that push also pushes its field names, and calls
    one of two setters for each - text or number.

So: find the push, walk out to the enclosing function, and collect every other
`.rdata` string the function pushes, tagged by which setter follows it.

Function bounds come from the `int3` padding MSVC puts between functions, which
is checked rather than assumed: a run of `0xcc` of three or more.
"""
import re
import struct
import sys
from collections import defaultdict

BASE = 0x400000
# Which helper a field name is handed to says which side of the exchange it is
# on and what type it has. Every one of these was read from its own decompiled
# body rather than inferred from the fields that reach it:
#
#   0x589740, 0x589760, 0x589780  thin wrappers that write into `[this+0x6c]`,
#                                 the message being built - so the client
#                                 *sends* these
#   0x587a00, 0x587c10, 0x588580  the writers themselves, called directly too
#   0x00ce5140, 0x00ce5660        both call `FUN_00ce4e30(*(this+8), name)`,
#                                 which looks a name up in a received document,
#                                 then unquote it or parse it as an integer -
#                                 so the client *reads* these
WRITERS = {
    0x589740: "text",
    0x589760: "text",
    0x589780: "number",
    0x587A00: "text",
    0x587C10: "number",
    0x588580: "text",
}
# The whole reader family, every one of them a wrapper around the same name
# lookup and each typed from its own decompiled body: what it parses the value
# with, and what it range-checks it against.
# A descriptor table entry is {name, type_code, destination, size}, walked by
# `FUN_00ce5bc0`, whose switch on the type code is the whole map: 0 to 7 hand
# the value to one of the numeric readers (signed and unsigned 8, 16 and 32,
# then float), and 8 and 9 to the two string readers. Read from that switch.
TYPE_CODES = {n: "number" for n in range(8)}
TYPE_CODES.update({8: "text", 9: "text"})
# What the table is handed to says which direction it is: `FUN_00ce5bc0` reads
# a received document through it, `FUN_00ce58e0` publishes through it.
TABLE_READER = 0xCE5BC0
# How many commands may share one decoder before its fields stop meaning
# anything about a particular command.
SHARED_LIMIT = 48
TABLE_WRITER = 0xCE58E0

READERS = {
    0xCE5140: "text",    # unquotes and keeps the string
    0xCE5B10: "text",    # the same, into a buffer it allocates
    0xCE5280: "number",  # float
    0xCE5310: "number",  # unsigned 32
    0xCE53C0: "number",  # unsigned 8, range-checked against 0x100
    0xCE5460: "number",  # signed 8
    0xCE5500: "number",  # unsigned 16, range-checked against 0x10000
    0xCE55B0: "number",  # signed 16
    0xCE5660: "number",  # signed 32
    0xCE5BC0: "record",  # walks a descriptor table, dispatching by type code
}
SETTERS = {**{k: ("sends", v) for k, v in WRITERS.items()},
           **{k: ("reads", v) for k, v in READERS.items()}}


def sections(d):
    pe = struct.unpack("<I", d[0x3C:0x40])[0]
    nsec = struct.unpack("<H", d[pe + 6 : pe + 8])[0]
    opt = struct.unpack("<H", d[pe + 20 : pe + 22])[0]
    out = {}
    for i in range(nsec):
        o = pe + 24 + opt + i * 40
        name = d[o : o + 8].rstrip(b"\0").decode("latin1")
        va, vsize = struct.unpack("<II", d[o + 12 : o + 20])
        out[name] = (BASE + va, vsize)
    return out


def string_at(d, va):
    o = va - BASE
    if o < 0 or o >= len(d):
        return None
    end = d.find(b"\0", o)
    if end < 0 or end - o > 64:
        return None
    s = d[o:end]
    if not s or not all(0x20 <= c < 0x7F for c in s):
        return None
    return s.decode("latin1")


def function_bounds(d, va, text_lo, text_hi):
    """The `int3` run before and after, which is how MSVC separates functions."""
    o = va - BASE
    start = o
    while start > text_lo - BASE:
        if d[start - 1] == 0xCC and d[start - 2] == 0xCC and d[start - 3] == 0xCC:
            break
        start -= 1
    end = o
    limit = text_hi - BASE
    while end < limit - 3:
        if d[end] == 0xCC and d[end + 1] == 0xCC and d[end + 2] == 0xCC:
            break
        end += 1
    return BASE + start, BASE + end


def table_kind(d, at, hi, table_calls):
    """Type a field written into a descriptor table rather than pushed.

    The entry is laid out `{name, type_code, ...}`, so the type is the next
    immediate stored after the name, and the direction is whichever of the two
    table routines the function hands the table to.
    """
    code = None
    for step in range(at + 5, min(at + 24, hi)):
        o = step - BASE
        if d[o] != 0xC7:
            continue
        modrm = d[o + 1]
        if (modrm >> 3) & 7 or modrm >> 6 == 3:
            continue
        mod, rm = modrm >> 6, modrm & 7
        imm = o + 2 + (1 if rm == 4 else 0) + (1 if mod == 1 else (4 if mod == 2 else 0))
        value = struct.unpack("<I", d[imm : imm + 4])[0]
        if value in TYPE_CODES:
            code = value
        break
    side = None
    for step in range(at, min(at + 0x400, hi)):
        if step in table_calls:
            side = table_calls[step]
            break
    if side is None:
        return None
    # The publish table carries no type code - the writer it is handed to
    # implies the type - so a field can have a side and no type.
    return (side, TYPE_CODES[code]) if code is not None else (side, None)


def write_rust(schema, out_path):
    """Emit the reply fields as a table the server can answer from.

    Only what the client *reads* goes in: a request field is the client's to
    send. `record` fields are left out - a nested document cannot be stood in
    for by a scalar, and sending one where the client unpacks bytes is how this
    protocol family crashes clients.
    """
    rows = []
    for command in sorted(schema):
        fields = [
            (f, k[1])
            for f, k in sorted(schema[command].items())
            if k and k[0] == "reads" and k[1] in ("text", "number")
        ]
        if fields:
            rows.append((command, fields))
    with open(out_path, "w") as fh:
        fh.write("//! What a PES 2013 client reads out of each command's reply.\n")
        fh.write("//!\n")
        fh.write("//! Generated by `tools/pes2013-command-schema.py`; do not edit by hand.\n")
        fh.write("//! Every name and type is **observed**, from the client's own decoder in\n")
        fh.write("//! a memory dump: a field's type is which of the typed readers fetches\n")
        fh.write("//! it. Nested documents are left out, because a scalar cannot stand in\n")
        fh.write("//! for one. See `docs/pes2017-command-schema.md`.\n\n")
        fh.write("/// Whether the client converts a field or reads it as it arrives.\n")
        fh.write("#[derive(Debug, Clone, Copy, PartialEq, Eq)]\n")
        fh.write("pub enum FieldType {\n    Text,\n    Number,\n}\n\n")
        fh.write("/// Reply fields per command, sorted by command so a lookup can bisect.\n")
        fh.write("pub const REPLY_FIELDS: &[(&str, &[(&str, FieldType)])] = &[\n")
        for command, fields in rows:
            fh.write(f'    ("{command}", &[\n')
            for field, kind in fields:
                variant = "Text" if kind == "text" else "Number"
                fh.write(f'        ("{field}", FieldType::{variant}),\n')
            fh.write("    ]),\n")
        fh.write("];\n\n")
        fh.write("/// The reply fields for a command, or an empty slice if none are known.\n")
        fh.write("pub fn reply_fields(command: &str) -> &'static [(&'static str, FieldType)] {\n")
        fh.write("    match REPLY_FIELDS.binary_search_by(|(name, _)| (*name).cmp(command)) {\n")
        fh.write("        Ok(at) => REPLY_FIELDS[at].1,\n")
        fh.write("        Err(_) => &[],\n")
        fh.write("    }\n}\n")
    print(f"{len(rows)} commands with reply fields -> {out_path}")


def main(path, out_path):
    d = open(path, "rb").read()
    secs = sections(d)
    text_lo, text_size = secs[".text"]
    text_hi = text_lo + text_size
    rdata_lo, rdata_size = secs[".rdata"]
    rdata_hi = rdata_lo + rdata_size

    # Every reference to a pointer into .rdata, by where it was made. Two
    # encodings carry them: `push imm32`, and the `mov r/m32, imm32` that builds
    # a descriptor array on the stack. Reading only the first finds no fields at
    # all for a command whose codec fills a table instead of pushing arguments.
    def references():
        """`push imm32`, and the `mov r/m32, imm32` forms MSVC emits.

        The displacement size is decoded rather than guessed, because a
        mis-sized one reads the immediate from the wrong offset and invents
        references that are not there.
        """
        window = d[: text_hi - BASE]
        for m in re.finditer(rb"\x68(....)", window, re.DOTALL):
            yield BASE + m.start(), struct.unpack("<I", m.group(1))[0]
        # C7 /0: the ModRM's reg field must be zero, or this is a different
        # instruction entirely.
        for m in re.finditer(rb"\xc7", window):
            i = m.start()
            if i + 2 >= len(window):
                continue
            modrm = window[i + 1]
            if (modrm >> 3) & 7:
                continue
            mod, rm = modrm >> 6, modrm & 7
            if mod == 3:
                continue
            at = i + 2
            if rm == 4:  # a SIB byte follows
                at += 1
            if mod == 1:
                at += 1
            elif mod == 2 or (mod == 0 and rm == 5):
                at += 4
            if at + 4 > len(window):
                continue
            yield BASE + i, struct.unpack("<I", window[at : at + 4])[0]

    pushes = []
    for at, va in references():
        if at < text_lo:
            continue
        if rdata_lo <= va < rdata_hi:
            pushes.append((at, va))
    pushes.sort()

    # Calls to the two setters, so a name can be typed by what follows it.
    calls = {}
    table_calls = {}
    callgraph = {}
    for m in re.finditer(rb"\xe8(....)", d[: text_hi - BASE], re.DOTALL):
        at = BASE + m.start()
        if at < text_lo:
            continue
        rel = struct.unpack("<i", m.group(1))[0]
        target = at + 5 + rel
        if target in SETTERS:
            calls[at] = SETTERS[target]
        if target == TABLE_READER:
            table_calls[at] = "reads"
        elif target == TABLE_WRITER:
            table_calls[at] = "sends"
        callgraph.setdefault(target, set()).add(at)

    # Group every reference by the function it sits in, so a function can be
    # asked what it is about rather than each site guessed at individually.
    bounds_cache = {}

    def enclosing(at):
        for lo, hi in bounds_cache.values():
            if lo <= at < hi:
                return lo
        lo, hi = function_bounds(d, at, text_lo, text_hi)
        bounds_cache[lo] = (lo, hi)
        return lo

    per_function = defaultdict(lambda: {"commands": [], "fields": []})
    for at, va in pushes:
        s = string_at(d, va)
        if not s:
            continue
        fn = enclosing(at)
        lo, hi = bounds_cache[fn]
        if hi - lo > 0x4000:
            continue  # a dispatcher, not a codec
        if (s.startswith("CMD_") or s.startswith("MSG_")) and s == s.upper():
            per_function[fn]["commands"].append((at, s))
        elif re.fullmatch(r"[a-z][a-z0-9_]{1,31}", s):
            kind = None
            for step in range(at + 5, min(at + 96, hi)):
                if step in calls:
                    kind = calls[step]
                    break
            if kind is None:
                kind = table_kind(d, at, hi, table_calls)
            per_function[fn]["fields"].append((at, s, kind))

    # A function that names commands owns its fields; each goes to the nearest.
    schema = defaultdict(dict)
    orphans = []
    for fn, entry in per_function.items():
        named = entry["commands"]
        if not named:
            if entry["fields"]:
                orphans.append(fn)
            continue
        for at, field, kind in entry["fields"]:
            owner = min(named, key=lambda c: abs(c[0] - at))[1]
            schema[owner].setdefault(field, kind)
        for _, name in named:
            schema.setdefault(name, {})

    # A decoder names no command, so it is attributed through the call graph.
    # Commands share parsers - that is what a generic decoder is for - so its
    # fields go to *every* command that reaches it, not only to an unambiguous
    # one. In a key-value protocol a field the client does not read for this
    # command is ignored, while a field it does read and never receives is
    # silence, and silence is the failure this family cannot diagnose. Over-
    # including is therefore the cheap direction.
    #
    # A decoder reached by more commands than `SHARED_LIMIT` is skipped, because
    # at that point it is the protocol's own envelope reader and says nothing
    # about any one command.
    def commands_of(fn):
        return {name for _, name in per_function.get(fn, {"commands": []})["commands"]}

    for fn in orphans:
        reached = set()
        for caller in {enclosing(site) for site in callgraph.get(fn, ())}:
            named = commands_of(caller)
            reached |= named
            if not named:
                for outer in {enclosing(x) for x in callgraph.get(caller, ())}:
                    reached |= commands_of(outer)
        if not reached or len(reached) > SHARED_LIMIT:
            continue
        for owner in reached:
            for _, field, kind in per_function[fn]["fields"]:
                schema[owner].setdefault(field, kind)

    schema = {k: v for k, v in schema.items() if v}

    with open(out_path, "w") as fh:
        fh.write("# PES 2013 command vocabulary, read from a memory dump.\n")
        fh.write("# Generated by tools/pes2013-command-schema.py.\n")
        fh.write("# `sends` is what the client writes onto the request, `reads`\n")
        fh.write("# what it takes out of the reply; see the helper table in the\n")
        fh.write("# tool. A field with no side had no helper call near it.\n")
        for name in sorted(schema):
            fh.write(f"\n{name}\n")
            for side in ("sends", "reads", None):
                named = [f for f, k in schema[name].items() if (k[0] if k else None) == side]
                if not named:
                    continue
                fh.write(f"  {side or 'unclassified'}:\n")
                for field in sorted(named):
                    kind = schema[name][field]
                    kind = schema[name][field]
                    suffix = f":{kind[1]}" if kind and kind[1] else ""
                    fh.write(f"    {field}{suffix}\n")

    if out_path.endswith(".rs"):
        write_rust(schema, out_path)

    typed = sum(1 for c in schema.values() for k in c.values() if k)
    total = sum(len(c) for c in schema.values())
    print(f"{len(schema)} commands, {total} fields, {typed} typed -> {out_path}")


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
