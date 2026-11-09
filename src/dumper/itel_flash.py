#!/usr/bin/env python3
"""itel-flash: write a UserImg (user.bin) to the itel IT9220. WRITES THE PHONE.

Writes ONE partition: UserImg (id 0x80000004). The partition id is fixed in
this program; it cannot write BOOT0, BOOT1, KernelImg, NV or anything else,
and it never sends erase or repartition commands (FDL2 erases UserImg itself
inside the write).

Steps, each one logged:
  1. Check the image: a stock-shaped DHTB UserImg, exactly 0x1180000 bytes,
     0xFF after the payload. Anything else is refused.
  2. Show the image's sha256 and ask you to type its first 8 characters.
  3. Hold * and plug in: download mode, stock FDL1/FDL2 into RAM (same as
     itel-dump, which this program reuses).
  4. Back up what is on the phone now (read UserImg to backup-user.bin).
  5. Write the image (START_DATA / MIDST_DATA / END_DATA to 0x80000004).
  6. Read UserImg back and compare its sha256 with the image.

Why a bad image is recoverable (docs/14-userimg-recovery.md): the hold-*
download listener lives in KernelImg and runs before any UserImg code, so
even a broken UserImg still lets you run this program again with the stock
backup:

    itel-flash --restore user.bin      (your 2026-11-06 / 2026-11-09 dump)

Run with --help for options.
"""

from __future__ import annotations

import argparse
import hashlib
import struct
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import itel_dump as d  # noqa: E402

VERSION = "1.0.0"

PART_ID = 0x80000004          # UserImg. The only partition this program writes.
PART_SIZE = 0x1180000
HDR = 0x200
WRITE_STEP = 0x1000
ERASE_TIMEOUT_MS = 30000      # FDL2 erases the partition inside START_DATA
STOCK_SHA256 = "efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf"


class FlashError(Exception):
    pass


def check_image(img: bytes) -> list[str]:
    """The same rules as src/re/userimg_image.py check."""
    errs = []
    if len(img) != PART_SIZE:
        errs.append(f"length {len(img):#x}, the UserImg partition is {PART_SIZE:#x}")
    if img[:4] != b"DHTB":
        errs.append("not a DHTB image (bad magic)")
        return errs
    ver = int.from_bytes(img[4:8], "little")
    size = int.from_bytes(img[0x30:0x34], "little")
    if ver != 1:
        errs.append(f"DHTB version {ver}, stock is 1")
    if any(img[8:0x30] + img[0x34:HDR]):
        errs.append("header has non-zero bytes outside magic/version/size")
    end = HDR + size
    if end > len(img):
        errs.append(f"payload end {end:#x} past the image end")
    elif any(b != 0xFF for b in img[end:]):
        errs.append("bytes after the payload are not all 0xFF")
    return errs


def write_userimg(b: d.Bsl, img: bytes) -> None:
    """START/MIDST/END_DATA to the UserImg partition (spd_dump write_data)."""
    old = b.timeout
    b.timeout = ERASE_TIMEOUT_MS
    try:
        d.log(f"erasing and writing UserImg ({len(img)} bytes); the erase takes a while...")
        b.call(d.CMD_START_DATA, struct.pack(">II", PART_ID, len(img)), "write start (erase)")
        off, last = 0, 0.0
        serial = getattr(b.t, "kind", "") == "serial"
        while off < len(img):
            n = min(WRITE_STEP, len(img) - off)
            # Over a COM port (no zero-length packet possible) keep frames off
            # 512-byte multiples, as the loader upload does. Over libusb send
            # whole 4 KiB blocks, exactly like scripts/userimg-write.sh.
            while serial and n > 1 and d.encoded_len(struct.pack(">HH", d.CMD_MIDST_DATA, n)
                                          + img[off:off + n] + b"\0\0") % 512 == 0:
                n -= 1
            b.call(d.CMD_MIDST_DATA, img[off:off + n], f"write @{off:#x}")
            off += n
            now = time.monotonic()
            if now - last > 0.5:
                print(f"\r  wrote {off / 1048576:6.2f} MiB", end="", flush=True)
                last = now
        print(f"\r  wrote {off / 1048576:6.2f} MiB", flush=True)
        b.call(d.CMD_END_DATA, b"", "write end")
    finally:
        b.timeout = old


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def confirm(digest: str, args) -> None:
    if args.yes_sha256:
        if args.yes_sha256.lower() != digest:
            raise FlashError("--yes-sha256 does not match the image")
        return
    print()
    print("This WRITES the phone's UserImg partition.")
    try:
        got = input(f"Type the first 8 characters of the sha256 ({digest[:4]}...) to go on: ")
    except EOFError:
        got = ""
    if got.strip().lower() != digest[:8]:
        raise FlashError("not confirmed; nothing was written")


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(
        prog="itel-flash",
        description="Write a UserImg (user.bin) to the itel IT9220, then read it back and compare. "
                    "Only the UserImg partition can be written.")
    ap.add_argument("image", nargs="?", help="the UserImg to write (e.g. user-census-68d21f19.bin)")
    ap.add_argument("--restore", metavar="STOCK_USER_BIN",
                    help="write your stock backup back; refuses anything but the stock sha256 "
                         f"({STOCK_SHA256[:8]}...)")
    ap.add_argument("--yes-sha256", metavar="SHA256",
                    help="skip the typed confirmation by giving the image's full sha256")
    ap.add_argument("--no-backup", action="store_true",
                    help="do not read the phone's current UserImg before writing")
    ap.add_argument("-o", "--out", default=None,
                    help="folder for the log, backup and read-back (default itel-flash-<date>)")
    ap.add_argument("--pac", help="stock .pac or .zip to take the loaders from")
    ap.add_argument("--fdl1", help="FDL1 loader file (with --fdl2)")
    ap.add_argument("--fdl2", help="FDL2 loader file (with --fdl1)")
    ap.add_argument("--no-download", action="store_true", help="never download the stock firmware")
    ap.add_argument("--transport", choices=("auto", "usb", "serial"), default="auto")
    ap.add_argument("--wait", type=int, default=300, help="seconds to wait for the phone")
    ap.add_argument("-v", "--verbose", action="count", default=0)
    ap.add_argument("--version", action="version", version=f"itel-flash {VERSION}")
    args = ap.parse_args(argv)
    args.any_loader = False
    d.VERBOSE = args.verbose

    path = args.restore or args.image
    if not path or (args.restore and args.image):
        ap.error("give one IMAGE, or --restore STOCK_USER_BIN")

    out_dir = Path(args.out or f"itel-flash-{time.strftime('%Y%m%d-%H%M%S')}")
    out_dir.mkdir(parents=True, exist_ok=True)
    d.LOG = open(out_dir / "itel-flash.log", "w", encoding="utf-8")
    d.log(f"itel-flash {VERSION}: writes the UserImg partition only", quiet=True)
    print(f"itel-flash {VERSION}: writes one UserImg to your itel IT9220 (UserImg partition only).")
    d.log(f"output folder: {out_dir.resolve()}")

    t = None
    try:
        img = Path(path).read_bytes()
        digest = sha(img)
        errs = check_image(img)
        if errs:
            raise FlashError(f"{path} is not a UserImg this phone can take:\n  " + "\n  ".join(errs))
        if args.restore and digest != STOCK_SHA256:
            raise FlashError(f"--restore wants the stock UserImg (sha256 {STOCK_SHA256}),\n"
                             f"  but {path} is {digest}")
        d.log(f"image   {Path(path).resolve()}")
        d.log(f"size    {len(img)} bytes")
        d.log(f"sha256  {digest}" + ("  (stock UserImg)" if digest == STOCK_SHA256 else ""))
        confirm(digest, args)

        fdl1, fdl2 = d.find_loaders(args)
        finder = d.Finder(args.transport)
        if finder.usb is None and finder.serial is None:
            raise FlashError("no USB access available (libusb or pyserial missing)")
        t = d.enter_download_mode(finder, args.wait)
        d.log(f"connected over {t.kind}. Download mode - you can let go of *.")
        b = d.connect_and_load(t, fdl1, fdl2)

        if not args.no_backup:
            bk = out_dir / "backup-user.bin"
            d.log("backing up the UserImg that is on the phone now...")
            n = d.read_partition(b, PART_ID, bk, PART_SIZE)
            bsha = sha(bk.read_bytes())
            d.log(f"  backup {bk.resolve()} ({n} bytes, sha256 {bsha})")
            if n != PART_SIZE:
                raise FlashError(f"backup read only {n} bytes; not writing")

        write_userimg(b, img)

        rb = out_dir / "readback-user.bin"
        d.log("reading UserImg back to verify...")
        n = d.read_partition(b, PART_ID, rb, PART_SIZE)
        got = sha(rb.read_bytes())
        d.log(f"  read back {n} bytes, sha256 {got}")
        if got != digest:
            d.log("")
            d.log("READ-BACK MISMATCH. The phone's UserImg is not the image.")
            d.log("Do not panic: hold * and plug in again, and run")
            d.log("  itel-flash --restore <your stock user.bin>")
            return 1
        d.log("")
        d.log("VERIFIED: the phone's UserImg now equals the image.")
        d.log("The phone is still running the download loader. Unplug it, take the")
        d.log("battery out for a few seconds, put it back and power on with the red key")
        d.log("(USB unplugged). If it shows a repeating logo, restore with:")
        d.log("  itel-flash --restore <your stock user.bin>")
        return 0
    except (FlashError, d.DumpError, OSError) as e:
        d.log(f"\nERROR: {e}")
        d.log(f"(details in {out_dir / 'itel-flash.log'}; run again with -v for more)")
        return 1
    except KeyboardInterrupt:
        d.log("\ncancelled")
        return 130
    finally:
        if t is not None:
            t.close()
        if d.LOG:
            d.LOG.close()


if __name__ == "__main__":
    rc = main()
    d.pause_if_double_clicked()
    sys.exit(rc)
