#!/usr/bin/env bash
# WeaverOS-only UserImg (os/userimg/src/launch.c): the stock kernel boots,
# then the UserImg hands the whole phone to the standalone RAM WeaverOS
# (os/phone built with STANDALONE=1). No stock UI, no radio. Offline build
# only; the owner flashes. Needs os/ramtest/work/{pinmap,keymap}.bin
# (scripts/prepare-device-files.sh, or fphelper_t117 on the stock KernelImg).
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
out=${OUT:-/mnt/data/agent-scratch/weaveros-userimg-launcher}
# Extra args for every `nix develop` (e.g. --override-input in a sandbox
# that cannot fetch flake tarballs); empty by default.
nixargs=(${NIX_DEVELOP_ARGS:-})
mkdir -p "$out" os/userimg/ram
echo "=== 1. standalone RAM WeaverOS (no PC needed) ==="
( cd os/phone && STANDALONE=1 nix develop "$root#kernel" "${nixargs[@]}" -c bash -c 'export PATH=${WOS_EXTRA_PATH:+$WOS_EXTRA_PATH:}$HOME/.local/bin:$PATH; ./build.sh' )
cp os/phone/weaveros.bin os/userimg/ram/weaveros-ram.bin
echo "=== 2. launcher blob ==="
k() { nix develop "$root#kernel" "${nixargs[@]}" -c "$@"; }
k arm-none-eabi-gcc -c -mcpu=cortex-a7 -mthumb os/userimg/src/entry.s -o "$out/entry.o"
k arm-none-eabi-gcc -c -mcpu=cortex-a7 -I os/userimg/ram os/userimg/src/launch_img.s -o "$out/launch_img.o"
k arm-none-eabi-gcc -c -mcpu=cortex-a7 -mthumb -mfloat-abi=soft -O2 -ffreestanding -fno-builtin \
  -mno-unaligned-access -Wall -Wextra -Werror ${FW_CFLAGS:-} \
  os/userimg/src/launch.c -o "$out/launch.o"
k arm-none-eabi-ld -T os/userimg/userimg.ld "$out/entry.o" "$out/launch.o" "$out/launch_img.o" -o "$out/launcher.elf"
k arm-none-eabi-objcopy -O binary "$out/launcher.elf" "$out/launcher.bin"
echo "=== 3. UserImg ==="
python3 src/re/userimg_patch_plan.py "$out" >/dev/null
python3 - "$out/patch-plan.json" "$out/launcher.bin" <<'PY'
import json, sys
path, blob = sys.argv[1:]
plan = json.load(open(path))
plan['blobs'][0]['file'] = blob
plan['blobs'][0]['why'] = 'WeaverOS launcher: hands the phone to the standalone RAM WeaverOS (os/userimg/src/launch.c)'
json.dump(plan, open(path, 'w'), indent=2)
PY
python3 src/re/userimg_image.py build "$out/patch-plan.json" "$out/user-launcher.bin" | tail -2
python3 src/re/userimg_image.py check "$out/user-launcher.bin" | tail -2
echo "image: $out/user-launcher.bin"
sha256sum "$out/user-launcher.bin"
