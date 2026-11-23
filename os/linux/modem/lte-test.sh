#!/bin/sh
# lte-test.sh SECONDS [EXTRA_MOCORD_ARGS...] (docs/lte.md section 0, 2026-11-15)
# One LTE-mode run of the stock stack: phoned's mocord arguments without
# AT+SPTESTMODEM=10,254, clean LTE DSP image ($D/ltedsp49.bin = first 0x49E000
# bytes of ltedsp.bin) and chip id before start-up, SIM + power-on, then the LTE
# ADX state every 2 s. phoned must be stopped by the caller (scripts/phone-lte-test.sh).
D=/sdcard/.weaveros; M=$D/mocord; L=/tmp/lte-full.log
secs=$1; shift
at() { atc -q -t "${T:-10}" "$@" 2>/dev/null; }
val() { v=$(at "!get:$1" | sed -n 's/^! \[0x[0-9a-f]*\] = \([0-9a-fx]*\)[[:space:]]*$/\1/p'); echo $(( ${v:-0} )); }
hex() { printf '0x%x' "$1"; }
ip4() { v=$1; echo "$(( v & 255 )).$(( v >> 8 & 255 )).$(( v >> 16 & 255 )).$(( v >> 24 & 255 ))"; }
# Default to the docs/lte.md t1 runtime environment when invoked directly
export MOCORD_LTELOCK=${MOCORD_LTELOCK:-1}
export MOCORD_SIMCOAL=${MOCORD_SIMCOAL:-1000}
export MOCORD_SECPOLL=${MOCORD_SECPOLL:-1}
export MOCORD_LTEPOLL=${MOCORD_LTEPOLL:-1}
export MOCORD_PREFAULT=${MOCORD_PREFAULT:-1}
LTE_MODE=${LTE_MODE:-21,254}
# LTE_DATA=1: bridge context 1 to mdm0 (mocord tun:1); once stock's tcpip record of context 1
# (0x81E70BEC) has an address, mdm0 gets it and 1.1.1.1 is pinged through it (host route only)
tun=""; [ -n "$LTE_DATA" ] && tun="tun:1"; dup=0
killall mocord 2>/dev/null; sleep 1
printf 'open\nstop\nload %s\nclose\n' $D/gsmdsp-3m.bin | gsmdspd -i >/dev/null 2>&1
echo 10 > /sys/devices/platform/40600000.pmic/watchdog 2>/dev/null
mbox="set:0x82665304:0x11D00 set:0x82665308:0x11D04 set:0x8266530C:0 set:0x82665310:0 set:0x82665324:0x11D08 set:0x82665328:0x11D0C set:0x8266532C:0 set:0x82665330:0 set:0x81C437EC:0x812D9D55 later:500:0x8121566C"
MOCORD_LOCK=${MOCORD_LOCK:-core} MOCORD_TRACE=${MOCORD_TRACE:-none} MOCORD_TRACE_DIR=${MOCORD_TRACE_DIR:-/tmp} setsid ${MOCORD:-$M/mocord} -d $M timeout:20 \
  native:alloc native:sci_alloc native:free call:0x810105A4 txinit call:0x8151A9AA call:0x80EA2FCA \
  call:0x80F473F8 call:0x80feddd8 set:0x81c3d43c:2 call:0x815252C2 irqfwd call:0x80F33EF2 $mbox \
  park:T_P_APP park:T_KPDSVR park:T_CM park:T_DIAG park:T_AUDIO \
  call:0x812DAF50:0 call:0x812DAF44:1 load:$D/ltedsp49.bin:0x80468000 call:0x80EAB256 \
  "$@" $tun serve:4750 txrun:0 > $L 2>&1 < /dev/null &
for i in $(seq 1 40); do sleep 1; grep -q 'AT commands on TCP' $L && break; pidof mocord >/dev/null || break; done
echo "mocord up after ${i}s"
sleep 2
p=0
for _ in 1 2 3 4 5; do p=$(val 0x81C49948); [ "$p" != 0 ] && break; sleep 1; done
[ "$p" != 0 ] && at "!set:$(hex $((p + 0x74))):1" '!call:0x80F19004:0:0' >/dev/null
sleep 5
# LTE_MODE=21,254: network mode (+SPTESTMODEM, docs/modem.md/55) after the SIM power-on, before the stack power-on.
# T=25 so a concurrent wtui AT+CPIN? poll (14 s before SIM ready) never starves AT+SPTESTMODEM.
[ -n "$LTE_MODE" ] && echo "mode: $(T=25 at "AT+SPTESTMODEM=$LTE_MODE" 'AT+SPTESTMODEM?' | tr '\n' ' ')"
# MOCORD_UPAGES: pages that come in from here on are the hot set (mocord !upmark)
[ -n "$MOCORD_UPAGES" ] && at '!upmark' >/dev/null
# MOCORD_LTELOCK=1: lock the user image (on fault) and the stock thread stacks now, so no
# SD-card read (evicted code, swap file) stops the stack once the LTE DSP runs (docs/lte.md)
[ -n "$MOCORD_LTELOCK" ] && echo "ltelock: $(at '!ltelock' | tr -d '\r')"
at '!call:0x8150B3EE:0' >/dev/null
t=0
while [ $t -lt $secs ] && pidof mocord >/dev/null; do
  sleep 2; t=$((t+2))
  # LTE_QUIET=N: the full poll (several atc runs: fork, exec, TCP) only every N s
  [ -n "$LTE_QUIET" ] && [ $((t % LTE_QUIET)) -ne 0 ] && continue
  pid=$(pidof mocord); [ -n "$pid" ] && echo "cpu $(cut -d" " -f14,15 /proc/$pid/stat) majflt $(cut -d" " -f12 /proc/$pid/stat) $(grep -E 'MemAvail|SwapFree' /proc/meminfo | tr -s ' ' | tr '\n' ' ')"
  echo "t=$t loading=$(hex $(val 0x81c8e494)) ver=$(hex $(val 0x81c8e496)) e478=$(hex $(val 0xe478)) e47c=$(hex $(val 0xe47c)) e14=$(hex $(val 0x80467e14)) $(at 'AT+CEREG?' 'AT+CREG?' | tr '\n' ' ')"
  [ -n "$MOCORD_SECPOLL" ] && echo "  $(at '!sec' | tr -d '\r')"
  if [ -n "$LTE_DATA" ]; then
    a=$(val 0x81E70BEC)
    if [ "$a" != 0 ] && [ $dup = 0 ]; then
      ip link set mdm0 up mtu 1400; ip addr flush dev mdm0 2>/dev/null
      ip addr add "$(ip4 "$a")/32" dev mdm0; ip route replace 1.1.1.1/32 dev mdm0; dup=1
      echo "data: mdm0 $(ip4 "$a")"
    fi
    [ $dup = 1 ] && echo "ping: $(ping -c3 -W5 -I mdm0 1.1.1.1 2>&1 | tail -2 | tr '\n' ' ')"
  fi
done
at 'AT+COPS?' 'AT+CEREG?' 'AT+CSQ' 'AT+CESQ' 'AT+CPIN?' 'AT+CIMI' '!upages' '!rtprof' 2>/dev/null
pidof mocord >/dev/null || echo "mocord died"
cat /sys/devices/platform/*/lines 2>/dev/null | grep claimed
grep -i "LTE_ADX\|dsp assert\|Dsp branch\|assert\|^!!" $L | head -40
