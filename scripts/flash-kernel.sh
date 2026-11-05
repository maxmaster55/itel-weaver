#!/usr/bin/env bash
# Flash our custom kernel to the itel IT9220.
#
#   ./scripts/flash-kernel.sh              # flash only KernelImg (safe)
#   ./scripts/flash-kernel.sh --full       # flash the whole .pac
#
# Before flashing, the phone must be in download mode:
#   power off, hold a key (try Call / End / OK / 5 / 9 / #), plug in USB.
#
# We only ever write the KERNEL_IMG partition by default, so the NV
# partition — which holds the IMEI and the RF calibration — is never
# touched.  A full flash still works because the tooling backs up and
# restores NV, but the single-partition path is the one to use first.

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

PAC=firmware/patched.pac
MODE=single

for arg in "$@"; do
    case "$arg" in
        --full) MODE=full ;;
        *) echo "unknown option: $arg" >&2; exit 2 ;;
    esac
done

SPD="bun run tools/spd-tool-bun/index.ts"

echo "==> checking the phone is in download mode"
if ! ls /sys/bus/usb/devices/*/idVendor 2>/dev/null | xargs -r grep -l '^1782$' >/dev/null 2>&1; then
    echo "    no Unisoc device found."
    echo "    Power the phone OFF, hold a key, plug in USB.  Watch with:"
    echo "      ./scripts/watch-unisoc.sh"
    exit 1
fi
ls /sys/bus/usb/devices/*/idVendor 2>/dev/null | xargs -r grep -l '^1782$' | while read -r v; do
    d=$(dirname "$v")
    echo "    found $d: $(cat "$d/idVendor"):$(cat "$d/idProduct")  $(cat "$d/product" 2>/dev/null)"
done

echo
echo "==> backing up NV (IMEI + calibration)"
mkdir -p dump/nv-backup
$SPD backup-nv dump/nv-backup || {
    echo "    NV backup failed - aborting before any write." >&2
    exit 1
}

echo
echo "==> reading IMEI"
$SPD read-imei || echo "    (could not read IMEI; check the backup above)"

if [ "$MODE" = "single" ]; then
    echo
    echo "==> flashing ONLY the KernelImg partition"
    $SPD flash "$PAC" --only KernelImg
else
    echo
    echo "==> flashing the whole .pac"
    $SPD flash "$PAC"
fi

echo
echo "Done.  Unplug the phone and hold the power key to boot it."
