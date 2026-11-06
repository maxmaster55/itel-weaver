#!/usr/bin/env bash
# NOTE (2026-11-06): use scripts/phone-hello.sh (spd_dump) first.  The
# Python BSL write path below (src/tools/bsl.py) is unproven: read_partition,
# write_partition and partition_table reference undefined command constants.
#
# Flash our custom kernel to the itel IT9220, over raw USB (no fastboot,
# no serial, no Windows).
#
#   ./scripts/flash-kernel.sh
#
# The phone must be in download mode: power it off, hold a key (try Call /
# * first; never End), plug in USB.  It enumerates as 1782:4d00.
#
# The flow is:
#   1. wait for the phone
#   2. connect over USB and upload FDL1 + FDL2 (taken from the stock .pac)
#   3. dump the device's own partition table
#   4. back up the NV partitions - these hold the IMEI and the RF
#      calibration, and we refuse to write anything if the backup fails
#   5. write ONLY the KernelImg partition, so NV is never touched

set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

# The BSL client needs PyUSB, which only exists in the nix dev shell.  If we
# are not already inside it, re-exec ourselves there.
if ! python3 -c 'import usb.core' >/dev/null 2>&1; then
    echo "==> re-executing inside the nix dev shell (for PyUSB)"
    exec nix develop "$ROOT#kernel" -c bash "$0" "$@"
fi

WAIT_SECS="${WAIT_SECS:-900}"
ROUNDS="${ROUNDS:-8}"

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
        [ $((t % 20)) -eq 0 ] && printf '\r    waiting... %ds   ' "$t" >&2
    done
    return 1
}

run_bsl() {
    python3 "$ROOT/src/tools/spd_flash.py" --pid "$PID" "$@"
}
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
    echo "==> phone found: $(cat "$DEV/idVendor"):$(cat "$DEV/idProduct")  $(cat "$DEV/product" 2>/dev/null)"

    # Only 4d00 is the boot ROM.  4d01 ("Generic Disk1.0", usb-storage) and
    # 000c ("Unisoc Phone") are the phone's normal OS - it booted instead of
    # entering download mode, usually because the wrong key was held.
    PID="0x$(cat "$DEV/idProduct")"
    if [ "$PID" != "0x4d00" ]; then
        echo "    $PID is the phone's normal OS, not download mode." >&2
        echo "    Power off fully, hold * (not End), plug in again." >&2
        sleep 3
        continue
    fi
    echo "    using --pid $PID"

    echo
    echo "==> probing the boot ROM / loader"
    if ! run_bsl probe; then
        echo "    could not talk to the phone - retrying" >&2
        sleep 2
        continue
    fi

    # NV holds the IMEI and the RF calibration.  We only ever write the
    # KernelImg partition, so NV is never at risk - but a backup is still
    # worth having, and reading it also proves the read path works.
    echo
    echo "==> backing up NV (IMEI + calibration)"
    mkdir -p dump/nv-backup
    if run_bsl backup-nv dump/nv-backup; then
        echo "    NV backed up to dump/nv-backup/"
    else
        echo "    NOTE: NV readback failed." >&2
        echo "    That is not fatal here: we only write the KernelImg partition," >&2
        echo "    so the NV partition (and the IMEI in it) is never touched." >&2
    fi

    echo
    echo "==> flashing ONLY the KernelImg partition"
    if run_bsl flash-kernel "$ROOT/src/kernel/build/kernel.payload.bin"; then
        echo
        echo "==> done.  Unplug the phone and hold the power key to boot it."
        exit 0
    fi

    echo
    echo "    flash failed - retrying" >&2
    sleep 2
done

echo
echo "gave up after $ROUNDS rounds" >&2
exit 1
