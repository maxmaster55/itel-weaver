# WeaverOS card tools (docs/phone-agent.md). Sourced by the shell; installed as
# /sdcard/.weaveros/tools/env by scripts/build-tools.sh. Only sets variables
# and aliases: nothing runs in the background and nothing is read until a
# tool is started.
T=/sdcard/.weaveros/tools
case ":$PATH:" in *":$T/bin:"*) ;; *) PATH=$PATH:$T/bin ;; esac
export PATH
if [ -f $T/etc/ca-bundle.crt ]; then
    export SSL_CERT_FILE=$T/etc/ca-bundle.crt CURL_CA_BUNDLE=$T/etc/ca-bundle.crt
fi
[ -f $T/etc/magic.mgc ] && export MAGIC=$T/etc/magic.mgc
# the card is FAT: no symlinks, so the busybox applets the image's busybox
# lacks are aliases (busybox-full NAME also works in scripts); the list is
# made on the phone by scripts/phone-tools-push.sh
[ -f $T/aliases ] && . $T/aliases
