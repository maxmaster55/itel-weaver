#!/usr/bin/env python3
"""Make a UserImg patch plan that points two stock menu shortcuts at your own site.

The stock OS (not WeaverOS) has a few menu items that just open a fixed web
address in the stock browser (docs/history.md). This script re-points the two that
are live in the phone build (sha256 efb33902...e8cf):

    menu item 0xa1  ->  URL table slot 0x13  (stock: transsion.mobi e-warranty)
    menu item 0xa2  ->  URL table slot 0x14  (stock: carlcare.afmobitek.com)

The new address is written over dead strings (URL slots 0..4, old China
portal links that nothing reads), and the two table slots are changed to
point at it. Nothing else in the image changes.

Usage:
    stock_hub_plan.py URL [--base USER_BIN] [--slots 13,14] > plan.json
    python3 src/re/userimg_image.py build plan.json user-hub.bin

The URL must be plain ASCII, at most 160 bytes, and start with http:// or
https://. Restore stock any time with `itel-flash-linux --restore user.bin`.
"""
import argparse
import hashlib
import json
import struct
import sys

LOAD = 0x88000000
BASE_SHA256 = "efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf"

URL_TABLE = 0x881B27D4          # const char *urls[23], read by 0x8805c5d0(index)
SLOT_ADDR = {0x13: 0x88CBE998,  # stock pointers, checked before patching
             0x14: 0x88CBE9C8}
# Strings of slots 0..4 sit back to back here; only slots 0x13..0x16 are ever
# read (0x8805c5d0 is called with 0x13..0x16 only, and 0x15/0x16 build their
# URL elsewhere), so these 168 bytes are free.
FREE = 0x88CBE704
FREE_END = 0x88CBE7AC           # first byte of slot 5's string (kept)
MAX_URL = 160


def off(addr):
    return addr - LOAD


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("url")
    ap.add_argument("--base", default="dump/backup-20261106-093440/user.bin")
    ap.add_argument("--slots", default="13,14",
                    help="hex URL slots to re-point (13 = e-warranty item, 14 = Carlcare item)")
    a = ap.parse_args(argv)

    url = a.url.strip()
    try:
        raw = url.encode("ascii")
    except UnicodeEncodeError:
        raise SystemExit("URL must be plain ASCII")
    if not (url.startswith("http://") or url.startswith("https://")):
        raise SystemExit("URL must start with http:// or https://")
    if len(raw) > MAX_URL or any(c <= 0x20 or c >= 0x7F for c in raw):
        raise SystemExit(f"URL must be at most {MAX_URL} printable bytes, no spaces")

    img = open(a.base, "rb").read()
    if hashlib.sha256(img).hexdigest() != BASE_SHA256:
        raise SystemExit(f"{a.base} is not the phone's stock user.bin (sha256 efb33902...)")

    slots = [int(s, 16) for s in a.slots.split(",") if s.strip()]
    for s in slots:
        if s not in SLOT_ADDR:
            raise SystemExit(f"slot {s:#x} is not one this script knows (13 or 14)")

    old = img[off(FREE):off(FREE_END)]
    new = raw + b"\0" * (len(old) - len(raw))
    patches = [{"off": hex(off(FREE)), "orig": old.hex(), "new": new.hex(),
                "why": "hub URL over dead China-portal strings (URL slots 0..4)"}]
    for s in slots:
        p = URL_TABLE + 4 * s
        cur = struct.unpack_from("<I", img, off(p))[0]
        if cur != SLOT_ADDR[s]:
            raise SystemExit(f"slot {s:#x} holds {cur:#x}, expected {SLOT_ADDR[s]:#x}")
        patches.append({"off": hex(off(p)), "orig": struct.pack("<I", cur).hex(),
                        "new": struct.pack("<I", FREE).hex(),
                        "why": f"menu shortcut URL slot {s:#x} -> hub URL"})

    json.dump({"base": a.base, "base_sha256": BASE_SHA256, "patches": patches},
              sys.stdout, indent=1)
    print()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
