#!/usr/bin/env python3
"""End-to-end call check of the hosted WeaverOS image, on the PC (docs/calls-and-sms.md).

    nix develop .#kernel -c python3 src/re/userimg_calls_emu.py \\
        /mnt/data/agent-scratch/weaveros-userimg-host/user-host.bin [-v]

Runs the built UserImg (stock code + the WeaverOS blob) and the phone's
kernel image under Unicorn. Keys go in through the patched stock hook, the
way the keypad task delivers them; WeaverOS's Rust shell handles them and
calls the real stock call app (ccapp.c), which runs too. Only the kernel is
replaced: its modem requests are recorded and answered with 0, and the
modem's answers (the APP_MN_* signals) are injected by this script.

So this proves the whole path on the application processor:
  key press -> WeaverOS -> stock call app -> the modem request, with the
  right SIM, call id, cause and DTMF key,
and the way back: modem signal -> WeaverOS call screens, including the case
where WeaverOS never sees the signal. It cannot prove the radio, the audio
path or the ringtone: those need the phone.
"""
import os
import struct
import sys

import unicorn as U
from unicorn.arm_const import *

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
KERNEL = os.path.join(ROOT, "dump", "hello-20261106-092734", "kernel.bin")
KBASE = 0x80E65E00

HOOK_SIGNAL, HOOK_UPDATE = 0x88A6004E, 0x88A60064      # patched BLs into the blob
STOCK_DISPATCH, STOCK_UPDATE, STOCK_LCD, STOCK_BLEND = 0x88B0A778, 0x882CE7FA, 0x882BAA14, 0x88AF6BA4
CC_HANDLE_PS_MSG = 0x880E467C                           # stock MMICC_HandlePsMsg(app, id, sig)
CC_STATE = 0x880E24BA
CC_CTX, PENDING_SETUP, DIAL_METHOD = 0x81CEC214, 0x81CEDCF4, 0x81C24310
PLMN_TABLE, SIM_PRESENT, PS_READY, SIM_OK_STATE = 0x81CEE334, 0x81C24417, 0x81C24427, 0x81C24468
K_MAKE_CALL, K_CONNECT, K_RELEASE = 0x8174C634, 0x8174CE42, 0x8174CE88
K_DTMF_START, K_DTMF_STOP = 0x8174D1A2, 0x8174D230
# Pure kernel helpers that must really run (memcpy, memset, strlen, strncmp).
PASS_THROUGH = {0x81519A80, 0x81523B36, 0x815227D8, 0x81523AFC, 0x81948CA0, 0x812A52A4, 0x81516954}
SIG = {"CALL_START_IND": 0xA15F, "ALERTING_IND": 0xA160, "SETUP_COMPLETE_IND": 0xA161,
       "SETUP_COMPLETE_CNF": 0xA162, "DISCONNECTED_IND": 0xA163, "SETUP_IND": 0xA165}
KEY_CALL, KEY_SOFT_R, KEY_END = 0x01, 0x09, 0x8000
VERBOSE = "-v" in sys.argv


class Phone:
    def __init__(self, image):
        self.mu = mu = U.Uc(U.UC_ARCH_ARM, U.UC_MODE_THUMB)
        mu.mem_map(0x80000000, 0x4000000)
        k = open(KERNEL, "rb").read()
        mu.mem_write(KBASE, k[:0x81B00000 - KBASE])          # kernel code only; its RAM stays zero
        mu.mem_map(0x88000000, 0x1180000)
        data = bytearray(open(image, "rb").read())
        for ea in (STOCK_DISPATCH, STOCK_UPDATE, STOCK_LCD, STOCK_BLEND):
            data[ea - 0x88000000:ea - 0x88000000 + 2] = b"\x70\x47"   # bx lr: this script plays them
        mu.mem_write(0x88000000, bytes(data))
        for base in (0x20200000, 0x20800000, 0x20A00000, 0x20E00000, 0x21500000, 0x402E0000,
                     0x40600000, 0x70B00000, 0x71300000):
            mu.mem_map(base, 0x10000)
        mu.mem_write(0x70B00028, struct.pack("<I", 1 << 8))  # SPI and LCDC "done" bits
        mu.mem_write(0x70B00034, struct.pack("<I", 1 << 7))
        mu.mem_write(0x2080011C, struct.pack("<I", 1))
        mu.mem_write(0x20E00000, struct.pack("<I", 0x810))   # AHB_EB: LCDC and USB clocks on
        mu.mem_write(0x402E0134, struct.pack("<I", 0x200))   # APB: SPI1 clock on
        self.stack_top = 0x7000C800
        mu.mem_map(0x70000000, 0x20000)
        mu.reg_write(UC_ARM_REG_C1_C0_2, 0x00F00000)
        mu.reg_write(UC_ARM_REG_FPEXC, 0x40000000)
        self.tx = tx = 0x81C50000                             # T_P_APP's thread block
        mu.mem_write(0x81C21F78, struct.pack("<I", tx))
        mu.mem_write(tx - 8, struct.pack("<II", 0x20021201, 21))
        mu.mem_write(tx + 100, struct.pack("<I", 0x81C58000))
        self.lcd_raw = 0x82300004
        mu.mem_write(0x81C20038, struct.pack("<I", self.lcd_raw))
        mu.mem_write(0x81C903D4, struct.pack("<I", 0x42595445))
        mu.mem_write(0x81C903D4 + 8, struct.pack("<I", 8 << 20))
        mu.mem_write(0x81C24334, struct.pack("<I", 0x83F00000))
        # Stock state as its own start-up leaves it: no call, nothing pending.
        mu.mem_write(CC_CTX + 5, b"\xff")
        mu.mem_write(PENDING_SETUP + 0x10, b"\xff")
        self.pool = 0x82400000
        self.tick = 31000
        self.ticks_read = 0
        self.tick_timer = None                                # WeaverOS's 40 ms frame timer
        self.posted = None
        self.requests = []                                    # modem requests: (addr, r0..r3)
        self.prev = 0
        self.fault = None
        self.strays = []
        mu.hook_add(U.UC_HOOK_CODE, self._code)
        # Stock reads through pointers its (not emulated) start-up would have
        # set: give such pages zeros instead of stopping.
        mu.hook_add(U.UC_HOOK_MEM_UNMAPPED, self._unmapped)

    def _unmapped(self, uc, access, address, size, value, _):
        self.strays.append((uc.reg_read(UC_ARM_REG_PC), address))
        uc.mem_map(address & ~0xFFF, 0x1000)
        return True

    def sim_ready(self, yes=True):
        mu = self.mu
        mu.mem_write(PLMN_TABLE + 0x10, struct.pack("<I", 1 if yes else 0))
        mu.mem_write(SIM_PRESENT, b"\x01" if yes else b"\x00")
        mu.mem_write(PS_READY, b"\x01" if yes else b"\x00")
        mu.mem_write(SIM_OK_STATE, struct.pack("<I", 2 if yes else 0))

    def _ret(self, uc, r0):
        uc.reg_write(UC_ARM_REG_R0, r0)
        lr = uc.reg_read(UC_ARM_REG_LR)
        uc.reg_write(UC_ARM_REG_PC, lr)

    def _code(self, uc, address, size, _):
        prev, self.prev = self.prev, address
        if not 0x80E00000 <= address < 0x81C00000:
            return
        if 0x80E00000 <= prev < 0x81C00000:
            return                                            # inside a helper that really runs
        if address in PASS_THROUGH:
            return
        r = [uc.reg_read(x) for x in (UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3)]
        self.prev = 0
        if address in (0x8151E878, 0x8151EA6C):               # SCI_ALLOC_APP, zeroing twin
            a = ((self.pool + 7) & ~7) + 4
            self.pool = a + r[0] + 40
            uc.mem_write(a, b"\0" * r[0])
            return self._ret(uc, a)
        if address == 0x8151E24E:                             # SCI_GetTickCount
            # Time must pass inside busy-waits, but slowly: at 1 ms per read
            # the screen timeout (30 s) would end up inside the test.
            self.ticks_read += 1
            if self.ticks_read % 16 == 0:
                self.tick += 1
            return self._ret(uc, self.tick & 0xFFFFFFFF)
        if address == 0x81010608:                             # LCD_GetMainBuffer
            return self._ret(uc, (self.lcd_raw + 255) & ~255)
        if address == 0x8151CFAE:                             # SCI_CreatePeriodTimer(name, cb, param, ms, auto)
            name = bytes(uc.mem_read(r[0], 8))
            if name.startswith(b"wos-tick"):
                self.tick_timer = (r[1], r[2])
            return self._ret(uc, 0x83F10000)
        if address == 0x8151AD70:                             # SCI_SendSignal(sig, task)
            self.posted = r[0]
            return self._ret(uc, 0)
        if 0x8174B000 <= address < 0x81750000:                # MN call requests
            self.requests.append((address, r))
        return self._ret(uc, 0)

    def run(self, entry, *args):
        mu = self.mu
        sp = self.stack_top - 0x40
        mu.mem_write(sp, b"".join(struct.pack("<I", a) for a in args[4:]) + b"\0" * 16)
        for reg, a in zip((UC_ARM_REG_R0, UC_ARM_REG_R1, UC_ARM_REG_R2, UC_ARM_REG_R3), args):
            mu.reg_write(reg, a)
        stop = 0x7001F000
        mu.mem_write(stop, b"\x00\xbf\x00\xbf")
        mu.reg_write(UC_ARM_REG_SP, sp)
        mu.reg_write(UC_ARM_REG_LR, stop | 1)
        self.prev = 0
        try:
            mu.emu_start(entry | 1, stop, count=200_000_000)
        except U.UcError as e:
            self.fault = "%s at pc=%#x" % (e, mu.reg_read(UC_ARM_REG_PC))
            raise SystemExit("emulation fault: " + self.fault)
        return mu.reg_read(UC_ARM_REG_R0)

    def call_site(self, site, r0):
        """Run one patched stock BL (4 bytes) with r0, as stock would."""
        mu = self.mu
        mu.reg_write(UC_ARM_REG_SP, self.stack_top - 0x40)
        mu.reg_write(UC_ARM_REG_R0, r0)
        mu.reg_write(UC_ARM_REG_LR, (site + 4) | 1)
        self.prev = 0
        try:
            mu.emu_start(site | 1, site + 4, count=400_000_000)
        except U.UcError as e:
            raise SystemExit("emulation fault: %s at pc=%#x" % (e, mu.reg_read(UC_ARM_REG_PC)))

    def frames(self, ms, step=40):
        """Let time pass. The kernel's period timer is not emulated, so its
        callback (host.c tick_cb, which posts the frame tick to T_P_APP) is
        run from here, and the posted signal is delivered through the hook."""
        for _ in range(max(1, ms // step)):
            self.tick += step
            if self.tick_timer:
                self.run(self.tick_timer[0], self.tick_timer[1])
                if self.posted:
                    self.mu.mem_write(0x7000F000, struct.pack("<I", self.posted))
                    self.posted = None
                    self.call_site(HOOK_SIGNAL, 0x7000F000)
            self.call_site(HOOK_UPDATE, 0)

    def _post(self, sig_bytes):
        sig, sigp = 0x70010000, 0x7000F000
        self.mu.mem_write(sig, sig_bytes)
        self.mu.mem_write(sigp, struct.pack("<I", sig))
        self.call_site(HOOK_SIGNAL, sigp)
        return sig

    def key(self, k):
        for code in (0x201, 0x202):
            self._post(struct.pack("<HHIIII", code, 20, 0, 0, 2, k))
            self.tick += 60
            self.call_site(HOOK_UPDATE, 0)

    def signal(self, name, fields=(), to_weaveros=True, to_stock=True):
        """A modem signal to T_P_APP: WeaverOS's hook sees it first, then
        stock's call app handles it (the hook forwards it on the phone)."""
        sig = bytearray(0x400)
        struct.pack_into("<HH", sig, 0, SIG[name], 0x400)
        struct.pack_into("<I", sig, 12, 7)                    # sender: not the keypad
        for off, val in [(0x10, b"\x01"), (0x74, struct.pack("<I", 0))] + list(fields):
            sig[off:off + len(val)] = val
        addr = 0x70010000
        if to_weaveros:
            addr = self._post(bytes(sig))
        else:
            self.mu.mem_write(addr, bytes(sig))
        if to_stock:
            self.run(CC_HANDLE_PS_MSG, 0x81E3AE68, SIG[name], addr)

    def stock_state(self):
        return self.run(CC_STATE)

    def take(self, target):
        got = [r for a, r in self.requests if a == target]
        self.requests = []
        return got

    def log_lines(self):
        """WeaverOS's own log lines, read out of the debug log ring in the
        emulated heap (the text `itel-debug log` shows on the phone)."""
        import re
        heap = bytes(self.mu.mem_read(0x82400000, self.pool - 0x82400000 + 0x1000))
        return [m.group().decode() for m in re.finditer(rb"WeaverOS: [\x20-\x7e]{3,80}", heap)]


INCOMING = [(0x11, b"\x01"), (0x24, b"\x05"), (0x26, bytes.fromhex("1032547698")),
            (0x80, struct.pack("<I", 1))]
results = []


def check(what, ok, detail=""):
    results.append(bool(ok))
    print("%s  %s%s" % ("PASS" if ok else "FAIL", what, ("  [%s]" % detail) if detail and (not ok or VERBOSE) else ""))


def main():
    images = [a for a in sys.argv[1:] if not a.startswith("-")]
    if len(images) != 1:
        raise SystemExit(__doc__)
    p = Phone(images[0])
    p.sim_ready()
    for _ in range(5):                                        # take-over steps (host.c)
        p.tick += 1000
        p.call_site(HOOK_UPDATE, 0)
    p.frames(4000, 100)                                       # boot animation
    slot = struct.unpack("<I", p.mu.mem_read(p.tx + 100, 4))[0]
    step, _, to_stock = struct.unpack("<III", p.mu.mem_read(slot + 12, 12))
    check("WeaverOS is live on the stock kernel", step >= 2 and not to_stock, "step %d to_stock %d" % (step, to_stock))
    check("its 40 ms frame timer is registered with the kernel", p.tick_timer is not None)
    p.requests = []

    # 1. incoming call, answered, DTMF, hung up
    p.signal("SETUP_IND", INCOMING)
    p.frames(400)
    check("incoming: stock's call table says incoming", p.stock_state() == 4)
    p.key(KEY_CALL)
    r = p.take(K_CONNECT)
    check("green key answers: modem connect(SIM 1, call 1)", len(r) == 1 and r[0][:3] == [0, 1, 0], str(r))
    p.signal("SETUP_COMPLETE_IND")
    p.frames(400)
    check("connected: stock's call table says active", p.stock_state() == 3)
    p.key(0x35)
    a = [(a_, r_) for a_, r_ in p.requests if a_ in (K_DTMF_START, K_DTMF_STOP)]
    check("digit 5 in the call: modem DTMF start('5', call 1) then stop",
          len(a) == 2 and a[0][0] == K_DTMF_START and a[0][1][:3] == [0, 0x35, 1] and a[1][0] == K_DTMF_STOP, str(a))
    p.requests = []
    p.key(KEY_SOFT_R)
    r = p.take(K_RELEASE)
    check("right soft key ends the call: modem release(SIM 1, call 1, cause 16)",
          len(r) == 1 and r[0][:3] == [0, 1, 16], str(r))
    p.signal("DISCONNECTED_IND")
    p.frames(400)
    check("released: stock's call table is empty", p.stock_state() == 0)

    # 2. incoming call rejected
    p.frames(5000, 100)
    p.signal("SETUP_IND", INCOMING)
    p.frames(400)
    p.requests = []
    p.key(KEY_SOFT_R)
    r = p.take(K_RELEASE)
    check("right soft key rejects a ringing call: modem release(cause 17, busy)",
          len(r) == 1 and r[0][:3] == [0, 1, 17], str(r))
    p.signal("DISCONNECTED_IND")
    p.frames(400)

    # 3. the signal never reaches WeaverOS (wrong id, lost): stock's call table
    #    decides. (More than 1 s after the last call ended: for that long
    #    WeaverOS does not start a ringing screen from the table.)
    p.frames(6000, 100)
    p.signal("SETUP_IND", INCOMING, to_weaveros=False)
    p.frames(1500)
    p.requests = []
    p.key(KEY_CALL)
    r = p.take(K_CONNECT)
    check("an incoming call WeaverOS got no signal for still rings and is answered",
          len(r) == 1 and r[0][:3] == [0, 1, 0], str(r))
    p.signal("SETUP_COMPLETE_IND", to_weaveros=False)
    p.frames(600)
    p.requests = []
    p.key(KEY_SOFT_R)
    r = p.take(K_RELEASE)
    check("...and a connect WeaverOS got no signal for is hung up as an active call (cause 16)",
          len(r) == 1 and r[0][:3] == [0, 1, 16], str(r))
    p.signal("DISCONNECTED_IND", to_weaveros=False)
    p.frames(6000, 100)                                       # > the 4 s grace

    # 4. outgoing call from the keypad
    p.requests = []
    for d in "0123456789":
        p.key(ord(d))
    p.key(KEY_CALL)
    r = p.take(K_MAKE_CALL)
    dm = struct.unpack("<I", p.mu.mem_read(DIAL_METHOD, 4))[0]
    check("digits + green key dial: modem originate on SIM 1, marked as an MMI call",
          len(r) == 1 and r[0][0] == 0 and dm == 1, "%s s_dial_method %d" % (r, dm))
    if r:
        # third argument: the called number, BCD digits after a 16-byte header
        bcd = bytes(p.mu.mem_read(r[0][2], 32))
        want = bytes.fromhex("1032547698")
        check("the number reaches the modem as dialled (BCD 0123456789)", want in bcd, bcd.hex())
    p.signal("CALL_START_IND")
    p.signal("ALERTING_IND")
    p.frames(400)
    check("dialling: stock's call table says outgoing", p.stock_state() == 2)
    p.signal("SETUP_COMPLETE_CNF")
    p.frames(400)
    check("answered by the other side: stock's call table says active", p.stock_state() == 3)
    p.requests = []
    p.key(KEY_SOFT_R)
    r = p.take(K_RELEASE)
    check("hang up of the outgoing call: modem release(cause 16)", len(r) == 1 and r[0][:3] == [0, 1, 16], str(r))
    p.signal("DISCONNECTED_IND")
    p.frames(400)

    # 5. no usable SIM: stock refuses, WeaverOS must not stay "dialling"
    p.frames(1000, 100)
    p.sim_ready(False)
    p.frames(1500, 100)
    p.requests = []
    for d in "0102":
        p.key(ord(d))
    p.key(KEY_CALL)
    check("dial without a usable SIM: nothing is sent to the modem", not p.take(K_MAKE_CALL))
    p.sim_ready(True)
    p.frames(2000, 100)
    p.requests = []
    for d in "0102":
        p.key(ord(d))
    p.key(KEY_CALL)
    r = p.take(K_MAKE_CALL)
    check("...and the next dial with a SIM goes out (no stale call state)", len(r) == 1, str(r))

    bad = results.count(False)
    if bad or VERBOSE:
        print("WeaverOS log (as itel-debug log would show it):")
        for line in p.log_lines()[-40:]:
            print("   " + line)
    print("%d checks, %d failed" % (len(results), bad))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
