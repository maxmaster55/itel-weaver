#!/usr/bin/env bash
# Build WeaverOS and package it into a flashable .pac firmware image (firmware/weaveros.pac).
#
#   ./scripts/build-weaveros-pac.sh
#
# Steps:
#   1. Rebuild os/phone/weaveros.bin
#   2. Extract stock KernelImg partition size from firmware/stock.pac
#   3. Wrap the WeaverOS binary in a verified DHTB container padded to partition size
#   4. Rebuild firmware/weaveros.pac with KernelImg replaced
#   5. Validate with pac_diff.py against stock

set -euo pipefail

# DISABLED. The owner's rule (AGENTS.md) is: never write BOOT0, BOOT1 or
# KernelImg to the phone. This script builds a .pac that replaces KernelImg,
# and the image could not boot from flash anyway: fpdoom's entry_main waits
# for libc_server on USB (HOST_CONNECT) before main runs, and replacing the
# stock kernel also removes the hold-* listener (run_mode.c) that we use to
# reach download mode. Kept only as a record; it refuses to run unless the
# owner sets this variable after a separate review.
if [ "${WEAVEROS_OWNER_APPROVED_KERNEL_REPLACEMENT:-}" != "yes-i-reviewed-the-risks" ]; then
    echo "refusing: replacing KernelImg is against the project rules (see the comment in $0)" >&2
    exit 1
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

STOCK=firmware/stock.pac
OUT=firmware/weaveros.pac
KERNEL_ID=KernelImg
SCRATCH=/mnt/data/agent-scratch/weaveros-pac
mkdir -p "$SCRATCH"

[ -f "$STOCK" ] || { echo "Missing $STOCK" >&2; exit 1; }

echo "==> Building WeaverOS phone binary"
nix develop "$ROOT#kernel" -c os/phone/build.sh

echo "==> Packaging WeaverOS DHTB container for KernelImg"
python3 - "$STOCK" "$KERNEL_ID" "$SCRATCH" <<'PY'
import sys, os
sys.path.insert(0, "src/tools")
from pac_extract import Pac
from dhtb_pack import build_padded
from pac_repack import repack

stock_path = sys.argv[1]
kernel_id = sys.argv[2]
scratch_dir = sys.argv[3]

pac = Pac(stock_path)
target_size = None
for e in pac.entries:
    if e.file_id == kernel_id:
        target_size = e.real_size
        break

if not target_size:
    sys.exit(f"Could not find {kernel_id} in {stock_path}")

raw = open("os/phone/weaveros.bin", "rb").read()
payload = raw[0x200:]
pad_payload_len = target_size - 0x200
padded = build_padded(payload, version=1, pad_to=pad_payload_len)

payload_out = os.path.join(scratch_dir, "weaveros_kernel.bin")
with open(payload_out, "wb") as f:
    f.write(padded)
print(f"    Built KernelImg partition payload: {len(padded)} bytes")

out_pac = "firmware/weaveros.pac"
repack(stock_path, out_pac, replacements={kernel_id: payload_out})
print(f"    Repacked {out_pac} successfully")
PY

echo "==> Verifying PAC diff against stock"
python3 src/tools/pac_diff.py "$STOCK" "$OUT"

echo
echo "Successfully built flashable firmware: $OUT"
