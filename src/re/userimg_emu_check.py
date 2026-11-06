#!/usr/bin/env python3
"""Unicorn check of a built UserImg: every patched BL must reach its stock target
through the pass-through blob with LR and r0-r3/SP intact. No device access.
Usage: python3 -I src/re/userimg_emu_check.py IMAGE  (needs unicorn)"""
# Emulate each patched BL in the built image: start at the site in Thumb, stop when PC
# reaches the stock target; check LR = site+4|1 and r0-r3/SP unchanged.
import sys, unicorn as U
from unicorn.arm_const import *
D=open(sys.argv[1],'rb').read()
cases=[(0xa6004e,0x88b0a778),(0xa5fffe,0x882ce7fa),(0xa60064,0x882ce7fa),
       (0x2bae1c,0x882baa14),(0x2bae30,0x882baa14),(0x2bae86,0x882baa14),(0x2bae9c,0x882baa14)]
ok=True
for off,tgt in cases:
    mu=U.Uc(U.UC_ARCH_ARM,U.UC_MODE_THUMB)
    mu.mem_map(0x88000000,0x1180000); mu.mem_write(0x88000000,D)
    mu.mem_map(0x70000000,0x10000)
    regs={UC_ARM_REG_R0:0x11,UC_ARM_REG_R1:0x22,UC_ARM_REG_R2:0x33,UC_ARM_REG_R3:0x44,UC_ARM_REG_SP:0x70008000}
    for r,v in regs.items(): mu.reg_write(r,v)
    site=0x88000000+off
    mu.emu_start(site|1, tgt, count=8)
    pc=mu.reg_read(UC_ARM_REG_PC); lr=mu.reg_read(UC_ARM_REG_LR)
    good = pc==tgt and lr==(site+4)|1 and all(mu.reg_read(r)==v for r,v in regs.items())
    ok&=good
    print(hex(site),'->',hex(pc),'lr',hex(lr),'OK' if good else 'FAIL')
sys.exit(0 if ok else 1)
