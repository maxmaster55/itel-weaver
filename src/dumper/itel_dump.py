#!/usr/bin/env python3
"""itel-dump: copy the itel IT9220's UserImg (user.bin) off the phone.

READ-ONLY. This program contains no flash write, erase or repartition code at
all: the only commands it can send are check-baud, CONNECT, KEEP_CHARGE,
loading the stock loaders (FDL1/FDL2) into the phone's RAM, and READ_FLASH.
Nothing on the phone's flash is changed.

How it works (same steps as scripts/userimg-readback.sh, in one program):

  1. Holding * while plugging in starts the stock OS's boot-mode listener
     (USB 1782:4d00, bcdDevice 0x0001).  We send it the run-mode frame
     7E 00 00 00 00 08 00 FE 82 7E, which reboots the phone into BOOT1's
     download mode (1782:4d00, bcdDevice 0x0202).
  2. Over the Unisoc BSL protocol we load the stock FDL1 to 0x6200 and FDL2
     to 0x80100000 (RAM only), exactly as spd_dump does.
  3. READ_FLASH of partition id 0x80000004 (UserImg) until FDL2 says the
     partition has ended.  The result is written to user.bin with its sha256.

The loaders come from the public stock firmware for this phone.  The program
looks for fdl1.bin/fdl2.bin, stock.pac or the stock .zip next to itself, in
the current folder and in an itel-weaver checkout (work/loaders, firmware/).
If none is found it downloads the stock zip (21 MB) once and caches it.

Run with --help for options.  Protocol ported from spd_dump
(github.com/ilyakurdyukov/spreadtrum_flash, public domain).
"""

from __future__ import annotations

import argparse
import hashlib
import os
import platform
import struct
import sys
import tempfile
import time
import urllib.request
import zipfile
from pathlib import Path

VERSION = "1.0.0"

VID, PID = 0x1782, 0x4D00
BCD_LISTENER = 0x0001   # stock OS boot-mode listener (hold * while plugging in)
BCD_DOWNLOAD = 0x0202   # BOOT1 auto-download mode (speaks BSL)

FDL1_ADDR = 0x6200
FDL2_ADDR = 0x80100000
USERIMG_ID = 0x80000004
READ_MAX = 0x4000000      # stop earlier at the partition end (FDL2 answers 0x8a)
FDL1_STEP = 528
FDL2_STEP = 0x1000
READ_STEP = 0x1000

# The owner's backup from 2026-11-06 (dump/backup-20261106-093440/user.bin).
KNOWN_USERIMG = {
    "efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf":
        "matches the 2026-11-06 backup (dump/backup-20261106-093440/user.bin)",
}

# The loaders the repo scripts use (FDL and FDL2 from the stock .pac).
FDL1_SHA256 = "8b68dabd55ab94d879dd7e4b22d3d9fe03e3afb7ee60b00bee686dbc99a8c36d"
FDL2_SHA256 = "cac9bf2ecb543e4948ef5fa9a22b69588d25df3bd3e86ab1359e364225f82525"

STOCK_ZIP_URL = ("https://androiddatahost.com/wp-content/uploads/"
                 "Itel_IT9220_UMS9117_LS2404_EG_20240919_FSPD.zip")
STOCK_ZIP_NAME = "Itel_IT9220_UMS9117_LS2404_EG_20240919_FSPD.zip"
STOCK_ZIP_SHA256 = "5e8ea99a09930b5b3ba03f73ad53af8868d0eab7349681f8b7c2608d10637cb4"

RUNMODE_AUTODL = bytes([0x7E, 0, 0, 0, 0, 0x08, 0x00, 0xFE, 0x82, 0x7E])

# BSL commands (spd_cmd.h).  Deliberately no write/erase/repartition here.
CMD_CONNECT = 0x00
CMD_START_DATA = 0x01      # RAM upload of the loaders only
CMD_MIDST_DATA = 0x02
CMD_END_DATA = 0x03
CMD_EXEC_DATA = 0x04
CMD_READ_FLASH = 0x06
CMD_KEEP_CHARGE = 0x13
REP_ACK = 0x80
REP_VER = 0x81
REP_READ_FLASH = 0x93
REP_INCOMPATIBLE_PARTITION = 0x96
REP_LOG = 0xFF

REP_NAMES = {
    0x80: "ACK", 0x81: "VER", 0x82: "INVALID_CMD", 0x83: "UNKNOWN_CMD",
    0x84: "OPERATION_FAILED", 0x85: "NOT_SUPPORT_BAUDRATE",
    0x86: "DOWN_NOT_START", 0x87: "DOWN_MULTI_START", 0x88: "DOWN_EARLY_END",
    0x89: "DOWN_DEST_ERROR", 0x8A: "DOWN_SIZE_ERROR", 0x8B: "VERIFY_ERROR",
    0x8C: "NOT_VERIFY", 0x93: "READ_FLASH", 0x96: "INCOMPATIBLE_PARTITION",
    0xA6: "SIGN_VERIFY_ERROR",
}

HDLC = 0x7E
ESC = 0x7D

LOG = None  # file object for the session log
VERBOSE = 0
T0 = time.monotonic()


class DumpError(Exception):
    pass


def log(msg: str, *, quiet: bool = False) -> None:
    line = f"[{time.monotonic() - T0:7.2f}s] {msg}"
    if not quiet:
        print(msg, flush=True)
    if LOG:
        LOG.write(line + "\n")
        LOG.flush()


def dbg(msg: str) -> None:
    log(msg, quiet=VERBOSE < 1)


# --------------------------------------------------------------------------
# Checksums and framing (ported from spd_dump.c)
# --------------------------------------------------------------------------

def crc16_sprd(data: bytes) -> int:
    """spd_crc16: CRC-16, poly 0x1021, init 0, MSB first (boot ROM)."""
    crc = 0
    for b in data:
        crc ^= b << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021) & 0xFFFF if crc & 0x8000 else (crc << 1) & 0xFFFF
    return crc


def checksum_sprd(data: bytes, final: int) -> int:
    """spd_checksum(0, data, len, final): 16-bit one's-complement sum (FDLs).

    final=1 (CHK_FIXZERO) when sending, final=2 (CHK_ORIG) when receiving.
    """
    n = len(data)
    even = n & ~1
    crc = 0
    if even:
        crc = sum(struct.unpack_from(f"<{even // 2}H", data))
    left = n - even
    if left:
        crc += data[-1]
    crc = (crc >> 16) + (crc & 0xFFFF)
    crc += crc >> 16
    crc = ~crc & 0xFFFF
    if left < final:
        crc = ((crc >> 8) | (crc << 8)) & 0xFFFF
    return crc


def escape(raw: bytes) -> bytes:
    out = bytearray()
    for b in raw:
        if b == HDLC or b == ESC:
            out.append(ESC)
            out.append(b ^ 0x20)
        else:
            out.append(b)
    return bytes(out)


def encoded_len(raw: bytes) -> int:
    return len(raw) + raw.count(HDLC) + raw.count(ESC) + 2


# --------------------------------------------------------------------------
# Transports
# --------------------------------------------------------------------------

class UsbTransport:
    """libusb through pyusb (Linux; Windows with the WinUSB driver)."""

    kind = "libusb"

    def __init__(self, dev, usb):
        self.usb = usb
        self.dev = dev
        self.bcd = dev.bcdDevice
        try:
            if dev.is_kernel_driver_active(0):
                dev.detach_kernel_driver(0)
        except Exception:
            pass
        try:
            dev.set_configuration()
        except Exception as e:  # already configured / not allowed on WinUSB
            dbg(f"set_configuration: {e} (continuing)")
        cfg = dev.get_active_configuration()
        self.ep_in = self.ep_out = None
        claimed = None
        for intf in cfg:
            for e in intf:
                if usb.util.endpoint_type(e.bmAttributes) != usb.util.ENDPOINT_TYPE_BULK:
                    continue
                if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_IN:
                    self.ep_in = self.ep_in or e
                else:
                    self.ep_out = self.ep_out or e
            if self.ep_in is not None and self.ep_out is not None:
                claimed = intf.bInterfaceNumber
                try:
                    if dev.is_kernel_driver_active(claimed):
                        dev.detach_kernel_driver(claimed)
                except Exception:
                    pass
                usb.util.claim_interface(dev, claimed)
                break
        if claimed is None:
            raise DumpError("the phone has no bulk USB endpoints (wrong device?)")
        self.out_blk = self.ep_out.wMaxPacketSize
        dbg(f"usb: bcdDevice {self.bcd:#06x}, bulk in {self.ep_in.bEndpointAddress:#x} "
            f"out {self.ep_out.bEndpointAddress:#x} ({self.out_blk} B packets)")

    def open_line(self) -> None:
        # spd_dump sends this before the first check-baud ("required for smartphones");
        # the Windows driver sends the same request when its COM port opens.
        try:
            self.dev.ctrl_transfer(0x21, 34, 0x601, 0, None, 1000)
        except self.usb.core.USBError as e:
            dbg(f"control request 0x601: {e} (continuing)")

    def write(self, data: bytes, timeout_ms: int = 1000) -> None:
        n = self.dev.write(self.ep_out, data, timeout_ms)
        if n != len(data):
            raise DumpError(f"usb send short ({n}/{len(data)})")
        # UMS9117 waits too long after a 512-byte block: end it with a ZLP.
        if self.out_blk == 512 and len(data) % 512 == 0:
            try:
                self.dev.write(self.ep_out, b"", timeout_ms)
            except self.usb.core.USBError:
                pass

    def read(self, timeout_ms: int) -> bytes:
        try:
            return bytes(self.dev.read(self.ep_in, 0x10000, timeout_ms))
        except self.usb.core.USBTimeoutError:
            return b""
        except self.usb.core.USBError as e:
            if getattr(e, "errno", None) in (19, 5) or "No such device" in str(e):
                raise DumpError("the phone disconnected") from e
            if getattr(e, "backend_error_code", None) == -7:  # LIBUSB_ERROR_TIMEOUT
                return b""
            raise DumpError(f"usb receive failed: {e}") from e

    def close(self) -> None:
        try:
            self.usb.util.dispose_resources(self.dev)
        except Exception:
            pass


class SerialTransport:
    """The Unisoc Windows driver's COM port ("SPRD U2S Diag")."""

    kind = "serial"

    def __init__(self, port: str, serial_mod):
        self.serial = serial_mod
        self.port = port
        self.ser = serial_mod.Serial(port, 115200, timeout=0, write_timeout=2)
        self.bcd = None
        dbg(f"serial: opened {port}")

    def open_line(self) -> None:
        try:
            self.ser.dtr = True
            self.ser.rts = True
        except Exception:
            pass

    def write(self, data: bytes, timeout_ms: int = 1000) -> None:
        try:
            self.ser.write(data)
            self.ser.flush()
        except (self.serial.SerialException, OSError) as e:
            raise DumpError(f"the phone disconnected ({e})") from e

    def read(self, timeout_ms: int) -> bytes:
        end = time.monotonic() + timeout_ms / 1000
        while True:
            try:
                n = self.ser.in_waiting
                if n:
                    return self.ser.read(n)
            except (self.serial.SerialException, OSError) as e:
                raise DumpError(f"the phone disconnected ({e})") from e
            if time.monotonic() >= end:
                return b""
            time.sleep(0.002)

    def close(self) -> None:
        try:
            self.ser.close()
        except Exception:
            pass


def load_usb():
    try:
        import usb.core  # noqa: F401
        import usb.util  # noqa: F401
        import usb
    except ImportError:
        return None, None
    backend = None
    try:
        import libusb_package  # bundled libusb-1.0 for Windows/macOS/Linux
        backend = libusb_package.get_libusb1_backend()
    except Exception:
        backend = None
    if backend is None:
        try:
            import usb.backend.libusb1
            backend = usb.backend.libusb1.get_backend()
        except Exception:
            backend = None
    return usb, backend


def load_serial():
    try:
        import serial
        import serial.tools.list_ports
        return serial
    except ImportError:
        return None


class Finder:
    """Finds the phone over libusb or, on Windows, its COM port."""

    def __init__(self, mode: str):
        self.mode = mode
        self.usb, self.backend = (None, None)
        self.serial = None
        if mode in ("auto", "usb"):
            self.usb, self.backend = load_usb()
            if self.usb is None and mode == "usb":
                raise DumpError("pyusb is not available")
            if self.usb is not None and self.backend is None:
                if mode == "usb" or platform.system() != "Windows":
                    raise DumpError("libusb-1.0 could not start (no USB access on this machine?)")
                log("note: libusb is not usable here; looking for the phone's COM port only")
                self.usb = None
        if mode in ("auto", "serial"):
            self.serial = load_serial()
            if self.serial is None and mode == "serial":
                raise DumpError("pyserial is not available")
        self._usb_denied_warned = False

    def usb_device(self):
        if self.usb is None:
            return None
        try:
            return self.usb.core.find(idVendor=VID, idProduct=PID, backend=self.backend)
        except Exception:
            return None

    def com_port(self):
        if self.serial is None:
            return None
        for p in self.serial.tools.list_ports.comports():
            if p.vid == VID and p.pid == PID:
                return p.device
        return None

    def present(self):
        """Returns ('usb', dev) / ('serial', port) / None."""
        dev = self.usb_device()
        if dev is not None:
            return ("usb", dev)
        port = self.com_port()
        if port is not None:
            return ("serial", port)
        return None

    def open(self, found):
        kind, obj = found
        if kind == "usb":
            try:
                return UsbTransport(obj, self.usb)
            except DumpError:
                raise
            except Exception as e:
                port = self.com_port()
                if port is not None:
                    dbg(f"libusb could not open the phone ({e}); using {port}")
                    return SerialTransport(port, self.serial)
                raise DumpError(open_failure_hint(e)) from e
        return SerialTransport(obj, self.serial)


def open_failure_hint(e: Exception) -> str:
    msg = f"could not open the phone over USB: {e}\n"
    if platform.system() == "Windows":
        msg += ("  Windows needs a driver for USB ID 1782:4D00. Either install the\n"
                "  Unisoc/Spreadtrum driver (the phone then shows up as a COM port),\n"
                "  or put the WinUSB driver on it with Zadig. See README.md.")
    else:
        msg += ("  Run with sudo, or add the udev rule from README.md:\n"
                '  SUBSYSTEMS=="usb", ATTRS{idVendor}=="1782", ATTRS{idProduct}=="4d00", MODE="0666"')
    return msg


# --------------------------------------------------------------------------
# BSL session
# --------------------------------------------------------------------------

class Bsl:
    def __init__(self, t):
        self.t = t
        self.crc16 = True      # boot ROM: CRC-16; FDL1/FDL2: checksum
        self.timeout = 1000
        self.rx = bytearray()

    # -- sending
    def frame(self, cmd: int, payload: bytes = b"") -> bytes:
        if len(payload) > 0xFFFF:
            raise DumpError("message too long")
        raw = struct.pack(">HH", cmd, len(payload)) + payload
        chk = crc16_sprd(raw) if self.crc16 else checksum_sprd(raw, 1)
        raw += struct.pack(">H", chk)
        return bytes([HDLC]) + escape(raw) + bytes([HDLC])

    def send(self, cmd: int, payload: bytes = b"") -> None:
        data = self.frame(cmd, payload)
        if VERBOSE >= 2:
            dbg(f"-> {cmd:#04x} len {len(payload)} enc {len(data)}")
        self.t.write(data)

    def check_baud(self, n: int) -> None:
        if VERBOSE >= 2:
            dbg(f"-> check-baud x{n}")
        self.t.write(bytes([HDLC]) * n)

    # -- receiving
    def _fill(self, deadline: float) -> bool:
        left = int((deadline - time.monotonic()) * 1000)
        if left <= 0:
            return False
        chunk = self.t.read(min(left, 1000))
        if chunk:
            if VERBOSE >= 3:
                dbg(f"<- {chunk[:64].hex(' ')}{' ...' if len(chunk) > 64 else ''}")
            self.rx += chunk
        return True

    def recv1(self, timeout_ms: int):
        """One frame -> (type, payload) or None on timeout."""
        deadline = time.monotonic() + timeout_ms / 1000
        while True:
            # drop anything before the first 7E, and empty 7E 7E pairs
            start = self.rx.find(HDLC)
            if start < 0:
                self.rx.clear()
            else:
                del self.rx[:start]
                while len(self.rx) >= 2 and self.rx[1] == HDLC:
                    del self.rx[0]
                end = self.rx.find(HDLC, 1)
                if end > 0:
                    body = bytes(self.rx[1:end])
                    del self.rx[:end + 1]
                    msg = self._decode(body)
                    if msg is not None:
                        return msg
                    continue
            if not self._fill(deadline):
                return None

    def _decode(self, body: bytes):
        raw = bytearray()
        it = iter(body)
        for b in it:
            if b == ESC:
                nb = next(it, None)
                if nb is None:
                    dbg("skipping a reply with a truncated escape")
                    return None
                raw.append(nb ^ 0x20)
            else:
                raw.append(b)
        if len(raw) < 6:
            dbg(f"skipping a short reply ({bytes(raw).hex(' ')})")
            return None
        typ, ln = struct.unpack_from(">HH", raw)
        if len(raw) != ln + 6:
            dbg(f"skipping a reply with a bad length ({len(raw)}, expected {ln + 6})")
            return None
        want = crc16_sprd(bytes(raw[:-2])) if self.crc16 else checksum_sprd(bytes(raw[:-2]), 2)
        got = struct.unpack_from(">H", raw, len(raw) - 2)[0]
        if got != want:
            dbg(f"skipping a reply with a bad checksum ({got:#06x}, expected {want:#06x})")
            return None
        if VERBOSE >= 2:
            dbg(f"<- {typ:#04x} ({REP_NAMES.get(typ, '?')}) len {ln}")
        return typ, bytes(raw[4:-2])

    def recv(self, timeout_ms: int | None = None):
        t = self.timeout if timeout_ms is None else timeout_ms
        while True:
            msg = self.recv1(t)
            if msg is None or msg[0] != REP_LOG:
                return msg
            dbg(f"phone log: {msg[1]!r}")

    def expect(self, what: str, ok=(REP_ACK,), timeout_ms: int | None = None):
        msg = self.recv(timeout_ms)
        if msg is None:
            raise DumpError(f"{what}: no answer from the phone")
        if msg[0] not in ok:
            raise DumpError(f"{what}: phone answered {msg[0]:#04x} "
                            f"({REP_NAMES.get(msg[0], 'unknown')})")
        return msg

    def call(self, cmd: int, payload: bytes, what: str):
        self.send(cmd, payload)
        return self.expect(what)

    # -- operations
    def upload(self, name: str, data: bytes, addr: int, step: int) -> None:
        """Copy a loader into the phone's RAM (START/MIDST/END_DATA)."""
        self.call(CMD_START_DATA, struct.pack(">II", addr, len(data)), f"{name} start")
        off = 0
        while off < len(data):
            n = min(step, len(data) - off)
            # Keep frames off 512-byte multiples: a COM port cannot send the
            # zero-length packet the UMS9117 needs after a full 512 block.
            while n > 1 and encoded_len(struct.pack(">HH", CMD_MIDST_DATA, n)
                                        + data[off:off + n] + b"\0\0") % 512 == 0:
                n -= 1
            self.call(CMD_MIDST_DATA, data[off:off + n], f"{name} data @{off:#x}")
            off += n
        self.call(CMD_END_DATA, b"", f"{name} end")


def wait_for(finder: Finder, pred, timeout: float, what: str):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        found = finder.present()
        if found is not None and pred(found):
            return found
        time.sleep(0.02)
    raise DumpError(f"timed out waiting for {what}")


def enter_download_mode(finder: Finder, wait_s: float):
    """Steps 1-2: catch the phone and get it into BOOT1 download mode."""
    found = finder.present()
    if found is not None and found[0] == "usb" and found[1].bcdDevice == BCD_LISTENER:
        log("The phone is already in its short boot window; waiting for a fresh plug-in.")
        log("Unplug the phone now.")
        while finder.present() is not None:
            time.sleep(0.05)
    elif found is not None:
        log("Phone found (it may already be in download mode).")
    if found is None or (found[0] == "usb" and found[1].bcdDevice == BCD_LISTENER):
        log("")
        log(">>> Now hold the * key and plug the phone into USB.")
        log(">>> Keep holding * until this program says 'download mode'.")
        log("")
        found = wait_for(finder, lambda f: True, wait_s, "the phone (USB 1782:4d00)")
        log("Phone found.")

    if found[0] == "usb" and found[1].bcdDevice == BCD_DOWNLOAD:
        return finder.open(found)

    # Listener (or unknown/COM): send the auto-download run-mode frame.
    t = finder.open(found)
    log("Asking the phone to reboot into download mode...")
    t.open_line()
    dropped = False
    try:
        for _ in range(60):
            t.write(RUNMODE_AUTODL, 500)
            t.read(50)
    except Exception as e:  # expected: it reboots and drops off the bus
        dbg(f"phone dropped after the run-mode frame ({e})")
        dropped = True
    t.close()

    if not dropped and found[0] == "serial":
        # The COM port may stay listed for a moment; give it a chance to go.
        end = time.monotonic() + 3
        while time.monotonic() < end and finder.com_port() is not None:
            time.sleep(0.05)
        dropped = finder.com_port() is None
    if not dropped and found[0] == "usb":
        end = time.monotonic() + 3
        while time.monotonic() < end:
            d = finder.usb_device()
            if d is None:
                dropped = True
                break
            if d.bcdDevice == BCD_DOWNLOAD:
                break
            time.sleep(0.05)

    if not dropped:
        log("The phone did not reboot; trying to talk to it as it is.")
        return finder.open(finder.present() or found)

    log("Phone is rebooting; waiting for download mode...")

    def ready(f):
        return f[0] == "serial" or f[1].bcdDevice != BCD_LISTENER
    found = wait_for(finder, ready, 30, "the phone to come back in download mode")
    time.sleep(0.3)   # let the OS finish enumerating (COM port drivers)
    return finder.open(found)


def connect_and_load(t, fdl1: bytes, fdl2: bytes) -> Bsl:
    """Steps 3-6: boot ROM handshake, FDL1, FDL2 (all in RAM)."""
    b = Bsl(t)
    t.open_line()

    # Boot ROM: CRC-16 framing.
    ver = None
    for i in range(8):
        b.check_baud(1)
        ver = b.recv(1000)
        if ver is not None:
            break
        dbg(f"no answer to check-baud ({i + 1})")
    if ver is None or ver[0] != REP_VER:
        raise DumpError("the phone's boot ROM did not answer (not in download mode?)")
    log(f"download mode: boot ROM says {ver[1].rstrip(b'\0').decode('latin1')!r}")
    b.call(CMD_CONNECT, b"", "connect")

    log(f"loading FDL1 into RAM ({len(fdl1)} bytes)...")
    b.upload("FDL1", fdl1, FDL1_ADDR, FDL1_STEP)
    b.call(CMD_EXEC_DATA, b"", "FDL1 exec")

    # FDL1: checksum framing.
    b.crc16 = False
    ver = None
    for i in range(10):
        b.check_baud(4)
        ver = b.recv(1000)
        if ver is not None:
            break
        dbg(f"FDL1 check-baud {i + 1}: no answer")
    if ver is None or ver[0] != REP_VER:
        raise DumpError("FDL1 did not start")
    log(f"FDL1 running: {ver[1].rstrip(b'\0').decode('latin1')!r}")
    b.call(CMD_CONNECT, b"", "FDL1 connect")
    b.call(CMD_KEEP_CHARGE, b"", "keep charge")

    log(f"loading FDL2 into RAM ({len(fdl2)} bytes)...")
    b.upload("FDL2", fdl2, FDL2_ADDR, FDL2_STEP)
    b.send(CMD_EXEC_DATA)
    msg = b.expect("FDL2 exec", ok=(REP_ACK, REP_INCOMPATIBLE_PARTITION), timeout_ms=15000)
    if msg[0] == REP_INCOMPATIBLE_PARTITION:
        dbg("FDL2: 'incompatible partition' (normal, ignored)")
    log("FDL2 running.")
    return b


def read_partition(b: Bsl, part_id: int, out: Path, max_len: int) -> int:
    """Step 7: READ_FLASH until the partition ends."""
    total = 0
    last_print = 0.0
    with open(out, "wb") as fo:
        while total < max_len:
            n = min(READ_STEP, max_len - total)
            b.send(CMD_READ_FLASH, struct.pack(">III", part_id, n, total))
            msg = b.recv(5000)
            if msg is None:
                raise DumpError(f"no answer while reading at offset {total:#x}")
            if msg[0] != REP_READ_FLASH:
                dbg(f"read stopped at {total:#x}: {msg[0]:#04x} ({REP_NAMES.get(msg[0], '?')})")
                break
            data = msg[1]
            if len(data) > n:
                raise DumpError("phone sent more data than asked for")
            fo.write(data)
            total += len(data)
            now = time.monotonic()
            if now - last_print > 0.5:
                print(f"\r  read {total / 1048576:6.2f} MiB", end="", flush=True)
                last_print = now
            if len(data) != n:
                break
    print(f"\r  read {total / 1048576:6.2f} MiB", flush=True)
    return total


# --------------------------------------------------------------------------
# Loaders (FDL1 / FDL2) from the stock firmware
# --------------------------------------------------------------------------

def u16str(b: bytes) -> str:
    s = b.decode("utf-16-le", "replace")
    return s.split("\0", 1)[0]


def pac_extract(pac: Path) -> dict:
    """Return {id: (bytes, addr)} for the FDL and FDL2 entries of a .pac."""
    with open(pac, "rb") as f:
        head = f.read(0x84C)
        if len(head) < 0x84C or struct.unpack_from("<I", head, 0x844)[0] != 0xFFFAFFFA:
            raise DumpError(f"{pac} is not a Spreadtrum .pac file")
        count, diroff = struct.unpack_from("<II", head, 0x434)
        f.seek(diroff)
        found = {}
        for _ in range(count):
            hdr = f.read(4)
            if len(hdr) < 4:
                break
            size = struct.unpack("<I", hdr)[0]
            ent = hdr + f.read(size - 4)
            fid = u16str(ent[4:4 + 512])
            fsize_hi, off_hi, fsize, _typ, _use, off = struct.unpack_from("<IIIIII", ent, 0x5FC)
            addr = struct.unpack_from("<I", ent, 0x61C)[0]
            if fid in ("FDL", "FDL2"):
                found[fid] = (fsize | fsize_hi << 32, off | off_hi << 32, addr)
        out = {}
        for fid, (fsize, off, addr) in found.items():
            f.seek(off)
            out[fid] = (f.read(fsize), addr)
    if "FDL" not in out or "FDL2" not in out:
        raise DumpError(f"{pac} has no FDL/FDL2 entries")
    return out


def check_loader(name: str, data: bytes, want: str, src: str, force: bool) -> None:
    got = hashlib.sha256(data).hexdigest()
    if want.startswith("@") or got == want:
        return
    msg = (f"{name} from {src} is not the expected loader\n"
           f"  sha256 {got}\n  expected {want}")
    if force:
        log("WARNING: " + msg)
        return
    raise DumpError(msg + "\n  (use --any-loader to use it anyway)")


def cache_dir() -> Path:
    if platform.system() == "Windows":
        base = os.environ.get("LOCALAPPDATA") or str(Path.home())
        return Path(base) / "itel-dump"
    return Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "itel-dump"


def search_dirs() -> list[Path]:
    here = Path(sys.executable if getattr(sys, "frozen", False) else __file__).resolve().parent
    dirs = [Path.cwd(), here]
    # itel-weaver checkout: src/dumper/ -> repo root, or dist/ next to the repo
    for base in (Path.cwd(), here, here.parent, here.parent.parent):
        dirs += [base / "work" / "loaders", base / "firmware"]
    dirs += [cache_dir(), Path.home() / "Downloads"]
    seen, out = set(), []
    for d in dirs:
        try:
            r = d.resolve()
        except OSError:
            continue
        if r not in seen:
            seen.add(r)
            out.append(r)
    return out


def loaders_from_zip(zpath: Path) -> tuple[bytes, bytes]:
    with zipfile.ZipFile(zpath) as z:
        names = [n for n in z.namelist() if n.lower().endswith(".pac")]
        if not names:
            raise DumpError(f"no .pac inside {zpath}")
        with tempfile.TemporaryDirectory() as td:
            pac = Path(td) / "stock.pac"
            with z.open(names[0]) as src, open(pac, "wb") as dst:
                while True:
                    buf = src.read(1 << 20)
                    if not buf:
                        break
                    dst.write(buf)
            ent = pac_extract(pac)
    return ent["FDL"][0], ent["FDL2"][0]


def download_stock_zip(dest: Path) -> None:
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_suffix(".part")
    log(f"Downloading the stock firmware for its loaders (21 MB, once):\n  {STOCK_ZIP_URL}")
    req = urllib.request.Request(STOCK_ZIP_URL, headers={"User-Agent": "itel-dump/" + VERSION})
    h = hashlib.sha256()
    with urllib.request.urlopen(req, timeout=60) as r, open(tmp, "wb") as f:
        total = int(r.headers.get("Content-Length") or 0)
        got = 0
        while True:
            buf = r.read(1 << 16)
            if not buf:
                break
            f.write(buf)
            h.update(buf)
            got += len(buf)
            if total:
                print(f"\r  {got * 100 // total:3d}%", end="", flush=True)
    print()
    if h.hexdigest() != STOCK_ZIP_SHA256:
        tmp.unlink(missing_ok=True)
        raise DumpError("the downloaded stock zip has an unexpected checksum")
    tmp.replace(dest)


def find_loaders(args) -> tuple[bytes, bytes]:
    force = args.any_loader
    if args.fdl1 or args.fdl2:
        if not (args.fdl1 and args.fdl2):
            raise DumpError("give both --fdl1 and --fdl2")
        f1, f2 = Path(args.fdl1).read_bytes(), Path(args.fdl2).read_bytes()
        check_loader("FDL1", f1, FDL1_SHA256, args.fdl1, force)
        check_loader("FDL2", f2, FDL2_SHA256, args.fdl2, force)
        return f1, f2
    if args.pac:
        p = Path(args.pac)
        if p.suffix.lower() == ".zip":
            f1, f2 = loaders_from_zip(p)
        else:
            ent = pac_extract(p)
            f1, f2 = ent["FDL"][0], ent["FDL2"][0]
        check_loader("FDL1", f1, FDL1_SHA256, str(p), force)
        check_loader("FDL2", f2, FDL2_SHA256, str(p), force)
        return f1, f2

    embedded = Path(getattr(sys, "_MEIPASS", "")) / "loaders"
    candidates = [embedded] + search_dirs() if getattr(sys, "_MEIPASS", None) else search_dirs()
    for d in candidates:
        for a, bname in (("fdl1.bin", "fdl2.bin"), ("FDL1.bin", "FDL2.bin")):
            p1, p2 = d / a, d / bname
            if p1.is_file() and p2.is_file():
                f1, f2 = p1.read_bytes(), p2.read_bytes()
                try:
                    check_loader("FDL1", f1, FDL1_SHA256, str(p1), False)
                    check_loader("FDL2", f2, FDL2_SHA256, str(p2), False)
                except DumpError as e:
                    dbg(f"skipping {d}: {e}")
                    continue
                log(f"loaders: {d}")
                return f1, f2
        for name in ("stock.pac",) + tuple(x.name for x in d.glob("*.pac")) if d.is_dir() else ():
            p = d / name
            if p.is_file():
                try:
                    ent = pac_extract(p)
                    f1, f2 = ent["FDL"][0], ent["FDL2"][0]
                    check_loader("FDL1", f1, FDL1_SHA256, str(p), False)
                    check_loader("FDL2", f2, FDL2_SHA256, str(p), False)
                except DumpError as e:
                    dbg(f"skipping {p}: {e}")
                    continue
                log(f"loaders: {p}")
                return f1, f2
        z = d / STOCK_ZIP_NAME
        if z.is_file():
            try:
                f1, f2 = loaders_from_zip(z)
                check_loader("FDL1", f1, FDL1_SHA256, str(z), False)
                check_loader("FDL2", f2, FDL2_SHA256, str(z), False)
            except (DumpError, zipfile.BadZipFile) as e:
                dbg(f"skipping {z}: {e}")
                continue
            log(f"loaders: {z}")
            return f1, f2

    if args.no_download:
        raise DumpError("no stock loaders found (give --pac or --fdl1/--fdl2)")
    z = cache_dir() / STOCK_ZIP_NAME
    download_stock_zip(z)
    f1, f2 = loaders_from_zip(z)
    check_loader("FDL1", f1, FDL1_SHA256, str(z), force)
    check_loader("FDL2", f2, FDL2_SHA256, str(z), force)
    return f1, f2


# --------------------------------------------------------------------------

def main(argv=None) -> int:
    global LOG, VERBOSE
    ap = argparse.ArgumentParser(
        prog="itel-dump",
        description="Read-only: copy the itel IT9220's UserImg (user.bin) off the phone.")
    ap.add_argument("-o", "--out", default=None,
                    help="output folder (default: itel-dump-<date> in the current folder)")
    ap.add_argument("--pac", help="stock .pac or the stock .zip to take the loaders from")
    ap.add_argument("--fdl1", help="FDL1 loader file (with --fdl2)")
    ap.add_argument("--fdl2", help="FDL2 loader file (with --fdl1)")
    ap.add_argument("--any-loader", action="store_true",
                    help="use loaders even if their sha256 is not the known stock one")
    ap.add_argument("--no-download", action="store_true",
                    help="never download the stock firmware")
    ap.add_argument("--transport", choices=("auto", "usb", "serial"), default="auto",
                    help="auto (default): libusb, or the Unisoc COM port on Windows")
    ap.add_argument("--wait", type=int, default=300,
                    help="seconds to wait for the phone to be plugged in (default 300)")
    ap.add_argument("--max", type=lambda s: int(s, 0), default=READ_MAX,
                    help=f"most bytes to read (default {READ_MAX:#x}; stops at the partition end)")
    ap.add_argument("-v", "--verbose", action="count", default=0)
    ap.add_argument("--version", action="version", version=f"itel-dump {VERSION}")
    args = ap.parse_args(argv)
    VERBOSE = args.verbose

    out_dir = Path(args.out or f"itel-dump-{time.strftime('%Y%m%d-%H%M%S')}")
    out_dir.mkdir(parents=True, exist_ok=True)
    LOG = open(out_dir / "itel-dump.log", "w", encoding="utf-8")
    log(f"itel-dump {VERSION} - read-only UserImg dump for the itel IT9220", quiet=True)
    print(f"itel-dump {VERSION}: copies user.bin off your itel IT9220. Nothing on the phone is changed.")
    log(f"output folder: {out_dir.resolve()}")

    t = None
    try:
        fdl1, fdl2 = find_loaders(args)
        finder = Finder(args.transport)
        if finder.usb is None and finder.serial is None:
            raise DumpError("no USB access available (libusb or pyserial missing)")
        dbg(f"libusb: {'yes' if finder.usb else 'no'}, COM ports: {'yes' if finder.serial else 'no'}")
        t = enter_download_mode(finder, args.wait)
        log(f"connected over {t.kind}. Download mode - you can let go of *.")
        b = connect_and_load(t, fdl1, fdl2)

        out = out_dir / "user.bin"
        log("reading UserImg (partition 0x80000004)...")
        n = read_partition(b, USERIMG_ID, out, args.max)
        if n == 0:
            raise DumpError("the phone returned no data for UserImg")
        data = out.read_bytes()
        sha = hashlib.sha256(data).hexdigest()
        (out_dir / "user.bin.sha256").write_text(f"{sha}  user.bin\n")
        log("")
        log(f"DONE: {out.resolve()}")
        log(f"  size   {n} bytes ({n:#x})")
        log(f"  sha256 {sha}")
        if sha in KNOWN_USERIMG:
            log(f"  this {KNOWN_USERIMG[sha]}")
        log("")
        log("Unplug the phone. If the screen stays dark, hold the red key or take")
        log("the battery out for a few seconds; it then boots normally.")
        return 0
    except DumpError as e:
        log(f"\nERROR: {e}")
        log(f"(details in {out_dir / 'itel-dump.log'}; run again with -v for more)")
        return 1
    except KeyboardInterrupt:
        log("\ncancelled")
        return 130
    finally:
        if t is not None:
            t.close()
        if LOG:
            LOG.close()


def pause_if_double_clicked() -> None:
    # A double-clicked Windows .exe closes its window at once; keep it open.
    if platform.system() == "Windows" and getattr(sys, "frozen", False) and len(sys.argv) == 1:
        try:
            input("\nPress Enter to close this window.")
        except EOFError:
            pass


if __name__ == "__main__":
    rc = main()
    pause_if_double_clicked()
    sys.exit(rc)
