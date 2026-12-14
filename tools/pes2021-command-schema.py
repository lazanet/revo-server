#!/usr/bin/env python3
"""Extract every command's field names from PES 2021, in one pass.

PES 2021 carries the same generated codecs as PES 2017 - classes in a
namespace called `commandautomake`, one `Cmd<Name>Option` for what the client
sends and one `Cmd<Name>Result` for what it reads back. What does not carry
over is the extraction: `tools/pes2017-command-schema.py` works by reading a
per-command run of literal strings out of one section, and in PES 2021 those
runs are interleaved with pointers, floats and exception records, so reading
them as a run stops after a handful of fields and cannot tell a request field
from a reply field at all.

The route that does work goes through the classes:

    RTTI type descriptor -> complete object locator -> vtable -> the codec
    function in the vtable -> the field-name strings that function references

On x86-64 the middle of that chain is image-relative 32-bit offsets, not the
absolute pointers `tools/rtti-pe32.py` assumes, and the last step is
`lea r64,[rip+disp32]` rather than `push imm32`. The command each class
belongs to is not guessed from the mangled name: the class's constructor is
the function that takes the address of one of the class's own vtables, and it
is also the function that installs the `CMD_` literal as the default `msgid`,
so the two facts meet in one place. That mapping is exact for every class it
resolves and ambiguous for none.

This is worth having because the alternative is finding one field at a time
from a client that crashes, at about four minutes a field.

## What is observed and what is not

**Observed**, from the retail binary and nothing else: 399 commands, 3209
request field names and 5488 reply field names, and which half each name
belongs to.

The check is `--verify`, which replays a decoded session log against the
extraction. Against `corpus/pes2021/reference/quickmatch-session.txt` all 35
fields are accounted for; against `online-menu-session.txt`, 258 of 267 are.
Six of the nine that are not - `CMD_DISCONNECT`'s echoed `client`,
`logoutstat` and `svrtype`, and `CMD_SET_CURRENTPLAYER`'s `current_player_id`,
`player_id` and `playerid` - are fields that server sends and this client has
no member for, so they are extra on the wire and not missing here. The other
three are a real difference worth knowing: PES 2021's `CMD_GET_INFOBODY` reply
names the announcement text `body`, and `header_image_url` does not appear
anywhere in the binary, so a server answering that command with PES 2017's
`info_body` is sending a field this client never reads.

**Heuristic, and labelled as such in the output**: the type on a reply field.
Each key is compared with a common routine and the matching branch stores the
value, so the calls between one key's comparison and the next name the storage
the field decodes into - `text` for a `std::string` member, `record` for a
nested document or list with a decoder of its own, `number` for anything the
compiler converted inline. The compiler does not keep those branches in source
order, so a field whose body was laid out elsewhere is misread; measured
against the two captures this agrees on 149 of 167 fields. Request fields
carry no type at all, because that class builds a document rather than reading
one and there is no comparison to read a type off.

**Observed, for the HTTP commands**: the type on a reply field of a command
that travels over HTTP (`urltype` in its request). Those classes carry a second
decoder that reads a parsed document instead of comparing keys: for each field
it looks the key up and then calls a predicate on the value it found - is it a
string, is it a number, is it a container - before it reads it. The
predicate is the type, stated by the client, with nothing inferred. Their
compare-style decoder is still there, and it is where the heuristic above goes
wrong for these commands: its keys are compared with a second routine the
heuristic does not know, so every window runs into the next field's branch and
each field is typed as its neighbour, and the last field takes the function's
epilogue and reads `record`. That is why `CMD_GET_RANKING` used to read
`pname:number, name:record` where the client checks a container and a string.
Where both decoders name a field, the document decoder's type wins.

`text` is a claim about the client's member, not about the wire. The live
capture has a server sending `max_division`, `proto_opt`, `is_revision_check`
and `is_check_myclub_level` as integers to a client whose members for all four
are strings - the same four of PES 2017's seven text-typed `CMD_GET_SERVER_ENV`
fields that still exist in PES 2021 - and the client accepts them.

## The URL kind of an HTTP command

**Observed**: the default `urltype` each HTTP command's request carries. The
request class's constructor installs the command's name as `msgid` and then
its default strings in member order, and the first one after the name is the
member the encoder writes under `urltype=` (read for `CmdGetStorelinkOption`:
constructor `0x141de5930` stores `STORELINK` at `+0x1a8`, and encoder
`0x141de5e30` writes `+0x1a8` after the literal `urltype=`). Ten of the
thirty-four agree with kinds already known from the recorded session's URL list
(`AUTH_STEAM`, `RANK`, `GET_GAMERELAY`, ...). `--urltypes` prints one
`command kind` line per HTTP command, the form of
`corpus/pes2021/reference/http-urltypes.txt`.

    pes2021-command-schema.py <exe> [command-substring]
    pes2021-command-schema.py <exe> --urltypes
    pes2021-command-schema.py <exe> --verify <capture.txt>
"""
import bisect
import collections
import re
import struct
import subprocess
import sys

# The routine the matching branch of a decoder calls to store a value into a
# `std::string` member. **Observed**, from `CmdGetPlayerDataResult`'s decoder,
# whose every field type is pinned by the live capture: the four fields the
# capture shows as quoted text are the four that reach this call.
STRING_STORE = 0x0022E570

# The routine that compares an incoming key with a candidate name. Re-derived
# from the image on every run - this is only the fallback, so a build that
# moved it produces a worse type guess rather than an empty schema.
KEY_COMPARE = 0x015A6756

# The document decoder of an HTTP command. **Observed**, from the bodies of
# these routines in this build. The value type they share keeps a tag byte at
# +8: 4 is a string, 1, 2, 3 and 5 are the numeric kinds, 0 and 6 are nil and
# an array.
#
# Looking a key up, in the top-level document and in a nested one.
DOC_LOOKUPS = {0x00383C90, 0x00383D70}
# What the decoder calls on the value it found. The predicates run first
# (`cmp byte [rcx+8],4` is the string test); the getters are what a field with
# no predicate goes straight to. A container is read by taking the member's
# value as a document of its own and walking it.
DOC_TYPES = {
    0x00384FC0: "text",    # tag == 4
    0x01F1FF90: "text",    # the string getter
    0x00384F80: "number",  # tag in 1..3 or 5
    0x00384490: "number",  # 32-bit integer getter
    0x00384450: "number",  # 64-bit integer getter
    0x00384320: "number",
    0x003842E0: "number",
    0x00384220: "number",  # floating-point getter
    0x003833A0: "record",  # the member as a document
}

# Placeholders the generated code emits where a command has no name for a
# value. They are not fields. `string too long` is the C++ runtime's
# `length_error` text, inlined into one decoder where it grows a string.
MARKERS = {"NotImplement", "DEFAULT", "string too long"}


def sections(data):
    """Section table and image base of a PE32+ file."""
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    count = struct.unpack_from("<H", data, pe + 6)[0]
    opt = struct.unpack_from("<H", data, pe + 20)[0]
    magic = struct.unpack_from("<H", data, pe + 24)[0]
    if magic != 0x20B:
        sys.exit("not PE32+; PES 2017 and earlier need pes2017-command-schema.py")
    base = struct.unpack_from("<Q", data, pe + 24 + 24)[0]
    at = pe + 24 + opt
    out = []
    for i in range(count):
        entry = at + i * 40
        name = data[entry : entry + 8].rstrip(b"\0").decode("ascii", "replace")
        vsize, va, rsize, raw = struct.unpack_from("<IIII", data, entry + 8)
        out.append((name, va, vsize, raw, rsize))
    return base, out


class Image:
    def __init__(self, path):
        self.path = path
        self.data = open(path, "rb").read()
        self.base, self.secs = sections(self.data)

    def off(self, rva):
        for _, va, vsize, raw, rsize in self.secs:
            if rsize and va <= rva < va + min(vsize, rsize):
                return raw + rva - va
        return None

    def rva(self, off):
        for _, va, _, raw, rsize in self.secs:
            if raw <= off < raw + rsize:
                return va + off - raw
        return None

    def section(self, name):
        for s in self.secs:
            if s[0] == name:
                return s
        return None

    def string(self, rva, limit=96):
        """The NUL-terminated ASCII string at `rva`, or None."""
        off = self.off(rva)
        if off is None:
            return None
        end = self.data.find(b"\0", off, off + limit + 1)
        if end < 0 or end == off:
            return None
        text = self.data[off:end]
        if not all(32 <= c < 127 for c in text):
            return None
        return text.decode("ascii")


def descriptors(img):
    """Every `commandautomake` class, by the RVA of its type descriptor.

    An x86-64 MSVC type descriptor is a vftable pointer, a spare pointer and
    then the mangled name, so the descriptor starts 16 bytes before the name.
    """
    out = {}
    for m in re.finditer(rb"\.\?AVCmd[A-Za-z0-9_]*@commandautomake@@\x00", img.data):
        rva = img.rva(m.start())
        if rva is not None:
            out[rva - 0x10] = m.group()[:-1].decode()
    return out


def vtables(img, descs):
    """Class name -> the RVA of each of its vtables.

    A complete object locator holds its type descriptor as an image-relative
    offset at +0x0c, and the vtable slot before the first virtual function
    holds the locator's own address, this time absolute.
    """
    locators = {}
    for name, va, _, raw, rsize in img.secs:
        # `.debug$P` is most of the file and holds no locators; skipping it is
        # the difference between seconds and minutes.
        if not rsize or name in (".debug$P", ".pdata", ".text"):
            continue
        blob = img.data[raw : raw + rsize]
        for m in re.finditer(rb"\x01\x00\x00\x00", blob):
            i = m.start()
            if i + 0x14 > len(blob):
                continue
            _, _, ptd = struct.unpack_from("<III", blob, i + 4)
            if ptd in descs:
                locators[va + i] = descs[ptd]

    out = collections.defaultdict(list)
    sec = img.section(".idata")
    _, va, _, raw, rsize = sec
    blob = img.data[raw : raw + rsize]
    for i in range(0, len(blob) - 8, 8):
        q = struct.unpack_from("<Q", blob, i)[0]
        if q >= img.base and (q - img.base) in locators:
            out[locators[q - img.base]].append(va + i + 8)
    return dict(out)


def functions(img):
    """Function ranges from `.pdata`, with fragments of one function merged.

    A function split across several unwind entries is still one function, and
    the largest codecs are split - `CmdSetCurrentplayerOption`'s decoder is
    two entries, and reading only the first finds one field of thirty.
    """
    _, tva, tvsize, _, _ = img.section(".text")
    _, _, pvsize, praw, _ = img.section(".pdata")
    raw = []
    for i in range(0, pvsize, 12):
        begin, end, unwind = struct.unpack_from("<III", img.data, praw + i)
        if tva <= begin < end <= tva + tvsize:
            off = img.off(unwind)
            # Bit 2 of the unwind info's flags is UNW_FLAG_CHAININFO, which is
            # what distinguishes a continuation of the previous function from
            # a different function that merely follows it. Merging on
            # adjacency alone fuses a command's encoder onto its decoder and
            # reports one field list for both halves.
            chained = off is not None and (img.data[off] >> 3) & 0x4
            raw.append((begin, end, bool(chained)))
    raw.sort()
    merged = []
    for begin, end, chained in raw:
        if merged and chained and merged[-1][1] == begin:
            merged[-1][1] = end
        else:
            merged.append([begin, end])
    return [tuple(f) for f in merged]


def vtable_functions(img, vts):
    """Class name -> the function ranges reachable from its vtables.

    A vtable here runs until the slot holding the next class's locator, which
    lives in a data section, so "stop at the first slot that is not code" is
    the exact end of the table.
    """
    fns = functions(img)
    starts = [f[0] for f in fns]

    def containing(rva):
        i = bisect.bisect_right(starts, rva) - 1
        if i >= 0 and fns[i][0] <= rva < fns[i][1]:
            return fns[i]
        return None

    _, tva, tvsize, _, _ = img.section(".text")
    out = collections.defaultdict(set)
    for cls, addrs in vts.items():
        for vt in addrs:
            off = img.off(vt)
            if off is None:
                continue
            for slot in range(64):
                q = struct.unpack_from("<Q", img.data, off + slot * 8)[0]
                if not img.base <= q < img.base + 0x1000000000:
                    break
                rva = q - img.base
                if not tva <= rva < tva + tvsize:
                    break
                f = containing(rva)
                if f:
                    out[cls].add(f)
    return dict(out), fns, starts, containing


def disassemble(img, lo, hi):
    """`lea` targets and `call` targets in [lo, hi), from objdump.

    objdump resolves the rip-relative operand for us and prints it as a
    comment, which is the whole reason to shell out rather than decode by
    hand: a byte-level search for the `lea` encoding matches inside other
    instructions and silently invents references.
    """
    proc = subprocess.Popen(
        [
            "objdump", "-d", "-M", "intel",
            "--start-address=%#x" % (img.base + lo),
            "--stop-address=%#x" % (img.base + hi),
            img.path,
        ],
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
    )
    leas, calls = [], []
    line_re = re.compile(rb"^\s*([0-9a-f]+):\t[0-9a-f ]+\t(lea|call)\s+(.*)$")
    for raw in proc.stdout:
        m = line_re.match(raw)
        if not m:
            continue
        at = int(m.group(1), 16) - img.base
        rest = m.group(3)
        if m.group(2) == b"lea":
            c = re.search(rb"# 0x([0-9a-f]+)", rest)
            if c:
                leas.append((at, int(c.group(1), 16) - img.base))
        else:
            c = re.match(rb"0x([0-9a-f]+)", rest)
            if c:
                calls.append((at, int(c.group(1), 16) - img.base))
    proc.stdout.close()
    proc.wait()
    leas.sort()
    calls.sort()
    return leas, calls


def classify(keys, calls, end, key_compare, codec_lo, codec_hi):
    """Guess each field's storage from the calls its matching branch makes.

    A field's key is compared and the branch that matched stores the value.
    `text` is a `std::string` member, `record` a nested document or list with
    a decoder of its own, `number` everything converted inline. See the module
    docstring for why this is a guess and not a fact.
    """
    addrs = [c[0] for c in calls]
    out = {}
    for i, (at, _, name) in enumerate(keys):
        stop = keys[i + 1][0] if i + 1 < len(keys) else end
        kind = "number"
        j = bisect.bisect_right(addrs, at)
        compares = 0
        while j < len(calls) and calls[j][0] < stop:
            target = calls[j][1]
            if target == key_compare:
                # The first is this key's own test. A second means the chain
                # has moved on to another field and anything after it belongs
                # to that one.
                compares += 1
                if compares > 1:
                    break
            elif target == STRING_STORE:
                kind = "text"
                break
            elif codec_lo <= target < codec_hi:
                kind = "record"
            j += 1
        out.setdefault(name, kind)
    return out


def classify_document(keys, calls, end):
    """Each field's type as the document decoder checks it, where it does.

    A key belongs to the document decoder when the first call after it is a
    lookup. The first call after that which names a type is the predicate or
    getter for this field's value; the next key's lookup ends the search, so a
    field whose type is not in `DOC_TYPES` is left untyped here and not given
    its neighbour's.
    """
    addrs = [c[0] for c in calls]
    out = {}
    for i, (at, _, name) in enumerate(keys):
        stop = keys[i + 1][0] if i + 1 < len(keys) else end
        j = bisect.bisect_right(addrs, at)
        if j >= len(calls) or calls[j][0] >= stop or calls[j][1] not in DOC_LOOKUPS:
            continue
        j += 1
        while j < len(calls) and calls[j][0] < stop:
            kind = DOC_TYPES.get(calls[j][1])
            if kind:
                out.setdefault(name, kind)
                break
            j += 1
    return out


def extract(path):
    """Command name -> (request fields, reply fields, guessed types)."""
    img = Image(path)
    descs = descriptors(img)
    vts = vtables(img, descs)
    cls_fns, fns, starts, containing = vtable_functions(img, vts)

    span = [f for s in cls_fns.values() for f in s]
    if not span:
        sys.exit("no commandautomake vtables found")
    lo = min(f[0] for f in span)
    hi = max(f[1] for f in span)
    leas, calls = disassemble(img, lo, hi)

    # Identical codecs are folded together by the linker, so a function in
    # several classes' vtables is usually one command's codec shared with
    # another whose field list is character-for-character the same. Only a
    # function shared far more widely than that is a generic helper.
    owners = collections.Counter(f for s in cls_fns.values() for f in s)

    _, iva, ivsize, _, _ = img.section(".idata")
    strings = collections.defaultdict(list)
    vt_owner = {vt: cls for cls, addrs in vts.items() for vt in addrs}
    ctor_of = collections.defaultdict(set)
    for at, target in leas:
        if target in vt_owner:
            f = containing(at)
            if f:
                ctor_of[vt_owner[target]].add(f)
        if not iva <= target < iva + ivsize:
            continue
        text = img.string(target)
        if text is None:
            continue
        f = containing(at)
        if f:
            strings[f].append((at, target, text))

    # The most common call immediately after a key is the key comparison.
    following = collections.Counter()
    call_at = [c[0] for c in calls]
    for refs in strings.values():
        for at, _, _ in refs:
            j = bisect.bisect_right(call_at, at)
            if j < len(calls) and calls[j][0] - at < 0x20:
                following[calls[j][1]] += 1
    key_compare = following.most_common(1)[0][0] if following else KEY_COMPARE

    # The constructor installs the command's own name as the default `msgid`,
    # and it is the one function that also names the class's vtable.
    named = {}
    for cls, funcs in ctor_of.items():
        seen = {s for f in funcs for _, _, s in strings.get(f, []) if s.startswith("CMD_")}
        if len(seen) == 1:
            named[cls] = seen.pop()

    out = {}
    urltypes = {}
    for cls, funcs in ctor_of.items():
        command = named.get(cls)
        if command and cls.endswith("Option@commandautomake@@"):
            defaults = [s for f in sorted(funcs) for _, _, s in sorted(strings.get(f, [])) if not s.startswith("CMD_")]
            if defaults:
                urltypes[command] = defaults[0]
    for cls, funcs in cls_fns.items():
        command = named.get(cls)
        if not command:
            continue
        stem = cls[len(".?AVCmd") : -len("@commandautomake@@")]
        for suffix in ("Option", "Result"):
            if stem.endswith(suffix):
                break
        else:
            continue
        fields, types, checked = [], {}, {}
        for f in sorted(funcs):
            if owners[f] > 8:
                continue
            refs = [r for r in strings.get(f, []) if not r[2].startswith("CMD_")]
            if len(refs) < 2:
                continue
            # Only the reply is decoded. A request class's codec builds the
            # document instead of reading one, so there is no key comparison
            # to read a type off and the same scan would report every string
            # field as a number.
            if suffix == "Result":
                types.update(classify(refs, calls, f[1], key_compare, lo, hi))
                checked.update(classify_document(refs, calls, f[1]))
            fields.extend(r[2] for r in refs)
        # The client's own check beats a guess from a branch layout.
        types.update(checked)
        keep, seen = [], set()
        for name in fields:
            if name in MARKERS or name in seen:
                continue
            seen.add(name)
            keep.append(name)
        request, reply, kinds = out.setdefault(command, ([], [], {}))
        (request if suffix == "Option" else reply).extend(keep)
        kinds.update(types)
    for command, (request, _, _) in out.items():
        if any(f.rstrip("=") == "urltype" for f in request) and command in urltypes:
            HTTP_KINDS[command] = urltypes[command]
    return out


# Filled by `extract`: HTTP command -> the `urltype` its request carries.
HTTP_KINDS = {}


KEY = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)=")
# A quoted value ends at the quote whose comma is followed by another key, or
# at end of line. `info_body` carries unescaped quotes of its own, so the
# closing quote cannot be found by looking for the next one.
QUOTE_END = re.compile(r'"(?=,[A-Za-z_][A-Za-z0-9_]*=|$)')


def capture_pairs(body):
    """Top-level field -> wire type, for one decoded line of a session log."""
    pairs = {}
    i = 0
    while i < len(body):
        m = KEY.match(body, i)
        if not m:
            i += 1
            continue
        key, j = m.group(1), m.end()
        if body[j] == '"':
            end = QUOTE_END.search(body, j + 1)
            i = (end.end() if end else len(body)) + 1
            pairs[key] = "text"
        elif body[j] in "[{":
            depth, end = 0, j
            while end < len(body):
                if body[end] in "[{":
                    depth += 1
                elif body[end] in "]}":
                    depth -= 1
                    if depth == 0:
                        break
                end += 1
            i = end + 2
            pairs[key] = "record"
        else:
            end = body.find(",", j)
            i = len(body) if end < 0 else end + 1
            pairs[key] = "number"
    return pairs


def capture_fields(text):
    """Command -> {field: observed wire type}, from a decoded session log.

    Only the top level of each record is read. A nested record's own members
    are named by the same flat field list the extraction produces, so they are
    checked as names and not as types.
    """
    out = collections.defaultdict(dict)
    for block in re.finditer(r"\[(c2s|s2c)\][^\n]*\n\s+(.*)", text):
        side, body = block.group(1), block.group(2)
        name = re.search(r'msgid="([^"]+)"', body)
        if not name:
            continue
        out[(name.group(1), side)].update(capture_pairs(body))
    return out


def verify(path, capture_path):
    schema = extract(path)
    seen = capture_fields(open(capture_path).read())
    missing, checked = [], 0
    agree = disagree = 0
    for (command, side), pairs in sorted(seen.items()):
        if command not in schema:
            print(f"MISSING COMMAND {command}")
            continue
        request, reply, kinds = schema[command]
        known = set(request if side == "c2s" else reply)
        for field, wire in sorted(pairs.items()):
            checked += 1
            if field not in known:
                missing.append(f"{command} {side} {field}")
                continue
            guess = kinds.get(field)
            if guess is None:
                continue
            if guess == wire:
                agree += 1
            else:
                disagree += 1
                print(f"  type {command} {side} {field}: extracted {guess}, wire {wire}")
    print(f"\n{checked} fields in the capture, {len(missing)} not in the extraction")
    for m in missing:
        print(f"  missing {m}")
    total = agree + disagree
    if total:
        print(f"types: {agree}/{total} agree with the wire ({100 * agree // total}%)")


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__.strip().splitlines()[-1].strip())
    if len(sys.argv) > 2 and sys.argv[2] == "--verify":
        verify(sys.argv[1], sys.argv[3])
        return
    if len(sys.argv) > 2 and sys.argv[2] == "--urltypes":
        extract(sys.argv[1])
        for command in sorted(HTTP_KINDS):
            print(f"{command} {HTTP_KINDS[command]}")
        print(f"\n{len(HTTP_KINDS)} HTTP commands", file=sys.stderr)
        return
    wanted = sys.argv[2] if len(sys.argv) > 2 else ""
    schema = extract(sys.argv[1])
    for command in sorted(schema):
        if wanted and wanted not in command:
            continue
        request, reply, kinds = schema[command]
        print(command)
        print(f"    sends: {', '.join(request)}")
        reads = [f"{f}:{kinds[f]}" if f in kinds else f for f in reply]
        print(f"    reads: {', '.join(reads)}")
    print(f"\n{len(schema)} commands", file=sys.stderr)


if __name__ == "__main__":
    main()
