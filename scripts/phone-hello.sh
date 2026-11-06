#!/usr/bin/env bash
# Read the phone's firmware back over USB.  READ-ONLY: nothing is written.
#
#   ./scripts/phone-hello.sh            (SPD_NOSUDO=1 if the udev rule is in)
#
# How the itel IT9220 actually enters download mode (verified 2026-11-06):
#
#   1. Holding * while plugging in USB starts the STOCK OS's boot-mode
#      listener, which shows up as 1782:4d00 with bcdDevice 0x0001.  It is
#      NOT the boot ROM: it ignores the BSL check-baud (0x7E), sends ten 7E
#      bytes after a few seconds and boots on.  That is why spd_dump kept
#      failing with "ver expected".
#   2. The listener (KERNEL_IMG run_mode.c) accepts a diag frame
#        7E 00 00 00 00 08 00 FE 82 7E      (type 0xFE "run mode", mode 0x82)
#      and answers it by setting reset mode 0x17 and rebooting.
#   3. BOOT1 sees mode 0x17 ("boot1 enter auto download") and comes back as
#      1782:4d00 with bcdDevice 0x0202, which speaks the normal BSL protocol
#      ("SPRD3") and stays connected.  spd_dump works from there.
#
# START THIS SCRIPT FIRST, then plug the phone in while holding *.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SPD="$ROOT/tools/bin/spd_dump"
FPH="$ROOT/tools/bin/fphelper_t117"
PROBE="$ROOT/src/tools/t117_probe.py"
FDL1="$ROOT/work/loaders/fdl1.bin"
FDL2="$ROOT/work/loaders/fdl2.bin"
OUT="$ROOT/dump/hello-$(date +%Y%m%d-%H%M%S)"

[ -x "$SPD" ] || { echo "missing $SPD - run scripts/setup-flasher.sh first" >&2; exit 1; }
for f in "$FDL1" "$FDL2"; do
    [ -f "$f" ] || { echo "missing $f (FDL/FDL2 extracted from firmware/stock.pac)" >&2; exit 1; }
done

# PyUSB lives in the project's .#kernel shell.
if ! python3 -c 'import usb.core' >/dev/null 2>&1; then
    exec nix develop "$ROOT#kernel" -c bash "$0" "$@"
fi

SUDO=sudo
[ "${SPD_NOSUDO:-0}" = 1 ] && SUDO=

mkdir -p "$OUT"
cd "$OUT"
echo "==> output: $OUT"

echo "==> step 1: waiting for the boot-mode listener - plug in now, holding *"
$SUDO python3 -u "$PROBE" --autodl --enter 2>&1 | grep -v -- '-> 7e 00 00 00 00 08 00 fe 82 7e' | tee enter.log

echo "==> step 2: download mode - loading the phone's own FDL1/FDL2 into RAM"
# keep_charge 1: stay powered from USB while the FDLs run.
# blk_size 0x1000: the stock UMS9117 FDL2 is happy with 4 KiB reads.
$SUDO "$SPD" --wait 30 --verbose 1 \
    keep_charge 1 fdl "$FDL1" 0x6200 \
    blk_size 0x1000 fdl "$FDL2" 0x80100000 \
    read_flash 0x80000001 0 auto boot0.bin \
    read_flash 0x80000002 0 auto boot1.bin \
    read_flash 0x80000003 0 auto kernel.bin \
    read_flash 0x80000004 0 auto user.bin \
    > spd_dump.log 2>&1 || { echo "spd_dump failed:"; tail -20 spd_dump.log; exit 1; }
grep -a "BSL_REP_VER" spd_dump.log || true

[ -n "$SUDO" ] && $SUDO chown "$(id -u):$(id -g)" ./* 2>/dev/null || true
ls -la

if [ -s kernel.bin ] && [ -x "$FPH" ]; then
    echo "==> extracting pinmap/keymap"
    "$FPH" kernel.bin unpack || echo "    (fphelper_t117 could not parse it - not fatal)"
fi
echo "==> done"
