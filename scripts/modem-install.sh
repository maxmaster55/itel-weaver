#!/usr/bin/env bash
# Install the modem service (os/linux/modem/README.md) on the phone's SD card:
# mocord, atc, phoned and mocord's hooks into /sdcard/.weaveros/mocord.
# Builds mocord and atc first. No flash needed: the image's init starts
# /sdcard/.weaveros/mocord/phoned at boot when it is there (image bcd53c8+);
# on an older image run `/sdcard/.weaveros/mocord/phoned start` once per boot.
#   scripts/modem-install.sh            build + copy (+ restart if running)
set -euo pipefail
cd "$(dirname "$0")/.."
M=${MOCORD_OUT:-/mnt/data/agent-scratch/mocord}
scripts/build-mocord.sh >/dev/null
nix develop .#linux -c bash -c "armv7l-unknown-linux-gnueabihf-gcc -static -Os -Wall -Wextra -Werror \
    -o $M/bin/atc os/linux/rootfs/src/atc.c && armv7l-unknown-linux-gnueabihf-strip $M/bin/atc" >/dev/null 2>&1
P=/sdcard/.weaveros/mocord
python3 scripts/phone-sh.py "$P/phoned stop >/dev/null 2>&1; killall mocord 2>/dev/null; umount $P/hooks.txt 2>/dev/null; true" >/dev/null
python3 scripts/phone-push.py "$M/bin/mocord" $P/mocord "$M/bin/atc" $P/atc \
    os/linux/modem/phoned $P/phoned "$M/hooks.txt" $P/hooks.txt
python3 scripts/phone-sh.py "chmod 755 $P/mocord $P/atc $P/phoned; ln -sf $P/atc /tmp/atc; \
    [ -f /sdcard/.weaveros/modem.conf ] || printf 'APN=internet.vodafone.net\nDATA=1\nAUDIO=1\n' > /sdcard/.weaveros/modem.conf; sync" >/dev/null
echo "installed in $P; start: $P/phoned start"
