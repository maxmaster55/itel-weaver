#!/usr/bin/env bash
# One traced mocord run on the phone to see why GPRS is lost at a cell change
# (docs/handoff.md, 2026-11-20). Copies the trace tables, the phone-side
# watcher (os/linux/modem/gprs-trace.sh) and, unless NOPHONED=1, this tree's
# phoned to the phone, then starts the watcher and returns. The watcher stops
# tracing by itself (see its header) and leaves its logs in
# /sdcard/.weaveros/log/{gprs-trace,mocord-gprs-trace,phoned-gprs-trace}-STAMP.log.
#
#   scripts/with-phone.sh scripts/phone-gprs-trace.sh [MAX_S]
#   scripts/with-phone.sh scripts/phone-sh.py 'tail -5 /tmp/gprs-trace.log'
#
# No calls or SMS are made; mocord is restarted twice (start and end).
set -euo pipefail
cd "$(dirname "$0")/.."
args=()
for f in trace_ids.bin trace_files.txt trace_mods.txt; do args+=(src/re/data/trace/$f /tmp/$f); done
args+=(os/linux/modem/gprs-trace.sh /tmp/gprs-trace.sh)
[ "${NOPHONED:-0}" = 1 ] || args+=(os/linux/modem/phoned /sdcard/.weaveros/mocord/phoned)
python3 scripts/phone-push.py "${args[@]}"
python3 scripts/phone-sh.py "sync; setsid sh /tmp/gprs-trace.sh ${1:-2700} </dev/null >/dev/null 2>&1 & sleep 1; cat /tmp/gprs-trace.log"
