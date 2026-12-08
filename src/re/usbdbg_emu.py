#!/usr/bin/env python3
"""Run the hosted build's compiled USB debug code (ARM, from host.elf) under
unicorn against the MUSB register model, and drive it with the real PC tool.

    python3 src/re/usbdbg_emu.py os/userimg/target/host-cloud/host.elf

What it checks that the native tests cannot:
  - the code the phone runs (clang, Thumb-2, strict alignment) behaves like
    the natively built driver: enumeration, every itel-debug command, a steal;
  - no unaligned memory access, no access outside the blob, RAM and the USB
    registers, and no call into the stock kernel except GET_TICK;
  - how many ARM instructions one 10 ms poll costs (timer-context budget).
Never touches the phone. Needs unicorn and a C compiler.
"""
import ctypes
import io
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import unicorn as U
from unicorn.arm_const import (UC_ARM_REG_LR, UC_ARM_REG_PC, UC_ARM_REG_R0, UC_ARM_REG_R1,
                               UC_ARM_REG_R2, UC_ARM_REG_SP, UC_ARM_REG_C1_C0_2, UC_ARM_REG_FPEXC,
                               UC_ARM_REG_CP_REG)

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "src" / "dumper"))
import itel_debug as dbg  # noqa: E402
import test_itel_debug as tdbg  # noqa: E402

BLOB_BASE, BLOB_SIZE = 0x88000000, 0x1180000
RAM_BASE, RAM_SIZE = 0x80000000, 0x4000000      # FW_RAM_LO..HI
USB_BASE = 0x20200000
AHB_BASE = 0x20E00000
HOST_ADDR = 0x83000000
STACK_TOP = 0x83F00000
STOP = 0x83F80000                                 # return address: emulation ends here
GET_TICK = 0x8151E24E                             # FW_SCI_GET_TICK & ~1
BLOB_FILE_BASE = 0x88CDB000                       # userimg.ld


def sh(*cmd):
    return subprocess.check_output(cmd, text=True)


def symbols(elf):
    out = {}
    for line in sh("llvm-nm", elf).splitlines():
        p = line.split()
        if len(p) == 3:
            out[p[2]] = int(p[0], 16)
    return out


def host_layout():
    """offsetof(Host, dbg) and sizeof(Host) as the ARM compiler lays them out."""
    d = Path(tempfile.mkdtemp(prefix="usbdbg-probe-"))
    (d / "p.c").write_text('#include "host.c"\n__attribute__((used)) const unsigned wos_probe[2] = '
                           '{ offsetof(Host, dbg), sizeof(Host) };\n')
    subprocess.check_call(["clang", "--target=armv7a-none-eabi", "-mcpu=cortex-a7", "-mthumb",
                           "-mfloat-abi=softfp", "-O2", "-ffreestanding", "-fno-builtin", "-w",
                           f"-I{ROOT}/os/userimg/src", f"-I{ROOT}/os/usbdbg", "-c", str(d / "p.c"),
                           "-o", str(d / "p.o")])
    off = next(int(l.split()[0], 16) for l in sh("llvm-nm", str(d / "p.o")).splitlines()
               if l.endswith(" wos_probe"))
    data = b""
    for line in sh("llvm-objdump", "-s", "-j", ".rodata", str(d / "p.o")).splitlines():
        p = line.split()
        if len(p) >= 2 and len(p[0]) == 4 and all(c in "0123456789abcdef" for c in p[0]):
            data += b"".join(bytes.fromhex(w) for w in p[1:5] if all(c in "0123456789abcdef" for c in w))
    return [int.from_bytes(data[off + 4 * i:off + 4 * i + 4], "little") for i in range(2)]


class Emu:
    def __init__(self, elf, lib):
        self.lib = lib
        self.sym = symbols(elf)
        blob = Path(elf).with_suffix(".bin").read_bytes()
        self.dbg_off, self.host_size = host_layout()
        self.d = HOST_ADDR + self.dbg_off
        self.tick = 0
        self.problems = []
        self.trace = None
        self.max_insns = 0
        mu = self.mu = U.Uc(U.UC_ARCH_ARM, U.UC_MODE_THUMB)
        mu.mem_map(BLOB_BASE, BLOB_SIZE)
        mu.mem_write(BLOB_FILE_BASE, blob)
        mu.mem_map(RAM_BASE, RAM_SIZE)
        # USB registers: plain memory refreshed by a hook before every load.
        mu.mem_map(USB_BASE, 0x1000)
        mu.hook_add(U.UC_HOOK_MEM_READ, self.usb_load, begin=USB_BASE, end=USB_BASE + 0xFFF)
        mu.hook_add(U.UC_HOOK_MEM_WRITE, self.usb_store, begin=USB_BASE, end=USB_BASE + 0xFFF)
        # AHB_EB (0x20e00000): bit 4 (0x10) = USB clock enabled, bit 11 (0x800) = LCDC clock enabled.
        mu.mem_map(AHB_BASE, 0x1000)
        mu.mem_write(AHB_BASE, (0x810).to_bytes(4, "little"))
        # VFP on (the blob is built softfp with VFP instructions allowed)
        mu.reg_write(UC_ARM_REG_C1_C0_2, mu.reg_read(UC_ARM_REG_C1_C0_2) | (0xF << 20))
        mu.reg_write(UC_ARM_REG_FPEXC, 0x40000000)
        mu.hook_add(U.UC_HOOK_CODE, self.stock_call, begin=RAM_BASE, end=STACK_TOP - 0x100000)
        # Alignment: SCTLR.A makes any unaligned load/store fault. (A Python
        # memory hook on RAM would do it too, but unicorn 2.1.4 then replays
        # the MMIO load of a Thumb-2 FIFO loop with an IT-conditional store
        # only once: every FIFO byte read back as the first one.)
        sctlr = (15, 0, 0, 1, 0, 0, 0)
        mu.reg_write(UC_ARM_REG_CP_REG, sctlr + (mu.reg_read(UC_ARM_REG_CP_REG, sctlr) | 2,))
        mu.hook_add(U.UC_HOOK_MEM_UNMAPPED, self.unmapped)
        if not os.environ.get("USBDBG_EMU_NOCOUNT"):
            mu.hook_add(U.UC_HOOK_CODE, self.count)
        self.call("wos_dbg_init", self.d)

    # -- hooks
    def usb_load(self, uc, kind, addr, size, value, _):
        v = self.usb_read(uc, addr - USB_BASE, size, None)
        uc.mem_write(addr, int(v).to_bytes(size, "little"))

    def usb_store(self, uc, kind, addr, size, value, _):
        self.usb_write(uc, addr - USB_BASE, size, value, None)

    def usb_read(self, uc, off, size, _):
        v = self._usb_read(off, size)
        if self.trace is not None:
            self.trace.append(f"R {off:#05x}/{size} = {v:#x}")
        return v

    def _usb_read(self, off, size):
        if off % size:
            self.problems.append(f"unaligned USB read +{off:#x}/{size}")
        if size == 1:
            return self.lib.wos_usb_test_rd8(off)
        if size == 2:
            return self.lib.wos_usb_test_rd16(off)
        self.problems.append(f"32-bit USB read +{off:#x}")
        return self.lib.wos_usb_test_rd16(off) | self.lib.wos_usb_test_rd16(off + 2) << 16

    def usb_write(self, uc, off, size, value, _):
        if self.trace is not None:
            self.trace.append(f"W {off:#05x}/{size} <- {value:#x}")
        if off % size:
            self.problems.append(f"unaligned USB write +{off:#x}/{size}")
        if size == 1:
            self.lib.wos_usb_test_wr8(off, value & 0xFF)
        elif size == 2:
            self.lib.wos_usb_test_wr16(off, value & 0xFFFF)
        else:
            self.problems.append(f"32-bit USB write +{off:#x}")

    def stock_call(self, uc, addr, size, _):
        if addr == GET_TICK:
            uc.reg_write(UC_ARM_REG_R0, self.tick)
            uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))
        elif addr != STOP:
            self.problems.append(f"call into stock code at {addr:#x}")
            uc.emu_stop()

    def unmapped(self, uc, kind, addr, size, value, _):
        self.problems.append(f"access to unmapped {addr:#x} pc {uc.reg_read(UC_ARM_REG_PC):#x}")
        return False

    def count(self, uc, addr, size, _):
        self.insns += 1

    # -- calls
    def call(self, name, *args):
        mu = self.mu
        for r, v in zip((UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2), args):
            mu.reg_write(r, v & 0xFFFFFFFF)
        mu.reg_write(UC_ARM_REG_SP, STACK_TOP)
        mu.reg_write(UC_ARM_REG_LR, STOP | 1)
        self.insns = 0
        try:
            mu.emu_start(self.sym[name] | 1, STOP, count=5_000_000)
        except U.UcError as e:
            self.problems.append(f"{name}: {e} at pc {mu.reg_read(UC_ARM_REG_PC):#x}")
        if mu.reg_read(UC_ARM_REG_PC) != STOP:
            self.problems.append(f"{name} did not return (pc {mu.reg_read(UC_ARM_REG_PC):#x})")
        return mu.reg_read(UC_ARM_REG_R0)

    def poll(self, now, vbus):
        self.tick = now
        self.call("wos_usb_poll", self.d, now, vbus)
        self.max_insns = max(self.max_insns, self.insns)


def main(argv):
    elf = argv[1] if len(argv) > 1 else str(ROOT / "os/userimg/target/host-cloud/host.elf")
    lib = tdbg.build_sim()
    lib.wos_usb_test_rd8.restype = ctypes.c_uint8
    lib.wos_usb_test_rd16.restype = ctypes.c_uint16
    lib.wos_usb_test_rd8.argtypes = [ctypes.c_uint32]
    lib.wos_usb_test_rd16.argtypes = [ctypes.c_uint32]
    lib.wos_usb_test_wr8.argtypes = [ctypes.c_uint32, ctypes.c_uint8]
    lib.wos_usb_test_wr16.argtypes = [ctypes.c_uint32, ctypes.c_uint16]
    fails = []

    def check(name, ok, detail=""):
        print(("PASS " if ok else "FAIL ") + name + (f": {detail}" if detail and not ok else ""))
        if not ok:
            fails.append(name)

    for hs in (True, False):
        lib.sim_init(1 if hs else 0)
        emu = Emu(elf, lib)
        hook = ctypes.CFUNCTYPE(None, ctypes.c_uint32, ctypes.c_int)(lambda now, vbus: emu.poll(now, vbus))
        lib.sim_set_poll_hook(hook)
        lk = tdbg.SimLinkKeep(lib)
        speed = "high" if hs else "full"
        try:
            dev, cfg = lk.enumerate_any()
            check(f"{speed} speed: enumerates as 1782:4d57", dev[8:12] == bytes([0x82, 0x17, 0x57, 0x4D]))
            out = io.StringIO()
            dbg.main(["info"], link=lk, out=out)
            check(f"{speed} speed: info", "build hosted" in out.getvalue(), out.getvalue())
            out = io.StringIO()
            dbg.main(["stats"], link=lk, out=out)
            check(f"{speed} speed: stats", "usb.state 4" in out.getvalue() and "lcd.frames" in out.getvalue(),
                  out.getvalue()[:300])
            out = io.StringIO()
            dbg.main(["log"], link=lk, out=out)
            check(f"{speed} speed: log has the link events", "usb: configured by the PC" in out.getvalue(),
                  out.getvalue())
            ph = dbg.Phone(lk)
            emu.mu.mem_write(HOST_ADDR, b"WEAV" + bytes(range(60)))
            check(f"{speed} speed: peek", ph.peek(HOST_ADDR, 8, 4) == b"WEAV" + bytes(range(4)))
            ph.poke(HOST_ADDR + 8, (0xA5A5A5A5).to_bytes(4, "little"))
            check(f"{speed} speed: poke", bytes(emu.mu.mem_read(HOST_ADDR + 8, 4)) == b"\xa5" * 4)
            ph.key(0x0D)
            kq_w = emu.d + 16 + 16384 + 0  # magic, enabled, head, dropped, ring, then kq_w
            check(f"{speed} speed: key queued", int.from_bytes(emu.mu.mem_read(kq_w, 4), "little") == 2)
            try:
                ph.peek(0x10000000, 4)
                check(f"{speed} speed: peek outside the windows refused", False)
            except dbg.DebugError:
                check(f"{speed} speed: peek outside the windows refused", True)
            # Simulate stock unplugging USB and clearing AHB_EB bit 4 (0x10):
            # polling must not touch any 0x20200000.. MUSB register.
            lib.sim_set_clocked(0)
            emu.mu.mem_write(AHB_BASE, (0x800).to_bytes(4, "little"))
            emu.poll(20_000, -1)
            emu.poll(20_010, -1)
            check(f"{speed} speed: AHB clock gated unplug touches no USB regs", lib.sim_bad_access() == 0)
            lib.sim_set_clocked(1)
            emu.mu.mem_write(AHB_BASE, (0x810).to_bytes(4, "little"))
        finally:
            lib.sim_set_poll_hook(ctypes.cast(None, type(hook)))
        check(f"{speed} speed: no stray, unaligned or stock accesses", not emu.problems,
              "; ".join(sorted(set(emu.problems))[:8]))
        print(f"     longest poll: {emu.max_insns} ARM instructions")
        check(f"{speed} speed: a poll stays under 200k instructions (~1 ms)", emu.max_insns < 200_000)
    print("ALL PASS" if not fails else f"{len(fails)} FAILED")
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
