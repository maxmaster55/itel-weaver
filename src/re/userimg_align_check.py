#!/usr/bin/env python3
"""Unaligned-access check for the hosted WeaverOS UserImg blob.

The stock kernel's CPU control setup enables strict alignment checking
(SCTLR.A). Under it, every LDR/STR/LDRH/STRH/LDM/STM/VLDR whose address is not
naturally aligned raises a data abort, which the stock OS turns into a silent
reboot. Rust for armv7-linux-androideabi (and GCC for cortex-a7 by default)
assume unaligned access is allowed and emit it freely, so this is a plausible
cause of "reboots at a random point inside the Rust init".

This script runs the current image's takeover path in Unicorn with the stock
imports mocked -- claim state block, wos_init_own, first wos_frame, present,
a few live frames, a few key events -- and records every unaligned data access
issued by code inside the blob (0x88cdb000+). It attributes each hit to the
nearest symbol from the ELF so the offending function is named.

Usage (inside the pinned kernel shell):
  nix develop .#kernel -c python3 src/re/userimg_align_check.py \
      --image /mnt/data/agent-scratch/weaveros-userimg-host/user-host.bin \
      --syms  /mnt/data/agent-scratch/weaveros-userimg-host/host.syms
where host.syms is `arm-none-eabi-nm -n host.elf`.

Exit status 0 = no unaligned access seen; 1 = at least one.
"""
import argparse
import bisect
import struct
import sys

import unicorn as U
from unicorn.arm_const import *

BLOB = 0x88CDB000


def load_syms(path):
    addrs, names = [], []
    if not path:
        return addrs, names
    for line in open(path):
        parts = line.split()
        if len(parts) >= 3 and parts[1].lower() in ("t", "w"):
            addrs.append(int(parts[0], 16) & ~1)
            names.append(parts[2])
    order = sorted(range(len(addrs)), key=lambda i: addrs[i])
    return [addrs[i] for i in order], [names[i] for i in order]


def sym_for(addrs, names, pc):
    i = bisect.bisect_right(addrs, pc) - 1
    if i < 0:
        return "?"
    return f"{names[i]}+{pc - addrs[i]:#x}"


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--image", required=True)
    ap.add_argument("--syms")
    ap.add_argument("--passes", type=int, default=6, help="live frames after takeover")
    ap.add_argument("--frame-ms", type=int, default=40, help="tick advance per live frame")
    ap.add_argument("--limit", type=int, default=40, help="hits to print")
    ap.add_argument("--own-lcd", action="store_true",
                    help="hosted build with its own panel path (lcd_own.c): while live, stock "
                         "blits must be dropped and frames must reach the LCDC")
    ap.add_argument("--no-mem-hook", action="store_true",
                    help="skip the alignment hook: Unicorn's memory hooks break Thumb IT state "
                         "(the fb.rs panic, docs/boot-flash-recovery.md), so use this to check the live path itself")
    args = ap.parse_args()

    data = open(args.image, "rb").read()
    saddrs, snames = load_syms(args.syms)

    mu = U.Uc(U.UC_ARCH_ARM, U.UC_MODE_THUMB)
    mu.mem_map(0x80000000, 0x4000000)           # 64 MiB RAM
    mu.mem_map(0x88000000, 0x1180000)           # UserImg
    mu.mem_write(0x88000000, data)
    mu.mem_protect(0x88000000, 0x1180000, U.UC_PROT_READ | U.UC_PROT_EXEC)

    # Peripherals for the hosted build's own panel path (lcd_own.c), with the
    # status bits it polls already "done": SPI TX_END + TXF empty, LCDC frame.
    for base in (0x20800000, 0x20A00000, 0x20E00000, 0x21500000, 0x402E0000,
                 0x70B00000, 0x71300000):
        mu.mem_map(base, 0x4000)
    mu.mem_write(0x70B00028, struct.pack("<I", 1 << 8))   # SPI int_raw
    mu.mem_write(0x70B00034, struct.pack("<I", 1 << 7))   # SPI sts2
    mu.mem_write(0x2080011C, struct.pack("<I", 1))        # LCDC irq raw
    # Bus clocks as stock leaves them with the screen on: AHB_EB LCDC (0x800)
    # and USB (0x10), APB SPI1 (0x200). lcd_own.c reads these before it
    # touches the LCDC (the 2026-11-13 clock-gate fix); the set/clear
    # registers at +0x1000/+0x2000 are plain memory here.
    mu.mem_write(0x20E00000, struct.pack("<I", 0x810))
    mu.mem_write(0x402E0134, struct.pack("<I", 0x200))

    stack_base, stack_top = 0x70000000, 0x7000C800   # P_APP 51200 B
    mu.mem_map(stack_base, 0xD000)
    mu.reg_write(UC_ARM_REG_C1_C0_2, 0x00F00000)     # VFP on, as the kernel does
    mu.reg_write(UC_ARM_REG_FPEXC, 0x40000000)

    # P_APP thread block with the MOCOR header (magic, id 21) before it.
    tx = 0x81C50000
    mu.mem_write(0x81C21F78, struct.pack("<I", tx))
    mu.mem_write(tx, b"\x00" * 200)
    mu.mem_write(tx - 8, struct.pack("<II", 0x20021201, 21))
    mu.mem_write(tx + 100, struct.pack("<I", 0x81C58000))  # stock entry param
    # Stock's cached RAW LCD block and the app pool descriptor (magic, available).
    lcd_raw = 0x82300000 + 4
    mu.mem_write(0x81C20038, struct.pack("<I", lcd_raw))
    mu.mem_write(0x81C903D4, struct.pack("<I", 0x42595445))
    mu.mem_write(0x81C903D4 + 8, struct.pack("<I", 8 << 20))

    BX_LR = b"\x70\x47"
    LAYER_BLEND = 0x88AF6BA4                          # stock ui_layer.c blend+flush wrapper
    for ea in (0x88B0A778, 0x882CE7FA, 0x882BAA14, LAYER_BLEND):  # stock dispatch/update/lcd core/blend
        mu.mem_protect(0x88000000, 0x1180000, U.UC_PROT_ALL)
        mu.mem_write(ea, BX_LR)
    mu.mem_protect(0x88000000, 0x1180000, U.UC_PROT_READ | U.UC_PROT_EXEC)

    pool = [0x82400000]
    tick = [31000]
    kernel_calls = {}
    hits = []
    minsp = [stack_top]
    blends = [0]

    def ret(uc, r0=None):
        if r0 is not None:
            uc.reg_write(UC_ARM_REG_R0, r0)
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    # Stock ESD timer (FW_ESD_TIMER_SLOT): a fake running timer the own
    # panel path must stop. esd = [running, stops]
    esd = [1, 0]
    mu.mem_write(0x81C24334, struct.pack("<I", 0x83F00000))

    def hook_code(uc, address, size, _):
        sp = uc.reg_read(UC_ARM_REG_SP)
        minsp[0] = min(minsp[0], sp)
        assert stack_base <= sp <= stack_top, f"stack overflow sp={sp:#x} pc={address:#x}"
        if address == LAYER_BLEND:
            blends[0] += 1
        if address == 0x8151E878:                      # SCI_ALLOC_APP: 4 mod 8, like SCI
            n = uc.reg_read(UC_ARM_REG_R0)
            a = ((pool[0] + 7) & ~7) + 4
            pool[0] = a + n + 40
            return ret(uc, a)
        if address == 0x8151EBE2:                      # SCI_FREE
            return ret(uc, 0)
        if address == 0x8151E24E:                      # SCI_GetTickCount
            tick[0] += 1                               # time passes in busy-waits
            return ret(uc, tick[0])
        if address == 0x8151D53E:                      # SCI_IsTimerActive
            return ret(uc, esd[0])
        if address == 0x8151D49A:                      # SCI_DeactiveTimer
            esd[0] = 0; esd[1] += 1
            return ret(uc, 0)
        if address == 0x8151D34C:                      # SCI_ActiveTimer
            esd[0] = 1
            return ret(uc, 0)
        if address == 0x81010608:                      # LCD_GetMainBuffer
            return ret(uc, (lcd_raw + 255) & ~255)
        if address == 0x80EAA148:                      # LCD_InvalidateRect
            return ret(uc, 0)
        if 0x80E00000 <= address < 0x81C00000:         # any other kernel call: return 0
            kernel_calls[address] = kernel_calls.get(address, 0) + 1
            return ret(uc, 0)

    def hook_mem(uc, access, address, size, value, _):
        if size < 2:
            return
        need = 4 if size >= 4 else 2
        if address % need:
            pc = uc.reg_read(UC_ARM_REG_PC)
            if BLOB <= pc < 0x89180000:
                hits.append((pc, address, size, "W" if access == U.UC_MEM_WRITE else "R"))

    mu.hook_add(U.UC_HOOK_CODE, hook_code)
    if not args.no_mem_hook:
        mu.hook_add(U.UC_HOOK_MEM_READ | U.UC_HOOK_MEM_WRITE, hook_mem)

    def run(entry, stop, lr, r0, count=80_000_000):
        mu.reg_write(UC_ARM_REG_SP, stack_top)
        mu.reg_write(UC_ARM_REG_R0, r0)
        mu.reg_write(UC_ARM_REG_LR, lr)
        try:
            mu.emu_start(entry | 1, stop, count=count)
        except U.UcError as e:
            pc = mu.reg_read(UC_ARM_REG_PC)
            print(f"  !! emulation fault {e} at pc={pc:#x} ({sym_for(saddrs, snames, pc)})")
            return False
        return True

    def mmi_update():
        return run(0x88A60064, 0x88A60068, 0x88A60069, 0)

    def key(code, k):
        sig, sigp = 0x70005000, 0x70004000
        mu.mem_write(sig, struct.pack("<HHIIII", code, 20, 0, 0, 2, k))
        mu.mem_write(sigp, struct.pack("<I", sig))
        return run(0x88A6004E, 0x88A60052, 0x88A60053, sigp)

    def layer_blit():
        """A stock widget blit through the patched BL at 0x88af5228 -> blob layer_gate."""
        for r, v in zip((UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3), (22, 33, 44)):
            mu.reg_write(r, v)
        before = blends[0]
        ok = run(0x88AF5228, 0x88AF522C, 0x88AF522D, 11)
        return ok, blends[0] - before

    gate_ok = True
    ok, n = layer_blit()
    print(f"layer blit before takeover: ok={ok}, reached stock blend {n}x (want 1)")
    gate_ok &= ok and n == 1

    steps = ["take over", "claim state", "wos_init_own", "first wos_frame", "present"]
    for i, name in enumerate(steps):
        before = len(hits)
        ok = mmi_update()
        tick[0] += 1000
        slot = struct.unpack("<I", mu.mem_read(tx + 100, 4))[0]
        print(f"pass {i + 1} ({name}): slot={slot:#x} unaligned so far={len(hits)} (+{len(hits) - before}) ok={ok}")
        if not ok:
            break
    else:
        for i in range(args.passes):
            tick[0] += args.frame_ms
            if not mmi_update():
                break
            if (i + 1) % 25 == 0:
                print(f"  live frame {i + 1}: unaligned so far={len(hits)}", flush=True)
        print(f"after {args.passes} live frames: unaligned so far={len(hits)}")
        for k in (0x05, 0x02, 0x03, 0x0d):            # down, up, right, ok
            key(0x201, k); key(0x202, k); tick[0] += 100; mmi_update()
        print(f"after keys: unaligned so far={len(hits)}")
        # Host block: magic, os, text_size, step @+12, t0, to_stock @+20.
        slot = struct.unpack("<I", mu.mem_read(tx + 100, 4))[0]
        step, _, to_stock = struct.unpack("<III", mu.mem_read(slot + 12, 12))
        print(f"host state: step={step} to_stock={to_stock}"
              + (" (handed back to stock during emulation)" if to_stock else ""))
        mu.mem_write(slot + 20, struct.pack("<I", 0))   # test the gate as live
        ok, n = layer_blit()
        r0 = mu.reg_read(UC_ARM_REG_R0)
        # Since 2026-11-09 the live gate refills the main buffer with
        # WeaverOS's frame and then lets the blit through (dropping it left
        # the panel black on the device).
        want = 0 if args.own_lcd else 1
        print(f"layer blit while live: ok={ok}, reached stock blend {n}x (want {want})")
        gate_ok &= ok and n == want
        if args.own_lcd:
            ybase, = struct.unpack("<I", mu.mem_read(0x20800024, 4))
            ctrl, = struct.unpack("<I", mu.mem_read(0x20800000, 4))
            fb_ok = ybase != 0 and (ybase << 2) % 32 == 0 and ctrl & 8
            print(f"own panel path: LCDC image base {ybase << 2:#x}, ctrl {ctrl:#x} "
                  f"({'frames reach the LCDC' if fb_ok else 'NO FRAME STARTED'})")
            gate_ok &= bool(fb_ok)
            print(f"stock ESD timer: stopped {esd[1]}x, running now={esd[0]} (want stopped)")
            gate_ok &= esd[1] >= 1 and esd[0] == 0
            # Stock re-programs the LCDC behind our back (ESD recovery, wake):
            # the next frame must notice and set the panel path up again.
            mu.mem_write(0x20800010, struct.pack("<I", 0))   # LCDC bg_color
            key(0x201, 0x05); key(0x202, 0x05); tick[0] += 100; mmi_update()
            bg, = struct.unpack("<I", mu.mem_read(0x20800010, 4))
            print(f"after stock re-programmed the LCDC: bg_color {bg:#x} "
                  f"({'repaired' if bg == 0x00010203 else 'NOT REPAIRED'})")
            gate_ok &= bg == 0x00010203

    print(f"\nstack peak: {stack_top - minsp[0]} bytes; other kernel calls: "
          + ", ".join(f"{a:#x}x{n}" for a, n in sorted(kernel_calls.items())))
    if not gate_ok:
        print("\nRESULT: layer_gate did not pass stock blits through before takeover "
              "and while live.")
        return 1
    if not hits:
        print("\nRESULT: no unaligned data access from blob code; layer_gate OK.")
        return 0
    byfn = {}
    for pc, addr, size, kind in hits:
        byfn.setdefault(sym_for(saddrs, snames, pc).split("+")[0], []).append((pc, addr, size, kind))
    print(f"\nRESULT: {len(hits)} unaligned data accesses from {len(byfn)} functions:")
    for fn, lst in sorted(byfn.items(), key=lambda kv: -len(kv[1]))[:args.limit]:
        pc, addr, size, kind = lst[0]
        print(f"  {len(lst):6d}  {fn[:70]}  e.g. pc={pc:#x} {kind}{size} @ {addr:#x}")
    return 1


if __name__ == "__main__":
    sys.exit(main())
