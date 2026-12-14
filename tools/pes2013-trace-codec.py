#!/usr/bin/env python3
"""GDB script: log every codec table the client uses, with its command.

Which command owns which field table is not in the image. The client has no
(command, handler) pair in its data, never pushes a handler address beside a
command literal, and four levels of direct callers reach a name for 8 tables out
of 128. A dump of the running client settles why: the only command strings on
its heap are the ones in flight at that instant - four of them, all from the
gate stage - so the binding is made per request and torn down, and there is no
registry to read.

It is readable at the moment the codec runs. `FUN_00ce5bc0` is `__thiscall`:

    ECX       the parser, whose `+8` slot holds the reply text being read
    [esp+4]   the descriptor array, `[name, type, dest, size]` until name is NULL

The reply text carries `msg="CMD_X"`, so one breakpoint yields the table and the
command that owns it, for every reply the client actually parses. Drive the
client through a flow and the flow's tables name themselves.

    gdb -p <pid> -x tools/pes2013-trace-codec.py

Set PES13_TRACE_OUT to choose where the log goes.
"""
import os

import gdb

READ_CODEC = 0x00CE5BC0
WRITE_CODEC = 0x00CE58E0

TYPES = {
    0: "int8", 1: "uint8", 2: "int16", 3: "uint16", 4: "int32",
    5: "uint32", 6: "int64", 7: "float", 8: "text", 9: "text",
}
OUT = os.environ.get("PES13_TRACE_OUT", "codec-trace.txt")

# The client's `.text`, for telling a return address from a stack value that
# merely looks like one.
TEXT_LO, TEXT_HI = 0x401000, 0x13F5E81

# How far up the stack to look for them.
STACK_SCAN = 512


def read(addr, size):
    """Bulk read. `parse_and_eval` per byte is thousands of evaluations per
    table, which stalls the client long enough for the server to time out."""
    return bytes(gdb.selected_inferior().read_memory(addr, size))


def read_u32(addr):
    return int.from_bytes(read(addr, 4), "little")


def read_cstr(addr, limit=64):
    if not addr:
        return None
    raw = read(addr, limit)
    end = raw.find(b"\0")
    raw = raw if end < 0 else raw[:end]
    if not raw or not all(0x20 <= c < 0x7F for c in raw):
        return None
    return raw.decode("ascii")


def descriptors(array, stride):
    """Walk the descriptor array until the name pointer is NULL."""
    out, at = [], array
    for _ in range(256):
        try:
            name_ptr = read_u32(at)
        except gdb.MemoryError:
            break
        if not name_ptr:
            break
        name = read_cstr(name_ptr)
        if not name:
            break
        code = read_u32(at + 4)
        out.append((name, TYPES.get(code, f"type{code}")))
        at += stride
    return out


class CodecBreak(gdb.Breakpoint):
    def __init__(self, addr, stride, log):
        super().__init__(f"*{addr:#x}", gdb.BP_BREAKPOINT, internal=False)
        self.silent = True
        self.stride = stride
        self.log = log

    def stop(self):
        frame = gdb.selected_frame()
        esp = int(frame.read_register("esp"))
        ecx = int(frame.read_register("ecx"))
        try:
            array = read_u32(esp + 4)
            caller = read_u32(esp)
        except gdb.MemoryError:
            return False

        # The parser holds the text it is reading; the reply names its command
        # in it. Absent on the write side, where the table is the request.
        command = None
        try:
            command = read_cstr(read_u32(ecx + 8), 240)
        except gdb.MemoryError:
            pass
        if command:
            for part in command.split(","):
                if part.startswith("msg="):
                    command = part[4:].strip('"')
                    break
            else:
                command = None

        # Every hit is logged, including one whose array decodes to nothing.
        # Otherwise "the breakpoint never fired" and "the array pointer was
        # wrong" produce the same empty file and cost a client run to tell apart.
        # The return addresses above this frame: the chain that chose this
        # table. gdb's own unwinder cannot do it here - no symbols, no frame
        # pointers, optimised 32-bit code - and returns values like 0x78 that
        # are not code at all. So the stack is scanned instead: every dword in
        # the frame that points into `.text` is a candidate return address, in
        # the order the stack holds them. Some are stale, none are invented.
        chain = []
        try:
            window = read(esp, STACK_SCAN)
            for off in range(0, len(window) - 4, 4):
                value = int.from_bytes(window[off : off + 4], "little")
                if TEXT_LO <= value < TEXT_HI:
                    chain.append(f"{value:#x}")
                if len(chain) >= 16:
                    break
        except gdb.MemoryError:
            pass

        fields = descriptors(array, self.stride)
        if chain:
            self.log.write("  via " + " ".join(chain) + "\n")
        self.log.write(
            f"\n{command or '?'}\tcaller={caller:#x}\tarray={array:#x}"
            f"\tecx={ecx:#x}\tfields={len(fields)}\n"
        )
        for name, kind in fields:
            self.log.write(f"    {name}:{kind}\n")
        self.log.flush()
        return False  # never actually stop; this is a tracer


log = open(OUT, "a")
gdb.execute("set pagination off")
gdb.execute("set confirm off")

# The set a gdb session already documents: the compatibility layer drives thread
# suspension with SIGUSR1/2 and memory with SIGSEGV, and glibc uses the realtime
# signals. gdb stops on all of them by default, which ends a batch script's
# `continue` and detaches the moment the client does anything at all. SIGSEGV is
# the one that matters most for speed - the compatibility layer raises it as housekeeping, so
# stopping on it stalls the client continuously, and that stall is what makes a
# timing-dependent handshake behave differently under the debugger.
for signal in ("SIGUSR1", "SIGUSR2", "SIGSEGV", "SIGPIPE", "SIG33", "SIG34"):
    try:
        gdb.execute(f"handle {signal} nostop noprint pass")
    except gdb.error:
        pass

CodecBreak(READ_CODEC, 16, log)
CodecBreak(WRITE_CODEC, 20, log)
gdb.write(f"pes2013 codec tracer armed, logging to {OUT}\n")
gdb.flush()

# `continue` returns whenever the inferior stops for any reason. Resume until
# the process is gone, or a batch run ends at the first stop it did not expect.
while True:
    try:
        gdb.execute("continue")
    except gdb.error as exc:
        gdb.write(f"tracer stopping: {exc}\n")
        break
    if not gdb.selected_inferior().threads():
        break
