#!/usr/bin/env bash
# Put the device-specific inputs where the build and run scripts expect
# them. None of these are in git: they come from the stock firmware or from
# this phone, and identify the device.
#
#   ./scripts/setup-flasher.sh          (once: builds spd_dump, unpac, fphelper)
#   ./scripts/prepare-device-files.sh
#
# Produces:
#   work/loaders/fdl1.bin, fdl2.bin   stock loaders, from firmware/stock.pac
#   os/ramtest/work/pinmap.bin, keymap.bin
#                                     keypad/LCD maps, from the newest
#                                     dump/hello-*/ (scripts/phone-hello.sh)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
UNPAC="$ROOT/tools/bin/unpac"
PAC="$ROOT/firmware/stock.pac"
ZIP="$ROOT/firmware/Itel_IT9220_UMS9117_LS2404_EG_20240919_FSPD.zip"

[ -x "$UNPAC" ] || { echo "missing $UNPAC - run scripts/setup-flasher.sh" >&2; exit 1; }

if [ ! -f "$PAC" ]; then
    [ -f "$ZIP" ] || { echo "need firmware/stock.pac (or the stock zip $ZIP)" >&2; exit 1; }
    inner=$(unzip -Z1 "$ZIP" | grep -i '\.pac$' | head -1)
    echo "==> extracting $inner from the stock zip"
    unzip -p "$ZIP" "$inner" > "$PAC"
fi

echo "==> loaders from $(basename "$PAC")"
mkdir -p "$ROOT/work/loaders"
"$UNPAC" -d "$ROOT/work/loaders" extract "$PAC" FDL FDL2
ls -la "$ROOT/work/loaders"

hello=$(ls -d "$ROOT"/dump/hello-*/ 2>/dev/null | sort | while read -r d; do
    [ -f "$d/pinmap.bin" ] && [ -f "$d/keymap.bin" ] && echo "$d"; done | tail -1)
if [ -z "$hello" ]; then
    echo "no dump/hello-*/ with pinmap.bin + keymap.bin yet:" >&2
    echo "  run scripts/phone-hello.sh (phone plugged in holding *), then this again" >&2
    exit 1
fi
echo "==> keypad/LCD maps from $hello"
mkdir -p "$ROOT/os/ramtest/work"
cp "$hello/pinmap.bin" "$hello/keymap.bin" "$ROOT/os/ramtest/work/"
ls -la "$ROOT/os/ramtest/work"
