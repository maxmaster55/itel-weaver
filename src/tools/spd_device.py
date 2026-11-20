#!/usr/bin/env python3
"""Detect a Unisoc (Spreadtrum) phone in download mode.

The itel IT9220 has no fastboot.  To flash it, put it in download mode:
power it off completely, hold the boot key (Volume Down on most Unisoc
feature phones) and plug in the USB cable while holding.  It then enumerates
as USB 1782:4d00.

Usage:
    spd_device.py            # list what is on the bus right now
    spd_device.py --wait     # poll until a Unisoc device shows up
"""

from __future__ import annotations

import argparse
import sys
import time

UNISOC_VID = 0x1782
PIDS = {
    0x4D00: "download mode (FDL1 running / BSL ready)",
    0x5D00: "FDL2 running",
    0x3D00: "download mode (secondary)",
    0x1D00: "ROM / BROM (boot ROM)",
}


def find_usb_devices():
    try:
        import usb.core
    except ImportError:
        print("pyusb is not available in this interpreter", file=sys.stderr)
        print("run inside the nix dev shell: nix develop -c ...", file=sys.stderr)
        return []

    out = []
    for dev in usb.core.find(find_all=True):
        vid = dev.idVendor
        pid = dev.idProduct
        try:
            name = usb.util.get_string(dev, dev.iProduct)
        except Exception:
            name = ""
        out.append((vid, pid, name))
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--wait", action="store_true", help="poll until the phone appears")
    ap.add_argument("--timeout", type=int, default=120)
    args = ap.parse_args()

    deadline = time.time() + args.timeout
    while True:
        devs = find_usb_devices()
        unisoc = [d for d in devs if d[0] == UNISOC_VID]

        for vid, pid, name in unisoc:
            desc = PIDS.get(pid, "unknown mode")
            print(f"  UNISOC {vid:04x}:{pid:04x}  {desc}  {name}")
        for vid, pid, name in devs:
            if vid != UNISOC_VID:
                print(f"  other  {vid:04x}:{pid:04x}  {name}")

        if unisoc:
            print("\nPhone detected in download mode.")
            return 0

        if not args.wait:
            print("\nNo Unisoc device found.")
            print("Enter download mode: power OFF, hold Volume Down, plug in USB.")
            return 1

        if time.time() > deadline:
            print(f"\nTimed out after {args.timeout}s waiting for a Unisoc device.")
            return 1
        print(".", end="", flush=True)
        time.sleep(2)


if __name__ == "__main__":
    sys.exit(main())
