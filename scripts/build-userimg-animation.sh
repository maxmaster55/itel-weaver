#!/usr/bin/env bash
# Offline-only UserImg diagnostic build. Never accesses a phone.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
scratch=/mnt/data/agent-scratch/weaveros-userimg-animation
mkdir -p "$scratch"
nix develop .#kernel -c arm-none-eabi-gcc -c -mcpu=cortex-a7 -mthumb \
  os/userimg/src/entry.s -o "$scratch/entry.o"
nix develop .#kernel -c arm-none-eabi-gcc -c -mcpu=cortex-a7 -mthumb \
  -mfloat-abi=softfp -mfpu=vfpv3-d16 -ffreestanding -fno-builtin \
  -O2 -Wall -Wextra -Werror os/userimg/src/boot_animation.c -o "$scratch/animation.o"
nix develop .#kernel -c arm-none-eabi-ld -T os/userimg/userimg.ld \
  "$scratch/entry.o" "$scratch/animation.o" -o "$scratch/animation.elf"
nix develop .#kernel -c arm-none-eabi-objcopy -O binary \
  "$scratch/animation.elf" "$scratch/animation.bin"
nix develop .#kernel -c python3 src/re/userimg_fp_check.py "$scratch/animation.elf"
python3 src/re/userimg_patch_plan.py "$scratch"
python3 - "$scratch/patch-plan.json" "$scratch/animation.bin" <<'PY'
import json, sys
path, blob = sys.argv[1:]
plan = json.load(open(path))
plan['blobs'][0]['file'] = blob
plan['blobs'][0]['why'] = 'C-only diagnostic animation; stock services remain active'
with open(path, 'w') as out:
    json.dump(plan, out, indent=2)
    out.write('\n')
PY
python3 src/re/userimg_image.py build "$scratch/patch-plan.json" "$scratch/user-animation.bin"
nix develop .#kernel -c python3 src/re/userimg_animation_emu.py "$scratch/user-animation.bin"
echo "Offline animation image: $scratch/user-animation.bin"
echo "Physical boot remains unverified. Only the owner runs the UserImg writer."
