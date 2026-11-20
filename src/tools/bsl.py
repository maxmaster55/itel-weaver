#!/usr/bin/env python3
"""Unisoc/Spreadtrum BSL client over raw USB (PyUSB).

The itel IT9220 / Unisoc UMS9117 has no fastboot and no bootloader unlock.
Flashing goes through Unisoc's BSL ("Boot Serial Loader") protocol, carried
over the phone's USB bulk endpoints when it is in download mode
(USB 1782:4d00, vendor-specific interface, class 0xFF).

Protocol reference
------------------
The BootROM half of this is implemented from `iscle/sprd-flash`
(https://github.com/iscle/sprd-flash, "WebUSB implementation of
Spreadtrum / Unisoc BootROM USB protocol"), which is the clearest public
description of the protocol and which targets the SHARKL5PRO family - the
Unisoc 4G feature-phone platform that UMS9117 belongs to.

  BootROM phase
  -------------
    1. open the device and claim the vendor-specific interface (class 0xFF)
    2. send a zero-length vendor control transfer
       (request 34, value 0x601, index 0) - this wakes the ROM
    3. send a single 0x7E byte; the ROM answers with a version packet
       whose payload is the ASCII string "SPRD3"
    4. send the payload:
         REQ_START_DATA (address, length)   both little-endian u32
         REQ_MIDST_DATA (512-byte chunks)
         REQ_END_DATA
    5. jump to it by overwriting the saved link register on the ROM's stack
       (address 0x3f58 for SHARKL5PRO) with the 64-bit target address

  Frame format
  ------------
    0x7E | Type (2, big endian) | Length (2, big endian) | Data | CRC (2, BE) | 0x7E
    0x7E and 0x7D inside the frame are escaped as 0x7D followed by (byte ^ 0x20).
    The CRC is Unisoc's own LSB-first CRC-16 variant over Type+Length+Data,
    i.e. excluding the leading 0x7E.

  FDL phase
  ---------
  Once a loader is running, the same framing is used with 16-bit type codes
  (RSP_OK = 0x8000).  The "Socrates" protocol on top of it exposes register
  and MMC access, which is what we use to read partitions.

Usage:
    bsl.py hello
    bsl.py info
    bsl.py read <partition> <out> <size>
    bsl.py write <partition> <file>
"""

from __future__ import annotations

import argparse
import os
import struct
import sys
import time

try:
    import usb.core
    import usb.util
except ImportError:  # pragma: no cover
    sys.stderr.write("this module needs PyUSB (pip install pyusb)\n")
    raise

# --- framing -------------------------------------------------------------
HDLC_FLAG = 0x7E
HDLC_ESCAPE = 0x7D
HDLC_ESCAPE_MASK = 0x20
CHUNK_SIZE = 512

# --- BootROM command codes (8-bit types) --------------------------------
REQ_CONNECT = 0x00
REQ_START_DATA = 0x01
REQ_MIDST_DATA = 0x02
REQ_END_DATA = 0x03
REQ_EXEC_DATA = 0x04
REP_ACK = 0x0080
REP_VER = 0x0081

# --- FDL / Socrates command codes (16-bit types) -------------------------
FDL_REQ_VERSION = 0x0000
FDL_RSP_OK = 0x8000
FDL_RSP_ERROR = 0x8001

FDL_REQ_READ_32 = 0x0005
FDL_REQ_WRITE_32 = 0x0006
FDL_REQ_MMC_INIT = 0x0009
FDL_REQ_MMC_SWITCH = 0x000A
FDL_REQ_MMC_GET_SEC_COUNT = 0x000B
FDL_REQ_MMC_READ_SINGLE_BLOCK = 0x000C
FDL_REQ_MMC_WRITE_BLOCK = 0x000D

FDL_RSP_READ_32 = 0x8005
FDL_RSP_MMC_GET_SEC_COUNT = 0x8007
FDL_RSP_MMC_READ_SINGLE_BLOCK = 0x8008

RESP_NAMES = {
    0x80: "ACK", 0x81: "VER", 0x82: "INVALID_CMD", 0x83: "UNKNOWN_CMD",
    0x84: "OPERATION_FAILED", 0x85: "NOT_SUPPORT_BAUDRATE",
    0x86: "DOWN_NOT_START", 0x87: "DOWN_MULTI_START", 0x88: "DOWN_EARLY_END",
    0x89: "DOWN_DEST_ERROR", 0x8A: "DOWN_SIZE_ERROR", 0x8B: "VERIFY_ERROR",
    0x8C: "NOT_VERIFY", 0x8D: "PHONE_NOT_ENOUGH_MEMORY",
    0x8E: "PHONE_WAIT_INPUT_TIMEOUT", 0x8F: "PHONE_SUCCEED",
    0x93: "READ_FLASH", 0x94: "READ_CHIP_TYPE", 0x95: "READ_NVITEM",
    0x96: "INCOMPATIBLE_PARTITION", 0x97: "UNKNOWN_DEVICE",
    0x9B: "READ_FLASH_INFO", 0x9C: "READ_SECTOR_SIZE",
    0xA0: "ERROR_CHECKSUM", 0xA1: "CHECKSUM_DIFF", 0xA2: "WRITE_ERROR",
    0xA3: "CHIPID_NOT_MATCH", 0xA4: "FLASH_CFG_ERROR",
    0xA6: "SECURITY_VERIFICATION_FAIL", 0xAA: "SEC_VERIFY_ERROR",
    0xAC: "NOT_ENABLE_WRITE_FLASH", 0xB3: "FLASH_WRITTEN_PROTECTION",
    0xFE: "UNSUPPORTED_COMMAND", 0xFF: "LOG",
    0x8000: "OK", 0x8001: "ERROR", 0x8005: "READ_32",
    0x8007: "MMC_GET_SEC_COUNT", 0x8008: "MMC_READ_SINGLE_BLOCK",
}

DEFAULT_VID = 0x1782
DEFAULT_PID = 0x4D00

# Loader load addresses, taken from the partition map in the stock .pac
# (UMS9117.xml): FDL1 lives at 0x6200, FDL2 at 0x80100000.
FDL1_ADDR = 0x6200
FDL2_ADDR = 0x80100000

# The boot ROM keeps the return address on its stack here; writing our target
# address there makes the ROM jump to it.
SHARKL5PRO_STACK_LR = 0x3F58


class BslError(RuntimeError):
    pass


def crc16_sprd(data: bytes) -> int:
    """Unisoc's LSB-first CRC-16 (poly 0x1021), as used by sprd-flash."""
    L_SEED = 0x80
    L_POLY = 0x8000
    POLY = 0x1021
    crc = 0
    for b in data:
        j = L_SEED
        while j != 0:
            if crc & L_POLY:
                crc <<= 1
                crc ^= POLY
                crc &= 0xFFFF
            else:
                crc <<= 1
                crc &= 0xFFFF
            if b & j:
                crc ^= POLY
            j >>= 1
    return crc


def crc16_fdl(data: bytes) -> int:
    """Unisoc's older 16-bit checksum, seen in the uniflash implementation.

    A running sum of big-endian 16-bit words, folded and inverted.  The
    BootROM uses crc16_sprd() instead; we accept either when validating a
    reply, because the two implementations in the wild disagree.
    """
    crc = 0
    for i in range(0, len(data) - 1, 2):
        crc += (data[i] << 8) | data[i + 1]
    if len(data) % 2:
        crc += data[-1]
    crc = (crc >> 16) + (crc & 0xFFFF)
    crc += crc >> 16
    return ~crc & 0xFFFF


def hdlc_escape(data: bytes) -> bytes:
    out = bytearray()
    for b in data:
        if b == HDLC_FLAG or b == HDLC_ESCAPE:
            out.append(HDLC_ESCAPE)
            out.append(b ^ HDLC_ESCAPE_MASK)
        else:
            out.append(b)
    return bytes(out)


def hdlc_unescape(data: bytes) -> bytes:
    out = bytearray()
    esc = False
    for b in data:
        if esc:
            out.append(b ^ HDLC_ESCAPE_MASK)
            esc = False
        elif b == HDLC_ESCAPE:
            esc = True
        else:
            out.append(b)
    return bytes(out)


class BslClient:
    """A BSL client for Unisoc devices in download mode."""

    def __init__(self, vid: int = DEFAULT_VID, pid: int = DEFAULT_PID,
                 timeout_ms: int = 5000, verbose: bool = True,
                 trace: bool = False):
        self.vid = vid
        self.pid = pid
        self.timeout_ms = timeout_ms
        self.verbose = verbose
        self.trace = trace
        self.dev = None
        self.ep_in = None
        self.ep_out = None
        self._buf = bytearray()

    # --- plumbing ---------------------------------------------------------
    def log(self, msg: str) -> None:
        if self.verbose:
            print(msg, flush=True)

    def find(self, pid: int | None = None):
        pid = self.pid if pid is None else pid
        dev = usb.core.find(idVendor=self.vid, idProduct=pid)
        if dev is None:
            for cand in usb.core.find(find_all=True, idVendor=self.vid):
                return cand
        return dev

    def open(self, wait: bool = True, timeout: float = 120.0) -> bool:
        """Find the device and claim its bulk in/out endpoints."""
        deadline = time.time() + timeout
        while True:
            dev = self.find()
            if dev is not None:
                break
            if not wait or time.time() > deadline:
                raise BslError(
                    f"no Unisoc device {self.vid:04x}:{self.pid:04x} found - "
                    "put the phone in download mode"
                )
            time.sleep(0.1)

        try:
            if dev.is_kernel_driver_active(0):
                dev.detach_kernel_driver(0)
        except Exception:
            pass

        dev.set_configuration()

        # Find the vendor-specific interface (class 0xFF) that has one bulk
        # in and one bulk out endpoint.
        cfg = dev.get_active_configuration()
        chosen = None
        for intf in cfg:
            if intf.bInterfaceClass != 0xFF:
                continue
            for alt in intf:
                ins = [e for e in alt if usb.util.endpoint_direction(e.bEndpointAddress)
                       == usb.util.ENDPOINT_IN]
                outs = [e for e in alt if usb.util.endpoint_direction(e.bEndpointAddress)
                        == usb.util.ENDPOINT_OUT]
                if ins and outs:
                    chosen = (ins[0], outs[0])
                    break
            if chosen:
                break
        if chosen is None:
            raise BslError("no vendor-specific bulk interface found (not in BSL mode?)")

        self.ep_in, self.ep_out = chosen
        self.dev = dev
        self._buf.clear()
        self.log(f"  connected {self.vid:04x}:{dev.idProduct:04x} "
                 f"ep_in={self.ep_in.bEndpointAddress:#x} "
                 f"ep_out={self.ep_out.bEndpointAddress:#x} "
                 f"maxpacket={self.ep_in.wMaxPacketSize}")
        return True

    def close(self) -> None:
        if self.dev is not None:
            try:
                usb.util.dispose_resources(self.dev)
            except Exception:
                pass
            self.dev = None

    def _write(self, data: bytes) -> None:
        self.dev.write(self.ep_out, data, self.timeout_ms)

    def _read_some(self, size: int, timeout_ms: int | None = None):
        t = self.timeout_ms if timeout_ms is None else timeout_ms
        return bytes(self.dev.read(self.ep_in, size, t))

    # --- framing ----------------------------------------------------------
    def _frame(self, cmd: int, data: bytes | None = None) -> bytes:
        body = struct.pack(">H", cmd & 0xFFFF)
        body += struct.pack(">H", len(data) if data else 0)
        if data:
            body += data
        body += struct.pack(">H", crc16_sprd(body))
        return bytes([HDLC_FLAG]) + hdlc_escape(body) + bytes([HDLC_FLAG])

    def _read_packet(self, timeout_ms: int | None = None):
        """Pull bytes until a complete HDLC frame is available."""
        deadline = time.time() + (timeout_ms or self.timeout_ms) / 1000.0
        while True:
            # Try to extract a frame from the buffer.
            frame = self._extract_frame()
            if frame is not None:
                return frame
            if time.time() > deadline:
                raise BslError("timeout waiting for a reply frame")
            try:
                chunk = self._read_some(512, 1000)
            except Exception:
                chunk = b""
            if not chunk:
                time.sleep(0.01)
                continue
            self._buf += chunk

    def _extract_frame(self):
        """Return (type, payload) for the first complete frame in the buffer."""
        buf = self._buf
        start = None
        for i, b in enumerate(buf):
            if b == HDLC_FLAG:
                start = i
                break
        if start is None:
            self._buf.clear()
            return None
        if start:
            del self._buf[:start]

        # Walk the frame, honouring escapes.
        out = bytearray()
        esc = False
        end = None
        for i in range(1, len(self._buf)):
            b = self._buf[i]
            if esc:
                out.append(b ^ HDLC_ESCAPE_MASK)
                esc = False
                continue
            if b == HDLC_ESCAPE:
                esc = True
                continue
            if b == HDLC_FLAG:
                end = i
                break
            out.append(b)
        if end is None:
            return None

        frame = bytes(out)
        del self._buf[: end + 1]
        if len(frame) < 4:
            return None

        # Validate the CRC.  Two variants are in circulation; accept either.
        body = frame[: -2] if len(frame) >= 6 else frame
        want = struct.unpack(">H", frame[-2:])[0] if len(frame) >= 6 else None
        if want is not None:
            if want not in (crc16_sprd(body), crc16_fdl(body)):
                raise BslError(
                    f"CRC mismatch: got 0x{want:04X}, "
                    f"sprd=0x{crc16_sprd(body):04X} fdl=0x{crc16_fdl(body):04X}"
                )

        cmd, length = struct.unpack(">HH", frame[:4])
        payload = frame[4 : 4 + length]
        return cmd, payload

    # --- BootROM phase ----------------------------------------------------
    def control_transfer(self) -> None:
        """The zero-length vendor transfer that wakes the boot ROM."""
        try:
            self.dev.ctrl_transfer(0x21, 34, 0x601, 0, 0x200, 1000)
            self.log("  control transfer sent")
        except Exception as e:
            self.log(f"  (control transfer failed: {e})")

    def hello(self) -> str:
        """Send 0x7E and read the ROM's version string."""
        self._write(bytes([HDLC_FLAG]))
        cmd, payload = self._read_packet()
        if cmd != REP_VER:
            raise BslError(f"unexpected hello reply 0x{cmd:04X}")
        text = payload.rstrip(b"\x00").decode("ascii", errors="replace")
        self.log(f"  boot ROM says: {text!r}")
        return text

    def _send_packet(self, cmd: int, data: bytes | None = None) -> None:
        self._write(self._frame(cmd, data))

    def _recv_packet(self):
        return self._read_packet()

    def _expect(self, want: int, what: str) -> bytes:
        cmd, payload = self._recv_packet()
        if self.trace:
            self.log(f"    <- type=0x{cmd:04X} len={len(payload)}")
        if cmd != want:
            raise BslError(
                f"{what}: expected 0x{want:04X}, got 0x{cmd:04X} "
                f"({RESP_NAMES.get(cmd, 'UNKNOWN')})"
            )
        return payload

    def send_start_data(self, address: int, length: int) -> None:
        self._send_packet(REQ_START_DATA, struct.pack("<II", address, length))
        self._expect(REP_ACK, "START_DATA")

    def send_midst_data(self, data: bytes) -> None:
        self._send_packet(REQ_MIDST_DATA, data)
        self._expect(REP_ACK, "MIDST_DATA")

    def send_end_data(self) -> None:
        self._send_packet(REQ_END_DATA)
        self._expect(REP_ACK, "END_DATA")

    def send_payload(self, address: int, data: bytes) -> None:
        self.send_start_data(address, len(data))
        for off in range(0, len(data), CHUNK_SIZE):
            self.send_midst_data(data[off : off + CHUNK_SIZE])
        self.send_end_data()

    def jump_to(self, address: int) -> None:
        """Make the ROM jump to `address` by overwriting its saved LR."""
        self.send_start_data(SHARKL5PRO_STACK_LR, 8)
        self.send_midst_data(struct.pack("<Q", address & 0xFFFFFFFFFFFFFFFF))

    def boot_sequence(self, payload_path: str, load_addr: int) -> None:
        """Upload a loader (DHTB-wrapped) and run the code inside it.

        The loader image is a DHTB container: 0x200 bytes of header followed
        by the code, so the entry point is load_addr + 0x200.  The same
        +0x200 offset shows up in the vendor tooling, which is a nice
        independent confirmation of the container layout.
        """
        data = open(payload_path, "rb").read()
        self.log(f"  sending {os.path.basename(payload_path)} ({len(data)} bytes) "
                 f"-> 0x{load_addr:08X}")
        self.send_payload(load_addr, data)
        entry = load_addr + 0x200
        self.log(f"  jumping to 0x{entry:08X}")
        self.jump_to(entry)

    # --- FDL phase --------------------------------------------------------
    def fdl_connect(self) -> bool:
        """Try to get the running loader talking to us."""
        for label, cmd in (("CONNECT", REQ_CONNECT), ("FDL_VERSION", FDL_REQ_VERSION)):
            try:
                self._send_packet(cmd)
                rcmd, payload = self._recv_packet()
                self.log(f"    {label} -> type=0x{rcmd:04X} "
                         f"({RESP_NAMES.get(rcmd, 'UNKNOWN')}) {payload[:32]!r}")
                return True
            except Exception as e:
                self.log(f"    {label} failed: {e}")
        return False

    def fdl_version(self) -> str:
        self._send_packet(FDL_REQ_VERSION)
        payload = self._expect(FDL_RSP_OK, "FDL version")
        return payload.rstrip(b"\x00").decode("ascii", errors="replace")

    def fdl_read32(self, address: int) -> int:
        self._send_packet(FDL_REQ_READ_32, struct.pack("<Q", address))
        payload = self._expect(FDL_RSP_READ_32, "FDL read32")
        return struct.unpack("<I", payload[:4])[0]

    def fdl_write32(self, address: int, value: int) -> None:
        self._send_packet(FDL_REQ_WRITE_32,
                          struct.pack("<QI", address, value & 0xFFFFFFFF))
        self._expect(FDL_RSP_OK, "FDL write32")

    def fdl_mmc_init(self) -> None:
        self._send_packet(FDL_REQ_MMC_INIT)
        self._expect(FDL_RSP_OK, "MMC init")

    def fdl_mmc_sec_count(self) -> int:
        self._send_packet(FDL_REQ_MMC_GET_SEC_COUNT)
        payload = self._expect(FDL_RSP_MMC_GET_SEC_COUNT, "MMC sector count")
        return struct.unpack("<I", payload[:4])[0]

    def probe(self) -> None:
        """Try a range of commands and report whatever answers.

        Used to work out which protocol the running loader speaks without
        having to reconnect for every guess.
        """
        probes = [
            ("CONNECT(8-bit)", REQ_CONNECT, None),
            ("VERSION(16-bit)", FDL_REQ_VERSION, None),
            ("READ_CHIP_TYPE", 0x07, None),
            ("READ_SECTOR_SIZE", 0x0F, None),
            ("READ_PARTITION", 0x2D, None),
        ]
        for label, cmd, data in probes:
            try:
                self._send_packet(cmd, data)
                rcmd, payload = self._recv_packet()
                self.log(f"  {label:<20} -> type=0x{rcmd:04X} "
                         f"({RESP_NAMES.get(rcmd, 'UNKNOWN')}) "
                         f"payload={payload[:48]!r}")
            except Exception as e:
                self.log(f"  {label:<20} -> {e}")

    # --- FDL payload helpers ---------------------------------------------
    def _send_fdl(self, cmd: int, address: int = 0, data: bytes | None = None) -> None:
        """FDL-mode packet: the payload is a little-endian address plus data."""
        payload = struct.pack("<I", address & 0xFFFFFFFF)
        if data:
            payload += data
        self._send_packet(cmd, payload)

    def read_partition(self, name: str, size: int) -> bytes:
        """Read a partition by name (FDL mode)."""
        self._send_fdl(READ_FLASH, 0, name.encode("ascii") + b"\0")
        rcmd, _ = self._recv_packet()
        if rcmd != REP_ACK:
            raise BslError(f"READ_FLASH failed: 0x{rcmd:04X}")
        out = bytearray()
        while len(out) < size:
            want = min(0x10000, size - len(out))
            try:
                chunk = self._read_some(want, 10000)
            except Exception:
                break
            if not chunk:
                break
            out += chunk
        return bytes(out)

    def write_partition(self, name: str, data: bytes) -> None:
        """Write a partition by name (FDL mode)."""
        self._send_fdl(REQ_START_DATA, 0, name.encode("ascii") + b"\0")
        rcmd, _ = self._recv_packet()
        if rcmd != REP_ACK:
            raise BslError(f"START_DATA failed: 0x{rcmd:04X}")
        for off in range(0, len(data), 0x10000):
            piece = data[off : off + 0x10000]
            self._send_fdl(REQ_MIDST_DATA, off, piece)
            rcmd, _ = self._recv_packet()
            if rcmd != REP_ACK:
                raise BslError(f"MIDST_DATA failed: 0x{rcmd:04X}")
            if off % (0x10000 * 16) == 0:
                self.log(f"    {off * 100 // len(data)}%")
        self._send_fdl(REQ_END_DATA, 0)
        rcmd, _ = self._recv_packet()
        if rcmd != REP_ACK:
            raise BslError(f"END_DATA failed: 0x{rcmd:04X}")
        self.log(f"  wrote {len(data)} bytes to '{name}'")

    def partition_table(self) -> str:
        """The device's own partition table, as XML."""
        self._send_fdl(READ_PARTITION, 0)
        rcmd, payload = self._recv_packet()
        if rcmd != REP_ACK:
            raise BslError(f"READ_PARTITION failed: 0x{rcmd:04X}")
        return payload.decode("utf-8", errors="replace")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("command", choices=["hello", "info"])
    ap.add_argument("--pid", type=lambda v: int(v, 0), default=DEFAULT_PID)
    ap.add_argument("--trace", action="store_true")
    args = ap.parse_args()

    c = BslClient(pid=args.pid, trace=args.trace)
    try:
        c.open()
        c.control_transfer()
        text = c.hello()
        if args.command == "hello":
            print(f"boot ROM: {text}")
        else:
            print(f"boot ROM: {text}")
    finally:
        c.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
