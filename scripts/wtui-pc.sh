#!/usr/bin/env bash
# Run wtui on the PC (fake devices) and screenshot a list of screens (docs/ui-and-apps.md).
#
#   scripts/wtui-pc.sh BIN OUTDIR [STEPS_FILE]
#   DATA_SEED=dir     optional files copied into the fake phone's data dir
#
# BIN is a host build of wtui (cd os/linux/tui && cargo build --release; the
# binary is target/release/wtui; card apps such as Calculator run the
# wtui-apps built beside it, or $WTUI_APPS_BIN). STEPS_FILE lines are "NAME KEYS": KEYS are
# wtui's test letters (0-9 * # o=OK u d l r [=left soft ]=right soft g=green
# e=red; "-" = none); lines starting with # are comments. Default: ./steps.txt.
# Each step sends its keys, waits for motion to settle and saves
# OUTDIR/NAME.png (2x, via scripts/wtui-shot.py).
set -u
[ $# -ge 2 ] || { sed -n 2,13p "$0"; exit 2; }
bin=$1; out=$2; steps=${3:-steps.txt}
here=$(cd "$(dirname "$0")" && pwd)
run=$(mktemp -d "${TMPDIR:-/tmp}/wtui-pc.XXXX")
mkdir -p "$out" "$run/data"
[ -n "${DATA_SEED:-}" ] && [ -d "$DATA_SEED" ] && cp -r "$DATA_SEED/." "$run/data/"
fifo=$run/keys
mkfifo "$fifo"
WTUI_DEBUG=1 "$bin" --fbout "$run/fb.raw" --keys "$fifo" --fake --host --data "$run/data" 2> "$run/err.log" &
pid=$!
exec 3> "$fifo"
sleep 1.5
while read -r name keys; do
  [ -z "$name" ] && continue
  case "$name" in \#*) continue ;; esac
  if [ "$keys" != "-" ]; then
    for ((i = 0; i < ${#keys}; i++)); do
      printf '%s' "${keys:i:1}" >&3
      sleep 0.4
    done
  fi
  sleep 1.0
  python3 "$here/wtui-shot.py" "$run/fb.raw" "$out/$name.png" 2
done < "$steps"
exec 3>&-
kill $pid 2> /dev/null
wait $pid 2> /dev/null
grep -m5 frames "$run/err.log"
rm -rf "$run"
