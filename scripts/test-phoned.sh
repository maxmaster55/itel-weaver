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
ok_ans; CGACT='+CGACT: 1,0'; data_check; check "data_check: context down" "context 1 not active" "$lostwhy"

# gmm_diag: GMM ctx 0x1000 (state 5 at +2144), NAS ctx via 0x81c49e5c -> 0x2000 -> 0x3000
# (flag byte = top byte of +4288), config 0x4000 (byte +17358 = bits 16..23 of +17356)
MEM='0x81c49e40=0x1000 0x1860=0x5 0x81c49e5c=0x2000 0x2000=0x3000 0x40c0=0x1000000 0x81c25d60=0x4000 0x83cc=0x10000'
check "gmm_diag: flag set" "gmm state 5, PS-off flag 1 (config 1)" "$(gmm_diag)"
MEM='0x81c49e40=0x1000 0x1860=0'
check "gmm_diag: NAS context unreadable" "gmm state 0, PS-off flag - (config -)" "$(gmm_diag)"
MEM=''

# first_data: attach/data_up/sim_files_ready/sleep stubbed; ATT lists the attach results in order
LOG=$(mktemp); trap 'rm -f "$LOG"' EXIT
sleep() { :; }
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

# a bad modem.conf value falls back to the default (sourced again: the check runs at load time)
r=$(ATTACH_TRIES=3x ATTACH_SIMWAIT=abc PHONED_LIB=1 sh -c '. "$1"; echo "$ATTACH_TRIES $ATTACH_SIMWAIT"' _ "$(dirname "$0")/../os/linux/modem/phoned")
check "ATTACH_* bad values -> defaults" "1 0" "$r"

[ $fails = 0 ] && echo "all passed" || { echo "$fails failed"; exit 1; }
