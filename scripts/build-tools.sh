#!/usr/bin/env bash
# Build the phone's command-line tools: static armv7 hard-float musl binaries
# from the pinned nixpkgs (pkgsCross.armv7l-hf-multiplatform.pkgsStatic), for
# /sdcard/.weaveros/tools (docs/phone-agent.md). Nothing goes in the UserImg (it is full).
#
#   scripts/build-tools.sh [OUT_DIR [ATTR...]]   default OUT_DIR /mnt/data/agent-scratch/tools-out
#   PUSH=1 scripts/build-tools.sh                also install on the phone (takes the phone lock)
#
# A tool that fails to build is reported as SKIP; the rest still install.
# Build trees stay in the nix store (gc roots in tools-build); only the
# stripped binaries are copied to OUT_DIR, outside the repo and never committed.
set -uo pipefail
cd "$(dirname "$0")/.."
OUT=${1:-/mnt/data/agent-scratch/tools-out}
shift || true
LINKS=/mnt/data/agent-scratch/tools-build
BIN=$OUT/bin
mkdir -p "$BIN" "$LINKS"
PKGS=pkgsCross.armv7l-hf-multiplatform.pkgsStatic
STRIP=$(for o in $(nix build --inputs-from . "nixpkgs#pkgsCross.armv7l-hf-multiplatform.buildPackages.binutils" --no-link --print-out-paths 2>/dev/null); do ls "$o"/bin/*-strip 2>/dev/null; done | head -1)

# zip (3.0) is left out: its musl build stops with "uzoff_t not same size as zoff_t"
# nixpkgs attribute : binaries to install (src or src=installed-name, comma separated)
TOOLS=(
  "busybox:busybox=busybox-full"
  "jq:jq"
  "sqlite:sqlite3"
  "curl:curl"
  "socat:socat"
  "rsync:rsync"
  "lua:lua"
  "nano:nano"
  "tmux:tmux"
  "htop:htop"
  "strace:strace"
  "file:file"
  "bc:bc"
  "sox:sox"
  "lame:lame"
  "unzip:unzip"
  "xz:xz"
)
for t in "${TOOLS[@]}"; do
  attr=${t%%:*}
  bins=${t#*:}
  if [ $# -gt 0 ] && [[ " $* " != *" $attr "* ]]; then continue; fi
  echo "== $attr"
  outs=$(nix build --inputs-from . "nixpkgs#$PKGS.$attr" --out-link "$LINKS/$attr" --print-out-paths 2>"$LINKS/$attr.log") ||
    { echo "SKIP $attr (build failed, see $LINKS/$attr.log)"; continue; }
  for b in ${bins//,/ }; do
    src=${b%%=*}
    dst=${b#*=}
    f=$(for o in $outs; do [ -x "$o/bin/$src" ] && echo "$o/bin/$src"; done | head -1)
    [ -n "$f" ] || { echo "SKIP $attr: no bin/$src"; continue; }
    cp -L "$f" "$BIN/$dst" && chmod 755 "$BIN/$dst"
    [ -n "$STRIP" ] && "$STRIP" "$BIN/$dst" 2>/dev/null
    echo "ok $dst $(stat -c %s "$BIN/$dst")"
  done
  if [ "$attr" = file ]; then # file's magic database
    mkdir -p "$OUT/etc" && cp -L "$LINKS/file/share/misc/magic.mgc" "$OUT/etc/magic.mgc"
  fi
  if [ "$attr" = curl ]; then # curl's TLS trust store
    ca=$(nix build --inputs-from . nixpkgs#cacert --no-link --print-out-paths | head -1)
    mkdir -p "$OUT/etc" && cp -L "$ca/etc/ssl/certs/ca-bundle.crt" "$OUT/etc/ca-bundle.crt"
  fi
done
# shell side: PATH, CA bundle, aliases for applets the image's busybox lacks
cp os/tools/phone-tools/env.sh "$OUT/env"
ls -l "$BIN"
if [ "${PUSH:-0}" = 1 ]; then
  scripts/with-phone.sh scripts/phone-tools-push.sh "$OUT"
fi
