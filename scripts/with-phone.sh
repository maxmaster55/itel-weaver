#!/usr/bin/env bash
# One user of the phone at a time. Several agents share the phone (192.168.7.2):
# every command that talks to it runs through this wrapper, which holds a lock
# file for the duration. Keep a whole test (prepare, run, read back) inside
# one invocation so another agent cannot change the phone's state in between.
#
#   scripts/with-phone.sh scripts/phone-mocord-run.sh 6000 later:1000:0x8150B3EE:0
#   scripts/with-phone.sh bash -c 'scripts/phone-sh.py "free"; scripts/phone-dsp.py state'
#
# Waits up to 30 minutes for the lock. PHONE_LOCK overrides the lock file.
set -euo pipefail
lock=${PHONE_LOCK:-/tmp/itel-phone.lock}
exec flock -w 1800 "$lock" "$@"
