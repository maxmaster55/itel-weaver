#!/usr/bin/env python3
"""Run the bisect image's mmi_update hook at each step time in unicorn.

Mocks: stock update/dispatch/lcd (bx lr), SCI_ALLOC_APP, GetTickCount,
LCD buffer getter, invalidate. P_APP thread header with a NONZERO entry
parameter (as stock leaves it). Saves the final LCD as a PNG.
"""
import struct, sys, zlib
import unicorn as U
from unicorn.arm_const import *

img = open(sys.argv[1], 'rb').read()
png = sys.argv[2]
mu = U.Uc(U.UC_ARCH_ARM, U.UC_MODE_THUMB)
mu.mem_map(0x80000000, 0x4000000)
mu.mem_map(0x88000000, 0x1200000)
mu.mem_write(0x88000000, img)
mu.mem_map(0x70000000, 0xD000)
mu.reg_write(UC_ARM_REG_C1_C0_2, 0x00F00000)
mu.reg_write(UC_ARM_REG_FPEXC, 0x40000000)
BX = b"\x70\x47"
for a in (0x88B0A778, 0x882CE7FA, 0x882BAA14):
    mu.mem_write(a, BX)
mu.mem_protect(0x88000000, 0x1200000, U.UC_PROT_READ | U.UC_PROT_EXEC)
th = 0x81C50000
mu.mem_write(0x81C21F78, struct.pack("<I", th))
mu.mem_write(th - 8, struct.pack("<II", 0x20021201, 21))
mu.mem_write(th + 100, struct.pack("<I", 0x81C58000))
lcd = 0x82300000
heap = [0x82400004]
tick = [0]
def ret(uc, v):
    uc.reg_write(UC_ARM_REG_R0, v)
    uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))
def hook(uc, a, size, _):
    sp = uc.reg_read(UC_ARM_REG_SP)
    assert 0x70000000 <= sp <= 0x7000C800, "stack overflow"
    if a == 0x8151E878:
        n = uc.reg_read(UC_ARM_REG_R0); p = heap[0]; heap[0] = (p + n + 38 + 7) // 8 * 8 + 4; ret(uc, p)
    elif a == 0x8151E24E: ret(uc, tick[0])
    elif a == 0x81010608: ret(uc, lcd)
    elif a == 0x80EAA148: ret(uc, 0)
    elif a == 0x8151EBE2: ret(uc, 0)
mu.hook_add(U.UC_HOOK_CODE, hook)
for s in (5, 21, 25, 29, 33, 37, 41, 45, 49, 53, 57, 61, 62, 63):
    tick[0] = s * 1000
    mu.reg_write(UC_ARM_REG_SP, 0x7000C800)
    mu.reg_write(UC_ARM_REG_R0, 0)
    mu.reg_write(UC_ARM_REG_LR, 0x88A60069)
    mu.emu_start(0x88A60064 | 1, 0x88A60068, count=50_000_000)
    band = mu.mem_read(lcd, 240 * 20 * 2)
    cols = [struct.unpack_from("<H", band, (10 * 240 + i * 20 + 10) * 2)[0] for i in range(12)]
    print(f"t={s:2d}s blocks:", " ".join(f"{c:04x}" for c in cols))
print("slot:", hex(struct.unpack("<I", mu.mem_read(th + 100, 4))[0]), "heap used:", heap[0] - 0x82400004)
px = mu.mem_read(lcd, 240 * 320 * 2)
raw = b"".join(b"\0" + b"".join(bytes(((v >> 11) << 3, ((v >> 5) & 63) << 2, (v & 31) << 3))
        for v in struct.unpack_from("<240H", px, y * 480)) for y in range(320))
def chunk(t, d): return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
open(png, "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 240, 320, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))
print("png:", png)
