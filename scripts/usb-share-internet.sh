#!/usr/bin/env bash
# Share this PC's internet with the phone over the USB cable (docs/linux.md,
# "Internet over the USB cable"). The phone runs the Linux image and shows
# up as a USB network card (CDC ECM, USB ID 0525:a4aa).
#
#   scripts/usb-share-internet.sh             show what would be done (changes nothing)
#   sudo scripts/usb-share-internet.sh up     do it
#   sudo scripts/usb-share-internet.sh down   undo it
#   scripts/usb-share-internet.sh status      what is set right now
#
# `up` does four things, `down` reverses them:
#   1. gives the phone's interface 192.168.7.1/24 and brings it up
#   2. turns on IPv4 forwarding (the old value is saved and put back)
#   3. adds NAT from the phone's network to the PC's default interface, and
#      lets the two forward to each other
#   4. sends DNS questions the phone asks 192.168.7.1 to the PC's resolver
# Every firewall rule carries the comment "weaveros-usb", so `down` removes
# exactly these rules and nothing else. Nothing is kept across a reboot.
#
# Overrides: PHONE_IF (phone's interface), WAN_IF (PC's internet interface),
# DNS_TO (resolver for step 4, "none" to skip), PC_IP, PHONE_NET.
# Test hooks: USB_SHARE_SYS (sysfs root), USB_SHARE_DRY=1 (print, never run).
set -euo pipefail

PC_IP=${PC_IP:-192.168.7.1}
PHONE_NET=${PHONE_NET:-192.168.7.0/24}
USB_ID_VENDOR=0525
USB_ID_PRODUCT=a4aa
TAG=weaveros-usb
SYS=${USB_SHARE_SYS:-/sys}
STATE=${USB_SHARE_STATE:-/run/weaveros-usb-share}
DRY=${USB_SHARE_DRY:-0}

say() { printf '%s\n' "$*"; }
die() { say "usb-share-internet: $*" >&2; exit 1; }

# Print a command; run it too unless this is a dry run.
run() {
    say "  $*"
    [ "$DRY" = 1 ] || "$@"
}

# The network interface that belongs to USB device 0525:a4aa. Each
# interface's `device` link points into the USB device's folder, which holds
# idVendor and idProduct one or two levels up.
find_phone_if() {
    local n d up
    for n in "$SYS"/class/net/*; do
        [ -e "$n/device" ] || continue
        d=$(readlink -f "$n/device") || continue
        for up in "$d" "$d/.." "$d/../.."; do
            [ -r "$up/idVendor" ] && [ -r "$up/idProduct" ] || continue
            if [ "$(cat "$up/idVendor")" = "$USB_ID_VENDOR" ] &&
                [ "$(cat "$up/idProduct")" = "$USB_ID_PRODUCT" ]; then
                basename "$n"
                return 0
            fi
        done
    done
    return 1
}

# The interface of the PC's default route (first one when there are several).
find_wan_if() {
    ip -4 route show default 2>/dev/null |
        awk '{ for (i = 1; i < NF; i++) if ($i == "dev") { print $(i + 1); exit } }'
}

# The first resolver the PC really uses that the phone can be sent to: not
# a loopback stub (127.x), which only answers the PC itself.
find_dns() {
    local f a
    for f in /run/systemd/resolve/resolv.conf /etc/resolv.conf; do
        [ -r "$f" ] || continue
        while read -r key a _; do
            [ "$key" = nameserver ] || continue
            case "$a" in 127.* | *:* | "") continue ;; esac
            say "$a"
            return 0
        done <"$f"
    done
    return 1
}

need_root() {
    [ "$DRY" = 1 ] && return 0
    [ "$(id -u)" = 0 ] || die "'$1' changes the network and needs root: sudo $0 $1"
}

# The rules, one per line, without the leading "iptables -A/-D".
rules() {
    local phone=$1 wan=$2 dns=$3
    say "nat POSTROUTING -s $PHONE_NET -o $wan -m comment --comment $TAG -j MASQUERADE"
    say "filter FORWARD -i $phone -o $wan -m comment --comment $TAG -j ACCEPT"
    say "filter FORWARD -i $wan -o $phone -m conntrack --ctstate RELATED,ESTABLISHED -m comment --comment $TAG -j ACCEPT"
    if [ "$dns" != none ]; then
        say "nat PREROUTING -i $phone -d $PC_IP -p udp --dport 53 -m comment --comment $TAG -j DNAT --to-destination $dns:53"
        say "nat PREROUTING -i $phone -d $PC_IP -p tcp --dport 53 -m comment --comment $TAG -j DNAT --to-destination $dns:53"
    fi
}

# $1 = -I (add at the top, ahead of a distribution firewall's own rules; the
# check first makes a second `up` harmless) or -D (remove).
apply_rules() {
    local op=$1 table chain rest
    shift
    while read -r table chain rest; do
        [ -n "$table" ] || continue
        # shellcheck disable=SC2086  # $rest is a list of words on purpose
        if [ "$op" = -I ]; then
            if [ "$DRY" != 1 ] && iptables -w -t "$table" -C "$chain" $rest 2>/dev/null; then
                say "  (already there: $table $chain $rest)"
                continue
            fi
            run iptables -w -t "$table" -I "$chain" $rest
        else
            if [ "$DRY" != 1 ] && ! iptables -w -t "$table" -C "$chain" $rest 2>/dev/null; then
                continue
            fi
            run iptables -w -t "$table" -D "$chain" $rest
        fi
    done < <(rules "$@")
}

cmd_up() {
    local phone wan dns fwd
    phone=${PHONE_IF:-$(find_phone_if || true)}
    [ -n "$phone" ] || die "no USB network card $USB_ID_VENDOR:$USB_ID_PRODUCT found.
  Is the phone running the Linux image, with the cable in? Check: lsusb -d $USB_ID_VENDOR:$USB_ID_PRODUCT"
    wan=${WAN_IF:-$(find_wan_if || true)}
    [ -n "$wan" ] || die "this PC has no default route, so there is no internet to share"
    [ "$wan" != "$phone" ] || die "the default route already goes through the phone ($phone); set WAN_IF"
    dns=${DNS_TO:-$(find_dns || true)}
    [ -n "$dns" ] || dns=1.1.1.1
    fwd=$(cat /proc/sys/net/ipv4/ip_forward 2>/dev/null || echo 0)

    say "phone interface: $phone   internet interface: $wan   DNS for the phone: $dns"
    if [ "$DRY" = 1 ]; then
        say "Dry run: nothing is changed. To do it: sudo $0 up"
    fi
    say "1. address"
    run ip addr replace "$PC_IP/24" dev "$phone"
    run ip link set "$phone" up
    say "2. forwarding (now $fwd)"
    if [ "$DRY" != 1 ] && [ ! -e "$STATE" ]; then
        # remembered once, so a second `up` does not save "1" as the old value
        printf 'PHONE=%s\nWAN=%s\nDNS=%s\nFWD=%s\n' "$phone" "$wan" "$dns" "$fwd" >"$STATE"
    fi
    run sysctl -q -w net.ipv4.ip_forward=1
    say "3. NAT and forwarding rules, 4. DNS"
    apply_rules -I "$phone" "$wan" "$dns"
    say "Done. On the phone: net status   (undo here with: sudo $0 down)"
}

cmd_down() {
    local phone wan dns fwd
    phone=${PHONE_IF:-}
    wan=${WAN_IF:-}
    dns=${DNS_TO:-}
    fwd=
    if [ -r "$STATE" ]; then
        while IFS='=' read -r k v; do
            case "$k" in
            PHONE) phone=${phone:-$v} ;;
            WAN) wan=${wan:-$v} ;;
            DNS) dns=${dns:-$v} ;;
            FWD) fwd=$v ;;
            esac
        done <"$STATE"
    fi
    phone=${phone:-$(find_phone_if || true)}
    wan=${wan:-$(find_wan_if || true)}
    dns=${dns:-$(find_dns || true)}
    [ -n "$dns" ] || dns=1.1.1.1
    if [ -z "$phone" ] || [ -z "$wan" ]; then
        die "cannot tell which interfaces 'up' used (no $STATE and the phone is unplugged).
  Give them: sudo PHONE_IF=... WAN_IF=... $0 down    or list the rules: $0 status"
    fi
    if [ "$DRY" = 1 ]; then
        say "Dry run: nothing is changed. To do it: sudo $0 down"
    fi
    say "rules"
    apply_rules -D "$phone" "$wan" "$dns"
    say "forwarding"
    if [ -n "$fwd" ]; then
        run sysctl -q -w "net.ipv4.ip_forward=$fwd"
    else
        say "  (old value not known: left as it is)"
    fi
    say "address"
    if [ "$DRY" = 1 ] || [ -e "$SYS/class/net/$phone" ]; then
        run ip addr del "$PC_IP/24" dev "$phone" || true
    else
        say "  ($phone is gone: nothing to remove)"
    fi
    [ "$DRY" = 1 ] || rm -f "$STATE"
    say "Done."
}

cmd_status() {
    local phone
    phone=${PHONE_IF:-$(find_phone_if || true)}
    say "phone interface: ${phone:-not found (USB $USB_ID_VENDOR:$USB_ID_PRODUCT)}"
    [ -z "$phone" ] || ip -4 -brief addr show dev "$phone" 2>/dev/null || true
    say "internet interface: $(find_wan_if || true)"
    say "ip_forward: $(cat /proc/sys/net/ipv4/ip_forward 2>/dev/null)"
    say "rules tagged $TAG (needs root to read):"
    for t in nat filter; do
        iptables -w -t "$t" -S 2>/dev/null | grep -- "$TAG" || true
    done
}

case "${1:-plan}" in
plan)
    DRY=1
    cmd_up
    ;;
up)
    need_root up
    cmd_up
    ;;
down)
    need_root down
    cmd_down
    ;;
status) cmd_status ;;
*)
    sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
    ;;
esac
