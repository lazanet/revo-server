"""Find a phrase inside an archive's ESYS-compressed blobs, without unpacking it.

Answers "is this string anywhere in this archive" without extracting it, which
is the question worth asking before writing an extractor for a format you only
half understand. Scans for the ESYS marker directly rather than walking the
table of contents, so it also sees blobs the TOC describes wrongly.

Uses mmap rather than read(), because slurping a 1.5 GB archive is what got a
previous scan killed by the OOM reaper.
"""
import mmap, re, sys, zlib

needles = [n.encode() for n in sys.argv[2:]]
with open(sys.argv[1], "rb") as fh:
    mm = mmap.mmap(fh.fileno(), 0, access=mmap.ACCESS_READ)
    hits = 0
    for m in re.finditer(rb"WESYS", mm):
        start = m.start() - 3
        if start < 0 or len(mm) - start < 16:
            continue
        flag = mm[start + 2]
        if not flag & 1:
            continue
        # Feed a generous window through a streaming decompressor rather than
        # trusting the size field. zlib.decompress on a slice that stops short
        # of the stream's end raises, and swallowing that error silently is how
        # a blob gets skipped without anything saying so.
        size = int.from_bytes(mm[start + 8 : start + 12], "little")
        window = max(size * 2 + 4096, 8 << 20)
        obj = zlib.decompressobj()
        try:
            blob = obj.decompress(mm[start + 16 : start + 16 + window])
        except zlib.error:
            continue
        if not blob:
            continue
        for n in needles:
            if n in blob:
                at = blob.index(n)
                print(f"{sys.argv[1].split('/')[-1]} esys@{start:#x} len={len(blob)} :: {n.decode()}")
                print("   ", blob[max(0, at - 90) : at + 130])
                hits += 1
        del blob
    print(f"-- {hits} hits", file=sys.stderr)
