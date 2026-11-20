#!/usr/bin/env python3
"""Wrap a raw ARM code blob in a minimal ELF32 so IDA auto-analyses it correctly.

Loading a flat binary into IDA defaults to a 64-bit data segment, so every
instruction is decoded as DCQ/DCB and no functions are ever created.  A
well-formed ELF32 with EM_ARM gets the right processor, endianness and bitness,
and IDA's auto-analysis works.

Usage:
    elf_wrap.py <raw.bin> [-o out.elf] [--base 0x80000000] [--thumb]

The output is a static executable with a single PT_LOAD segment.  e_entry is
set to <base> (or <base>|1 for Thumb, which is how IDA detects Thumb code).
"""

from __future__ import annotations

import argparse
import struct
import sys

EI_CLASS32 = 1
EI_DATA_LSB = 1
EV_CURRENT = 1
ET_EXEC = 2
EM_ARM = 40
EF_ARM_EABI_VER5 = 0x05000000

PT_LOAD = 1
PF_X = 1
PF_R = 4
PF_W = 2

EHDR_SIZE = 52
PHDR_SIZE = 32
PAGE = 0x1000


def build_elf(payload: bytes, base: int, thumb: bool) -> bytes:
    # Keep p_vaddr congruent to p_offset mod PAGE so the segment maps cleanly.
    data_off = PAGE + (base % PAGE)

    ehdr = struct.pack(
        "<16sHHIIIIIHHHHHH",
        b"\x7fELF" + bytes([EI_CLASS32, EI_DATA_LSB, EV_CURRENT, 0]) + b"\0" * 8,
        ET_EXEC,
        EM_ARM,
        EV_CURRENT,
        base | (1 if thumb else 0),
        EHDR_SIZE,        # e_phoff
        0,                # e_shoff
        EF_ARM_EABI_VER5,
        EHDR_SIZE,
        PHDR_SIZE,
        1,                # e_phnum
        40,               # e_shentsize
        0,                # e_shnum
        0,                # e_shstrndx
    )

    phdr = struct.pack(
        "<IIIIIIII",
        PT_LOAD,
        data_off,
        base,
        base,
        len(payload),
        len(payload),
        PF_R | PF_X,
        PAGE,
    )

    return ehdr + phdr + b"\0" * (data_off - len(ehdr) - len(phdr)) + payload


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("raw")
    ap.add_argument("-o", "--out", required=True)
    ap.add_argument("--base", default="0x80000000")
    ap.add_argument("--thumb", action="store_true")
    args = ap.parse_args()

    base = int(args.base, 0)
    payload = open(args.raw, "rb").read()
    elf = build_elf(payload, base, args.thumb)

    with open(args.out, "wb") as fh:
        fh.write(elf)

    print(
        f"{args.out}: ELF32 ARM {'Thumb' if args.thumb else 'ARM'} "
        f"base=0x{base:X} entry=0x{base | (1 if args.thumb else 0):X} "
        f"payload={len(payload)} bytes"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
