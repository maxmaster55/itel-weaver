#!/usr/bin/env bash
# Size report and gate for wtui (docs/design-rune-drawer-claude.md, phases 0-2).
#
#   scripts/wtui-size.sh [--check] [--no-arm] [--no-rss] [--top N]
#   scripts/wtui-size.sh --initramfs [LIST]
#
# Builds the core `wtui` (`--no-default-features --bin wtui`, so no app-only
# module) and the card apps `wtui-apps` (feature `apps`), release, unstripped,
# own target dirs under os/linux/tui/target, and prints, per crate and per wtui
# module, the KB of code+data symbols from `nm -S`: the core for x86-64 and
# armv7, wtui-apps for x86-64. Then the `--host --fake` RSS of the core at
# Home, and of the core and Calculator's process with Calculator open.
#   --check      exit 1 when the core's x86-64 text+data exceeds PC_GATE_BYTES
#   --no-arm     skip armv7;  --no-rss  skip the RSS run;  --top N  rows shown (20)
#   --initramfs  list the files of an initramfs.list by size (default list:
#                $OUT/initramfs.list, the one build-linux.sh writes) and exit
#
# Grouping is by the first path segment of the demangled symbol; for generic
# instantiations (`<T as Trait>::f`, `core::ptr::drop_in_place<T>`) code
# instantiated in wtui may be charged to the generic's crate, so read the table
# as +-10 %. Rows sum to the nm total, not to `size`.
#
# armv7: with `${CROSS}gcc` (default arm-linux-gnueabihf-) it builds the real
# static binary like build-linux.sh. Without it only an object file is made
# (`--emit=obj`, ring's C/asm replaced by empty stubs, the link fails on
# purpose): the code is the final LTO'd wtui, only ring's few KB of asm are
# missing. Needs `rustup target add armv7-unknown-linux-gnueabihf`.
# Host builds on the owner's NixOS machine need RUSTFLAGS="-Clinker-features=-lld".
set -uo pipefail

# PC gate: x86-64 `size` text+data of the core (wtui), in bytes (section 0 of
# docs/design-rune-drawer-claude.md: ceiling 2.4 MB, target 2.1 MB). Phase 2
# measured 2,344,746 B, phase 5 2,409,963 B; the core trim of 2026-11-21
# (settings.conf without toml/serde, one shared sort, deflated font atlases)
# brought it to 2,049,115 B, and the gate follows it (rounded up to 10 KB) so
# growth is a decision, not drift.
PC_GATE_BYTES=2050000

root=$(cd "$(dirname "$0")/.." && pwd)
tui=$root/os/linux/tui
check=0; arm=1; rss=1; top=20; mode=size; list=
while [ $# -gt 0 ]; do
  case $1 in
    --check) check=1 ;;
    --no-arm) arm=0 ;;
    --no-rss) rss=0 ;;
    --top) shift; top=${1:-20} ;;
    --initramfs) mode=initramfs; if [ $# -gt 1 ] && [ "${2#-}" = "$2" ]; then shift; list=$1; fi ;;
    *) sed -n 2,16p "$0"; exit 2 ;;
  esac
  shift
done

if [ $mode = initramfs ]; then
  list=${list:-${OUT:-/mnt/data/agent-scratch/linux}/initramfs.list}
  [ -f "$list" ] || { echo "no $list (run scripts/build-linux.sh, or pass the list)"; exit 1; }
  # "file DEST SRC MODE UID GID": the size of SRC; dir/slink/nod cost nothing
  awk '$1=="file"{print $3, $2}' "$list" | while read -r src dest; do
    printf '%10d  %s  (%s)\n' "$(stat -Lc %s "$src" 2> /dev/null || echo 0)" "$dest" "$src"
  done | sort -rn | awk '{t+=$1; print} END{printf "%10d  total (files only)\n", t}'
  exit 0
fi

export CARGO_PROFILE_RELEASE_STRIP=false
cd "$tui" || exit 1

# group_nm FILE: table per crate, then per wtui module
group_nm() {
  nm -S -C -t d --defined-only "$1" 2> /dev/null | awk -v top="$top" '
    NF >= 4 && $2 ~ /^[0-9]+$/ && $3 ~ /^[tTdDrRbBvVwWsS]$/ {
      sz = $2 + 0; name = $4; for (i = 5; i <= NF; i++) name = name " " $i
      sub(/^(<|&|\*|dyn |mut |const )+/, "", name)   # <T as Trait>::f -> T
      k = name; sub(/[<(\[ ].*/, "", k)               # cut generics and args
      n = split(k, p, "::")
      crate = (n > 1) ? p[1] : "[other/C]"
      c[crate] += sz; tot += sz
      if (crate == "wtui") { m = (n > 2) ? p[2] : "(root)"; w[m] += sz }
    }
    END {
      for (k in c) printf "C\t%d\t%s\n", c[k], k
      for (k in w) printf "M\t%d\t%s\n", w[k], k
      printf "D\t%d\tnm total\n", tot
    }' | sort -t$'\t' -k1,1 -k2,2nr | awk -F'\t' -v top="$top" '
      $1 == "C" && nc++ < top { if (!hc++) printf "  %-28s %9s\n", "crate", "KB"; printf "  %-28s %9.0f\n", $3, $2 / 1024 }
      $1 == "D" { tot = sprintf("  %-28s %9.0f\n", $3, $2 / 1024) }
      $1 == "M" && nm++ < top { if (!hm++) { printf "%s\n  %-28s %9s\n", tot, "wtui module", "KB" }; printf "  %-28s %9.0f\n", $3, $2 / 1024 }'
}

fmt_mb() { awk -v b="$1" 'BEGIN { printf "%.2f", b / 1048576 }'; }
total_td() { size "$1" | awk 'NR==2{print $1+$2}'; }
fail=0

echo "== x86-64: core (wtui) =="
cargo build -q --release --no-default-features --bin wtui --target-dir target/size 2> target/size.log || { tail -20 target/size.log; echo "x86-64 core build failed"; exit 1; }
cargo build -q --release --bin wtui-apps --target-dir target/size 2> target/size.log || { tail -20 target/size.log; echo "x86-64 wtui-apps build failed"; exit 1; }
bin=target/size/release/wtui
apps=target/size/release/wtui-apps
td=$(total_td "$bin")
size "$bin" | sed 's/^/  /'
group_nm "$bin"
printf '\n  PC gate (core): text+data %d B (%s MB), limit %d B (%s MB): ' "$td" "$(fmt_mb "$td")" "$PC_GATE_BYTES" "$(fmt_mb "$PC_GATE_BYTES")"
if [ "$td" -gt "$PC_GATE_BYTES" ]; then echo "OVER"; fail=1; else echo "ok"; fi
echo "  wast/wat/wasm_encoder symbols: $(nm -C "$bin" | grep -cE '(^| |<)(wast|wat|wasm_encoder)::')"

echo; echo "== x86-64: card apps (wtui-apps) =="
size "$apps" | sed 's/^/  /'
group_nm "$apps"
apps_td=$(total_td "$apps")
printf '\n  text+data %d B (%s MB), no gate\n' "$apps_td" "$(fmt_mb "$apps_td")"

if [ $rss = 1 ]; then
  echo; echo "== --host --fake RSS =="
  run=$(mktemp -d "${TMPDIR:-/tmp}/wtui-size.XXXX")
  mkfifo "$run/keys"; mkdir "$run/data"
  # the core alone: devlink (a wtui-apps service) is measured with it off
  echo "devlink=false" > "$run/data/settings.conf"
  WTUI_APPS_BIN=$PWD/$apps "$bin" --fbout "$run/fb.raw" --keys "$run/keys" --fake --host --data "$run/data" 2> "$run/err.log" &
  pid=$!
  exec 3> "$run/keys"      # keep the fifo from reading EOF
  sleep 3
  st() { grep -E '^(VmRSS|RssAnon|RssFile|Threads)' "/proc/$1/status" | tr -s ' \t' ' ' | tr '\n' ' ' | sed 's/^/  /'; echo; }
  if kill -0 $pid 2> /dev/null; then
    echo "  core at Home:"; st $pid
    # Home's right soft opens the drawer; T9 "2252" (c-a-l-c) leaves only
    # Calculator (drawer::keys_for), OK opens it in its own process
    for k in ']' 2 2 5 2 o; do printf '%s' "$k" >&3; sleep 0.3; done
    sleep 2
    app=$(for a in $(pgrep -P $pid -x wtui-apps); do tr '\0' ' ' < /proc/$a/cmdline | grep -q ' calc' && echo $a; done | head -1)
    echo "  core with Calculator open:"; st $pid
    if [ -n "$app" ]; then echo "  wtui-apps calc:"; st "$app"; else echo "  wtui-apps calc did not start: $(tail -2 "$run/err.log")"; fi
  else echo "  wtui exited early: $(tail -2 "$run/err.log")"; fi
  exec 3>&-; kill $pid 2> /dev/null; wait $pid 2> /dev/null; rm -rf "$run"
fi

if [ $arm = 1 ]; then
  echo; echo "== armv7-unknown-linux-gnueabihf: core (wtui) =="
  tgt=armv7-unknown-linux-gnueabihf
  if ! rustup target list --installed 2> /dev/null | grep -qx $tgt; then
    echo "  skipped: target not installed (rustup target add $tgt)"
  else
    CROSS=${CROSS:-arm-linux-gnueabihf-}
    armflags="-C target-feature=+crt-static -C relocation-model=static"
    if command -v "${CROSS}gcc" > /dev/null; then
      RUSTFLAGS="$armflags" \
        CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER="${CROSS}gcc" \
        CC_armv7_unknown_linux_gnueabihf="${CROSS}gcc" AR_armv7_unknown_linux_gnueabihf="${CROSS}ar" \
        cargo build -q --release --no-default-features --bin wtui --target $tgt --target-dir target/size-arm 2> target/size-arm.log \
        || { tail -20 target/size-arm.log; echo "  armv7 build failed"; exit 1; }
      obj=target/size-arm/$tgt/release/wtui; echo "  (real static binary)"
    else
      stub=$(mktemp -d); trap 'rm -rf "$stub"' EXIT
      printf '#!/bin/sh\nwhile [ $# -gt 0 ]; do [ "$1" = -o ] && { shift; o=$1; }; shift; done\n[ -n "$o" ] && : > "$o"; exit 0\n' > "$stub/cc"
      printf '#!/bin/sh\nfor a; do case $a in *.a) f=$a;; esac; done\n[ -n "$f" ] && printf "!<arch>\\n" > "$f"; exit 0\n' > "$stub/ar"
      chmod +x "$stub/cc" "$stub/ar"
      rm -rf target/size-arm/$tgt/release/build/ring-* target/size-arm/$tgt/release/.fingerprint/ring-*
      touch "$stub/stamp"
      RUSTFLAGS="$armflags" CC_armv7_unknown_linux_gnueabihf="$stub/cc" AR_armv7_unknown_linux_gnueabihf="$stub/ar" \
        cargo rustc -q --release --no-default-features --target $tgt --target-dir target/size-arm --bin wtui -- --emit=obj > target/size-arm.log 2>&1
      obj=$(find target/size-arm/$tgt/release/deps -name 'wtui-*.o' ! -name '*rcgu*' -newer "$stub/stamp" | head -1)
      [ -n "$obj" ] || { tail -20 target/size-arm.log; echo "  armv7 object build failed"; exit 1; }
      echo "  (no ${CROSS}gcc: object file only, ring's C/asm missing, link skipped)"
    fi
    size "$obj" | sed 's/^/  /'
    group_nm "$obj"
  fi
fi

[ $check = 1 ] && exit $fail
exit 0
