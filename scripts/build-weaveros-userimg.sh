#!/usr/bin/env bash
# Build WeaverOS Stage 1 UserImg: standalone OS inside MOCOR demand-paged flash.
# Keeps the stock kernel, radio, baseband and drivers intact.
set -euo pipefail

HERE="$(cd "$(dirname "$0")/.." && pwd)"
cd "$HERE"

echo "=== 1. Building WeaverOS Rust staticlib (target: armv7-linux-androideabi) ==="
(
  cd os/userimg
  CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="$HERE/os/phone/tools/host-cc" \
  CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_RUSTFLAGS="-Crelocation-model=pic -Ctarget-feature=-neon,-d32" \
  "$HOME/.local/bin/cargo" build --release --target armv7-linux-androideabi
)

echo "=== 2. Compiling entry vectors and glue ==="
nix develop .#kernel -c arm-none-eabi-gcc -c -mcpu=cortex-a7 -mthumb os/userimg/src/entry.s -o os/userimg/entry.o
nix develop .#kernel -c arm-none-eabi-gcc -c -mcpu=cortex-a7 -mthumb -mfloat-abi=softfp -mfpu=vfpv3-d16 -O2 os/userimg/src/glue.c -o os/userimg/glue.o

echo "=== 3. Linking WeaverOS blob at 0x88cdb000 (asserting zero .data and zero .bss) ==="
nix develop .#kernel -c arm-none-eabi-ld -T os/userimg/userimg.ld os/userimg/entry.o os/userimg/glue.o os/userimg/target/armv7-linux-androideabi/release/libwos_userimg.a -o os/userimg/weaveros-blob.elf
nix develop .#kernel -c arm-none-eabi-objcopy -O binary os/userimg/weaveros-blob.elf os/userimg/weaveros-blob.bin

BLOB_SIZE=$(stat -c%s os/userimg/weaveros-blob.bin)
echo "Blob size: $BLOB_SIZE bytes ($(( BLOB_SIZE / 1024 )) KB)"

echo "=== 4. Checking final instructions against the stock FP context ==="
nix develop .#kernel -c python3 src/re/userimg_fp_check.py os/userimg/weaveros-blob.elf

echo "=== 5. Assembling UserImg (patching backup user.bin) ==="
PLAN="/mnt/data/agent-scratch/weaveros-userimg/patch-plan-stage1.json"
OUT="/mnt/data/agent-scratch/weaveros-userimg/user-weaveros.bin"
python3 src/re/userimg_image.py build "$PLAN" "$OUT"

echo "=== 6. Running bounded Unicorn hook checks (5 tests) ==="
nix develop .#kernel -c python3 src/re/userimg_stage1_emu.py

IMG_SHA256=$(sha256sum "$OUT" | cut -d' ' -f1)
echo ""
echo "======================================================================"
echo "WeaverOS offline image build completed; device boot is not yet verified."
echo "Image path: $OUT"
echo "SHA-256:    $IMG_SHA256"
echo ""
echo "Do not treat emulator success as permission or proof that this image boots."
echo "Review docs/19-userimg-bootloop.md before any further device test."
echo "======================================================================"
