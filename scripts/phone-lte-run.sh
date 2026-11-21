#!/usr/bin/env bash
# The prepared LTE phone runs of docs/lte.md (the 2026-11-18 plan, with the
# per-job secbounce build of 2026-11-20), one command each:
#
#   scripts/with-phone.sh scripts/phone-lte-run.sh install   copy the test mocord to the card (own directory)
#   scripts/with-phone.sh scripts/phone-lte-run.sh t1        the LTE lock alone, 90 s, measuring only
#   scripts/with-phone.sh scripts/phone-lte-run.sh t2        t1 + ADX flow control + LTE data, 120 s
#   scripts/with-phone.sh scripts/phone-lte-run.sh check     after a run: is phoned back on GSM with data?
#   scripts/with-phone.sh scripts/phone-lte-run.sh clean     remove the test mocord from the card
#
# Run t1/t2 only when the owner has said yes, the phone is not in use, and the LTE
# DSP is fresh (no LTE run since the last real power-off; docs/lte.md). Each run
# goes through scripts/phone-lte-test.sh: it refuses during a call, stops phoned,
# runs, then starts phoned again. The test binary lives in $DIR and is never
# copied over /bin or the card's /sdcard/.weaveros/mocord. It must be named
# `mocord` because lte-test.sh uses `pidof mocord`.
# LTE_BIN overrides the binary (default: the lte8 build, sha256 c1068262...).
set -euo pipefail
cd "$(dirname "$0")/.."
BIN=${LTE_BIN:-/mnt/data/agent-scratch/lte8/bin/mocord}
DIR=/sdcard/.weaveros/lte/t8
sh_() { python3 scripts/phone-sh.py --timeout "${2:-30}" "$1" | tail -n +2; }

# the env of the 2026-11-18 t1 recipe, with MOCORD pointing at $DIR
T1_ENV="MOCORD_LTELOCK=1 MOCORD_SIMCOAL=1000 MOCORD_UPAGES=/sdcard/.weaveros/lte/upages.bin LTE_QUIET=30 \
LTE_MODE=21,254 MOCORD=$DIR/mocord MOCORD_SECPOLL=1 MOCORD_LTEPOLL=1 MOCORD_PREFAULT=1 MOCORD_RTPROF=1"
ARGS="prio:LGRANT+Task:11 secbounce adxwait"

installed_ok() {	# the binary on the card is $BIN
    want=$(sha256sum "$BIN" | cut -c1-64)
    have=$(sh_ "sha256sum $DIR/mocord 2>/dev/null" | cut -c1-64)
    [ "$want" = "$have" ]
}

run() {	# NAME SECONDS ENV
    installed_ok || { echo "$DIR/mocord is missing or not $BIN: run 'install' first"; exit 1; }
    echo "before: $(sh_ 'grep MemAvail /proc/meminfo; tail -n +2 /proc/swaps | wc -l' | tr '\n' ' ')(swaps)"
    LTE_ENV="$3" scripts/phone-lte-test.sh "$1" "$2" $ARGS || true
    log=/mnt/data/agent-scratch/lte/$1-mocord.log
    echo "--- $1: the lines docs/lte.md says to look for ($log)"
    grep -E 'secbounce on|ctx [0-9]+ module [0-9]+ done|unmatched|empty FIFO|ltelock:|long run T_P_ATC|CEREG|dsp assert|full [0-9]|dropped|data: mdm0|ping|^!!' \
        "$log" | head -40 || echo "(none of them)"
    check
}

check() {
    sh_ "atc -q -t 5 'AT+CREG?'; ip -4 addr show mdm0 | grep inet; echo mocord: \$(readlink /proc/\$(pidof mocord)/exe)"
    echo "expected: +CREG ...,1 (or ,5), an inet line on mdm0, and mocord from /sdcard/.weaveros/mocord, not $DIR"
}

case ${1:-} in
install)
    python3 scripts/phone-push.py "$BIN" "$DIR/mocord.new"
    sh_ "chmod 755 $DIR/mocord.new && sync && mv -f $DIR/mocord.new $DIR/mocord && sync && ls -l $DIR/mocord"
    installed_ok && echo "installed $(sha256sum "$BIN" | cut -c1-16) as $DIR/mocord" ;;
t1) run t1 90 "$T1_ENV" ;;
t2) run t2 120 "$T1_ENV MOCORD_ADXDROP=2 LTE_DATA=1" ;;
check) check ;;
clean) sh_ "rm -rf $DIR && sync && echo removed $DIR" ;;
*) sed -n 2,17p "$0"; exit 2 ;;
esac
