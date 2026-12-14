#!/usr/bin/env python3
"""Read which reply field sits inside which record or list, out of PES 2021.

`pes2021-command-schema.py` lists every reply field of a command, flat. A
reply is a MessagePack map whose values can be maps and arrays of maps, and a
server that puts a field at the wrong depth sends a field the client never
reads, with no error on either side. This reads the depth from the decoder.

The generated `Cmd<Name>Result` decoder walks the incoming map in a loop and
compares each key; a value that is itself a map is re-parsed by
`msgpack_unpack_map` (`MAP_UNPACK`) and walked by another loop inside the
first, and an array of maps is a loop over the elements with the map walk
inside it. So the number of backward-branch loops enclosing a key's comparison
is its depth: a record's keys sit one loop deeper than the record's own key, a
list's element keys two deeper (the array walk, then the element's map). This
is the method `clan-decoders.txt` was read
with, as a tool.

    pes2021-decoder-nesting.py <PES2021.exe> CMD_NAME [CMD_NAME ...]
    pes2021-decoder-nesting.py <PES2021.exe> --match SUBSTRING

Output, per command: the decoder's address range, then one line per key
comparison with its address, the key indented two spaces per level, and the
storage its branch uses: `str` when it calls the std::string assign
(`STRING_STORE`), followed by the member offset it assigns (`+0x50`), `map`
when it re-parses a nested map, blank for a number converted inline. The
offset is what ties a string field to the converter that later reads it, and
through that converter to the enumeration the client compares it against. `NotImplement` is not a key: it is the placeholder written
into a fresh list element before the element's map is read, so it marks a
list.

What is OBSERVED: the comparisons, their order in the code, the loops and the
calls. What is INFERRED: that loop depth is nesting depth. It is exact for the
generated decoders read by hand so far (clans, rooms, social), and it is a
reading of compiled code, so a decoder the compiler laid out unusually (a key
whose branch body was moved out of its loop) would read one level off. Check
anything surprising against the disassembly before relying on it.
"""
import bisect
import collections
import importlib.util
import os
import re
import struct
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location(
    "schema21", os.path.join(HERE, "pes2021-command-schema.py")
)
schema21 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(schema21)

# Re-parses a value as a nested MessagePack map. OBSERVED (the clan decoders).
MAP_UNPACK = 0x01C97B50


def classes(img):
    """Every commandautomake class's vtables and function ranges, and a
    lookup from an address to the function containing it."""
    descs = schema21.descriptors(img)
    vts = schema21.vtables(img, descs)
    cls_fns, fns, _, containing = schema21.vtable_functions(img, vts)
    return descs, vts, cls_fns, fns, containing


def objdump(img, lo, hi):
    """Every instruction in [lo, hi) as (rva, mnemonic, operand text)."""
    proc = subprocess.run(
        [
            "objdump", "-d", "-M", "intel", "--no-show-raw-insn",
            "--start-address=%#x" % (img.base + lo),
            "--stop-address=%#x" % (img.base + hi),
            img.path,
        ],
        capture_output=True,
        check=False,
    )
    out = []
    line_re = re.compile(rb"^\s*([0-9a-f]+):\t(\S+)\s*(.*)$")
    for raw in proc.stdout.splitlines():
        m = line_re.match(raw)
        if m:
            out.append((int(m.group(1), 16) - img.base, m.group(2).decode(), m.group(3).decode()))
    return out


def command_names(img, vts, containing):
    """Class name -> the CMD_ literal its constructor installs (see
    pes2021-command-schema.py, `extract`)."""
    vt_owner = {vt: cls for cls, addrs in vts.items() for vt in addrs}
    _, iva, ivsize, _, _ = img.section(".idata")
    _, tva, _, traw, trsize = img.section(".text")
    # Only the constructors are needed, and each names its vtable with a
    # rip-relative lea. Disassembling all of .text through objdump takes
    # minutes, so the lea encodings are found by byte pattern instead; a false
    # match would have to land exactly on a vtable to count.
    blob = img.data[traw : traw + trsize]
    ctor_funcs = collections.defaultdict(set)
    for m in re.finditer(rb"[\x48\x4c]\x8d[\x05\x0d\x15\x1d\x25\x2d\x35\x3d]", blob):
        i = m.start()
        disp = struct.unpack_from("<i", blob, i + 3)[0]
        at = tva + i
        target = at + 7 + disp
        if target in vt_owner:
            f = containing(at)
            if f:
                ctor_funcs[vt_owner[target]].add(f)
    named = {}
    for cls, funcs in ctor_funcs.items():
        seen = set()
        for f in funcs:
            for i in range(f[0] - tva, f[1] - tva - 7):
                if blob[i] in (0x48, 0x4C) and blob[i + 1] == 0x8D and (blob[i + 2] & 0xC7) == 0x05:
                    disp = struct.unpack_from("<i", blob, i + 3)[0]
                    target = tva + i + 7 + disp
                    if iva <= target < iva + ivsize:
                        s = img.string(target)
                        if s and s.startswith("CMD_"):
                            seen.add(s)
        if len(seen) == 1:
            named[cls] = seen.pop()
    return named


def decode_table(img, func, key_compare=None):
    """The key comparisons of one decoder, with depth and storage."""
    lo, hi = func
    insns = objdump(img, lo, hi)
    _, iva, ivsize, _, _ = img.section(".idata")
    keys = []
    calls = []
    loops = []
    for at, mnem, ops in insns:
        if mnem == "lea":
            c = re.search(r"# 0x([0-9a-f]+)", ops)
            if c:
                target = int(c.group(1), 16) - img.base
                if iva <= target < iva + ivsize:
                    s = img.string(target)
                    if s and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", s) and not s.startswith("CMD_"):
                        keys.append((at, s))
        elif mnem == "call":
            c = re.match(r"(?:0x)?([0-9a-f]+)\b", ops)
            if c:
                calls.append((at, int(c.group(1), 16) - img.base))
        elif mnem.startswith("j"):
            c = re.match(r"(?:0x)?([0-9a-f]+)\b", ops)
            if c:
                target = int(c.group(1), 16) - img.base
                if lo <= target < at:
                    loops.append((target, at))
    call_at = [c[0] for c in calls]
    if key_compare is None:
        following = collections.Counter()
        for at, _ in keys:
            j = bisect.bisect_right(call_at, at)
            if j < len(calls) and calls[j][0] - at < 0x20:
                following[calls[j][1]] += 1
        key_compare = following.most_common(1)[0][0] if following else None

    def depth(at):
        return sum(1 for a, b in loops if a <= at <= b)

    def innermost(at):
        inside = [(b - a, a, b) for a, b in loops if a <= at <= b]
        return min(inside)[1:] if inside else (lo, hi)

    # The member a string branch stores into: the `lea rcx,[reg+off]` that
    # sets up the std::string assign. Printed so a converter that reads the
    # same member at the same offset can be tied back to its key.
    lea_rcx = [(at, ops) for at, mnem, ops in insns if mnem == "lea" and ops.startswith("rcx,[")]
    lea_at = [a for a, _ in lea_rcx]

    def store_offset(call):
        k = bisect.bisect_left(lea_at, call) - 1
        if k < 0:
            return ""
        m = re.match(r"rcx,\[(r[a-z0-9]+)(?:\+(0x[0-9a-f]+))?\]", lea_rcx[k][1])
        if not m or m.group(1) == "rsp":
            return ""
        return "+" + (m.group(2) or "0x0")

    rows = []
    for i, (at, name) in enumerate(keys):
        stop = keys[i + 1][0] if i + 1 < len(keys) else hi
        kinds = []
        j = bisect.bisect_right(call_at, at)
        compares = 0
        while j < len(calls) and calls[j][0] < stop:
            target = calls[j][1]
            if target == key_compare:
                compares += 1
                if compares > 1:
                    break
            elif target == schema21.STRING_STORE and "str" not in kinds:
                kinds.append("str")
                off = store_offset(calls[j][0])
                if off:
                    kinds.append(off)
            elif target == MAP_UNPACK and "map" not in kinds:
                kinds.append("map")
            j += 1
        rows.append((at, name, depth(at), innermost(at), " ".join(kinds)))
    base = min((r[2] for r in rows if r[1] == "msgid"), default=min((r[2] for r in rows), default=0))
    return rows, base


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    img = schema21.Image(sys.argv[1])
    wanted = sys.argv[2:]
    match = None
    if wanted[0] == "--match":
        match = wanted[1]
        wanted = []
    descs, vts, cls_fns, fns, containing = classes(img)
    named = command_names(img, vts, containing)
    owners = collections.Counter(f for s in cls_fns.values() for f in s)
    by_command = {}
    for cls, command in named.items():
        if not cls.endswith("Result@commandautomake@@"):
            continue
        if (match and match in command) or command in wanted:
            by_command[command] = cls
    for command in sorted(by_command):
        cls = by_command[command]
        best = None
        for f in sorted(cls_fns.get(cls, ())):
            if owners[f] > 8:
                continue
            rows, base = decode_table(img, f)
            if not any(r[1] == "result" for r in rows):
                continue
            if best is None or len(rows) > len(best[1]):
                best = (f, rows, base)
        if best is None:
            print(f"== {command}: no decoder found")
            continue
        f, rows, base = best
        print(f"== {command} ({cls[4:-len('@commandautomake@@')]} decode {img.base + f[0]:x}-{img.base + f[1]:x})")
        for at, name, d, (a, b), kinds in rows:
            indent = "  " * max(0, d - base)
            print(f"{img.base + at:x}   {indent}{name:<{40 - len(indent)}} [{img.base + a:x}-{img.base + b:x}]   {kinds}")


if __name__ == "__main__":
    main()
