#!/usr/bin/env python3
"""Offline check of the C-only stock-UI animation; no phone access.

The stock imports are mocked. This verifies routing, drawing bounds and
time-dependent frames, not actual boot, LCD hardware or stock scheduling.
"""
import argparse
from pathlib import Path
import struct
import unicorn as U
from unicorn.arm_const import (
    UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3,
    UC_ARM_REG_R4, UC_ARM_REG_R5, UC_ARM_REG_R6, UC_ARM_REG_R7,
    UC_ARM_REG_R8, UC_ARM_REG_R9, UC_ARM_REG_R10, UC_ARM_REG_R11,
    UC_ARM_REG_SP, UC_ARM_REG_LR, UC_ARM_REG_PC,
)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('image', type=Path)
    args = parser.parse_args()
    data = args.image.read_bytes()
    mu = U.Uc(U.UC_ARCH_ARM, U.UC_MODE_THUMB)
    mu.mem_map(0x88000000, 0x1180000)
    mu.mem_write(0x88000000, data)
    mu.mem_protect(0x88000000, 0x1180000, U.UC_PROT_READ | U.UC_PROT_EXEC)
    mu.mem_map(0x80000000, 0x4000000)
    mu.mem_map(0x70000000, 0xD000)
    fb, stack = 0x82000000, 0x7000C800
    mu.mem_write(fb, b'\x22' * (240 * 320 * 2))
    regs = [UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3]
    saved = [UC_ARM_REG_R4, UC_ARM_REG_R5, UC_ARM_REG_R6, UC_ARM_REG_R7,
             UC_ARM_REG_R8, UC_ARM_REG_R9, UC_ARM_REG_R10, UC_ARM_REG_R11]
    ticks, calls, invalidations = [1000], [], []

    def hook(uc, address, size, _):
        sp = uc.reg_read(UC_ARM_REG_SP)
        assert 0x70000000 <= sp <= stack, 'Stack outside real P_APP budget'
        value = None
        if address == 0x88B0A778:
            calls.append(('dispatch', uc.reg_read(UC_ARM_REG_R0)))
            value = 0x12345678
        elif address == 0x882CE7FA:
            calls.append(('update', uc.reg_read(UC_ARM_REG_R0)))
            value = 25
        elif address == 0x882BAA14:
            arguments = tuple(uc.reg_read(r) for r in regs)
            arguments += struct.unpack('<4I', uc.mem_read(sp, 16))
            calls.append(('lcd', arguments))
            value = 37
        elif address == 0x81010608:
            value = fb
        elif address == 0x8151E24E:
            value = ticks[0]
        elif address == 0x80EAA148:
            arguments = tuple(uc.reg_read(r) for r in regs)
            arguments += struct.unpack('<I', uc.mem_read(sp, 4))
            invalidations.append(arguments)
            value = 0
        if value is not None:
            uc.reg_write(UC_ARM_REG_R0, value)
            uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    mu.hook_add(U.UC_HOOK_CODE, hook)

    def run(offset, expect):
        for i, register in enumerate(regs):
            mu.reg_write(register, 0x10 + i)
        for i, register in enumerate(saved):
            mu.reg_write(register, 0x100 + i)
        mu.reg_write(UC_ARM_REG_SP, stack)
        mu.mem_write(stack, struct.pack('<4I', 0x14, 0x15, 0x16, 0x17))
        site = 0x88000000 + offset
        mu.emu_start(site | 1, site + 4, count=150000)
        assert mu.reg_read(UC_ARM_REG_PC) == site + 4, 'Hook did not return'
        assert mu.reg_read(UC_ARM_REG_R0) == expect, 'Lost stock return value'
        assert mu.reg_read(UC_ARM_REG_SP) == stack, 'Lost caller stack'
        assert all(mu.reg_read(r) == 0x100 + i for i, r in enumerate(saved)), 'Lost saved registers'

    run(0xA6004E, 0x12345678)
    assert calls[-1] == ('dispatch', 0x10)
    for offset in (0x2BAE1C, 0x2BAE30, 0x2BAE86, 0x2BAE9C):
        run(offset, 37)
        assert calls[-1] == ('lcd', tuple(range(0x10, 0x18))), 'Lost stock LCD arguments'
    run(0xA5FFFE, 25)
    frame_a = bytes(mu.mem_read(fb, 240 * 20 * 2))
    ticks[0] = 2200
    run(0xA60064, 25)
    frame_b = bytes(mu.mem_read(fb, 240 * 20 * 2))
    assert frame_a != frame_b, 'Animation did not move with time'
    assert all(rect == (0, 0, 0, 239, 19) for rect in invalidations)
    assert len(invalidations) == 2
    assert bytes(mu.mem_read(fb + 240 * 20 * 2, 240 * 300 * 2)) == b'\x22' * (240 * 300 * 2), 'Drawing escaped its band'
    print('PASS: seven hooks, stock results/arguments, saved registers, RX UserImg, bounded animated frames')
    print('Actual phone boot and animation cadence remain unverified.')


if __name__ == '__main__':
    main()
