#!/usr/bin/env bash
# Build mocord (os/linux/rootfs/src/mocord.c) and its data files for the phone.
#   scripts/build-mocord.sh [OUTDIR]     default /mnt/data/agent-scratch/mocord
# Result: OUTDIR/bin/mocord, OUTDIR/{code.bin,rw.bin,iram.bin,nv.bin,hooks.txt}
# PC test: nix develop .#kernel -c qemu-arm -B 0x100000000 OUTDIR/bin/mocord --fake OUTDIR/fakemem -d OUTDIR txinit txtest
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd); cd "$root"
out=${1:-/mnt/data/agent-scratch/mocord}; mkdir -p "$out/bin"
# no _FORTIFY_SOURCE: its longjmp check rejects the jump off the hook stack
nix develop .#linux -c env NIX_HARDENING_ENABLE= armv7l-unknown-linux-gnueabihf-gcc -static -O2 -Wall -Wextra -mthumb \
    -U_FORTIFY_SOURCE -D_FORTIFY_SOURCE=0 -D_FILE_OFFSET_BITS=64 \
    -Wl,-Ttext-segment=0x90000000 -o "$out/bin/mocord" os/linux/rootfs/src/mocord.c
nix develop .#kernel -c python3 src/re/mocord_prep.py dump/hello-20261106-092734/kernel.bin "$out" >/dev/null
sha256sum "$out/bin/mocord" "$out/hooks.txt" | cut -c1-16,65-
