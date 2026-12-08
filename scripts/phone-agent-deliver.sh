#!/usr/bin/env bash
# phone-agent-deliver.sh ID STATE [APP] MESSAGE
#
# For the cloud agent that answers a phone request (os/tools/phone-agent/PROMPT.md).
# Writes phone-agent/ID/status.json on the branch claude/phone-agent-ID,
# commits and pushes it; the phone's Agent screen polls that file.
#
#   STATE working  progress note:  phone-agent-deliver.sh ID working "Building a stopwatch"
#   STATE done     build os/linux/wapps/src/APP, put APP.wasm next to the status,
#                  commit the app source too:  phone-agent-deliver.sh ID done stopwatch "Stopwatch: OK start/stop, # lap"
#   STATE failed   phone-agent-deliver.sh ID failed "Could not ... because ..."
#   STATE command  the answer to a Terminal "Shell command:" request: MESSAGE is
#                  one shell command; the phone puts it on the command line (it
#                  never runs it by itself):
#                  phone-agent-deliver.sh ID command "du -a /sdcard | sort -n | tail -n 5"
#
# MESSAGE is shown on the phone (keep it under ~200 characters, plain text).
# Voice requests: phone-agent/ID/heard.json (transcript, understood_ar,
# understood_en, ...; PROMPT.md "Voice requests") is merged into every status.
# With DEVLINK_URL and DEVLINK_TOKEN set (and the phone reachable), a done app
# is also pushed straight to the phone and opened.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
id=${1:?usage: phone-agent-deliver.sh ID working|done|failed|command [APP] MESSAGE}
state=${2:?state: working, done, failed or command}
[[ $id =~ ^[A-Za-z0-9_-]{1,64}$ ]] || { echo "bad request id: $id"; exit 1; }
app=""
if [ "$state" = done ]; then
    app=${3:?done needs APP (the folder in os/linux/wapps/src)}
    msg=${4:-built $app}
else
    msg=${3:-}
fi
case $state in working | done | failed | command) ;; *) echo "state: working, done, failed or command"; exit 1 ;; esac
if [ "$state" = command ] && [ -z "$msg" ]; then echo "command needs the command"; exit 1; fi
branch=claude/phone-agent-$id
out=phone-agent/$id

cur=$(git rev-parse --abbrev-ref HEAD)
if [ "$cur" != "$branch" ]; then
    git switch "$branch" 2>/dev/null || git switch -c "$branch"
fi
git config user.email >/dev/null || git config user.email "phone-agent@users.noreply.github.com"
git config user.name >/dev/null || git config user.name "WeaverOS phone agent"

mkdir -p "$out"
file=""
if [ "$state" = done ]; then
    scripts/wapp-build.sh "$app" "$out/$app.wasm" | tail -2
    file=$out/$app.wasm
    git add -f "$file" "os/linux/wapps/src/$app/Cargo.toml" "os/linux/wapps/src/$app/src"
    [ -f "os/linux/wapps/src/$app/Cargo.lock" ] && git add "os/linux/wapps/src/$app/Cargo.lock"
fi
python3 - "$out/status.json" "$state" "$msg" "$app" "$file" <<'EOF'
import json, sys, time
p, state, msg, app, f = sys.argv[1:6]
d = {"state": state, "message": msg[:400], "time": int(time.time())}
if app: d["app"] = app
if f: d["file"] = f
try:
    h = json.load(open(p.rsplit("/", 1)[0] + "/heard.json", encoding="utf-8"))
    for k in ("transcript", "understood_ar", "understood_en", "stt_model"):
        if isinstance(h.get(k), str) and h[k].strip():
            d[k] = h[k].strip()[:1500]
except (OSError, ValueError):
    pass
open(p, "w", encoding="utf-8").write(json.dumps(d, ensure_ascii=False) + "\n")
EOF
git add "$out/status.json"
[ -f "$out/heard.json" ] && git add "$out/heard.json"
git commit -q -m "phone-agent $id: $state${app:+ $app}" -m "$msg"
for t in 2 4 8 16; do
    git push -q -u origin "$branch" && break
    echo "push failed, retrying in ${t}s"
    sleep "$t"
done
echo "pushed $branch: $state${file:+ ($file)}"

if [ "$state" = done ] && [ -n "${DEVLINK_URL:-}" ] && [ -n "${DEVLINK_TOKEN:-}" ]; then
    curl -sS -m 60 -X PUT -H "X-Token: $DEVLINK_TOKEN" --data-binary "@$file" "${DEVLINK_URL%/}/run/$app.wasm" || echo "(phone not reachable over devlink; it will fetch the app from the branch)"
fi
