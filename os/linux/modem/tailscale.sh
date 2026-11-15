#!/bin/sh
# WeaverOS remote link: Tailscale on the phone, so the owner's PC reaches it
# over mobile data (or any network) without the USB cable.
#
#   sh /sdcard/.weaveros/tailscale/tailscale.sh start|stop|status|up
#
# Lives on the card next to the official static arm build (tailscale,
# tailscaled, 1.104.5). Userspace networking (no TUN device needed); state in
# state/ on the card so the node keeps its identity across boots. Login once
# with `up` (prints a link the owner opens). Remote shell: Tailscale SSH
# (tailnet identity, no password), `tailscale ssh root@weaveros-phone`.
# Memory: Go runtime capped (GOMEMLIMIT) so it can't push wtui into swap.
D=/sdcard/.weaveros/tailscale
SOCK=/tmp/tailscaled.sock
LOG=/tmp/tailscaled.log
export GOMEMLIMIT=${TS_GOMEMLIMIT:-14MiB} GOGC=${TS_GOGC:-40} GOMAXPROCS=1
export HOME=/root TS_NO_LOGS_NO_SUPPORT=true

running() { [ -f /tmp/tailscaled.pid ] && kill -0 "$(cat /tmp/tailscaled.pid)" 2>/dev/null; }

case "$1" in
start)
    running && { echo "tailscaled already running"; exit 0; }
    mkdir -p "$D/state"
    # The phone has no IPv6 and Go's resolver here returns the control
    # server's IPv6 address only: pin IPv4 addresses (hosts.v4 on the card,
    # refreshable from the PC) so login and the control connection work.
    [ -f "$D/hosts.v4" ] && ! grep -q tailscale /etc/hosts && cat "$D/hosts.v4" >>/etc/hosts
    # keep it alive: restart after a crash, at most every 30 s
    (
        while [ ! -f /tmp/tailscale.off ]; do
            "$D/tailscaled" --tun=userspace-networking \
                --statedir="$D/state" --socket="$SOCK" --port=41641 \
                --no-logs-no-support >>"$LOG" 2>&1 &
            echo $! >/tmp/tailscaled.pid
            wait $!
            tail -c 65536 "$LOG" >"$LOG.1" 2>/dev/null && mv "$LOG.1" "$LOG"
            sleep 30
        done
    ) </dev/null >/dev/null 2>&1 &
    echo "tailscaled started"
    ;;
stop)
    touch /tmp/tailscale.off
    running && kill "$(cat /tmp/tailscaled.pid)"
    rm -f /tmp/tailscaled.pid
    echo "tailscaled stopped"
    ;;
up)
    rm -f /tmp/tailscale.off
    "$D/tailscale" --socket="$SOCK" up --ssh --hostname="${TS_HOSTNAME:-weaveros-phone}" \
        --accept-dns=false --timeout=120s
    ;;
status)
    "$D/tailscale" --socket="$SOCK" status 2>&1 | head -20
    ;;
*)
    echo "usage: $0 start|stop|up|status"
    exit 1
    ;;
esac
