#!/usr/bin/env bash
# Download an audiobook file in resumable 10 MB ranges.
#
#   scripts/fetch-audiobook.sh URL OUT_FILE TOTAL_BYTES
#
# Run the same command again to resume (it continues from the size of
# OUT_FILE). Writes OUT_FILE.state: "done" or "failed". The server must
# support Range requests. Then run scripts/convert-audiobook.sh (docs/ui-and-apps.md).
set -u
[ $# -eq 3 ] || { sed -n 2,8p "$0"; exit 2; }
url=$1; out=$2; total=$3; step=$((10*1024*1024))
touch "$out"; rm -f "$out.state"
while :; do
  have=$(stat -c %s "$out")
  [ "$have" -ge "$total" ] && { echo done > "$out.state"; exit 0; }
  end=$((have+step-1)); [ $end -ge $total ] && end=$((total-1))
  rm -f "$out.part"
  for _ in 1 2 3 4 5; do
    curl -sS --fail -r "$have-$end" "$url" -o "$out.part" && [ -s "$out.part" ] && break
    sleep 3
  done
  [ -s "$out.part" ] || { echo failed > "$out.state"; exit 1; }
  cat "$out.part" >> "$out"; rm -f "$out.part"
done
