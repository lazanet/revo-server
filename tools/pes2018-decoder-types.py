#!/usr/bin/env python3
"""Print each PES 2018 reply field with the storage type its decoder reads it as.

`tools/pes2018-command-schema.py` extracts names only, because the PES 2021
type heuristics key on routine addresses of that build. This wrapper finds the
same decoders and reads a type off the calls each field's matching branch makes
(READ in `docs/pes2018-reply-audit.md`, which pinned the helpers from the
decompiled `CMD_SET_CURRENTPLAYER`, `CMD_GET_PLAYERLIST` and
`CMD_GET_MANNER_WARN` decoders):

- `text`: the branch calls the `std::string::assign` routine STRING_ASSIGN.
- `record`: the branch calls another generated codec (a nested map or a list of
  maps).
- `int-array`: the branch calls the vector helpers ARRAY_HELPERS and no codec;
  READ from `useable_team_id` and the five arrays of `CMD_GET_MATCH_ANALYZE_ENV`.
- `number`: no call (integers are converted inline).
- `mixed`: the name was given different kinds by its occurrences in the
  command's decoders, so no type is applied to it by name.

The last field of a decoder runs into the function's epilogue, so its window
ends at the first call to the stack-cookie check or the buffer release
(EPILOGUE), which every decoder ends with.

With `--raw` every field is printed with the set of call targets it makes, which
is how a new helper (an array reader, a 64-bit integer reader) is spotted and
added to the tables below.

Usage: pes2018-decoder-types.py <unmapped.exe> [--raw | --functions]
"""
import bisect
import re
import importlib.util
import os
import sys

here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("p18", os.path.join(here, "pes2018-command-schema.py"))
p18 = importlib.util.module_from_spec(spec)
sys.argv_saved = sys.argv
spec.loader.exec_module(p18)
p21 = p18.p21

# Image-relative (base 0x140000000 removed) address of std::string::assign.
STRING_ASSIGN = 0x004A4A30
ARRAY_HELPERS = {0x002CB5F0, 0x002DBF10}
# The msgpack object walker every container's branch starts with (and the loop
# head of each decoder), `FUN_141a15640`.
WALKER = 0x01A15640
EPILOGUE = {0x01350000, 0x01E1FC10}
RAW = "--raw" in sys.argv
FIELD_CALLS = {}
# Function end address -> field name -> every kind its occurrences were given.
FUNCTION_KINDS = {}


def classify(keys, calls, end, key_compare, codec_lo, codec_hi):
    addrs = [c[0] for c in calls]
    out = {}
    for i, (at, _, name) in enumerate(keys):
        stop = keys[i + 1][0] if i + 1 < len(keys) else end
        kind = "number"
        container = has_text = has_array = False
        seen = []
        j = bisect.bisect_right(addrs, at)
        compares = 0
        while j < len(calls) and calls[j][0] < stop:
            target = calls[j][1]
            if target == key_compare:
                compares += 1
                if compares > 1:
                    break
            elif target in EPILOGUE:
                break
            else:
                seen.append(target)
                if target == WALKER or codec_lo <= target < codec_hi:
                    container = True
                elif target == STRING_ASSIGN:
                    has_text = True
                elif target in ARRAY_HELPERS:
                    has_array = True
            j += 1
        if container:
            kind = "record"
        elif has_text:
            kind = "text"
        elif has_array:
            kind = "int-array"
        out.setdefault(name, kind)
        FUNCTION_KINDS.setdefault(end, {}).setdefault(name, []).append(kind)
        FIELD_CALLS.setdefault((name, kind), {})
        for t in seen:
            FIELD_CALLS[(name, kind)][t] = FIELD_CALLS[(name, kind)].get(t, 0) + 1
    return out


CLASS_FUNCTIONS = {}
_vtable_functions = p21.vtable_functions


def vtable_functions(img, vts):
    out = _vtable_functions(img, vts)
    CLASS_FUNCTIONS.update(out[0])
    return out


p21.vtable_functions = vtable_functions
p21.classify = classify
p21.classify_document = lambda keys, calls, end: {}


def main():
    path = [a for a in sys.argv[1:] if not a.startswith("--")][0]
    schema = p21.extract(path)
    if "--functions" in sys.argv:
        for cls in sorted(CLASS_FUNCTIONS):
            if cls.endswith("Result@commandautomake@@"):
                spans = " ".join("%#x-%#x" % (a + 0x140000000, b + 0x140000000) for a, b in sorted(CLASS_FUNCTIONS[cls]))
                print(cls[len(".?AVCmd") : -len("Result@commandautomake@@")], spans)
        return
    if RAW:
        for (name, kind), calls in sorted(FIELD_CALLS.items()):
            print(name, kind, " ".join("%x:%d" % (t + 0x140000000, n) for t, n in sorted(calls.items())))
        return
    by_command = {}
    for cls, spans in CLASS_FUNCTIONS.items():
        if cls.endswith("Result@commandautomake@@"):
            stem = cls[len(".?AVCmd") : -len("Result@commandautomake@@")]
            words = re.findall(r"[A-Z][a-z0-9]*|[0-9]+", stem)
            by_command["CMD_" + "_".join(w.upper() for w in words)] = spans
    for command in sorted(schema):
        _, reply, kinds = schema[command]
        # A name that two occurrences, in one decoder or in the nested decoders
        # of one command, gave different kinds is `mixed`: no single type can
        # be applied to a value by its name.
        seen = {}
        for _, end in by_command.get(command, ()):
            for name, ks in FUNCTION_KINDS.get(end, {}).items():
                seen.setdefault(name, set()).update(ks)
        print(command)
        print("    reads: " + ", ".join(
            "%s:%s" % (n, "mixed" if len(seen.get(n, ())) > 1 else kinds.get(n, "number")) for n in reply))


if __name__ == "__main__":
    main()
