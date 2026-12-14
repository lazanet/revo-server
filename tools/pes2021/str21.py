#!/usr/bin/env python3
"""Read PES 2021's Fox Engine string table (eng/string/all.str, unwrapped).

Extract it first:
  cargo run -p pes-gamedata --example extract -- <Data/dt20_eng_x64.cpk> eng/string/all.str all.str

Layout (observed, same as the studio's reader): u32 blockCount, u32 8, then
blockCount x (u32 offset, u32 size, u32 nameOffset); block = u32 count,
u32 unknown, count x (u32 id, u16 byteLen, u16 charLen, u32 strOffset), strings.

  str21.py all.str                 dump "block id text" lines
  str21.py all.str grep <regex>    only lines whose text matches
"""
import re, struct, sys

def parse(buf):
    n, = struct.unpack_from('<I', buf, 0)
    for b in range(n):
        off, size, noff = struct.unpack_from('<III', buf, 8 + b * 12)
        e = buf.index(b'\0', noff)
        name = buf[noff:e].decode()
        cnt, = struct.unpack_from('<I', buf, off)
        for i in range(cnt):
            sid, blen, clen, so = struct.unpack_from('<IHHI', buf, off + 8 + i * 12)
            yield name, sid, buf[off + so: off + so + blen - 1].decode('utf-8', 'replace')

if __name__ == '__main__':
    buf = open(sys.argv[1], 'rb').read()
    rx = re.compile(sys.argv[3], re.I) if len(sys.argv) > 3 else None
    for name, sid, text in parse(buf):
        if rx is None or rx.search(text):
            print(f"{name}\t{sid}\t{text!r}")
