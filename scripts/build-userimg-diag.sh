#!/usr/bin/env bash
# Boot-loop bisect UserImg (see os/userimg/src/diag.c). Offline build only.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
out=/mnt/data/agent-scratch/weaveros-userimg-diag
mkdir -p "$out"
(
  cd os/userimg
  CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="$root/os/phone/tools/host-cc" \
  CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_RUSTFLAGS="-Crelocation-model=pic -Ctarget-feature=-neon,-d32" \
  "$HOME/.local/bin/cargo" build --release --target armv7-linux-androideabi
)
cc() { nix develop .#kernel -c arm-none-eabi-gcc -c -mcpu=cortex-a7 -mthumb -mfloat-abi=softfp -mfpu=vfpv3-d16 -O2 -ffreestanding -fno-builtin "$@"; }
nix develop .#kernel -c arm-none-eabi-gcc -c -mcpu=cortex-a7 -mthumb os/userimg/src/entry.s -o "$out/entry.o"
cc -DWOS_DIAG os/userimg/src/glue.c -o "$out/glue.o"
cc -Wall -Wextra -Werror os/userimg/src/diag.c -o "$out/diag.o"
nix develop .#kernel -c arm-none-eabi-ld -T os/userimg/userimg-diag.ld \
  "$out/entry.o" "$out/diag.o" "$out/glue.o" \
  os/userimg/target/armv7-linux-androideabi/release/libwos_userimg.a -o "$out/diag.elf"
nix develop .#kernel -c arm-none-eabi-objcopy -O binary "$out/diag.elf" "$out/diag.bin"
nix develop .#kernel -c python3 src/re/userimg_fp_check.py "$out/diag.elf"
python3 src/re/userimg_patch_plan.py "$out" >/dev/null
python3 - "$out/patch-plan.json" "$out/diag.bin" <<'PY'
import json, sys
path, blob = sys.argv[1:]
plan = json.load(open(path))
plan['blobs'][0]['file'] = blob
plan['blobs'][0]['why'] = 'boot-loop bisect diagnostic (os/userimg/src/diag.c)'
json.dump(plan, open(path, 'w'), indent=2)
PY
python3 src/re/userimg_image.py build "$out/patch-plan.json" "$out/user-diag.bin"
echo "image: $out/user-diag.bin"
sha256sum "$out/user-diag.bin"
