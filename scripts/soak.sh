#!/usr/bin/env bash
# Overnight health check of the phone: one line in a log every INTERVAL seconds.
#
#   scripts/soak.sh [END_HHMM]        default 0545; runs until that time of day
#   SOAK_LOG=/path/soak.log           default /tmp/soak.log
#   SOAK_INTERVAL=600                 seconds between checks
#
# Each line: "HH:MM ok=0|1 W=<wtui pid> M=<mocord pid> CREG=<n,stat> PING=<replies>
# FATERR=<count> ASSERT=<count> BAT=<percent> MEMAVAIL/SWAPFREE=<kB> TMP=<kB used>
# ZOMBIES=<count> WRSS/MRSS=<kB resident of wtui/mocord>". ok=1 needs wtui running and
# the modem registered (CREG stat 1). FATERR counts FAT errors and read-only
# remounts in dmesg (run scripts/fixcard.sh when it grows); ASSERT counts
# "assert" lines in /tmp/mocord.log (docs/gsm-dsp.md, docs/modem.md).
# Every check goes through scripts/with-phone.sh (the phone lock). It only reads.
set -u
cd "$(dirname "$0")/.."
end=${1:-0545}
log=${SOAK_LOG:-/tmp/soak.log}
interval=${SOAK_INTERVAL:-600}
# The marker is built with printf so the echoed command line does not match it.
remote='rss() { for p in $(pidof $1); do sed -n "s/^VmRSS:[^0-9]*\([0-9]*\).*/\1/p" /proc/$p/status; done | head -1; }
printf "S%s W=%s M=%s CREG=%s PING=%s FATERR=%s ASSERT=%s BAT=%s MEMAVAIL=%s SWAPFREE=%s TMP=%s ZOMBIES=%s WRSS=%s MRSS=%s\n" OAK \
 "$(pidof wtui)" "$(pidof mocord)" \
 "$(atc -t 5 AT+CREG? | sed -n "s/.*CREG: //p" | tr -d " \r")" \
 "$(ping -c 2 -W 4 1.1.1.1 | grep -c "bytes from")" \
 "$(dmesg | grep -c -i -E "FAT-fs.*error|read-only")" \
 "$(grep -c -i assert /tmp/mocord.log 2>/dev/null)" \
 "$(cat /sys/class/power_supply/battery/capacity 2>/dev/null)" \
 "$(sed -n "s/^MemAvailable:[^0-9]*\([0-9]*\).*/\1/p" /proc/meminfo)" \
 "$(sed -n "s/^SwapFree:[^0-9]*\([0-9]*\).*/\1/p" /proc/meminfo)" \
 "$(df -k /tmp | sed -n "2s/^[^ ]* *[0-9]* *\([0-9]*\).*/\1/p")" \
 "$(grep -l "^State:.Z" /proc/[0-9]*/status 2>/dev/null | wc -l)" \
 "$(rss wtui)" "$(rss mocord)"'
while [ "$(date +%H%M)" -lt "$end" ]; do
  line=$(timeout 150 scripts/with-phone.sh scripts/phone-sh.py --timeout 90 "$remote" 2>&1 |
    tr -d '\r' | grep '^SOAK ' | tail -1 | sed 's/^SOAK //')
  ok=0
  case "$line" in
    *"CREG=0,1"* | *"CREG=2,1"*) case "$line" in "W="[0-9]*) ok=1 ;; esac ;;
  esac
  echo "$(date +%H:%M) ok=$ok ${line:-no answer}" >> "$log"
  sleep "$interval"
done
echo "$(date +%H:%M) soak finished" >> "$log"
