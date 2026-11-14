#!/usr/bin/env bash
# wapp-push.sh FILE.wasm [--store]: send an app to the phone over devlink
# (wtui, TCP 4760) and open it (--store: only store it on the card).
#   DEVLINK_URL    default http://192.168.7.2:4760 (USB link); the tailnet IP works too
#   DEVLINK_TOKEN  the phone's token (Settings > About, <data>/devlink.token),
#                  or DEVLINK_TOKEN_FILE = a file holding it
set -euo pipefail
f=${1:?usage: wapp-push.sh FILE.wasm [--store]}
url=${DEVLINK_URL:-http://192.168.7.2:4760}
tok=${DEVLINK_TOKEN:-}
if [ -z "$tok" ] && [ -n "${DEVLINK_TOKEN_FILE:-}" ]; then tok=$(tr -d ' \n' <"$DEVLINK_TOKEN_FILE"); fi
[ -n "$tok" ] || { echo "set DEVLINK_TOKEN (or DEVLINK_TOKEN_FILE)"; exit 1; }
name=$(basename "$f" .wasm)
what=run
[ "${2:-}" = --store ] && what=apps
curl -sS --fail-with-body -X PUT -H "X-Token: $tok" --data-binary "@$f" "$url/$what/$name.wasm"
