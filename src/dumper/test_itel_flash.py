#!/usr/bin/env python3
"""Offline tests for itel_flash.py against a simulated phone.

    python3 src/dumper/test_itel_flash.py

Reuses itel-dump's fake phone and lets FDL2 accept a write, but only to the
UserImg partition: any other START_DATA target after FDL2 fails the test.
"""

from __future__ import annotations

import hashlib
import struct
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import itel_dump as d  # noqa: E402
import itel_flash as f  # noqa: E402
import test_itel_dump as td  # noqa: E402


class FlashPhone(td.FakePhone):
    def __init__(self, *a, **k):
        super().__init__(*a, **k)
        self.userimg = bytearray(self.userimg)
        self.writes = 0
        if self.serial_like:
            self.kind = "serial"

    def _frame(self, body):
        if self.stage != "fdl2":
            return super()._frame(body)
        raw = bytearray()
        it = iter(body)
        for b in it:
            raw.append(next(it) ^ 0x20 if b == 0x7D else b)
        typ, ln = struct.unpack_from(">HH", raw)
        payload = bytes(raw[4:-2])
        got = struct.unpack_from(">H", raw, len(raw) - 2)[0]
        assert got == d.checksum_sprd(bytes(raw[:-2]), 1), "bad host checksum"
        if typ == d.CMD_START_DATA:
            pid, size = struct.unpack(">II", payload)
            assert pid == f.PART_ID, f"write to partition {pid:#x}, only UserImg is allowed"
            self.upload = [pid, size, bytearray()]
            self._reply(d.REP_ACK)
        elif typ == d.CMD_MIDST_DATA:
            self.upload[2] += payload
            self._reply(d.REP_ACK)
        elif typ == d.CMD_END_DATA:
            pid, size, data = self.upload
            assert len(data) == size
            self.userimg[:] = data
            self.writes += 1
            self._reply(d.REP_ACK)
        elif typ == d.CMD_READ_FLASH:
            pid, n, off = struct.unpack(">III", payload)
            assert pid == d.USERIMG_ID
            if off >= len(self.userimg):
                self._reply(0x8A)
            else:
                self._reply(d.REP_READ_FLASH, bytes(self.userimg[off:off + n]))
        else:
            raise AssertionError(f"unexpected command {typ:#x} after FDL2")


def userimg(fill: int) -> bytes:
    payload = bytes((i * fill + 0x7E) & 0xFF for i in range(0x40000))
    hdr = bytearray(f.HDR)
    hdr[:4] = b"DHTB"
    hdr[4:8] = (1).to_bytes(4, "little")
    hdr[0x30:0x34] = len(payload).to_bytes(4, "little")
    img = bytes(hdr) + payload
    return img + b"\xff" * (f.PART_SIZE - len(img))


class Tests(unittest.TestCase):
    def setUp(self):
        self.fdl1 = bytes((i * 7 + 0x7E) & 0xFF for i in range(0x5970))
        self.fdl2 = bytes((i * 13 + 0x7D) & 0xFF for i in range(0x11BD0))
        self.old = userimg(3)
        self.new = userimg(5)

    def run_flash(self, serial_like, extra=()):
        ph = FlashPhone(self.fdl1, self.fdl2, self.old, serial_like=serial_like)
        with tempfile.TemporaryDirectory() as tdir:
            img = Path(tdir) / "new.bin"
            img.write_bytes(self.new)
            out = Path(tdir) / "out"
            with mock.patch.object(d, "find_loaders", return_value=(self.fdl1, self.fdl2)), \
                 mock.patch.object(d, "Finder") as F, \
                 mock.patch.object(d, "enter_download_mode", return_value=ph):
                F.return_value.usb = object()
                rc = f.main([str(img), "--yes-sha256", hashlib.sha256(self.new).hexdigest(),
                             "-o", str(out), *extra])
            backup = (out / "backup-user.bin").read_bytes() if (out / "backup-user.bin").exists() else None
        return rc, ph, backup

    def test_write_usb(self):
        rc, ph, backup = self.run_flash(False)
        self.assertEqual(rc, 0)
        self.assertEqual(bytes(ph.userimg), self.new)
        self.assertEqual(backup, self.old)
        self.assertEqual(ph.writes, 1)

    def test_write_serial_avoids_512_multiples(self):
        rc, ph, _ = self.run_flash(True)
        self.assertEqual(rc, 0)
        self.assertEqual(bytes(ph.userimg), self.new)

    def test_no_backup(self):
        rc, ph, backup = self.run_flash(False, ["--no-backup"])
        self.assertEqual(rc, 0)
        self.assertIsNone(backup)

    def test_refuses_bad_image(self):
        bad = bytearray(self.new)
        bad[-1] = 0
        self.assertTrue(f.check_image(bytes(bad)))
        self.assertTrue(f.check_image(self.new[:-1]))
        self.assertTrue(f.check_image(b"XXXX" + self.new[4:]))
        self.assertEqual(f.check_image(self.new), [])

    def test_wrong_confirmation_writes_nothing(self):
        with tempfile.TemporaryDirectory() as tdir:
            img = Path(tdir) / "new.bin"
            img.write_bytes(self.new)
            with mock.patch.object(d, "enter_download_mode") as e:
                rc = f.main([str(img), "--yes-sha256", "0" * 64, "-o", str(Path(tdir) / "o")])
            self.assertEqual(rc, 1)
            e.assert_not_called()

    def test_restore_needs_stock_sha(self):
        with tempfile.TemporaryDirectory() as tdir:
            img = Path(tdir) / "new.bin"
            img.write_bytes(self.new)
            with mock.patch.object(d, "enter_download_mode") as e:
                rc = f.main(["--restore", str(img), "-o", str(Path(tdir) / "o")])
            self.assertEqual(rc, 1)
            e.assert_not_called()

    def test_partition_is_fixed(self):
        self.assertEqual(f.PART_ID, 0x80000004)
        src = Path(f.__file__).read_text()
        for name in ("ERASE_FLASH", "REPARTITION", "CMD_WRITE_FLASH", "0x80000001", "0x80000002",
                     "0x80000003"):
            self.assertNotIn(name, src)

    def test_real_image_passes_check(self):
        p = Path(__file__).resolve().parents[2] / "dump" / "backup-20261106-093440" / "user.bin"
        if not p.exists():
            self.skipTest("no phone backup here")
        self.assertEqual(f.check_image(p.read_bytes()), [])


if __name__ == "__main__":
    unittest.main(verbosity=2)
