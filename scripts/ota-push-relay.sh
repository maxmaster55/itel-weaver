#!/usr/bin/env bash
# Publish an OTA bundle to the relay and make sure the stager runs there.
#
#   scripts/ota-push-relay.sh BUNDLE_DIR     (a directory from scripts/ota-publish.py)
#
# Copies the stager scripts and the bundle to ~/ota on the relay (RELAY_HOST,
# default dubai-vm), then starts scripts/ota-relay-sup.sh there if it is not
# running. The phone's token must be in ~/ota/devlink.token on the relay; this
# script never handles it.
set -euo pipefail
H=${RELAY_HOST:-dubai-vm}
B=${1:?usage: ota-push-relay.sh BUNDLE_DIR}
here=$(cd "$(dirname "$0")" && pwd)
id=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["id"])' "$B/bundle.json")
ssh -o BatchMode=yes "$H" "mkdir -p ~/ota/bin ~/ota/bundles/.incoming-$id"
scp -q "$here/ota-relay.py" "$here/otalib.py" "$here/ota-relay-sup.sh" "$H:ota/bin/"
# bundle.json last and the directory renamed at the end: the stager never
# sees a bundle that is still arriving
scp -qr "$B"/. "$H:ota/bundles/.incoming-$id/"
ssh -o BatchMode=yes "$H" "chmod +x ~/ota/bin/ota-relay-sup.sh && rm -rf ~/ota/bundles/$id && mv ~/ota/bundles/.incoming-$id ~/ota/bundles/$id && (nohup ~/ota/bin/ota-relay-sup.sh >/dev/null 2>&1 &) ; sleep 1; ls ~/ota/bundles; test -s ~/ota/devlink.token && echo 'token: present' || echo 'token: MISSING (put the phone token in ~/ota/devlink.token, mode 600)'"
