#!/usr/bin/env python3
"""Run the WeaverOS Linux loader (os/linux/loader) in Unicorn.

    python3 src/re/linux_loader_emu.py OUT_DIR [--decompress] [--screen out.png]

OUT_DIR is scripts/build-linux.sh's output (linux-ram.bin, zImage, dtbs).
The phone's peripherals are plain RAM, except:
  - the 1 kHz AP syst counter (0x4023000c) advances one tick per read, so
    every bounded wait in the loader ends;
  - the AP timers' shadow value (0x40220018/38) counts down at 32768 Hz of
    that clock, so the loader should pick the Unisoc-timer device tree.

Checks:
  1. the loader reaches the zImage entry (0x81c00000) in ARM SVC mode with
     r0 = 0, r1 = ~0, r2 = 0x82500000;
  2. the zImage there is byte-exact, the tree is the sprd one, and its rate
     slots hold 32768;
  3. with --decompress, the zImage decompressor runs on and jumps to the
     kernel at 0x81008000 (fdt_check_mem_start moved it into our RAM).
"""
import struct
import sys

from unicorn import Uc, UcError, UC_ARCH_ARM, UC_MODE_ARM, UC_HOOK_MEM_READ, UC_HOOK_CODE
from unicorn.arm_const import UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_CPSR

out = sys.argv[1]
decompress = '--decompress' in sys.argv
img = open(f'{out}/linux-ram.bin', 'rb').read()
zimage = open(f'{out}/zImage', 'rb').read()
dtb_sprd = open(f'{out}/it9220-sprd.dtb', 'rb').read()

LOAD, ZIMAGE, DTB = 0x81000000, 0x81c00000, 0x82500000
mu = Uc(UC_ARCH_ARM, UC_MODE_ARM)
mu.mem_map(0x80000000, 0x04000000)            # 64 MB DRAM
for base, size in ((0x12000000, 0x10000), (0x20000000, 0x2000000),
                   (0x40000000, 0x1000000), (0x70000000, 0x1400000)):
    mu.mem_map(base, size)
mu.mem_write(LOAD, img)

ticks = [0]


def on_read(uc, access, addr, size, value, data):
    if addr == 0x4023000c:
        ticks[0] += 1
        uc.mem_write(addr, struct.pack('<I', ticks[0] & 0xffffffff))
    elif addr in (0x40220018, 0x40220038):
        v = (0xffffffff - ticks[0] * 32768 // 1000) & 0xffffffff
        uc.mem_write(addr, struct.pack('<I', v))


mu.hook_add(UC_HOOK_MEM_READ, on_read, begin=0x40220000, end=0x40230010)

stops = {ZIMAGE: 'zimage', 0x81008000: 'kernel'}
hit = []


def on_code(uc, addr, size, data):
    if addr in stops and stops[addr] not in hit:
        hit.append(stops[addr])
        uc.emu_stop()


mu.hook_add(UC_HOOK_CODE, on_code, begin=ZIMAGE, end=ZIMAGE + 4)
mu.hook_add(UC_HOOK_CODE, on_code, begin=0x81008000, end=0x81008004)

ok = True


def check(cond, what):
    global ok
    print(('PASS ' if cond else 'FAIL ') + what)
    ok &= bool(cond)


check(img[:4] == b'DHTB', 'image starts with DHTB (launch.c refuses anything else)')
check(len(img) <= 0xb00000 - 0x400000, 'image fits launch.c size limit (7 MB)')

# the hand-off enters at +0x200 in ARM SVC mode, IRQ/FIQ masked
mu.reg_write(UC_ARM_REG_CPSR, 0x1d3)
try:
    mu.emu_start(LOAD + 0x200, 0, count=400_000_000)
except UcError as e:
    print('emulation error', e, hex(mu.reg_read(UC_ARM_REG_PC)))
check('zimage' in hit, 'loader reached the zImage entry')
if 'zimage' in hit:
    r0, r1, r2 = (mu.reg_read(r) for r in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2))
    cpsr = mu.reg_read(UC_ARM_REG_CPSR)
    check(r0 == 0 and r1 == 0xffffffff and r2 == DTB, f'boot registers r0={r0:#x} r1={r1:#x} r2={r2:#x}')
    check(cpsr & 0x1f == 0x13 and not cpsr & 0x20 and cpsr & 0xc0 == 0xc0, f'ARM SVC, IRQ/FIQ masked (cpsr {cpsr:#x})')
    check(bytes(mu.mem_read(ZIMAGE, len(zimage))) == zimage, 'zImage byte-exact at 0x81c00000')
    tree = bytes(mu.mem_read(DTB, len(dtb_sprd)))
    want = dtb_sprd.replace(struct.pack('>I', 0xf7ee0001), struct.pack('>I', 32768))
    check(tree == want, 'Unisoc-timer tree, rate slot = 32768')
    print(f'  ({ticks[0]} syst ticks used)')
    if '--screen' in sys.argv:      # the loader's boot screen as a PNG
        from PIL import Image
        png = sys.argv[sys.argv.index('--screen') + 1]
        raw = bytes(mu.mem_read(0x82580000, 240 * 320 * 2))
        im = Image.new('RGB', (240, 320))
        px = [struct.unpack_from('<H', raw, i * 2)[0] for i in range(240 * 320)]
        im.putdata([((v >> 11) << 3, (v >> 5 & 63) << 2, (v & 31) << 3) for v in px])
        im.save(png)
        print('  screen ->', png)
    if decompress:
        try:
            mu.emu_start(ZIMAGE, 0, count=3_000_000_000)
        except UcError as e:
            print('emulation error', e, hex(mu.reg_read(UC_ARM_REG_PC)))
        check('kernel' in hit, 'decompressor jumped to the kernel at 0x81008000')
        if 'kernel' in hit:
            r2 = mu.reg_read(UC_ARM_REG_R2)
            check(r2 == DTB, f'kernel gets the tree in r2 ({r2:#x})')
            head = bytes(mu.mem_read(0x81008000, 4))
            print('  kernel first word', head.hex())
sys.exit(0 if ok else 1)
