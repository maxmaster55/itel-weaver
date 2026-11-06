#!/usr/bin/env bash
# READ-ONLY: read the phone's UserImg partition again and compare it with
# the backup. Do this before any UserImg flash: it proves the backup we
# would restore from is exactly what the phone holds. Nothing is written.
#
#   SPD_NOSUDO=1 scripts/userimg-readback.sh
#
# Start it, then plug the phone in holding * (not the red key).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SPD="$ROOT/tools/bin/spd_dump"
PROBE="$ROOT/src/tools/t117_probe.py"
FDL1="$ROOT/work/loaders/fdl1.bin"
FDL2="$ROOT/work/loaders/fdl2.bin"
BACKUP="$ROOT/dump/backup-20261106-093440/user.bin"
WANT=efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf
OUT=/mnt/data/agent-scratch/userimg-readback-$(date +%Y%m%d-%H%M%S).bin

[ -x "$SPD" ] || { echo "missing $SPD - run scripts/setup-flasher.sh" >&2; exit 1; }
for f in "$FDL1" "$FDL2" "$BACKUP"; do [ -f "$f" ] || { echo "missing $f" >&2; exit 1; }; done
[ "$(sha256sum < "$BACKUP" | cut -d' ' -f1)" = "$WANT" ] || { echo "backup $BACKUP changed!" >&2; exit 1; }

if ! python3 -c 'import usb.core' >/dev/null 2>&1; then
    exec nix develop "$ROOT#kernel" -c bash "$0" "$@"
fi
SUDO=sudo; [ "${SPD_NOSUDO:-0}" = 1 ] && SUDO=

echo "==> step 1: plug in now, holding *"
$SUDO python3 -u "$PROBE" --autodl --enter
echo "==> step 2: download mode - reading UserImg (read-only)"
$SUDO "$SPD" --wait 30 --verbose 1 \
    keep_charge 1 fdl "$FDL1" 0x6200 \
    blk_size 0x1000 fdl "$FDL2" 0x80100000 \
    read_flash 0x80000004 0 0x1180000 "$OUT"
[ -n "$SUDO" ] && $SUDO chown "$(id -u):$(id -g)" "$OUT" 2>/dev/null || true

GOT=$(sha256sum < "$OUT" | cut -d' ' -f1)
echo "readback $OUT"
echo "  sha256 $GOT"
if [ "$GOT" = "$WANT" ]; then
    echo "MATCH: the phone's UserImg equals the backup. Recovery source confirmed."
else
    echo "MISMATCH: do NOT flash. The backup differs from the phone." >&2
    exit 1
fi
