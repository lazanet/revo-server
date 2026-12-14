import sys, struct
sys.path.insert(0, __import__('os').environ.get('PYLIB', '.'))
from unicorn import *
from unicorn.x86_const import *
EXE = 'pes2012.exe'
data = open(EXE, 'rb').read()
BASE = 0x400000
class Emu:
    def __init__(s):
        s.u = Uc(UC_ARCH_X86, UC_MODE_32)
        size = (len(data) + 0xfff) & ~0xfff
        s.u.mem_map(BASE, size)
        s.u.mem_write(BASE, data)
        s.u.mem_map(0x10000000, 0x100000)   # stack
        s.u.mem_map(0x20000000, 0x10000)    # struct
        s.u.mem_map(0x30000000, 0x1000)     # sentinel
        s.u.mem_write(0x30000000, b'\xf4')
    def rate(s, block, pos):
        u = s.u
        assert len(block) == 44
        u.mem_write(0x20000000, bytes(block) + b'\0' * 20)
        sp = 0x10000000 + 0x80000
        u.mem_write(sp, struct.pack('<III', 0x30000000, 0x20000000, pos))
        u.reg_write(UC_X86_REG_ESP, sp)
        u.reg_write(UC_X86_REG_EAX, 0)
        u.emu_start(0xd41460, 0x30000000, count=200000)
        return u.reg_read(UC_X86_REG_EAX)
if __name__ == '__main__':
    e = Emu()
    import random
    for _ in range(5):
        b = bytes(random.randrange(256) for _ in range(44))
        print(b.hex(), e.rate(b, (b[1] >> 4) & 15))
