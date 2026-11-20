#!/usr/bin/env bash
# Convert an audiobook file to the phone's format and folder layout (docs/ui-and-apps.md).
#
#   scripts/convert-audiobook.sh INPUT TITLE [AUTHOR] [DURATION_S]
#   OUT=dir      where the book folder goes (default ./audiobooks-out)
#
# Makes OUT/TITLE/book.mp3 (mono, 22.05 kHz, CBR 40 kbit/s, no Xing header,
# so seeking is exact) and OUT/TITLE/info.txt. Copy the folder to
# /sdcard/Audiobooks/ on the phone. With DURATION_S (seconds) it prints
# percent lines while it works. If INPUT.state exists (from
# fetch-audiobook.sh) it waits for "done" first. Needs ffmpeg.
set -u
[ $# -ge 2 ] || { sed -n 2,11p "$0"; exit 2; }
in=$1; title=$2; author=${3:-}; dur=${4:-0}
if [ -e "$in.state" ] || [ ! -e "$in" ]; then
  until [ -f "$in.state" ]; do sleep 5; done
  grep -q done "$in.state" || { echo "download failed" >&2; exit 1; }
fi
d=${OUT:-./audiobooks-out}/$title
mkdir -p "$d"
printf 'title=%s\nauthor=%s\n' "$title" "$author" > "$d/info.txt"
ffmpeg -hide_banner -nostdin -y -i "$in" -vn -ac 1 -ar 22050 -c:a libmp3lame -b:a 40k -write_xing 0 \
  -progress pipe:1 -nostats -f mp3 "$d/book.mp3.tmp" 2> "$d/convert.err" |
  awk -v d="$dur" -F= '/^out_time_us=/ { if (d > 0 && $2+0 > 0) printf "%.1f%%\n", $2/1e4/d; fflush() }'
if [ "${PIPESTATUS[0]}" = 0 ]; then
  mv "$d/book.mp3.tmp" "$d/book.mp3"; rm -f "$d/convert.err"; echo "done: $d"
else
  echo "ffmpeg failed, see $d/convert.err" >&2; exit 1
fi
