#!/usr/bin/env bash
# WeaverOS stable UserImg: the proven bisect image + full-screen WeaverOS + keys (os/userimg/src/stable.c). Offline build only.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
out=/mnt/data/agent-scratch/weaveros-userimg-stable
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
cc -Wall -Wextra -Werror os/userimg/src/stable.c -o "$out/stable.o"
nix develop .#kernel -c arm-none-eabi-ld -T os/userimg/userimg-diag.ld \
  "$out/entry.o" "$out/stable.o" "$out/glue.o" \
  os/userimg/target/armv7-linux-androideabi/release/libwos_userimg.a -o "$out/stable.elf"
nix develop .#kernel -c arm-none-eabi-objcopy -O binary "$out/stable.elf" "$out/stable.bin"
nix develop .#kernel -c python3 src/re/userimg_fp_check.py "$out/stable.elf"
python3 src/re/userimg_patch_plan.py "$out" >/dev/null
python3 - "$out/patch-plan.json" "$out/stable.bin" <<'PY'
import json, sys
path, blob = sys.argv[1:]
plan = json.load(open(path))
plan['blobs'][0]['file'] = blob
plan['blobs'][0]['why'] = 'WeaverOS stable image (os/userimg/src/stable.c)'
json.dump(plan, open(path, 'w'), indent=2)
PY
python3 src/re/userimg_image.py build "$out/patch-plan.json" "$out/user-stable.bin"
echo "image: $out/user-stable.bin"
sha256sum "$out/user-stable.bin"
