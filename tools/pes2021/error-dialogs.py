#!/usr/bin/env python3
"""Which dialog PES 2021 shows for a command's result name.

Reads two things out of the operator's own install, writes nothing into the
repository beyond what you redirect:

  * the client's command/error table: 24-byte rows of (command name pointer,
    result name pointer, u32 message id) in a flat dump of the running image
    (a local client-run script; offset = virtual address - 0x140000000).
    The lookup is the function at 0x14116b880: it compares the command name,
    then the result name, and returns the row's message id.
  * the text archive: Data/dt20_eng_x64.cpk, eng/string/all.str, extracted with
        cargo run -p pes-gamedata --example extract -- <cpk> eng/string/all.str all.str
    A message id is (section << 16) | record. The section number is the
    second u32 of each block header (tools/pes2021/str21.py reads it);
    the client resolves it at 0x14149d6e0.

  error-dialogs.py <image> <all.str> table [name ...]   rows of the table
  error-dialogs.py <image> <all.str> names              result names + enum index
  error-dialogs.py <image> <all.str> code <CMD> <ERR>   the "C_xxxx_nnnn" code

A message id of 0 or 0xffffffff in a row matches no text section: the row
names the pair but gives it no text of its own.
"""
import re, struct, sys

B = 0x140000000

def load(image):
    return open(image, 'rb').read()

def cstr(d, va):
    o = va - B
    if not 0 <= o < len(d) - 1:
        return None
    e = d.index(b'\0', o)
    return d[o:e].decode('latin1')

def texts(path):
    buf = open(path, 'rb').read()
    n, = struct.unpack_from('<I', buf, 0)
    out = {}
    for b in range(n):
        off, size, noff = struct.unpack_from('<III', buf, 8 + b * 12)
        name = buf[noff:buf.index(b'\0', noff)].decode()
        cnt, sec = struct.unpack_from('<II', buf, off)
        for i in range(cnt):
            sid, bl, cl, so = struct.unpack_from('<IHHI', buf, off + 8 + i * 12)
            out[(sec, sid)] = (name, buf[off + so: off + so + bl - 1].decode('utf-8', 'replace'))
    return out

def table(d):
    """Rows of the command/error table, found by shape: 24-byte rows whose
    first two pointers name a CMD_ and an ERR_ string."""
    def ok(a):
        c, e = struct.unpack_from('<QQ', d, a - B)
        s, t = cstr(d, c) if B < c < B + len(d) else None, cstr(d, e) if B < e < B + len(d) else None
        return bool(s and t and s.startswith('CMD_') and t.startswith('ERR_'))
    # Anchor on any CMD_SET_CURRENTPLAYER / ERR_REFUSED row.
    i = d.find(b'CMD_SET_CURRENTPLAYER\0')
    anchor = None
    while i >= 0 and anchor is None:
        va = B + i
        p = struct.pack('<Q', va)
        j = d.find(p)
        while j >= 0:
            if ok(B + j):
                anchor = B + j
                break
            j = d.find(p, j + 1)
        i = d.find(b'CMD_SET_CURRENTPLAYER\0', i + 1)
    if anchor is None:
        raise SystemExit('table not found')
    s = anchor
    while ok(s - 24):
        s -= 24
    rows = []
    while ok(s):
        c, e, code = struct.unpack_from('<QQI', d, s - B)
        rows.append((cstr(d, c), cstr(d, e), code))
        s += 24
    return rows

def names(d):
    """Result names in the client's enum order, by reading the initialiser that
    interns them: lea rcx,[name]; call; mov [slot],rax. The index is the slot
    number counted down from the NOERR slot's address."""
    # lea rcx,[name]; call intern; ... mov [slot],rax. Other enums are interned
    # by the same call, so keep the call target with the most ERR_ names.
    pat = re.compile(rb'\x48\x8d\x0d(....)\xe8(....)', re.S)
    by_target = {}
    for m in pat.finditer(d):
        at = m.start()
        lea_va = B + at + 7 + struct.unpack('<i', m.group(1))[0]
        name = cstr(d, lea_va) if B <= lea_va < B + len(d) else None
        if not name or not re.fullmatch(r'ERR_[A-Z0-9_]+', name):
            continue
        target = B + at + 12 + struct.unpack('<i', m.group(2))[0]
        st = re.compile(rb'\x48\x89\x05(....)', re.S).search(d, at + 12, at + 12 + 24)
        if not st:
            continue
        slot = B + st.start() + 7 + struct.unpack('<i', st.group(1))[0]
        by_target.setdefault(target, []).append((slot, name))
    found = max(by_target.values(), key=len)
    # NOERR, index 0, is the one name stored without a trailing instruction
    # this scan matches; its slot is just below the lowest ERR_ slot.
    base = min(a for a, n in found) - 8
    found.append((base, 'NOERR'))
    return {n: (a - base) // 8 for a, n in found}

def msg_hash(s):
    t = [0] * 4
    for i, c in enumerate(s.encode()):
        t[i % 4] += c - 256 if c > 127 else c
    return ''.join(chr(65 + x % 26) for x in t)

def main():
    if len(sys.argv) < 4:
        print(__doc__); return
    d, tx, cmd = load(sys.argv[1]), texts(sys.argv[2]), sys.argv[3]
    args = sys.argv[4:]
    if cmd == 'table':
        for c, e, code in table(d):
            if args and e not in args and c not in args:
                continue
            t = tx.get((code >> 16, code & 0xffff))
            where = f'({code >> 16},{code & 0xffff})' if t else {0: '0', 0xffffffff: '-1'}.get(code, hex(code))
            line = t[1].split('\n')[0] if t else ''
            print(f'{c}\t{e}\t{where}\t{line!r}')
    elif cmd == 'names':
        for n, i in sorted(names(d).items(), key=lambda x: x[1]):
            print(i, n)
    elif cmd == 'code':
        i = names(d)[args[1]]
        print(f'C_{msg_hash(args[0])}_{i:04d}')

main()
