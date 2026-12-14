"""Write fields.json: the bit-field table of PES 2012's player field getter.

Reads the switch of 0x11a52c0 from its Ghidra decompile (ov15.c-style text,
argv[1]) and the per-id caps from the table at 0x1549060 in the image
(argv[2], pes2012.exe). Output: id -> [byte offset, bytes, shift, mask, cap].
"""
import json, re, struct, sys

src = open(sys.argv[1]).read()
img = open(sys.argv[2], 'rb').read()
body = src[src.index('uint __thiscall FUN_011a52c0'):src.index('FUN_011a79d0')]
out = {}
for c, e in re.findall(r'case (0x[0-9a-f]+|\d+):\s*\n\s*uVar1 = ([^;]+);', body):
    i, e = int(c, 0), e.strip()
    if m := re.fullmatch(r'\(uint\)\*\(byte \*\)\(\(int\)param_1 \+ (0x[0-9a-f]+|\d+)\)', e):
        off, size, sh, mask = int(m[1], 0), 1, 0, 0xff
    elif m := re.fullmatch(r'\*\(byte \*\)\(\(int\)param_1 \+ (0x[0-9a-f]+|\d+)\) & (0x[0-9a-f]+|\d+)', e):
        off, size, sh, mask = int(m[1], 0), 1, 0, int(m[2], 0)
    elif m := re.fullmatch(r'\*\(ushort \*\)\(\(int\)param_1 \+ (0x[0-9a-f]+|\d+)\) & (0x[0-9a-f]+|\d+)', e):
        off, size, sh, mask = int(m[1], 0), 2, 0, int(m[2], 0)
    else:
        m = re.fullmatch(r'(?:\*param_1|param_1\[(\d+)\])(?: >> (0x[0-9a-f]+|\d+))?(?: & (0x[0-9a-f]+|\d+))?', e)
        assert m, (c, e)
        off, size = int(m[1] or 0) * 4, 4
        sh = int(m[2], 0) if m[2] else 0
        mask = int(m[3], 0) if m[3] else 0xffffffff >> sh
    at = 0x1549060 - 0x400000 + 4 * i
    out[i] = (off, size, sh, mask, struct.unpack('<I', img[at:at + 4])[0])
json.dump(out, open('fields.json', 'w'))
