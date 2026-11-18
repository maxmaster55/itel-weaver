#!/usr/bin/env bash
# PC tests for mocord's AT answer routing (os/linux/rootfs/src/mocord_at.h):
# orphaned commands, the SMS text prompt, give-up times.
#   scripts/test-mocord-at.sh
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
out=$(mktemp -d "${TMPDIR:-/tmp}/mocord-at.XXXXXX")
trap 'rm -rf "$out"' EXIT
cc=${CC:-cc}
command -v "$cc" >/dev/null || cc=gcc
"$cc" -std=gnu11 -O1 -g -Wall -Wextra -Werror -Wno-unused-function -fsanitize=address,undefined \
    -o "$out/mocord_at_test" "$root/os/linux/rootfs/src/mocord_at_test.c"
"$out/mocord_at_test"
