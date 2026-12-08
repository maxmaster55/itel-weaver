#!/usr/bin/env bash
# Run stock MOCOR's modem start-up and its tasks in mocord on the phone
# (docs/modem.md). Needs a Linux image with /dev/mocirq (e8c24538 or later).
#
#   scripts/phone-mocord-run.sh [MS] [extra mocord commands before txrun]
#
# Pushes mocord and hooks.txt to /tmp, loads the GSM DSP firmware through
# gsmdspd and closes /dev/gsmdsp (stock's mailbox driver takes the lines),
# arms the freeze watchdog, then: stock's normal-mode start-up (0x80f33ef2:
# modem init and the protocol stack's tasks), stock's mailbox
# init, irqfwd, txrun:MS (default 3000). Output is live; a log is kept in $LOG.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); root=$here/..
M=${MOCORD_OUT:-/mnt/data/agent-scratch/mocord}
ms=${1:-3000}; shift || true
LOG=${LOG:-/tmp/phone-mocord-run.log}
fw=$(mktemp); trap 'rm -f "$fw"' EXIT
head -c 3145728 "$root/dump/backup-20261106-093440/gsmdsp.bin" > "$fw"
python3 "$here/phone-push.py" "$M/bin/mocord" /tmp/mocord "$M/hooks.txt" /tmp/hooks.txt >/dev/null
python3 "$here/phone-dsp.py" --fw "$fw" open stop "loadtcp 4730" close >/dev/null 2>&1 || true
python3 "$here/phone-sh.py" "chmod +x /tmp/mocord; umount /sdcard/.weaveros/mocord/hooks.txt 2>/dev/null; mount --bind /tmp/hooks.txt /sdcard/.weaveros/mocord/hooks.txt; echo 10 > /sys/devices/platform/40600000.pmic/watchdog" >/dev/null
# stock threads Linux must not run: the phone's own apps, keypad, serial diagnostics
# what stock's mailbox HAL init 0x812BA320 and the "DoIdleOnPage" timer creation
# 0x8121566C do in the full boot function 0x80F4E31C, which mocord does not run
# (docs/modem.md): without them the GSM DSP's responses are never read
MBOXHAL="set:0x82665304:0x11D00 set:0x82665308:0x11D04 set:0x8266530C:0 set:0x82665310:0 set:0x82665314:0x11D08 set:0x82665318:0x11D0C set:0x8266531C:0 set:0x82665320:0 set:0x81C437EC:0x812D9D55 later:500:0x8121566C"
PARK=${PARK-park:T_P_APP park:T_KPDSVR park:T_CM park:T_DIAG park:T_AUDIO}
# MOCORD_TRACE=96 (GSM layer 1), =all, =76,96-111 ...: stock's compressed traces (docs/modem.md)
tr=${MOCORD_TRACE:-none}
if [ "$tr" != none ]; then
    python3 "$here/phone-push.py" "$M/trace_ids.bin" /tmp/trace_ids.bin "$M/trace_files.txt" /tmp/trace_files.txt "$M/trace_mods.txt" /tmp/trace_mods.txt >/dev/null
fi
probe="get:0x80119ca4 get:0x80120054 get:0x801b8000"
python3 "$here/phone-sh.py" --live --timeout 200 "${MOCORD_WHERE:+MOCORD_WHERE=1 }MOCORD_TRACE=$tr MOCORD_TRACE_DIR=/tmp MOCORD_TRACE_RATE=${MOCORD_TRACE_RATE:-40} /tmp/mocord -d /sdcard/.weaveros/mocord timeout:20 native:alloc native:sci_alloc native:free call:0x810105A4 txinit call:0x8151A9AA call:0x80EA2FCA call:0x80F473F8 call:0x80feddd8 set:0x81c3d43c:2 call:0x815252C2 irqfwd call:0x80F33EF2 $MBOXHAL $PARK $* txrun:$ms $probe threads 2>&1 | grep -v 'NV '; cat /sys/devices/platform/mocirq/lines" > "$LOG" 2>&1 || true
grep -v "^/ #\|__DONE\|^[a-zA-Z0-9:]* *call:\|^ll:\|^ve:" "$LOG" | sed -n '/call 0x815252C2/,$p' | cut -c1-170
