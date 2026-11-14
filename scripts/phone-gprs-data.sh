#!/usr/bin/env bash
# Mobile data on Linux through stock's GPRS stack: mocord must have been started
# with the data bridge (scripts/phone-mocord-serve.sh start tun:2, kernel with
# CONFIG_TUN = image 1bad9998+), registered on GSM. Attaches (phone-gprs-attach.sh),
# defines and activates PDP context 2, configures mdm0 and pings.
#   APN=internet.vodafone.net scripts/phone-gprs-data.sh
# cid 2: stock's ATC parameter check rejects cid 1 (its IPV4V6 default) and cid 11
# (IMS) with "AT command type mismatch" (sub_88B4112C, docs/18).
set -uo pipefail
cd "$(dirname "$0")/.."
APN=${APN:-internet.vodafone.net}
CID=2
at() { python3 scripts/phone-at.py "$@" 2>/dev/null | grep -v '^$\|CSQ\|CESQ'; }
sh() { python3 scripts/phone-sh.py "$1" 2>/dev/null | tail -n +2; }

at "AT+CGDCONT=$CID,\"IP\",\"$APN\""
if ! at 'AT+CGATT?' | grep -q 'CGATT: 1'; then
    scripts/phone-gprs-attach.sh | tail -1 || { echo "attach failed"; exit 1; }
fi
at "AT+CGACT=1,$CID"
for _ in $(seq 1 10); do
    sleep 3
    ip=$(at "AT+CGPADDR=$CID" | grep -o '[0-9]*\.[0-9]*\.[0-9]*\.[0-9]*' | head -1)
    [ -n "$ip" ] && [ "$ip" != 0.0.0.0 ] && break
done
[ -n "${ip:-}" ] && [ "$ip" != 0.0.0.0 ] || { echo "no address"; at 'AT+CEER'; exit 2; }
dns=$(at "AT+CGCONTRDP=$CID" | grep -o '[0-9]*\.[0-9]*\.[0-9]*\.[0-9]*' | sed -n '3,4p' | tr '\n' ' ')
echo "address $ip dns ${dns:-?}"
sh "ip link set mdm0 up mtu 1400 && ip addr add $ip/32 dev mdm0 && ip route replace default dev mdm0 && { for d in ${dns:-8.8.8.8}; do echo nameserver \$d; done > /etc/resolv.conf; }; ip addr show mdm0; ping -c 3 -W 5 8.8.8.8"
