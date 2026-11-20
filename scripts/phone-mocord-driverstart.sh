#!/usr/bin/env bash
# Stock MOCOR's radio power-on and layer-1 init through mocord (docs/modem.md §7),
# then the GSM DSP started by Linux's own gsmdsp driver, whose mailbox handlers
# are live. On 2026-11-14 this combination gave the first mailbox messages from
# the DSP under Linux without a freeze (docs/modem.md §7.1); stock's own DSP start
# with nobody serving the mailbox froze the phone.
#
#   scripts/phone-mocord-driverstart.sh
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
l1=$(cat "$here/../src/re/data/mocord-l1init.cmd")
fw=$(mktemp); trap 'rm -f "$fw"' EXIT
head -c 3145728 "$here/../dump/backup-20261106-093440/gsmdsp.bin" > "$fw"
echo "== firmware into DSP RAM, DSP held in reset"
python3 "$here/phone-dsp.py" --fw "$fw" stop "loadtcp 4730" state | tail -5
echo "== stock radio power-on and layer-1 init (no DSP start)"
python3 "$here/phone-sh.py" --live --timeout 120 \
  "cd /sdcard/.weaveros/mocord && ./mocord timeout:5 call:0x80feddd8 call:0x8106469a set:0x81c3d43c:2 $l1 2>&1 | grep -c returns"
echo "== DSP start by the Linux driver"
python3 "$here/phone-dsp.py" "start 200" state "events 16 500" "rd32 ram 20050 2" "rd32 ram 19ca4 1" state
