#!/usr/bin/env python3
"""Unpack a Spreadtrum/Unisoc .pac firmware archive.

The .pac container is the format consumed by Unisoc's "SPD ResearchDownload"
and "SPD Upgrade Tool" (ResearchDownload / UpgradeDownload).  Layout, reverse
engineered from the reference implementation in tools/spd-tool-bun:

  PAC_HEADER_T (2124 bytes)
    0x000  char   szVersion[48]   UTF-16LE, e.g. "BP_R1.0.0"
    0x030  u32    dwSize          total payload size
    0x034  char   szPrdName[512]  UTF-16LE, e.g. "UMS9117"
    0x234  char   szPrdVer[512]   UTF-16LE
    0x434  i32    nFileCount
    0x438  u32    dwFileOffset    offset of the file table
    0x844  u32    dwMagic         0xfffafffa

  File table: nFileCount entries of 2580 bytes each
    +0x004 char szFileID[512]     UTF-16LE
    +0x204 char szFileName[512]   UTF-16LE
    +0x604 u32  nFileSize
    +0x608 i32  nFileFlag
    +0x610 u32  dwDataOffset      low 32 bits of a 64-bit offset
    +0x618 u32  dwCheckSum
    +0x624 u32  dwReserved[249]

The 64-bit payload offsets are stored as a low word plus an implicit carry:
each entry's high word is the running total of the preceding sizes.

Usage:
    pac_extract.py <firmware.pac> <outdir> [--list]
"""

from __future__ import annotations

import argparse
import os
import struct
import sys

PAC_MAGIC = 0xFFFAFFFA
HEADER_SIZE = 2124
ENTRY_SIZE = 2580
U32 = 0xFFFFFFFF
U64 = 0xFFFFFFFFFFFFFFFF


def _utf16(buf: bytes, off: int, length: int) -> str:
    raw = buf[off : off + length]
    return raw.decode("utf-16le", errors="replace").split("\0")[0]


class PacEntry:
    __slots__ = (
        "file_id",
        "file_name",
        "file_size",
        "file_flag",
        "data_offset",
        "checksum",
        "reserved",
        "real_offset",
        "real_size",
    )

    def __init__(self, **kw):
        for k in self.__slots__:
            setattr(self, k, kw.get(k))

    def __repr__(self) -> str:  # pragma: no cover - debugging aid
        return f"<{self.file_id} {self.file_name} size={self.real_size}>"


class Pac:
    def __init__(self, path: str):
        self.path = path
        self.size = os.path.getsize(path)
        self.entries: list[PacEntry] = []
        self.header: dict = {}
        self._parse()

    def _parse(self) -> None:
        with open(self.path, "rb") as fh:
            head = fh.read(HEADER_SIZE)
            if len(head) < HEADER_SIZE:
                raise ValueError("file shorter than PAC header")

            (magic,) = struct.unpack_from("<I", head, 2116)
            if magic != PAC_MAGIC:
                raise ValueError(
                    f"bad PAC magic 0x{magic:08x} at 0x844 (expected 0x{PAC_MAGIC:08x})"
                )

            (dw_size,) = struct.unpack_from("<I", head, 48)
            (n_count,) = struct.unpack_from("<i", head, 1076)
            (dw_file_offset,) = struct.unpack_from("<I", head, 1080)

            self.header = {
                "version": _utf16(head, 0, 48),
                "dwSize": dw_size,
                "product": _utf16(head, 52, 512),
                "firmware": _utf16(head, 564, 512),
                "file_count": n_count,
                "file_table_offset": dw_file_offset,
                "magic": magic,
            }

            fh.seek(dw_file_offset)
            table = fh.read(n_count * ENTRY_SIZE)
            if len(table) < n_count * ENTRY_SIZE:
                raise ValueError("file table truncated")

            for i in range(n_count):
                base = i * ENTRY_SIZE
                (n_size,) = struct.unpack_from("<I", table, base + 1540)
                (n_flag,) = struct.unpack_from("<i", table, base + 1544)
                (dw_off,) = struct.unpack_from("<I", table, base + 1552)
                (chk,) = struct.unpack_from("<I", table, base + 1560)
                self.entries.append(
                    PacEntry(
                        file_id=_utf16(table, base + 4, 512),
                        file_name=_utf16(table, base + 516, 512),
                        file_size=n_size,
                        file_flag=n_flag,
                        data_offset=dw_off,
                        checksum=chk,
                        reserved=struct.unpack_from("<249I", table, base + 1572),
                    )
                )

        self._resolve_offsets()

    def _resolve_offsets(self) -> None:
        """Rebuild 64-bit offsets/sizes from the stored low words."""
        real = [
            e for e in self.entries if e.file_size > 0 and e.data_offset > 0
        ]
        cur = 0
        for i, e in enumerate(real):
            low = e.data_offset
            off = (cur & ~U32) | low
            if off < cur:
                off += 0x100000000
            e.real_offset = off

            if i + 1 < len(real):
                next_low = real[i + 1].data_offset
            else:
                next_low = self.size & U32

            gap = (next_low - low) & U32
            e.real_size = gap

            if e.file_id == "Super":
                expected = 1024 * 1024
                for j, cur_e in enumerate(real):
                    low_start = cur_e.data_offset
                    if j + 1 < len(real):
                        low_end = real[j + 1].data_offset
                    else:
                        low_end = self.size & U32
                    expected += (low_end - low_start) & U32
                if self.size > expected + 0x80000000:
                    missing = self.size - expected
                    wraps = (missing + 0x80000000) // 0x100000000
                    e.real_size += wraps * 0x100000000

            cur = e.real_offset + e.real_size

    def extract(self, dest: str) -> list[str]:
        os.makedirs(dest, exist_ok=True)
        written = []
        with open(self.path, "rb") as fh:
            for e in self.entries:
                if not (e.file_size > 0 and e.data_offset > 0):
                    continue
                name = e.file_name or e.file_id or f"entry_{e.data_offset:08x}"
                # Keep the name flat; some PACs contain path separators.
                name = name.replace("\\", "_").replace("/", "_")
                # Several IDs can share a file name (e.g. KernelImg and WCNCODE
                # are both "EXEC_KERNEL_IMAGE.bin"), so prefix with the ID.
                if e.file_id and not name.startswith(f"{e.file_id}_"):
                    name = f"{e.file_id}_{name}"
                out = os.path.join(dest, name)
                fh.seek(e.real_offset)
                remaining = e.real_size
                with open(out, "wb") as dst:
                    while remaining > 0:
                        chunk = fh.read(min(1 << 20, remaining))
                        if not chunk:
                            break
                        dst.write(chunk)
                        remaining -= len(chunk)
                written.append(out)
        return written


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("pac")
    ap.add_argument("outdir")
    ap.add_argument("--list", action="store_true", help="only show the file table")
    args = ap.parse_args()

    pac = Pac(args.pac)
    h = pac.header
    print(f"PAC      : {os.path.basename(pac.path)}  ({pac.size} bytes)")
    print(f"  version   : {h['version']}")
    print(f"  product   : {h['product']}")
    print(f"  firmware  : {h['firmware']}")
    print(f"  dwSize    : {h['dwSize']}")
    print(f"  files     : {h['file_count']}")
    print()

    for e in pac.entries:
        if not (e.file_size > 0 and e.data_offset > 0):
            continue
        print(
            f"  [{e.file_id:<12}] {e.file_name:<28} "
            f"size={e.real_size:>10}  off=0x{e.real_offset:08x}  "
            f"flag={e.file_flag} cksum=0x{e.checksum:08x}"
        )

    if args.list:
        return 0

    print()
    written = pac.extract(args.outdir)
    print(f"extracted {len(written)} file(s) to {args.outdir}")
    for w in written:
        print(f"  {os.path.basename(w)}  ({os.path.getsize(w)} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
