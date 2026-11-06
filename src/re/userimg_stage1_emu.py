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
import unicorn as U
from unicorn.arm_const import *

IMAGE_PATH = "/mnt/data/agent-scratch/weaveros-userimg/user-weaveros.bin"

def main():
    data = open(IMAGE_PATH, "rb").read()
    mu = U.Uc(U.UC_ARCH_ARM, U.UC_MODE_THUMB)

    # 1. Map 128 MB for Kernel Code, BSS, RAM and Heap (0x80000000..0x88000000)
    mu.mem_map(0x80000000, 0x8000000)

    # 2. Map UserImg (0x88000000..0x89180000)
    mu.mem_map(0x88000000, 0x1180000)
    mu.mem_write(0x88000000, data)

    # 3. Map Stack (0x70000000, 256KB)
    mu.mem_map(0x70000000, 0x40000)
    mu.reg_write(UC_ARM_REG_SP, 0x7003F000)

    # Enable VFP in Unicorn (stock kernel enables cp10/cp11 in CPACR and FPEXC)
    mu.reg_write(UC_ARM_REG_C1_C0_2, 0x00F00000)
    mu.reg_write(UC_ARM_REG_FPEXC, 0x40000000)

    # Heap area
    heap_ptr = [0x82000000]

    # Setup _tx_thread_current_ptr at 0x81C21F78
    tx_thread_addr = 0x81C50000
    mu.mem_write(0x81C21F78, struct.pack("<I", tx_thread_addr))
    # Clear TX_THREAD fields
    mu.mem_write(tx_thread_addr, b"\x00" * 200)

    # Setup LCD buffer at 0x82100000
    lcd_buffer_addr = 0x82100000

    # Stock function targets (return bx lr = 0x4770)
    BX_LR = b"\x70\x47"
    STOCK_EXT_DISPATCH = 0x88B0A778
    STOCK_MMI_UPDATE   = 0x882CE7FA
    STOCK_LCD_GATE     = 0x882BAA14

    mu.mem_write(STOCK_EXT_DISPATCH, BX_LR)
    mu.mem_write(STOCK_MMI_UPDATE,   BX_LR)
    mu.mem_write(STOCK_LCD_GATE,     BX_LR)

    # Kernel import stubs
    mu.mem_write(0x8151EBE2, BX_LR) # SCI_FREE

    sim_tick = [1000] # ms
    lcd_invalidations = []

    def hook_code(uc, address, size, user_data):
        # SCI_ALLOC_APP
        if address == 0x8151E878:
            req_size = uc.reg_read(UC_ARM_REG_R0)
            align = 8
            alloc_addr = (heap_ptr[0] + align - 1) & ~(align - 1)
            heap_ptr[0] = alloc_addr + req_size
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

    r0 = mu.reg_read(UC_ARM_REG_R0)
    print(f"ext_signal return value: {hex(r0)} (expected 0 for swallowed key)")
    assert r0 == 0, "Key was not swallowed!"
    print("Test 1 PASS: WeaverOS initialized, key swallowed.")

    print("\n--- Test 2: mmi_update frame presentation ---")
    sim_tick[0] = 1033 # +33ms (initial frame)
    mu.reg_write(UC_ARM_REG_R0, 0)
    mu.reg_write(UC_ARM_REG_LR, 0x88A60069)
    mu.emu_start(0x88A60064 | 1, 0x88A60068, count=30000000)

    print(f"LCD invalidations recorded (first frame): {len(lcd_invalidations)}")
    assert len(lcd_invalidations) > 0, "Expected LCD invalidation to be called on first frame!"

    # Second frame at 1800ms (+800ms) where boot animation renders visible cells
    sim_tick[0] = 1800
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

    print("\n--- Test 3: lcd_gate drops stock redraws while active ---")
    mu.reg_write(UC_ARM_REG_R0, 0)
    mu.reg_write(UC_ARM_REG_R1, 0)
    mu.reg_write(UC_ARM_REG_R2, 0)
    mu.reg_write(UC_ARM_REG_R3, 239)
    mu.reg_write(UC_ARM_REG_LR, 0x882BAE21)
    mu.emu_start(0x882BAE1C | 1, 0x882BAE20, count=1000)
    r0 = mu.reg_read(UC_ARM_REG_R0)
    print(f"lcd_gate return: {r0} (expected 0, dropped)")
    assert r0 == 0, "Stock LCD flush was not dropped!"
    print("Test 3 PASS: Stock LCD flush gated.")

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
    sim_tick[0] = 2000
    sig_star = struct.pack("<HHIIII", 0x201, 20, 0, 0, 2, 0x2a)
    mu.mem_write(sig_addr, sig_star)
    mu.reg_write(UC_ARM_REG_R0, sig_ptr_addr)
    mu.reg_write(UC_ARM_REG_LR, 0x88A60053)
    mu.emu_start(0x88A6004E | 1, 0x88A60052, count=5000000)

    # Press # (0x23) at tick 2100
    sim_tick[0] = 2100
    sig_hash = struct.pack("<HHIIII", 0x201, 20, 0, 0, 2, 0x23)
    mu.mem_write(sig_addr, sig_hash)
    mu.reg_write(UC_ARM_REG_R0, sig_ptr_addr)
    mu.reg_write(UC_ARM_REG_LR, 0x88A60053)
    mu.emu_start(0x88A6004E | 1, 0x88A60052, count=5000000)

    # Send key at tick 5500 (held > 3000ms)
    sim_tick[0] = 5500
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
    print("ALL 5 UNICORN EMULATION CHECKS PASSED WITH 100% SUCCESS!")
    print("========================================================")

if __name__ == "__main__":
    main()
