#!/usr/bin/env python3
"""Build a Unisoc DHTB container around a raw payload.

Inverse of dhtb_strip.py.  The layout is the one BOOT1 enforces:

    0x000  char  magic[4]   "DHTB"      (0x42544844)
    0x004  u32   version    (must be 1)
    0x030  u32   payload_len
    0x100  0x100 reserved, zero filled
    0x200  ...   payload

BOOT1 checks the magic and the version and nothing else, so as long as those
two fields are right, whatever we put in the payload becomes the running OS.

Usage:
    dhtb_pack.py <payload.bin> [-o out.bin] [--version 1]
"""

from __future__ import annotations

import argparse
import struct
import sys

DHTB_MAGIC = b"DHTB"
HEADER_SIZE = 0x200
PAYLOAD_OFFSET = 0x200


def build(payload: bytes, version: int = 1) -> bytes:
    hdr = bytearray(HEADER_SIZE)
    hdr[0:4] = DHTB_MAGIC
    struct.pack_into("<I", hdr, 4, version)
    struct.pack_into("<I", hdr, 0x30, len(payload))
    return bytes(hdr) + payload


def build_padded(payload: bytes, version: int = 1, pad_to: int | None = None) -> bytes:
    """Build a container, optionally padded so the file matches a stock image.

    The stock KERNEL_IMG partition image is 12.7 MB.  If we ship a 1.4 KB
    image instead, the flasher writes far fewer bytes into a fixed-size NAND
    partition.  That works, but padding the *payload* (and updating
    payload_len to match) keeps every invariant identical to stock:

        payload_len == filesize - 0x200

    and BOOT1 copies exactly the same number of blocks it always did.
    """
    if pad_to is not None and pad_to > len(payload):
        payload = payload + b"\0" * (pad_to - len(payload))
    return build(payload, version)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("payload")
    ap.add_argument("-o", "--out", required=True)
    ap.add_argument("--version", type=int, default=1)
    ap.add_argument(
        "--pad-to",
        type=int,
        default=None,
        metavar="BYTES",
        help="pad the payload with zeros to this size (keep the file the same "
             "length as the stock partition image)",
    )
    args = ap.parse_args()

    payload = open(args.payload, "rb").read()
    blob = build_padded(payload, args.version, args.pad_to)

    with open(args.out, "wb") as fh:
        fh.write(blob)

    # Sanity check: the same fields BOOT1 reads.
    magic, version = struct.unpack_from("<4sI", blob, 0)
    (plen,) = struct.unpack_from("<I", blob, 0x30)
    ok = magic == DHTB_MAGIC and version == args.version
    print(
        f"{args.out}: {len(blob)} bytes  magic={magic!r} version={version} "
        f"payload_len={plen} (0x{plen:X})  header+payload={HEADER_SIZE + plen}"
    )
    print(f"  BOOT1 would load this at 0x80E65E00 and enter it at 0x80E66000")
    print(f"  self-check: {'OK' if ok and HEADER_SIZE + plen == len(blob) else 'FAILED'}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
