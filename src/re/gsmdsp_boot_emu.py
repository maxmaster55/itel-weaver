#!/usr/bin/env python3
"""Trace how the stock kernel loads and starts the GSM DSP (read-only, PC only).

Runs the stock KernelImg's own code in Unicorn: the partition loader in
init.c, the layer-1 pointer set-up, the shared-memory initialisation, the
DSP reset/boot-vector sequence, the mailbox driver (interrupt to and from the
DSP) and the frame-instruction writer. Every memory-mapped register access and
every write into the DSP's memory is printed with the stock code address that
made it. RTOS and trace calls are replaced by stand-ins and listed.

  nix develop .#kernel -c python3 src/re/gsmdsp_boot_emu.py dump/hello-*/kernel.bin [scenario ...]

Scenarios (default: all): load ptrs shm boot reboot wait mbox irq lte wtlcp
plot resp.
`--json FILE` also writes the register sequences, which
src/re/gsmdsp_driver_check.py compares with the Linux driver.
docs/gsm-dsp.md is written from this output.
"""
import json
import struct
import sys
from pathlib import Path

from unicorn import (Uc, UC_ARCH_ARM, UC_MODE_THUMB, UC_HOOK_CODE,
                     UC_HOOK_MEM_READ, UC_HOOK_MEM_WRITE, UC_HOOK_MEM_UNMAPPED,
                     UC_MEM_WRITE)
from unicorn.arm_const import (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2,
                               UC_ARM_REG_R3, UC_ARM_REG_SP, UC_ARM_REG_LR,
                               UC_ARM_REG_PC, UC_ARM_REG_CPSR)

sys.path.insert(0, str(Path(__file__).parent))
import scatter  # noqa: E402

FILE_BASE = 0x80E65E00
RAM_LO, RAM_HI = 0x80000000, 0x84000000
STACK = 0x83F00000
SENTINEL = 0x83FF0000
DSP_LO, DSP_HI = 0x80100000, 0x80906000     # GSM DSP + LTE DSP RAM

# Stock code that runs natively.
NATIVE = [
    (0x80F4E00C, 0x80F4E210),   # init.c: partition loader, CM4 start
    (0x810105E0, 0x810105FC),   # load address/size getters
    (0x80FEDDC6, 0x80FEDE26),   # layer-1 base pointers
    (0x812DAE3C, 0x812DAF90),   # DSP HAL thunks
    (0x815B8FBC, 0x815B919A),   # DSP HAL (addresses, reset, boot vector)
    (0x81476494, 0x8147650C),   # sharedmem_proc.c: pointer table
    (0x8147631E, 0x81476334),   # read16 until stable
    (0x81483830, 0x81483844),   # write16 and verify
    (0x80F3F6B8, 0x80F3F784),   # shared memory start values
    (0x80F3F7A8, 0x80F3F94E),   # DSP restart, wait for ready
    (0x8119941E, 0x811994A4),   # layer1_dsp_download.c: DSP start
    (0x81525024, 0x81525424),   # mbox_phy.c
    (0x81525588, 0x81525600),
    (0x812BA360, 0x812BA41A),   # mailbox_hal.c
    (0x816FEDAC, 0x816FEDE4),   # mbox send (direct or queued)
    (0x816FEE06, 0x816FEE0E),
    (0x811ECF64, 0x811ECFA8),   # interrupt to the GSM DSP, handler registration
    (0x8167FE36, 0x8167FE9C),   # LTE DSP start
    (0x8106408C, 0x810641BC),   # DRV_WTLCP_Is_PowerOn_Ready
    (0x81063E20, 0x81064800),   # radio power-on 0x8106469a and its helpers
    (0x80FC1BCE, 0x80FC1BEE),   # layer-1 mode getter
    (0x8148B400, 0x8148B7C0),   # frameinstrutil.c: idle / power-measurement frame
    (0x814762F0, 0x81476304),
    (0x81476854, 0x81476922),   # sharedmem_proc.c: write one frame instruction
    (0x814792E2, 0x8147936E),   # sharedmem_proc.c: read one DSP response
    (0x81478EA8, 0x81478F66),   # sharedmem_proc.c: command queue writer
    (0x81478C78, 0x81478C7C),   # its shared epilogue
]

NAMES = {
    0x80E6B666: "nv_size", 0x80E6BCCC: "nv_read",
    0x810DFD04: "trace", 0x0: "trace",   # osa_exit and the null OS callback it guards
    0x81523192: "trace", 0x81523068: "printf", 0x812C87F4: "mark",
    0x816FEBE0: "mark", 0x81519B5C: "trace", 0x81519AE4: "trace",
    0x81519DDA: "irq_off", 0x81519D8A: "irq_restore", 0x8151E24E: "tick",
    0x8151CA76: "sleep", 0x815208C0: "ASSERT", 0x81522554: "ASSERT2",
    0x815224AC: "sprintf", 0x815224A0: "in_assert",
    0x8151E1FE: "memset", 0x8151E19C: "memcpy", 0x815227D8: "memcpy",
    0x81523B36: "bzero",
    0x816CB36C: "bml_open", 0x816CBB96: "bml_info", 0x816CB47A: "bml_read",
    0x811EAB44: "isr_reg", 0x811EAB48: "isr_reg2", 0x811EAB84: "irq_enable",
    0x811EAB88: "irq_disable", 0x80E68446: "tick",
}

REG_NAMES = {
    0x402E0004: "AON_APB.EB0 (set alias 0x402E1004)",
    0x402E006C: "AON_APB+0x6C",
    0x402E0130: "AON_APB+0x130 DSP soft reset (bit17 GSM, bit16 LTE)",
    0x402E0248: "AON_APB+0x248 LTE DSP boot vector",
    0x402E024C: "AON_APB+0x24C LTE DSP boot enable",
    0x402E0250: "AON_APB+0x250 GSM DSP boot vector",
    0x402E0254: "AON_APB+0x254 GSM DSP boot enable",
    0x402B00C4: "PMU+0xC4 power state",
    0x402B00D4: "PMU+0xD4 sleep state",
    0x400A0000: "MBOX in ID", 0x400A0004: "MBOX in MSG_LO", 0x400A0008: "MBOX in MSG_HI",
    0x400A000C: "MBOX in TRIGGER", 0x400A0010: "MBOX in FIFO_RST", 0x400A0014: "MBOX in FIFO_STS",
    0x400A0018: "MBOX in IRQ_STS", 0x400A001C: "MBOX in IRQ_MSK",
    0x400A8000: "MBOX out ID", 0x400A8004: "MBOX out MSG_LO", 0x400A8008: "MBOX out MSG_HI",
    0x400A800C: "MBOX out TRIGGER", 0x400A8010: "MBOX out FIFO_RST", 0x400A8014: "MBOX out FIFO_STS",
    0x400A8018: "MBOX out IRQ_STS", 0x400A801C: "MBOX out IRQ_MSK",
    0x400A8024: "MBOX out FIFO_DEPTH", 0x400A8028: "MBOX out VERSION",
}


_NV = None


def nv_items(path="dump/backup-20261106-093440/nv.trimmed.bin"):
    """The phone's NV items: u16 id, u16 size, data padded to 4 (from offset 4)."""
    global _NV
    if _NV is None:
        d = Path(path).read_bytes()
        _NV, o = {}, 4
        while o + 4 <= len(d):
            i, n = struct.unpack_from("<HH", d, o)
            if i == 0xFFFF or n == 0xFFFF:
                break
            _NV.setdefault(i, d[o + 4:o + 4 + n])
            o += 4 + ((n + 3) & ~3)
    return _NV


class Emu:
    def __init__(self, image_path, verbose_reads=False):
        self.img = Path(image_path).read_bytes()
        self.uc = uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
        uc.mem_map(RAM_LO, RAM_HI - RAM_LO)
        uc.mem_write(FILE_BASE, self.img)
        header = scatter.SCATTER_HEADER - FILE_BASE
        start, end = struct.unpack_from("<II", self.img, header)
        records = list(struct.iter_unpack("<IIII", self.img[start + header:end + header]))
        src, dest, size, _ = records[0]
        ram, _ = scatter.decode(self.img, src - FILE_BASE, size)
        uc.mem_write(dest, ram)
        for base, size in ((0x0, 0x20000), (0x400A0000, 0x10000),
                           (0x402B0000, 0x3000), (0x402E0000, 0x3000),
                           (0x50800000, 0x1000), (0x60830000, 0x3000),
                           (0x5150D000, 0x1000)):
            uc.mem_map(base, size)
        self.verbose_reads = verbose_reads
        self.out_calls = {}
        self.events = []          # (kind, addr, value, pc) of the current call
        self.read_hook = None
        self.ticks = 0
        self.bml = {}
        self.insns = 0
        self.stop_at = None
        uc.hook_add(UC_HOOK_CODE, self.on_code)
        uc.hook_add(UC_HOOK_MEM_WRITE | UC_HOOK_MEM_READ, self.on_mmio,
                    begin=0x0, end=0x7FFFFFFF)
        uc.hook_add(UC_HOOK_MEM_WRITE, self.on_dspram, begin=DSP_LO, end=DSP_HI - 1)
        uc.hook_add(UC_HOOK_MEM_READ, self.on_dspread, begin=DSP_LO, end=DSP_HI - 1)
        uc.hook_add(UC_HOOK_MEM_UNMAPPED, self.on_unmapped)

    def r(self, n):
        return self.uc.reg_read((UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3)[n])

    def rd32(self, a):
        return struct.unpack("<I", self.uc.mem_read(a, 4))[0]

    def rd16(self, a):
        return struct.unpack("<H", self.uc.mem_read(a, 2))[0]

    def wr32(self, a, v):
        self.uc.mem_write(a, struct.pack("<I", v & 0xFFFFFFFF))

    def wr16(self, a, v):
        self.uc.mem_write(a, struct.pack("<H", v & 0xFFFF))

    def cstr(self, a, limit=200):
        out = bytearray()
        while len(out) < limit:
            b = self.uc.mem_read(a + len(out), 1)[0]
            if not b:
                break
            out.append(b)
        return out.decode("latin1")

    def log(self, text):
        print(text)

    def lr(self):
        return self.uc.reg_read(UC_ARM_REG_LR) & ~1

    def ret(self, value=0):
        self.uc.reg_write(UC_ARM_REG_R0, value & 0xFFFFFFFF)
        self.uc.reg_write(UC_ARM_REG_PC, self.uc.reg_read(UC_ARM_REG_LR) | 1)

    def on_unmapped(self, uc, access, address, size, value, _):
        pc = uc.reg_read(UC_ARM_REG_PC)
        self.log(f"!! unmapped {'write' if access == UC_MEM_WRITE else 'read'} "
                 f"{address:#x} at {pc:#x}")
        if getattr(self, "automap", False) and address >= 0x20000000:
            uc.mem_map(address & ~0xFFF, 0x1000)     # an I/O page nobody mapped yet
            uc.hook_add(UC_HOOK_MEM_WRITE | UC_HOOK_MEM_READ, self.on_mmio,
                        begin=address & ~0xFFF, end=(address | 0xFFF))
            return True
        return False

    def on_mmio(self, uc, access, address, size, value, _):
        pc = uc.reg_read(UC_ARM_REG_PC)
        name = REG_NAMES.get(address, "")
        if address < 0x20000:
            name = "IRAM (DSP dual-port area)"
        if access == UC_MEM_WRITE:
            value &= (1 << (8 * size)) - 1
            self.events.append(("W", address, value, pc))
            self.log(f"  {pc:08x}  W{size * 8:<2} {address:#010x} = {value:#x}   {name}")
        else:
            if self.read_hook:
                self.read_hook(address)
            cur = int.from_bytes(uc.mem_read(address, size), "little")
            self.events.append(("R", address, cur, pc))
            if self.verbose_reads or address >= 0x20000:
                self.log(f"  {pc:08x}  R{size * 8:<2} {address:#010x} -> {cur:#x}   {name}")

    def on_dspram(self, uc, access, address, size, value, _):
        pc = uc.reg_read(UC_ARM_REG_PC)
        value &= (1 << (8 * size)) - 1
        self.events.append(("W", address, value, pc))
        self.log(f"  {pc:08x}  W{size * 8:<2} {address:#010x} = {value:#x}   DSP RAM "
                 f"(gsmdsp.bin offset {address - 0x80120000:#x})")

    def on_dspread(self, uc, access, address, size, value, _):
        if self.read_hook:
            self.read_hook(address)

    def native(self, pc):
        return getattr(self, "all_native", False) or any(lo <= pc < hi for lo, hi in NATIVE)

    def on_code(self, uc, address, size, _):
        self.insns += 1
        if address == SENTINEL or address == self.stop_at:
            uc.emu_stop()
            return
        name = NAMES.get(address)
        if not name and self.native(address):
            return
        if name in ("trace", "mark", "irq_off", "irq_restore", "in_assert"):
            return self.ret(0)
        if name == "printf":
            self.log(f"  {self.lr():08x}  printf {self.cstr(self.r(0))!r}")
            return self.ret(0)
        if name == "sprintf":
            return self.ret(self.r(0))
        if name == "tick":
            self.ticks += 1
            return self.ret(self.ticks)
        if name == "sleep":
            self.log(f"  {self.lr():08x}  sleep {self.r(0)} ms")
            return self.ret(0)
        if name in ("nv_size", "nv_read"):
            nv = nv_items()
            item = nv.get(self.r(0))
            if name == "nv_size":
                self.log(f"  {self.lr():08x}  NV size {self.r(0):#x} -> "
                         f"{len(item) if item else 0:#x}")
                return self.ret(len(item) if item else 0)
            self.log(f"  {self.lr():08x}  NV read {self.r(0):#x} ({self.r(1):#x} bytes) -> "
                     f"{self.r(2):#x}{'' if item else ' MISSING'}")
            if not item:
                return self.ret(1)
            uc.mem_write(self.r(2), item[:self.r(1)])
            return self.ret(0)
        if name == "memset":
            dst, val, n = self.r(0), self.r(1), self.r(2)
            self.log(f"  {self.lr():08x}  memset({dst:#x}, {val:#x}, {n:#x})")
            uc.mem_write(dst, bytes([val & 0xFF]) * n)
            return self.ret(dst)
        if name == "bzero":
            uc.mem_write(self.r(0), bytes(self.r(1)))
            return self.ret(0)
        if name == "memcpy":
            dst, src, n = self.r(0), self.r(1), self.r(2)
            data = bytes(uc.mem_read(src, n))
            if not RAM_LO + 0xE00000 <= dst < RAM_HI:
                self.log(f"  {self.lr():08x}  memcpy({dst:#x}, {src:#x}, {n:#x}) = {data[:16].hex()}")
            uc.mem_write(dst, data)
            return self.ret(dst)
        if name == "bml_open":
            pname = self.cstr(self.r(0))
            handle = 0x1000 + len(self.bml)
            self.bml[handle] = pname
            self.wr32(self.r(2), handle)
            self.log(f"  {self.lr():08x}  BML open {pname!r}")
            return self.ret(0)
        if name == "bml_info":
            info = self.r(1)
            self.wr32(info + 0x8C, 512)        # bytes per sector
            self.wr32(info + 0x98, 0x10000)    # sectors (stand-in, large enough)
            return self.ret(0)
        if name == "bml_read":
            pname = self.bml.get(self.r(0), "?")
            self.log(f"  {self.lr():08x}  BML read {pname!r}: first sector {self.r(1)}, "
                     f"{self.r(2)} sectors ({self.r(2) * 512:#x} bytes) -> {self.r(3):#x}")
            self.events.append(("LOAD", self.r(3), self.r(2) * 512, pname))
            return self.ret(0)
        if name in ("isr_reg", "isr_reg2"):
            self.log(f"  {self.lr():08x}  ISR register: interrupt {self.r(0)} "
                     f"(GIC SPI {self.r(0)}, docs/linux.md) -> {self.r(1) & ~1:#x}")
            self.events.append(("ISR", self.r(0), self.r(1) & ~1, self.lr()))
            return self.ret(0)
        if name in ("irq_enable", "irq_disable"):
            self.log(f"  {self.lr():08x}  {name} {self.r(0)}")
            return self.ret(0)
        if name in ("ASSERT", "ASSERT2"):
            self.log(f"!! stock assert {self.cstr(self.r(0))!r} (from {self.lr():#x})")
            uc.emu_stop()
            return
        self.out_calls[address] = self.out_calls.get(address, 0) + 1
        if self.out_calls[address] > 300:
            self.log(f"!! {address:#x} called too often, stopping")
            uc.emu_stop()
            return
        self.log(f"  {self.lr():08x}  (stub) call {address:#x}"
                 f"({self.r(0):#x}, {self.r(1):#x}, {self.r(2):#x})")
        return self.ret(0)

    def call(self, fn, *args, label=None):
        uc = self.uc
        self.events = []
        self.insns = 0
        self.log(f"-- {label or hex(fn)}({', '.join(hex(a) for a in args)})")
        for i, a in enumerate(args):
            uc.reg_write((UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3)[i],
                         a & 0xFFFFFFFF)
        uc.reg_write(UC_ARM_REG_SP, STACK)
        uc.reg_write(UC_ARM_REG_LR, SENTINEL | 1)
        uc.reg_write(UC_ARM_REG_CPSR, 0x30 | 0x13)
        uc.emu_start(fn | 1, SENTINEL, count=3_000_000)
        self.log(f"   returns {uc.reg_read(UC_ARM_REG_R0):#x} after {self.insns} instructions")
        return list(self.events)


L1_MODE = 0x81C277A8 + 4          # u16, getter 0x80fc1bce
PTRS = 0x81C3C304                 # layer-1 base pointers (0x80feddd8)
SHM = 0x81C3BFA8                  # sharedmem_proc.c pointer table (0x81476494)


def writes(events):
    return [[f"{a:#x}", f"{v:#x}"] for k, a, v, _ in events if k == "W"]


def main():
    args = [a for a in sys.argv[1:] if not a.startswith("-")]
    image = args[0]
    wanted = args[1:] or ["load", "ptrs", "shm", "boot", "reboot", "wait", "mbox",
                          "irq", "lte", "wtlcp", "plot", "command", "resp"]
    out = {}
    e = Emu(image, verbose_reads="-r" in sys.argv)
    e.wr32(0x402E00FC, 0x98180000)     # AON chip id the loader tests (first CM4 name)

    if "load" in wanted:
        e.log("#### init.c 0x80f4e04e: read the CM4, GSM DSP and LTE DSP partitions")
        ev = e.call(0x80F4E04E, label="load images 0x80f4e04e")
        out["load"] = [[name, f"{addr:#x}", f"{size:#x}"] for k, addr, size, name in ev if k == "LOAD"]

    e.log("#### layer-1 base pointers 0x80feddd8 (always run: later steps use them)")
    e.call(0x80FEDDD8, label="base pointers 0x80feddd8")
    names = {8: "shared block B", 0xC: "= +0x14", 0x10: "dual-port area (IRAM)",
             0x14: "DSP RAM base (shared block A)", 0x18: "DSP RAM base (boot vector base)",
             0x1C: "IRAM offset"}
    for off, n in names.items():
        e.log(f"   [{PTRS + off:#x}] = {e.rd32(PTRS + off):#010x}   {n}")
    for off, n in ((0x18, "+0x18"), (0x1C, "+0x1c"), (0x20, "+0x20"), (0x24, "shared block A"),
                   (0x28, "dual-port area: FrameInst, RespQ, ..."), (0x2C, "+0x2c"),
                   (0x30, "+0x30"), (0x34, "shared block B")):
        e.log(f"   [{SHM + off:#x}] = {e.rd32(SHM + off):#010x}   {n}")
    out["pointers"] = {f"{off:#x}": f"{e.rd32(SHM + off):#x}" for off in range(0x18, 0x38, 4)}

    if "shm" in wanted:
        e.log("#### shared memory start values 0x80f3f6b8")
        ev = e.call(0x80F3F6B8, label="shm init 0x80f3f6b8")
        out["shm_init"] = writes(ev)

    if "boot" in wanted:
        e.log("#### layer1_dsp_download.c 0x8119941e: start the GSM DSP (cold)")
        e.wr16(L1_MODE, 0)
        e.uc.mem_write(0x81C3BF08, b"\x01")     # shared memory already initialised
        ev = e.call(0x8119941E, label="GSM DSP start 0x8119941e")
        out["boot"] = writes(ev)

    if "reboot" in wanted:
        for mode in (0, 1):
            e.log(f"#### 0x80f3f8a8: restart the GSM DSP, layer-1 mode {mode}")
            e.wr16(L1_MODE, mode)
            e.uc.mem_write(0x81C3C45E, b"\x00")
            ev = e.call(0x80F3F8A8, label=f"GSM DSP restart 0x80f3f8a8 (mode {mode})")
            out[f"restart_mode{mode}"] = writes(ev)

    if "wait" in wanted:
        for mode, flag in ((0, 0x80100000 + 0xB8000), (1, 0x80100000 + 0x20044)):
            e.log(f"#### 0x80f3f828: wait for the DSP's ready word, mode {mode} "
                  f"(the stand-in DSP answers 2 at the 4th poll)")
            e.wr16(L1_MODE, mode)
            e.uc.mem_write(0x81C3C45E, b"\x00")
            e.wr32(flag, 1)
            polls = [0]

            def dsp(addr, flag=flag, polls=polls):
                if addr == flag:
                    polls[0] += 1
                    if polls[0] == 4:
                        e.wr32(flag, 2)
            e.read_hook = dsp
            e.call(0x80F3F828, label="wait ready 0x80f3f828")
            e.read_hook = None
            e.log(f"   ready word {flag:#x} polled {polls[0]} times")
            out[f"ready_word_mode{mode}"] = f"{flag:#x}"

    if "mbox" in wanted:
        e.log("#### mbox_phy.c 0x815252c2: mailbox set-up")
        e.wr32(0x400A8024, 0x3F)       # FIFO depth register (stand-in)
        ev = e.call(0x815252C2, label="mailbox init 0x815252c2")
        out["mbox_init"] = writes(ev)
        out["mbox_irqs"] = [[i, f"{fn:#x}"] for k, i, fn, _ in ev if k == "ISR"]
        e.log("#### 0x811ecf80: register the GSM DSP handler (dspintisr.c) on mailbox core 2")
        e.call(0x811ECF80, 0x8117F9A5, 0x8117F9F7, label="register 0x811ecf80")
        e.log(f"   mailbox handler table 0x820101f8: core 2 = "
              f"{e.rd32(0x820101F8 + 8 * 2 + 4):#x} (hal dispatcher), "
              f"hal table 0x81de8ca4[2] = {e.rd32(0x81DE8CA4 + 8):#x}, "
              f"hisr = {e.rd32(0x81DE8CB4 + 8):#x}")

    if "mbox" in wanted:
        e.log("#### mbox_phy.c 0x81525194: outbox interrupt with one message from core 2 queued")
        e.wr32(0x400A8014, 1 << 16)    # FIFO_STS: write position 1, read position 0
        e.wr32(0x400A8000, 2)          # source core
        e.wr32(0x400A8004, 0x11223344)
        e.wr32(0x400A8008, 0x55667788)
        ev = e.call(0x81525194, label="outbox ISR 0x81525194")
        out["mbox_rx"] = writes(ev)
        e.log("#### mbox_phy.c 0x81525024: inbox interrupt (delivery status)")
        e.wr32(0x400A0014, 0)
        ev = e.call(0x81525024, label="inbox ISR 0x81525024")
        out["mbox_tx_irq"] = writes(ev)

    if "irq" in wanted:
        e.log("#### 0x811ecf64: interrupt the GSM DSP (mailbox, target core 2)")
        e.uc.mem_write(0x81C437E9, b"\x01")     # mailbox initialised
        ev = e.call(0x811ECF64, label="interrupt GSM DSP 0x811ecf64")
        out["irq_to_dsp"] = writes(ev)

    if "lte" in wanted:
        e.log("#### 0x8167fe36: start the LTE DSP (for the record)")
        ev = e.call(0x8167FE36, label="LTE DSP start 0x8167fe36")
        out["lte_boot"] = writes(ev)

    if "wtlcp" in wanted:
        e.log("#### 0x8106408c DRV_WTLCP_Is_PowerOn_Ready: what the stock code reads")
        e.wr32(0x402B00D4, 6 << 4)
        e.stop_at = 0x810641BC           # the "powered and awake" exit
        ev = e.call(0x8106408C, label="WTLCP power check 0x8106408c")
        e.stop_at = None
        out["wtlcp_reads"] = sorted({f"{a:#x}" for k, a, v, _ in ev if k == "R"})

    if "radioon" in wanted:
        # Not in the default list: stock's full radio power-on (0x8106469a, called
        # first from the layer-1 init 0x8104b65e), every write in order, so a
        # replay on the phone is not limited to the subset in docs/gsm-dsp.md §14.
        e.log("#### 0x8106469a: radio power-on (HU3G, WTL die, D15E clocks)")
        for base, size in ((0xE0101000, 0x1000), (0xD15E0000, 0x3000),
                           (0x404D0000, 0x1000), (0x40040000, 0x1000),
                           (0x60831000, 0x1000)):
            try:
                e.uc.mem_map(base, size)
            except Exception:
                pass
        e.wr32(0x402B00D4, 6 << 4)       # WTLCP awake, as in "wtlcp"
        e.uc.hook_add(UC_HOOK_MEM_WRITE | UC_HOOK_MEM_READ, e.on_mmio,
                      begin=0xD0000000, end=0xEFFFFFFF)
        ev = e.call(0x8106469A, label="radio power-on 0x8106469a")
        out["radio_on"] = [[k, f"{a:#x}", f"{v:#x}", f"{pc:#x}"] for k, a, v, pc in ev
                           if a >= 0x20000000 and not (0x80000000 <= a < 0xA0000000)]

    if "l1init" in wanted:
        # Not in the default list: stock's layer-1 init 0x8104b65e with every
        # callee run for real (only NAMES stubs), to see what it writes after
        # the radio power-on. Expect it to stop on OS calls; the log says where.
        e.log("#### 0x8104b65e: layer-1 init, all native")
        for base, size in ((0xE0000000, 0x00800000), (0xD15E0000, 0x3000),
                           (0xD15C0000, 0x10000), (0x40600000, 0x10000),
                           (0x404D0000, 0x1000), (0x40040000, 0x1000),
                           (0x60831000, 0x1000),
                           (0x33000000, 0x1000)):
            try:
                e.uc.mem_map(base, size)
            except Exception:
                pass
        e.uc.hook_add(UC_HOOK_MEM_WRITE | UC_HOOK_MEM_READ, e.on_mmio,
                      begin=0xD0000000, end=0xEFFFFFFF)
        e.wr32(0x402B00D4, 6 << 4)
        try:
            e.uc.mem_map(0x40070000, 0x1000)
        except Exception:
            pass
        e.wr32(0x40070248, 0x747)        # RF chip id as the phone answers (docs/gsm-dsp.md §14.3)
        # NV item 0xaa2 ("MULT".."MODE", 0xd08 bytes), read by stock 0x811f8f7a into
        # g_multimode_common_reg_params (0x81fbc938: has_load, size, data at +8).
        nv = Path("dump/backup-20261106-093440/nv.trimmed.bin").read_bytes()
        item = nv[0xAB988:0xAB988 + 0xD08]
        assert item[:4] == b"TLUM" and item[0xD04:] == b"EDOM"
        e.uc.mem_write(0x81FBC938 + 8, item)
        e.wr32(0x81FBC938, 1)
        e.wr32(0x81FBC93C, 0xD08)
        # stock's layer-1 NV loaders (items 0x12e 0x132 0x131 0x514 0x519 0x51d
        # 0x51e 0x521 0xaa2), answered from the phone's NV backup
        e.all_native = True
        for fn in (0x811F86E0, 0x811F8760, 0x811F87E8, 0x811F8C84, 0x811F8D88,
                   0x811F8E0C, 0x811F8E9C, 0x811F8F2A, 0x811F8F7A):
            e.call(fn, label=f"NV loader {fn:#x}")
        # the GPTA frame counter (0xE0020010) ticks: each read advances it, so
        # stock's waits on it end (a frozen counter kept the init in a loop)
        def tick(addr, e=e):
            if addr == 0xE0020010:
                e.wr32(addr, (e.rd32(addr) + 0x40) & 0xFFFFFFFF)
        e.read_hook = tick
        e.automap = True
        e.all_native = True
        # 0x8104b65e's steps one by one (a step that hits stock's OS layer stops
        # alone; the rest still run). Layer-1 mode word 0x81c3d43c := 2 first.
        e.wr32(0x81C3D43C, 2)
        steps = [(0x8106469A,), (0x81077F3C,), (0x8117F286,), (0x810D74E4,),
                 (0x810693B4,), (0x8123B6F2,), (0x8123B7A8,), (0x8123B7A0,),
                 (0x8123B7A4,), (0x8106494A,), (0x816F2D98, 1), (0x81267DC8, 0),
                 (0x81267ECC, 0), (0x81167ACA, 0), (0x81168206, 0), (0x81233E06, 0),
                 (0x810D8A86, 0), (0x810D8D8E,), (0x8112AB7A,), (0x81069378,),
                 (0x81065110,), (0x81063A70,)]
        ev = []
        for fn, *args in steps:
            try:
                got = e.call(fn, *args, label=f"layer-1 init step {fn:#x}")
            except Exception as ex:
                e.log(f"!! step {fn:#x} stopped: {ex} at {e.uc.reg_read(UC_ARM_REG_PC):#x}")
                got = list(e.events)
            e.log(f"   step {fn:#x}: {sum(1 for k, *_ in got if k == 'W')} writes")
            ev += got
        if "gsml1" in wanted:
            # GSM layer-1 init 0x814a678e after the multimode init above; every
            # write kept, DSP RAM and IRAM included (the earlier replays dropped them)
            g = []
            for fn, *args in [(0x80FEFB20, 0), (0x81476420,), (0x8147EF06,), (0x8147D13E,),
                              (0x811ECF7C,), (0x80F79CC6,), (0x810EEB6C,), (0x8147650C,),
                              (0x8147BFA2,), (0x814FA25E,), (0x80EB175A, 0)]:
                try:
                    got = e.call(fn, *args, label=f"GSM l1_init step {fn:#x}")
                except Exception as ex:
                    e.log(f"!! step {fn:#x} stopped: {ex} at {e.uc.reg_read(UC_ARM_REG_PC):#x}")
                    got = list(e.events)
                e.log(f"   GSM step {fn:#x}: {sum(1 for k, *_ in got if k == 'W')} writes")
                g += got
            out["gsml1"] = [[k, f"{a:#x}", f"{v:#x}", f"{pc:#x}"] for k, a, v, pc in g
                            if k == "W" and not (0x80E00000 <= a < 0x83000000)]
        e.all_native = False
        out["l1init"] = [[k, f"{a:#x}", f"{v:#x}", f"{pc:#x}"] for k, a, v, pc in ev
                         if k == "W" and a >= 0x20000000 and not (0x80000000 <= a < 0xA0000000)]

    DP = 0x10C00
    if "plot" in wanted:
        e.log("#### frameinstrutil.c 0x8148b44e: plot one power-measurement frame "
              "(3 carriers) and one idle frame")
        fn_ptr, meas = 0x83E00000, 0x83E00100
        e.wr32(fn_ptr, 0x12345)
        e.uc.mem_write(meas, bytes(0x40))
        for i, (arfcn, gain) in enumerate(((62, 20), (75, 21), (99, 22))):
            e.wr16(meas + 0xC + 2 * i, arfcn)
            e.uc.mem_write(meas + 2 * i, bytes([gain]))
        for i in range(3, 6):
            e.wr16(meas + 0xC + 2 * i, 0x3FF)
        e.uc.mem_write(DP, bytes(0xE00))
        e.call(0x8148B44E, fn_ptr, 3, meas, label="plot measurement frame 0x8148b44e(fn=0x12345, 3 carriers)")
        e.wr16(meas + 0xC, 0x3FF)
        e.call(0x8148B44E, fn_ptr, 1, meas, label="plot idle frame 0x8148b44e")
        for idx in (1, 2):
            raw = bytes(e.uc.mem_read(DP + 36 * idx, 36))
            words = struct.unpack("<18H", raw)
            e.log(f"   FrameInst[{idx}] = " + " ".join(f"{w:04x}" for w in words))
        e.log(f"   FrameInst_in (0x10fa8+2) = {e.rd16(DP + 0x3AA)}, FrameInst_out = {e.rd16(DP + 0x3A8)}")
        out["frameinst_meas"] = bytes(e.uc.mem_read(DP + 36, 36)).hex()
        out["frameinst_idle"] = bytes(e.uc.mem_read(DP + 72, 36)).hex()
        out["frameinst_in"] = e.rd16(DP + 0x3AA)

    if "command" in wanted:
        e.uc.mem_write(DP, bytes(0xE00))
        msg = 0x83E00300
        e.uc.mem_write(msg, struct.pack("<I4H", 4, 0x1111, 2, 0x3333, 0x4444))
        e.wr16(0x81C3BFB4, 0)
        e.wr16(0x81C3BFB6, 0)
        e.call(0x81478EA8, msg, label="stock command queue writer")
        out["command_slot_1"] = bytes(e.uc.mem_read(DP + 0x70C + 12, 12)).hex()
        out["command_in"] = e.rd16(DP + 0x76E)

    if "resp" in wanted:
        e.log("#### sharedmem_proc.c 0x814792e2: read one response the stand-in DSP queued")
        e.uc.mem_write(DP + 0x770 + 12, struct.pack("<I4H", 0x04, 0x1111, 0x0002, 0x3333, 0x4444))
        e.wr16(DP + 0x7D2, 1)      # DSP's write index
        e.wr16(DP + 0x7D0, 0)      # ARM's read index
        dst = 0x83E00200
        e.call(0x814792E2, dst, label="read response 0x814792e2")
        e.log(f"   response = id/word0 {e.rd32(dst):#x}, params "
              + " ".join(f"{e.rd16(dst + 4 + 2 * i):#06x}" for i in range(4))
              + f"; ARM read index now {e.rd16(DP + 0x7D0)}")
        out["resp"] = [e.rd32(dst)] + [e.rd16(dst + 4 + 2 * i) for i in range(4)]
        out["resp_out"] = e.rd16(DP + 0x7D0)

    if e.out_calls:
        e.log("stubbed calls: " + ", ".join(f"{a:#x} x{n}" for a, n in sorted(e.out_calls.items())))
    for a in sys.argv:
        if a.startswith("--json="):
            Path(a[7:]).write_text(json.dumps(out, indent=1) + "\n")


if __name__ == "__main__":
    main()
