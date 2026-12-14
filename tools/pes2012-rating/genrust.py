import json, struct, random
from emu import Emu
from port import F, C, TABLE, rate, field
def f32(x): return struct.unpack('<f', struct.pack('<f', x))[0]
def short(x):
    v = f32(x)
    for p in range(1, 10):
        s = '%.*g' % (p, v)
        if f32(float(s)) == v:
            if '.' not in s and 'e' not in s: s += '.0'
            return s
used = set([2])
for cls in TABLE:
    for k, fid, w in C[str(cls)][1]: used.add(fid)
out = []
out.append("const FIELDS: [FieldSpec; %d] = [" % len(used))
for i in sorted(used):
    off, size, sh, mask, cap = F[i]
    out.append("    FieldSpec { id: %d, offset: %d, bytes: %d, shift: %d, mask: %#x, cap: %d }," % (i, off, size, sh, mask, cap))
out.append("];\n")
out.append("/// One block per registered position 0 to 13, in the order of the position-to-class byte table.")
out.append("const CLASSES: [Class; 14] = [")
for pos, cls in enumerate(TABLE[:14]):
    bonus, terms = C[str(cls)]
    out.append("    // position %d, class %d" % (pos, cls))
    out.append("    Class {\n        bonus_position: %d,\n        bonus: %s,\n        steps: &[" % (bonus[0], short(bonus[1])))
    for kind, fid, w in terms:
        out.append("            %s(%d, %s)," % ('Flag' if kind == 'flag' else 'Excess', fid, short(w)))
    out.append("        ],\n    },")
out.append("];")
open('tables.rs', 'w').write('\n'.join(out))
# vectors
e = Emu(); random.seed(2012)
vec = []
def add(b):
    pos = field(b, 2)
    r = e.rate(b, pos); assert r == rate(b, pos)
    vec.append((b.hex(), r))
for pos in range(15):
    for _ in range(3):
        b = bytearray(random.randrange(256) for _ in range(44))
        b[1] = (b[1] & 0x0f) | (pos << 4)
        add(bytes(b))
# biased: ability bytes high
for pos in range(15):
    b = bytearray(random.randrange(60, 100) for _ in range(44))
    b[0] = random.randrange(256); b[1] = (b[1] & 0x0f) | (pos << 4)
    add(bytes(b))
add(bytes(44)); add(bytes([0xff]*44))
open('vectors.txt', 'w').write('\n'.join('        ("%s", %d),' % v for v in vec))
print(len(vec), sorted(set(r for _, r in vec))[:5], max(r for _, r in vec))
