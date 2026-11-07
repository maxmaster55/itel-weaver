#!/usr/bin/env bash
# WRITES THE PHONE. Write one image to the UserImg partition (ID 0x80000004)
# and only that partition, then read it back and compare. Used both to
# flash a WeaverOS UserImg and to restore the stock one.
#
#   scripts/userimg-write.sh IMAGE            # prints what it would do, exits
#   WEAVEROS_WRITE_SHA256=<sha256 of IMAGE> SPD_NOSUDO=1 scripts/userimg-write.sh IMAGE
#
# Restore the stock UserImg:
#   WEAVEROS_WRITE_SHA256=efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf \
#     SPD_NOSUDO=1 scripts/userimg-write.sh dump/backup-20261106-093440/user.bin
#
# Rules (AGENTS.md): only the owner runs this. Agents never run it. It never
# touches BOOT0, BOOT1, KernelImg or NV, never uses erase_flash, and refuses
# any image that does not pass `src/re/userimg_image.py check` (a stock-shaped
# DHTB UserImg that fits the 0x1180000 partition).
#
# Why it is recoverable (docs/14-userimg-recovery.md): the hold-* listener is
# in KernelImg and runs before any UserImg code, so a broken UserImg still
# lets this script (and the restore) reach download mode. Power the phone
# fully off before plugging in again, and do not hold the red key.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SPD="$ROOT/tools/bin/spd_dump"
PROBE="$ROOT/src/tools/t117_probe.py"
FDL1="$ROOT/work/loaders/fdl1.bin"
FDL2="$ROOT/work/loaders/fdl2.bin"
CHECK="$ROOT/src/re/userimg_image.py"
PART=0x80000004
PART_SIZE=$((0x1180000))

IMG="${1:?usage: $0 IMAGE}"
IMG="$(cd "$(dirname "$IMG")" && pwd)/$(basename "$IMG")"
[ -f "$IMG" ] || { echo "no such file: $IMG" >&2; exit 1; }
[ -x "$SPD" ] || { echo "missing $SPD - run scripts/setup-flasher.sh" >&2; exit 1; }
for f in "$FDL1" "$FDL2"; do [ -f "$f" ] || { echo "missing $f" >&2; exit 1; }; done

SIZE=$(stat -c %s "$IMG")
SHA=$(sha256sum < "$IMG" | cut -d' ' -f1)
[ "$SIZE" -le "$PART_SIZE" ] || { echo "image is $SIZE bytes, partition is $PART_SIZE" >&2; exit 1; }

PY=python3
command -v "$PY" >/dev/null || PY=/nix/store/6vjwd2415s0xcmndpmba7rc0vnap5wg7-python3-3.13.17-env/bin/python3
"$PY" "$CHECK" check "$IMG" || { echo "image fails the UserImg checks; refusing" >&2; exit 1; }

echo
echo "image   $IMG"
echo "size    $SIZE bytes (partition $PART_SIZE)"
echo "sha256  $SHA"
echo "target  UserImg only, partition ID $PART"
echo
if [ "${WEAVEROS_WRITE_SHA256:-}" != "$SHA" ]; then
    echo "Not writing. To write exactly this image, the owner runs:"
    echo "  WEAVEROS_WRITE_SHA256=$SHA SPD_NOSUDO=1 $0 $1"
    exit 2
fi

if ! python3 -c 'import usb.core' >/dev/null 2>&1; then
    exec nix develop "$ROOT#kernel" -c bash "$0" "$@"
fi
SUDO=sudo; [ "${SPD_NOSUDO:-0}" = 1 ] && SUDO=
VERIFY=/mnt/data/agent-scratch/userimg-verify-$(date +%Y%m%d-%H%M%S).bin
LOG="${VERIFY%.bin}.log"
SNAP="${VERIFY%.bin}.image"
mkdir -p "$(dirname "$VERIFY")"
# Write a private copy, re-hashed here, so the bytes written are the bytes
# whose sha256 the owner typed even if IMAGE changes while the script runs.
cp "$IMG" "$SNAP"
[ "$(sha256sum < "$SNAP" | cut -d' ' -f1)" = "$SHA" ] || { echo "image changed after it was checked; refusing" >&2; exit 1; }

echo "==> step 1: plug in now, holding * (phone fully off first; not the red key)"
$SUDO python3 -u "$PROBE" --autodl --enter
echo "==> step 2: writing UserImg (the erase inside the write can take a while)"
# timeout 30000: FDL2 erases the whole partition inside START_DATA.
if ! $SUDO "$SPD" --wait 30 --verbose 1 \
    keep_charge 1 fdl "$FDL1" 0x6200 \
    blk_size 0x1000 fdl "$FDL2" 0x80100000 \
    timeout 30000 \
    write_data "$PART" 0 0 "$SNAP" \
    timeout 1000 \
    read_flash "$PART" 0 "$SIZE" "$VERIFY" \
    2>&1 | tee "$LOG"; then
    echo "WRITE OR READ-BACK FAILED (log $LOG). The partition may be partly" >&2
    echo "written: run this script again with the stock backup to restore" >&2
    echo "(see the header). The hold-* listener still works." >&2
    exit 1
fi
[ -n "$SUDO" ] && $SUDO chown "$(id -u):$(id -g)" "$VERIFY" "$LOG" 2>/dev/null || true
rm -f "$SNAP"

GOT=$(sha256sum < "$VERIFY" | cut -d' ' -f1)
echo "read back sha256 $GOT"
if [ "$GOT" = "$SHA" ]; then
    echo "VERIFIED: UserImg on the phone equals the image. Unplug; the phone"
    echo "boots it on the next power-on."
else
    echo "READ-BACK MISMATCH. Do not power-cycle in a hurry: run this script" >&2
    echo "again with the stock backup to restore (see the header)." >&2
    exit 1
fi
