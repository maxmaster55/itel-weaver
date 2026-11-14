#!/usr/bin/env python3
"""Record what the stock FDL2 writes to the NAND controller (PC only).

FDL2 (work/loaders/fdl2.bin, the loader that wrote and read back every
UserImg so far) carries the whole NAND stack: the SPI-NAND controller driver
(0x21A00000), the chip table, the bad-block layer and the FTL. This runs its
own code in Unicorn with a fake register file and prints, op by op, every
controller register access it makes:

  init     HAL init 0x8010C832: chip reset, read id, table look-up, set-up
  id       read id 0x80100C60
  getf/setf  get/set feature 0x80100D3C / 0x80100DF0
  status   status 0x80100BBC
  read     page read with ECC 0x80101918 -> 0x80101310 (main + spare + status)
  raw      the same without ECC (a9 = 0)
  write    HAL page write 0x8010CD08 (what the FTL calls; builds the spare)
  erase    block erase 0x80100FE0

  python3 src/re/nand_ota_emu.py work/loaders/fdl2.bin [--id C8C1] [--json OUT]

--id gives the two bytes the controller returns for READ ID (register 0x19C
low byte first). `--json` writes the sequences for src/re/nand_ota_check.py,
which compares them with the Linux driver (ums9117-nand-seq.h).
Nothing here touches a phone.
"""
import argparse
import json
import struct
import sys

from unicorn import (Uc, UC_ARCH_ARM, UC_MODE_THUMB, UC_HOOK_MEM_READ,
                     UC_HOOK_MEM_WRITE, UC_HOOK_CODE, UC_HOOK_MEM_UNMAPPED)
from unicorn.arm_const import (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2,
                               UC_ARM_REG_R3, UC_ARM_REG_SP, UC_ARM_REG_LR,
                               UC_ARM_REG_PC)

PAYLOAD = 0x80100200          # FDL2 payload load address (after the DHTB header)
RAM_LO, RAM_SIZE = 0x80000000, 0x00400000
STACK = 0x803F0000
SENTINEL = 0x803FFF00
NANDC = 0x21A00000
MMIO = [(0x21A00000, 0x1000), (0x21500000, 0x1000), (0x20E00000, 0x3000),
        (0x402A0000, 0x1000), (0x402E0000, 0x1000), (0x40230000, 0x1000)]

F_INIT = 0x8010C832
F_READID = 0x80100C60
F_GETF = 0x80100D3C
F_SETF = 0x80100DF0
F_STATUS = 0x80100BBC
F_READ = 0x80101918
F_HALWRITE = 0x8010CD08
F_ERASE = 0x80100FE0
F_CACHE = 0x80104B94          # cache clean/invalidate: no-op here
CTL_PTR = 0x801A1780          # HAL context: [0] controller, [1] chip record

# buffers the "caller" owns (any free RAM works; the driver's will differ)
MAIN = 0x80300000
SPARE = 0x80310000
ST = 0x80318000


class Emu:
    def __init__(self, image, idbytes):
        self.uc = uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
        uc.mem_map(RAM_LO, RAM_SIZE)
        data = open(image, "rb").read()
        if data[:4] == b"DHTB":
            data = data[0x200:]
        uc.mem_write(PAYLOAD, data)
        for base, size in MMIO:
            uc.mem_map(base, size)
        self.regs = {}
        self.log = []
        self.tick = 0
        self.id = idbytes
        self.status = 0           # chip status byte returned at 0x19C for get-feature C0
        self.dma = []             # (main, spare) snapshots at each START
        uc.hook_add(UC_HOOK_MEM_READ, self.on_read, begin=0x20000000, end=0x4FFFFFFF)
        uc.hook_add(UC_HOOK_MEM_WRITE, self.on_write, begin=0x20000000, end=0x4FFFFFFF)
        uc.hook_add(UC_HOOK_CODE, self.on_cache, begin=F_CACHE, end=F_CACHE + 1)
        uc.hook_add(UC_HOOK_MEM_UNMAPPED, self.on_unmapped)

    def on_unmapped(self, uc, access, addr, size, value, _):
        pc = uc.reg_read(UC_ARM_REG_PC)
        raise SystemExit(f"unmapped access {addr:#x} at pc {pc:#x}")

    def on_cache(self, uc, addr, size, _):
        lr = uc.reg_read(UC_ARM_REG_LR)
        uc.reg_write(UC_ARM_REG_PC, lr)

    def on_read(self, uc, access, addr, size, value, _):
        if addr == 0x40230000:
            self.tick += 1
            val = self.tick // 3          # sub_801004A0 reads until stable
        elif addr == NANDC + 0x10:
            val = self.regs.get(addr, 0) | 0x01000000     # op done, no error
        elif addr in (NANDC + 0x19C, NANDC + 0x19D):
            val = self.id_reg()
            if addr == NANDC + 0x19D:
                val >>= 8
        else:
            val = self.regs.get(addr & ~3, 0) >> (8 * (addr & 3))
        val &= (1 << (8 * size)) - 1
        uc.mem_write(addr, val.to_bytes(size, "little"))
        if addr >= NANDC and addr < NANDC + 0x1000:
            self.log.append(["r", addr - NANDC, size, val])

    def id_reg(self):
        # the last micro-program decides what 0x19C holds: read id or status
        ucode = self.ucode()
        if ucode and ucode[0] == 0x9F:
            return self.id[0] | self.id[1] << 8
        return self.status

    def ucode(self):
        out = []
        for i in range(32):
            w = self.regs.get(NANDC + 0x220 + 4 * (i // 2), 0)
            e = (w >> 16) if i & 1 else (w & 0xFFFF)
            out.append(e)
            if e == 0xF000:
                break
        return out

    def on_write(self, uc, access, addr, size, value, _):
        value &= (1 << (8 * size)) - 1
        a = addr & ~3
        old = self.regs.get(a, 0)
        sh = 8 * (addr & 3)
        mask = ((1 << (8 * size)) - 1) << sh
        self.regs[a] = (old & ~mask) | (value << sh)
        if NANDC <= addr < NANDC + 0x1000:
            self.log.append(["w", addr - NANDC, size, value])
            if addr == NANDC and value & 1:
                self.started()
        else:
            self.log.append(["w", addr, size, value])

    def started(self):
        r = self.regs
        main = r.get(NANDC + 0x204, 0)
        spare = r.get(NANDC + 0x20C, 0)
        snap = {"ucode": self.ucode()}
        if r.get(NANDC + 0x208, 0) == 0 and RAM_LO <= spare < RAM_LO + RAM_SIZE:
            snap["spare_out"] = self.uc.mem_read(spare, 64).hex()
        if r.get(NANDC + 0x200, 0) == 0 and RAM_LO <= main < RAM_LO + RAM_SIZE:
            snap["main_out"] = self.uc.mem_read(main, 16).hex()
        self.dma.append(snap)

    def call(self, fn, *args):
        uc = self.uc
        regs = [UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3]
        sp = STACK
        extra = list(args[4:])
        if extra:
            sp -= 4 * len(extra)
            sp &= ~7
            for i, v in enumerate(extra):
                uc.mem_write(sp + 4 * i, struct.pack("<I", v & 0xFFFFFFFF))
        for r, v in zip(regs, args[:4]):
            uc.reg_write(r, v & 0xFFFFFFFF)
        uc.reg_write(UC_ARM_REG_SP, sp)
        uc.reg_write(UC_ARM_REG_LR, SENTINEL | 1)
        self.log = []
        self.dma = []
        # FDL2 mixes ARM and Thumb functions: an ARM one starts with push (e92d....)
        arm = self.u32(fn) >> 16 == 0xE92D
        uc.emu_start(fn if arm else fn | 1, SENTINEL, count=5_000_000)
        return uc.reg_read(UC_ARM_REG_R0)

    def u32(self, a):
        return struct.unpack("<I", self.uc.mem_read(a, 4))[0]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("fdl2")
    ap.add_argument("--id", default="C8C1", help="0x19C byte then 0x19D byte, hex")
    ap.add_argument("--block", type=lambda s: int(s, 0), default=0x160)
    ap.add_argument("--page", type=lambda s: int(s, 0), default=5)
    ap.add_argument("--json")
    a = ap.parse_args()
    idb = bytes.fromhex(a.id)
    e = Emu(a.fdl2, idb)
    out = {"id": a.id}

    scratch = 0x80320000
    rc = e.call(F_INIT, scratch)
    out["init"] = {"ret": rc, "log": e.log}
    if rc != 0xFFFFFFFF:
        raise SystemExit(f"HAL init failed ({rc:#x}): id {a.id} not in the chip table?")
    ctl = e.u32(CTL_PTR)
    rec = e.u32(CTL_PTR + 4)
    raw = bytes(e.uc.mem_read(ctl, 104))
    out["ctl"] = raw.hex()
    out["record"] = bytes(e.uc.mem_read(rec, 56)).hex()
    out["hal"] = [e.u32(CTL_PTR + 4 * i) for i in range(10)]
    out["dev_info"] = [e.u32(scratch + 4 * i) for i in range(8)]

    rc = e.call(F_READID, ctl, scratch)
    out["id_op"] = {"ret": rc, "log": e.log}
    e.status = 0x09
    rc = e.call(F_GETF, ctl, 0xB0, scratch)
    out["getf_b0"] = {"ret": rc, "log": e.log, "val": e.u32(scratch)}
    rc = e.call(F_SETF, ctl, 0xB0, 9)
    out["setf_b0_9"] = {"ret": rc, "log": e.log}
    e.status = 0
    rc = e.call(F_STATUS, ctl)
    out["status"] = {"ret": rc, "log": e.log}

    spp = raw[16]
    for name, ecc in (("read", 1), ("raw", 0)):
        rc = e.call(F_READ, ctl, a.block, a.page, 0, spp, MAIN, SPARE, ST, ecc)
        out[name] = {"ret": rc, "log": e.log, "dma": e.dma}

    # HAL write as the FTL calls it for a type-1 (UserImg) partition: main data
    # only, no user spare bytes, a7 = 1 (ECC, spare built by the HAL)
    e.uc.mem_write(MAIN, bytes(range(256)) * (2048 // 256))
    # a6 is a 64-bit argument (main, user spare) in two plain stack slots
    rc = e.call(F_HALWRITE, 0, a.block, a.page, 0, spp, MAIN, 0, 1)
    out["write"] = {"ret": rc, "log": e.log, "dma": e.dma}

    e.status = 0
    rc = e.call(F_ERASE, ctl, a.block)
    out["erase"] = {"ret": rc, "log": e.log, "dma": e.dma}

    for k in ("id_op", "getf_b0", "setf_b0_9", "status", "read", "raw", "write", "erase"):
        print(f"== {k} (ret {out[k]['ret']:#x})")
        for ent in out[k]["log"]:
            if ent[0] == "w":
                print(f"   w {ent[1]:#05x} = {ent[3]:#010x}")
        for d in out[k].get("dma", []):
            print("   ucode", " ".join(f"{x:04x}" for x in d["ucode"]))
            if "spare_out" in d:
                print("   spare buffer at start:", d["spare_out"])
    print("controller struct:", out["ctl"])
    print("record:", out["record"])
    if a.json:
        json.dump(out, open(a.json, "w"), indent=1)


if __name__ == "__main__":
    main()
