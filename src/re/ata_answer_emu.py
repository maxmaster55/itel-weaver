#!/usr/bin/env python3
"""Unicorn regression check for stock incoming-call ATA answering (user.bin + kernel.bin).

    nix develop .#kernel -c python3 src/re/ata_answer_emu.py [-v]

Executes the real stock Thumb code from dump/backup-20261106-093440/user.bin
and dump/hello-20261106-092734/kernel.bin to prove three properties:

  1. Baseline (without mocord's h_mn_can_connect hook): when 0x8174CCF0 returns
     1 (e.g. call-id mismatch or stale GSM state), stock ATA (0x886A70FC)
     formats +CME ERROR: 100 via 0x88B3DFD2(..., 100) and NEVER calls
     MNCALL_ConnectCall (0x8174CE42).
  2. With mocord's h_mn_can_connect hook (returning 0 when MN_CALLS(sim) holds
     an incoming call in state 4): stock ATA calls 0x88B3DFD2(..., 0), calls
     MNCALL_ConnectCall(sim=0, call_id=1, 0) which allocates a 152-byte signal
     and posts MN request 8196 (0x2004, call_id=1) to 0x80FB950C, registers
     expected event 0xA161 (APP_MN_SETUP_COMPLETE_IND), calls ATC voice enable
     0x88BE0F14(0, 1), and calls LAYER1_VOICE_ON (0x817574B0).
  3. Direct !answer fallback: calling MNCALL_ConnectCall(0, 1, 0) directly
     (0x8174CE42) with h_mn_can_connect posts MN request 8196 with call_id=1
     and returns 0.
"""
import os
import struct
import sys

import unicorn as U
from unicorn.arm_const import *

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
KERNEL = os.path.join(ROOT, "dump", "hello-20261106-092734", "kernel.bin")
USER = os.path.join(ROOT, "dump", "backup-20261106-093440", "user.bin")
KBASE = 0x80E65E00
UBASE = 0x88000000

# Stock code addresses (verified from user.bin + kernel.bin disassembly)
ATA_HANDLER = 0x886A70FC
ATC_BUILD_RESP = 0x88B3DFD2
ATC_ADD_EXP_EV = 0x88B3C37E
ATC_VOICE_CTL = 0x88BE0F14
ATC_FIND_ACTIVE = 0x88BE344C
ATC_FIND_INCOMING = 0x88BE1F46
ATC_FIND_SLOT = 0x8860957A
MN_CAN_CONNECT = 0x8174CCF0
MN_CONNECT_CALL = 0x8174CE42
LAYER1_VOICE_ON = 0x817574B0
SCI_ALLOC_SIG = 0x81518B46
MN_SEND_APP = 0x80FB950C

# Stock RAM addresses (from ATA literal pool 0x886A7410..0x886A7460 + kernel.bin)
ATC_CALLS = 0x81E5DA2C          # per-SIM stride 5256, entry stride 744
ATC_CALL_STRIDE = 744
ATC_CUR_SIM = 0x81C37898        # uint32 current SIM (0 or 1)
ATC_MODE_BASE = 0x81C446AB - 15 # r9 in ATA: [r9 + 0x3c] = call mode (1/2/3)
ATC_LOG_LVL = 0x81C8E428
ATC_VOICE_FLAG = 0x81C44432
MN_CALLS_PTR = 0x81C3A9A8       # MN_CALLS(sim) table pointer (7 x 304 bytes)
MN_CALL_SIZE = 304
MN_SIM_STATE_PTR = 0x81C3A9B0   # [r0 + 0x11b1] == 0x80 in GSM mode

VERBOSE = "-v" in sys.argv
DONE_LR = 0x7000FFF0


class AtaRig:
    def __init__(self, *, hook_can_connect: bool, mn_call_id: int, atc_call_id: int):
        self.hook_can_connect = hook_can_connect
        self.mu = mu = U.Uc(U.UC_ARCH_ARM, U.UC_MODE_THUMB)
        mu.mem_map(0x80000000, 0x4000000)
        k = open(KERNEL, "rb").read()
        mu.mem_write(KBASE, k[:0x81B00000 - KBASE])
        mu.mem_map(UBASE, 0x1180000)
        mu.mem_write(UBASE, open(USER, "rb").read())
        mu.mem_map(0x70000000, 0x20000)

        self.stack_top = 0x7000C800
        self.alloc_ptr = 0x82400000
        self.atc_cfg = 0x82500000
        self.mn_calls_buf = 0x82600000
        self.mn_sim_state_buf = 0x82610000

        # Current SIM = 0; log level = 0 (quiet); ATC mode = 3 (allow voice)
        mu.mem_write(ATC_CUR_SIM, struct.pack("<I", 0))
        mu.mem_write(ATC_LOG_LVL, b"\x00")
        mu.mem_write(ATC_MODE_BASE + 0x3C, struct.pack("<I", 3))
        mu.mem_write(ATC_VOICE_FLAG, b"\x00")

        # Populate ATC_CALLS(0): 1 incoming call at slot 0 with call_id = atc_call_id
        # Entry offsets verified in ATA disassembly:
        #   +0: count (table header byte), +5: call_id, +8: state (3=incoming),
        #   +0x44: call type (0=voice), +0x52: voice_on flag (1)
        mu.mem_write(ATC_CALLS + 0, bytes([1]))
        mu.mem_write(ATC_CALLS + 5, bytes([atc_call_id]))
        mu.mem_write(ATC_CALLS + 8, struct.pack("<I", 3))
        mu.mem_write(ATC_CALLS + 0x44, struct.pack("<I", 0))
        mu.mem_write(ATC_CALLS + 0x52, bytes([1]))

        # Populate MN_CALLS(0): slot 1 in state 4 (MN_CALL_MT) with call_id = mn_call_id
        mu.mem_write(MN_CALLS_PTR, struct.pack("<I", self.mn_calls_buf))
        slot = self.mn_calls_buf + 1 * MN_CALL_SIZE
        mu.mem_write(slot + 16, struct.pack("<I", 4))
        mu.mem_write(slot + 33, bytes([mn_call_id]))

        # GSM mode flag [MN_SIM_STATE(0) + 0x11b1] = 0x80
        mu.mem_write(MN_SIM_STATE_PTR, struct.pack("<I", self.mn_sim_state_buf))
        mu.mem_write(self.mn_sim_state_buf + 0x11B1, bytes([0x80]))

        self.events = []
        self.unmapped = []
        mu.hook_add(U.UC_HOOK_CODE, self._code)
        mu.hook_add(U.UC_HOOK_MEM_UNMAPPED, self._unmapped)

    def _ret(self, uc, r0=0):
        uc.reg_write(UC_ARM_REG_R0, r0 & 0xFFFFFFFF)
        uc.reg_write(UC_ARM_REG_PC, uc.reg_read(UC_ARM_REG_LR))

    def _unmapped(self, uc, access, address, size, value, _):
        self.unmapped.append((uc.reg_read(UC_ARM_REG_PC), address))
        uc.mem_map(address & ~0xFFF, 0x1000)
        return True

    def _h_mn_can_connect(self, uc):
        sim = uc.reg_read(UC_ARM_REG_R0)
        cid = uc.reg_read(UC_ARM_REG_R1)
        calls = struct.unpack("<I", uc.mem_read(MN_CALLS_PTR + 4 * sim, 4))[0]
        if cid < 7 and 0x80000000 <= calls < 0x84000000:
            for i in range(7):
                e = calls + i * MN_CALL_SIZE
                st = struct.unpack("<I", uc.mem_read(e + 16, 4))[0]
                if st == 4:
                    return 0
        return 1

    def _code(self, uc, addr, size, _):
        # Record key calls and stub side-effecting kernel/ATC helpers while
        # letting ATA_HANDLER, MN_CAN_CONNECT (baseline), and MN_CONNECT_CALL
        # execute their real Thumb instructions.
        if addr == MN_CAN_CONNECT:
            r0, r1 = uc.reg_read(UC_ARM_REG_R0), uc.reg_read(UC_ARM_REG_R1)
            self.events.append(("mn_can_connect", r0, r1))
            if self.hook_can_connect:
                self._ret(uc, self._h_mn_can_connect(uc))
                return
        elif addr == MN_CONNECT_CALL:
            r0, r1, r2 = uc.reg_read(UC_ARM_REG_R0), uc.reg_read(UC_ARM_REG_R1), uc.reg_read(UC_ARM_REG_R2)
            self.events.append(("mn_connect_call", r0, r1, r2))
        elif addr == ATC_BUILD_RESP:
            r0, r1, r2 = uc.reg_read(UC_ARM_REG_R0), uc.reg_read(UC_ARM_REG_R1), uc.reg_read(UC_ARM_REG_R2)
            self.events.append(("atc_build_resp", r0, r1, r2))
            self._ret(uc, 0)
        elif addr == ATC_ADD_EXP_EV:
            r0, r1, r2, r3 = (uc.reg_read(r) for r in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3))
            self.events.append(("atc_add_exp_ev", r0, r2, r3))
            self._ret(uc, 0)
        elif addr == ATC_VOICE_CTL:
            r0, r1 = uc.reg_read(UC_ARM_REG_R0), uc.reg_read(UC_ARM_REG_R1)
            self.events.append(("atc_voice_ctl", r0, r1))
            self._ret(uc, 0)
        elif addr == LAYER1_VOICE_ON:
            self.events.append(("layer1_voice_on",))
            self._ret(uc, 0)
        elif addr == SCI_ALLOC_SIG:
            sz = uc.reg_read(UC_ARM_REG_R0)
            p = self.alloc_ptr
            self.alloc_ptr += (sz + 15) & ~15
            self.events.append(("sci_alloc_sig", sz, p))
            self._ret(uc, p)
        elif addr == MN_SEND_APP:
            sim = uc.reg_read(UC_ARM_REG_R0)
            req = uc.reg_read(UC_ARM_REG_R1)
            msg = uc.reg_read(UC_ARM_REG_R2)
            cid = uc.mem_read(msg + 8, 1)[0]
            self.events.append(("mn_send_app", sim, req, cid))
            self._ret(uc, 0)
        elif addr == 0x815552A0:
            # IMS/VoLTE active check inside stock 0x8174CCF0 -> 0 (GSM CS call)
            self._ret(uc, 0)
        elif addr in (0x880D9E20, 0x880D9E28, 0x880D9F38, 0x880D9F40, 0x880D9E00, 0x81519B5C):
            # Trace/logging/status query veneers called by ATA
            self._ret(uc, 0)

    def call_thumb(self, fn, r0=0, r1=0, r2=0, max_insns=20000):
        mu = self.mu
        mu.reg_write(UC_ARM_REG_SP, self.stack_top)
        mu.reg_write(UC_ARM_REG_LR, DONE_LR | 1)
        mu.reg_write(UC_ARM_REG_R0, r0)
        mu.reg_write(UC_ARM_REG_R1, r1)
        mu.reg_write(UC_ARM_REG_R2, r2)
        mu.emu_start(fn | 1, DONE_LR, count=max_insns)
        return mu.reg_read(UC_ARM_REG_R0)


def main():
    # Case 1: Baseline (stock 0x8174CCF0 without mocord hook) with call-id
    # mismatch between ATC (id=1) and MN (id=2 -> stock 0x8174CCF0 returns 1).
    # Proves ATA aborts with +CME ERROR: 100 and never calls MNCALL_ConnectCall.
    rig1 = AtaRig(hook_can_connect=False, mn_call_id=2, atc_call_id=1)
    rig1.call_thumb(ATA_HANDLER, rig1.atc_cfg)
    if VERBOSE:
        print("case1 events:", rig1.events)
    assert any(e[0] == "atc_build_resp" and e[3] == 100 for e in rig1.events), rig1.events
    assert not any(e[0] == "mn_connect_call" for e in rig1.events), rig1.events
    assert not any(e[0] == "mn_send_app" for e in rig1.events), rig1.events
    print("PASS case 1: baseline ATA without hook fails with +CME ERROR: 100 and skips MNCALL_ConnectCall")

    # Case 2: With mocord's h_mn_can_connect hook under the exact same state.
    # Proves ATA sends OK, calls MNCALL_ConnectCall(0, 1, 0) -> MN request 8196,
    # registers expected event 0xA161, calls ATC voice enable (0, 1) and LAYER1_VOICE_ON.
    rig2 = AtaRig(hook_can_connect=True, mn_call_id=2, atc_call_id=1)
    rig2.call_thumb(ATA_HANDLER, rig2.atc_cfg)
    if VERBOSE:
        print("case2 events:", rig2.events)
    assert any(e[0] == "atc_build_resp" and e[3] == 0 for e in rig2.events), rig2.events
    assert not any(e[0] == "atc_build_resp" and e[3] == 100 for e in rig2.events), rig2.events
    assert ("mn_connect_call", 0, 1, 0) in rig2.events, rig2.events
    assert ("mn_send_app", 0, 8196, 1) in rig2.events, rig2.events
    assert any(e[0] == "atc_add_exp_ev" and e[2] == 0xA161 for e in rig2.events), rig2.events
    assert ("atc_voice_ctl", 0, 1) in rig2.events, rig2.events
    assert ("layer1_voice_on",) in rig2.events, rig2.events
    print("PASS case 2: hooked ATA calls MNCALL_ConnectCall -> MN req 8196 + 0xA161 + voice_ctl + LAYER1_VOICE_ON")

    # Case 3: Direct !answer fallback calling MNCALL_ConnectCall(0, 1, 0).
    rig3 = AtaRig(hook_can_connect=True, mn_call_id=2, atc_call_id=1)
    rc = rig3.call_thumb(MN_CONNECT_CALL, 0, 1, 0)
    if VERBOSE:
        print("case3 rc:", rc, "events:", rig3.events)
    assert rc == 0, f"MNCALL_ConnectCall returned {rc}"
    assert ("mn_send_app", 0, 8196, 1) in rig3.events, rig3.events
    print("PASS case 3: direct MNCALL_ConnectCall (!answer fallback) posts MN req 8196 (call_id=1) and returns 0")


if __name__ == "__main__":
    main()
