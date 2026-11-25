#!/bin/sh
# Host tests for os/linux/rootfs/otactl (the on-phone update installer and
# rollback): a fake card in a temp directory and a fake `wota` whose "NAND" is
# a file, so installs, half-written flashes, trials and rollbacks run for real.
# Run with: scripts/test-otactl.sh
set -u
OTACTL=$(cd "$(dirname "$0")/.." && pwd)/os/linux/rootfs/otactl
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
export OTACTL_CARD="$TMP/card" OTACTL_OTA="$TMP/card/ota" OTACTL_RUN="$TMP/run"
export OTACTL_ALLOW="$TMP/allow" OTACTL_WOTA="$TMP/wota" OTACTL_REBOOT="$TMP/reboot"
export NAND="$TMP/nand" WOTA_MODE="$TMP/wota-mode" EVENTS="$TMP/events"
OTA=$OTACTL_OTA

# wota write IMAGE SHA [repair]: refuses a wrong sha or allow_write=0; the
# mode file makes it stop after the erase ("half") once or always ("dead").
cat >"$TMP/wota" <<'W'
#!/bin/sh
[ "$1" = write ] || exit 2
[ "$(cat "$OTACTL_ALLOW")" = 1 ] || { echo "wota: writes not allowed"; exit 1; }
[ "$(sha256sum "$2" | cut -d' ' -f1)" = "$3" ] || { echo "wota: image sha256 wrong: refused"; exit 1; }
echo "wota:$*" >>"$EVENTS"
mode=$(cat "$WOTA_MODE" 2>/dev/null)
echo "  [1/1] block 0 (physical 0x160): erase"
case $mode in
half) echo dirty >"$NAND"; : >"$WOTA_MODE"; echo " FAILED at page 3: Input/output error"; exit 1 ;;
dead) echo dirty >"$NAND"; echo " FAILED at page 3: Input/output error"; exit 1 ;;
esac
cp "$2" "$NAND"
echo "MATCH: all 0x1180000 bytes equal"
W
printf '#!/bin/sh\necho reboot >>"$EVENTS"\n' >"$TMP/reboot"
chmod +x "$TMP/wota" "$TMP/reboot"

fails=0
check() {
    if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: want '$2', got '$3'"; fails=$((fails + 1)); fi
}
sha() { sha256sum "$1" | cut -d' ' -f1; }

# a phone running image "old" with old card programs, and update "new" staged
fresh() {
    rm -rf "$TMP/card" "$TMP/run"
    mkdir -p "$OTA" "$TMP/card/bin" "$TMP/card/mocord" "$TMP/run"
    echo 0 >"$OTACTL_ALLOW"
    : >"$EVENTS"
    : >"$WOTA_MODE"
    echo old-image >"$OTA/user-linux.bin"
    cp "$OTA/user-linux.bin" "$NAND"
    echo old-apps >"$TMP/card/bin/wtui-apps"
    echo old-phoned >"$TMP/card/mocord/phoned"
    echo old-mocord >"$TMP/card/mocord/mocord"
    echo new-image >"$OTA/pending-user-linux.bin"
    echo new-apps >"$OTA/pending-wtui-apps"
    {
        echo "id=${1:-v2}"
        echo "title=Test \$(touch $TMP/pwned) \`touch $TMP/pwned\`"
        echo "notes=a;b"
        echo "image=$OTA/pending-user-linux.bin"
        echo "sha256=$(sha "$OTA/pending-user-linux.bin")"
        echo "apps_stage=$OTA/pending-wtui-apps"
        echo "apps_sha256=$(sha "$OTA/pending-wtui-apps")"
    } >"$OTA/pending.conf"
}

# ---- 1. a clean install ----
fresh
out=$("$OTACTL" install); rc=$?
check "install exits 0" 0 $rc
check "install ends with DONE reboot" "DONE reboot" "$(echo "$out" | tail -n 1)"
check "the image is on the NAND" new-image "$(cat "$NAND")"
check "the apps were replaced" new-apps "$(cat "$TMP/card/bin/wtui-apps")"
check "phoned was left alone" old-phoned "$(cat "$TMP/card/mocord/phoned")"
check "installed copy is the new image" new-image "$(cat "$OTA/user-linux.bin")"
check "rollback copy is the old image" old-image "$(cat "$OTA/prev/user-linux-prev.bin")"
check "old apps kept for rollback" old-apps "$(cat "$OTA/prev/wtui-apps.prev")"
check "trial started" "v2" "$(sed -n 's/^id=//p' "$OTA/trial.conf")"
check "installed.conf names the update" "v2" "$(sed -n 's/^id=//p' "$OTA/installed.conf")"
check "pending.conf is gone" no "$([ -e "$OTA/pending.conf" ] && echo yes || echo no)"
check "writes are off again" 0 "$(cat "$OTACTL_ALLOW")"
check "it rebooted once" 1 "$(grep -c reboot "$EVENTS")"
check "manifest text was not executed" no "$([ -e "$TMP/pwned" ] && echo yes || echo no)"

# ---- 2. the trial: confirm ----
"$OTACTL" boot
check "boot 1 counted" 1 "$(sed -n 's/^boots=//p' "$OTA/trial.conf")"
"$OTACTL" confirm
check "confirm ends the trial" no "$([ -e "$OTA/trial.conf" ] && echo yes || echo no)"
"$OTACTL" boot; "$OTACTL" crash; "$OTACTL" crash; "$OTACTL" crash
check "no rollback without a trial" new-image "$(cat "$NAND")"

# ---- 3. the trial: never confirmed -> rollback on the 4th boot ----
fresh; "$OTACTL" install >/dev/null; : >"$EVENTS"
"$OTACTL" boot; "$OTACTL" boot; "$OTACTL" boot
check "3 boots: still the new image" new-image "$(cat "$NAND")"
"$OTACTL" boot
check "4th boot: old image back" old-image "$(cat "$NAND")"
check "4th boot: old apps back" old-apps "$(cat "$TMP/card/bin/wtui-apps")"
check "installed copy is the old image again" old-image "$(cat "$OTA/user-linux.bin")"
check "the update is marked bad" v2 "$(cat "$OTA/bad-ids")"
check "trial ended" no "$([ -e "$OTA/trial.conf" ] && echo yes || echo no)"
check "rollback left a marker for the interface" yes "$([ -e "$OTA/trial.rolledback" ] && echo yes || echo no)"
check "rollback rebooted" 1 "$(grep -c reboot "$EVENTS")"
check "writes are off again" 0 "$(cat "$OTACTL_ALLOW")"

# ---- 4. the trial: interface crash loop ----
fresh; "$OTACTL" install >/dev/null
"$OTACTL" boot; "$OTACTL" crash; "$OTACTL" crash
check "2 crashes: still the new image" new-image "$(cat "$NAND")"
"$OTACTL" crash
check "3rd crash: old image back" old-image "$(cat "$NAND")"

# ---- 5. a rolled-back update is refused when staged again ----
fresh; echo v2 >"$OTA/bad-ids"
out=$("$OTACTL" install); rc=$?
check "bad id: exit 1" 1 $rc
check "bad id: nothing written" old-image "$(cat "$NAND")"

# ---- 6. damaged files are refused before anything changes ----
fresh; echo junk >>"$OTA/pending-wtui-apps"
out=$("$OTACTL" install); rc=$?
check "damaged apps: exit 1" 1 $rc
check "damaged apps: NAND untouched" old-image "$(cat "$NAND")"
check "damaged apps: no wota run" 0 "$(grep -c wota "$EVENTS")"
check "damaged apps: installed copy still there" old-image "$(cat "$OTA/user-linux.bin")"
fresh; sed -i "s|^image=.*|image=/etc/passwd|" "$OTA/pending.conf"
out=$("$OTACTL" install); rc=$?
check "image outside the ota folder: exit 1" 1 $rc
fresh; sed -i "s|^apps_stage=.*|apps_stage=$OTA/../bin/wtui-apps|" "$OTA/pending.conf"
out=$("$OTACTL" install); rc=$?
check "path with ..: exit 1" 1 $rc

# ---- 7. a write that stops half way is repaired by itself ----
fresh; echo half >"$WOTA_MODE"
out=$("$OTACTL" install); rc=$?
check "half write then repair: exit 0" 0 $rc
check "half write then repair: new image" new-image "$(cat "$NAND")"
check "repair was used" 1 "$(grep -c 'repair' "$EVENTS")"

# ---- 8. a write that cannot finish: exit 3, pending kept, programs untouched ----
fresh; echo dead >"$WOTA_MODE"
out=$("$OTACTL" install); rc=$?
check "dead write: exit 3" 3 $rc
check "dead write: says FAIL" FAIL "$(echo "$out" | tail -n 1 | cut -d' ' -f1)"
check "dead write: update still staged" yes "$([ -e "$OTA/pending.conf" ] && echo yes || echo no)"
check "dead write: apps untouched" old-apps "$(cat "$TMP/card/bin/wtui-apps")"
check "dead write: no trial" no "$([ -e "$OTA/trial.conf" ] && echo yes || echo no)"
check "dead write: no reboot" 0 "$(grep -c reboot "$EVENTS")"
check "dead write: writes off" 0 "$(cat "$OTACTL_ALLOW")"
check "dead write: installed copy back in place" old-image "$(cat "$OTA/user-linux.bin")"
: >"$WOTA_MODE"
out=$("$OTACTL" install); rc=$?
check "the retry finishes it" "0 new-image" "$rc $(cat "$NAND")"

# ---- 9. programs only: no flash, no trial, no reboot ----
fresh
echo new-phoned >"$OTA/pending-phoned"
{
    echo "id=v3"
    echo "phoned_stage=$OTA/pending-phoned"
    echo "phoned_sha256=$(sha "$OTA/pending-phoned")"
} >"$OTA/pending.conf"
out=$("$OTACTL" install); rc=$?
check "programs only: DONE modem" "0 DONE modem" "$rc $(echo "$out" | tail -n 1)"
check "programs only: phoned replaced" new-phoned "$(cat "$TMP/card/mocord/phoned")"
check "programs only: no wota, no reboot" 0 "$(grep -c . "$EVENTS")"
check "programs only: no trial" no "$([ -e "$OTA/trial.conf" ] && echo yes || echo no)"

# ---- 10. first update on a phone with no installed copy: no image rollback ----
fresh; rm -f "$OTA/user-linux.bin"; "$OTACTL" install >/dev/null
"$OTACTL" boot; "$OTACTL" boot; "$OTACTL" boot; "$OTACTL" boot
check "no previous image: programs restored" old-apps "$(cat "$TMP/card/bin/wtui-apps")"
check "no previous image: NAND left as is" new-image "$(cat "$NAND")"
check "no previous image: marked bad" v2 "$(cat "$OTA/bad-ids")"

[ $fails = 0 ] && echo "all passed" || echo "$fails FAILED"
exit $fails
