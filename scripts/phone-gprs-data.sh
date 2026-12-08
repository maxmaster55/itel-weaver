#!/usr/bin/env bash
# Mobile data on Linux through stock's GPRS stack. mocord must have been started
# with the data bridge on context 1 (scripts/phone-mocord-serve.sh start tun:1;
# kernel with CONFIG_TUN = image 1bad9998+) and be registered on GSM.
#   APN=internet.vodafone.net scripts/phone-gprs-data.sh
# Steps: attach (scripts/phone-gprs-attach.sh), then stock's own helper
# 0x815E01F8(sim, apn, 0): defines context 1 as "IP" with the APN and activates
# it (MN_GPRS_PDP_ACTIVATE_REQ, 8313). Not AT+CGACT: the ATC turns
# AT+CGACT=1,<cid> into a DEACTIVATE request, and it rejects cid 1 and 11 in
# CGDCONT/CGPADDR ("AT command type mismatch"). The AT side never learns the
# address either; stock's tcpip interface record at 0x81E70BEC holds
# address, DNS1, DNS2 once the network accepts (2026-11-14: 100.118.x.x,
# DNS 62.240.110.198/197).
set -uo pipefail
cd "$(dirname "$0")/.."
APN=${APN:-internet.vodafone.net}
NETIF=0x81E70BEC
at() { python3 scripts/phone-at.py "$@" 2>/dev/null | grep -v '^$\|CSQ\|CESQ'; }
get() { python3 scripts/phone-at.py "!get:$1" 2>/dev/null | grep -o '= [0-9a-fx]*' | cut -c3-; }
ip4() { local v=$(( $1 )); echo "$(( v & 255 )).$(( v >> 8 & 255 )).$(( v >> 16 & 255 )).$(( v >> 24 & 255 ))"; }
sh() { python3 scripts/phone-sh.py "$1" 2>/dev/null | tail -n +2; }

if ! at 'AT+CGATT?' | grep -q 'CGATT: 1'; then
    scripts/phone-gprs-attach.sh | tail -1 || { echo "attach failed"; exit 1; }
fi
a=$(get $NETIF)
if [ -z "$a" ] || [ "$(( a ))" = 0 ]; then
    m=$(python3 scripts/phone-at.py '!call:0x81518B46:64:0:1:609' 2>/dev/null | grep -o 'returned 0x[0-9a-f]*' | cut -d' ' -f2)
    [ -n "$m" ] || { echo "no buffer"; exit 2; }
    sets=$(python3 - "$m" "$APN" <<'P'
import struct, sys
m = int(sys.argv[1], 16); b = sys.argv[2].encode() + b'\0'; b += b'\0' * (-len(b) % 4)
print(' '.join('!set:0x%x:0x%x' % (m + i, struct.unpack('<I', b[i:i + 4])[0]) for i in range(0, len(b), 4)))
P
)
    python3 scripts/phone-at.py $sets >/dev/null 2>&1
    at "!call:0x815E01F8:0:$m:0" | grep '^!'
    for _ in $(seq 1 15); do
        sleep 2
        a=$(get $NETIF); [ -n "$a" ] && [ "$(( a ))" != 0 ] && break
    done
fi
[ -n "$a" ] && [ "$(( a ))" != 0 ] || { echo "no address"; at 'AT+CGACT?' 'AT+CEER' | grep 'CGACT:1\|CEER'; exit 3; }
d1=$(get $(printf 0x%x $((NETIF + 4)))); d2=$(get $(printf 0x%x $((NETIF + 8))))
addr=$(ip4 "$a"); dns1=$(ip4 "${d1:-0}"); dns2=$(ip4 "${d2:-0}")
echo "address $addr dns $dns1 $dns2"
sh "ip link set mdm0 up mtu 1400 && ip addr add $addr/32 dev mdm0 2>/dev/null; ip route replace default dev mdm0 && printf 'nameserver $dns1\nnameserver $dns2\n' > /etc/resolv.conf; ip addr show mdm0 | grep inet; ping -c 4 -W 8 8.8.8.8"
