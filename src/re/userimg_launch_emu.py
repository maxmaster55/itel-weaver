#!/usr/bin/env python3
"""Offline check of the WeaverOS-only launcher (os/userimg/src/launch.c).

    python3 src/re/userimg_launch_emu.py LAUNCHER_BIN RAM_IMAGE [ENTRY_MAIN_HEX]

LAUNCHER_BIN is the raw blob (launcher.bin, loaded at 0x88cdb000) and
RAM_IMAGE the standalone RAM WeaverOS (weaveros-ram.bin). Unicorn runs the
mmi_update hook in a fake T_P_APP with the stock pool and allocator stubbed,
MMU off (so every address is identity mapped, as the launcher requires), and
checks:
  1. the hook reaches the RAM build's ARM entry 0x81000200 in SVC mode with
     IRQ/FIQ masked, MMU and caches off, and the image byte-exact at
     0x81000000;
  2. a second call (mark already set) goes straight to the stock update;
  3. a pool that is too small sends the call to the stock update, allocates
     nothing and leaves the mark unset (so a later pass can try again).
  4. (with ENTRY_MAIN_HEX, entry_main's link address from os/phone's
     weaveros.elf) the RAM build's own start code relocates itself to the
     new address and calls entry_main(image, size, bss) with sp at the
     load address.
What it cannot check: the real stock MMU layout (whether the pool is
identity mapped is decided on the phone by ATS1CPR), the caches, the modem.
"""
import struct
import sys

from unicorn import Uc, UcError, UC_ARCH_ARM, UC_MODE_THUMB, UC_HOOK_CODE
from unicorn.arm_const import (UC_ARM_REG_PC, UC_ARM_REG_LR, UC_ARM_REG_SP, UC_ARM_REG_R0,
                               UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3, UC_ARM_REG_CPSR)

BLOB = 0x88cdb000
STOCK_UPDATE = 0x882ce7fa
SCI_ALLOC = 0x8151e878
SCI_GET_TICK = 0x8151e24e   # ms since boot; keyed launchers (-DWOS_STOCK_KEY) read it
TICK_MS = 9000             # past the 8 s dual-boot window
CUR_THREAD = 0x81c21f78
POOL = 0x81c903d4
THREAD = 0x82100000
HEAP = 0x82200000
ENTRY = 0x81000200
LOAD = 0x81000000
RET = 0x80001000
MARK = 0x574f5346


def run(blob, img, avail, preset_mark=0, main_link=0):
    uc = Uc(UC_ARCH_ARM, UC_MODE_THUMB)
    uc.mem_map(0x80000000, 0x4000000)
    uc.mem_map(0x88000000, 0x1200000)
    uc.mem_write(BLOB, blob)
    for a in (STOCK_UPDATE, SCI_ALLOC, SCI_GET_TICK):          # bx lr stubs (hooked anyway)
        uc.mem_write(a, b"\x70\x47")
    uc.mem_write(RET, b"\xfe\xe7")
    uc.mem_write(THREAD - 8, struct.pack("<II", 0x20021201, 21))
    uc.mem_write(THREAD + 25 * 4, struct.pack("<I", preset_mark))
    uc.mem_write(CUR_THREAD, struct.pack("<I", THREAD))
    uc.mem_write(POOL, struct.pack("<III", 0x42595445, 0, avail))
    st = {"heap": HEAP, "allocs": [], "stock": 0, "end": None, "main_link": main_link}

    def hook(uc, addr, size, _):
        if addr == SCI_ALLOC:
            n = uc.reg_read(UC_ARM_REG_R0)
            p = st["heap"]
            st["heap"] = (p + n + 0xfff) & ~0xfff
            st["allocs"].append((p, n))
            uc.reg_write(UC_ARM_REG_R0, p)
        elif addr == SCI_GET_TICK:
            uc.reg_write(UC_ARM_REG_R0, TICK_MS)
        elif addr == STOCK_UPDATE:
            st["stock"] += 1
            uc.reg_write(UC_ARM_REG_R0, 0)
        elif addr == ENTRY and st["end"] is None:
            st["end"] = "entry"
            uc.emu_stop()
        elif addr == RET:
            st["end"] = "returned"
            uc.emu_stop()
    uc.hook_add(UC_HOOK_CODE, hook)
    uc.reg_write(UC_ARM_REG_CPSR, 0x13 | 0x20)   # SVC, Thumb, IRQs on
    sctlr = uc.cpr_read(15, 0, 1, 0, 0, 1, False)
    uc.cpr_write(15, 0, 1, 0, 0, 1, False, sctlr | 0x1804)  # caches + BP on, MMU off
    uc.reg_write(UC_ARM_REG_SP, 0x83000000)
    uc.reg_write(UC_ARM_REG_LR, RET | 1)
    uc.reg_write(UC_ARM_REG_R0, 7)
    try:
        uc.emu_start((BLOB + 0x10) | 1, 0, count=200_000_000)
    except UcError as e:
        st["end"] = f"fault {e} at {uc.reg_read(UC_ARM_REG_PC):#x}"
    st["cpsr"] = uc.reg_read(UC_ARM_REG_CPSR)
    if st["end"] == "entry" and st.get("main_link"):
        # 4. let the RAM build's own start code run: it relocates itself to
        #    the new address and calls entry_main(image, size, bss)
        m = st["main_link"]
        target = m if m >= LOAD else LOAD + (m - 0x80100000)
        st["stop_at"] = target
        try:
            uc.emu_start(ENTRY, target, count=50_000_000)
            st["main"] = (uc.reg_read(UC_ARM_REG_PC), uc.reg_read(UC_ARM_REG_R0),
                          uc.reg_read(UC_ARM_REG_R1), uc.reg_read(UC_ARM_REG_SP))
        except UcError as e:
            st["main"] = (uc.reg_read(UC_ARM_REG_PC), str(e), 0, 0)
    if st["end"] == "entry":   # read SCTLR as the guest sees it: mrc; b .
        probe = 0x80002000
        uc.mem_write(probe, struct.pack("<II", 0xee110f10, 0xeafffffe))
        st["end_hook"] = True
        try:
            uc.emu_start(probe, probe + 4)
        except UcError:
            pass
        st["sctlr"] = uc.reg_read(UC_ARM_REG_R0)
    else:
        st["sctlr"] = 0
    st["mark"] = struct.unpack("<I", uc.mem_read(THREAD + 25 * 4, 4))[0]
    st["copy_ok"] = bytes(uc.mem_read(LOAD, len(img))) == img
    return st


def main(argv):
    blob = open(argv[1], "rb").read()
    img = open(argv[2], "rb").read()
    img += b"\0" * (-len(img) % 4)
    ok = True

    st = run(blob, img, 8 << 20)
    good = (st["end"] == "entry" and st["copy_ok"] and st["stock"] == 0
            and (st["cpsr"] & 0x1f) == 0x13 and (st["cpsr"] & 0xc0) == 0xc0
            and not (st["cpsr"] & 0x20) and (st["sctlr"] & 0x1005) == 0
            and st["mark"] == MARK and len(st["allocs"]) == 2)
    print(f"1. hand-off: end={st['end']} copy={'exact' if st['copy_ok'] else 'WRONG'} "
          f"cpsr={st['cpsr']:#x} sctlr={st['sctlr']:#x} allocs={[(hex(a), n) for a, n in st['allocs']]}"
          f" -> {'PASS' if good else 'FAIL'}")
    ok &= good

    if len(argv) > 3:
        main_link = int(argv[3], 16)
        st = run(blob, img, 8 << 20, main_link=main_link)
        pc, r0, r1, sp = st.get("main", (0, 0, 0, 0))
        want = main_link if main_link >= LOAD else LOAD + main_link - 0x80100000
        good = pc == want and r0 == LOAD and isinstance(r1, int) and 0 < r1 <= len(img) and sp == LOAD
        print(f"4. RAM build start: pc={pc:#x} (want {want:#x}) image={r0} size={r1} sp={sp:#x}"
              f" -> {'PASS' if good else 'FAIL'}")
        ok &= good

    st = run(blob, img, 8 << 20, preset_mark=MARK)
    good = st["end"] == "returned" and st["stock"] == 1 and not st["allocs"]
    print(f"2. second call: end={st['end']} stock_update={st['stock']} allocs={len(st['allocs'])}"
          f" -> {'PASS' if good else 'FAIL'}")
    ok &= good

    st = run(blob, img, 64 << 10)
    good = st["end"] == "returned" and st["stock"] == 1 and not st["allocs"] and st["mark"] == 0
    print(f"3. small pool: end={st['end']} stock_update={st['stock']} allocs={len(st['allocs'])}"
          f" mark={st['mark']:#x} -> {'PASS' if good else 'FAIL'}")
    ok &= good
    print("ALL PASS" if ok else "FAILED")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
