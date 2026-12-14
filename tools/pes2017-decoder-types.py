#!/usr/bin/env python3
"""Read each command's field types out of its own decoder.

`pes2017-command-schema.py` classifies types by scanning the whole image for a
key push followed by a type helper within a byte window. That is fast and it is
not complete: a helper far enough from its key is missed, and a field the scan
misses looks exactly like a field with no conversion at all. Two fields of
`CMD_SET_CURRENTPLAYER` were missed that way, and both are text - sending
either as a number gives the client an empty string and it dies in `strtol`.

So this does it per command instead. For each generated `Cmd<Name>Result`
class it walks MSVC RTTI to the decoder, disassembles that one function, and
classifies every key it compares. Slower, and the answer is trustworthy:
"no conversion" means the decoder really has none, rather than the scan not
having found one.

    pes2017-decoder-types.py <exe> [command-substring]
"""
import re
import struct
import subprocess
import sys

# What the decoder does with a value, by the helper it calls after matching the
# key. Identified from fields established independently: `max_division` is
# known text and `player_data` and `manner` are known documents, and this
# recovers all three without being told.
HANDLERS = {0x02BF0F8F: "text", 0x040032B2: "nested"}


def sections(data):
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    count = struct.unpack_from("<H", data, pe + 6)[0]
    opt = struct.unpack_from("<H", data, pe + 20)[0]
    base = struct.unpack_from("<I", data, pe + 24 + 28)[0]
    at = pe + 24 + opt
    out = []
    for i in range(count):
        entry = at + i * 40
        name = data[entry : entry + 8].rstrip(b"\0").decode("ascii", "replace")
        vsize, va, rsize, raw = struct.unpack_from("<IIII", data, entry + 8)
        out.append((name, base + va, vsize, raw, rsize))
    return out


class Image:
    def __init__(self, path):
        self.path = path
        self.data = open(path, "rb").read()
        self.secs = sections(self.data)

    def offset(self, va):
        for _, sva, vsize, raw, rsize in self.secs:
            if sva <= va < sva + vsize:
                inside = va - sva
                return raw + inside if inside < rsize else None
        return None

    def word(self, va):
        at = self.offset(va)
        return struct.unpack_from("<I", self.data, at)[0] if at is not None else None

    def string(self, va):
        at = self.offset(va)
        if at is None:
            return None
        try:
            end = self.data.index(b"\0", at)
        except ValueError:
            return None
        text = self.data[at:end]
        if not 1 < len(text) < 48 or not all(32 <= c < 127 for c in text):
            return None
        return text.decode("ascii")


def result_classes(image):
    """Every generated result class, with its type descriptor."""
    for match in re.finditer(rb"\.\?AVCmd([A-Za-z0-9_]+)Result@commandautomake@@\x00", image.data):
        name = match.group(1).decode("ascii")
        # The descriptor's name sits 8 bytes into it.
        for _, sva, _, raw, rsize in image.secs:
            if raw <= match.start() < raw + rsize:
                yield name, sva + (match.start() - raw) - 8
                break


def decoder_of(image, descriptor):
    """The decode function, through the complete object locator and vtable.

    The chain is the one `tools/rtti-pe32.py` documents: a locator points at the
    descriptor from its `pTypeDescriptor` field at +0x0c, and a vtable holds
    that locator in the slot before its first entry. These generated classes
    have two vtables and the decoder is slot 2 of the one whose slots are code.
    """
    def to_va(offset):
        for _, sva, _, raw, rsize in image.secs:
            if raw <= offset < raw + rsize:
                return sva + offset - raw
        return None

    found = []
    for ref in re.finditer(re.escape(struct.pack("<I", descriptor)), image.data):
        ref_va = to_va(ref.start())
        if ref_va is None:
            continue
        locator = ref_va - 0x0C
        for vt_ref in re.finditer(re.escape(struct.pack("<I", locator)), image.data):
            slot = to_va(vt_ref.start())
            if slot is None:
                continue
            vtable = slot + 4
            entries = [image.word(vtable + 4 * i) for i in range(4)]
            if not entries[0] or not 0x2A00000 < entries[0] < 0x4800000:
                continue
            candidate = entries[2]
            # Slot 2 is the decoder on the vtable that has one; the other
            # vtable of these classes carries a thunk there instead.
            for candidate in entries:
                if candidate and 0x2A00000 < candidate < 0x4800000:
                    found.append(candidate)
    # Every code slot of every vtable this class has. A class carries two, the
    # decoder is not always the same slot between them, and a field's type is
    # the same wherever it is read, so classifying all of them and merging is
    # both simpler and harder to get wrong than guessing which slot is which.
    return sorted(set(found))


def classify(image, start, length=0x3000):
    """Every key the decoder compares, and what it does with the value."""
    dump = subprocess.run(
        ["objdump", "-d", "--start-address", hex(start),
         "--stop-address", hex(start + length), "-M", "intel", image.path],
        capture_output=True, text=True,
    ).stdout
    fields, key = {}, None
    for line in dump.splitlines():
        pushed = re.search(r"push\s+(0x2[0-9a-f]{6})", line)
        if pushed:
            text = image.string(int(pushed.group(1), 16))
            if text:
                key = text
            continue
        called = re.search(r"call\s+(0x[0-9a-f]+)", line)
        if called and key:
            target = int(called.group(1), 16)
            if target in HANDLERS:
                fields.setdefault(key, HANDLERS[target])
    return fields


def main():
    image = Image(sys.argv[1])
    wanted = sys.argv[2] if len(sys.argv) > 2 else ""
    for name, descriptor in result_classes(image):
        if wanted and wanted.lower() not in name.lower():
            continue
        decoders = decoder_of(image, descriptor)
        if not decoders:
            print(f"Cmd{name}Result: no decoder found")
            continue
        fields = {}
        for decode in decoders:
            for field, kind in classify(image, decode).items():
                fields.setdefault(field, kind)
        converting = {k: v for k, v in fields.items() if k not in ("msgid", "result")}
        print(f"Cmd{name}Result")
        if converting:
            for field, kind in converting.items():
                print(f"    {field}: {kind}")
        else:
            print("    (no field is converted; all plain scalars)")


if __name__ == "__main__":
    main()
