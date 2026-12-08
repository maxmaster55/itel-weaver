#!/usr/bin/env bash
# One LTE experiment on the phone (docs/lte.md), with the normal modem service
# stopped only for its duration and restarted afterwards.
#
#   scripts/with-phone.sh scripts/phone-lte-test.sh NAME SECONDS [MOCORD_ARGS...]
#
# Pushes os/linux/modem/lte-test.sh, refuses while a call is active, stops
# phoned, runs the test (log kept on the card as /sdcard/.weaveros/lte/NAME.log),
# then `phoned start`. Needs /sdcard/.weaveros/ltedsp49.bin on the card (first
# 0x49E000 bytes of the phone's ltedsp.bin). Output: /mnt/data/agent-scratch/lte/NAME.log and
# NAME-mocord.log (mocord's whole log). LTE_ENV adds environment settings for the run, e.g.
#   LTE_ENV="MOCORD=/sdcard/.weaveros/lte/mocord-rt MOCORD_RTPROF=1" scripts/with-phone.sh scripts/phone-lte-test.sh r1 60
set -uo pipefail
name=$1; secs=$2; shift 2
root=$(cd "$(dirname "$0")/.." && pwd); cd "$root"
mkdir -p /mnt/data/agent-scratch/lte
out=/mnt/data/agent-scratch/lte/$name.log
{
if python3 scripts/phone-at.py "AT+CLCC" 2>&1 | grep -q "+CLCC:"; then echo "call active, not stopping phoned"; exit 1; fi
python3 scripts/phone-push.py os/linux/modem/lte-test.sh /sdcard/.weaveros/lte-test.sh >/dev/null
python3 scripts/phone-sh.py --timeout 30 "mkdir -p /sdcard/.weaveros/lte; sh /sdcard/.weaveros/mocord/phoned stop; sleep 2; echo stopped"
python3 scripts/phone-sh.py --live --timeout $((secs + 150)) "${LTE_ENV:-} sh /sdcard/.weaveros/lte-test.sh $secs $*"
python3 scripts/phone-sh.py --timeout 30 "cp /tmp/lte-full.log /sdcard/.weaveros/lte/$name.log; killall mocord; sleep 1; sh /sdcard/.weaveros/mocord/phoned start; echo restarted"
} > "$out" 2>&1
python3 scripts/phone-sh.py --timeout 60 "cat /sdcard/.weaveros/lte/$name.log" > "${out%.log}-mocord.log" 2>&1
grep -v '^ *$' "$out" | grep -E '^t=|LTEDSP|STUB_ADDR|assert|^!!|detail|died|up after|restarted' | head -40
