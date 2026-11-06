#!/usr/bin/env bash
# Full READ-ONLY backup of the itel IT9220: IMEI/radio calibration (NV),
# PhaseCheck and every data partition.  Nothing is written to the phone.
#
#   SPD_NOSUDO=1 ./scripts/phone-backup.sh
#
# Same entry path as phone-hello.sh (see its header): start this first, then
# plug in while holding *.
#
# The .xml lists Size 0x0 for these partitions (FDL2 knows the real sizes),
# so each read asks for MAX bytes and spd_dump stops at the FDL's first short
# read, i.e. at the end of the partition.  Verified 2026-11-06: FDL2 answers
# 0x8a at the partition end, 0x84 for IDs this phone does not have (APN,
# NV backup, RomDisk, HYP, TOS, OmadmFota -> empty files).  NV is the
# exception: it is FF-padded to MAX, real data ~0xB0000 (nv.trimmed.bin).  Most important first, in case the
# connection drops part way.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SPD="$ROOT/tools/bin/spd_dump"
PROBE="$ROOT/src/tools/t117_probe.py"
FDL1="$ROOT/work/loaders/fdl1.bin"
FDL2="$ROOT/work/loaders/fdl2.bin"
OUT="$ROOT/dump/backup-$(date +%Y%m%d-%H%M%S)"
MAX=0x4000000

[ -x "$SPD" ] || { echo "missing $SPD - run scripts/setup-flasher.sh first" >&2; exit 1; }
for f in "$FDL1" "$FDL2"; do [ -f "$f" ] || { echo "missing $f" >&2; exit 1; }; done

if ! python3 -c 'import usb.core' >/dev/null 2>&1; then
    exec nix develop "$ROOT#kernel" -c bash "$0" "$@"
fi
SUDO=sudo; [ "${SPD_NOSUDO:-0}" = 1 ] && SUDO=

# id:file
PARTS=(
    0x90000001:nv.bin            # NV (IMEI, RF calibration)
    0x9000000C:nv-backup.bin     # NV second copy
    0x90000002:phasecheck.bin    # factory test record
    0x90000019:deltanv.bin
    0x9000001b:apn.bin
    0x80000004:user.bin          # UserImg
    0x90000004:mmires.bin        # MMIRes (UI resources)
    0x90000005:ltedsp.bin
    0x90000006:gsmdsp.bin
    0x90000013:cm4.bin
    0x90000014:wcn.bin
    0x9000000E:romdisk.bin
    0x90000022:hyp.bin
    0x90000023:tos.bin
    0x90000024:tf_load.bin
    0x90000008:omadmfota.bin
)
READS=()
for p in "${PARTS[@]}"; do READS+=(read_flash "${p%%:*}" 0 "$MAX" "${p#*:}"); done

mkdir -p "$OUT"; cd "$OUT"
echo "==> output: $OUT"
echo "==> step 1: plug in now, holding *"
$SUDO python3 -u "$PROBE" --autodl --enter 2>&1 | grep -v -- '-> 7e 00 00 00 00 08 00 fe 82 7e' | tee enter.log

echo "==> step 2: download mode - reading ${#PARTS[@]} partitions (read-only)"
$SUDO "$SPD" --wait 30 \
    keep_charge 1 fdl "$FDL1" 0x6200 \
    blk_size 0x1000 fdl "$FDL2" 0x80100000 \
    "${READS[@]}" \
    > spd_dump.log 2>&1 || { echo "spd_dump stopped early:"; tail -15 spd_dump.log; }

[ -n "$SUDO" ] && $SUDO chown "$(id -u):$(id -g)" ./* 2>/dev/null || true
grep -a "dump_flash\|unexpected" spd_dump.log || true
sha256sum ./*.bin > SHA256SUMS 2>/dev/null || true
ls -la
echo "==> done"
