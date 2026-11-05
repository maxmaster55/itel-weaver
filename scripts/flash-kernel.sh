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

set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

PAC=firmware/patched.pac
MODE=single
WAIT_SECS="${WAIT_SECS:-900}"
ROUNDS="${ROUNDS:-6}"

for arg in "$@"; do
    case "$arg" in
        --full) MODE=full ;;
        *) echo "unknown option: $arg" >&2; exit 2 ;;
    esac
done

# bun lives in the nix store; find it whether or not we are in a dev shell.
BUN="$(command -v bun 2>/dev/null || true)"
if [ -z "$BUN" ]; then
    BUN="$(ls -d /nix/store/*bun-*/bin/bun 2>/dev/null | head -1)"
fi
[ -n "$BUN" ] || { echo "bun not found (nix develop .#kernel)" >&2; exit 1; }
SPD="$BUN run tools/spd-tool-bun/index.ts"

device_present() {
    local d
    for d in /sys/bus/usb/devices/*/; do
        [ -f "$d/idVendor" ] || continue
        if [ "$(cat "$d/idVendor" 2>/dev/null)" = "1782" ]; then
            echo "$d"
            return 0
        fi
    done
    return 1
}

wait_for_device() {
    local t=0 dev
    while [ "$t" -lt "$1" ]; do
        dev=$(device_present) && { echo "$dev"; return 0; }
        sleep 0.15
        t=$((t + 1))
        [ $((t % 20)) -eq 0 ] && printf '\r    waiting... %ds   ' "$t"
    done
    return 1
}

mkdir -p dump/nv-backup

for round in $(seq 1 "$ROUNDS"); do
    echo
    echo "=============================================================="
    echo " round $round/$ROUNDS - waiting for the phone"
    echo "   power the phone OFF, hold a key, plug in USB"
    echo "=============================================================="

    DEV=$(wait_for_device "$WAIT_SECS")
    if [ -z "$DEV" ]; then
        echo
        echo "    no Unisoc device appeared within ${WAIT_SECS}s." >&2
        exit 1
    fi

    echo
    echo "==> phone found"
    echo "    $(cat "$DEV/idVendor"):$(cat "$DEV/idProduct")  $(cat "$DEV/product" 2>/dev/null)"

    echo
    echo "==> backing up NV (IMEI + calibration)"
    if ! $SPD backup-nv dump/nv-backup; then
        echo "    NV backup failed - not writing anything." >&2
        sleep 3
        continue
    fi

    echo
    echo "==> reading IMEI"
    $SPD read-imei || echo "    (could not read IMEI; check dump/nv-backup)"

    if [ "$MODE" = "single" ]; then
        echo
        echo "==> flashing ONLY the KernelImg partition"
        $SPD flash "$PAC" --only KernelImg
    else
        echo
        echo "==> flashing the whole .pac"
        $SPD flash "$PAC"
    fi

    rc=$?
    if [ $rc -eq 0 ]; then
        echo
        echo "==> done.  Unplug the phone and hold the power key to boot it."
        exit 0
    fi

    echo
    echo "    flash returned $rc - retrying" >&2
    sleep 2
done

echo
echo "gave up after $ROUNDS rounds" >&2
exit 1
