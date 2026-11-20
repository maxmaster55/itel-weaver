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
# canned answers: GET (the !get line), CGATT, CGREG, CGACT; empty = no answer
at() {
    case $1 in
    '!get:'*) [ -n "$GET" ] && printf '%s\n' "$GET" ;;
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
[ $fails = 0 ] && echo "all passed" || { echo "$fails failed"; exit 1; }
