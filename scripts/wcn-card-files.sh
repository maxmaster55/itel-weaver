#!/usr/bin/env bash
# Files for the Marlin2 chip that live on the SD card, not in the RAM disk
# (docs/connectivity.md): the firmware (WCNCODE partition, first 0x90c00 bytes) and the
# phone's own Wi-Fi configuration + calibration block from NV items 409 and
# 417 (616 + 3292 bytes). Both come from the phone's backup and are never in
# the repo.
#
#   scripts/wcn-card-files.sh [OUTDIR]   -> OUTDIR/.weaveros/wcn/{wcn.bin,wcn-cal.bin}
#
# Copy that folder to the card (or push it with scripts/phone-push.py) and run
# `wcnctl probe` on the phone.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
bk=${BACKUP:-$root/dump/backup-20261106-093440}
out=${1:-${OUT:-/mnt/data/agent-scratch/linux}/card}/.weaveros/wcn
mkdir -p "$out"
head -c $((0x90c00)) "$bk/wcn.bin" > "$out/wcn.bin"
python3 - "$bk/nv.trimmed.bin" "$out/wcn-cal.bin" <<'PY'
import struct, sys
nv = open(sys.argv[1], 'rb').read()
def item(i, n):
    pat = struct.pack('<HH', i, n)
    hits = [k for k in range(len(nv) - 4 - n) if nv[k:k + 4] == pat]
    assert len(hits) == 1, f"NV item {i}: {len(hits)} matches"
    return nv[hits[0] + 4:hits[0] + 4 + n]
conf, cali = item(409, 888)[:616], item(417, 3292)
open(sys.argv[2], 'wb').write(conf + cali)
print(f"wcn-cal.bin: {len(conf) + len(cali)} bytes, is_calibrated={cali[1]}")
PY
ls -l "$out"
