#!/usr/bin/env bash
# phone-notify.sh "message" : the phone calls its owner (number in
# /sdcard/.weaveros/owner.number), shows the message on the call screen and
# says it twice into the call (the phone renders it with wsay, docs/calls-and-sms.md), then
# hangs up; after 45 s of ringing it gives up.
# PC_TTS=1 renders the speech on this computer instead (espeak-ng from the
# pinned nixpkgs, scripts/wav-to-8k.py) and sends it first (devlink PUT /say).
# Uses wtui's devlink (os/linux/tui/src/devlink.rs). PHONE=host[:port] to
# reach it another way (e.g. the tailnet name); default the USB link.
set -euo pipefail
cd "$(dirname "$0")/.."
PHONE=${PHONE:-192.168.7.2:4760}
msg=${1:-A task is done.}
tok=${DEVLINK_TOKEN:-$(scripts/with-phone.sh python3 scripts/phone-sh.py --timeout 20 'cat /sdcard/.weaveros/devlink.token; echo' 2>/dev/null | grep -E '^[0-9a-f]{16}$' | tail -1)}
[ -n "$tok" ] || { echo "phone-notify: no devlink token" >&2; exit 1; }
if [ "${PC_TTS:-0}" = 1 ]; then
    t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
    es=$(nix build --inputs-from . nixpkgs#espeak-ng --no-link --print-out-paths 2>/dev/null | head -1)
    "$es/bin/espeak-ng" -v en-us -s 150 -w "$t/s.wav" "$msg"
    python3 scripts/wav-to-8k.py "$t/s.wav" "$t/s.pcm" >/dev/null
    curl -sS -m 30 -X PUT -H "X-Token: $tok" --data-binary "@$t/s.pcm" "http://$PHONE/say"
fi
curl -sS -m 20 -H "X-Token: $tok" --data-binary "$msg" "http://$PHONE/notify"
