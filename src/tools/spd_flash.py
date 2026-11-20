#!/usr/bin/env python3
"""Drive the itel IT9220 over USB using the BSL protocol.

Commands:
    probe                    boot the ROM, upload FDL1, then try a set of
                             commands and report what answers.  This is the
                             one to run first - it tells us which protocol
                             the loader speaks.
    info                     probe, then report chip id and the device's own
                             partition table
    backup-nv <dir>          read the NV/calibration partitions into <dir>
    flash-kernel <file>      write <file> to the KernelImg partition

The loaders (FDL1 and FDL2) are taken from the stock .pac, because they are
the ones that match this exact device.
"""

from __future__ import annotations

import argparse
import os
import re
import struct
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import bsl  # noqa: E402
from pac_extract import Pac  # noqa: E402

ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
STOCK_PAC = os.path.join(ROOT, "firmware", "stock.pac")
LOADER_DIR = os.path.join(ROOT, "work", "loaders")

# These are the DHTB-wrapped loader images: the ROM expects the container,
# and the code inside it starts 0x200 bytes in.
FDL1_FILE = os.path.join(LOADER_DIR, "fdl1.bin")
FDL2_FILE = os.path.join(LOADER_DIR, "fdl2.bin")

NV_NAMES = ("nv_w", "nv_c", "fixnv", "runtimenv", "prodnv", "phasecheck")


def ensure_loaders() -> tuple[str, str]:
    """Extract the wrapped FDL1/FDL2 from the stock .pac if not present."""
    if os.path.exists(FDL1_FILE) and os.path.exists(FDL2_FILE):
        return FDL1_FILE, FDL2_FILE
    if not os.path.exists(STOCK_PAC):
        raise SystemExit(f"missing {FDL1_FILE} and no stock .pac to extract from")
    print(f"extracting loaders from {os.path.basename(STOCK_PAC)}")
    pac = Pac(STOCK_PAC)
    os.makedirs(LOADER_DIR, exist_ok=True)
    for entry in pac.entries:
        if entry.file_id not in ("FDL", "FDL2"):
            continue
        with open(pac.path, "rb") as fh:
            fh.seek(entry.real_offset)
            data = fh.read(entry.real_size)
        out = FDL1_FILE if entry.file_id == "FDL" else FDL2_FILE
        with open(out, "wb") as fh:
            fh.write(data)
        print(f"  {entry.file_id} -> {os.path.basename(out)} ({len(data)} bytes, "
              f"magic {data[:4]!r})")
    return FDL1_FILE, FDL2_FILE


def boot(pid: int, trace: bool) -> bsl.BslClient:
    """Open the device and get FDL1 running."""
    fdl1, _fdl2 = ensure_loaders()
    c = bsl.BslClient(pid=pid, trace=trace)
    print("==> connecting")
    c.open()
    print("==> waking the boot ROM")
    c.control_transfer()
    print("==> hello")
    text = c.hello()
    if text and "SPRD" not in text:
        print(f"    (unexpected ROM banner {text!r}, continuing anyway)")
    print("==> uploading FDL1")
    c.boot_sequence(fdl1, bsl.FDL1_ADDR)
    return c


def cmd_probe(args) -> int:
    c = boot(args.pid, args.trace)
    try:
        print("==> probing the running loader")
        c.fdl_connect()
        c.probe()
        return 0
    finally:
        c.close()


def cmd_info(args) -> int:
    c = boot(args.pid, args.trace)
    try:
        c.probe()
        try:
            print(f"chip id     : 0x{c.fdl_read32(0):08X}")
        except Exception as e:
            print(f"chip id     : {e}")
        try:
            xml = c.partition_table()
            out = os.path.join(ROOT, "dump", "partition-table.xml")
            os.makedirs(os.path.dirname(out), exist_ok=True)
            with open(out, "w") as fh:
                fh.write(xml)
            print(f"partition table -> {out}")
            print(xml[:2000])
        except Exception as e:
            print(f"partition table: {e}")
        return 0
    finally:
        c.close()


def cmd_backup_nv(args) -> int:
    c = boot(args.pid, args.trace)
    try:
        os.makedirs(args.dest, exist_ok=True)
        for name in NV_NAMES:
            try:
                data = c.read_partition(name, args.size)
            except Exception as e:
                print(f"  {name:<12} failed: {e}")
                continue
            path = os.path.join(args.dest, f"{name}.bin")
            with open(path, "wb") as fh:
                fh.write(data)
            print(f"  {name:<12} {len(data)} bytes -> {path}")
        return 0
    finally:
        c.close()


def cmd_flash_kernel(args) -> int:
    c = boot(args.pid, args.trace)
    try:
        data = open(args.file, "rb").read()
        print(f"==> writing {len(data)} bytes to '{args.partition}'")
        c.write_partition(args.partition, data)
        return 0
    finally:
        c.close()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--pid", type=lambda v: int(v, 0), default=bsl.DEFAULT_PID)
    ap.add_argument("--trace", action="store_true", help="dump raw replies")
    sub = ap.add_subparsers(dest="cmd", required=True)

    sub.add_parser("probe")
    sub.add_parser("info")

    p = sub.add_parser("backup-nv")
    p.add_argument("dest", nargs="?", default=os.path.join(ROOT, "dump", "nv-backup"))
    p.add_argument("--size", type=int, default=1024 * 1024)

    p = sub.add_parser("flash-kernel")
    p.add_argument("file")
    p.add_argument("--partition", default="KernelImg")

    args = ap.parse_args()
    return {
        "probe": cmd_probe,
        "info": cmd_info,
        "backup-nv": cmd_backup_nv,
        "flash-kernel": cmd_flash_kernel,
    }[args.cmd](args)


if __name__ == "__main__":
    sys.exit(main())
