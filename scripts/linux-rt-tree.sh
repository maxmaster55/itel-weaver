#!/usr/bin/env bash
# Prepare the PREEMPT_RT kernel tree for scripts/build-linux.sh: a git
# worktree of the v6.12 tree (../linux) with the RT patch set applied.
# 6.12.8-rt7 is the first RT release for 6.12; all of its patches apply to
# plain v6.12 (it brings the 32-bit ARM support mainline 6.12 lacks: VFP
# locking, ARCH_SUPPORTS_RT, fault-handler interrupts).
#
#   scripts/linux-rt-tree.sh [DEST]     default: ../linux-rt next to ../linux
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
base=${LINUX_BASE:-$root/../linux}
dest=${1:-$root/../linux-rt}
RT=patches-6.12.8-rt7.tar.xz
URL=https://cdn.kernel.org/pub/linux/kernel/projects/rt/6.12/older/$RT
SHA=${RT_SHA256:-87ac29aa73a7a2543372b7f45235c939a4ccf12a52081dfd1170600978d05eab}
[ -f "$dest/.rt-applied" ] && { echo "$dest: ready"; exit 0; }
[ -d "$base/.git" ] || git clone --depth 1 -b v6.12 https://github.com/torvalds/linux.git "$base"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL -o "$work/$RT" "$URL"
[ -z "$SHA" ] || echo "$SHA  $work/$RT" | sha256sum -c -
tar xJf "$work/$RT" -C "$work"
rm -rf "$dest"
git -C "$base" worktree prune
git -C "$base" worktree add --detach "$dest" v6.12 2>/dev/null || git -C "$base" worktree add --detach "$dest" HEAD
cd "$dest"
while read -r p; do
    case "$p" in \#*|"") continue ;; esac
    patch -p1 -s -F3 < "$work/patches/$p"
done < "$work/patches/series"
echo "$RT" > .rt-applied
echo "$dest: v6.12 + $RT"
