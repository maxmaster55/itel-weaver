#!/usr/bin/env python3
"""Characterise the UMS9117 boot ROM's USB handshake in one plug-in.

spd_dump sends a single 0x7E "check baud" byte, waits 1 s for the
BSL_REP_VER frame ("SPRD3"), and exits.  On the itel IT9220 that reply
never arrives; instead, after ~10 tries, the phone returns all of our 0x7E
bytes at once and leaves download mode (2026-11-06, battery in and out).

This probe keeps ONE connection open for the whole ~12 s window and runs a
sequence of handshake variants, logging every byte with a timestamp, so a
single plug-in tells us which variant the ROM actually answers.

Read-only: it only sends handshake bytes and, if the ROM answers, a
CONNECT frame.  It never uploads or writes anything.

    python3 src/tools/t117_probe.py            # start it, THEN plug in (hold *)
"""

from __future__ import annotations

import struct
import sys
import time

import usb.core
import usb.util

VID, PID = 0x1782, 0x4D00
T0 = time.monotonic()


def ts() -> str:
    return f"{time.monotonic() - T0:7.3f}s"


def crc16_sprd(data: bytes) -> int:
    """Boot ROM CRC: CRC-16/XMODEM, poly 0x1021, init 0 (spd_dump's spd_crc16)."""
    crc = 0
    for b in data:
        crc ^= b << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021) & 0xFFFF if crc & 0x8000 else (crc << 1) & 0xFFFF
    return crc


def frame(cmd: int, payload: bytes = b"") -> bytes:
    body = struct.pack(">HH", cmd, len(payload)) + payload
    body += struct.pack(">H", crc16_sprd(body))
    out = bytearray([0x7E])
    for b in body:
        if b in (0x7D, 0x7E):
            out += bytes([0x7D, b ^ 0x20])
        else:
            out.append(b)
    out.append(0x7E)
    return bytes(out)


class Probe:
    def __init__(self, dev):
        self.dev = dev
        try:
            if dev.is_kernel_driver_active(0):
                dev.detach_kernel_driver(0)
        except Exception:
            pass
        try:
            dev.set_configuration()
        except usb.core.USBError as e:
            print(f"{ts()}  set_configuration: {e} (continuing)")
        cfg = dev.get_active_configuration()
        print(f"{ts()}  config {cfg.bConfigurationValue}, {cfg.bNumInterfaces} interface(s)")
        self.ep_in = self.ep_out = None
        for intf in cfg:
            eps = [(e.bEndpointAddress, usb.util.endpoint_type(e.bmAttributes), e.wMaxPacketSize) for e in intf]
            print(f"{ts()}  intf {intf.bInterfaceNumber} class {intf.bInterfaceClass:#04x} "
                  f"sub {intf.bInterfaceSubClass:#04x} eps {[(hex(a), t, m) for a, t, m in eps]}")
            for e in intf:
                if usb.util.endpoint_type(e.bmAttributes) != usb.util.ENDPOINT_TYPE_BULK:
                    continue
                if usb.util.endpoint_direction(e.bEndpointAddress) == usb.util.ENDPOINT_IN:
                    self.ep_in = self.ep_in or e
                else:
                    self.ep_out = self.ep_out or e
            try:
                usb.util.claim_interface(dev, intf.bInterfaceNumber)
            except Exception as e:
                print(f"{ts()}  claim {intf.bInterfaceNumber}: {e}")
        if not (self.ep_in and self.ep_out):
            raise SystemExit("no bulk endpoints")
        print(f"{ts()}  bulk in {self.ep_in.bEndpointAddress:#x} out {self.ep_out.bEndpointAddress:#x}")

    def ctrl(self, value: int) -> None:
        try:
            self.dev.ctrl_transfer(0x21, 34, value, 0, None, 500)
            print(f"{ts()}  ctrl SET_CONTROL_LINE_STATE value={value:#06x} ok")
        except usb.core.USBError as e:
            print(f"{ts()}  ctrl value={value:#06x}: {e}")

    def send(self, data: bytes, zlp: bool = False) -> None:
        try:
            n = self.dev.write(self.ep_out, data, 500)
            print(f"{ts()}  -> {data.hex(' ')}  ({n} B)")
            if zlp:
                self.dev.write(self.ep_out, b"", 500)
                print(f"{ts()}  -> (zero-length packet)")
        except usb.core.USBError as e:
            print(f"{ts()}  send failed: {e}")
            raise

    def drain(self, seconds: float) -> bytes:
        got = bytearray()
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            try:
                chunk = bytes(self.dev.read(self.ep_in, 512, 200))
            except usb.core.USBTimeoutError:
                continue
            except usb.core.USBError as e:
                print(f"{ts()}  recv error: {e}")
                raise
            if chunk:
                print(f"{ts()}  <- {chunk.hex(' ')}  {chunk!r}")
                got += chunk
        return bytes(got)


def is_ver(buf: bytes) -> bool:
    return b"SPRD" in buf or b"\x00\x81" in buf


def main() -> int:
    if usb.core.find(idVendor=VID, idProduct=PID) is not None:
        print("phone already in download mode - waiting for it to drop so we catch a fresh window")
        while usb.core.find(idVendor=VID, idProduct=PID) is not None:
            time.sleep(0.05)
    print("waiting for 1782:4d00 - plug the phone in now, holding *")
    dev = None
    while dev is None:
        dev = usb.core.find(idVendor=VID, idProduct=PID)
        if dev is None:
            time.sleep(0.02)
    global T0
    T0 = time.monotonic()
    print(f"{ts()}  found bus {dev.bus} addr {dev.address} speed {dev.speed}")
    p = Probe(dev)

    if "--autodl" in sys.argv:
        # The 4d00 window is the STOCK OS's boot-mode listener, not the ROM:
        # KERNEL_IMG run_mode.c sub_20004682 accepts a diag frame
        #   7E <seq:4> <len:2> FE <mode> 7E      (buf[7] == 0xFE, mode = buf[len-2])
        # and for mode 0x82 calls set_reset_mode(0x17) + reset, which makes
        # BOOT1 print "boot1 enter auto download" (hw_flag 0x17 in ADI reg
        # 0x40608E24 bits [8:4]) and serve the download protocol over USB.
        pkt = bytes([0x7E, 0, 0, 0, 0, 0x08, 0x00, 0xFE, 0x82, 0x7E])
        print(f"{ts()}  === run-mode packet: autodloader (0x82)")
        try:
            for k in range(60):
                p.send(pkt)
                p.drain(0.05)
        except usb.core.USBError:
            print(f"{ts()}  phone dropped off after the mode packet (expected: it is rebooting)")
        if "--enter" in sys.argv:
            # Just switch modes; the caller (spd_dump) takes it from here.
            # The download-mode device has bcdDevice 0x0202 (the listener is 0x0001).
            return 0
        # Wait for it to come back, in whatever mode.
        print(f"{ts()}  waiting for the phone to re-enumerate")
        end = time.monotonic() + 20
        dev2 = None
        while time.monotonic() < end and dev2 is None:
            dev2 = usb.core.find(idVendor=VID)
            if dev2 is None:
                time.sleep(0.02)
        if dev2 is None:
            print(f"{ts()}  did not come back within 20 s")
            return 1
        print(f"{ts()}  back as {dev2.idVendor:04x}:{dev2.idProduct:04x}")
        if dev2.idProduct != PID:
            return 0
        p2 = Probe(dev2)
        try:
            p2.ctrl(0x0601)
            for k in range(100):
                p2.send(b"\x7e")
                buf = p2.drain(0.05)
                if buf.strip(b"\x7e"):
                    print(f"\n{ts()}  *** reply after {k + 1} check-baud tries ***")
                    return 0
            print(f"{ts()}  auto-download mode did not answer check-baud")
        except usb.core.USBError:
            print(f"{ts()}  device gone")
        return 1

    if "--win" in sys.argv:
        # Mimic Windows: the Unisoc driver opens the phone as a COM port
        # (CDC SET_LINE_CODING 115200 8N1, then DTR|RTS), and
        # BMPlatform9.dll!sub_10014C20 then sends 7E with a 20 ms timeout,
        # up to 100 times ([Check Baud Times] CheckBaud=100, CheckBaudRom=20).
        # sprdvcom.sys (SprdVendorRequest=1, sub_11A88) sends exactly one
        # request on port open: 0x21/0x22, wValue (USBDI_ver_lo<<8)|1 =
        # 0x0601 on Win10, wIndex = interface.  No SET_LINE_CODING (the ROM
        # times that out, which wastes 0.5 s of the window).
        print(f"{ts()}  === windows-style open (0x0601) + 7E every 20 ms x100")
        try:
            p.ctrl(0x0601)
            p.drain(0.05)
            for k in range(100):
                p.send(b"\x7e")
                buf = p.drain(0.02)
                if buf.strip(b"\x7e"):
                    print(f"\n{ts()}  *** non-7E reply after {k + 1} tries ***")
                    if is_ver(buf):
                        p.send(frame(0x00))
                        p.drain(1.0)
                    return 0
            print(f"{ts()}  100 tries, no frame; listening")
            p.drain(15)
        except usb.core.USBError:
            print(f"{ts()}  device gone")
        return 1

    if "--hammer" in sys.argv:
        # What the Windows tool does: keep sending check-baud from the first
        # moment until the ROM answers, reading in between.
        print(f"{ts()}  === hammer: 7E every 100 ms")
        try:
            end = time.monotonic() + 20
            while time.monotonic() < end:
                p.send(b"\x7e")
                buf = p.drain(0.1)
                if buf.strip(b"\x7e"):
                    print(f"\n{ts()}  *** non-7E reply ***")
                    if is_ver(buf):
                        p.send(frame(0x00))
                        p.drain(1.0)
                    return 0
        except usb.core.USBError:
            print(f"{ts()}  device gone")
        return 1

    # Each variant: (label, action).  Stop at the first one the ROM answers.
    variants = [
        ("A  listen first (does the ROM talk unprompted?)", lambda: None),
        ("B  single 7E, no control transfer", lambda: p.send(b"\x7e")),
        ("C  single 7E + zero-length packet", lambda: p.send(b"\x7e", zlp=True)),
        ("D  CDC line state DTR|RTS (0x0003), then 7E", lambda: (p.ctrl(0x0003), p.send(b"\x7e"))),
        ("E  spd_dump's control (0x0601), then 7E", lambda: (p.ctrl(0x0601), p.send(b"\x7e"))),
        ("F  burst of 7E x 8", lambda: p.send(b"\x7e" * 8)),
        ("G  framed CONNECT (0x00) without check-baud", lambda: p.send(frame(0x00))),
    ]
    try:
        for label, act in variants:
            print(f"\n{ts()}  === {label}")
            act()
            buf = p.drain(1.2)
            if is_ver(buf):
                print(f"\n{ts()}  *** ROM answered to variant {label[0]} ***")
                print(f"{ts()}  sending CONNECT to confirm")
                p.send(frame(0x00))
                p.drain(1.0)
                return 0
        print(f"\n{ts()}  no variant got a version reply; listening until the phone leaves")
        p.drain(15)
    except usb.core.USBError:
        print(f"{ts()}  device gone")
    return 1


if __name__ == "__main__":
    sys.exit(main())
