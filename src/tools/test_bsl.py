#!/usr/bin/env python3
"""Self-test for the BSL client: framing and CRC against known values."""

import struct
import sys
import os

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import bsl  # noqa: E402

fails = 0


def check(name, got, want):
    global fails
    ok = got == want
    if not ok:
        fails += 1
    print(f"  {'ok  ' if ok else 'FAIL'}  {name}: got {got!r}, want {want!r}")


print("CRC-16/XMODEM (poly 0x1021, init 0) over '123456789'")
check("crc16_ccitt", hex(bsl.crc16_ccitt(b"123456789")), "0x31c3")

print("\nHDLC escaping")
check("escape plain", bsl.hdlc_escape(b"AB"), b"AB")
check("escape 0x7e", bsl.hdlc_escape(b"\x7e"), b"\x7d\x5e")
check("escape 0x7d", bsl.hdlc_escape(b"\x7d"), b"\x7d\x5d")
check("unescape roundtrip", bsl.hdlc_unescape(bsl.hdlc_escape(b"\x7e\x7dAB")), b"\x7e\x7dAB")

print("\nFDL1 frame")
c = bsl.BslClient()
f = c._frame_fdl1(bsl.CONNECT)
check("magic", f[0], 0xAE)
check("length field", int.from_bytes(f[1:5], "little"), 12)
check("flow id", f[5], 0xFF)
check("total size", len(f), 8 + 12)
check("cmd", int.from_bytes(f[8:12], "little"), bsl.CONNECT)

print("\nFDL2 frame")
f = c._frame_fdl2(bsl.START_DATA, 0x1234, b"hi")
check("tag", f[0], 0x7E)
check("terminator", f[-1], 0x7E)
body = f[1:-1]
cmd, length = int.from_bytes(body[0:2], "big"), int.from_bytes(body[2:4], "big")
check("cmd", cmd, bsl.START_DATA)
check("payload length", length, 6)
check("address", int.from_bytes(body[4:8], "little"), 0x1234)
check("data", body[8:10], b"hi")
check("crc", int.from_bytes(body[10:12], "big"), bsl.crc16_ccitt(body[:10]))

print("\nFDL2 decode roundtrip")
c.transcode_bypass = False
# _decode_fdl2 returns the body: cmd(2) + len(2) + payload + crc(2)
check("decode", c._decode_fdl2(f), body)
# A request body is not a response, so the parser should reject it
check("parse rejects request body", c._parse_response(body), (0, b""))

print("\nresponse parsing tolerates both reply layouts")
# layout A (uniflash): BE16 code, BE16 length, payload
a = struct.pack(">HH", 0x80, 4) + b"ABCD"
check("layout A", c._parse_response(a), (0x80, b"ABCD"))
# layout B (spd-tool-bun): BYTE code, BYTE 0x00, payload
b = bytes([0x80, 0x00]) + b"ABCD"
check("layout B", c._parse_response(b), (0x80, b"ABCD"))

print("\nFDL1 reply parsing")
check("single trailing byte", c._parse_fdl1_response(bytes([0x80])), 0x80)
check("BE16 code", c._parse_fdl1_response(struct.pack(">HH", 0x80, 0)), 0x80)

print()
if fails:
    print(f"{fails} check(s) FAILED")
    sys.exit(1)
print("all checks passed")
