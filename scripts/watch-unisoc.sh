#!/usr/bin/env bash
# Watch for an itel IT9220 / Unisoc UMS9117 phone in download mode.
#
#   ./scripts/watch-unisoc.sh
#
# Why this polls fast
# -------------------
# For SC6531E / UMS9117 the phone connects as 1782:4d00 for only a very short
# time when USB is plugged in with the phone powered off, then falls back to
# charge mode.  Holding the correct boot key keeps it in download mode for
# much longer.  So even without knowing the boot key we can catch the window
# if we poll fast enough - hence the 0.1 s interval and the log file.
#
# Putting the phone in download mode
# ----------------------------------
#   1. Power the phone OFF completely (remove the battery if it is removable
#      and wait a few seconds).
#   2. Plug the USB cable in.
#   3. If it drops out after a second, unplug and try again holding a key:
#        - the green Call key
#        - the red End / power key
#        - the centre OK key
#        - left / right soft keys
#        - "5", "9", "#"
#      Hold it while the cable goes in.
#   4. If the battery is removable: unplug the cable, remove the battery,
#      plug the cable in, hold the key, then put the battery back in.

set -u

VID=1782
LOG="${LOG:-/tmp/itel-unisoc.log}"

scan() {
    local found=0 d v p prod desc
    for d in /sys/bus/usb/devices/*/; do
        [ -f "$d/idVendor" ] || continue
        v=$(cat "$d/idVendor" 2>/dev/null)
        p=$(cat "$d/idProduct" 2>/dev/null)
        prod=$(cat "$d/product" 2>/dev/null)
        found=1
        case "$p" in
            4d01) desc="NORMAL OS usb-storage (wrong key - not download mode)" ;;
            4d00) desc="BOOT ROM download mode (what we want)" ;;
            5d00) desc="FDL2 running" ;;
            1d00) desc="boot ROM (BROM)" ;;
            3d00) desc="download mode (secondary)" ;;
            *)    desc="unknown mode" ;;
        esac
        printf 'FOUND %s:%s  %s  [%s]  bus=%s dev=%s' \
            "$v" "$p" "$desc" "$prod" \
            "$(cat "$d/busnum" 2>/dev/null)" "$(cat "$d/devnum" 2>/dev/null)"
    done
    return $((1 - found))
}

# Snapshot every device on the bus, so we can see things that are NOT Unisoc
# too (a phone stuck in charge-only mode shows up as something else entirely).
snapshot() {
    local d v p
    for d in /sys/bus/usb/devices/*/; do
        [ -f "$d/idVendor" ] || continue
        v=$(cat "$d/idVendor" 2>/dev/null)
        p=$(cat "$d/idProduct" 2>/dev/null)
        printf '%s:%s:%s ' "$v" "$p" "$(basename "$d")"
    done
}

echo "Watching for Unisoc ${VID}:*  ->  $LOG"
echo "Phone must be powered OFF; hold a key while plugging in USB."
echo

t=0
last=""
prev_snap=""
while :; do
    out=$(scan)
    snap=$(snapshot)
    if [ "$snap" != "$prev_snap" ]; then
        echo "$(date +%H:%M:%S.%N)  BUS CHANGED: $snap" | tee -a "$LOG"
        prev_snap="$snap"
    fi
    if [ -n "$out" ]; then
        echo "$(date +%H:%M:%S.%N)  $out" | tee -a "$LOG"
        last="$out"
    elif [ -z "$last" ]; then
        t=$((t + 1))
        printf '\rwaiting... %0.1fs   ' "$(echo "$t" | awk '{print $1/10}')"
    else
        printf '\r(dropped out of download mode)                    '
    fi
    sleep 0.1
done
