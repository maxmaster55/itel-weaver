#!/usr/bin/env python3
"""Stock's radio power-on (0x8106469a, docs/gsm-dsp.md §14.4) replayed on the phone's
Linux through gsmdspd, then the GSM DSP loaded and started, in one boot.

  scripts/phone-radio-on.py            power-on only, prints every step
  scripts/phone-radio-on.py --start    then load + start the DSP and watch
  scripts/phone-radio-on.py --l1 --start   also stock's layer-1 init writes first

Order and read-modify-write steps follow stock exactly; the WTL die block
(0xE0101000) and D15E clocks are touched only where stock touches them, after
the PMU / 0x60830044 steps that power them. A read of 0xE010102C BEFORE those
steps froze the phone (docs/gsm-dsp.md hazard), so do not reorder this list.
"""
import importlib.util
import sys
import time
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "phone_dsp", Path(__file__).with_name("phone-dsp.py"))
pd = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pd)

PMU, AON = 0x402B0000, 0x402E0000
SET, CLR = 0x1000, 0x2000
DIE, CLK = 0xE0101000, 0xD15E0000
MISC = 0x60830000


class Phone:
    def __init__(self):
        self.d = pd.Dsp()

    def rd(self, a):
        ok, out = self.d.cmd(f"prd32 {a:x}", timeout=10)
        if not ok:
            raise SystemExit(f"read {a:#x} failed: {out}")
        return int(out[-1].split(":")[1], 16)

    def wr(self, a, v, why=""):
        print(f"  W {a:#010x} = {v:#010x}  {why}")
        ok, out = self.d.cmd(f"pwr32 {a:x} {v:x}", timeout=10)
        if not ok:
            raise SystemExit(f"write {a:#x} failed: {out}")

    def orr(self, a, bits, why=""):
        self.wr(a, self.rd(a) | bits, why)

    def bic(self, a, bits, why=""):
        self.wr(a, self.rd(a) & ~bits & 0xFFFFFFFF, why)


def radio_on(p):
    p.bic(PMU + 0xCC, 0x20000, "PMU 0xCC bit 17")
    p.wr(PMU + CLR + 0xCC, 0x20000, "PMU clr 0xCC")
    p.wr(AON + CLR + 0x144, 0x10, "AON clr 0x144 bit 4")
    p.wr(AON + CLR + 0x144, 0x1, "AON clr 0x144 bit 0")
    p.wr(AON + SET + 0x144, 0x2, "AON set 0x144 bit 1")
    p.wr(AON + SET + 0xB0, 0x1, "AON set 0xB0 bit 0 (0x810644f8)")
    p.wr(PMU + CLR + 0x44, 0x2000000, "PMU clr 0x44 bit 25")
    p.wr(PMU + CLR + 0x44, 0x1000000, "PMU clr 0x44 bit 24")
    p.orr(MISC + 0x44, 0x40, "WTL die power request")
    p.wr(AON + 0x244, 0x10100, "AON 0x244")
    # DRV_WTLCP_Is_PowerOn_Ready (0x8106408c) polls these; log them and give
    # the power domain time instead of copying the exact test.
    time.sleep(0.05)
    print(f"  WTLCP: PMU 0xC4 = {p.rd(PMU + 0xC4):#x}, 0xD4 = {p.rd(PMU + 0xD4):#x}")
    p.bic(PMU + 0x210, 1, "PMU 0x210 bit 0 off")
    time.sleep(0.001)
    p.orr(MISC + 0x44, 0x40, "0x81063e70")
    p.orr(DIE + 0x2C, 0x2000000, "die 0x2C bit 25")
    p.bic(DIE + 0x2C, 0x1000000, "die 0x2C bit 24")
    p.orr(PMU + 0x210, 1, "PMU 0x210 bit 0 on")
    p.orr(MISC + 0x44, 0x80, "0x81063e20")
    p.bic(DIE + 0x0C, 0x1000000, "die 0x0C bit 24")
    p.wr(DIE + 0x14, 0xCC, "die 0x14")
    p.wr(CLK + 0x68, 0xDD00DD, "D15E 0x68")
    p.wr(MISC + CLR + 0x44, 0x80, "clr 0x60830044 bit 7")
    p.wr(CLK + SET + 0x28, 0x380, "D15E set 0x28")
    p.wr(CLK + CLR + 0x00, 0x380, "D15E clr 0x00")
    p.wr(MISC + CLR + 0x44, 0x80, "clr 0x60830044 bit 7")
    p.wr(CLK + CLR + 0x00, 0x300000, "D15E clr 0x00")
    p.bic(PMU + 0x3C, 0x2000000, "PMU 0x3C bit 25")
    p.orr(0x404D0008, 0x80, "0x404D0008 bit 7")


def l1_all(p):
    """Every 32-bit I/O write of the layer-1 init steps after the radio power-on
    (src/re/data/stock-l1init-all-writes.json), in stock order."""
    import json
    w = json.load(open(Path(__file__).parent.parent /
                       "src/re/data/stock-l1init-all-writes.json"))["writes"]
    last = None
    for n, (a, v, pc, step) in enumerate(w):
        if step != last:
            print(f"  step {step} (write {n})", flush=True)
            last = step
        ok, out = p.d.cmd(f"pwr32 {int(a, 16):x} {int(v, 16):x}", timeout=10)
        if not ok:
            raise SystemExit(f"write {a} failed: {out}")
    print(f"layer-1 init (all steps): {len(w)} writes")


def l1_init(p):
    """Stock layer-1 init writes after the radio power-on, up to the frame-timer
    wait (src/re/data/stock-l1init-writes.json, recorded in Unicorn with the phone's NV).
    Timer blocks, sequence tables, GPTA start, modem interrupt controller."""
    import json
    w = json.load(open(Path(__file__).parent.parent / "src/re/data/stock-l1init-writes.json"))["writes"]
    for a, v, pc in w:
        a, v = int(a, 16), int(v, 16)
        if 0xE0020000 <= a < 0xE0021000 or not (0xE0014000 <= a < 0xE0019000):
            print(f"  W {a:#010x} = {v:#010x}  (stock {pc})")
        ok, out = p.d.cmd(f"pwr32 {a:x} {v:x}", timeout=10)
        if not ok:
            raise SystemExit(f"write {a:#x} failed: {out}")
    print(f"layer-1 init: {len(w)} writes")


def main(argv):
    p = Phone()
    radio_on(p)
    print("radio power-on done")
    if "--l1" in argv:
        l1_init(p)
    if "--l1all" in argv:
        l1_all(p)
    if "--start" in argv:
        for c in ("stop", "load /sdcard/.weaveros/gsmdsp-3m.bin", "start 200",
                  "watch ram 20050 8 100 10", "state", "rd32 ram 119de0 1",
                  "rd32 ram b8004 4"):
            ok, out = p.d.cmd(c, timeout=60)
            print(f"> {c}")
            for line in out:
                print("  " + line)


if __name__ == "__main__":
    main(sys.argv[1:])
