"""Symbolic run of PES 2012's rating function (0xd3ebd0) for one class.

Pipeline (needs capstone and unicorn; PYLIB names a directory holding them):
  fields.py <decompile of 0x11a52c0> <pes2012.exe>   -> fields.json
  gen.py 0 40                                        -> classes.json
  port.py N SEED   compares a Python port with the emulated client (emu.py)
  genrust.py       writes tables.rs and vectors.txt for pes2012/overall.rs

The x87 stack holds expressions; a compare forks and the two sides are
merged where they meet. Read the sum out of the slot at [esp+4] when the
shared tail at 0xd41417 is reached.
"""
import sys, struct, copy
sys.path.insert(0, __import__('os').environ.get('PYLIB', '.'))
from capstone import *
from capstone.x86 import *
EXE = 'pes2012.exe'
data = open(EXE, 'rb').read()
BASE = 0x400000
def rd(va, n): return data[va-BASE:va-BASE+n]
md = Cs(CS_ARCH_X86, CS_MODE_32); md.detail = True
cache = {}
def ins_at(pc):
    if pc not in cache:
        cache[pc] = next(md.disasm(rd(pc, 16), pc))
    return cache[pc]
GETTER = 0x11a52c0

class St:
    def __init__(s):
        s.fp = []        # x87 stack, top = fp[-1]
        s.mem = {}       # esp-relative-at-entry offsets -> value
        s.esp = 0
        s.reg = {}
        s.flag = None    # last compare
        s.ah = None
    def cp(s):
        n = St(); n.fp = list(s.fp); n.mem = dict(s.mem); n.esp = s.esp; n.reg = dict(s.reg); n.flag = s.flag; n.ah = s.ah
        return n

def memkey(st, op):
    # [esp+disp] -> absolute offset
    assert op.mem.base == X86_REG_ESP and op.mem.index == 0, (op.mem.base,)
    return st.esp + op.mem.disp

def getreg(st, r): return st.reg.get(r, ('undef', r))
CLASS = None

def num(x): return x
def readconst(op, size):
    va = op.mem.disp
    return struct.unpack('<d' if size == 8 else '<f', rd(va, size))[0]

def pcmp(a, b):
    return ('cmp', a, b)

def exec_until(st, pc, stop, cls):
    """run until pc in stop set or end; returns (pc, state) at stop"""
    while True:
        if pc in stop: return pc
        i = ins_at(pc); m = i.mnemonic; ops = i.operands
        nxt = pc + i.size
        if m == 'push':
            o = ops[0]
            st.esp -= 4
            st.mem[st.esp] = ('imm', o.imm) if o.type == X86_OP_IMM else ('reg', getreg(st, o.reg))
            pc = nxt
        elif m == 'pop':
            st.reg[ops[0].reg] = st.mem.get(st.esp); st.esp += 4; pc = nxt
        elif m == 'call':
            assert i.operands[0].imm == GETTER, hex(pc)
            arg = st.mem[st.esp]; st.esp += 4
            st.reg[X86_REG_EAX] = ('field', arg[1]); pc = nxt
        elif m == 'mov':
            d, s = ops
            if d.type == X86_OP_REG and s.type == X86_OP_MEM:
                if s.size == 1 or d.reg == X86_REG_AL:
                    v = st.mem.get(st.esp + s.mem.disp) if s.mem.base == X86_REG_ESP else None
                    st.reg[d.reg] = v
                else:
                    st.reg[d.reg] = st.mem.get(st.esp + s.mem.disp)
                    if d.reg == X86_REG_ESI and st.reg[d.reg] is None: raise Exception('mov esi none %x' % pc)
            elif d.type == X86_OP_REG and s.type == X86_OP_REG:
                st.reg[d.reg] = getreg(st, s.reg)
            elif d.type == X86_OP_MEM and s.type == X86_OP_REG:
                st.mem[st.esp + d.mem.disp] = getreg(st, s.reg)
            else: raise Exception('mov %x' % pc)
            pc = nxt
        elif m == 'test':
            a = ops[0]; b = ops[1]
            if a.type == X86_OP_REG and b.type == X86_OP_REG and a.reg == b.reg:
                if a.reg == X86_REG_AL:
                    st.flag = ('al', getreg(st, X86_REG_AL)); 
                else:
                    st.flag = ('testeax',)  # sign test: treat jge as taken
            elif a.reg == X86_REG_AH:
                st.flag = ('ah', b.imm)
            else: raise Exception('test %x' % pc)
            pc = nxt
        elif m == 'cmp':
            a, b = ops
            if a.reg == X86_REG_AL:
                st.flag = ('cmpal', getreg(st, X86_REG_AL), b.imm)
            elif a.reg == X86_REG_EAX:
                st.flag = ('cmpeax', getreg(st, X86_REG_EAX), b.imm)
            else: raise Exception('cmp %x' % pc)
            pc = nxt
        elif m in ('jne', 'je', 'jae', 'jb', 'jge', 'jp', 'jmp'):
            tgt = ops[0].imm
            if m == 'jmp': pc = tgt; continue
            f = st.flag
            if m == 'jge':
                assert f == ('testeax',); pc = tgt; continue
            c = None  # condition expr for "jump taken"
            if f[0] == 'cmpal':
                a = f[1]; assert a[0] == 'imm'
                v, k = a[1] & 0xff, f[2]
                taken = {'jne': v != k, 'je': v == k, 'jae': v >= k, 'jb': v < k}[m]
                pc = tgt if taken else nxt; continue
            if f[0] == 'al':
                v = f[1][1] & 0xff
                taken = {'jne': v != 0, 'je': v == 0}[m]
                pc = tgt if taken else nxt; continue
            if f[0] == 'cmpeax':
                e = f[1]; k = f[2]
                c = ('eq', e, k) if m == 'jne' else None
                assert m == 'jne'
                c = ('ne', e, k)
            elif f[0] == 'testeax':
                assert m == 'jne'
                c = ('ne', getreg(st, X86_REG_EAX), 0)
            elif f[0] == 'ah':
                a, b = st.ah  # compare operands (st0 at compare time, other)
                if f[1] == 0x41:
                    # PF = both C0,C3 clear -> a > b
                    if m == 'jp': c = ('gt', a, b)
                    elif m == 'jne': c = ('le', a, b)
                    else: raise Exception(m)
                elif f[1] == 0x1:
                    if m == 'jne': c = ('lt', a, b)
                    else: raise Exception(m)
                else: raise Exception('ah %x' % f[1])
            # fork
            stT = st.cp(); stF = st.cp()
            join = find_join(st, tgt, nxt, cls)
            exec_until(stT, tgt, {join}, cls)
            exec_until(stF, nxt, {join}, cls)
            assert len(stT.fp) == len(stF.fp) and stT.esp == stF.esp, (hex(pc), hex(join), stT.fp, stF.fp, stT.esp, stF.esp)
            st.fp = [ite(c, x, y) for x, y in zip(stT.fp, stF.fp)]
            for k in set(stT.mem) | set(stF.mem):
                x, y = stT.mem.get(k), stF.mem.get(k)
                st.mem[k] = x if x == y else ite(c, x, y)
            st.reg = {k: (stT.reg.get(k) if stT.reg.get(k) == stF.reg.get(k) else ite(c, stT.reg.get(k), stF.reg.get(k))) for k in set(stT.reg) | set(stF.reg)}
            st.ah = stF.ah; st.flag = stF.flag
            pc = join
        elif m.startswith('f') or m == 'fnstsw':
            pc = fpu(st, i, nxt, ops, m); 
        elif m == 'int3' or m == 'ret':
            return pc
        else:
            raise Exception('unhandled %s %x' % (i.mnemonic + ' ' + i.op_str, pc))
        
def ite(c, a, b): 
    return a if a == b else ('ite', c, a, b)

def find_join(st, tgt, nxt, cls):
    def trace(pc):
        out = []
        s = st.cp()
        seen = set()
        while pc not in seen and len(out) < 400:
            seen.add(pc); out.append(pc)
            i = ins_at(pc)
            if i.mnemonic == 'jmp': pc = i.operands[0].imm
            elif i.mnemonic in ('jne','je','jae','jb','jge','jp'): pc = pc + i.size   # follow fallthrough
            elif i.mnemonic in ('ret','int3'): break
            else: pc += i.size
        return out
    a = trace(tgt); b = set(trace(nxt))
    for p in a:
        if p in b: return p
    raise Exception('no join')

def fpu(st, i, nxt, ops, m):
    fp = st.fp
    def src(op):
        if op.type == X86_OP_REG:
            idx = op.reg - X86_REG_ST0
            return fp[-1 - idx]
        if op.type == X86_OP_MEM:
            if op.mem.base == X86_REG_ESP:
                v = st.mem.get(st.esp + op.mem.disp)
                return v
            sz = op.size
            return ('c', readconst(op, sz))
        raise Exception
    def sti(n): return -1 - n
    if m == 'fldz': fp.append(('c', 0.0))
    elif m == 'fld1': fp.append(('c', 1.0))
    elif m == 'fld':
        o = ops[0]
        if o.type == X86_OP_REG: fp.append(fp[sti(o.reg - X86_REG_ST0)])
        elif o.mem.base == X86_REG_ESP: fp.append(('f32', st.mem[st.esp + o.mem.disp]))
        else: fp.append(('c', readconst(o, o.size)))
    elif m == 'fild':
        fp.append(('int', st.mem[st.esp + ops[0].mem.disp]))
    elif m == 'fstp':
        o = ops[0]
        v = fp.pop()
        if o.type == X86_OP_REG:
            idx = o.reg - X86_REG_ST0
            if idx == 0: pass
            else: fp[sti(idx - 1)] = v
        else:
            st.mem[st.esp + o.mem.disp] = ('r32', v)
    elif m in ('fadd', 'fsub', 'fmul', 'fsubr', 'fmulp', 'faddp', 'fsubrp', 'fsubp', 'fsubr'):
        by = bytes(i.bytes)
        if len(ops) == 2 or by[0] in (0xde, 0xdc) and by[1] >= 0xc0:
            op0, mod = by[0], by[1]
            idx = mod & 7; grp = (mod >> 3) & 7  # 0 add,1 mul,4 sub/r,5 subr/..
            dest_i = sti(idx) if op0 in (0xdc, 0xde) else -1
            st0 = fp[-1]; sti_v = fp[sti(idx)]
            if op0 == 0xd8:
                kind = {0xc0: 'add', 0xc8: 'mul', 0xe0: 'sub', 0xe8: 'subr'}[mod & 0xf8]
                a_, b_ = st0, sti_v
                r = {'add': ('add', a_, b_), 'mul': ('mul', a_, b_), 'sub': ('sub', a_, b_), 'subr': ('sub', b_, a_)}[kind]
                fp[-1] = r
            else:
                kind = {0xc0: 'add', 0xc8: 'mul', 0xe0: 'subr', 0xe8: 'sub'}[mod & 0xf8]
                a_, b_ = sti_v, st0    # dest = STi
                r = {'add': ('add', a_, b_), 'mul': ('mul', a_, b_), 'sub': ('sub', a_, b_), 'subr': ('sub', b_, a_)}[kind]
                fp[sti(idx)] = r
                if op0 == 0xde: fp.pop()
        else:
            by0 = by[0]
            a = fp[-1]; b = src(ops[0])
            if ops[0].type == X86_OP_MEM and ops[0].mem.base == X86_REG_ESP: b = ('f32', b)
            grp = (by[1] >> 3) & 7
            kind = {0: 'add', 1: 'mul', 4: 'sub', 5: 'subr'}[grp]
            fp[-1] = {'add': ('add', a, b), 'mul': ('mul', a, b), 'sub': ('sub', a, b), 'subr': ('sub', b, a)}[kind]
    elif m == 'fxch':
        j = sti(ops[-1].reg - X86_REG_ST0)
        fp[-1], fp[j] = fp[j], fp[-1]
    elif m in ('fcom', 'fcomp'):
        o = ops[0]
        b = src(o)
        if o.type == X86_OP_MEM and o.mem.base == X86_REG_ESP: b = ('f32', b)
        st.ah = (fp[-1], b)
        if m == 'fcomp': fp.pop()
    elif m == 'fnstsw':
        pass
    else: raise Exception('fpu %s %x' % (m, i.address))
    return nxt

def run_class(cls):
    st = St()
    st.mem[st.esp + 4] = ('ptr',)
    st.mem[st.esp + 8] = ('imm', cls)
    pc = 0xd3ebd0
    end = exec_until(st, pc, {0xd41417}, cls)
    return st

def show(e, d=0):
    return repr(e)

if __name__ == '__main__':
    st = run_class(int(sys.argv[1]))
    print(st.fp); print(st.mem.get(st.esp + 4) if st.esp+4 in st.mem else st.mem)
