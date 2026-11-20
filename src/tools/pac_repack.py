#!/usr/bin/env python3
"""Rebuild a Unisoc .pac firmware archive, optionally replacing partition images.

The .pac layout (see docs/01-device-facts.md) is simply:

    0x000            PAC_HEADER_T            2124 bytes
    0x84C            file table              nFileCount * 2580 bytes
    ...              payloads, back to back

The file table stores each payload's offset as a 64-bit value whose high word
is implicit (the running total of the preceding sizes).  When rewriting we keep
offsets monotonic and under 4 GiB, so the same reconstruction rule still works.

Usage:
    pac_repack.py <original.pac> <output.pac> [--replace FileID=newfile ...]

Example:
    pac_repack.py stock.pac patched.pac \\
        --replace KernelImg=build/kernel.payload.bin
"""

from __future__ import annotations

import argparse
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pac_extract import Pac, HEADER_SIZE, ENTRY_SIZE, PAC_MAGIC  # noqa: E402


def utf16(s: str, length: int) -> bytes:
    raw = s.encode("utf-16le")
    if len(raw) > length:
        raise ValueError(f"string too long for field: {s!r}")
    return raw + b"\0" * (length - len(raw))


def repack(src: str, dst: str, replacements: dict[str, str]) -> None:
    pac = Pac(src)
    h = pac.header

    with open(src, "rb") as fh:
        header = bytearray(fh.read(HEADER_SIZE))
        fh.seek(h["file_table_offset"])
        table = bytearray(fh.read(h["file_count"] * ENTRY_SIZE))

        # Collect the payloads we keep, in table order.
        payloads: list[tuple[int, bytes]] = []  # (entry index, data)
        for i, e in enumerate(pac.entries):
            if not (e.file_size > 0 and e.data_offset > 0):
                continue
            fh.seek(e.real_offset)
            data = fh.read(e.real_size)
            if e.file_id in replacements:
                data = open(replacements[e.file_id], "rb").read()
            payloads.append((i, data))

        # Recompute the low 32 bits of each payload offset.
        cursor = HEADER_SIZE + h["file_count"] * ENTRY_SIZE
        for i, data in payloads:
            base = i * ENTRY_SIZE
            struct.pack_into("<I", table, base + 1540, len(data))   # nFileSize
            struct.pack_into("<I", table, base + 1552, cursor & 0xFFFFFFFF)
            cursor += len(data)

        total = cursor
        # dwSize is the size the official tool expects; it tracks the payload
        # region rather than the whole file.
        struct.pack_into("<I", header, 48, total)

        with open(dst, "wb") as out:
            out.write(header)
            out.write(table)
            for _, data in payloads:
                out.write(data)

    print(f"wrote {dst} ({os.path.getsize(dst)} bytes)")
    for name, path in sorted(replacements.items()):
        print(f"  replaced {name} <- {path} ({os.path.getsize(path)} bytes)")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("original")
    ap.add_argument("output")
    ap.add_argument(
        "--replace",
        action="append",
        default=[],
        metavar="FileID=path",
        help="replace the payload of one File-ID (repeatable)",
    )
    args = ap.parse_args()

    replacements: dict[str, str] = {}
    for spec in args.replace:
        if "=" not in spec:
            print(f"error: --replace expects FileID=path, got {spec!r}", file=sys.stderr)
            return 2
        fid, path = spec.split("=", 1)
        if not os.path.exists(path):
            print(f"error: {path} does not exist", file=sys.stderr)
            return 2
        replacements[fid] = path

    repack(args.original, args.output, replacements)
    return 0


if __name__ == "__main__":
    sys.exit(main())
