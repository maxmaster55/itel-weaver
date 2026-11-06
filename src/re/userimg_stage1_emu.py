#!/usr/bin/env python3
"""Unicorn test for WeaverOS Stage 1 UserImg blob.
Mocks kernel RAM and imports (SCI_ALLOC_APP, SCI_FREE, SCI_GetTickCount, LCD_GetMainBuffer, LCD_InvalidateRect).
Tests:
1. Boot initialization and state allocation.
2. Key event interception and swallow.
3. Frame rendering and presentation to LCD buffer.
4. Incoming call fallback to stock.
5. Key escape (* + # for 3s) fallback to stock.
"""

import struct
import sys
import argparse
import unicorn as U
from unicorn.arm_const import *

IMAGE_PATH = "/mnt/data/agent-scratch/weaveros-userimg/user-weaveros.bin"

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", default=IMAGE_PATH)
    args = parser.parse_args()
    data = open(args.image, "rb").read()
    mu = U.Uc(U.UC_ARCH_ARM, U.UC_MODE_THUMB)

    # Actual phone RAM is 64 MiB. Imports remain mocked: this is not a
    # boot or scheduler emulator.
    mu.mem_map(0x80000000, 0x4000000)

    # 2. Map UserImg (0x88000000..0x89180000)
    mu.mem_map(0x88000000, 0x1180000)
    mu.mem_write(0x88000000, data)

    # Match P_APP's 51200-byte stack, with unmapped neighboring pages.
    stack_base, stack_top = 0x70000000, 0x7000C800
    mu.mem_map(stack_base, 0xD000)
    mu.reg_write(UC_ARM_REG_SP, stack_top)
    minimum_sp = [stack_top]

    # Enable VFP in Unicorn (stock kernel enables cp10/cp11 in CPACR and FPEXC)
    mu.reg_write(UC_ARM_REG_C1_C0_2, 0x00F00000)
    mu.reg_write(UC_ARM_REG_FPEXC, 0x40000000)

    # Exact stock configured pool capacities (mem_prod.c / scatter).
    # This bounds fresh mock pools, not available bytes after stock boot.
    pools = {
        0x22222222: [0x82000000, 0x82000000 + 0x1E5800],
        0x33333333: [0x82200000, 0x82200000 + 0x19000],
        0x44444444: [0x82400000, 0x82400000 + 0xB7B590],
    }
    allocated = [0]

    # Setup _tx_thread_current_ptr at 0x81C21F78
    tx_thread_addr = 0x81C50000
    mu.mem_write(0x81C21F78, struct.pack("<I", tx_thread_addr))
    # Clear TX_THREAD fields
    mu.mem_write(tx_thread_addr, b"\x00" * 200)
    mu.mem_write(tx_thread_addr - 8, struct.pack("<II", 0x20021201, 21))
    # The stock entry parameter initially points to its startup record,
    # not zero as in the old harness.
    mu.mem_write(tx_thread_addr + 100, struct.pack("<I", 0x81C58000))
    mu.mem_write(0x81C58000, struct.pack("<III", 0x88A5FDEF, 0, 0))

    # Setup LCD buffer at 0x82100000
    lcd_buffer_addr = 0x82300000
    # Stock caches the LCD buffer pointer here once allocated; the hook reads it
    # to know stock's screen is ready (instead of triggering the allocation).
    mu.mem_write(0x81C20038, struct.pack("<I", lcd_buffer_addr))

    # Stock function targets (return bx lr = 0x4770)
    BX_LR = b"\x70\x47"
    STOCK_EXT_DISPATCH = 0x88B0A778
    STOCK_MMI_UPDATE   = 0x882CE7FA
    STOCK_LCD_GATE     = 0x882BAA14

    mu.mem_write(STOCK_EXT_DISPATCH, BX_LR)
    mu.mem_write(STOCK_MMI_UPDATE,   BX_LR)
    mu.mem_write(STOCK_LCD_GATE,     BX_LR)
    mu.mem_protect(0x88000000, 0x1180000, U.UC_PROT_READ | U.UC_PROT_EXEC)

    # Kernel import stubs
    mu.mem_write(0x8151EBE2, BX_LR) # SCI_FREE

    sim_tick = [10000] # ms (after the 15 s stock-boot window)
    lcd_invalidations = []

    def hook_code(uc, address, size, user_data):
        sp = uc.reg_read(UC_ARM_REG_SP)
        assert stack_base <= sp <= stack_top, f"P_APP stack overflow: SP={sp:#x}"
        minimum_sp[0] = min(minimum_sp[0], sp)
        # SCI_ALLOC_APP
        if address == 0x8151E878:
            req_size = uc.reg_read(UC_ARM_REG_R0)
            tag = uc.reg_read(UC_ARM_REG_R1)
            assert tag in pools, f"Unknown allocation pool {tag:#x}"
            pool = pools[tag]
            # SCI adds a 36-byte debug header and guarantees only four
            # byte alignment. Deliberately return 4 mod 8 on every call.
            alloc_addr = ((pool[0] + 7) & ~7) + 4
            # Include the stock debug allocation's header overhead.
            end = alloc_addr + req_size + 38
            assert end <= pool[1], f"Pool {tag:#x} exhausted by {req_size} byte allocation"
            pool[0] = end
            allocated[0] += req_size
            uc.reg_write(UC_ARM_REG_R0, alloc_addr)
            lr = uc.reg_read(UC_ARM_REG_LR)
            uc.reg_write(UC_ARM_REG_PC, lr)
            return

        # SCI_GetTickCount
        if address == 0x8151E24E:
            uc.reg_write(UC_ARM_REG_R0, sim_tick[0])
            lr = uc.reg_read(UC_ARM_REG_LR)
            uc.reg_write(UC_ARM_REG_PC, lr)
            return

        # LCD_GetMainBuffer
        if address == 0x81010608:
            uc.reg_write(UC_ARM_REG_R0, lcd_buffer_addr)
            lr = uc.reg_read(UC_ARM_REG_LR)
            uc.reg_write(UC_ARM_REG_PC, lr)
            return

        # LCD_InvalidateRect
        if address == 0x80EAA148:
            lcd_id = uc.reg_read(UC_ARM_REG_R0)
            l = uc.reg_read(UC_ARM_REG_R1)
            t = uc.reg_read(UC_ARM_REG_R2)
            r = uc.reg_read(UC_ARM_REG_R3)
            lcd_invalidations.append((lcd_id, l, t, r))
            uc.reg_write(UC_ARM_REG_R0, 0)
            lr = uc.reg_read(UC_ARM_REG_LR)
            uc.reg_write(UC_ARM_REG_PC, lr)
            return

    mu.hook_add(U.UC_HOOK_CODE, hook_code)

    def mmi_update():
        mu.reg_write(UC_ARM_REG_SP, stack_top)
        mu.reg_write(UC_ARM_REG_R0, 0)
        mu.reg_write(UC_ARM_REG_LR, 0x88A60069)
        mu.emu_start(0x88A60064 | 1, 0x88A60068, count=30000000)

    print("--- Test 0: stock untouched while booting, then early takeover ---")
    before = mu.mem_read(tx_thread_addr + 100, 4)
    sim_tick[0] = 1000  # 1 s: before T_READY (3 s)
    mmi_update()
    assert mu.mem_read(tx_thread_addr + 100, 4) == before, "slot touched while stock boots"
    assert not lcd_invalidations, "drew while stock boots"
    # Early takeover: state@3 s, wos_init@4 s, live@5 s.
    # first_frame_done = big full-screen digit: ST_STATE1 ST_INIT2 ST_LIVE3.
    stages = []
    for t in (3000, 4000, 5000):
        sim_tick[0] = t
        mmi_update()
        st = struct.unpack("<I", mu.mem_read(tx_thread_addr + 100, 4))[0]
        stage = struct.unpack("<I", mu.mem_read(st + 32, 4))[0] if st != struct.unpack("<I", before)[0] else -1
        stages.append(stage)
        print(f"  update at {t} ms: stage {stage}")
    assert stages == [1, 2, 3], f"stages wrong: {stages}"
    print("Test 0 PASS: state, wos_init, live (WeaverOS owns the screen).")
    sim_tick[0] = 6000  # stay near takeover so the shell is awake (no idle sleep)

    print("--- Test 1: First ext_signal hook call (key event 0x201 DOWN, Down arrow 0x05) ---")
    sig_addr = 0x70005000
    sig_ptr_addr = 0x70004000
    sig_bytes = struct.pack("<HHIIII", 0x201, 20, 0, 0, 2, 0x05)
    mu.mem_write(sig_addr, sig_bytes)
    mu.mem_write(sig_ptr_addr, struct.pack("<I", sig_addr))

    mu.reg_write(UC_ARM_REG_R0, sig_ptr_addr)
    mu.reg_write(UC_ARM_REG_LR, 0x88A60053) # BL return address

    mu.emu_start(0x88A6004E | 1, 0x88A60052, count=30000000)

    # Check state allocated and stored in tx_thread[25]
    saved_state = struct.unpack("<I", mu.mem_read(tx_thread_addr + 100, 4))[0]
    print(f"WeaverState pointer stored in tx_thread[25]: {hex(saved_state)}")
    magic = struct.unpack("<I", mu.mem_read(saved_state, 4))[0]
    active = struct.unpack("<I", mu.mem_read(saved_state + 4, 4))[0]
    print(f"WeaverState magic: {hex(magic)} (expected 0x57454156), active: {active}")
    assert magic == 0x57454156, "Bad magic!"
    assert active == 1, "Expected active == 1"
    os_ptr = struct.unpack("<I", mu.mem_read(saved_state + 20, 4))[0]
    assert os_ptr and os_ptr % 8 == 0, f"Rust Os allocation is not 8-aligned: {os_ptr:#x}"

    r0 = mu.reg_read(UC_ARM_REG_R0)
    print(f"ext_signal return value: {hex(r0)} (expected 0 for swallowed key)")
    assert r0 == 0, "Key was not swallowed!"
    print("Test 1 PASS: WeaverOS initialized, key swallowed.")

    print("\n--- Test 2: mmi_update frame presentation ---")
    sim_tick[0] = 6000 + 1033 # +33ms (initial frame)
    mu.reg_write(UC_ARM_REG_R0, 0)
    mu.reg_write(UC_ARM_REG_LR, 0x88A60069)
    mu.emu_start(0x88A60064 | 1, 0x88A60068, count=30000000)

    print(f"LCD invalidations recorded (first frame): {len(lcd_invalidations)}")
    assert len(lcd_invalidations) > 0, "Expected LCD invalidation to be called on first frame!"

    # Second frame at 1800ms (+800ms) where boot animation renders visible cells
    sim_tick[0] = 6000 + 1800
    mu.reg_write(UC_ARM_REG_R0, 0)
    mu.reg_write(UC_ARM_REG_LR, 0x88A60069)
    mu.emu_start(0x88A60064 | 1, 0x88A60068, count=30000000)

    print(f"LCD invalidations recorded (total): {len(lcd_invalidations)}")
    print(f"Last LCD invalidation: {lcd_invalidations[-1]}")
    # Verify LCD buffer has rendered pixels across the screen
    lcd_sample = mu.mem_read(lcd_buffer_addr, 240 * 320 * 2)
    non_zero = sum(1 for b in lcd_sample if b != 0)
    print(f"LCD buffer non-zero bytes: {non_zero} / {len(lcd_sample)}")
    assert non_zero > 0, "Expected rendered pixels in LCD buffer!"
    print("Test 2 PASS: Frame rendered and presented to LCD buffer.")

    print("\n--- Test 3: lcd_gate drops stock's flush while WeaverOS owns the screen ---")
    # WeaverOS is active (from Test 0), so the gate must return 0 and never
    # reach the stock LCD core.
    for r, v in zip((UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3), (11, 22, 33, 44)):
        mu.reg_write(r, v)
    mu.reg_write(UC_ARM_REG_SP, stack_top)
    mu.reg_write(UC_ARM_REG_LR, 0x88A60069)  # thumb return address
    mu.emu_start(0x88CDB020 | 1, 0x88A60068, count=200000)  # hook_lcd_gate vector -> return
    assert mu.reg_read(UC_ARM_REG_R0) == 0, "gate should return 0 (drop) while active"
    print("Test 3 PASS: stock flush dropped while WeaverOS active.")

    print("\n--- Test 4: Incoming call (signal 41317) fallback to stock ---")
    sig_call = struct.pack("<HHIIII", 41317, 20, 0, 0, 11, 0)
    mu.mem_write(sig_addr, sig_call)
    mu.reg_write(UC_ARM_REG_R0, sig_ptr_addr)
    mu.reg_write(UC_ARM_REG_LR, 0x88A60053)
    mu.emu_start(0x88A6004E | 1, STOCK_EXT_DISPATCH, count=50000)
    active = struct.unpack("<I", mu.mem_read(saved_state + 4, 4))[0]
    pc = mu.reg_read(UC_ARM_REG_PC)
    print(f"After incoming call: active={active}, PC reached={hex(pc)}")
    assert active == 0, "Expected active to switch to 0 on incoming call!"
    assert pc == STOCK_EXT_DISPATCH, "Expected jump to STOCK_EXT_DISPATCH!"
    print("Test 4 PASS: Incoming call cleanly switched to stock MMI.")

    print("\n--- Test 5: Key combo escape (* and # held for 3s) ---")
    # Reset active to 1
    mu.mem_write(saved_state + 4, struct.pack("<I", 1))

    # Press * (0x2a) at tick 2000
    sim_tick[0] = 60000 + 2000
    sig_star = struct.pack("<HHIIII", 0x201, 20, 0, 0, 2, 0x2a)
    mu.mem_write(sig_addr, sig_star)
    mu.reg_write(UC_ARM_REG_R0, sig_ptr_addr)
    mu.reg_write(UC_ARM_REG_LR, 0x88A60053)
    mu.emu_start(0x88A6004E | 1, 0x88A60052, count=5000000)

    # Press # (0x23) at tick 2100
    sim_tick[0] = 60000 + 2100
    sig_hash = struct.pack("<HHIIII", 0x201, 20, 0, 0, 2, 0x23)
    mu.mem_write(sig_addr, sig_hash)
    mu.reg_write(UC_ARM_REG_R0, sig_ptr_addr)
    mu.reg_write(UC_ARM_REG_LR, 0x88A60053)
    mu.emu_start(0x88A6004E | 1, 0x88A60052, count=5000000)

    # Send key at tick 5500 (held > 3000ms)
    sim_tick[0] = 60000 + 5500
    sig_check = struct.pack("<HHIIII", 0x201, 20, 0, 0, 2, 0x23)
    mu.mem_write(sig_addr, sig_check)
    mu.reg_write(UC_ARM_REG_R0, sig_ptr_addr)
    mu.reg_write(UC_ARM_REG_LR, 0x88A60053)
    mu.emu_start(0x88A6004E | 1, STOCK_EXT_DISPATCH, count=50000)

    active = struct.unpack("<I", mu.mem_read(saved_state + 4, 4))[0]
    pc = mu.reg_read(UC_ARM_REG_PC)
    print(f"After 3s hold: active={active}, PC reached={hex(pc)}")
    assert active == 0, "Expected active to switch to 0 on 3s escape!"
    assert pc == STOCK_EXT_DISPATCH, "Expected jump to STOCK_EXT_DISPATCH!"
    print("Test 5 PASS: 3-second *+# hold escaped to stock MMI.")

    print("\n========================================================")
    print("All five bounded hook checks passed; physical boot is NOT tested.")
    print(f"Mock allocation bytes: {allocated[0]}; WeaverOS stack peak: {stack_top - minimum_sp[0]} bytes")
    print("========================================================")

if __name__ == "__main__":
    main()
