#!/usr/bin/env python3
"""Extract a zip member compressed with LZMA (method 14).

Python's zipfile and most `unzip` builds refuse method 14, which is how the
a public forum PES 2013 capture is packed. The member is a 4-byte header, then 5 bytes
of LZMA1 properties, then a raw LZMA1 stream of known output length.

    ./unzip-lzma.py archive.zip member.pcap out.pcap
"""
import lzma
import struct
import sys
import zipfile


def extract(archive: str, member: str) -> bytes:
    z = zipfile.ZipFile(archive)
    info = z.getinfo(member)
    if info.compress_type != 14:
        return z.read(member)

    z.fp.seek(info.header_offset)
    local = z.fp.read(30)
    name_len, extra_len = struct.unpack("<HH", local[26:30])
    z.fp.seek(info.header_offset + 30 + name_len + extra_len)
    blob = z.fp.read(info.compress_size)

    # blob[0:4] is the zip-specific LZMA header (version, properties size).
    props = blob[4:9]
    filters = [lzma._decode_filter_properties(lzma.FILTER_LZMA1, props)]
    dec = lzma.LZMADecompressor(format=lzma.FORMAT_RAW, filters=filters)
    out = dec.decompress(blob[9:], info.file_size)
    if len(out) != info.file_size:
        raise SystemExit(f"expected {info.file_size} bytes, decompressed {len(out)}")
    return out


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit(__doc__)
    open(sys.argv[3], "wb").write(extract(sys.argv[1], sys.argv[2]))
    print(f"wrote {sys.argv[3]}")
