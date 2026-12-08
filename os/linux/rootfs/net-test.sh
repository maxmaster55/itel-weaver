#!/bin/sh
# PC check of os/linux/rootfs/net with stand-in ifconfig, route, ping and
# wget (the real ones need the phone). Run: sh os/linux/rootfs/net-test.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
mkdir -p "$t/bin" "$t/sys/class/net/usb0"
for c in ifconfig route; do
    printf '#!/bin/sh\necho "%s $*" >>"%s/calls"\n' "$c" "$t" >"$t/bin/$c"
done
# ping answers only the addresses listed in $t/alive
printf '#!/bin/sh\nfor a; do last=$a; done\ngrep -qx "$last" "%s/alive"\n' "$t" >"$t/bin/ping"
printf '#!/bin/sh\necho "  HTTP/1.1 200 OK" >&2\necho "  Date: Fri, 13 Nov 2026 10:20:30 GMT" >&2\n' >"$t/bin/wget"
# date: record what would be set, never touch the PC's clock
printf '#!/bin/sh\necho "date $*" >>"%s/calls"\necho 2026-11-13 10:20:30\n' "$t" >"$t/bin/date"
chmod +x "$t"/bin/*
cat >"$t/net.conf" <<EOF
USB_IP=192.168.7.2
GATEWAY=192.168.7.1
DNS="192.168.7.1 9.9.9.9"
PROBE=1.1.1.1
EOF
: >"$t/alive"
run() { PATH="$t/bin:$PATH" NET_SYS="$t/sys" NET_CONF="$t/net.conf" NET_RESOLV="$t/resolv.conf" sh "$here/net" "$@"; }
fail() { echo "FAIL: $*"; exit 1; }
expect() { [ "$1" = "$2" ] || fail "got '$1', want '$2'"; }

run up >/dev/null
grep -qx "ifconfig usb0 192.168.7.2 netmask 255.255.255.0 up" "$t/calls" || fail "address"
grep -qx "route add default gw 192.168.7.1 usb0" "$t/calls" || fail "default route"
expect "$(cat "$t/resolv.conf")" "nameserver 192.168.7.1
nameserver 9.9.9.9
options timeout:2 attempts:2"

echo 0 >"$t/sys/class/net/usb0/carrier"
expect "$(run probe || true)" "offline: the cable is not in a PC"
echo 1 >"$t/sys/class/net/usb0/carrier"
expect "$(run probe || true)" "offline: the PC does not answer"
echo 192.168.7.1 >"$t/alive"
expect "$(run probe || true)" "offline: the PC is not sharing its internet"
echo 1.1.1.1 >>"$t/alive"
expect "$(run probe)" "online"
run probe >/dev/null || fail "probe exit status when online"

run time >/dev/null
grep -qx "date -u -D %d %b %Y %H:%M:%S -s 13 Nov 2026 10:20:30" "$t/calls" || fail "clock: $(grep date "$t/calls")"

rm -r "$t/sys/class/net/usb0"
expect "$(run probe || true)" "offline: no USB network"
echo "net: all checks passed"
