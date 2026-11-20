#!/usr/bin/env bash
# Run stock MOCOR's layer-1 init and its own GSM DSP start inside Linux on the
# phone with mocord (docs/modem.md §7), reading the DSP's state right after the start.
# Output is live, so if the phone freezes the last line shows how far it got.
#
#   scripts/phone-mocord-dspstart.sh A   layer-1 init + DSP start only
#   scripts/phone-mocord-dspstart.sh B   A with stock's mailbox init first
#   scripts/phone-mocord-dspstart.sh C   B with the calibration load after the start
#
# The 2026-11-14 run of C froze the phone a few ms after the DSP start. Run A
# first. Linux's own gsmdsp driver is stopped first (it holds the DSP in reset).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
variant=${1:?A, B or C}
l1=$(cat "$here/../src/re/data/mocord-l1init.cmd")
probe="get:0x80119ca4 get:0x80120050 get:0x80120054"
pre="call:0x80FEFB20:0 call:0x81476420 call:0x8147EF06 call:0x8147D13E call:0x811ECF7C"
mbox=""; cal=""
case $variant in
A) ;;
B) mbox="call:0x815252C2" ;;
C) mbox="call:0x815252C2"; cal="call:0x810EEB6C $probe" ;;
*) echo "variant must be A, B or C" >&2; exit 2 ;;
esac
# the firmware is not in DSP RAM after a boot: stream it through the driver
# (first 3 MiB of the partition: the driver's limit; the rest is padding)
fw=$(mktemp); trap 'rm -f "$fw"' EXIT
head -c 3145728 "$here/../dump/backup-20261106-093440/gsmdsp.bin" > "$fw"
python3 "$here/phone-dsp.py" --fw "$fw" \
  stop "loadtcp 4730" state | tail -5
python3 "$here/phone-sh.py" --live --timeout 120 \
  "cd /sdcard/.weaveros/mocord && ./mocord timeout:5 call:0x80feddd8 call:0x8106469a set:0x81c3d43c:2 $l1 $mbox $pre $probe call:0x8119941E $probe sleep:1 $probe sleep:4 $probe sleep:15 $probe sleep:80 $probe $cal sleep:500 $probe 2>&1 | grep -v 'NV size'"
