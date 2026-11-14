#!/usr/bin/env bash
# phone-notify.sh "message" : the phone calls its owner (number in
# /sdcard/.weaveros/owner.number) and shows the message on the call screen;
# it hangs up 15 s after the answer or after 45 s of ringing.
# Uses wtui's devlink (os/linux/tui/src/devlink.rs). PHONE=host[:port] to
# reach it another way (e.g. the tailnet name); default the USB link.
set -euo pipefail
cd "$(dirname "$0")/.."
PHONE=${PHONE:-192.168.7.2:4760}
msg=${1:-A task is done.}
tok=${DEVLINK_TOKEN:-$(scripts/with-phone.sh python3 scripts/phone-sh.py --timeout 20 'cat /sdcard/.weaveros/devlink.token; echo' 2>/dev/null | grep -E '^[0-9a-f]{16}$' | tail -1)}
[ -n "$tok" ] || { echo "phone-notify: no devlink token" >&2; exit 1; }
curl -sS -m 20 -H "X-Token: $tok" --data-binary "$msg" "http://$PHONE/notify"
