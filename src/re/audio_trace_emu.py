#!/usr/bin/env python3
"""Trace the stock audio driver's register writes (read-only, PC only).

Runs the stock KernelImg's own audio code (audio_hal.c, audio_dai_vbc.c,
sprd_codec_state_v0.c, the SC2720 codec and VBC phy layers, dma_hal.c) in
Unicorn and prints every ADI (PMIC) and memory-mapped register access in
order, with the stock code address that made it. RTOS calls are replaced by
small stand-ins: events and the codec timer are modelled, sleeps are printed,
everything else outside the audio code returns 0 and is listed.

  nix develop .#kernel -c python3 src/re/audio_trace_emu.py dump/hello-*/kernel.bin [scenario]

Scenarios: play (default; speaker playback at 44100 Hz), ear, hp, rec,
fm and fmhp (the FM open flags 0xC0000080 to the speaker or headphone),
fmrec (FM recording, flags 0x30000080: the FM input into the AD FIFOs).
docs/42-linux-audio.md is written from this output.
"""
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
RAM_LO, RAM_HI = 0x80E00000, 0x82700000
STACK = 0x826F0000
SENTINEL = 0x826FF000

# Stock code that runs natively: the audio driver itself.
NATIVE = [
    (0x8102F900, 0x8102FA10),   # ADI wrappers (hooked below)
    (0x812A9600, 0x812AA100),   # dma_phy
    (0x812C2B00, 0x812C3800),   # sprd codec (ops, gains)
    (0x812D9FB0, 0x812DA260),   # dma_hal
    (0x81744A00, 0x81745800),   # audio_hal + codec glue
    (0x81781E00, 0x81783400),   # SC2720 analog
    (0x81808C00, 0x8180A400),   # audio_dai_vbc
    (0x81812E00, 0x81815600),   # VBC phy + codec state machine
    (0x8184EF00, 0x8184F400),   # codec digital
    (0x81840D50, 0x81840D74),   # external PA hook
    (0x816CDDA8, 0x816CDDDC),
]

ADI_READ, ADI_WRITE = 0x8102F9B8, 0x8102F9E2
NAMES = {
    0x81523192: "trace", 0x81523068: "printf", 0x812C87F4: "mark",
    0x81519DDA: "irq_off", 0x81519D8A: "irq_restore", 0x8151E24E: "tick",
    0x8151CA76: "sleep", 0x8151AB38: "evt_get", 0x8151AAB8: "evt_set",
    0x8151D49A: "timer_stop", 0x8151D122: "timer_set", 0x8151D34C: "timer_start",
    0x81815010: "codec_task_signal", 0x81745236: "hal_task_signal",
    0x813EF138: "deep_sleep_gate", 0x81523B36: "memset", 0x81519A80: "memcpy",
    0x815208C0: "ASSERT", 0x8151CA56: "in_task", 0x811E44FC: "cache_sync",
    0x80EB5782: "ext_pa_gpio", 0x81244A68: "irq_lock",
    0x81783396: "codec_reg_dump", 0x818137B0: "vbc_reg_dump",
}


class Emu:
    def __init__(self, image_path, quiet_reads=False):
        self.img = Path(image_path).read_bytes()
        self.uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
        uc = self.uc
        uc.mem_map(RAM_LO, RAM_HI - RAM_LO)
        uc.mem_write(FILE_BASE, self.img)
        header = scatter.SCATTER_HEADER - FILE_BASE
        start, end = struct.unpack_from("<II", self.img, header)
        records = list(struct.iter_unpack("<IIII", self.img[start + header:end + header]))
        src, dest, size, _ = records[0]
        ram, _ = scatter.decode(self.img, src - FILE_BASE, size)
        uc.mem_write(dest, ram)
        uc.mem_write(dest + len(ram), bytes(RAM_HI - dest - len(ram)))
        for base, size in ((0x40000000, 0x1000), (0x40020000, 0x2000),
                           (0x402E0000, 0x3000), (0x20100000, 0x4000),
                           (0x0, 0x10000), (0x402B0000, 0x1000),
                           (0x40280000, 0x1000), (0x71300000, 0x3000),
                           (0x20E00000, 0x3000)):
            uc.mem_map(base, size)
        self.adi = {}
        self.events = 0
        self.timer = None
        self.codec_signal = False
        self.hal_signals = []
        self.depth = 0
        self.quiet_reads = quiet_reads
        self.out_calls = {}
        self.fifo_zeros = 0
        self.fifo_pc = 0
        uc.hook_add(UC_HOOK_CODE, self.on_code)
        uc.hook_add(UC_HOOK_MEM_WRITE | UC_HOOK_MEM_READ, self.on_mmio,
                    begin=0x0, end=0x7FFFFFFF)
        uc.hook_add(UC_HOOK_MEM_UNMAPPED, self.on_unmapped)

    # --- helpers
    def r(self, n):
        return self.uc.reg_read((UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3)[n])

    def rd32(self, a):
        return struct.unpack("<I", self.uc.mem_read(a, 4))[0]

    def wr32(self, a, v):
        self.uc.mem_write(a, struct.pack("<I", v & 0xFFFFFFFF))

    def cstr(self, a, limit=200):
        out = bytearray()
        while len(out) < limit:
            b = self.uc.mem_read(a + len(out), 1)[0]
            if not b:
                break
            out.append(b)
        return out.decode("latin1")

    def log(self, text):
        if self.fifo_zeros:
            n, self.fifo_zeros = self.fifo_zeros, 0
            print(f"  {self.fifo_pc:08x}  W  0x40021000/0x40021004 = 0  ({n} words: FIFO fill)")
        print(text)

    def lr(self):
        return self.uc.reg_read(UC_ARM_REG_LR) & ~1

    def ret(self, value=0):
        self.uc.reg_write(UC_ARM_REG_R0, value & 0xFFFFFFFF)
        self.uc.reg_write(UC_ARM_REG_PC, self.uc.reg_read(UC_ARM_REG_LR) | 1)

    # --- hooks
    def on_unmapped(self, uc, access, address, size, value, _):
        pc = uc.reg_read(UC_ARM_REG_PC)
        self.log(f"!! unmapped {'write' if access == UC_MEM_WRITE else 'read'} "
                 f"{address:#x} at {pc:#x}")
        return False

    def on_mmio(self, uc, access, address, size, value, _):
        pc = uc.reg_read(UC_ARM_REG_PC)
        if access == UC_MEM_WRITE and address in (0x40021000, 0x40021004) and not value:
            self.fifo_zeros += 1
            self.fifo_pc = pc
        elif access == UC_MEM_WRITE:
            self.log(f"  {pc:08x}  W  {address:#010x} = {value & 0xFFFFFFFF:#x}")
        elif 0x20101000 <= address < 0x20102000 and not address & 0x3F:
            # DMA channel pause register: a requested pause is granted at once
            cur = int.from_bytes(uc.mem_read(address, 4), "little")
            if cur & 1:
                uc.mem_write(address, (cur | 4).to_bytes(4, "little"))
        elif not self.quiet_reads:
            cur = int.from_bytes(uc.mem_read(address, size), "little")
            self.log(f"  {pc:08x}  R  {address:#010x} -> {cur:#x}")

    def native(self, pc):
        return any(lo <= pc < hi for lo, hi in NATIVE)

    def on_code(self, uc, address, size, _):
        if address == SENTINEL:
            uc.emu_stop()
            return
        if address == ADI_READ:
            reg = self.r(0)
            val = self.adi.get(reg, 0)
            if not self.quiet_reads:
                self.log(f"  {self.lr():08x}  ADI R {reg:#010x} -> {val:#x}")
            return self.ret(val)
        if address == ADI_WRITE:
            reg, val = self.r(0), self.r(1)
            old = self.adi.get(reg, 0)
            diff = old ^ val
            self.log(f"  {self.lr():08x}  ADI W {reg:#010x} = {val:#06x}"
                     f"   (set {val & diff:#x}, clear {old & diff:#x})")
            self.adi[reg] = val & 0xFFFF
            return self.ret(0)
        if self.native(address) and address not in NAMES:
            return
        name = NAMES.get(address)
        if name == "printf":
            fmt = self.cstr(self.r(0))
            args = [self.r(1), self.r(2), self.r(3)]
            self.log(f"  {self.lr():08x}  printf {fmt!r} {[hex(a) for a in args]}")
            return self.ret(0)
        if name == "trace":
            return self.ret(0)
        if name == "sleep":
            self.log(f"  {self.lr():08x}  sleep {self.r(0)} ms")
            return self.ret(0)
        if name == "evt_set":
            flags, option = self.r(1), self.r(2)
            if option == 0:
                self.events |= flags
            else:
                self.events &= flags
            return self.ret(0)
        if name == "evt_get":
            want, actual = self.r(1), self.r(3)
            got = self.events & want
            if actual:
                self.wr32(actual, got)
            return self.ret(0 if got else 7)
        if name == "timer_set":
            self.timer = (self.r(1), self.r(2))
            return self.ret(0)
        if name == "timer_start":
            self.log(f"  {self.lr():08x}  codec timer {self.timer[1]} ms")
            return self.ret(0)
        if name == "timer_stop":
            return self.ret(0)
        if name == "codec_task_signal":
            self.codec_signal = True
            return self.ret(0)
        if name == "hal_task_signal":
            self.log(f"  {self.lr():08x}  codec -> audio_hal signal {self.r(0)}")
            self.hal_signals.append(self.r(0))
            return self.ret(0)
        if name == "deep_sleep_gate":
            return self.ret(0)
        if name == "ext_pa_gpio":
            # gpio_prod.c id 0x1f (table entry 0x8194c570) is callback-only:
            # 0x80eafd00 -> sprd PA function 0x812c3450(0, on)
            self.log(f"  {self.lr():08x}  amplifier hook 0x80eb5782({self.r(0)})"
                     " -> 0x80eafd00 -> 0x812c3450(0, on)")
            uc.reg_write(UC_ARM_REG_R1, self.r(0))
            uc.reg_write(UC_ARM_REG_R0, 0)
            uc.reg_write(UC_ARM_REG_PC, 0x812C3450 | 1)
            return
        if name in ("memset", "memcpy"):
            dst, a1, n = self.r(0), self.r(1), self.r(2)
            if name == "memset":
                n = a1
                if RAM_LO <= dst < RAM_HI or dst < 0x10000:
                    uc.mem_write(dst, bytes(n))
            else:
                uc.mem_write(dst, bytes(uc.mem_read(a1, n)))
            return self.ret(dst)
        if name == "ASSERT":
            self.log(f"!! stock assert {self.cstr(self.r(0))!r} {self.cstr(self.r(1))!r} "
                     f"line {self.r(2)} (from {self.lr():#x})")
            uc.emu_stop()
            return
        if name:
            return self.ret(0)
        self.out_calls[address] = self.out_calls.get(address, 0) + 1
        if self.out_calls[address] > 64:
            self.log(f"!! {address:#x} called too often, stopping")
            uc.emu_stop()
            return
        self.log(f"  {self.lr():08x}  (stub) call {address:#x}"
                 f"({self.r(0):#x}, {self.r(1):#x}, {self.r(2):#x})")
        return self.ret(0)

    def call(self, fn, *args, label=None):
        uc = self.uc
        self.log(f"-- {label or hex(fn)}({', '.join(hex(a) for a in args)})")
        for i, a in enumerate(args):
            uc.reg_write((UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3)[i],
                         a & 0xFFFFFFFF)
        uc.reg_write(UC_ARM_REG_SP, STACK)
        uc.reg_write(UC_ARM_REG_LR, SENTINEL | 1)
        uc.reg_write(UC_ARM_REG_CPSR, 0x30 | 0x13)
        uc.emu_start(fn | 1, SENTINEL, count=2_000_000)
        return uc.reg_read(UC_ARM_REG_R0)

    # --- the stock tasks, as the stock loops run them
    STATE_TABLE = 0x819AA700
    CODEC_PENDING = 0x8200FA30
    CODEC_STATE = 0x8200FA78

    def codec_task(self):
        """SPRD_CODEC_TASK body (0x81814f0c) for one signal."""
        rounds = 0
        while self.codec_signal or self.timer_due:
            if self.timer_due:
                self.timer_due = False
                self.call(0x81815104, label="codec timer expiry 0x81815104")
            self.codec_signal = False
            if self.events & 3:
                continue
            self.call(0x818150C6, label="sm: 0x818150c6")
            self.call(0x8181506A, 1)
            while True:
                self.call(0x81813C7E, label="sm: merge requests 0x81813c7e")
                state = self.rd32(self.CODEC_STATE)
                fn = self.rd32(self.STATE_TABLE + 4 * state)
                self.timer = None
                again = self.call(fn & ~1, self.CODEC_PENDING, label=f"sm: state {state} fn {fn & ~1:#x}")
                if not again:
                    break
                rounds += 1
                if rounds > 200:
                    raise RuntimeError("codec state machine does not settle")
            self.call(0x8181506A, 0)
            if self.events & 2:      # waiting for its timer
                self.timer_due = True
            self.hal_task()

    timer_due = False

    def hal_task(self):
        """AUDIO_HAL_TASK: forwards codec signals to the DAI (op +60)."""
        while self.hal_signals:
            sig = self.hal_signals.pop(0)
            self.call(0x81809FEA, sig, label=f"AUDIO_HAL_TASK 0x81744b04: dai op+0x38 0x81809fea({sig})")


def main():
    image = sys.argv[1]
    scenario = sys.argv[2] if len(sys.argv) > 2 else "play"
    e = Emu(image, quiet_reads="-r" not in sys.argv)
    e.wr32(0x8200FABC, 0x1234)     # codec event group exists
    e.wr32(0x8200FACC, 0x41554449)  # codec task initialised
    e.wr32(0x8200FAC0, 0x5678)     # codec timer exists
    rate = next((int(a) for a in sys.argv[3:] if a.isdigit()), 44100)
    if scenario in ("play", "ear", "hp", "fm", "fmhp"):
        # FM: ARMVB_FM_Play (UserImg 0x8868270e) opens the device with
        # 0xC0000080 instead of the PCM's 0xC0001000 (docs/58)
        flags = 0xC0000080 if scenario.startswith("fm") else 0xC0001000
        e.log("#### audio_hal open (0x81744f38): dai init, dai open, codec init, codec open")
        e.wr32(0x81E50214, rate)
        e.call(0x81809AB4, 0, label="dai init 0x81809ab4")
        e.call(0x81809B18, flags, rate, label="dai open 0x81809b18")
        e.call(0x812C2C66, 0, label="codec init 0x812c2c66")
        e.wr32(0x81E5016C, 0x8196B79C)
        e.wr32(0x81E50168, 0x8196B724)
        e.call(0x812C2CBC, flags, rate, label="codec open 0x812c2cbc")
        e.codec_task()
        route = {"play": 1, "ear": 2, "hp": 4, "fm": 1, "fmhp": 4}[scenario]
        e.log(f"#### codec ioctl 3 (output on): route {route}")
        arg = 0x81E60000
        e.wr32(arg, (route << 24) | (1 << 8) | (8 << 4))
        e.call(0x812C303E, 3, arg, label="codec ioctl(3) 0x812c303e")
        e.codec_task()
        e.log("#### dai: PCM buffers (op+0x20), write position (op+0x24) -> auto trigger")
        e.call(0x81809E4C, 0x81F00000, 0x81F10000, 0x4000, label="dai set buffers 0x81809e4c")
        e.call(0x81809E78, 0x3800, label="dai write position 0x81809e78")
        e.codec_task()
        e.hal_task()
        if "close" in sys.argv:
            e.log("#### close: codec ioctl 3 off, codec close, dai close")
            e.wr32(arg, (route << 24) | (8 << 4))
            e.call(0x812C303E, 3, arg, label="codec ioctl(3) 0x812c303e")
            e.codec_task()
            e.call(0x812C2D2E, flags, label="codec close 0x812c2d2e")
            e.codec_task()
            for _ in range(4):      # the DAC-mute wait ends by interrupt 20 or its 600 ms timer
                e.timer_due = True
                e.codec_task()
            e.call(0x81809BCC, flags, label="dai close 0x81809bcc")
            e.codec_task()
    if scenario in ("rec", "fmrec"):
        # fmrec: ARMVB_FMAd_Play (UserImg 0x88682f10) records the FM input
        # with AUDDEV_Open(0x30000080, rate) instead of the mic's 0x30001000
        flags = 0x30000080 if scenario == "fmrec" else 0x30001000
        e.log("#### record: dai init, dai open, codec init, codec open")
        e.wr32(0x81E50214, rate)
        e.call(0x81809AB4, 0, label="dai init 0x81809ab4")
        e.call(0x81809B18, flags, rate, label="dai open 0x81809b18")
        e.call(0x812C2C66, 0, label="codec init 0x812c2c66")
        e.wr32(0x81E5016C, 0x8196B79C)
        e.wr32(0x81E50168, 0x8196B724)
        e.call(0x812C2CBC, flags, rate, label="codec open 0x812c2cbc")
        e.codec_task()
        e.log("#### codec ioctl 4 (input on): main microphone")
        arg = 0x81E60000
        e.wr32(arg, (8 << 24) | (1 << 8) | (8 << 4))
        e.call(0x812C303E, 4, arg, label="codec ioctl(4) 0x812c303e")
        e.codec_task()
        e.log("#### dai: capture buffers (op+0x28?), start")
        e.call(0x81809F6C, label="dai capture start 0x81809f6c")
        e.codec_task()
        # The capture ring (dai op that stores it, read by 0x81808eb2): left
        # buffer +0, right +4, size +8, positions +0xc/+0x10, count +0x14,
        # largest transaction +0x18. Then one AD transaction per channel as
        # the DMA-done handlers 0x8180935a / 0x81809384 start them
        # (0x81808fb2(1, side, 0) -> 0x81808f14 -> 0x818136dc).
        e.log("#### capture DMA: one transaction per AD channel (0x81808fb2(1, side, 0))")
        ring = 0x81E5057C
        for i, v in enumerate((0x81F20000, 0x81F30000, 0x3200, 0, 0, 0, 0x1400)):
            e.wr32(ring + 4 * i, v)
        e.log(f"  0x81E50550 after open = {e.rd32(0x81E50550):#x} (bits 2, 3: AD left, right)")
        e.wr32(0x81E50550, e.rd32(0x81E50550) | 0x80 | 0x4 | 0x8)
        e.call(0x81808FB2, 1, 1, 0, label="AD left 0x81808fb2(1, 1, 0)")
        e.call(0x81808FB2, 1, 2, 0, label="AD right 0x81808fb2(1, 2, 0)")
        e.log(f"  0x81E50550 = {e.rd32(0x81E50550):#x}")
        if "close" in sys.argv:
            e.log("#### close: codec ioctl 4 off, codec close, dai close")
            e.wr32(arg, (8 << 24) | (8 << 4))
            e.call(0x812C303E, 4, arg, label="codec ioctl(4) 0x812c303e")
            e.codec_task()
            e.call(0x812C2D2E, flags, label="codec close 0x812c2d2e")
            e.codec_task()
            for _ in range(4):
                e.timer_due = True
                e.codec_task()
            e.call(0x81809BCC, flags, label="dai close 0x81809bcc")
            e.codec_task()
    if e.out_calls:
        e.log("stubbed calls outside the audio code: " +
              ", ".join(f"{a:#x} x{n}" for a, n in sorted(e.out_calls.items())))


if __name__ == "__main__":
    main()
