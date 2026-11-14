#!/usr/bin/env bash
# Build wtui. Default: armhf static for the phone -> /mnt/data/agent-scratch/wtui/wtui
#   build.sh            cross build (like scripts/build-mocord.sh)
#   build.sh host       plain gcc build -> /mnt/data/agent-scratch/wtui/wtui-host (for testing with --host --fake)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../../.." && pwd); cd "$root"
out=/mnt/data/agent-scratch/wtui; mkdir -p "$out"
src="os/linux/rootfs/src/wtui/wtui.c os/linux/rootfs/src/wtui/modem.c os/linux/rootfs/src/wtui/fb.c os/linux/rootfs/src/wtui/apps.c"
flags="-std=gnu11 -Os -Wall -Wextra -D_FILE_OFFSET_BITS=64"
if [ "${1:-}" = host ]; then
    gcc $flags -o "$out/wtui-host" $src
    echo "$out/wtui-host"
else
    nix develop .#linux -c env NIX_HARDENING_ENABLE= armv7l-unknown-linux-gnueabihf-gcc -static $flags -ffunction-sections -fdata-sections -Wl,--gc-sections -o "$out/wtui" $src
    nix develop .#linux -c armv7l-unknown-linux-gnueabihf-strip "$out/wtui"
    ls -l "$out/wtui"
fi
