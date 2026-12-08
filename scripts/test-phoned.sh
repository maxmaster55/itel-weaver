#!/bin/sh
# PC tests for phoned's stock-word parsing and data-loss classification
# (os/linux/modem/phoned): a zero !get answer is "0", not "no answer" (the
# ~266 s mocord restart, 2026-11-20); a detach is named before a missing
# address. `at` is stubbed with canned mocord answers.
#   scripts/test-phoned.sh                 (or: busybox ash scripts/test-phoned.sh)
set -u
PHONED_LIB=1 . "$(dirname "$0")/../os/linux/modem/phoned"
fails=0
check() {	# NAME WANT GOT
    if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: want '$2', got '$3'"; fails=$((fails + 1)); fi
}
# canned answers: GET (the !get line), CGATT, CGREG, CGACT; empty = no answer.
# With MEM set ("ADDR=VALUE ..." in lower-case hex), !get answers per address
# and an address not in MEM gets no answer.
MEM=''
at() {
    case $1 in
    '!get:'*)
        if [ -n "$MEM" ]; then
            a=$(printf '0x%x' $((${1#!get:})))
            for kv in $MEM; do [ "${kv%%=*}" = "$a" ] && printf '! [%s] = %s\n' "$a" "${kv#*=}"; done
        else [ -n "$GET" ] && printf '%s\n' "$GET"; fi ;;
    'AT+CGATT?') [ -n "$CGATT" ] && printf '%s\nOK\n' "$CGATT" ;;
    'AT+CGREG?') [ -n "$CGREG" ] && printf '%s\nOK\n' "$CGREG" ;;
    'AT+CEREG?') [ -n "${CEREG:-}" ] && printf '%s\nOK\n' "$CEREG" ;;
    'AT+CGACT?') [ -n "$CGACT" ] && printf '%s\nOK\n' "$CGACT" ;;
    esac
    return 0
}
quiet=0 tx=0 tx0=0
GET='! [0x81e70bec] = 0'; check "word: zero" 0 "$(word $NETIF)"
GET='! [0x81e70bec] = 0x10ace0a'; check "word: value" $((0x10ace0a)) "$(word $NETIF)"
GET=''; check "word: no answer" "" "$(word $NETIF)"
check "val: no answer reads 0" 0 "$(val $NETIF)"
GET="$(printf '! [0x81e70bec] = 0x5\r')"; check "word: trailing CR" 5 "$(word $NETIF)"

ok_ans() { GET='! [0x81e70bec] = 0x10ace0a'; CGATT='+CGATT: 1'; CGREG='+CGREG: 2,1,"A23B","00001585"'; CGACT='+CGACT: 1,1'; }
ok_ans; data_check; check "data_check: all good" "" "$lostwhy"
ok_ans; GET='! [0x81e70bec] = 0'; CGATT='+CGATT: 0'; data_check; check "data_check: detached, no address" "GPRS detached" "$lostwhy"
ok_ans; GET='! [0x81e70bec] = 0'; data_check; check "data_check: attached, no address" "no address" "$lostwhy"
ok_ans; GET=''; data_check; check "data_check: mocord silent" "?" "$lostwhy"
ok_ans; CGREG='+CGREG: 2,0'; data_check; check "data_check: not registered" "not GPRS-registered (CGREG stat 0)" "$lostwhy"
ok_ans; CGREG='+CGREG: 2,0'; CEREG='+CEREG: 2,1,"3B10","04D8B53E",7'; LTE=1; data_check; check "data_check: LTE CEREG registered" "" "$lostwhy"; LTE=0; CEREG=''
ok_ans; CGACT='+CGACT: 1,0'; data_check; check "data_check: context down" "context 1 not active" "$lostwhy"

# gmm_diag: GMM ctx 0x1000 (state 5 at +2144), NAS ctx via 0x81c49e5c -> 0x2000 -> 0x3000
# (flag byte = top byte of +4288), config 0x4000 (byte +17358 = bits 16..23 of +17356)
MEM='0x81c49e40=0x1000 0x1860=0x5 0x81c49e5c=0x2000 0x2000=0x3000 0x40c0=0x1000000 0x81c25d60=0x4000 0x83cc=0x10000'
check "gmm_diag: flag set" "gmm state 5, PS-off flag 1 (config 1)" "$(gmm_diag)"
MEM='0x81c49e40=0x1000 0x1860=0'
check "gmm_diag: NAS context unreadable" "gmm state 0, PS-off flag - (config -)" "$(gmm_diag)"
MEM=''

# first_data: attach/data_up/sim_files_ready/sleep/pidof stubbed; ATT lists the attach results in order
TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT
LOG="$TMP/phoned.log"
RESOLV="$TMP/resolv.conf"
RESOLV_MOBILE="$TMP/resolv.mobile"
SIM2STATE="$TMP/phoned.sim2"
sleep() { :; }
MOCORD_ALIVE=1
pidof() { [ "$MOCORD_ALIVE" = 1 ]; }
# save real functions before stubbing for first_data
# (re-sourced in subshells below for real-function tests)
attach() { r=${ATT%% *}; ATT=${ATT#* }; [ "$r" = 1 ]; }
data_up() { [ "$UP" = 1 ]; }
sim_files_ready() { [ "$SIMRDY" = 1 ]; }
CGREG='+CGREG: 2,1'; GET=''
ATT='0 0 1 '; UP=1; SIMRDY=1; ATTACH_TRIES=3; ATTACH_SIMWAIT=0; : > "$LOG"
first_data; check "first_data: third try works" "0 2" "$? $(grep -c 'data failed' "$LOG")"
check "first_data: failure line" "1" "$(grep -c 'try 1/3: attach failed; SIM files ready; +CGREG: 2,1; gmm state' "$LOG")"
ATT='0 0 1 '; ATTACH_TRIES=1; : > "$LOG"
first_data; check "first_data: default is one try" "1 1" "$? $(grep -c 'data failed' "$LOG")"
ATT='1 '; UP=0; : > "$LOG"
first_data; check "first_data: no address named" "1" "$(grep -c 'try 1/1: no address; ' "$LOG")"
ATT='1 '; UP=1; SIMRDY=0; ATTACH_SIMWAIT=10; : > "$LOG"
first_data; check "first_data: SIM wait logged" "0 1" "$? $(grep -c 'after 10 s more for the SIM files (still busy)' "$LOG")"
ATT='0 1 '; UP=1; SIMRDY=1; ATTACH_TRIES=3; ATTACH_SIMWAIT=0; MOCORD_ALIVE=0; : > "$LOG"
first_data; check "first_data: aborts retry when mocord dead" "1 1" "$? $(grep -c 'data failed' "$LOG")"
MOCORD_ALIVE=1

# a bad modem.conf value falls back to the default (sourced again: the check runs at load time)
r=$(ATTACH_TRIES=3x ATTACH_SIMWAIT=abc PHONED_LIB=1 sh -c '. "$1"; echo "$ATTACH_TRIES $ATTACH_SIMWAIT"' _ "$(dirname "$0")/../os/linux/modem/phoned")
check "ATTACH_* bad values -> defaults" "1 0" "$r"

# ---- stop_mocord: SIGTERM wait + SIGKILL fallback ----
EV="$TMP/ev"
: > "$EV"
ALIVE="$TMP/alive"; echo 1 > "$ALIVE"
pidof() { [ "$(cat "$ALIVE")" = 1 ]; }
killall() {
    sig=TERM; [ "${1:-}" = "-9" ] && { sig=KILL; shift; }
    echo "killall:$sig:$1" >> "$EV"
    [ "$sig" = "$DIE_ON" ] && echo 0 > "$ALIVE"
    return 0
}
DIE_ON=TERM; stop_mocord; check "stop_mocord: clean SIGTERM" "0 killall:TERM:mocord" "$? $(tr '\n' ' ' < "$EV" | sed 's/ $//')"
: > "$EV"; echo 1 > "$ALIVE"; DIE_ON=KILL
stop_mocord; check "stop_mocord: SIGKILL fallback" "0 killall:TERM:mocord killall:KILL:mocord" "$? $(tr '\n' ' ' < "$EV" | sed 's/ $//')"
: > "$EV"; echo 0 > "$ALIVE"
stop_mocord; check "stop_mocord: noop when dead" "0 " "$? $(cat "$EV")"

# ---- write_resolv & set_mdm_route (Wi-Fi protection + 0.0.0.0 skip) ----
: > "$EV"
WIFI_ON=0
ip() {
    if [ "$1 $2 $3" = "route show default" ]; then
        [ "$WIFI_ON" = 1 ] && echo "default via 192.168.1.1 dev wlan0" || echo "default dev mdm0"
        return 0
    fi
    echo "ip:$*" >> "$EV"
}
rm -f "$RESOLV" "$RESOLV_MOBILE"
WIFI_ON=0; set_mdm_route; write_resolv 10.1.2.3 0.0.0.0
check "set_mdm_route: sets default when wifi down" "ip:route replace default dev mdm0" "$(cat "$EV")"
check "write_resolv: skips 0.0.0.0" 0 "$(grep -c '0\.0\.0\.0' "$RESOLV")"
check "write_resolv: keeps valid DNS" 1 "$(grep -c '^nameserver 10\.1\.2\.3$' "$RESOLV")"
check "write_resolv: adds options" 1 "$(grep -c '^options timeout:2 attempts:2$' "$RESOLV")"

write_resolv 0.0.0.0 0.0.0.0
check "write_resolv: fallback DNS when all zero" "2" "$(grep -c '^nameserver ' "$RESOLV")"
check "write_resolv: fallback has 1.1.1.1" 1 "$(grep -c '^nameserver 1\.1\.1\.1$' "$RESOLV")"

write_resolv 8.8.8.8 8.8.8.8
check "write_resolv: deduplicates DNS" "1" "$(grep -c '^nameserver 8\.8\.8\.8$' "$RESOLV")"

# Wi-Fi up: preserve wlan0 default route and # wcnd wlan0 resolv.conf
: > "$EV"
printf '# wcnd wlan0\nnameserver 192.168.1.1\n' > "$RESOLV"
WIFI_ON=1; set_mdm_route; write_resolv 10.9.9.9 0.0.0.0
check "set_mdm_route: does not clobber wlan0" "" "$(cat "$EV")"
check "write_resolv: keeps wcnd resolv.conf" 1 "$(grep -c '^# wcnd wlan0$' "$RESOLV")"
check "write_resolv: updates resolv.mobile" 1 "$(grep -c '^nameserver 10\.9\.9\.9$' "$RESOLV_MOBILE")"

# ---- rotlog ----
RL="$TMP/rot.log"
printf '%0300d' 0 > "$RL"
rotlog "$RL" 100
check "rotlog: truncates oversized log" 0 "$(wc -c < "$RL" | tr -d ' ')"
check "rotlog: keeps .1 backup" 300 "$(wc -c < "$RL.1" | tr -d ' ')"

# ---- real sim_and_radio_on, attach, data_up, sim_files, sim2_on guards (fresh source) ----
PHONED="$(dirname "$0")/../os/linux/modem/phoned"
run_guard_tests() {
    PHONED_LIB=1 PHONED_RESOLV="$TMP/r2" PHONED_RESOLV_MOBILE="$TMP/r2m" . "$PHONED"
    LOG="$TMP/g.log"; SIM2STATE="$TMP/s2"
    : > "$EV"; : > "$LOG"
    SLEEPS="$TMP/sleeps"; echo 0 > "$SLEEPS"
    sleep() { echo $(( $(cat "$SLEEPS") + 1 )) > "$SLEEPS"; }
    ip() { echo "ip:$*" >> "$EV"; return 0; }
    pidof() { [ "$MOCORD_ALIVE" = 1 ]; }
    at() {
        for arg in "$@"; do
            echo "at:$arg" >> "$EV"
            case $arg in
                '!get:'*)
                    a=$(printf '0x%x' $((${arg#!get:})))
                    for kv in $MEM; do [ "${kv%%=*}" = "$a" ] && printf '! [%s] = %s\n' "$a" "${kv#*=}"; done ;;
                '!call:0x81518B46:'*) printf '! returned %s\n' "$ALLOC_RET" ;;
                'AT+CPIN?') printf '%s\n' "$CPIN_RET" ;;
                'AT+CGATT?') printf '%s\n' "$CGATT_RET" ;;
            esac
        done
        return 0
    }
    at2() { echo "at2:$*" >> "$EV"; printf '%s\n' "$AT2_RET"; }

    # sim_and_radio_on: p == 0 must fail without !set
    : > "$EV"; MEM='0x81c49948=0'; MOCORD_ALIVE=1
    sim_and_radio_on; rc=$?
    check "sim_and_radio_on: p=0 fails" 1 "$rc"
    check "sim_and_radio_on: p=0 no !set" 0 "$(grep -c '^at:!set:' "$EV")"

    # sim_and_radio_on: p!=0 calls 0x81505E74 and sets p+0x74
    : > "$EV"; MEM='0x81c49948=0x82001000'
    sim_and_radio_on; rc=$?
    check "sim_and_radio_on: p!=0 ok" 0 "$rc"
    check "sim_and_radio_on: calls 0x81505E74" 1 "$(grep -c '^at:!call:0x81505E74:0:1:1$' "$EV")"
    check "sim_and_radio_on: sets p+0x74" 1 "$(grep -c '^at:!set:0x82001074:1$' "$EV")"

    # sim_and_radio_on: LTE=1 with LTEFW present sends AT+SPTESTMODEM=21,254 and !ltelock
    : > "$EV"; LTE=1; LTEFW="$TMP/ltedsp49.bin"; : > "$LTEFW"
    sim_and_radio_on; rc=$?
    check "sim_and_radio_on: LTE=1 SPTESTMODEM" 1 "$(grep -c '^at:AT+SPTESTMODEM=21,254$' "$EV")"
    check "sim_and_radio_on: LTE=1 ltelock" 1 "$(grep -c '^at:!ltelock$' "$EV")"
    LTE=0; rm -f "$LTEFW"

    # attach: LTE=1 already attached (+CGATT: 1) skips GMM pokes and 0x8150A118
    : > "$EV"; LTE=1; CPIN_RET='+CPIN: READY'; CGATT_RET='+CGATT: 1'; ALLOC_RET='0x0'; MEM=''; MOCORD_ALIVE=1
    attach; rc=$?
    check "attach: LTE CGATT=1 returns 0" 0 "$rc"
    check "attach: LTE CGATT=1 no GMM pokes" 0 "$(grep -c '^at:!set:\|0x8150A118' "$EV")"
    LTE=0

    # attach: GSM (LTE=0) with CGATT=1 still runs MNC SIM-init when CPIN!=READY
    : > "$EV"; CPIN_RET='+CME ERROR: 14'; CGATT_RET='+CGATT: 1'; ALLOC_RET='0x0'; MEM=''; MOCORD_ALIVE=1
    attach; rc=$?
    check "attach: GSM CGATT=1 CPIN!=READY does not skip init" 1 "$rc"
    check "attach: GSM CGATT=1 CPIN!=READY allocates msg" 1 "$(grep -c '^at:!call:0x81518B46:96:0:1:609$' "$EV")"

    # attach: m == 0x0 must fail without !set
    : > "$EV"; CPIN_RET='ERROR'; CGATT_RET='+CGATT: 0'; ALLOC_RET='0x0'; MEM=''; MOCORD_ALIVE=1
    attach; rc=$?
    check "attach: m=0x0 fails" 1 "$rc"
    check "attach: m=0x0 no !set" 0 "$(grep -c '^at:!set:' "$EV")"

    # attach: m == 0 must fail without !set
    : > "$EV"; CPIN_RET='ERROR'; CGATT_RET='+CGATT: 0'; ALLOC_RET='0'
    attach; rc=$?
    check "attach: m=0 fails" 1 "$rc"
    check "attach: m=0 no !set" 0 "$(grep -c '^at:!set:' "$EV")"

    # screen_asleep: backlight 0 -> true, non-zero -> false, missing -> false
    BL_FILE="$TMP/bl"
    echo 0 > "$BL_FILE"; screen_asleep; check "screen_asleep: brightness 0" 0 "$?"
    echo 128 > "$BL_FILE"; screen_asleep; check "screen_asleep: brightness 128" 1 "$?"
    rm -f "$BL_FILE"; screen_asleep; check "screen_asleep: missing file" 1 "$?"

    # attach: aborts immediately when mocord dies
    : > "$EV"; echo 0 > "$SLEEPS"
    CPIN_RET='+CPIN: READY'; CGATT_RET='+CGATT: 0'; MOCORD_ALIVE=0
    MEM='0x81c3b374=0x1000 0x100c=0 0x81c49e40=0x2000 0x28b0=0 0x81c3b4c8=0x3000'
    attach; rc=$?
    check "attach: aborts when mocord dead" "1 0" "$rc $(cat "$SLEEPS")"

    # data_up: APN > 63 rejected before SCI_ALLOC
    : > "$EV"; MEM='0x81e70bec=0'; ALLOC_RET='0x82002000'; MOCORD_ALIVE=1
    APN='1234567890123456789012345678901234567890123456789012345678901234'
    data_up; rc=$?
    check "data_up: APN 64 chars rejected" 1 "$rc"
    check "data_up: APN 64 no SCI_ALLOC" 0 "$(grep -c '0x81518B46' "$EV")"

    # data_up: m == 0x0 rejected without !set
    : > "$EV"; APN='internet'; ALLOC_RET='0x0'; MEM='0x81e70bec=0'
    data_up; rc=$?
    check "data_up: m=0x0 fails" 1 "$rc"
    check "data_up: m=0x0 no !set" 0 "$(grep -c '^at:!set:' "$EV")"

    # data_up: APN == 63 chars accepted and writes only offsets 0..60 (64 bytes total)
    : > "$EV"; echo 0 > "$SLEEPS"; MOCORD_ALIVE=0
    APN='123456789012345678901234567890123456789012345678901234567890123'
    ALLOC_RET='0x82002000'; MEM='0x81e70bec=0'
    data_up; rc=$?
    check "data_up: APN 63 writes <= 16 words" 16 "$(grep -c '^at:!set:0x820020' "$EV")"
    check "data_up: APN 63 no overflow word" 0 "$(grep -c '^at:!set:0x82002040:' "$EV")"
    check "data_up: aborts poll when mocord dead" "1 0" "$rc $(cat "$SLEEPS")"

    # sim_files: aborts poll when mocord dead
    : > "$EV"; echo 0 > "$SLEEPS"; MOCORD_ALIVE=0; MEM='0x81c3b3ac=0'
    sim_files; rc=$?
    check "sim_files: aborts when mocord dead" "1 0" "$rc $(cat "$SLEEPS")"

    # sim2_on: aborts poll when mocord dead
    : > "$EV"; echo 0 > "$SLEEPS"; MOCORD_ALIVE=0; SIM2=1; MEM='0x81c4994c=0x82003000'; AT2_RET=''
    sim2_on; rc=$?
    check "sim2_on: aborts when mocord dead" "1 0" "$rc $(cat "$SLEEPS")"

    # data_check: successful downlink ping resets quiet AND quiet_at
    ping() { return 0; }
    netstat_of() { echo 100; }
    at() {
        case $1 in
        "!get:$NETIF") echo "! [0x81e70bec] = 0x1020304" ;;
        'AT+CGATT?') echo '+CGATT: 1' ;;
        'AT+CGREG?') echo '+CGREG: 2,1' ;;
        'AT+CGACT?') echo '+CGACT: 1,1' ;;
        esac
    }
    quiet=6; quiet_at=100; now=500; tx=20; tx0=10
    data_check
    check "data_check: ping ok clears lostwhy" "" "$lostwhy"
    check "data_check: ping ok resets quiet and quiet_at" "0 500" "$quiet $quiet_at"

    return "$fails"
}
run_guard_tests; fails=$?

# lte_failed: only LTE asserts count, two within 30 min switch to GSM for this boot
LTE_OFF=$(mktemp -u); LTE=1; lte_fails=0; lte_fail_at=0
lte_failed "mocord stopped: !! dsp assert 0x1c20 dspintisr.c" 100; check "lte_failed: GSM DSP assert is not an LTE failure" "1 1" "$? $LTE"
lte_failed "mocord stopped: !! assert nam.c:0x37fb" 100; check "lte_failed: first LTE assert keeps LTE" "1 1" "$? $LTE"
lte_failed "mocord stopped: !! assert LTE_ADX" 3000; check "lte_failed: a second one 30 min later starts over" "1 1" "$? $LTE"
lte_failed "mocord stopped: !! mar_pal_mimoon" 3100; check "lte_failed: two close together fall back" "0 0" "$? $LTE"
check "lte_failed: the fallback is remembered" yes "$([ -f "$LTE_OFF" ] && echo yes || echo no)"
lte_failed "mocord stopped: !! assert nam.c" 3200; check "lte_failed: nothing to do in GSM mode" 1 $?
rm -f "$LTE_OFF"; LTE=0

[ $fails = 0 ] && echo "all passed" || { echo "$fails failed"; exit 1; }
