#!/bin/sh
# Host unit tests for os/linux/rootfs/usbmode:
#   - partitioned SD card mount (/dev/mmcblk0p1 preferred over /dev/mmcblk0)
#   - card_from_phone waits for mocord (with SIGKILL fallback) and wtui release
#   - umount-failure rollback restarts swap, phoned, and wtui even while /sdcard stays mounted
# Run with: scripts/test-usbmode.sh  (or: busybox ash scripts/test-usbmode.sh)
set -u

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

USBMODE_LIB=1
USBMODE_CARD=/dev/mmcblk0
USBMODE_CARD_DIR="$TMP/sdcard"
USBMODE_MOUNTS="$TMP/mounts"
USBMODE_SWAPS="$TMP/swaps"
USBMODE_STATE="$TMP/usbmode"
USBMODE_NEXT="$TMP/usbmode.next"
USBMODE_KMSG="$TMP/kmsg"
USBMODE_NO_EXEC=1
. "$(dirname "$0")/../os/linux/rootfs/usbmode"

mkdir -p "$CARD_DIR/.weaveros/mocord"
: > "$CARD_DIR/.weaveros/swap"
cat > "$CARD_DIR/.weaveros/mocord/phoned" <<'EOF'
#!/bin/sh
echo "phoned:$1" >> "$EVENTS"
EOF
export EVENTS="$TMP/events"

fails=0
check() {
    if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: want '$2', got '$3'"; fails=$((fails + 1)); fi
}

sleep() { :; }
sync() { echo "sync" >> "$EVENTS"; }

# ---- 1. Partitioned SD card mount (mmcblk0p1 before mmcblk0) ----
reset_env() {
    : > "$EVENTS"
    : > "$PROC_MOUNTS"
    : > "$PROC_SWAPS"
    rm -f "$NEXT_STATE"
}

swapon() { echo "swapon:$1" >> "$EVENTS"; echo "$1 file 65536 0 -2" >> "$PROC_SWAPS"; }
swapoff() { echo "swapoff:$1" >> "$EVENTS"; grep -v "^$1 " "$PROC_SWAPS" > "$PROC_SWAPS.new" 2>/dev/null; mv "$PROC_SWAPS.new" "$PROC_SWAPS"; }

# Case 1a: both mmcblk0p1 and mmcblk0 exist; p1 mounts as vfat
reset_env
is_block() { [ "$1" = /dev/mmcblk0p1 ] || [ "$1" = /dev/mmcblk0 ]; }
mount() {
    fs=""; dev=""; mp=""
    while [ $# -gt 0 ]; do
        case $1 in
            -t) fs=$2; shift 2 ;;
            -o) shift 2 ;;
            *) if [ -z "$dev" ]; then dev=$1; else mp=$1; fi; shift ;;
        esac
    done
    echo "mount:$fs:$dev:$mp" >> "$EVENTS"
    if [ "$dev" = /dev/mmcblk0p1 ] && [ "$fs" = vfat ]; then
        echo "$dev $mp vfat rw 0 0" >> "$PROC_MOUNTS"
        return 0
    fi
    return 1
}
card_to_phone
check "partitioned card: rc" 0 "$?"
check "partitioned card: mounts p1" "mount:vfat:/dev/mmcblk0p1:$CARD_DIR" "$(grep '^mount:' "$EVENTS" | tr '\n' ' ' | sed 's/ $//')"
check "partitioned card: swap + phoned" "swapon:$CARD_DIR/.weaveros/swap phoned:start" "$(grep -E '^(swapon|phoned):' "$EVENTS" | tr '\n' ' ' | sed 's/ $//')"

# Case 1b: p1 exists as exfat (vfat fails, exfat succeeds before trying whole disk)
reset_env
mount() {
    fs=""; dev=""; mp=""
    while [ $# -gt 0 ]; do
        case $1 in -t) fs=$2; shift 2 ;; -o) shift 2 ;; *) [ -z "$dev" ] && dev=$1 || mp=$1; shift ;; esac
    done
    echo "mount:$fs:$dev:$mp" >> "$EVENTS"
    if [ "$dev" = /dev/mmcblk0p1 ] && [ "$fs" = exfat ]; then
        echo "$dev $mp exfat rw 0 0" >> "$PROC_MOUNTS"
        return 0
    fi
    return 1
}
card_to_phone
check "partitioned exfat: rc" 0 "$?"
check "partitioned exfat: no whole-disk attempt" 0 "$(grep -c ':/dev/mmcblk0:' "$EVENTS")"
check "partitioned exfat: mounts p1 exfat" 1 "$(grep -c "^mount:exfat:/dev/mmcblk0p1:$CARD_DIR$" "$EVENTS")"

# Case 1c: unpartitioned card (only mmcblk0 exists)
reset_env
is_block() { [ "$1" = /dev/mmcblk0 ]; }
mount() {
    fs=""; dev=""; mp=""
    while [ $# -gt 0 ]; do
        case $1 in -t) fs=$2; shift 2 ;; -o) shift 2 ;; *) [ -z "$dev" ] && dev=$1 || mp=$1; shift ;; esac
    done
    echo "mount:$fs:$dev:$mp" >> "$EVENTS"
    if [ "$dev" = /dev/mmcblk0 ] && [ "$fs" = vfat ]; then
        echo "$dev $mp vfat rw 0 0" >> "$PROC_MOUNTS"
        return 0
    fi
    return 1
}
card_to_phone
check "unpartitioned fallback: rc" 0 "$?"
check "unpartitioned fallback: mounts mmcblk0" "mount:vfat:/dev/mmcblk0:$CARD_DIR" "$(grep '^mount:' "$EVENTS")"

# ---- 2. card_from_phone waits for mocord (with SIGKILL fallback) & wtui release ----
reset_env
echo "/dev/mmcblk0p1 $CARD_DIR vfat rw 0 0" > "$PROC_MOUNTS"
echo "$CARD_DIR/.weaveros/swap file 65536 0 -2" > "$PROC_SWAPS"

MOCORD_STATE="$TMP/mocord_alive"
WTUI_STATE="$TMP/wtui_state"
echo 1 > "$MOCORD_STATE"
echo card > "$WTUI_STATE"

pidof() {
    case $1 in
        mocord) [ "$(cat "$MOCORD_STATE")" = 1 ] && { echo 123; return 0; }; return 1 ;;
        wtui)   [ "$(cat "$WTUI_STATE")" != dead ] && { echo 456; return 0; }; return 1 ;;
        *) return 1 ;;
    esac
}
wtui_on_card() { [ "$(cat "$WTUI_STATE")" = card ]; }
killall() {
    sig=TERM
    [ "${1:-}" = "-9" ] && { sig=KILL; shift; }
    echo "killall:$sig:$1" >> "$EVENTS"
    case "$sig:$1" in
        KILL:mocord) echo 0 > "$MOCORD_STATE" ;;
        TERM:wtui)   echo ram > "$WTUI_STATE" ;;
    esac
    return 0
}
mount() { echo "mount:$*" >> "$EVENTS"; return 0; }
umount() {
    echo "umount:$1" >> "$EVENTS"
    : > "$PROC_MOUNTS"
    return 0
}
( card_from_phone )
check "card_from_phone: rc" 0 "$?"
check "card_from_phone: mocord SIGTERM then SIGKILL" "killall:TERM:mocord killall:KILL:mocord" "$(grep '^killall:.*:mocord$' "$EVENTS" | tr '\n' ' ' | sed 's/ $//')"
# Ordering: mocord SIGKILL and wtui TERM happen before swapoff and umount
k_line=$(grep -n '^killall:KILL:mocord$' "$EVENTS" | head -1 | cut -d: -f1)
w_line=$(grep -n '^killall:TERM:wtui$' "$EVENTS" | head -1 | cut -d: -f1)
s_line=$(grep -n "^swapoff:" "$EVENTS" | head -1 | cut -d: -f1)
u_line=$(grep -n "^umount:" "$EVENTS" | head -1 | cut -d: -f1)
check "card_from_phone: kill mocord before swapoff" 1 "$((k_line < s_line))"
check "card_from_phone: restart wtui before swapoff" 1 "$((w_line < s_line))"
check "card_from_phone: swapoff before umount" 1 "$((s_line < u_line))"
check "card_from_phone: NEXT_STATE set" "files" "$(cat "$NEXT_STATE" 2>/dev/null || echo missing)"

# ---- 3. umount-failure rollback restarts swap, phoned, and wtui ----
reset_env
echo "/dev/mmcblk0p1 $CARD_DIR vfat rw 0 0" > "$PROC_MOUNTS"
echo "$CARD_DIR/.weaveros/swap file 65536 0 -2" > "$PROC_SWAPS"
echo 0 > "$MOCORD_STATE"
echo card > "$WTUI_STATE"
umount() {
    echo "umount:fail:$1" >> "$EVENTS"
    return 1
}
err=$( ( card_from_phone ) 2>&1 )
rc=$?
check "umount rollback: exits non-zero" 1 "$rc"
check "umount rollback: error message" 1 "$(printf '%s\n' "$err" | grep -c 'the card is busy')"
check "umount rollback: NEXT_STATE cleared" 0 "$([ -e "$NEXT_STATE" ] && echo 1 || echo 0)"
check "umount rollback: swapon restarted" 1 "$(grep -c "^swapon:$CARD_DIR/.weaveros/swap$" "$EVENTS")"
check "umount rollback: phoned restarted" 1 "$(grep -c '^phoned:start$' "$EVENTS")"
# wtui was killed once to leave card and once on rollback to return to card
check "umount rollback: wtui restarted back to card" 2 "$(grep -c '^killall:TERM:wtui$' "$EVENTS")"

[ "$fails" = 0 ] && echo "all passed" || { echo "$fails failed"; exit 1; }
