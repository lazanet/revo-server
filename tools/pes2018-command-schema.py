#!/usr/bin/env python3
"""Extract every command's request and reply field names from PES 2018.

PES 2018 carries the generated `commandautomake` codecs of PES 2017 and 2021
(1170 `Cmd*@commandautomake` RTTI names in the image), so the extraction of
`tools/pes2021-command-schema.py` applies unchanged: RTTI type descriptor ->
complete object locator -> vtable -> codec function -> field-name strings, with
the command taken from the constructor that installs the `CMD_` default.

What differs is the image. the executable protection renames and reshuffles the section table, so
`.idata` is the 33 MB of code and `.code` and `.xtls` are the read-only data
(RTTI, strings, vtables). The input is the unmapped copy of a dump, made with
`tools/pe32-unmap.py`, and this wrapper tells the PES 2021 module which range
plays which role, using the `.pdata` table for the code extent.

Types are NOT extracted. The PES 2021 script finds a field's storage type from
calls to routines it knows by address (a string store, a document lookup), and
those addresses belong to that build. Printing the 2021 guesses for this image
would be a wrong answer wearing a right-looking label, so only names are
printed, split into what the client sends and what it reads.

The unmapped copy must have its sections marked executable (objdump only
disassembles code sections, and the executable protection put codec functions in `.data`):
`pe32-unmap.py` then OR 0x60000020 into every section's characteristics.

Usage: pes2018-command-schema.py <unmapped.exe> [command-substring | --urltypes]
"""
import importlib.util
import os
import struct
import sys

here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("p21", os.path.join(here, "pes2021-command-schema.py"))
p21 = importlib.util.module_from_spec(spec)
spec.loader.exec_module(p21)

# No types: see the module docstring.
p21.STRING_STORE = None
p21.DOC_LOOKUPS = set()
p21.DOC_TYPES = {}


class Image18(p21.Image):
    def __init__(self, path):
        super().__init__(path)
        d = self.data
        pe = struct.unpack_from("<I", d, 0x3C)[0]
        opt = pe + 24
        rva, size = struct.unpack_from("<II", d, opt + 112 + 24)
        begins = [struct.unpack_from("<I", d, rva + i * 12)[0] for i in range(size // 12)]
        code_lo = min(b for b in begins if b)
        # Code is the section the table starts in; data follows it up to .pdata.
        code = next(s for s in self.secs if s[1] <= code_lo < s[1] + s[2])
        pdata = next(s for s in self.secs if s[1] == rva)
        data_lo = code[1] + code[2]
        data_lo = (data_lo + 0xFFF) & ~0xFFF
        # name, va, vsize, raw, rsize; raw == va in an unmapped dump.
        end = max(b for b in begins) + 0x1000
        self.secs = [
            (".text", code[1], end - code[1], code[1], end - code[1]),
            (".idata", data_lo, pdata[1] - data_lo, data_lo, pdata[1] - data_lo),
            (".pdata", pdata[1], size, pdata[1], size),
        ]


p21.Image = Image18

# A command's codec is sometimes a function the executable protection moved into the big merged
# data section, 30-130 MB away from the rest. The PES 2021 module accepts only
# functions inside one text range and then disassembles the span between the
# lowest and highest, which here is the whole 200 MB image. So: widen the text
# range to everything `.pdata` lists, remember which functions the vtables
# reach, and disassemble only clusters around those.
_reached = []
_inner_vtable_functions = p21.vtable_functions


def vtable_functions(img, vts):
    out = _inner_vtable_functions(img, vts)
    by_class = out[0]
    # In this build an Option class's vtables also hold the reply decoder it
    # shares with its Result class (READ: CmdGetSvrlistOption reaches the
    # 2695-byte decoder 0x141a2a400 that CmdGetSvrlistResult owns). Only the
    # functions the Result class does not own encode the request.
    for cls in list(by_class):
        if cls.endswith("Option@commandautomake@@"):
            twin = cls[: -len("Option@commandautomake@@")] + "Result@commandautomake@@"
            if twin in by_class:
                by_class[cls] = by_class[cls] - by_class[twin]
    _reached.extend(f for s in by_class.values() for f in s)
    return out


p21.vtable_functions = vtable_functions
_inner_disassemble = p21.disassemble


def disassemble(img, lo, hi):
    spans = sorted(set(_reached))
    clusters = []
    for b, e in spans:
        if clusters and b - clusters[-1][1] < 0x100000:
            clusters[-1][1] = max(clusters[-1][1], e)
        else:
            clusters.append([b, e])
    leas, calls = [], []
    for b, e in clusters:
        l, c = _inner_disassemble(img, b, e)
        leas += l
        calls += c
    leas.sort()
    calls.sort()
    return leas, calls


p21.disassemble = disassemble


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__.strip().splitlines()[-1].strip())
    if len(sys.argv) > 2 and sys.argv[2] == "--urltypes":
        p21.extract(sys.argv[1])
        for command in sorted(p21.HTTP_KINDS):
            print(f"{command} {p21.HTTP_KINDS[command]}")
        print(f"{len(p21.HTTP_KINDS)} HTTP commands", file=sys.stderr)
        return
    wanted = sys.argv[2] if len(sys.argv) > 2 else ""
    schema = p21.extract(sys.argv[1])
    for command in sorted(schema):
        if wanted and wanted not in command:
            continue
        request, reply, _ = schema[command]
        print(command)
        print(f"    sends: {', '.join(request)}")
        print(f"    reads: {', '.join(reply)}")
    print(f"\n{len(schema)} commands", file=sys.stderr)


if __name__ == "__main__":
    main()
