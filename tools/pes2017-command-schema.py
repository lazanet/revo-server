#!/usr/bin/env python3
"""Extract every command's field names from PES 2017, in one pass.

The codecs in this binary are generated - the classes live in a namespace
called `commandautomake` - and each command leaves a block of strings in
`.text1` laid out the same way:

    CMD_NAME, <defaults>, msgid, rqid, svrtype, client, <request fields>,
    <markers>, msgid, rqid, result, <reply fields>, <nested fields>

The second `msgid` is the divider: everything before it is what the client
sends, everything after is what it reads back. `NotImplement` is the codec's
own placeholder for a value it has no name for, and appears as padding between
the two halves.

This is worth having because the alternative is finding one field at a time
from a client that crashes, at about four minutes a field. Every mistake this
project made against PES 2017's replies - `manner` sent as a number, the
2010-2013 spelling of `CMD_GET_PLAYERINFO`, `max_division` as an integer -
would have been visible here in advance.

The first string after the name, before the first `msgid`, is the request's
default `urltype` for a command that travels over HTTP (**observed**: it is
`RANK`, `DIVISION_RANK` and `AUTH_STEAM` for the three commands whose kinds a
recorded URL list confirms, and PES 2021's constructors install the same
strings for the same commands in the same position). `--urltypes` prints one
`command kind` line per HTTP command, the form of
`corpus/pes2017/reference/http-urltypes.txt`.

    pes2017-command-schema.py <exe> [command-substring]
    pes2017-command-schema.py <exe> --urltypes
"""
import re
import struct
import sys

MARKERS = {"NotImplement", "DEFAULT"}

# What the generated decoder does with a field, keyed by the helper it calls
# after comparing the key. Both were identified from fields this project had
# already established the hard way: `max_division` is text the client converts
# with `strtol`, and `player_data` and `manner` are unpacked as their own
# documents. A field with no entry here is read as whatever type it arrives as.
HANDLERS = {
    0x02BF0F8F: "text",
    0x040032B2: "nested",
}
KEY_COMPARE = 0x02A634D9

# The HTTP commands' replies are JSON (see `pes_proto::kv_json`), and their
# decoders read a parsed document instead of comparing keys: each field's key
# is looked up and the value found is tested or read by a routine that names
# its type. **Observed**, from the bodies of these routines: the value keeps a
# tag byte at +8, where 4 is a string, 1, 2, 3 and 5 the numeric kinds, and 0
# and 6 nil and an array. PES 2021 carries the same library, and its extractor
# reads the same pattern.
#
# Looking a key up, in the top-level document and in a nested one.
DOC_LOOKUPS = {0x02B7FB98, 0x02B7E1DE}
DOC_TYPES = {
    0x02B7D713: "text",    # tag == 4
    0x03466C85: "text",    # the string getter
    0x02B7D6F3: "number",  # tag in 1, 2, 3 or 5
    0x02B7D4E8: "number",  # 32-bit integer getters
    0x02B7D4A9: "number",
    0x02B7D56D: "number",  # 64-bit integer getter
    0x02B7F4BB: "nested",  # the member as a document of its own
}


def sections(data):
    """Section table and image base, for a 32- or 64-bit PE.

    PES 2017 is PE32 and PES 2021 is PE32+, and they carry the same generated
    codecs, so the same extraction works on both once the header is read the
    right way. The image base moves and changes width between the two.
    """
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    count = struct.unpack_from("<H", data, pe + 6)[0]
    opt = struct.unpack_from("<H", data, pe + 20)[0]
    magic = struct.unpack_from("<H", data, pe + 24)[0]
    if magic == 0x20B:  # PE32+
        base = struct.unpack_from("<Q", data, pe + 24 + 24)[0]
    else:
        base = struct.unpack_from("<I", data, pe + 24 + 28)[0]
    at = pe + 24 + opt
    out = []
    for i in range(count):
        entry = at + i * 40
        name = data[entry : entry + 8].rstrip(b"\0").decode("ascii", "replace")
        vsize, va, rsize, raw = struct.unpack_from("<IIII", data, entry + 8)
        out.append((name, base + va, vsize, raw, rsize))
    return out


def strings_from_with_addrs(data, start, secs, limit=200):
    """The same strings, with the address of each, for looking types up."""
    _, t1va, _, t1raw, _ = vocabulary_section(data, secs)
    out, addrs = [], []
    cur = start
    while len(out) < limit:
        end = data.index(b"\0", cur)
        text = data[cur:end]
        if text:
            try:
                decoded = text.decode("ascii")
            except UnicodeDecodeError:
                break
            if not all(32 <= ord(c) < 127 for c in decoded) or decoded == "ScriptBind":
                break
            out.append(decoded)
            addrs.append(t1va + (cur - t1raw))
        cur = end + 1
    return out, addrs


def strings_from(data, start, limit=200):
    """Read consecutive NUL-terminated ASCII strings, stopping at the padding."""
    out = []
    cur = start
    while len(out) < limit:
        end = data.index(b"\0", cur)
        text = data[cur:end]
        if text:
            try:
                decoded = text.decode("ascii")
            except UnicodeDecodeError:
                break
            if not all(32 <= ord(c) < 127 for c in decoded):
                break
            # `ScriptBind` is the next table over, not part of this command.
            if decoded == "ScriptBind":
                break
            out.append(decoded)
        cur = end + 1
    return out


def split(block):
    """Request fields, reply fields.

    The divider is the *second* `msgid`: the first opens the request's field
    list and the second opens the reply's.
    """
    seen = [i for i, s in enumerate(block) if s == "msgid"]
    if len(seen) < 2:
        return [], []
    request = [s for s in block[seen[0] : seen[1]] if s not in MARKERS]
    reply = [s for s in block[seen[1] :] if s not in MARKERS]
    return request, reply


def vocabulary_section(data, secs):
    """The section holding the command vocabulary.

    Not the same one between titles: PES 2017 keeps it in `.text1` and PES 2021
    in `.idata`, neither of which is where a normal build would put strings.
    Both binaries are packed and their section names describe nothing, so this
    picks the section that actually holds the blocks rather than trusting a
    name.
    """
    best, score = None, 0
    for section in secs:
        _, _, _, raw, rsize = section
        if not rsize:
            continue
        hits = len(re.findall(rb"CMD_[A-Z0-9_]+\x00", data[raw : raw + rsize]))
        if hits > score:
            best, score = section, hits
    return best


def field_types(data, secs):
    """Map a field-name address to what the decoder does with its value.

    Every generated decoder compares the key with the same routine and then
    calls one helper per type, so one scan of the code classifies every field
    in the image at once. That is the whole point of doing this statically:
    the alternative is a client run per field, and a wrong type does not fail
    politely - it faults in msgpack or in the C runtime.
    """
    vocab = vocabulary_section(data, secs)
    _, t1va, t1vs, _, _ = vocab
    code = next(s for s in secs if s[0] == ".text")
    _, txva, _, txraw, txrs = code
    blob = data[txraw : txraw + txrs]

    out = {}
    for match in re.finditer(rb"\x68", blob):
        i = match.start()
        if i + 5 > len(blob):
            continue
        imm = struct.unpack_from("<I", blob, i + 1)[0]
        if not t1va <= imm < t1va + t1vs:
            continue
        calls = []
        j = i + 5
        while j < min(i + 0xC0, len(blob) - 5) and len(calls) < 2:
            if blob[j] == 0xE8:
                rel = struct.unpack_from("<i", blob, j + 1)[0]
                calls.append((txva + j + 5 + rel) & 0xFFFFFFFF)
                j += 5
            else:
                j += 1
        if len(calls) == 2 and calls[0] == KEY_COMPARE and calls[1] in HANDLERS:
            out[imm] = HANDLERS[calls[1]]
        elif len(calls) == 2 and calls[0] in DOC_LOOKUPS and calls[1] in DOC_TYPES:
            out[imm] = DOC_TYPES[calls[1]]
    return out


def main():
    data = open(sys.argv[1], "rb").read()
    urltypes = len(sys.argv) > 2 and sys.argv[2] == "--urltypes"
    wanted = "" if urltypes else (sys.argv[2] if len(sys.argv) > 2 else "")
    secs = sections(data)
    _, _, _, raw, rsize = vocabulary_section(data, secs)

    types = field_types(data, secs)
    found = {}
    for match in re.finditer(rb"CMD_[A-Z0-9_]+\x00", data[raw : raw + rsize]):
        offset = raw + match.start()
        name = match.group()[:-1].decode("ascii")
        if wanted and wanted not in name:
            continue
        block, addrs = strings_from_with_addrs(data, offset, secs)
        request, reply = split(block)
        typed = {}
        base_off = offset
        for text, addr in zip(block, addrs):
            if addr in types:
                typed[text] = types[addr]
        # The error table pairs a command with an error and has no field list.
        if not reply:
            continue
        # Keep the richest block for a command that appears more than once.
        if name not in found or len(reply) > len(found[name][1]):
            found[name] = (request, reply, typed, offset)

    if urltypes:
        kinds = 0
        for name in sorted(found):
            request = found[name][0]
            block = strings_from(data, found[name][3])
            if "urltype" in request and block[1] != "msgid":
                print(f"{name} {block[1]}")
                kinds += 1
        print(f"\n{kinds} HTTP commands", file=sys.stderr)
        return

    for name in sorted(found):
        request, reply, typed = found[name][:3]
        sends = [f for f in request[1:] if f != "&" and not f.endswith("=")]
        reads, seen = [], set()
        for field in reply[1:]:
            if field in seen:
                continue
            seen.add(field)
            kind = typed.get(field)
            reads.append(f"{field}:{kind}" if kind else field)
        print(f"{name}")
        print(f"    sends: {', '.join(sends)}")
        print(f"    reads: {', '.join(reads)}")
    print(f"\n{len(found)} commands", file=sys.stderr)


if __name__ == "__main__":
    main()
