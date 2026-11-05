#!/usr/bin/env bash
# Watch for an itel IT9220 / Unisoc phone in download mode.
#
#   ./scripts/watch-unisoc.sh
#
# Put the phone in download mode: power it OFF, hold Volume Down, plug in USB.
# It should enumerate as 1782:4d00 ("SPRD U2S Diag").
#
# No nix shell needed - reads sysfs directly.

set -u

VID=1782

scan() {
    local found=0
    for d in /sys/bus/usb/devices/*/; do
        [ -f "$d/idVendor" ] || continue
        local v p prod
        v=$(cat "$d/idVendor" 2>/dev/null)
        p=$(cat "$d/idProduct" 2>/dev/null)
        prod=$(cat "$d/product" 2>/dev/null)
        if [ "$v" = "$VID" ]; then
            found=1
            case "$p" in
                4d00) desc="download mode / FDL1 (BSL ready)" ;;
                5d00) desc="FDL2 running" ;;
                1d00) desc="boot ROM (BROM)" ;;
                3d00) desc="download mode (secondary)" ;;
                *)    desc="unknown mode" ;;
            esac
            printf '\n  FOUND  %s:%s  %s  [%s]\n' "$v" "$p" "$desc" "$prod"
            printf '  bus=%s dev=%s\n' "$(cat "$d/busnum" 2>/dev/null)" "$(cat "$d/devnum" 2>/dev/null)"
        fi
    done
    return $((1 - found))
}

echo "Watching for Unisoc ${VID}:*  (Ctrl-C to stop)"
echo "Phone must be powered OFF; hold VOLUME DOWN while plugging in USB."
echo

last=""
t=0
while :; do
    out=$(scan)
    if [ -n "$out" ] && [ "$out" != "$last" ]; then
        echo "$out"
        last="$out"
    elif [ -z "$out" ]; then
        t=$((t + 1))
        printf '\rwaiting... %ds   ' "$t"
    fi
    sleep 1
done
