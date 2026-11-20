#!/usr/bin/env bash
# WeaverOS hosted on the stock kernel with the stock UI never running (os/userimg/src/host.c). Offline build only.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
out=/mnt/data/agent-scratch/weaveros-userimg-host
mkdir -p "$out"
(
  cd os/userimg
  # Rust comes from the flake (`rustStrict` in the kernel shell: a pinned
  # nightly with rust-src). `-Zbuild-std` rebuilds core/alloc/compiler_builtins
  # with the same target features, so the standard library is strict-aligned
  # too; the prebuilt one keeps unaligned accesses (verified: core's integer
  # formatting) and the stock kernel runs with alignment checking on.
  CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_RUSTFLAGS="-Crelocation-model=pic -Ctarget-feature=-neon,-d32,+strict-align" \
  nix develop "$root#kernel" -c cargo build --release -Zbuild-std=core,alloc --target armv7-linux-androideabi
)
cc() { nix develop .#kernel -c arm-none-eabi-gcc -c -mcpu=cortex-a7 -mthumb -mfloat-abi=softfp -mfpu=vfpv3-d16 -O2 -ffreestanding -fno-builtin -mno-unaligned-access "$@"; }
nix develop .#kernel -c arm-none-eabi-gcc -c -mcpu=cortex-a7 -mthumb os/userimg/src/entry.s -o "$out/entry.o"
# Firmware map (os/userimg/src/fw.h): FW_CFLAGS='-DWOS_FW_MAP="fw/<name>.h"'
# selects another build's addresses for both C files; the default is the phone.
python3 src/re/fw_map_check.py >/dev/null
cc -DWOS_DIAG ${FW_CFLAGS:-} os/userimg/src/glue.c -o "$out/glue.o"
# USB debug link (os/usbdbg, docs/boot-flash-recovery.md); HOST_CFLAGS=-DWOS_NO_USBDBG leaves it off.
cc -Wall -Wextra -Werror ${FW_CFLAGS:-} ${HOST_CFLAGS:-} -Ios/usbdbg os/userimg/src/host.c -o "$out/host.o"
cc -Wall -Wextra -Werror ${FW_CFLAGS:-} ${HOST_CFLAGS:-} os/usbdbg/usbdbg_proto.c -o "$out/usbdbg_proto.o"
cc -Wall -Wextra -Werror ${FW_CFLAGS:-} ${HOST_CFLAGS:-} os/usbdbg/usbdbg_musb.c -o "$out/usbdbg_musb.o"
cc -Wall -Wextra -Werror ${FW_CFLAGS:-} ${HOST_CFLAGS:-} os/userimg/src/lcd_own.c -o "$out/lcd_own.o"
cc -Wall -Wextra -Werror ${FW_CFLAGS:-} ${HOST_CFLAGS:-} os/userimg/src/net.c -o "$out/net.o"
nix develop .#kernel -c arm-none-eabi-ld -T os/userimg/userimg.ld \
  "$out/entry.o" "$out/host.o" "$out/lcd_own.o" "$out/net.o" "$out/glue.o" "$out/usbdbg_proto.o" "$out/usbdbg_musb.o" \
  os/userimg/target/armv7-linux-androideabi/release/libwos_userimg.a -o "$out/host.elf"
nix develop .#kernel -c arm-none-eabi-objcopy -O binary "$out/host.elf" "$out/host.bin"
nix develop .#kernel -c python3 src/re/userimg_fp_check.py "$out/host.elf"
python3 src/re/userimg_patch_plan.py "$out" >/dev/null
python3 - "$out/patch-plan.json" "$out/host.bin" <<'PY'
import json, sys
path, blob = sys.argv[1:]
plan = json.load(open(path))
plan['blobs'][0]['file'] = blob
plan['blobs'][0]['why'] = 'WeaverOS hosted on the stock kernel, stock UI never runs (os/userimg/src/host.c)'
json.dump(plan, open(path, 'w'), indent=2)
PY
python3 src/re/userimg_image.py build "$out/patch-plan.json" "$out/user-host.bin"
echo "image: $out/user-host.bin"
sha256sum "$out/user-host.bin"
