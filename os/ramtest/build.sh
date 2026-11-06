#!/usr/bin/env bash
# Build living.bin + the host tools (pack_reloc, libc_server) from the
# vendored fpdoom system layer in os/vendor/fpdoom.  Run inside the kernel shell:
#   nix develop .#kernel -c os/ramtest/build.sh
#   LCD_HZ=48000000 nix develop .#kernel -c os/ramtest/build.sh   (LCD SPI clock, default 48 MHz: ~30 fps, verified)
set -euo pipefail
cd "$(dirname "$0")"
F=../vendor/fpdoom
BIN=../../tools/bin
mkdir -p "$BIN"

[ -x "$BIN/pack_reloc" ] || gcc -s -O2 -std=c99 -o "$BIN/pack_reloc" "$F/pack_reloc/pack_reloc.c"
# libc_server: host side that serves the phone's file reads (pinmap/keymap).
[ -x "$BIN/libc_server" ] || gcc -s -O2 -std=c99 -DUSE_LIBUSB=1 -Wno-unused \
    $(pkg-config --cflags libusb-1.0) -o "$BIN/libc_server" "$F/libc_server/libc_server.c" \
    $(pkg-config --libs libusb-1.0)

LCD_HZ=${LCD_HZ:-48000000}
mkdir -p obj
[ "$(cat obj/.lcd_hz 2>/dev/null)" = "$LCD_HZ" ] || { rm -f obj/sys/syscode.o; echo "$LCD_HZ" > obj/.lcd_hz; }
make FPDOOM="$F" TOOLCHAIN=arm-none-eabi CC=arm-none-eabi-gcc \
    EXTRA_CFLAGS="-DITEL_LCD_HZ=$LCD_HZ -Wno-format -Wno-unterminated-string-initialization" \
    SYSDIR="$F/fpdoom" SYSDIR_T117="$F/ums9117" PACK_RELOC="$BIN/pack_reloc" "$@"
ls -la living.bin
