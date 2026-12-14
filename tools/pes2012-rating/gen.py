import sys, io, contextlib, json
from sym import *
def flatten(e):
    # returns (bonus_expr, [terms in order])
    terms = []
    while True:
        if e[0] == 'r32':
            inner = e[1]
            assert inner[0] == 'add', inner
            term, rest = inner[1], inner[2]
            assert rest[0] == 'f32', rest
            terms.append(term); e = rest[1]
        else:
            return e, terms[::-1]
def term(t):
    # -> ('flag', id, w) | ('excess', id, w)
    if t[0] == 'ite':
        c, a, b = t[1], t[2], t[3]
        # lt(f,50): a = 0-ish, b= excess ; gt(50,f): same
        assert c[0] in ('lt', 'gt'), t
        assert a[0]=='mul' and b[0]=='mul', t
        def split(m):
            return (m[1], m[2]) if m[2][0] != 'c' or m[1][0]=='c' and False else (m[2], m[1])
        # find the constant weight: the operand that is ('c', w) and common to both
        w = None
        for cand in (a[1], a[2]):
            if cand[0]=='c' and cand in (b[1], b[2]) and cand != ('c', 0.0): w = cand[1]
        assert w is not None, t
        za = a[2] if a[1] == ('c', w) else a[1]
        assert za == ('c', 0.0), t
        x = b[2] if b[1] == ('c', w) else b[1]
        assert x[0]=='sub' and x[1][0]=='int' and x[2]==('c',50.0), x
        return ('excess', x[1][1][1], w)
    assert t[0] == 'mul', t
    x, w = t[1], t[2]
    if w[0] != 'c': x, w = w, x
    w = w[1]
    if x[0] == 'int': return ('flag', x[1][1], w)
    if x[0] == 'ite':
        c, a, b = x[1], x[2], x[3]
        assert a == ('c', 0.0) and b[0]=='sub' and b[2]==('c',50.0) and b[1][0]=='int', x
        return ('excess', b[1][1][1], w)
    raise Exception(t)
def bonus(b):
    if b[0] == 'f32': b = b[1]
    if b == ('r32', ('c', 0.0)) : return None
    assert b[0] == 'ite', b
    c, a, bb = b[1], b[2], b[3]
    # ne(field2, K): a = zero branch (taken: not equal) , bb = bonus
    assert c[0] == 'ne' and c[1] == ('field', 2), c
    assert a == ('r32', ('c', 0.0)), a
    assert bb[0]=='r32' and bb[1][0]=='add' and bb[1][2]==('c',0.0)
    return (c[2], bb[1][1][1])
out = {}
for cls in range(int(sys.argv[1]), int(sys.argv[2])):
    with contextlib.redirect_stderr(io.StringIO()):
        try:
            st = run_class(cls)
        except Exception as ex:
            print(cls, 'ERR', ex); continue
    e = st.mem.get(st.esp + 4)
    if e is None: print(cls, 'noexpr', st.mem); continue
    if e[0] == 'f32': e = e
    if e[0] == 'imm' or e[0]=='c' : print(cls, 'const', e); out[cls]=('const',e); continue
    b, ts = flatten(e)
    out[cls] = (bonus(b), [term(t) for t in ts])
    print(cls, out[cls])
json.dump({str(k): v for k, v in out.items()}, open('classes.json', 'w'))
