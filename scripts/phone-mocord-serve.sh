#!/usr/bin/env bash
# Start stock MOCOR's modem stack in mocord on the phone and leave it running,
# with AT commands on TCP port 4750 (scripts/phone-at.py). docs/48, docs/50.
#
#   scripts/phone-mocord-serve.sh start [extra mocord commands]   (returns after start-up)
#   scripts/phone-mocord-serve.sh log                              (tail of /tmp/mocord.log)
#   scripts/phone-mocord-serve.sh stop
#
# start: the SIM is powered on 1 s into the run and the stack 5 s into it
# (override with SIM_AT / PS_AT in ms; PS_AT=0 leaves the stack off).
# The freeze watchdog is armed. While it runs, nothing else may use the DSP,
# the mailbox or /dev/mocirq: keep the phone lock (scripts/with-phone.sh)
# for the whole session when agents share the phone.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); root=$here/..
M=${MOCORD_OUT:-/mnt/data/agent-scratch/mocord}
sh() { python3 "$here/phone-sh.py" "$@"; }
case ${1:-} in
start)
    shift
    fw=$(mktemp); trap 'rm -f "$fw"' EXIT
    head -c 3145728 "$root/dump/backup-20261106-093440/gsmdsp.bin" > "$fw"
    sh "killall mocord 2>/dev/null; sleep 1; true" >/dev/null
    python3 "$here/phone-push.py" "$M/bin/mocord" /tmp/mocord "$M/hooks.txt" /tmp/hooks.txt >/dev/null
    python3 "$here/phone-dsp.py" --fw "$fw" open stop "loadtcp 4730" close >/dev/null 2>&1 || true
    tr=${MOCORD_TRACE:-none}
    [ "$tr" = none ] || python3 "$here/phone-push.py" "$M/trace_ids.bin" /tmp/trace_ids.bin \
        "$M/trace_files.txt" /tmp/trace_files.txt "$M/trace_mods.txt" /tmp/trace_mods.txt >/dev/null
    sim="later:${SIM_AT:-1000}:0x80F19004:0:0"
    ps=""; [ "${PS_AT:-5000}" = 0 ] || ps="later:${PS_AT:-5000}:0x8150B3EE:0"
    PARK=${PARK-park:T_P_APP park:T_KPDSVR park:T_CM park:T_DIAG park:T_AUDIO}
    sh "chmod +x /tmp/mocord; umount /sdcard/.weaveros/mocord/hooks.txt 2>/dev/null; mount --bind /tmp/hooks.txt /sdcard/.weaveros/mocord/hooks.txt; echo 10 > /sys/devices/platform/40600000.pmic/watchdog; MOCORD_TRACE=$tr MOCORD_TRACE_DIR=/tmp MOCORD_TRACE_RATE=${MOCORD_TRACE_RATE:-40} setsid /tmp/mocord -d /sdcard/.weaveros/mocord timeout:20 native:alloc native:sci_alloc native:free call:0x810105A4 txinit call:0x8151A9AA call:0x80EA2FCA call:0x80F473F8 call:0x80feddd8 set:0x81c3d43c:2 call:0x815252C2 irqfwd call:0x80F33EF2 $PARK $sim $ps $* serve:4750 txrun:0 > /tmp/mocord.log 2>&1 </dev/null &" >/dev/null
    for _ in $(seq 1 40); do
        sleep 1
        if sh "grep -c 'AT commands on TCP' /tmp/mocord.log" 2>/dev/null | grep -q '^1'; then
            echo "mocord is serving AT commands on 192.168.7.2:4750"; exit 0
        fi
    done
    echo "mocord did not reach the serving state; last log lines:" >&2
    sh "tail -5 /tmp/mocord.log" >&2; exit 1 ;;
log)  sh "tail -${2:-40} /tmp/mocord.log" ;;
stop) sh "killall mocord 2>/dev/null; sleep 1; ps | grep -c '[m]ocord'" ;;
*)    sed -n 2,12p "$0"; exit 2 ;;
esac
