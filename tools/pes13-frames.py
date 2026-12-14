"""Walk a --raw pes-proxy capture as framed packets, per connection per direction.

The XOR key cycles over the whole stream, so a record read off the wire is only
decodable at its own offset. Reassembling per (conn, dir) first is what makes
the frame walk possible, and it is what shows packet ids other than the
key-value envelope's 0x0060.
"""
import json, sys, collections
XOR = bytes([0x5b, 0x9f, 0x2e, 0x64])

streams = collections.OrderedDict()
for line in open(sys.argv[1]):
    r = json.loads(line)
    if "bytes" not in r:
        continue
    key = (r["conn"], r["port"], r["dir"])
    streams.setdefault(key, bytearray()).extend(bytes.fromhex(r["bytes"]))

for (conn, port, d), raw in streams.items():
    plain = bytes(b ^ XOR[i % 4] for i, b in enumerate(raw))
    off, n = 0, 0
    while off + 8 <= len(plain):
        pid = int.from_bytes(plain[off:off+2], "big")
        ln = int.from_bytes(plain[off+2:off+4], "big")
        cnt = int.from_bytes(plain[off+4:off+8], "big")
        body = plain[off+8: off+8+16+ln]
        print(f"conn{conn} port{port} {d} id=0x{pid:04x} len={ln} count={cnt} "
              f"md5={body[:16].hex()} body[0:24]={body[16:40].hex()}")
        off += 8 + 16 + ln
        n += 1
        if ln == 0 and pid == 0:
            break
    if off != len(plain):
        print(f"conn{conn} port{port} {d}  !! {len(plain)-off} trailing bytes after {n} frames")
