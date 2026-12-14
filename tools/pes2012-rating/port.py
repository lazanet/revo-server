import json, struct, random, sys
from emu import Emu
F = {int(k): v for k, v in json.load(open('fields.json')).items()}
C = json.load(open('classes.json'))
TABLE = [0, 4, 3, 8, 9, 12, 19, 22, 23, 26, 29, 30, 33, 38, 0]
def f32(x): return struct.unpack('<f', struct.pack('<f', x))[0]
def field(b, i):
    off, size, sh, mask, cap = F[i]
    v = int.from_bytes(b[off:off+size], 'little') >> sh & mask
    return min(v, cap)
def rate(b, pos):
    p = TABLE[pos if pos < 15 else 13]
    bonus, terms = C[str(p)]
    s = f32(bonus[1]) if field(b, 2) == bonus[0] else 0.0
    for kind, fid, w in terms:
        v = field(b, fid)
        t = v * w if kind == 'flag' else max(v - 50, 0) * w
        s = f32(s + t)
    s = min(max(s, 1.0), 109.0)
    return int(s + 0.5)
if __name__ == '__main__':
    e = Emu(); n = int(sys.argv[1]); bad = 0
    random.seed(int(sys.argv[2]) if len(sys.argv) > 2 else 1)
    for k in range(n):
        b = bytes(random.randrange(256) for _ in range(44))
        pos = random.randrange(0, 16) if k % 3 else field(b, 2)
        a, c = e.rate(b, pos), rate(b, pos)
        if a != c:
            bad += 1
            if bad < 6: print('MISMATCH', b.hex(), pos, a, c)
    print('done', n, 'bad', bad)
