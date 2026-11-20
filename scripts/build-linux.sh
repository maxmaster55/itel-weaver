#!/usr/bin/env bash
# Linux for the itel IT9220: build the flashable UserImg (docs/linux.md).
#
#   scripts/build-linux.sh            -> $OUT/user-linux.bin (+ sha256)
#
# The stock kernel boots, the WeaverOS-only launcher (os/userimg/src/launch.c)
# hands the phone to os/linux/loader at 0x81000000, the loader starts the
# Linux zImage. Offline build only; the owner flashes (itel-flash), and
# `itel-flash --restore user.bin` goes back to stock.
#
# Needs (all overridable):
#   LINUX_SRC   Linux v6.12 tree (cloned with --depth 1 if missing)
#   BUSYBOX     static armhf busybox (Ubuntu busybox-static_*_armhf.deb is fine)
#   ARM_EABI    bin dir of gcc-arm-embedded (arm-none-eabi-*), for the
#               loader and launcher (nix build --inputs-from . nixpkgs#gcc-arm-embedded)
#   CROSS       Linux cross prefix for the kernel, t9keys and the GUI's linker
#               (arm-linux-gnueabihf-); the GUI also needs
#               `rustup target add armv7-unknown-linux-gnueabihf`
#   dump/backup-20261106-093440/user.bin   the phone's own UserImg
#   STOCK_KEY   dual boot (docs/calls-and-sms.md route B): holding this stock key code in the
#               first 8 s keeps the stock phone (calls, SMS, mobile data) for
#               that boot. Default 0x30 = the 0 key; STOCK_KEY=none = Linux always
#   LAUNCHER_ONLY=1  reuse $OUT/linux-ram.bin and redo only steps 6 and 7
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
out=${OUT:-/mnt/data/agent-scratch/linux}
# The kernel is PREEMPT_RT (itel.config): v6.12 + the RT patch set, from
# scripts/linux-rt-tree.sh. LINUX_SRC=... builds another tree.
if [ -z "${LINUX_SRC:-}" ]; then
    LINUX_SRC=$root/../linux-rt
    "$root/scripts/linux-rt-tree.sh" "$LINUX_SRC"
fi
CROSS=${CROSS:-arm-linux-gnueabihf-}
BUSYBOX=${BUSYBOX:-$root/tools/busybox-armhf}
ARM_EABI=${ARM_EABI:-}
STOCK_KEY=${STOCK_KEY:-0x30}
launch_cflags=()
[ "$STOCK_KEY" = none ] || launch_cflags=(-DWOS_STOCK_KEY="$STOCK_KEY")
# Wi-Fi firmware is 580 KB of RAM (the rootfs is a RAM disk) and nothing uses
# Wi-Fi yet: WCN_FW=path to put it back
wcn_fw=${WCN_FW:-none}
eabi() { "${ARM_EABI:+$ARM_EABI/}arm-none-eabi-$1" "${@:2}"; }
mkdir -p "$out"

if [ "${LAUNCHER_ONLY:-0}" != 1 ]; then
echo "=== 1. kernel tree ==="
[ -d "$LINUX_SRC" ] || { echo "no kernel tree at $LINUX_SRC"; exit 1; }
rm -rf "$LINUX_SRC/drivers/itel"
cp -r os/linux/kernel/drivers/itel "$LINUX_SRC/drivers/itel"
grep -q 'drivers/itel/Kconfig' "$LINUX_SRC/drivers/Kconfig" ||
    sed -i 's|^endmenu$|source "drivers/itel/Kconfig"\n\nendmenu|' "$LINUX_SRC/drivers/Kconfig"
grep -q 'itel/' "$LINUX_SRC/drivers/Makefile" ||
    echo 'obj-$(CONFIG_ITEL_UMS9117) += itel/' >> "$LINUX_SRC/drivers/Makefile"

echo "=== 2. initramfs (busybox + t9keys + WeaverOS GUI) ==="
[ -x "$BUSYBOX" ] || { echo "BUSYBOX=$BUSYBOX missing (static armhf busybox)"; exit 1; }
BUSYBOX=$(realpath "$BUSYBOX")   # the kernel build reads the list from another folder
rd="$out/initramfs"
rm -rf "$rd"; mkdir -p "$rd"
"${CROSS}gcc" -static -Os -Wall -Wextra -Werror -o "$rd/t9keys" os/linux/rootfs/src/t9keys.c
"${CROSS}strip" "$rd/t9keys"
# wtui: the phone interface on tty1 (default; ui=gui on the command line for the old GUI).
# Rust (os/linux/tui) on the weaver libraries: weaver-motion springs, weaver-color
# theme, weaver-icons baked at build time. The C version in rootfs/src/wtui keeps
# the console fonts (font.h) the Rust build reads.
# CC_/AR_: ring (rustls' crypto, for the Agent screen's HTTPS) has C and asm parts.
# Two programs (docs/design-rune-drawer-claude.md, section 1): the core `wtui`,
# built without the `apps` feature so it cannot reach an app-only module, and
# `wtui-apps`, the card apps it starts (found beside it, or in the card's bin/).
wtui_cargo() {
    (cd os/linux/tui &&
        CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER="${CROSS}gcc" \
        CC_armv7_unknown_linux_gnueabihf="${CROSS}gcc" AR_armv7_unknown_linux_gnueabihf="${CROSS}ar" \
        RUSTFLAGS="-C target-feature=+crt-static -C relocation-model=static" \
        cargo build -q --release --target armv7-unknown-linux-gnueabihf "$@")
}
wtui_cargo --no-default-features --bin wtui
cp os/linux/tui/target/armv7-unknown-linux-gnueabihf/release/wtui "$rd/wtui"
wtui_cargo --bin wtui-apps
# The rootfs is a RAM disk: every file in it stays in RAM. wtui runs from the
# card (/bin/wtui is a launcher, rootfs/wtui-launch); the image carries it
# xz-compressed only as the no-card fallback. Card files: $out/card/
# lc/lp/pb tuned for 4-byte ARM code: ~25 KB smaller than -9e; busybox xzcat
# decodes it (it has no BCJ filters, so --arm would not work).
xz --lzma2=preset=9e,lc=2,lp=2,pb=2,nice=273 -T1 --check=crc32 -c "$rd/wtui" > "$rd/wtui.xz"
mkdir -p "$out/card/.weaveros/bin"
cp "$rd/wtui" "$out/card/.weaveros/bin/wtui"
cp os/linux/tui/target/armv7-unknown-linux-gnueabihf/release/wtui-apps "$out/card/.weaveros/bin/wtui-apps"
# atc: AT command client for the modem service's AT server (phoned, port 4750)
"${CROSS}gcc" -static -Os -Wall -Wextra -o "$rd/atc" os/linux/rootfs/src/atc.c
"${CROSS}strip" "$rd/atc"
cp "$rd/atc" "$out/card/.weaveros/bin/atc"
# gsmdspd: GSM DSP and memory remote control over the USB network (bring-up)
"${CROSS}gcc" -static -Os -Wall -Wextra -Werror -o "$rd/gsmdspd" os/linux/rootfs/src/gsmdspd.c
"${CROSS}strip" "$rd/gsmdspd"
cp "$rd/gsmdspd" "$out/card/.weaveros/bin/gsmdspd"
# wcnctl: raw access to the Marlin2 Wi-Fi/BT/FM chip through /dev/wcn (docs/connectivity.md)
"${CROSS}gcc" -static -Os -Wall -Wextra -Werror -o "$rd/wcnctl" os/linux/rootfs/src/wcnctl.c
"${CROSS}strip" "$rd/wcnctl"
cp "$rd/wcnctl" "$out/card/.weaveros/bin/wcnctl"
# wcnd: Wi-Fi daemon (TAP wlan0, WPA2-PSK, udhcpc) on the same chip (docs/connectivity.md)
"${CROSS}gcc" -static -Os -Wall -Wextra -Werror -o "$rd/wcnd" os/linux/rootfs/src/wcnd.c
"${CROSS}strip" "$rd/wcnd"
cp "$rd/wcnd" "$out/card/.weaveros/bin/wcnd"
# wota: read/verify (and, in a write-enabled kernel, rewrite) UserImg through /dev/userimg (docs/boot-flash-recovery.md)
"${CROSS}gcc" -static -Os -Wall -Wextra -Werror -o "$rd/wota" os/linux/rootfs/src/wota.c
"${CROSS}strip" "$rd/wota"
cp "$rd/wota" "$out/card/.weaveros/bin/wota"
# the chip's firmware and the phone's own calibration block: on the card, not in RAM
[ -f dump/backup-20261106-093440/wcn.bin ] && scripts/wcn-card-files.sh "$out/card" >/dev/null
list="$out/initramfs.list"
{
    for d in /bin /sbin /usr /usr/bin /usr/sbin /etc /proc /sys /dev /tmp /run /root /mnt; do
        echo "dir $d 0755 0 0"
    done
    echo "nod /dev/console 0600 0 0 c 5 1"
    echo "nod /dev/tty1 0600 0 0 c 4 1"
    echo "nod /dev/null 0666 0 0 c 1 3"
    echo "file /bin/busybox $BUSYBOX 0755 0 0"
    echo "file /bin/t9keys $rd/t9keys 0755 0 0"
    echo "file /bin/wtui $root/os/linux/rootfs/wtui-launch 0755 0 0"
    echo "file /bin/wtui.xz $rd/wtui.xz 0644 0 0"
    # atc and gsmdspd are only used by phoned, which lives on the card too
    echo "slink /bin/atc /sdcard/.weaveros/bin/atc 0777 0 0"
    echo "file /bin/usbmode $root/os/linux/rootfs/usbmode 0755 0 0"
    echo "slink /bin/gsmdspd /sdcard/.weaveros/bin/gsmdspd 0777 0 0"
    echo "slink /bin/wcnctl /sdcard/.weaveros/bin/wcnctl 0777 0 0"
    echo "slink /bin/wcnd /sdcard/.weaveros/bin/wcnd 0777 0 0"
    echo "slink /bin/wota /sdcard/.weaveros/bin/wota 0777 0 0"
    # wasm apps for wtui's Apps screen (os/linux/wapps)
    echo "dir /usr/share 0755 0 0"
    echo "dir /usr/share/weaveros 0755 0 0"
    echo "dir /usr/share/weaveros/apps 0755 0 0"
    for w in $(ls "$root"/os/linux/wapps/*.wasm 2>/dev/null); do
        echo "file /usr/share/weaveros/apps/$(basename "$w") $w 0644 0 0"
    done
    # sample files for the interface's Files and Reader (RAM only: lost at power off)
    echo "dir /sdcard 0755 0 0"
    echo "dir /sdcard/apps 0755 0 0"
    (cd os/sim/sdcard && find . -mindepth 1 | sort | while read -r f; do
        if [ -d "$f" ]; then echo "dir /sdcard/${f#./} 0755 0 0"
        else echo "file /sdcard/${f#./} $root/os/sim/sdcard/${f#./} 0644 0 0"; fi
    done)
    echo "file /init $root/os/linux/rootfs/init 0755 0 0"
    echo "file /bin/getty-loop $root/os/linux/rootfs/getty-loop 0755 0 0"
    echo "file /bin/info $root/os/linux/rootfs/info 0755 0 0"
    echo "file /bin/net $root/os/linux/rootfs/net 0755 0 0"
    echo "file /etc/net.conf $root/os/linux/rootfs/net.conf 0644 0 0"
    echo "file /etc/hosts $root/os/linux/rootfs/hosts 0644 0 0"
    echo "file /etc/nsswitch.conf $root/os/linux/rootfs/nsswitch.conf 0644 0 0"
    # Marlin2 firmware for ums9117-wcn (docs/connectivity.md): the phone's own WCNCODE
    # partition, cut to the 0x90c00 bytes stock downloads. Not in the repo;
    # without the backup the driver only reads the chip id. WCN_FW=none skips it.
    if [ "$wcn_fw" != none ] && [ -f "$wcn_fw" ]; then
        head -c $((0x90c00)) "$wcn_fw" > "$rd/wcn.bin"
        echo "dir /lib 0755 0 0"
        echo "dir /lib/firmware 0755 0 0"
        echo "dir /lib/firmware/itel 0755 0 0"
        echo "file /lib/firmware/itel/wcn.bin $rd/wcn.bin 0644 0 0"
    fi
    echo "file /etc/profile $root/os/linux/rootfs/profile 0644 0 0"
    echo "file /etc/motd $root/os/linux/rootfs/motd 0644 0 0"
    # every applet as a symlink (busybox --list needs qemu-arm to run, so the
    # list is kept in the repo)
    while read -r a; do
        [ -n "$a" ] || continue
        case "$a" in busybox|init|linuxrc) continue ;; esac
        echo "slink /bin/$a busybox 0777 0 0"
    done < os/linux/rootfs/applets.txt
} > "$list"

echo "=== 3. kernel ==="
kmake() { make -C "$LINUX_SRC" ARCH=arm CROSS_COMPILE="$CROSS" O="$out/kbuild" LOCALVERSION= "$@"; }
mkdir -p "$out/kbuild"
kmake -s allnoconfig
sed "s|@INITRAMFS@|$list|" os/linux/kernel/itel.config > "$out/itel.config"
"$LINUX_SRC/scripts/kconfig/merge_config.sh" -m -O "$out/kbuild" "$out/kbuild/.config" "$out/itel.config" >/dev/null
kmake -s olddefconfig
# every =y line of the fragment must have survived (unmet dependencies drop silently)
missing=0
while IFS= read -r l; do
    case "$l" in CONFIG_*=y) grep -qx "$l" "$out/kbuild/.config" || { echo "config lost: $l"; missing=1; } ;; esac
done < "$out/itel.config"
[ $missing = 0 ] || exit 1
kmake -s -j"$(nproc)" zImage
cp "$out/kbuild/arch/arm/boot/zImage" "$out/zImage"

echo "=== 4. device trees ==="
for t in sprd arch; do
    T=$(echo $t | tr a-z A-Z)
    cpp -nostdinc -undef -D__DTS__ -DTIMER_$T -x assembler-with-cpp os/linux/kernel/it9220.dts |
        dtc -q -I dts -O dtb -o "$out/it9220-$t.dtb" -
done

echo "=== 5. loader ==="
python3 - "$LINUX_SRC/lib/fonts/font_8x16.c" "$out/font.h" <<'PY'
import re, sys
src = open(sys.argv[1]).read()
body = src[src.index('{', src.index('fontdata_8x16')):]
body = body[body.index('{', 1):]                 # skip the font_desc header block
body = re.sub(r'/\*.*?\*/', '', body, flags=re.S)  # glyph comments hold 0x.. too
vals = re.findall(r'0x[0-9a-fA-F]{2}', body)
assert len(vals) >= 4096, len(vals)
vals = vals[:4096]
with open(sys.argv[2], 'w') as f:
    f.write('/* generated from Linux lib/fonts/font_8x16.c by scripts/build-linux.sh */\n')
    f.write('static const unsigned char font_8x16[4096] = {\n')
    for i in range(0, 4096, 16):
        f.write('  ' + ', '.join(vals[i:i + 16]) + ',\n')
    f.write('};\n')
PY
lf=(-mcpu=cortex-a7 -marm -mfloat-abi=soft -mgeneral-regs-only -mno-unaligned-access
    -ffreestanding -fno-builtin -nostdlib -Os -Wall -Wextra -Werror)
eabi gcc "${lf[@]}" -c os/linux/loader/start.S -o "$out/start.o"
eabi gcc "${lf[@]}" -I "$out" -c os/linux/loader/loader.c -o "$out/loader.o"
eabi gcc "${lf[@]}" -I "$out" -c os/linux/loader/payload.S -o "$out/payload.o"
eabi ld -T os/linux/loader/loader.ld "$out/start.o" "$out/loader.o" "$out/payload.o" -o "$out/loader.elf"
eabi objcopy -O binary "$out/loader.elf" "$out/linux-ram.bin"
ls -la "$out/zImage" "$out/linux-ram.bin"

fi   # LAUNCHER_ONLY

echo "=== 6. launcher blob (stock key: $STOCK_KEY) ==="
mkdir -p "$out/ram"
cp "$out/linux-ram.bin" "$out/ram/weaveros-ram.bin"
eabi gcc -c -mcpu=cortex-a7 -mthumb os/userimg/src/entry.s -o "$out/entry.o"
eabi gcc -c -mcpu=cortex-a7 -I "$out/ram" os/userimg/src/launch_img.s -o "$out/launch_img.o"
eabi gcc -c -mcpu=cortex-a7 -mthumb -mfloat-abi=soft -Os -ffreestanding -fno-builtin \
    -mno-unaligned-access -Wall -Wextra -Werror ${FW_CFLAGS:-} "${launch_cflags[@]}" \
    os/userimg/src/launch.c -o "$out/launch.o"
eabi ld -T os/userimg/userimg.ld "$out/entry.o" "$out/launch.o" "$out/launch_img.o" -o "$out/launcher.elf"
eabi objcopy -O binary "$out/launcher.elf" "$out/launcher.bin"

echo "=== 7. UserImg ==="
python3 src/re/userimg_patch_plan.py "$out" >/dev/null
python3 - "$out/patch-plan.json" "$out/launcher.bin" <<'PY'
import json, sys
path, blob = sys.argv[1:]
plan = json.load(open(path))
plan['blobs'][0]['file'] = blob
plan['blobs'][0]['why'] = 'WeaverOS launcher handing the phone to the Linux loader (os/linux)'
json.dump(plan, open(path, 'w'), indent=2)
PY
python3 src/re/userimg_image.py build "$out/patch-plan.json" "$out/user-linux.bin" | tail -2
python3 src/re/userimg_image.py check "$out/user-linux.bin" | tail -2
sha256sum "$out/user-linux.bin"
