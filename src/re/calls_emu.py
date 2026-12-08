#!/usr/bin/env python3
"""Run the stock call app (ccapp.c in the phone's UserImg) under Unicorn and
check every fact the hosted WeaverOS call path relies on (docs/calls-and-sms.md). Never
touches the phone; reads dump/backup-*/user.bin and dump/hello-*/kernel.bin.

    nix develop .#kernel -c python3 src/re/calls_emu.py [-v]

The real stock code runs: the call-signal dispatcher, answer, hang up, DTMF
and dial. Kernel imports are stubbed (they return 0) except the pure memory
helpers, so what is proven is the call app's own logic: which signal sets
which call state, what each API returns, and which modem request it queues
with which arguments. The modem itself and the audio path are not emulated.
"""
import os
import re
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import svc_lib as L  # noqa: E402
import svc_emu as E  # noqa: E402
from unicorn import UC_HOOK_CODE  # noqa: E402
from unicorn.arm_const import UC_ARM_REG_R0  # noqa: E402

FW_MAP = os.path.join(os.path.dirname(os.path.dirname(HERE)), "os", "userimg", "src", "fw",
                      "it9220-ls2404-20240815.h")

# Stock facts used below (all for the phone's own image pair).
DISPATCH = 0x880E467C        # MMICC_HandlePsMsg(app, msg_id, sig)
CC_CTX = 0x81CEC214          # s_call_context: +4 calls, +5 current index
DIAL_METHOD = 0x81C24310     # s_dial_method: 1 while an MMI dial is pending
PLMN_TABLE = 0x81CEE334      # 0x20 per SIM, plmn_status at +0x10
SIM_PRESENT = 0x81C24417     # byte per SIM
PS_READY = 0x81C24427        # byte per SIM
PENDING_SETUP = 0x81CEDCF4   # stock's copy of the last SETUP_IND; call_id 0xff = none
SIM_OK_STATE = 0x81C24468    # u32 per SIM, 2 = usable (read by FW_PHONE_SIM_OK)
K_MAKE_CALL = 0x8174C635     # kernel MN: originate
K_CONNECT = 0x8174CE43       # kernel MN: answer (sim, call_id, 0)
K_RELEASE = 0x8174CE89       # kernel MN: release (sim, call_id, cause, 0)
K_DTMF_START = 0x8174D1A3    # kernel MN: (sim, key, call_id, 0, 0, 0)
K_DTMF_STOP = 0x8174D231     # kernel MN: (sim, call_id)
# Pure helpers that must really run (memcpy, memset, strlen): the call app
# copies the signal before it parses it.
PASS_THROUGH = {0x81519A80, 0x81523B37, 0x815227D8, 0x81523AFD, 0x81948CA0, 0x812A52A5, 0x81516955}
K_ALLOC = (0x8151E879, 0x8151EA6D)   # SCI_ALLOC_APP and its zeroing twin: (size, pool, file, line)
ARENA = 0x61000000
TRACES = (0x81523193, 0x81523069, 0x815234DD)

SIG = {"CALL_START_IND": 0xA15F, "ALERTING_IND": 0xA160, "SETUP_COMPLETE_IND": 0xA161,
       "SETUP_COMPLETE_CNF": 0xA162, "DISCONNECTED_IND": 0xA163, "ERR_IND": 0xA164,
       "SETUP_IND": 0xA165}


def fw(name):
    m = re.search(r"^#define\s+%s\s+(0x[0-9a-fA-F]+|\d+)u?\b" % name, open(FW_MAP).read(), re.M)
    if not m:
        raise SystemExit("firmware map has no " + name)
    return int(m.group(1), 0)


class Phone:
    def __init__(self):
        self.e = e = E.Emu()
        self.mu = e.mu
        e.ven = {a for a in L.VEN if L.VEN[a] not in PASS_THROUGH}
        self.mu.mem_write(CC_CTX + 5, b"\xff")          # no current call, as after stock's init
        self.mu.mem_write(PENDING_SETUP + 0x10, b"\xff")  # no incoming call being set up
        self.kernel = []
        # The harness answers every kernel import with 0. An allocation must
        # give memory instead (zeroed), or stock would write through NULL.
        self.mu.mem_map(ARENA, 0x400000)
        self.arena = ARENA
        self.alloc_ven = {a for a in L.VEN if L.VEN[a] in K_ALLOC}
        self.mu.hook_add(UC_HOOK_CODE, self._alloc)

    def _alloc(self, mu, addr, size, ud):
        if addr in self.alloc_ven and self.e.calls and self.e.calls[-1][0] == addr:
            n = (self.e.calls[-1][2][0] + 15) & ~15
            mu.reg_write(UC_ARM_REG_R0, self.arena)
            self.arena += n

    def call(self, fn, *args):
        self.e.err = None
        cs = self.e.run(fn & ~1, args, limit=600000)
        self.kernel = [(c[1], c[2], c[3]) for c in cs if c[1] not in TRACES]
        self.traces = [E.trace_str(c) for c in cs if c[1] in TRACES]
        if self.e.err:
            raise SystemExit("emulation fault in %#x: %s" % (fn, self.e.err))
        return self.mu.reg_read(UC_ARM_REG_R0)

    def state(self):
        return self.call(fw("FW_CC_CALL_STATE"))

    def signal(self, name, fields=()):
        self.e.hp = E.HEAP
        sig = bytearray(0x400)
        struct.pack_into("<HH", sig, 0, SIG[name], 0x400)
        for off, val in [(0x10, b"\x01"), (0x74, struct.pack("<I", 0))] + list(fields):
            sig[off:off + len(val)] = val                 # call_id 1, SIM 1
        return self.call(DISPATCH, 0x81E3AE68, SIG[name], self.e.alloc(bytes(sig)))

    def kcalls(self, target):
        return [c for c in self.kernel if c[0] == target]

    def u32(self, addr):
        return struct.unpack("<I", self.mu.mem_read(addr, 4))[0]


# An incoming call from 0123456789: number present, 5 BCD bytes, call_form 1.
INCOMING = [(0x11, b"\x01"), (0x24, b"\x05"), (0x26, bytes.fromhex("1032547698")),
            (0x80, struct.pack("<I", 1))]

results = []


def ready_phone():
    """A phone whose SIM 1 is read and in service, as stock's phone app
    leaves its state after registration."""
    p = Phone()
    p.mu.mem_write(PLMN_TABLE + 0x10, struct.pack("<I", 1))
    p.mu.mem_write(SIM_PRESENT, b"\x01")
    p.mu.mem_write(PS_READY, b"\x01")
    p.mu.mem_write(SIM_OK_STATE, struct.pack("<I", 2))
    return p


def check(what, ok, detail=""):
    results.append(ok)
    print("%s  %s%s" % ("PASS" if ok else "FAIL", what, ("  [" + detail + "]") if detail and (not ok or VERBOSE) else ""))


VERBOSE = "-v" in sys.argv


def main():
    st = {n: fw("FW_CC_STATE_" + n) for n in ("OUTGOING", "ACTIVE", "INCOMING")}

    # --- outgoing call: the signals WeaverOS maps to Dialing/Alerting/Active/Idle
    p = Phone()
    check("no call: state getter returns 0", p.state() == 0)
    p.mu.mem_write(DIAL_METHOD, struct.pack("<I", 1))     # as MMIAPICC_MakeCall leaves it
    p.signal("CALL_START_IND")
    check("0xA15F CALL_START_IND -> outgoing (2)", p.state() == st["OUTGOING"], "state %d" % p.state())
    p.signal("ALERTING_IND")
    check("0xA160 ALERTING_IND keeps outgoing", p.state() == st["OUTGOING"])
    p.signal("SETUP_COMPLETE_CNF")
    check("0xA162 SETUP_COMPLETE_CNF -> active (3)", p.state() == st["ACTIVE"], "state %d" % p.state())
    r = p.call(fw("FW_CC_SEND_DTMF"), 2, ord("5"), 1)
    a, b = p.kcalls(K_DTMF_START), p.kcalls(K_DTMF_STOP)
    check("DTMF '5' in a call: returns 0, modem start(sim 0, '5', call 1) then stop",
          r == 0 and len(a) == 1 and a[0][1][:3] == [0, 0x35, 1] and len(b) == 1 and b[0][1][:2] == [0, 1],
          "ret %d start %s stop %s" % (r, a, b))
    r = p.call(fw("FW_MMI_HANG_UP_CALL"), 16)
    a = p.kcalls(K_RELEASE)
    check("hang up (cause 16): returns 0, modem release(sim 0, call 1, 16)",
          r == 0 and len(a) == 1 and a[0][1][:3] == [0, 1, 16], "ret %d %s" % (r, a))
    check("the call stays in the table until the modem confirms", p.state() == st["ACTIVE"])
    p.signal("DISCONNECTED_IND")
    check("0xA163 DISCONNECTED_IND -> no call at once (0)", p.state() == 0, "state %d" % p.state())
    r = p.call(fw("FW_MMI_HANG_UP_CALL"), 16)
    check("hang up without a call: returns 1, no modem request", r == 1 and not p.kcalls(K_RELEASE))
    r = p.call(fw("FW_CC_SEND_DTMF"), 2, ord("5"), 1)
    check("DTMF without a call: returns 1, no modem request", r == 1 and not p.kcalls(K_DTMF_START))
    r = p.call(fw("FW_MMI_ANSWER_CALL"))
    check("answer without a call: returns 0, no modem request", r == 0 and not p.kcalls(K_CONNECT))

    # --- a call stock did not dial through its own call app is ignored by it
    p = Phone()
    p.signal("CALL_START_IND")                            # s_dial_method 0: "an AT command dialled"
    filtered = any(t and "FilterMsgFromATCmdCall" in t for t in p.traces)
    check("CALL_START_IND without an MMI dial is filtered (docs/calls-and-sms.md: AT calls get no audio)",
          filtered and p.state() == 0)

    # --- incoming call
    p = Phone()
    p.signal("SETUP_IND", INCOMING)
    window = any(c[0] == 0x8151EA6D and L.cstr(c[1][2]) == "mmicc_wintab.c" for c in p.kernel)
    check("0xA165 SETUP_IND (call_form 1) -> incoming (4)", p.state() == st["INCOMING"], "state %d" % p.state())
    check("stock builds its incoming-call window (mmicc_wintab.c)", window)
    r = p.call(fw("FW_MMI_ANSWER_CALL"))
    a = p.kcalls(K_CONNECT)
    check("answer: returns 1, modem connect(sim 0, call 1)",
          r == 1 and len(a) == 1 and a[0][1][:3] == [0, 1, 0], "ret %d %s" % (r, a))
    p.signal("SETUP_COMPLETE_IND")
    check("0xA161 SETUP_COMPLETE_IND -> active (3)", p.state() == st["ACTIVE"], "state %d" % p.state())
    p.signal("DISCONNECTED_IND")
    check("DISCONNECTED_IND ends it", p.state() == 0)

    p = Phone()
    p.signal("SETUP_IND", INCOMING)
    r = p.call(fw("FW_MMI_HANG_UP_CALL"), 17)
    a = p.kcalls(K_RELEASE)
    check("reject (cause 17): returns 0, modem release(sim 0, call 1, 17)",
          r == 0 and len(a) == 1 and a[0][1][:3] == [0, 1, 17], "ret %d %s" % (r, a))

    p = Phone()
    p.signal("SETUP_IND", INCOMING[:3] + [(0x80, struct.pack("<I", 0))])
    check("SETUP_IND with call_form 0 does not ring in stock (WeaverOS must not either)", p.state() == 0)

    # --- dial
    p = Phone()
    check("SIM 1 not initialised: FW_PHONE_SIM_OK(0) is 0", p.call(fw("FW_PHONE_SIM_OK"), 0) == 0)
    p = ready_phone()
    check("SIM 1 ready: FW_PHONE_SIM_OK(0) is 1, slot 2 still 0",
          p.call(fw("FW_PHONE_SIM_OK"), 0) == 1 and p.call(fw("FW_PHONE_SIM_OK"), 1) == 0)
    num = p.e.alloc(b"0123456789\0")
    r = p.call(fw("FW_MMI_MAKE_CALL"), 0, num, 10, 0, 0, 0, 0, 0)
    a = p.kcalls(K_MAKE_CALL)
    check("dial on SIM 1: returns 0 (success) and queues the modem originate on SIM 0",
          r == 0 and len(a) == 1 and a[0][1][0] == 0,
          "ret %d %s" % (r, [(hex(c[0]), c[1]) for c in p.kernel if 0x8174b000 <= c[0] < 0x81750000]))
    check("dial marks the call as MMI-dialled (s_dial_method 1)", p.u32(DIAL_METHOD) == 1,
          "s_dial_method %d" % p.u32(DIAL_METHOD))
    p.signal("CALL_START_IND")
    check("the modem's CALL_START_IND then makes it stock's outgoing call", p.state() == st["OUTGOING"])

    p = ready_phone()
    num = p.e.alloc(b"0123456789\0")
    r = p.call(fw("FW_MMI_MAKE_CALL"), fw("FW_CC_SIM_AUTO"), num, 10, 0, 0, fw("FW_CC_SIM_TYPE_AUTO"), 0, 0)
    a = p.kcalls(K_MAKE_CALL)
    check("dial the way the stock dialer does (2, .., 4): stock picks SIM 0",
          r == 0 and len(a) == 1 and a[0][1][0] == 0, "ret %d %s" % (r, a))

    p = Phone()                                              # no SIM at all
    num = p.e.alloc(b"0123456789\0")
    r = p.call(fw("FW_MMI_MAKE_CALL"), fw("FW_CC_SIM_AUTO"), num, 10, 0, 0, fw("FW_CC_SIM_TYPE_AUTO"), 0, 0)
    check("dial without a usable SIM: returns 1 (stock shows an error), nothing sent to the modem",
          r == 1 and not p.kcalls(K_MAKE_CALL) and p.state() == 0, "ret %d" % r)

    bad = results.count(False)
    print("%d checks, %d failed" % (len(results), bad))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
