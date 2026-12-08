#!/usr/bin/env bash
# Start stock MOCOR's modem stack in mocord on the phone and leave it running,
# with AT commands on TCP port 4750 (scripts/phone-at.py). docs/modem.md, docs/modem.md.
#
#   scripts/phone-mocord-serve.sh start [extra mocord commands]   (returns after start-up)
#   scripts/phone-mocord-serve.sh log                              (tail of /tmp/mocord.log)
#   scripts/phone-mocord-serve.sh stop
#
# start: the SIM is powered on 1 s into the run, GSM-only mode is selected at
# 3 s and the stack is powered on at 6 s (SIM_AT / MODE_AT / PS_AT in ms;
# PS_AT=0 leaves the stack off, SIM_AT=0 skips the direct SIM start; MODE=none
# keeps the firmware's own mode).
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
    sim=""; [ "${SIM_AT:-1000}" = 0 ] || sim="later:${SIM_AT:-1000}:0x80F19004:0:0"
    # GSM only until the LTE DSP answers (docs/modem.md, docs/lte.md); MODE= overrides, MODE=none skips
    mode=""; [ "${MODE:-10,254}" = none ] || mode="at:${MODE_AT:-3000}:AT+SPTESTMODEM=${MODE:-10,254}"
    ps=""; [ "${PS_AT:-6000}" = 0 ] || ps="later:${PS_AT:-6000}:0x8150B3EE:0"
    # what stock's mailbox HAL init 0x812BA320 and the "DoIdleOnPage" timer creation
# 0x8121566C do in the full boot function 0x80F4E31C, which mocord does not run
# (docs/modem.md): without them the GSM DSP's responses are never read. Slots are
# 0x826652F4+16*i+16: i=0 GSM (core 2), i=1 unused, i=2 LTE (core 3)
MBOXHAL="set:0x82665304:0x11D00 set:0x82665308:0x11D04 set:0x8266530C:0 set:0x82665310:0 set:0x82665324:0x11D08 set:0x82665328:0x11D0C set:0x8266532C:0 set:0x82665330:0 set:0x81C437EC:0x812D9D55 later:500:0x8121566C"
PARK=${PARK-park:T_P_APP park:T_KPDSVR park:T_CM park:T_DIAG park:T_AUDIO}
    # AUDIO=1: stock's audio init (0x80F4E66A in the full boot calls user 0x88B738C5:
    # AUDIO_HAL_Init + AUDIO_Init tables) before thread creation, and T_AUDIO runs
    # (research/calls/report.md); needed for call audio. 0x80EA3602 = PROD_InitProdParam:
    # fills the audio mode registry 0x81C37450 from NV (else layer 1 asserts
    # audio_param_transfered when the voice path opens; research/calls/param.md)
    audio=""
    if [ "${AUDIO:-0}" = 1 ]; then audio="call:0x80EA3602 call:0x88B738C5"; PARK=${PARK/park:T_AUDIO/}; fi
    sh "grep -q zram0 /proc/swaps || { swapon /dev/zram0; swapon /sdcard/.weaveros/swap; } 2>/dev/null; chmod +x /tmp/mocord; umount /sdcard/.weaveros/mocord/hooks.txt 2>/dev/null; mount --bind /tmp/hooks.txt /sdcard/.weaveros/mocord/hooks.txt; echo 10 > /sys/devices/platform/40600000.pmic/watchdog; MOCORD_LOCK=${MOCORD_LOCK:-1} MOCORD_PREFAULT=${MOCORD_PREFAULT:-0} MOCORD_TRACE=$tr MOCORD_TRACE_DIR=/tmp MOCORD_TRACE_RATE=${MOCORD_TRACE_RATE:-40} setsid /tmp/mocord -d /sdcard/.weaveros/mocord timeout:20 native:alloc native:sci_alloc native:free call:0x810105A4 txinit call:0x8151A9AA call:0x80EA2FCA $audio call:0x80F473F8 call:0x80feddd8 set:0x81c3d43c:2 call:0x815252C2 irqfwd call:0x80F33EF2 $MBOXHAL $PARK $sim $mode $ps $* serve:4750 txrun:0 > /tmp/mocord.log 2>&1 </dev/null &" >/dev/null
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
