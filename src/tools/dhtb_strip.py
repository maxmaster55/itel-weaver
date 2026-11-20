#!/usr/bin/env python3
"""Strip the Unisoc DHTB container from a partition image.

Every code partition in a UMS9117 .pac (FDL1, FDL2, BOOT0, BOOT1, KERNEL_IMG,
USER_IMG, ...) is wrapped in a "DHTB" container:

    0x000  char  magic[4]   "DHTB"
    0x004  u32   version    (1)
    0x030  u32   payload_len
    0x100  ...   reserved, zero filled (256 bytes)
    0x200  ...   payload    (payload_len bytes)

Note the payload starts at 0x200, not 0x100: there are two 256-byte header
blocks before the code.  `payload_len == filesize - 0x200` holds for every
image in this firmware.

Usage:
    dhtb_strip.py <image.bin> [-o out.bin] [--info]
"""

from __future__ import annotations

import argparse
import os
import struct
import sys

DHTB_MAGIC = b"DHTB"
HEADER_SIZE = 0x200
RESERVED_SIZE = 0x100


def parse(data: bytes) -> tuple[int, int]:
    """Return (version, payload_len) for a DHTB image."""
    if data[:4] != DHTB_MAGIC:
        raise ValueError("not a DHTB image (no magic)")
    (version,) = struct.unpack_from("<I", data, 4)
    (plen,) = struct.unpack_from("<I", data, 0x30)
    return version, plen


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("image")
    ap.add_argument("-o", "--out", help="write the stripped payload here")
    ap.add_argument("--info", action="store_true", help="only print the header")
    args = ap.parse_args()

    data = open(args.image, "rb").read()
    version, plen = parse(data)
    payload = data[HEADER_SIZE : HEADER_SIZE + plen]

    print(f"{os.path.basename(args.image)}")
    print(f"  DHTB version   : {version}")
    print(f"  payload length : {plen} (0x{plen:X})")
    print(f"  file size      : {len(data)}")
    print(f"  header+payload : {HEADER_SIZE + plen} "
          f"({'exact' if HEADER_SIZE + plen == len(data) else 'MISMATCH'})")
    print(f"  reserved block : {RESERVED_SIZE} bytes at 0x{0x100:X}, "
          f"all-zero: {not any(data[0x100:0x200])}")
    if payload:
        print(f"  payload head   : {' '.join('%02x' % b for b in payload[:32])}")
        printable = sum(1 for b in payload[:4096] if 32 <= b < 127 or b in (9, 10, 13))
        print(f"  printable ratio: {printable / min(4096, len(payload)):.1%} "
              f"(first 4 KiB)")

    if args.info:
        return 0

    out = args.out or (os.path.splitext(args.image)[0] + ".payload.bin")
    with open(out, "wb") as fh:
        fh.write(payload)
    print(f"  -> wrote {out} ({len(payload)} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
