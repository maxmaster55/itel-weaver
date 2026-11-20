#!/bin/sh
# On the phone: one traced mocord run to catch what stock's GPRS side does
# when data is lost at a cell change (docs/handoff.md, 2026-11-20). Started
# by scripts/phone-gprs-trace.sh, which first copies the trace tables
# (src/re/data/trace) to /tmp.
#
#   gprs-trace.sh [MAX_S]      runs in the background, log /tmp/gprs-trace.log
#
# Restarts phoned with MOCORD_TRACE=48,56,76,80,92 and no data restarts, then every 10 s writes the
# cell (+CREG), +CGREG, +CGATT and the GMM/RR words read in the diagnosis.
# Stops tracing (phoned restarted without it) and saves the logs to the card
# at the first of: 3 min after the first "data lost" in phoned's log, MAX_S
# (default 2700 s), mocord.log over 8 MB, or MemAvailable under 6 MB. /tmp is
# RAM and the trace fills it in about an hour; stock module 92 unlimited
# takes the whole CPU, so the rate limit stays at its default.
MAX_S=${1:-2700}
LOG=/tmp/gprs-trace.log
START=/tmp/gprs-trace.start	# its time: the run's start
PIDF=/tmp/gprs-trace.pid
OUT=/sdcard/.weaveros/log
GMM=0x81C49E40	# pointer to GMM's context
RR=0x81C3A988	# pointer to RR's context
# PLMN's cell handler 0x81251022 clears the cell's PS flag (msg+28) on a GSM
# cell when bit 0 of byte [[0x81C49E5C]]+4291 is set (0x815564F6): suspect 2
PSOFF=0x81C49E5C
# ...that byte is a copy (0x81556358, 32 bytes) of the config byte [0x81C25D60]+17358 (NAS feature flags,
# probably NV), so the source is logged too: if both are 0x1 the flag is configuration, not runtime state
CFG=0x81C25D60
PHONED="sh /sdcard/.weaveros/mocord/phoned"	# the card copy, as init starts it

at() { atc -q -t 10 "$@" 2>/dev/null; }
word() {	# same parser as phoned: a zero comes back as "0"
    v=$(at "!get:$1" | sed -n 's/^! \[0x[0-9a-f]*\] = \([0-9a-fx]*\)[[:space:]]*$/\1/p')
    [ -n "$v" ] && printf '0x%x' "$v"
}
off() { [ -n "$2" ] && [ "$2" != 0x0 ] && word "$(printf '0x%x' $(($2 + $1)))"; }
log() { echo "$(date +%T) up $(cut -d' ' -f1 /proc/uptime) $*" >> "$LOG"; }
# no mocord restart while stock holds a call (or when that is unknown): wait up to 10 min
no_call() {
    c=$(at '!calls' | sed -n 's/^! calls: \([0-9]*\).*/\1/p'); [ "$c" = 0 ] || return 1
    l=$(at 'AT+CLCC') || return 1; ! echo "$l" | grep -q '^+CLCC'
}
wait_no_call() { for _ in $(seq 1 60); do no_call && return 0; sleep 10; done; log "a call for 10 min, restarting anyway"; }
memavail() { sed -n 's/^MemAvailable: *\([0-9]*\).*/\1/p' /proc/meminfo; }

stop_trace() {
    trap - EXIT INT TERM HUP
    log "stop: $1"
    stamp=$(date +%Y%m%d-%H%M%S)
    mkdir -p "$OUT"
    cp /tmp/mocord.log "$OUT/mocord-gprs-trace-$stamp.log" 2>/dev/null
    [ /tmp/mocord.last.log -nt "$START" ] && cp /tmp/mocord.last.log "$OUT/mocord-gprs-trace-$stamp.prev.log"
    tail -n +$((n0 + 1)) /tmp/phoned.log > "$OUT/phoned-gprs-trace-$stamp.log" 2>/dev/null
    cp "$LOG" "$OUT/gprs-trace-$stamp.log"
    sync
    wait_no_call
    $PHONED stop; sleep 2; MOCORD_TRACE=none $PHONED start
    rm -f "$PIDF"
    log "phoned restarted without tracing; logs in $OUT/*-$stamp.log"
    cp "$LOG" "$OUT/gprs-trace-$stamp.log"; sync
    exit 0
}

[ -f "$PIDF" ] && kill -0 "$(cat "$PIDF")" 2>/dev/null && { echo "gprs-trace already running"; exit 1; }
for f in trace_ids.bin trace_files.txt trace_mods.txt; do
    [ -s /tmp/$f ] || { echo "missing /tmp/$f, not starting" >> "$LOG"; exit 1; }
done
echo $$ > "$PIDF"; touch "$START"; : > "$LOG"
log "start (max $MAX_S s)"
# killed or failing: never leave phoned traced with data restarts held
trap 'stop_trace "watcher ended early"' EXIT
trap 'exit 1' INT TERM HUP
n0=$(wc -l < /tmp/phoned.log 2>/dev/null || echo 0)	# phoned's log lines before this run
wait_no_call
$PHONED stop; sleep 2
# RST_MAX=0: no modem restart for data during the trace, so the state after
# the loss stays to be read (calls and the hung-mocord restart still work)
RST_MAX=0 MOCORD_TRACE=48,56,76,80,92 $PHONED start
t0=$(cut -d. -f1 /proc/uptime); lost_at=0; last=""
while :; do
    sleep 10
    now=$(cut -d. -f1 /proc/uptime)
    creg=$(at 'AT+CREG?' | grep '^+CREG' | tr -d '\r')
    cgreg=$(at 'AT+CGREG?' | grep '^+CGREG' | tr -d '\r')
    cgatt=$(at 'AT+CGATT?' | grep '^+CGATT' | tr -d '\r')
    g=$(word $GMM); r=$(word $RR)
    p=$(word $PSOFF); [ -n "$p" ] && p=$(off 0 "$p")
    pb=$(off 4288 "$p"); [ -n "$pb" ] && pb=$(printf '0x%x' $(( pb >> 24 & 255 )))
    cb=$(off 17356 "$(word $CFG)"); [ -n "$cb" ] && cb=$(printf '0x%x' $(( cb >> 16 & 255 )))
    st="$creg | $cgreg | $cgatt | gmm 2144=$(off 2144 $g) 2148=$(off 2148 $g) 2164=$(off 2164 $g) 2224=$(off 2224 $g) | rr 42280=$(off 42280 $r) 42308=$(off 42308 $r) | psoff byte $pb cfg $cb"
    # every change, and a heartbeat each minute
    if [ "$st" != "$last" ] || [ $(( (now - t0) % 60 )) -lt 10 ]; then log "$st"; last=$st; fi
    l=$(tail -n +$((n0 + 1)) /tmp/phoned.log 2>/dev/null | grep 'data lost' | head -1)
    if [ $lost_at = 0 ] && [ -n "$l" ]; then lost_at=$now; log "phoned: $l"; fi
    [ $lost_at != 0 ] && [ $((now - lost_at)) -ge 180 ] && stop_trace "3 min after the data loss"
    [ $((now - t0)) -ge "$MAX_S" ] && stop_trace "time limit $MAX_S s"
    sz=$(wc -c < /tmp/mocord.log 2>/dev/null || echo 0)
    [ "$sz" -gt 8388608 ] && stop_trace "mocord.log $sz bytes"
    m=$(memavail); [ -n "$m" ] && [ "$m" -lt 6144 ] && stop_trace "MemAvailable $m kB"
done
