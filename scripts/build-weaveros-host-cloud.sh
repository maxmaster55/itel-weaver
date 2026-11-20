#!/usr/bin/env bash
# Same image as build-weaveros-host.sh, built without Nix (cloud sessions):
# rustup nightly with rust-src (-Zbuild-std, strict alignment), clang for C
# and assembly, ld.lld. Offline build only; the owner flashes.
#   OUT=dir HOST_CFLAGS=... scripts/build-weaveros-host-cloud.sh
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
out=${OUT:-$root/os/userimg/target/host-cloud}
mkdir -p "$out"
(
  cd os/userimg
  CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_RUSTFLAGS="-Crelocation-model=pic -Ctarget-feature=-neon,-d32,+strict-align -Clinker=clang" \
  cargo +nightly build --release -Zbuild-std=core,alloc --target armv7-linux-androideabi
)
T="--target=armv7a-none-eabi -mcpu=cortex-a7"
cc() { clang $T -c -mthumb -mfloat-abi=softfp -mfpu=vfpv3-d16 -O2 -ffreestanding -fno-builtin -mno-unaligned-access "$@"; }
clang $T -c -mthumb os/userimg/src/entry.s -o "$out/entry.o"
python3 src/re/fw_map_check.py >/dev/null
cc -DWOS_DIAG ${FW_CFLAGS:-} os/userimg/src/glue.c -o "$out/glue.o"
# USB debug link (os/usbdbg, docs/boot-flash-recovery.md); HOST_CFLAGS=-DWOS_NO_USBDBG leaves it off.
cc -Wall -Wextra -Werror ${FW_CFLAGS:-} ${HOST_CFLAGS:-} -Ios/usbdbg os/userimg/src/host.c -o "$out/host.o"
cc -Wall -Wextra -Werror ${FW_CFLAGS:-} ${HOST_CFLAGS:-} os/usbdbg/usbdbg_proto.c -o "$out/usbdbg_proto.o"
cc -Wall -Wextra -Werror ${FW_CFLAGS:-} ${HOST_CFLAGS:-} os/usbdbg/usbdbg_musb.c -o "$out/usbdbg_musb.o"
cc -Wall -Wextra -Werror ${FW_CFLAGS:-} ${HOST_CFLAGS:-} os/userimg/src/lcd_own.c -o "$out/lcd_own.o"
cc -Wall -Wextra -Werror ${FW_CFLAGS:-} ${HOST_CFLAGS:-} os/userimg/src/net.c -o "$out/net.o"
ld.lld -T os/userimg/userimg.ld "$out/entry.o" "$out/host.o" "$out/lcd_own.o" "$out/net.o" "$out/glue.o" "$out/usbdbg_proto.o" "$out/usbdbg_musb.o" \
  os/userimg/target/armv7-linux-androideabi/release/libwos_userimg.a -o "$out/host.elf"
llvm-objcopy -O binary "$out/host.elf" "$out/host.bin"
python3 src/re/userimg_fp_check.py "$out/host.elf"
python3 src/re/userimg_patch_plan.py "$out" >/dev/null
python3 - "$out/patch-plan.json" "$out/host.bin" <<'PY'
import json, sys
path, blob = sys.argv[1:]
plan = json.load(open(path))
plan['blobs'][0]['file'] = blob
plan['blobs'][0]['why'] = 'WeaverOS hosted on the stock kernel, own panel path (os/userimg/src/host.c, lcd_own.c)'
json.dump(plan, open(path, 'w'), indent=2)
PY
python3 src/re/userimg_image.py build "$out/patch-plan.json" "$out/user-host.bin" | tail -2
python3 src/re/userimg_image.py check "$out/user-host.bin" | tail -2
echo "image: $out/user-host.bin"
sha256sum "$out/user-host.bin"
