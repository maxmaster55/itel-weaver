#!/usr/bin/env bash
# Run a RAM app on the phone (default: the Living Pixels test; APP=weaveros
# runs the WeaverOS shell).  NOTHING is written to flash:
# the app is loaded into RAM where FDL2 normally goes and runs from there.
# Unplug (or pull the battery) to get the stock phone back.
#
#   SPD_NOSUDO=1 ./scripts/phone-living.sh      (start first, then plug in holding *)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SPD="$ROOT/tools/bin/spd_dump"
LIBC="$ROOT/tools/bin/libc_server"
PROBE="$ROOT/src/tools/t117_probe.py"
FDL1="$ROOT/work/loaders/fdl1.bin"
# APP picks the program; BIN is its file (APP must survive the re-exec
# into the nix shell below, so it is never overwritten).
case "${APP:-living}" in
    weaveros) BIN="$ROOT/os/phone/weaveros.bin"; NAME=weaveros ;;
    *) BIN="$ROOT/os/ramtest/living.bin"; NAME=living ;;
esac
WORK="$ROOT/os/ramtest/work"     # pinmap.bin + keymap.bin from our kernel dump

for f in "$SPD" "$LIBC" "$FDL1" "$BIN" "$WORK/pinmap.bin"; do
    [ -e "$f" ] || { echo "missing $f - build it: nix develop .#kernel -c os/ramtest/build.sh (or os/phone/build.sh)" >&2; exit 1; }
done
if ! python3 -c 'import usb.core' >/dev/null 2>&1; then
    exec nix develop "$ROOT#kernel" -c bash "$0" "$@"
fi
SUDO=sudo; [ "${SPD_NOSUDO:-0}" = 1 ] && SUDO=

echo "==> step 1: plug in now, holding *"
$SUDO python3 -u "$PROBE" --autodl --enter 2>&1 | grep -v -- '-> 7e 00 00 00 00 08 00 fe 82 7e'

echo "==> step 2: FDL1 (stock) + $(basename "$BIN") into RAM at 0x80100000"
$SUDO "$SPD" --wait 30 ${SPDARGS:-} keep_charge 1 fdl "$FDL1" 0x6200 fdl "$BIN" 0x80100000

echo "==> step 3: libc_server (Ctrl-C to stop; the phone keeps animating until unplugged)"
cd "$WORK"
# FPARGS: fpdoom system options (LCD SPI mode etc.).
# The default spi_mode 3 read LCD ID 0x00ff00 on this phone (2026-11-06).
# stdbuf: line-buffer the phone's printf output even when logged to a file.
exec $SUDO stdbuf -oL "$LIBC" --wait 10 -- --bright ${BRIGHT:-50} ${FPARGS:---spi_mode 1} "$NAME" "$@"
