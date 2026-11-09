#!/usr/bin/env python3
"""Offline tests for itel_dump.py against a simulated phone.

    python3 src/dumper/test_itel_dump.py

The fake phone follows spd_dump's view of the protocol: boot ROM with CRC-16
frames, FDL1/FDL2 with the 16-bit checksum, READ_FLASH answering 0x8a at the
partition end.  It also fails the test if anything other than the allowed
read-only/RAM-load commands is sent.
"""

from __future__ import annotations

import hashlib
import struct
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import itel_dump as d  # noqa: E402

ALLOWED = {d.CMD_CONNECT, d.CMD_START_DATA, d.CMD_MIDST_DATA, d.CMD_END_DATA,
           d.CMD_EXEC_DATA, d.CMD_READ_FLASH, d.CMD_KEEP_CHARGE}


class FakePhone:
    def __init__(self, fdl1: bytes, fdl2: bytes, userimg: bytes, *, serial_like=False):
        self.stage = "rom"
        self.fdl = {d.FDL1_ADDR: fdl1, d.FDL2_ADDR: fdl2}
        self.userimg = userimg
        self.out = bytearray()
        self.inbuf = bytearray()
        self.upload = None
        self.loaded = {}
        self.kind = "fake"
        self.bcd = d.BCD_DOWNLOAD
        self.out_blk = 512
        self.zlp_needed = False
        self.serial_like = serial_like
        self.cmds = []
        self.keep_charge = False

    # transport API
    def open_line(self):
        pass

    def close(self):
        pass

    def read(self, timeout_ms):
        data, self.out = bytes(self.out), bytearray()
        return data

    def write(self, data, timeout_ms=1000):
        if self.serial_like and len(data) % 512 == 0 and len(data):
            raise AssertionError("serial transport cannot end a 512-byte multiple frame")
        self.inbuf += data
        self._process()

    # phone side
    def _crc(self):
        return self.stage == "rom"

    def _reply(self, typ, payload=b""):
        raw = struct.pack(">HH", typ, len(payload)) + payload
        chk = d.crc16_sprd(raw) if self._crc() else self._sum_reply(raw)
        raw += struct.pack(">H", chk)
        self.out += b"\x7e" + d.escape(raw) + b"\x7e"

    @staticmethod
    def _sum_reply(raw):
        return d.checksum_sprd(raw, 2)

    def _process(self):
        while True:
            # check-baud: bare 7E bytes when no frame is in progress
            if self.inbuf[:1] == b"\x7e":
                end = self.inbuf.find(b"\x7e", 1)
                if end < 0:
                    # lone 7E bytes (check-baud)
                    if all(b == 0x7E for b in self.inbuf):
                        self._check_baud()
                        self.inbuf.clear()
                    return
                if end == 1:
                    # 7E 7E...: treat leading run as check-baud bytes
                    run = 0
                    while run < len(self.inbuf) and self.inbuf[run] == 0x7E:
                        run += 1
                    if run == len(self.inbuf):
                        self._check_baud()
                        self.inbuf.clear()
                        return
                    del self.inbuf[:run - 1]
                    continue
                body = bytes(self.inbuf[1:end])
                del self.inbuf[:end + 1]
                self._frame(body)
            else:
                return

    def _check_baud(self):
        if self.stage == "rom":
            self._reply(d.REP_VER, b"SPRD3\0")
        elif self.stage == "fdl1" and not self.fdl1_connected:
            self._reply(d.REP_VER, b"Spreadtrum Boot Block version 1.2\0")

    def _frame(self, body):
        raw = bytearray()
        it = iter(body)
        for b in it:
            raw.append(next(it) ^ 0x20 if b == 0x7D else b)
        typ, ln = struct.unpack_from(">HH", raw)
        assert len(raw) == ln + 6, "bad frame length from host"
        payload = bytes(raw[4:-2])
        got = struct.unpack_from(">H", raw, len(raw) - 2)[0]
        want = d.crc16_sprd(bytes(raw[:-2])) if self._crc() else d.checksum_sprd(bytes(raw[:-2]), 1)
        assert got == want, f"bad host checksum in stage {self.stage}"
        assert typ in ALLOWED, f"host sent a non read-only command {typ:#x}"
        self.cmds.append(typ)
        if typ == d.CMD_CONNECT:
            if self.stage == "fdl1":
                self.fdl1_connected = True
            self._reply(d.REP_ACK)
        elif typ == d.CMD_KEEP_CHARGE:
            self.keep_charge = True
            self._reply(d.REP_ACK)
        elif typ == d.CMD_START_DATA:
            addr, size = struct.unpack(">II", payload)
            self.upload = [addr, size, bytearray()]
            self._reply(d.REP_ACK)
        elif typ == d.CMD_MIDST_DATA:
            self.upload[2] += payload
            self._reply(d.REP_ACK)
        elif typ == d.CMD_END_DATA:
            addr, size, data = self.upload
            assert len(data) == size
            self.loaded[addr] = bytes(data)
            self._reply(d.REP_ACK)
        elif typ == d.CMD_EXEC_DATA:
            addr = self.upload[0]
            assert self.loaded[addr] == self.fdl[addr], "wrong loader data"
            if self.stage == "rom":
                assert addr == d.FDL1_ADDR
                self._reply(d.REP_ACK)
                self.stage = "fdl1"
                self.fdl1_connected = False
            else:
                assert addr == d.FDL2_ADDR
                self.stage = "fdl2"
                self._reply(d.REP_INCOMPATIBLE_PARTITION)
        elif typ == d.CMD_READ_FLASH:
            assert self.stage == "fdl2"
            pid, n, off = struct.unpack(">III", payload)
            assert pid == d.USERIMG_ID
            if off >= len(self.userimg):
                self._reply(0x8A)
            else:
                self._reply(d.REP_READ_FLASH, self.userimg[off:off + n])


class Tests(unittest.TestCase):
    def setUp(self):
        self.fdl1 = bytes((i * 7 + 0x7E) & 0xFF for i in range(0x5970))
        self.fdl2 = bytes((i * 13 + 0x7D) & 0xFF for i in range(0x11BD0))
        # 0x1180000 like the real UserImg partition, with 7E/7D bytes in it
        base = bytes(range(256)) * 16
        self.img = (base * (0x1180000 // len(base)))

    def run_session(self, serial_like):
        ph = FakePhone(self.fdl1, self.fdl2, self.img, serial_like=serial_like)
        b = d.connect_and_load(ph, self.fdl1, self.fdl2)
        with tempfile.TemporaryDirectory() as td:
            out = Path(td) / "user.bin"
            n = d.read_partition(b, d.USERIMG_ID, out, d.READ_MAX)
            self.assertEqual(n, len(self.img))
            self.assertEqual(hashlib.sha256(out.read_bytes()).digest(),
                             hashlib.sha256(self.img).digest())
        self.assertTrue(ph.keep_charge)
        self.assertEqual(ph.stage, "fdl2")

    def test_usb_session(self):
        self.run_session(False)

    def test_serial_session_avoids_512_multiples(self):
        self.run_session(True)

    def test_checksum_roundtrip(self):
        for n in range(0, 40):
            raw = bytes(range(n))
            self.assertEqual(len(f"{d.checksum_sprd(raw, 1):04x}"), 4)

    def test_no_write_commands_in_source(self):
        src = Path(d.__file__).read_text()
        for name in ("ERASE", "REPARTITION", "WRITE_FLASH", "DLOAD_RAW", "NORMAL_RESET"):
            self.assertNotIn(f"CMD_{name}", src)


if __name__ == "__main__":
    unittest.main(verbosity=2)
