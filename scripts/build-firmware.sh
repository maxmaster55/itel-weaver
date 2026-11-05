#!/usr/bin/env bash
# Build our kernel and package it into a .pac with only the kernel replaced.
#
#   ./scripts/build-firmware.sh
#
# Steps:
#   1. compile the kernel (arm-none-eabi-gcc, or clang as a fallback)
#   2. wrap it in the DHTB container BOOT1 expects
#   3. pad it to the same size as the stock KERNEL_IMG partition image
#   4. rebuild the .pac
#   5. diff the result against stock to prove nothing else changed

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

STOCK=firmware/stock.pac
OUT=firmware/patched.pac
KERNEL_ID=KernelImg

[ -f "$STOCK" ] || { echo "missing $STOCK" >&2; exit 1; }

echo "==> building kernel"
if command -v arm-none-eabi-gcc >/dev/null 2>&1; then
    make -C src/kernel clean >/dev/null
    make -C src/kernel
else
    echo "    arm-none-eabi-gcc not on PATH; using the nix dev shell"
    nix develop "$ROOT#kernel" -c bash -c \
        "cd '$ROOT/src/kernel' && make clean >/dev/null && make"
fi

echo
echo "==> wrapping in DHTB"
# Keep the file exactly the same length as the stock partition image so the
# flasher writes the same number of bytes and every loader-side invariant
# (payload_len == filesize - 0x200) holds.
STOCK_SIZE=$(python3 - "$STOCK" "$KERNEL_ID" <<'PY'
import sys
sys.path.insert(0, "src/tools")
from pac_extract import Pac
pac = Pac(sys.argv[1])
for e in pac.entries:
    if e.file_id == sys.argv[2]:
        print(e.real_size)
        break
PY
)
PAD=$((STOCK_SIZE - 512))
python3 src/tools/dhtb_pack.py src/kernel/build/kernel.bin \
        -o src/kernel/build/kernel.payload.bin --pad-to "$PAD"

echo
echo "==> rebuilding .pac"
python3 src/tools/pac_repack.py "$STOCK" "$OUT" \
        --replace "$KERNEL_ID=src/kernel/build/kernel.payload.bin"

echo
echo "==> verifying"
python3 src/tools/pac_diff.py "$STOCK" "$OUT"

echo
echo "Built $OUT"
