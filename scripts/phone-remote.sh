#!/usr/bin/env bash
# Reach the phone without the USB cable: the phone keeps a reverse SSH tunnel to
# the relay (os/linux/modem/remote-link.sh, relay in /sdcard/.weaveros/remote/link.conf),
# which exposes its devlink (token-protected) on the relay's 127.0.0.1:4760.
# This forwards it to the PC's 127.0.0.1:14760.
#
#   scripts/phone-remote.sh            # foreground forward (Ctrl-C to stop)
#   scripts/phone-remote.sh check      # one request, prints the devlink banner
#
# Then: DEVLINK_URL=http://127.0.0.1:14760 for os/tools/devlink-mcp/devlink_mcp.py.
# RELAY_HOST overrides the ssh host (default dubai-vm, from ~/.ssh/config).
set -euo pipefail
H=${RELAY_HOST:-dubai-vm}
L=${LOCAL_PORT:-14760}
if [ "${1:-}" = check ]; then
    ssh -o BatchMode=yes "$H" 'curl -s -m 30 http://127.0.0.1:4760/' && echo
    exit
fi
echo "devlink at http://127.0.0.1:$L (via $H)"
exec ssh -o BatchMode=yes -o ExitOnForwardFailure=yes -o ServerAliveInterval=30 -N \
    -L "127.0.0.1:$L:127.0.0.1:4760" "$H"
