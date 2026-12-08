#!/usr/bin/env python3
"""Extract a flat binary from an ELF32 image.

Equivalent of `objcopy -O binary`, but without needing a cross binutils —
the host `objcopy` refuses ARM images ("Unable to recognise the
architecture").  The flat binary is what the Unisoc DHTB container carries:
the bytes of the PT_LOAD segments, in virtual-address order.

Usage:
    elf_to_bin.py <kernel.elf> [-o kernel.bin]
"""

from __future__ import annotations

import argparse
import os
import struct
import sys

PT_LOAD = 1
EHDR_SIZE = 52
PHDR_SIZE = 32


def segments(data: bytes):
    """Return [(vaddr, memsz, file_off, filesz)] for each PT_LOAD."""
    if data[:4] != b"\x7fELF":
        raise ValueError("not an ELF file")
    if data[4] != 1:
        raise ValueError("not ELF32")
    if data[5] != 1:
        raise ValueError("not little-endian")

    (e_phoff,) = struct.unpack_from("<I", data, 28)
    (e_phentsize,) = struct.unpack_from("<H", data, 42)
    (e_phnum,) = struct.unpack_from("<H", data, 44)
    if e_phentsize != PHDR_SIZE:
        raise ValueError(f"unexpected phentsize {e_phentsize}")

    out = []
    for i in range(e_phnum):
        base = e_phoff + i * PHDR_SIZE
        (p_type, p_offset, p_vaddr, _p_paddr, p_filesz, p_memsz, _flags, _align) = \
            struct.unpack_from("<IIIIIIII", data, base)
        if p_type == PT_LOAD:
            out.append((p_vaddr, p_memsz, p_offset, p_filesz))
    if not out:
        raise ValueError("no PT_LOAD segments")
    return out


def flat(data: bytes) -> bytes:
    segs = sorted(segments(data))
    # Everything from the lowest load address up, honouring gaps.
    base = segs[0][0]
    out = bytearray()
    cursor = base
    for vaddr, memsz, off, filesz in segs:
        if vaddr > cursor:
            out += b"\0" * (vaddr - cursor)
        chunk = data[off : off + filesz]
        out += chunk
        cursor = vaddr + max(memsz, filesz)
    return bytes(out)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("elf")
    ap.add_argument("-o", "--out", required=True)
    args = ap.parse_args()

    data = open(args.elf, "rb").read()
    blob = flat(data)

    with open(args.out, "wb") as fh:
        fh.write(blob)

    print(f"{args.out}: {len(blob)} bytes")
    for vaddr, memsz, off, filesz in sorted(segments(data)):
        print(f"  PT_LOAD vaddr=0x{vaddr:08X} filesz=0x{filesz:X} memsz=0x{memsz:X}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
