#!/usr/bin/env python3
"""Find code references to an address in a dumped 64-bit PE.

x86-64 code names data with RIP-relative displacements (`lea r64,[rip+d32]`,
`mov r,[rip+d32]`, `cmp [rip+d32],imm`) and functions with `call rel32` /
`jmp rel32`, never with an absolute immediate, so `tools/xref-pe32.py`'s scan
for the target's address finds nothing. This scans every 4-byte window of the
code range for a displacement that lands on the target from the byte after the
window (plus 0-4 bytes of trailing immediate, which RIP-relative addressing
counts in). It reports which opcode bytes precede the displacement so a `lea`
(8D), a call (E8) and a table load can be told apart. A hit is a candidate, not
proof: a random 4-byte value can land on the target, and the preceding bytes
are what decide it.

The input is a flat dump (file offset == RVA, as a local client-run script
writes) or the unmapped copy `tools/pe32-unmap.py` makes. The code extent comes
from the `.pdata` table, so a protection-renamed section table does not matter.

Usage: xref-pe64.py <dump> <hex VA or RVA>[,<more>...] [--call] [--n 40]
  --call   only report E8/E9 (call/jmp rel32) hits
"""
import array
import mmap
import struct
import sys


def main():
    args = sys.argv[1:]
    only_call = "--call" in args
    limit = 60
    if "--n" in args:
        limit = int(args[args.index("--n") + 1])
    pos = [a for a in args if not a.startswith("--") and not a.isdigit()]
    f = open(pos[0], "rb")
    data = mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ)
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    opt = pe + 24
    base = struct.unpack_from("<Q", data, opt + 24)[0]
    # Several targets (comma separated) share one pass over the code.
    targets = []
    for t in pos[1].split(","):
        t = int(t, 16)
        targets.append(t - base if t >= base else t)
    rva, size = struct.unpack_from("<II", data, opt + 112 + 3 * 8)
    # Merge the .pdata function ranges into code runs, so the scan skips the
    # data that makes up most of a protected image.
    funcs = sorted(
        struct.unpack_from("<II", data, rva + i * 12) for i in range(size // 12)
    )
    runs = []
    for b, e in funcs:
        if b == 0:
            continue
        if runs and b - runs[-1][1] < 0x2000:
            runs[-1][1] = max(runs[-1][1], e)
        else:
            runs.append([b, e])
    hits = []
    for lo, hi in runs:
        lo &= ~3
        buf = bytes(data[lo : hi + 8])
        for k in range(4):
            seg = buf[k : k + (len(buf) - k) // 4 * 4]
            arr = array.array("i")
            arr.frombytes(seg)
            # element j sits at RVA lo+k+4j; it hits when disp == target-(end of
            # the instruction), and the instruction ends 4+trail bytes on.
            want = {
                tg - (lo + k) - 4 - t: (t, tg) for tg in targets for t in (0, 1, 2, 4)
            }
            for j, v in enumerate(arr):
                w = v + 4 * j
                if w in want:
                    at = lo + k + 4 * j
                    off = at - lo
                    hits.append((at, want[w], buf[max(0, off - 3) : off]))
    shown = 0
    for at, (trail, tg), pre in hits:
        kind = "call" if pre[-1:] == b"\xe8" else "jmp" if pre[-1:] == b"\xe9" else "lea" if pre[-2:-1] and pre[-2:-1][0] in (0x48, 0x4C) and pre[-1:] == b"\x05" else "?"
        # lea r64,[rip+d]: 48/4c 8d modrm(05|0d|15|1d|25|2d|35|3d)
        if len(pre) >= 3 and pre[-3] in (0x48, 0x4C) and pre[-2] == 0x8D:
            kind = "lea"
        elif len(pre) >= 2 and pre[-2] == 0x8B or (len(pre) >= 3 and pre[-2] == 0x8B):
            kind = "mov-load"
        if only_call and kind not in ("call", "jmp"):
            continue
        print(f"{base + at:#x}  {kind:<8} target={base + tg:#x} trail={trail} pre={pre.hex()}")
        shown += 1
        if shown >= limit:
            break
    print(f"{len(hits)} candidate hits", file=sys.stderr)


if __name__ == "__main__":
    main()
