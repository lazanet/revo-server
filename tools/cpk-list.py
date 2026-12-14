#!/usr/bin/env python3
"""List and extract a CRI CPK archive, as the Fox Engine ships its data in.

The Fox Engine ships its data, including its Lua, in CPK archives. The format
is a header followed by `@UTF` tables: one describing the archive, one the
table of contents. Tables are sometimes masked with CRI's rolling XOR, which is
why this tries the plain read first and falls back.

Reading the table of contents needs no decompression, so this answers "what is
in here" cheaply, which is the question worth asking before writing an
extractor.

Usage:
    cpk-list.py <file.cpk> [substring-filter]
    cpk-list.py <file.cpk> --extract <substring> <out-dir>

Extraction handles stored entries only, which is what the flow scripts are:
their FileSize and ExtractSize are equal. A compressed entry is reported and
skipped rather than written wrong.
"""
import struct
import sys

TYPES = {0: "B", 1: "b", 2: "H", 3: "h", 4: "I", 5: "i", 6: "Q", 7: "q", 8: "f", 9: "d"}
SIZES = {0: 1, 1: 1, 2: 2, 3: 2, 4: 4, 5: 4, 6: 8, 7: 8, 8: 4, 9: 8, 0xA: 4, 0xB: 8}


def unmask(data):
    """CRI's rolling XOR, applied when a table does not start with @UTF."""
    out = bytearray(data)
    m = 0x0000655F
    for i in range(len(out)):
        out[i] ^= m & 0xFF
        m = (m * 0x00004115) & 0xFFFFFFFF
    return bytes(out)


def read_utf(blob):
    if blob[:4] != b"@UTF":
        blob = unmask(blob)
    if blob[:4] != b"@UTF":
        raise ValueError("not a UTF table, masked or otherwise")

    size = struct.unpack_from(">I", blob, 4)[0]
    body = blob[8 : 8 + size]
    rows_off, strings_off, data_off = struct.unpack_from(">III", body, 0)
    columns_n, row_len = struct.unpack_from(">HH", body, 16)
    rows_n = struct.unpack_from(">I", body, 20)[0]

    def string_at(offset):
        end = body.index(b"\x00", strings_off + offset)
        return body[strings_off + offset : end].decode("utf-8", "replace")

    columns, at = [], 24
    for _ in range(columns_n):
        flags = body[at]
        at += 1
        name = string_at(struct.unpack_from(">I", body, at)[0])
        at += 4
        storage, kind = flags & 0xF0, flags & 0x0F
        constant = None
        if storage == 0x30:
            constant, at = read_value(body, at, kind, string_at)
        columns.append((name, kind, storage, constant))

    rows = []
    for r in range(rows_n):
        at = rows_off + r * row_len
        row = {}
        for name, kind, storage, constant in columns:
            if storage == 0x30:
                row[name] = constant
            elif storage == 0x10:
                row[name] = 0
            else:
                row[name], at = read_value(body, at, kind, string_at)
        rows.append(row)
    return rows


def read_value(body, at, kind, string_at):
    if kind in TYPES:
        fmt = ">" + TYPES[kind]
        return struct.unpack_from(fmt, body, at)[0], at + SIZES[kind]
    if kind == 0xA:
        return string_at(struct.unpack_from(">I", body, at)[0]), at + 4
    if kind == 0xB:
        offset, length = struct.unpack_from(">II", body, at)
        return f"<bytes {length}>", at + 8
    raise ValueError(f"unknown column type {kind:#x}")


def extract(data, toc, content_offset, wanted, out_dir):
    import os

    written = 0
    for row in toc:
        name = f"{row.get('DirName', '')}/{row.get('FileName', '')}".lstrip("/")
        if wanted not in name.lower():
            continue
        size, full = row.get("FileSize", 0), row.get("ExtractSize", 0)
        start = content_offset + row.get("FileOffset", 0)
        if size != full:
            print(f"skipped (compressed): {name}", file=sys.stderr)
            continue
        target = os.path.join(out_dir, name)
        os.makedirs(os.path.dirname(target), exist_ok=True)
        blob = data[start : start + size]
        blob = unwrap_esys(blob, name)
        with open(target, "wb") as out:
            out.write(blob)
        written += 1
    print(f"-- wrote {written} files", file=sys.stderr)


def unwrap_esys(blob, name):
    """Unwrap the Fox Engine ESYS container, if this blob is one.

    Observed across PES 2013, 2017 and 2021 archives: only bytes 3..8 are
    fixed (b"WESYS"). Bytes 0-1 are a version and byte 2 is a flag whose bit 0
    selects zlib; matching the whole eight bytes as a magic misses most real
    entries. The u32 at 0x08 is the compressed size and the u32 at 0x0c the
    decompressed size, which the inflated length is checked against.
    """
    if len(blob) < 16 or blob[3:8] != b"WESYS":
        return blob
    if not blob[2] & 1:
        return blob
    import zlib

    expect = int.from_bytes(blob[12:16], "little")
    try:
        out = zlib.decompress(blob[16:])
    except zlib.error as e:
        print(f"{name}: ESYS payload did not inflate: {e}", file=sys.stderr)
        return blob
    if expect and len(out) != expect:
        print(
            f"{name}: ESYS inflated to {len(out)} bytes, header said {expect}",
            file=sys.stderr,
        )
    return out


def main():
    path = sys.argv[1]
    wanted = sys.argv[2].lower() if len(sys.argv) > 2 else None
    data = open(path, "rb").read(0x10000000)
    if data[:4] != b"CPK ":
        raise SystemExit("not a CPK")

    header = read_utf(data[16:])[0]
    toc_offset = header.get("TocOffset", 0)
    toc = read_utf(data[toc_offset + 16 : toc_offset + 16 + 0x4000000])

    if wanted == "--extract":
        data = open(path, "rb").read()
        # File offsets count from whichever of the TOC and the content comes
        # first. Retail packs keep the TOC first, so that is TocOffset, and
        # ContentOffset there reads every file 4096 bytes late; FL27's packs
        # keep it last, so there it is ContentOffset, and TocOffset reads past
        # the end. pes-editing-studio's cpk.js `contentBase` is the same rule.
        base = min(header.get("TocOffset", 0), header.get("ContentOffset", 1 << 62))
        extract(data, toc, base, sys.argv[3].lower(), sys.argv[4])
        return

    shown = 0
    for row in toc:
        name = f"{row.get('DirName', '')}/{row.get('FileName', '')}".lstrip("/")
        if wanted and wanted not in name.lower():
            continue
        print(f"{row.get('FileSize', 0):>10}  {row.get('ExtractSize', 0):>10}  {name}")
        shown += 1
    print(f"-- {shown} of {len(toc)} entries", file=sys.stderr)


if __name__ == "__main__":
    main()
