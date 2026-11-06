#!/usr/bin/env bash
# Build weaveros.bin: the Rust shell (staticlib, armv7 softfp, Thumb-2)
# linked with glue.c and fpdoom's UMS9117 system layer.
#   nix develop ..#kernel -c os/phone/build.sh      (needs arm-none-eabi-gcc)
# The clock starts at the build time (local), since RAM mode has no RTC yet.
set -euo pipefail
cd "$(dirname "$0")"
F=../vendor/fpdoom
BIN=../../tools/bin
[ -x "$BIN/pack_reloc" ] || ../ramtest/build.sh >/dev/null

export WOS_BUILD_TIME="$(TZ=${WOS_TZ:-Africa/Cairo} date +'%Y %m %d %H %M %S')"
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="$PWD/tools/host-cc" \
    CARGO_TARGET_ARMV7_LINUX_ANDROIDEABI_RUSTFLAGS="-Crelocation-model=pic" \
    cargo build --release --target armv7-linux-androideabi

LCD_HZ=${LCD_HZ:-48000000}
mkdir -p obj
[ "$(cat obj/.lcd_hz 2>/dev/null)" = "$LCD_HZ" ] || { rm -f obj/sys/syscode.o; echo "$LCD_HZ" > obj/.lcd_hz; }
rm -f obj/weaveros.elf   # always relink: the Rust library changes underneath make
make FPDOOM="$F" TOOLCHAIN=arm-none-eabi CC=arm-none-eabi-gcc \
    EXTRA_CFLAGS="-DITEL_LCD_HZ=$LCD_HZ -Wno-format -Wno-unterminated-string-initialization" \
    SYSDIR="$F/fpdoom" SYSDIR_T117="$F/ums9117" PACK_RELOC="$BIN/pack_reloc" "$@"
ls -la weaveros.bin
