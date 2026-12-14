#!/usr/bin/env python3
"""The key tables a 32-bit PES client builds on the stack before it reads a reply.

Usage: tools/pe32-key-tables.py <exe-or-dump> <start-va> <stop-va> [call-va|auto]

The key-value titles (PES 2010 to 2012) read a reply record with one call that
takes a table of 16-byte slots: the key's address, a type code, the
destination and a size. A key in the table is required; one missing drops the
reply. The slots are written with `mov dword [esp+X], imm` just before the
call, so a linear sweep that tracks constants in registers recovers each
table without a disassembler beyond objdump.

Type codes seen (READ): 9 is a text value (an enumeration lookup follows for
the ones the client checks), 5 a u32, 4 an i32, 3 a u16, 1 a u8, 0 a flag set
elsewhere. `auto` treats any call that follows slots holding a string address
and a plausible type as the table read, for a binary whose reader is at an
address not known yet.

Output is one `--- table read at <va>` block per call, then one line per key.
Single keys read by their own accessor (counts, `rank_num`) are not tables and
are not listed; `tools/` has no scanner for them, `xref-pe32.py` finds them.
"""
import sys, re, subprocess, struct, mmap

exe, lo, hi = sys.argv[1], sys.argv[2], sys.argv[3]
caller=sys.argv[4] if len(sys.argv)>4 else '0xc7ae50'
f=open(exe,'rb'); m=mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ)
e=struct.unpack_from('<I',m,0x3c)[0]
nsec=struct.unpack_from('<H',m,e+6)[0]; opt=struct.unpack_from('<H',m,e+20)[0]
base=struct.unpack_from('<I',m,e+24+28)[0]
secs=[];o=e+24+opt
for i in range(nsec):
    vs,va,rs,rp=struct.unpack_from('<IIII',m,o+8);secs.append((va+base,max(vs,rs),rp,rs));o+=40
image = len(m) > max(s[2]+s[3] for s in secs)+0x1000
def v2o(v):
    if image: return v-base
    for va,vs,rp,rs in secs:
        if va<=v<va+vs and v-va<rs: return rp+v-va
def cstr(v):
    if not (0x1000000<v<0x1600000): return None
    o=v2o(v)
    if o is None: return None
    s=m[o:o+60].split(b'\0')[0]
    if len(s)>=2 and all(32<=c<127 for c in s): return s.decode()
out=subprocess.run(['objdump','-d','-M','intel','--no-show-raw-insn','--start-address='+lo,'--stop-address='+hi,exe],capture_output=True,text=True).stdout
regs={};slots={};delta=0
def val(x):
    x=x.strip()
    if x in regs: return regs[x]
    try: return int(x,16)
    except: return None
for line in out.splitlines():
    mm=re.match(r'\s*([0-9a-f]+):\s+(\w+)\s*(.*)',line)
    if not mm: continue
    a,op,args=mm.groups()
    if op=='push': delta+=4
    elif op=='pop': delta-=4;
    elif op=='sub' and args.startswith('esp,'): delta-=int(args.split(',')[1],16)
    elif op=='add' and args.startswith('esp,'): delta+=int(args.split(',')[1],16)
    if op=='mov':
        d,s=[x.strip() for x in args.split(',',1)]
        sm=re.match(r'DWORD PTR \[esp\+(0x[0-9a-f]+)\]',d)
        if sm:
            slots[int(sm.group(1),16)-delta]=val(s)
        elif d in ('eax','ebx','ecx','edx','esi','edi','ebp'):
            regs[d]=val(s) if not s.startswith(('DWORD','BYTE','WORD')) else None
    elif op=='xor':
        d,s=[x.strip() for x in args.split(',')]
        if d==s: regs[d]=0
        else: regs.pop(d,None)
    elif op in ('lea','movzx','movsx','add','sub','inc','dec','and','or','shl','shr','imul'):
        d=args.split(',')[0].strip()
        regs.pop(d,None)
    elif op=='call':
        if args.strip()==caller or (caller=='auto' and sum(1 for k,v in slots.items() if v and cstr(v) and slots.get(k+4) in (0,1,2,3,4,5,9))>=1):
            print('--- table read at',a,'call',args.strip())
            for k,v in sorted(slots.items()):
                s=cstr(v) if v else None
                if s and slots.get(k+4) in (0,1,2,3,4,5,9):
                    print('  ',s,'type',slots.get(k+4),'size',slots.get(k+12))
            slots={}
        for r in ('eax','ecx','edx'): regs.pop(r,None)
