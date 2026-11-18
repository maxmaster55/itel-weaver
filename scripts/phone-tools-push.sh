#!/usr/bin/env bash
# Install the card tools built by scripts/build-tools.sh on the phone:
#   scripts/with-phone.sh scripts/phone-tools-push.sh [OUT_DIR]
# Files go to /sdcard/.weaveros/tools (bin/, etc/, env, aliases). Each binary
# is pushed under a .new name and renamed, so a running tool is never
# overwritten. Nothing is started and nothing stays resident.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=${1:-/mnt/data/agent-scratch/tools-out}
T=/sdcard/.weaveros/tools
SH="python3 scripts/phone-sh.py --timeout 60"
$SH "mkdir -p $T/bin $T/etc"
args=()
for f in "$OUT"/bin/*; do args+=("$f" "$T/bin/$(basename "$f").new"); done
[ -f "$OUT/etc/ca-bundle.crt" ] && args+=("$OUT/etc/ca-bundle.crt" "$T/etc/ca-bundle.crt")
args+=("$OUT/env" "$T/env")
python3 scripts/phone-push.py "${args[@]}"
$SH "cd $T/bin && for f in *.new; do chmod 755 \$f && mv \$f \${f%.new}; done"
# the card is FAT (no symlinks): aliases for the applets the image lacks
if [ -x "$OUT/bin/busybox-full" ]; then
  $SH "busybox --list | sort > /tmp/a.have; $T/bin/busybox-full --list | sort | comm -13 /tmp/a.have - | grep -v '^\\[' | sed \"s|.*|alias &='busybox-full &'|\" > $T/aliases; rm /tmp/a.have; wc -l < $T/aliases"
fi
$SH "ls -l $T/bin"
