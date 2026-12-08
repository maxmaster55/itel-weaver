"""Unicorn harness for the docs/modem.md survey: run a stock User function with
chosen arguments, stub every kernel call (User->kernel veneers return 0),
and record calls. Used to map switch cases to trace strings (signal codes)
without IDA. Read-only: nothing is written to any image."""
import sys, struct
sys.path.insert(0, '/mnt/data/proj/itel/src/re')
import svc_lib as L
from unicorn import Uc, UC_ARCH_ARM, UC_MODE_THUMB, UC_HOOK_CODE, UC_HOOK_MEM_UNMAPPED, UcError
from unicorn.arm_const import *

REGS = [UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3]
STK = 0x70000000; RET = 0x5fff0000; HEAP = 0x60000000

class Emu:
    def __init__(s):
        s.mu = mu = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
        mu.mem_map(L.UB, 0x1200000); mu.mem_write(L.UB, L.U[:0x1180000])
        mu.mem_map(0x80e00000, 0x1000000); mu.mem_write(L.KB, L.K[:L.KSZ])
        mu.mem_map(0x81e00000, 0x1000000)  # kernel RW/ZI (zero; 0x81c2.. inside kernel map)
        mu.mem_map(STK - 0x100000, 0x200000); mu.mem_map(RET, 0x1000)
        mu.mem_map(HEAP, 0x100000)
        mu.mem_write(RET, b'\x00\xbf' * 0x800)
        s.ven = set(L.VEN)
        mu.hook_add(UC_HOOK_CODE, s._code)
        mu.hook_add(UC_HOOK_MEM_UNMAPPED, s._unm)
        s.calls = []; s.stop_fn = None; s.steps = 0; s.hp = HEAP
    def alloc(s, data):
        a = s.hp; s.mu.mem_write(a, data); s.hp += (len(data) + 15) & ~15; return a
    def _unm(s, mu, acc, addr, size, val, ud):
        mu.mem_map(addr & ~0xfff, 0x1000); return True
    def _code(s, mu, addr, size, ud):
        s.steps += 1
        if s.steps > s.limit or addr == RET: mu.emu_stop(); return
        if addr in L.CALLS and addr not in s.ven: s.hit.append(addr)
        if addr in s.ven:
            r = [mu.reg_read(x) for x in REGS]
            sp = mu.reg_read(UC_ARM_REG_SP)
            stk = struct.unpack('<4I', mu.mem_read(sp, 16))
            c = (addr, L.VEN[addr], r, stk); s.calls.append(c)
            if s.stop_fn and s.stop_fn(c): mu.emu_stop(); return
            mu.reg_write(UC_ARM_REG_R0, 0)
            lr = mu.reg_read(UC_ARM_REG_LR); mu.reg_write(UC_ARM_REG_PC, lr)
    def run(s, fn, args=(), limit=20000, stop_fn=None):
        mu = s.mu; s.calls = []; s.hit = []; s.stop_fn = stop_fn; s.steps = 0; s.limit = limit
        for i, v in enumerate(args[:4]): mu.reg_write(REGS[i], v)
        sp = STK - 0x400
        mu.mem_write(sp, b''.join(struct.pack('<I', v) for v in args[4:]) + b'\0' * 64)
        mu.reg_write(UC_ARM_REG_SP, sp); mu.reg_write(UC_ARM_REG_LR, RET | 1)
        try: mu.emu_start(fn | 1, RET, count=limit * 2)
        except UcError as e: s.err = str(e)
        return s.calls

def trace_str(c):
    """format string of a trace call (searches r0..r3 for a printable string)"""
    for v in c[2]:
        s = L.cstr(v) if L.img(v)[0] is not None else None
        if s and len(s) > 6 and all(32 <= ord(ch) < 127 for ch in s[:20]): return s
    return None
