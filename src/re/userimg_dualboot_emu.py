#!/usr/bin/env python3
"""Offline check of the launcher's stock key (os/userimg/src/launch.c built
with -DWOS_STOCK_KEY, docs/calls-and-sms.md). Never touches the phone.

    nix develop .#kernel -c python3 src/re/userimg_dualboot_emu.py [WORKDIR]

Builds the launcher twice around a dummy RAM image (with and without the
define), runs both under Unicorn in a fake T_P_APP, and checks:
  1. without the define the launcher hands off on the first update, as
     before (the key code is not compiled in);
  2. with it, an update before the window ends goes to stock and allocates
     nothing;
  3. after the window, with no key, it hands off;
  4. a key-down of the stock key inside the window keeps stock for the whole
     boot: no hand-off, no allocation, also after the window;
  5. another key, or the key's release, does not;
  6. the key signal itself is still passed on to stock.
"""
import os
import struct
import subprocess
import sys
import tempfile

from unicorn import Uc, UcError, UC_ARCH_ARM, UC_MODE_THUMB, UC_HOOK_CODE
from unicorn.arm_const import (UC_ARM_REG_PC, UC_ARM_REG_LR, UC_ARM_REG_SP, UC_ARM_REG_R0,
                               UC_ARM_REG_CPSR)

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
SRC = os.path.join(ROOT, "os", "userimg")
BLOB = 0x88CDB000
STOCK_UPDATE, STOCK_DISPATCH = 0x882CE7FA, 0x88B0A778
SCI_ALLOC, GET_TICK = 0x8151E878, 0x8151E24E
CUR_THREAD, POOL, THREAD, HEAP = 0x81C21F78, 0x81C903D4, 0x82100000, 0x82200000
ENTRY, RET = 0x81000200, 0x80001000
TRIED, STAY = 0x574F5346, 0x574F5354
KEY = 0x30                                   # the 0 key
WINDOW = 8000


def build(work, name, defines):
    gcc = ["arm-none-eabi-gcc", "-c", "-mcpu=cortex-a7"]
    ram = os.path.join(work, "ram")
    os.makedirs(ram, exist_ok=True)
    with open(os.path.join(ram, "weaveros-ram.bin"), "wb") as f:
        f.write(b"DHTB" + bytes(range(256)) * 32)             # any image with the header
    o = lambda n: os.path.join(work, name + "-" + n)
    subprocess.check_call(gcc + ["-mthumb", os.path.join(SRC, "src", "entry.s"), "-o", o("entry.o")])
    subprocess.check_call(gcc + ["-I", ram, os.path.join(SRC, "src", "launch_img.s"), "-o", o("img.o")])
    subprocess.check_call(gcc + ["-mthumb", "-mfloat-abi=soft", "-O2", "-ffreestanding", "-fno-builtin",
                                 "-mno-unaligned-access", "-Wall", "-Wextra", "-Werror"] + defines +
                          [os.path.join(SRC, "src", "launch.c"), "-o", o("launch.o")])
    subprocess.check_call(["arm-none-eabi-ld", "-T", os.path.join(SRC, "userimg.ld"),
                           o("entry.o"), o("launch.o"), o("img.o"), "-o", o("launcher.elf")])
    subprocess.check_call(["arm-none-eabi-objcopy", "-O", "binary", o("launcher.elf"), o("launcher.bin")])
    return open(o("launcher.bin"), "rb").read()


class Boot:
    """One power-on: the thread block and its mark persist across calls."""

    def __init__(self, blob):
        self.uc = uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
        uc.mem_map(0x80000000, 0x4000000)
        uc.mem_map(0x88000000, 0x1200000)
        uc.mem_write(BLOB, blob)
        for a in (STOCK_UPDATE, STOCK_DISPATCH, SCI_ALLOC, GET_TICK):
            uc.mem_write(a, b"\x70\x47")
        uc.mem_write(RET, b"\xfe\xe7")
        uc.mem_write(THREAD - 8, struct.pack("<II", 0x20021201, 21))
        uc.mem_write(CUR_THREAD, struct.pack("<I", THREAD))
        uc.mem_write(POOL, struct.pack("<III", 0x42595445, 0, 8 << 20))
        self.tick = 0
        self.heap = HEAP
        self.allocs = 0
        self.stock_updates = 0
        self.dispatched = 0
        self.end = None
        uc.hook_add(UC_HOOK_CODE, self._hook)
        sctlr = uc.cpr_read(15, 0, 1, 0, 0, 1, False)
        uc.cpr_write(15, 0, 1, 0, 0, 1, False, sctlr | 0x1804)

    def _hook(self, uc, addr, size, _):
        if addr == SCI_ALLOC:
            n = uc.reg_read(UC_ARM_REG_R0)
            uc.reg_write(UC_ARM_REG_R0, self.heap)
            self.heap = (self.heap + n + 0xFFF) & ~0xFFF
            self.allocs += 1
        elif addr == GET_TICK:
            uc.reg_write(UC_ARM_REG_R0, self.tick)
        elif addr == STOCK_UPDATE:
            self.stock_updates += 1
        elif addr == STOCK_DISPATCH:
            self.dispatched += 1
        elif addr == ENTRY:
            self.end = "handed off"
            uc.emu_stop()
        elif addr == RET:
            self.end = "stock"
            uc.emu_stop()

    def _call(self, entry, r0):
        uc = self.uc
        self.end = None
        uc.reg_write(UC_ARM_REG_CPSR, 0x13 | 0x20)
        uc.reg_write(UC_ARM_REG_SP, 0x83000000)
        uc.reg_write(UC_ARM_REG_LR, RET | 1)
        uc.reg_write(UC_ARM_REG_R0, r0)
        try:
            uc.emu_start(entry | 1, 0, count=200_000_000)
        except UcError as e:
            self.end = "fault %s at %#x" % (e, uc.reg_read(UC_ARM_REG_PC))
        return self.end

    def update(self, tick):
        self.tick = tick
        return self._call(BLOB + 0x10, 7)

    def signal(self, code, sender, key):
        sig, sigp = 0x82F00000, 0x82F01000
        self.uc.mem_write(sig, struct.pack("<HHIIII", code, 20, 0, 0, sender, key))
        self.uc.mem_write(sigp, struct.pack("<I", sig))
        return self._call(BLOB + 0x00, sigp)

    def mark(self):
        return struct.unpack("<I", self.uc.mem_read(THREAD + 100, 4))[0]


def main():
    work = sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp(prefix="wos-dualboot-")
    os.makedirs(work, exist_ok=True)
    plain = build(work, "plain", [])
    keyed = build(work, "keyed", ["-DWOS_STOCK_KEY=%#x" % KEY, "-DWOS_STOCK_KEY_WINDOW_MS=%du" % WINDOW])
    results = []

    def check(what, ok, detail=""):
        results.append(bool(ok))
        print("%s  %s%s" % ("PASS" if ok else "FAIL", what, ("  [%s]" % detail) if not ok else ""))

    b = Boot(plain)
    check("1. without the define: hand-off on the first update, as before",
          b.update(100) == "handed off" and b.mark() == TRIED and b.allocs == 2, "%s %#x" % (b.end, b.mark()))

    b = Boot(keyed)
    check("2. keyed build, before the window ends: stock runs, nothing allocated",
          b.update(100) == "stock" and b.update(WINDOW - 1) == "stock" and b.allocs == 0
          and b.stock_updates == 2 and b.mark() == 0, "%s allocs %d" % (b.end, b.allocs))
    check("3. after the window with no key: hand-off",
          b.update(WINDOW) == "handed off" and b.mark() == TRIED, b.end)

    b = Boot(keyed)
    b.update(100)
    r = b.signal(0x201, 2, KEY)
    check("4. the stock key inside the window marks the boot and is still passed to stock",
          r == "stock" and b.mark() == STAY and b.dispatched == 1, "%s %#x" % (r, b.mark()))
    check("   ...and stock keeps the phone after the window: no hand-off, no allocation",
          b.update(WINDOW + 5000) == "stock" and b.update(600000) == "stock" and b.allocs == 0, b.end)

    for what, code, sender, key in (("another key", 0x201, 2, 0x31), ("the key's release", 0x202, 2, KEY),
                                    ("the same code from another task", 0x201, 7, KEY)):
        b = Boot(keyed)
        b.update(100)
        b.signal(code, sender, key)
        check("5. %s does not keep stock" % what,
              b.mark() != STAY and b.dispatched == 1 and b.update(WINDOW) == "handed off", b.end)

    bad = results.count(False)
    print("%d checks, %d failed" % (len(results), bad))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
