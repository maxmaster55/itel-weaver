#!/usr/bin/env bash
# Build wsay (os/linux/rootfs/src/wsay.c: text -> 8 kHz PCM for call speech,
# docs/calls-and-sms.md) for the phone: eSpeak NG from the pinned nixpkgs source, compiled
# into one static armv7 binary, plus the English eSpeak data.
#   scripts/build-wsay.sh [OUTDIR]     default /mnt/data/agent-scratch/wsay
# Result: OUTDIR/wsay and OUTDIR/tts/espeak-ng-data/ (copy both to the card:
# /sdcard/.weaveros/mocord/wsay and /sdcard/.weaveros/tts/).
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd); cd "$root"
out=${1:-/mnt/data/agent-scratch/wsay}; mkdir -p "$out"
src=$(nix build --inputs-from . nixpkgs#espeak-ng.src --no-link --print-out-paths 2>/dev/null)
host=$(nix build --inputs-from . nixpkgs#espeak-ng --no-link --print-out-paths 2>/dev/null | head -1)
data=$(ls -d "$host"/share/espeak-ng-data 2>/dev/null || ls -d /nix/store/*-espeak-ng-*/share/espeak-ng-data | head -1)
cfg="$out/cfg"; mkdir -p "$cfg"
cat > "$cfg/config.h" <<'EOF'
#define HAVE_MKSTEMP 1
#define USE_ASYNC 0
#define USE_KLATT 1
#define USE_LIBPCAUDIO 0
#define USE_LIBSONIC 0
#define USE_MBROLA 0
#define USE_SPEECHPLAYER 0
#define PACKAGE_VERSION "1.52.0"
#define PATH_ESPEAK_DATA "/sdcard/.weaveros/tts/espeak-ng-data"
EOF
files=$(ls "$src"/src/ucd-tools/src/{case,categories,ctype,proplist,scripts,tostring}.c \
    "$src"/src/libespeak-ng/{common,compiledata,compiledict,dictionary,encoding,error,espeak_api,ieee80,intonation,langopts,mnemonics,numbers,readclause,phoneme,phonemelist,setlengths,soundicon,spect,speech,ssml,synthdata,synthesize,translate,translateword,tr_languages,voices,wavegen,klatt}.c)
nix develop .#linux -c env NIX_HARDENING_ENABLE= armv7l-unknown-linux-gnueabihf-gcc -static -O2 -mthumb -w -D_FILE_OFFSET_BITS=64 \
    -I"$cfg" -I"$src/src/include" -I"$src/src/ucd-tools/src/include" -I"$src/src/libespeak-ng" \
    -o "$out/wsay" os/linux/rootfs/src/wsay.c $files -lm
nix develop .#linux -c armv7l-unknown-linux-gnueabihf-strip "$out/wsay"
# English data only: phoneme tables, intonation, the English dictionary, the voices
d="$out/tts/espeak-ng-data"; rm -rf "$out/tts"; mkdir -p "$d/lang/gmw"
cp "$data"/{phondata,phonindex,phontab,intonations,en_dict} "$d/"
cp "$data"/lang/gmw/en* "$d/lang/gmw/"
chmod -R u+w "$out/tts"
ls -la "$out/wsay"; du -sh "$out/tts"
