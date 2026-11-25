#!/bin/sh
# Keeps scripts/ota-relay.py running on the relay host (dubai-vm). It stages
# the newest bundle in ~/ota/bundles on the phone whenever the phone's tunnel
# is up; the phone then installs it (prompt, or by itself at night).
#
# Install on the relay (the PC does this with scripts/ota-push-relay.sh):
#   ~/ota/bin/{ota-relay.py,otalib.py,ota-relay-sup.sh}, ~/ota/bundles/<id>/
#   ~/ota/devlink.token   the phone's devlink token (Settings > Developer on
#                         the phone, or <data>/devlink.token), mode 600
#   nohup ~/ota/bin/ota-relay-sup.sh >/dev/null 2>&1 &
# One copy only (lock file); the log is ~/ota/relay.log, cut at 1 MB.
D=${OTA_HOME:-$HOME/ota}
LOG=$D/relay.log
exec 9>"$D/sup.lock"
flock -n 9 || { echo "ota-relay-sup already runs"; exit 0; }
while true; do
    if [ -s "$D/devlink.token" ]; then
        python3 -u "$D/bin/ota-relay.py" --bundle-root "$D/bundles" \
            --token-file "$D/devlink.token" >>"$LOG" 2>&1
        echo "$(date '+%F %T') ota-relay.py exited $?" >>"$LOG"
    else
        echo "$(date '+%F %T') waiting for $D/devlink.token" >>"$LOG"
    fi
    [ "$(wc -c <"$LOG")" -gt 1048576 ] && tail -c 262144 "$LOG" >"$LOG.1" && mv "$LOG.1" "$LOG"
    sleep 60
done
