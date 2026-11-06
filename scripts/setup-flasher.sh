#!/usr/bin/env bash
# Build the Linux flashing tools for the itel IT9220 (UMS9117).
#
#   ./scripts/setup-flasher.sh
#
# spd_dump (ilyakurdyukov/spreadtrum_flash) is a plain libusb C program.
# It is the tool fpdoom and every UMS9117 hacker uses, it runs on Linux,
# and it is the replacement for the Windows-only "SPD Upgrade Tool" /
# ResearchDownload.  fphelper_t117 extracts the pinmap/keymap from a
# kernel dump (needed later to drive the keypad and LCD ourselves).
#
# Everything builds inside the project's small pinned `.#kernel` shell.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC="$ROOT/tools/spreadtrum_flash_upstream"

if [ ! -d "$SRC" ]; then
    git clone --depth 1 https://github.com/ilyakurdyukov/spreadtrum_flash.git "$SRC"
fi

echo "==> building spd_dump and fphelper_t117 (source: $SRC @ $(git -C "$SRC" rev-parse --short HEAD))"
nix develop "$ROOT#kernel" -c bash -c "
    set -e
    make -C '$SRC' -s
    make -C '$SRC/fphelper_t117' -s
"

mkdir -p "$ROOT/tools/bin"
cp "$SRC/spd_dump" "$SRC/fphelper_t117/fphelper_t117" "$ROOT/tools/bin/"
echo "==> built:"
ls -la "$ROOT/tools/bin/"

cat <<'EOF'

Optional: let spd_dump run without sudo.  On NixOS add this to
configuration.nix and rebuild:

  services.udev.extraRules = ''
    SUBSYSTEMS=="usb", ATTRS{idVendor}=="1782", ATTRS{idProduct}=="4d00", MODE="0666", TAG+="uaccess"
  '';

Until then, scripts/phone-hello.sh runs spd_dump through sudo.
EOF
