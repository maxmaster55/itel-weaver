#!/bin/sh
# WeaverOS remote link: a small reverse SSH tunnel (dropbear's dbclient, ~0.6 MB,
# about 1 MB of RAM) from the phone to a relay host the owner controls, so the PC
# reaches the phone over mobile data without the USB cable. Tailscale was tried
# first and needs ~12 MB, which pushes mocord into swap and makes the GSM DSP
# assert, so this replaces it.
#
#   sh /sdcard/.weaveros/remote/remote-link.sh start|stop|status
#
# Files in /sdcard/.weaveros/remote/:
#   dbclient, dropbearkey   static armv7 musl builds (nix: dropbear-static)
#   id_dropbear             the phone's key (made on first start; its public half
#                           is printed by `status` for the relay's authorized_keys)
#   link.conf               RELAY=user@host  [PORT=22]  [FWD="..."]
#   known_hosts             the relay's host key (pinned on first connect)
#
# On the relay the phone's key should be restricted, for example:
#   restrict,port-forwarding,permitlisten="127.0.0.1:2323",permitlisten="127.0.0.1:4760",permitopen="127.0.0.1:8790",command="/bin/false" ssh-ed25519 AAAA... weaveros-phone
# By default devlink (token-protected, port 4760) is reverse-forwarded to the
# relay and yt-relay (port 8790 on the relay) is locally forwarded to the phone
# at 127.0.0.1:8790 (zero idle traffic when unused). Telnet stays on usb0.
D=/sdcard/.weaveros/remote
LOG=/tmp/remote-link.log
OFF=/tmp/remote-link.off
PIDF=/tmp/remote-link.pid
FWD="-R 127.0.0.1:4760:127.0.0.1:4760 -L 127.0.0.1:8790:127.0.0.1:8790"
PORT=22
[ -f "$D/link.conf" ] && . "$D/link.conf"

running() { [ -f "$PIDF" ] && kill -0 "$(cat "$PIDF")" 2>/dev/null; }

case "$1" in
start)
    [ -n "$RELAY" ] || { echo "no RELAY in $D/link.conf"; exit 1; }
    { running || { [ -f "$PIDF.loop" ] && kill -0 "$(cat "$PIDF.loop")" 2>/dev/null; }; } &&
        { echo "remote link already running"; exit 0; }
    rm -f "$OFF"
    [ -f "$D/id_dropbear" ] || "$D/dropbearkey" -t ed25519 -f "$D/id_dropbear" >/dev/null 2>&1
    export HOME=/root
    mkdir -p /root/.ssh
    [ -f "$D/known_hosts" ] && cp "$D/known_hosts" /root/.ssh/known_hosts
    (
        delay=10
        host=${RELAY#*@}
        while [ ! -f "$OFF" ]; do
            # At boot mobile data comes up ~60 s after this starts: until then
            # the route goes to the USB link (PC), where a connect hangs ~2 min.
            # Wait (up to 5 min) for a route to the relay that is not usb0.
            n=0
            while [ $n -lt 60 ] && [ ! -f "$OFF" ] && ip route get "$host" 2>/dev/null | grep -q "dev usb0"; do
                sleep 5; n=$((n + 1))
            done
            # -N no command, -y accept and pin the host key on first use,
            # -K keepalive 15 s (keeps carrier CGNAT flows alive past 30-45 s
            # idle timeouts), -I idle timeout 60 s so a dead path reconnects fast.
            "$D/dbclient" -N -y -K 15 -I 60 -i "$D/id_dropbear" -p "$PORT" \
                $FWD "$RELAY" >>"$LOG" 2>&1 </dev/null &
            echo $! >"$PIDF"
            t0=$(cut -d. -f1 /proc/uptime)
            wait $!
            [ -f /root/.ssh/known_hosts ] && cp /root/.ssh/known_hosts "$D/known_hosts"
            tail -c 16384 "$LOG" >"$LOG.1" 2>/dev/null && mv "$LOG.1" "$LOG"
            # back off while it keeps failing (no data, relay down): 10 s .. 5 min
            if [ $(( $(cut -d. -f1 /proc/uptime) - t0 )) -gt 300 ]; then delay=10
            elif [ $delay -lt 300 ]; then delay=$((delay * 2)); fi
            sleep $delay
        done
    ) </dev/null >/dev/null 2>&1 &
    echo $! >"$PIDF.loop"
    echo "remote link started"
    ;;
stop)
    touch "$OFF"
    # the retry loop first (else a later start, which clears $OFF, revives it)
    [ -f "$PIDF.loop" ] && kill "$(cat "$PIDF.loop")" 2>/dev/null
    running && kill "$(cat "$PIDF")"
    rm -f "$PIDF" "$PIDF.loop"
    echo "remote link stopped"
    ;;
status)
    running && echo "running (pid $(cat "$PIDF")) -> $RELAY" || echo "not running"
    [ -f "$D/id_dropbear" ] && "$D/dropbearkey" -y -f "$D/id_dropbear" 2>/dev/null | grep '^ssh-'
    tail -3 "$LOG" 2>/dev/null
    ;;
*)
    echo "usage: $0 start|stop|status"
    exit 1
    ;;
esac
