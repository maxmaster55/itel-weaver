#!/usr/bin/env python3
"""itel-debug against the real phone-side code (os/usbdbg) on a modelled MUSB
controller (os/usbdbg/tests/musb_sim.c). Needs a C compiler.

    python3 -m unittest src/dumper/test_itel_debug.py
"""
import ctypes
import io
import os
import shutil
import struct
import subprocess
import tempfile
import unittest
import sys
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import itel_debug as dbg  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "os" / "usbdbg"


def build_sim() -> ctypes.CDLL:
    out = Path(tempfile.mkdtemp(prefix="musbsim-")) / "libmusbsim.so"
    cc = os.environ.get("CC") or shutil.which("cc") or shutil.which("gcc") or shutil.which("clang")
    if not cc:
        raise unittest.SkipTest("no C compiler")
    subprocess.check_call([cc, "-Wall", "-Wextra", "-Werror", "-O1", "-shared", "-fPIC",
                           "-DWOS_USB_TEST", f"-I{SRC}", str(SRC / "usbdbg_proto.c"),
                           str(SRC / "usbdbg_musb.c"), str(SRC / "tests" / "musb_sim.c"),
                           "-o", str(out)])
    lib = ctypes.CDLL(str(out))
    lib.sim_control.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_int]
    lib.sim_bulk_out.argtypes = [ctypes.c_char_p, ctypes.c_int]
    lib.sim_bulk_in.argtypes = [ctypes.c_char_p, ctypes.c_int, ctypes.c_int]
    lib.sim_log.argtypes = [ctypes.c_char_p]
    for f in ("sim_gave_up", "sim_takes", "sim_test_mem", "sim_state", "sim_faddr", "sim_steals", "sim_intr_enables", "sim_bad_access"):
        getattr(lib, f).restype = ctypes.c_uint32
    lib.sim_test_mem_ptr.restype = ctypes.POINTER(ctypes.c_uint8)
    return lib


LIB = None


def setup8(rt, req, val=0, idx=0, length=0):
    return struct.pack("<BBHHH", rt, req, val, idx, length)


class SimLink:
    def __init__(self, lib, hs=True):
        self.lib = lib
        lib.sim_init(1 if hs else 0)

    def ctl(self, rt, req, val=0, idx=0, length=0):
        buf = ctypes.create_string_buffer(512)
        n = self.lib.sim_control(setup8(rt, req, val, idx, length), buf, 512)
        return n if n < 0 else buf.raw[:n]

    def enumerate(self, check_state=True):
        for _ in range(4400):           # cable settles 4 s, then 300 ms off the bus
            self.lib.sim_tick(1)
        if check_state:
            assert self.lib.sim_state() == 2, self.lib.sim_state()
        self.lib.sim_bus_reset()
        self.lib.sim_tick(1)
        dev = self.ctl(0x80, 6, 0x100, 0, 64)
        assert self.ctl(0x00, 5, 7) == b""
        cfg = self.ctl(0x80, 6, 0x200, 0, 255)
        assert self.ctl(0x00, 9, 1) == b""
        return dev, cfg

    def enumerate_any(self):
        """Enumerate without peeking at the native driver (src/re/usbdbg_emu.py)."""
        return self.enumerate(check_state=False)

    def write(self, data):
        self.lib.sim_bulk_out(data, len(data))

    def read(self):
        buf = ctypes.create_string_buffer(dbg.HDR + dbg.RESP_MAX + 1024)
        n = self.lib.sim_bulk_in(buf, len(buf), 200)
        if n < 0:
            raise dbg.DebugError(f"sim read failed {n}")
        return buf.raw[:n]


class TestDebugLink(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        global LIB
        LIB = build_sim()

    def link(self, hs=True):
        lk = SimLink(LIB, hs)
        self.dev, self.cfg = lk.enumerate()
        return lk

    def run_tool(self, lk, *argv):
        out = io.StringIO()
        rc = dbg.main(list(argv), link=lk, out=out)
        self.assertEqual(rc, 0)
        return out.getvalue()

    def test_enumeration(self):
        self.link()
        self.assertEqual(struct.unpack_from("<HH", self.dev, 8), (dbg.VID, dbg.PID))
        self.assertEqual(len(self.cfg), 32)
        self.assertEqual(struct.unpack_from("<H", self.cfg, 22)[0], 512)
        self.assertEqual(LIB.sim_faddr(), 7)
        self.assertEqual(LIB.sim_intr_enables(), 0, "no interrupt may stay enabled")
        self.assertEqual(LIB.sim_state(), 3)
        lk = SimLink(LIB, hs=True)
        lk.enumerate()
        s = lk.ctl(0x80, 6, 0x302, 0x409, 255)
        self.assertEqual(s[2::2].decode(), "WeaverOS USB debug")
        self.assertEqual(lk.ctl(0x80, 6, 0x600, 0, 10), -1)   # device qualifier: stall
        self.assertEqual(LIB.sim_bad_access(), 0)

    def test_full_speed_packets(self):
        self.link(hs=False)
        self.assertEqual(struct.unpack_from("<H", self.cfg, 22)[0], 64)
        out = self.run_tool(SimLinkKeep(LIB), "stats")
        self.assertIn("usb.hs 0", out)

    def test_info_stats_census(self):
        lk = self.link()
        self.assertIn("build sim", self.run_tool(lk, "info"))
        st = self.run_tool(lk, "stats")
        self.assertIn("usb.state 4", st)
        self.assertIn("sim.bad_access 0", st)
        self.assertIn("0e14", self.run_tool(lk, "census"))

    def test_log_ring_and_wrap(self):
        lk = self.link()
        LIB.sim_log(b"hello from the phone")
        self.assertIn("hello from the phone", self.run_tool(lk, "log"))
        for i in range(2000):
            LIB.sim_log(f"line {i:05d}".encode())
        out = self.run_tool(lk, "log")
        self.assertIn("line 01999", out)
        self.assertNotIn("line 00001\n", out)   # fell out of the 16 KB ring
        ph = dbg.Phone(lk)
        start, nxt, _ = ph.log(0)
        self.assertGreater(start, 0)

    def test_peek_poke(self):
        lk = self.link()
        base = LIB.sim_test_mem()
        out = self.run_tool(lk, "peek", hex(base), "16", "-w", "4")
        self.assertIn("03020100 07060504", out)
        self.run_tool(lk, "poke", hex(base + 8), "0xdeadbeef")
        mem = LIB.sim_test_mem_ptr()
        self.assertEqual(bytes(mem[8:12]), struct.pack("<I", 0xDEADBEEF))
        ph = dbg.Phone(lk)
        self.assertEqual(ph.peek(base + 1, 3, 1), bytes([1, 2, 3]))
        with self.assertRaises(dbg.DebugError):
            ph.peek(0x1000, 4)                  # not an allowed address
        with self.assertRaises(dbg.DebugError):
            ph.peek(base + 2, 4, 4)             # unaligned word read

    def test_screenshot(self):
        lk = self.link()
        d = tempfile.mkdtemp()
        f = os.path.join(d, "s.png")
        self.run_tool(lk, "screenshot", f)
        png = Path(f).read_bytes()
        self.assertEqual(png[:8], b"\x89PNG\r\n\x1a\n")
        w, h = struct.unpack(">II", png[16:24])
        self.assertEqual((w, h), (240, 320))
        idat = png[png.index(b"IDAT") + 4:]
        raw = zlib.decompressobj().decompress(idat)
        v = (1 * 7) & 0xFFFF                     # pixel (1, 0) of the test pattern
        r = (v >> 11) << 3 | (v >> 11) >> 2
        self.assertEqual(raw[1 + 3], r)

    def test_keys(self):
        lk = self.link()
        self.run_tool(lk, "key", "ok", "5")
        got = []
        code, down = ctypes.c_uint32(), ctypes.c_int()
        while LIB.sim_take_key(ctypes.byref(code), ctypes.byref(down)):
            got.append((code.value, down.value))
        self.assertEqual(got, [(0x0D, 1), (0x0D, 0), (0x35, 1), (0x35, 0)])

    def test_steal_and_retake(self):
        lk = self.link()
        LIB.sim_steal()
        for _ in range(3000):
            LIB.sim_tick(1)
        self.assertGreaterEqual(LIB.sim_steals(), 1)
        self.assertEqual(LIB.sim_intr_enables(), 0)
        lk2 = SimLinkKeep(LIB)
        lk2.enumerate()
        self.assertIn("usb.steals 1", self.run_tool(lk2, "stats"))

    def test_backs_off_then_gives_up(self):
        self.link()
        for i in range(6):                     # stock keeps re-arming its interrupts
            n = LIB.sim_steals()
            LIB.sim_steal()
            for _ in range(2000):
                LIB.sim_tick(1)
                if LIB.sim_steals() > n:
                    break
            for _ in range(20000):
                LIB.sim_tick(1)
                if LIB.sim_state() == 2 or LIB.sim_gave_up():
                    break
            if LIB.sim_gave_up():
                break
        self.assertEqual(LIB.sim_gave_up(), 1)
        self.assertEqual(LIB.sim_steals(), 4)
        takes = LIB.sim_takes()
        for _ in range(30000):
            LIB.sim_tick(1)
        self.assertEqual(LIB.sim_takes(), takes, "no more fighting after giving up")
        self.assertNotEqual(LIB.sim_intr_enables(), 0, "stock keeps the port it re-armed")
        LIB.sim_set_vbus(0)                    # re-plug: try again
        for _ in range(1100):
            LIB.sim_tick(1)
        LIB.sim_set_vbus(1)
        SimLinkKeep(LIB).enumerate()
        self.assertEqual(LIB.sim_gave_up(), 0)

    def test_devctl_never_shows_vbus(self):
        LIB.sim_init(1)
        LIB.sim_devctl_dead(1)                 # cable found from stock's address only
        lk = SimLinkKeep(LIB)
        lk.enumerate()
        for _ in range(5000):                  # holding the port: no flapping cable-out
            LIB.sim_tick(1)
        self.assertEqual(LIB.sim_takes(), 1)
        self.assertIn("build sim", self.run_tool(lk, "info"))

    def test_log_records_link_events(self):
        lk = self.link()
        out = self.run_tool(lk, "log")
        self.assertIn("usb: cable in", out)
        self.assertIn("usb: take 1", out)
        self.assertIn("usb: configured by the PC", out)

    def test_cable_out_and_back(self):
        lk = self.link()
        LIB.sim_set_vbus(0)
        LIB.sim_tick(5)
        self.assertEqual(LIB.sim_state(), 3, "one second of debounce before cable-out")
        for _ in range(1100):
            LIB.sim_tick(1)
        self.assertEqual(LIB.sim_state(), 0)
        self.assertEqual(LIB.sim_intr_enables(), 0x07 | 0x21 | 0x40, "stock's interrupt enables back")
        LIB.sim_set_vbus(1)
        lk2 = SimLinkKeep(LIB)
        lk2.enumerate()
        self.assertIn("build sim", self.run_tool(lk2, "info"))

    def test_ahb_clock_gated_unplug(self):
        lk = self.link()
        self.assertEqual(LIB.sim_bad_access(), 0)
        # Stock sub_80f40e82 -> sub_80f4f082(0) clears AHB_EB bit 4 (0x10) on unplug.
        # Any MUSB register read/write while usb_clk == 0 increments sim_bad_access().
        LIB.sim_set_clocked(0)
        for _ in range(200):
            LIB.sim_tick(10)
        self.assertEqual(LIB.sim_bad_access(), 0, "must not touch MUSB registers when AHB_EB bit 4 is clear")
        self.assertEqual(LIB.sim_state(), 0)
        # Re-plug: stock sets AHB_EB bit 4 again.
        LIB.sim_set_clocked(1)
        lk2 = SimLinkKeep(LIB)
        lk2.enumerate()
        out = self.run_tool(lk2, "log")
        self.assertIn("usb: ahb clock gated (unplugged)", out)
        self.assertEqual(LIB.sim_bad_access(), 0)

    def test_answer_multiple_of_packet_size(self):
        lk = self.link()
        ph = dbg.Phone(lk)
        base = LIB.sim_test_mem()
        # 248-byte payload + 8-byte header = 256 = 4 full-speed packets -> needs a ZLP
        lk_fs = SimLink(LIB, hs=False)
        lk_fs.enumerate()
        ph = dbg.Phone(lk_fs)
        self.assertEqual(len(ph.peek(base, 56, 4)), 56)   # 64 bytes: one full packet + ZLP
        self.assertEqual(ph.peek(base, 4, 4), bytes([0, 1, 2, 3]))

    def test_garbage_request_is_dropped(self):
        lk = self.link()
        lk.write(b"XXXXXXXXXXXX")
        LIB.sim_tick(5)
        self.assertIn("usb.bad_reqs 1", self.run_tool(lk, "stats"))


class SimLinkKeep(SimLink):
    """A second view of the same simulated phone (no re-init)."""

    def __init__(self, lib):
        self.lib = lib


if __name__ == "__main__":
    unittest.main()
