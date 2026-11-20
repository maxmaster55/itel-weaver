#!/usr/bin/env bash
# READ-ONLY: in download mode, read the kernel's crash/fault register save area
# from RAM (and try the PMIC reset-reason word). Writes NOTHING to the phone.
#
# Use it right after WeaverOS crashes: power the phone fully off, then start
# this and plug in holding * (not the red key). If the DDR contents survive the
# warm reset into download mode, the dump shows exactly where it faulted.
#
#   SPD_NOSUDO=1 scripts/mem-probe.sh
#
# Addresses (docs/history.md investigation, reset-reason agent):
#   0x81C8E0A0  CPU registers saved by the data/prefetch/undef abort handler
#   0x81C8E208  DFSR   0x81C8E20C IFSR   0x81C8E210 DFAR   0x81C8E214 IFAR
# A faulting PC inside 0x88CDB000.. is WeaverOS's own blob.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SPD="$ROOT/tools/bin/spd_dump"
PROBE="$ROOT/src/tools/t117_probe.py"
FDL1="$ROOT/work/loaders/fdl1.bin"
FDL2="$ROOT/work/loaders/fdl2.bin"
OUT=/mnt/data/agent-scratch/mem-probe-$(date +%Y%m%d-%H%M%S)
mkdir -p "$OUT"

[ -x "$SPD" ] || { echo "missing $SPD" >&2; exit 1; }
for f in "$FDL1" "$FDL2"; do [ -f "$f" ] || { echo "missing $f" >&2; exit 1; }; done

if ! python3 -c 'import usb.core' >/dev/null 2>&1; then
    exec nix develop "$ROOT#kernel" -c bash "$0" "$@"
fi
SUDO=sudo; [ "${SPD_NOSUDO:-0}" = 1 ] && SUDO=

echo "==> step 1: plug in now, holding * (phone fully off first; not the red key)"
$SUDO python3 -u "$PROBE" --autodl --enter
echo "==> step 2: download mode - reading RAM (read-only)"
# read_mem <addr> <size> <file>; the fault-register block, generously sized.
$SUDO "$SPD" --wait 30 --verbose 1 \
    keep_charge 1 fdl "$FDL1" 0x6200 \
    blk_size 0x1000 fdl "$FDL2" 0x80100000 \
    read_mem 0x81C8E000 0x400 "$OUT/fault.bin" \
    2>&1 | tee "$OUT/log.txt"
[ -n "$SUDO" ] && $SUDO chown -R "$(id -u):$(id -g)" "$OUT" 2>/dev/null || true

echo
echo "==> fault-register region 0x81C8E000 (words):"
if [ -s "$OUT/fault.bin" ]; then
    python3 - "$OUT/fault.bin" <<'PY'
import sys, struct
d = open(sys.argv[1], 'rb').read()
base = 0x81C8E000
for off in range(0, len(d) & ~3, 4):
    (v,) = struct.unpack_from('<I', d, off)
    a = base + off
    tag = ''
    if 0x88CDB000 <= v <= 0x88D10000: tag = '  <- inside WeaverOS blob (fault PC/LR?)'
    elif 0x88000000 <= v <= 0x88E00000: tag = '  <- UserImg code'
    elif 0x80000000 <= v <= 0x82000000: tag = '  <- kernel/RAM'
    if a == 0x81C8E208: tag += '  DFSR'
    if a == 0x81C8E20C: tag += '  IFSR'
    if a == 0x81C8E210: tag += '  DFAR (data fault address)'
    if a == 0x81C8E214: tag += '  IFAR'
    if v or tag:
        print(f"  {a:#010x}: {v:#010x}{tag}")
PY
else
    echo "  (empty - read_mem may be unsupported by this FDL2, or the region is protected)"
fi
echo
echo "dump: $OUT/fault.bin   log: $OUT/log.txt"
