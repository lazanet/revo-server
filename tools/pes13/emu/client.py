"""Run PES 2013's own key-value code on a payload, under Unicorn, in seconds.

A real client takes about ten minutes to reach a given reply and says nothing
precise when it rejects one. This loads a dump of the running client and calls
the same functions the client calls on a reply it receives, so a reply can be
held to the client's code before any client is launched:

* ``Client.parse(payload)`` - ``FUN_00ce5180``, the record constructor the
  reply router (``0xca94c0``) and every consumer use. It tokenizes
  (``FUN_00ce49b0``) and builds the tree (``FUN_00ce4610``). A payload that
  fails here is dropped whole by a real client: no field of it reaches anyone,
  ``rqid`` included, and the request it answers times out.
* ``Record.num(path)``, ``Record.text(path)``, ``Record.i64(path)`` -
  ``FUN_00ce5700``, ``FUN_00ce5b10`` and ``FUN_00ce5310``, the getters the
  consumers call. A path is what the consumer passes: ``teamLog[1]`` indexes a
  list.
* ``Client.consume(address, payload)`` - runs a command's reply consumer (for
  example ``FUN_005a8970`` for ``CMD_GET_PLAYERINFO``) on the payload and records
  every getter it calls, with the name, whether the field was found and what it
  read.

Evidence grade: the code that runs is the client's own, byte for byte, from a
dump of the running process (OBSERVED). What is NOT the client's:

* The heap. The CRT allocators end in Win32 ``HeapAlloc``, which is not here, so
  ``FUN_004da991``, ``FUN_01240ef0`` and ``FUN_01240f20`` are replaced by a bump
  allocator and the frees by no-ops. Allocation never fails.
* The TEB. ``fs:[0]`` points at a zeroed page, which is all the SEH prologues
  touch. An exception the client would raise stops the emulation instead.
* Anything a function reaches through an import (locks, time): not stubbed
  until something needs it, and reported as a fault if reached.
* The consumer's ``this``. It is a zeroed buffer; fields the consumer reads from
  its own object rather than from the reply are zero.
* Memory the dump did not capture. The dump holds the image, not the heap, so a
  global like the session pointer at ``0x16e9f58`` points nowhere. Such pages
  are supplied as zeros on first touch and listed in ``Client.phantom``; the
  null page is mapped the same way. A branch that depends on what those
  objects really held takes its zero path.

The dump is not in the repository. Point ``PES13_DUMP`` at it, or pass the path.
"""
import os
import struct

from unicorn import UC_ARCH_X86, UC_MODE_32, UC_HOOK_CODE, UC_HOOK_MEM_UNMAPPED, Uc, UcError
from unicorn.x86_const import (
    UC_X86_REG_EAX, UC_X86_REG_ECX, UC_X86_REG_EDX, UC_X86_REG_ESP, UC_X86_REG_EIP,
    UC_X86_REG_DS, UC_X86_REG_ES, UC_X86_REG_FS, UC_X86_REG_GDTR, UC_X86_REG_SS,
)

IMAGE_BASE = 0x400000
IMAGE_END = 0x1C90000    # end of .rsrc, the last section
HEAP, HEAP_SIZE = 0x20000000, 0x04000000
STACK, STACK_SIZE = 0x30000000, 0x00100000
TEB = 0x31000000
STOP = 0x32000000
GDT = 0x33000000
TRAPS = 0x34000000       # one 16-byte trap per import slot

# Imports the code below is known to reach, with how many argument bytes each
# pops (stdcall) and what it returns. Everything else traps and names itself.
IMPORT_STUBS = {
    "KERNEL32.dll!EnterCriticalSection": (4, 0),
    "KERNEL32.dll!LeaveCriticalSection": (4, 0),
    "KERNEL32.dll!InitializeCriticalSection": (4, 0),
    "KERNEL32.dll!DeleteCriticalSection": (4, 0),
    "KERNEL32.dll!GetLastError": (0, 0),
    "KERNEL32.dll!SetLastError": (4, 0),
    "KERNEL32.dll!GetTickCount": (0, 0),
}
IMPORTS_JSON = os.path.join(os.path.dirname(os.path.abspath(__file__)), "imports.json")

PARSE = 0xCE5180
GET_NUM = 0xCE5700
GET_TEXT = 0xCE5B10
GET_I64 = 0xCE5310
# Every typed getter in the record family (thiscall, ecx = record, arg1 = out,
# arg2 = name or path), and how to read what it wrote. Read from the getters'
# own code: a field that is absent is written as 0x7b, 123, and the getter
# returns AL = 0. FUN_00ce5bc0 is not listed - it is a batch getter that
# walks a descriptor table and calls these, so logging these covers it.
GETTERS = {
    0xCE5310: "i64", 0xCE53C0: "u8", 0xCE5500: "i16", 0xCE55B0: "u16",
    0xCE5660: "i32", GET_NUM: "num", GET_TEXT: "text",
    0xCE6010: "i32", 0xCE60A0: "num", 0xCE6140: "text",
}

# cdecl allocation entry points: (address, index of the size argument).
ALLOCATORS = {0x4DA991: 0, 0x1240EF0: 0, 0x1240F20: 0}
FREES = {0x4DA977, 0x1240E50, 0x1240E70}

# The std::stringstream a consumer builds an indexed path with - `"teamLog["
# << i << "]"` - runs through the C++ locale, whose objects live on a heap the
# dump does not hold. These five calls are replaced by a Python string per
# stream object, which is what they amount to for a path.
SS_CTOR = 0x458AD0         # thiscall(this, 2, 1)             ret 8
SS_PUT_TEXT = 0x45ABA0     # cdecl(stream, const char*)        caller pops
SS_PUT_INT = 0x4636E0      # thiscall(stream, int)             ret 4
SS_STR = 0x458C50          # thiscall(this, std::string* out)  ret 4
SS_DTOR = 0x458BB0         # thiscall(this)                    ret
IOS_BASE_DTOR = 0x4D9CAE   # cdecl(ios_base*)                  caller pops

DEFAULT_DUMP = os.path.expanduser(
    "pes13-online.bin"
)


class Fault(Exception):
    pass


def _descriptor(base, limit, access, granular=False):
    """An x86 segment descriptor, 32-bit; 4 KB granularity when `granular`."""
    flags = 0x40 | (0x80 if granular else 0)
    return struct.pack(
        "<HHBBBB",
        limit & 0xFFFF, base & 0xFFFF, (base >> 16) & 0xFF, access,
        flags | ((limit >> 16) & 0x0F), (base >> 24) & 0xFF,
    )


class Client:
    def __init__(self, dump=None):
        dump = dump or os.environ.get("PES13_DUMP", DEFAULT_DUMP)
        image = open(dump, "rb").read()
        uc = Uc(UC_ARCH_X86, UC_MODE_32)
        # The dump stops at 0x1b00000, but .data runs to 0x1c61ad8 and .rsrc
        # past it: the tail is zero-initialised state the dump never captured,
        # among it the CRT's SSE2 flag at 0x1c60864, which memcpy reads for any
        # copy over 256 bytes. Map the whole image and leave the tail zero,
        # which takes the plain copy path.
        size = (max(len(image), IMAGE_END - IMAGE_BASE) + 0xFFFF) & ~0xFFFF
        uc.mem_map(IMAGE_BASE, size)
        uc.mem_write(IMAGE_BASE, image)
        # The null page, mapped and zero. A consumer's `this` is a zeroed
        # buffer, so pointers it holds are null, and the consumer writes
        # through them; here those writes land harmlessly instead of faulting.
        uc.mem_map(0, 0x100000)
        uc.mem_map(HEAP, HEAP_SIZE)
        uc.mem_map(STACK, STACK_SIZE)
        uc.mem_map(TEB, 0x1000)
        uc.mem_map(STOP, 0x1000)
        uc.mem_write(STOP, b"\xc3")
        # FS has to come from a descriptor: in 32-bit mode Unicorn ignores a
        # written FS base. Once a GDT exists the other data segments must come
        # from it too, or the first push faults: flat data for DS, ES and SS,
        # and one segment covering the TEB page for FS.
        uc.mem_map(GDT, 0x1000)
        uc.mem_write(GDT + 0x08, _descriptor(0, 0xFFFFF, 0x92, granular=True))
        uc.mem_write(GDT + 0x10, _descriptor(TEB, 0xFFF, 0x92))
        uc.reg_write(UC_X86_REG_GDTR, (0, GDT, 0x1F, 0))
        for reg in (UC_X86_REG_DS, UC_X86_REG_ES, UC_X86_REG_SS):
            uc.reg_write(reg, 0x08)
        uc.reg_write(UC_X86_REG_FS, 0x10)
        self.uc = uc
        self.image = image
        self.heap_top = HEAP
        self.calls = None       # getter log while consume() runs
        self.pending = []       # (return address, getter kind, out pointer, name)
        self.streams = {}
        self.phantom = set()
        # Point every import slot at a trap of its own. The dump's slots hold
        # the compatibility layer's addresses, which are not mapped here; a trap turns a call into
        # either a stub from IMPORT_STUBS or a Fault naming the import.
        import json
        self.imports = {int(k, 16): v for k, v in json.load(open(IMPORTS_JSON)).items()}
        uc.mem_map(TRAPS, 0x10000)
        self.traps = {}
        for i, (slot, name) in enumerate(sorted(self.imports.items())):
            trap = TRAPS + 16 * i
            self.traps[trap] = name
            uc.mem_write(slot, struct.pack("<I", trap))
        uc.hook_add(UC_HOOK_CODE, self._code)
        uc.hook_add(UC_HOOK_MEM_UNMAPPED, self._unmapped)
 -
    # memory helpers -------------------------------------------------------
    def alloc(self, size, align=16):
        self.heap_top = (self.heap_top + align - 1) & ~(align - 1)
        at = self.heap_top
        self.heap_top += max(size, 1)
        if self.heap_top > HEAP + HEAP_SIZE:
            raise Fault("emulated heap exhausted")
        self.uc.mem_write(at, b"\0" * max(size, 1))
        return at

    def u32(self, at):
        return struct.unpack("<I", self.uc.mem_read(at, 4))[0]

    def cstr(self, at, limit=4096):
        raw = bytes(self.uc.mem_read(at, limit))
        return raw.split(b"\0")[0].decode("latin1")

    def msvc_string(self, at):
        size, cap = self.u32(at + 0x14), self.u32(at + 0x18)
        ptr = self.u32(at + 4) if cap >= 16 else at + 4
        return bytes(self.uc.mem_read(ptr, size)).decode("latin1")

    def new_msvc_string(self, text):
        """An MSVC std::string (this build's layout: +4 buffer, +0x14 size, +0x18 capacity)."""
        obj = self.alloc(0x1C)
        data = text.encode("latin1")
        if len(data) < 16:
            self.uc.mem_write(obj + 4, data + b"\0")
            cap = 15
        else:
            buf = self.alloc(len(data) + 1)
            self.uc.mem_write(buf, data + b"\0")
            self.uc.mem_write(obj + 4, struct.pack("<I", buf))
            cap = len(data)
        self.uc.mem_write(obj + 0x14, struct.pack("<II", len(data), cap))
        return obj
 -
    # hooks ----------------------------------------------------------------
    def _ret(self, value, pop=0):
        uc = self.uc
        esp = uc.reg_read(UC_X86_REG_ESP)
        ret = self.u32(esp)
        uc.reg_write(UC_X86_REG_EAX, value & 0xFFFFFFFF)
        uc.reg_write(UC_X86_REG_ESP, esp + 4 + pop)
        uc.reg_write(UC_X86_REG_EIP, ret)

    def _code(self, uc, address, size, _):
        if address == STOP:
            uc.emu_stop()
            return
        if address in self.traps:
            name = self.traps[address]
            if name not in IMPORT_STUBS:
                raise Fault(f"reached import {name}, which has no stub")
            pop, value = IMPORT_STUBS[name]
            self._ret(value, pop)
            return
        if address in (SS_CTOR, SS_PUT_TEXT, SS_PUT_INT, SS_STR, SS_DTOR, IOS_BASE_DTOR):
            self._stream(address)
            return
        if address in ALLOCATORS:
            esp = uc.reg_read(UC_X86_REG_ESP)
            n = self.u32(esp + 4 + 4 * ALLOCATORS[address])
            self._ret(self.alloc(n))
            return
        if address in FREES:
            self._ret(0)
            return
        if self.calls is not None and address in GETTERS:
            esp = uc.reg_read(UC_X86_REG_ESP)
            ret, out, name = self.u32(esp), self.u32(esp + 4), self.u32(esp + 8)
            self.pending.append((ret, GETTERS[address], out, self.cstr(name, 128)))
            return
        if self.pending and address == self.pending[-1][0]:
            _, kind, out, name = self.pending.pop()
            found = uc.reg_read(UC_X86_REG_EAX) & 0xFF == 1
            value = self._read_out(kind, out) if found else None
            self.calls.append((name, kind, found, value))

    def _stream(self, address):
        uc = self.uc
        esp = uc.reg_read(UC_X86_REG_ESP)
        ecx = uc.reg_read(UC_X86_REG_ECX)
        arg = lambda i: self.u32(esp + 4 + 4 * i)
        if address == SS_CTOR:
            self.streams[ecx] = ""
            self._ret(ecx, 8)
        elif address == SS_PUT_TEXT:
            stream = arg(0)
            self.streams[stream] = self.streams.get(stream, "") + self.cstr(arg(1), 256)
            self._ret(stream)
        elif address == SS_PUT_INT:
            value = struct.unpack("<i", struct.pack("<I", arg(0)))[0]
            self.streams[ecx] = self.streams.get(ecx, "") + str(value)
            self._ret(ecx, 4)
        elif address == SS_STR:
            out = arg(0)
            self._write_msvc_string(out, self.streams.get(ecx, ""))
            self._ret(out, 4)
        elif address == SS_DTOR:
            self.streams.pop(ecx, None)
            self._ret(0)
        else:
            self._ret(0)

    def _write_msvc_string(self, obj, text):
        data = text.encode("latin1")
        if len(data) < 16:
            self.uc.mem_write(obj + 4, data + b"\0")
            cap = 15
        else:
            buf = self.alloc(len(data) + 1)
            self.uc.mem_write(buf, data + b"\0")
            self.uc.mem_write(obj + 4, struct.pack("<I", buf))
            cap = len(data)
        self.uc.mem_write(obj + 0x14, struct.pack("<II", len(data), cap))

    def _read_out(self, kind, out):
        fmt = {"num": "<i", "i32": "<i", "i64": "<q", "u8": "<B", "i16": "<h", "u16": "<H"}
        if kind in fmt:
            width = struct.calcsize(fmt[kind])
            return struct.unpack(fmt[kind], self.uc.mem_read(out, width))[0]
        return self.msvc_string(out)

    def _unmapped(self, uc, access, address, size, value, _):
        # Data the dump did not capture - chiefly heap objects the client's
        # globals point at, like the session at 0x16e9f58 - is supplied as
        # zero pages on first touch, so a consumer can store into its session
        # and read defaults back. Every page supplied is recorded in
        # `self.phantom`: a result that leaned on one says so. An instruction
        # fetch from nowhere is not data and still faults.
        from unicorn import UC_MEM_FETCH_UNMAPPED
        if access == UC_MEM_FETCH_UNMAPPED:
            return False
        page = address & ~0xFFFF
        try:
            uc.mem_map(page, 0x10000)
        except UcError:
            return False
        self.phantom.add(page)
        return True
 -
    # calls ----------------------------------------------------------------
    def call(self, address, args=(), ecx=0, budget=5_000_000):
        """Call `address` with `ecx` and stack arguments; return EAX."""
        uc = self.uc
        esp = STACK + STACK_SIZE - 0x100
        frame = struct.pack("<I", STOP) + b"".join(struct.pack("<I", a) for a in args)
        esp -= len(frame)
        uc.mem_write(esp, frame)
        uc.reg_write(UC_X86_REG_ESP, esp)
        uc.reg_write(UC_X86_REG_ECX, ecx)
        uc.reg_write(UC_X86_REG_EDX, 0)
        uc.mem_write(TEB, b"\0" * 0x100)
        try:
            uc.emu_start(address, STOP + 1, count=budget)
        except UcError as e:
            raise Fault(f"{e} at eip {uc.reg_read(UC_X86_REG_EIP):#x}") from None
        if uc.reg_read(UC_X86_REG_EIP) not in (STOP, STOP + 1):
            raise Fault(f"did not return (budget spent) at eip {uc.reg_read(UC_X86_REG_EIP):#x}")
        return uc.reg_read(UC_X86_REG_EAX)

    def parse(self, payload):
        """Build the client's record from `payload`. None if the client rejects it."""
        text = self.alloc(len(payload) + 1)
        self.uc.mem_write(text, payload.encode("latin1") + b"\0")
        record = self.alloc(0x10)
        self.call(PARSE, [text], ecx=record)
        # The constructor zeroes +8/+0xc and fills them only when the parse
        # succeeds; a failed parse leaves no nodes.
        if self.u32(record + 0xC) == 0:
            return None
        return Record(self, record)

    def consume(self, address, payload, this_size=0x2000):
        """Run a reply consumer on `payload`; return the getters it called."""
        this = self.alloc(this_size)
        reply = self.new_msvc_string(payload)
        self.calls, self.pending = [], []
        try:
            self.call(address, [reply], ecx=this)
        finally:
            calls, self.calls, self.pending = self.calls, None, []
        return calls


class Record:
    def __init__(self, client, at):
        self.client, self.at = client, at

    def _get(self, getter, path, width):
        c = self.client
        out = c.alloc(0x20)
        name = c.alloc(len(path) + 1)
        c.uc.mem_write(name, path.encode("latin1") + b"\0")
        found = c.call(getter, [out, name], ecx=self.at) & 0xFF == 1
        if not found:
            return None
        if width == "text":
            return c.msvc_string(out)
        fmt = "<q" if width == "i64" else "<i"
        return struct.unpack(fmt, c.uc.mem_read(out, 8 if width == "i64" else 4))[0]

    def num(self, path):
        return self._get(GET_NUM, path, "num")

    def i64(self, path):
        return self._get(GET_I64, path, "i64")

    def text(self, path):
        # The string getter writes into an MSVC std::string the caller owns.
        c = self.client
        out = c.new_msvc_string("")
        name = c.alloc(len(path) + 1)
        c.uc.mem_write(name, path.encode("latin1") + b"\0")
        found = c.call(GET_TEXT, [out, name], ecx=self.at) & 0xFF == 1
        return c.msvc_string(out) if found else None
