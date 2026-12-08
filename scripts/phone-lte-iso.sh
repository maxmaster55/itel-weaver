#!/usr/bin/env bash
# phone-lte-iso.sh NAME "PRE-RELEASE CMDS" ["POST CMDS"] (docs/lte.md): LTE DSP release with stock's own
# calls but without the protocol stack (no InitInterface, no NV copy). Success = 0xE478 ring
# index 1, 0x80467E14 = 0xAAAAAAAA, PMU 0x402B0028 rewritten by the DSP. Env PRE0 (before
# start-up 0x80F33EF2) and PRE1 (before the power-on) add mocord commands.
#   scripts/with-phone.sh scripts/phone-lte-iso.sh NAME
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
name=$1; pre=${2:-}; post=${3:-}
d=/mnt/data/agent-scratch/lte; mkdir -p $d
out=$d/$name.log
P="pr:0x402b0028 pr:0x402b002c pr:0x402b0034 pr:0x402b0038 pr:0x402b003c pr:0x402b0044 pr:0x402b004c pr:0x402b0050 pr:0x402b00c0 pr:0x402b00c4 pr:0x402b00cc pr:0x402b00d0 pr:0x402b00d4 pr:0x402e0130 pr:0x402e0248 pr:0x402e024c"
Q="pr:0x402b00c0 pr:0x402b00cc pr:0x402b00d4 get:0xe478 get:0xe47c get:0x80467e14"
# clear-call check
if python3 $here/phone-at.py 'AT+CLCC' 2>&1 | grep -q '+CLCC:'; then echo "call active, abort"; exit 1; fi
MB="set:0x82665304:0x11D00 set:0x82665308:0x11D04 set:0x8266530C:0 set:0x82665310:0 set:0x82665324:0x11D08 set:0x82665328:0x11D0C set:0x8266532C:0 set:0x82665330:0 set:0x81C437EC:0x812D9D55"
cat > $d/$name.run <<EOT
/sdcard/.weaveros/mocord/mocord -d /sdcard/.weaveros/mocord timeout:20 native:alloc native:sci_alloc native:free call:0x810105A4 txinit call:0x8151A9AA call:0x80EA2FCA call:0x80F473F8 call:0x80feddd8 set:0x81c3d43c:2 call:0x815252C2 irqfwd ${PRE0:-} call:0x80F33EF2 $MB call:0x812DAF50:0 call:0x812DAF44:1 load:/sdcard/.weaveros/ltedsp49.bin:0x80468000 call:0x80EAB256 physsum:0x80400000:0x700000 $P ${PRE1:-} call:0x812DAF50:0 call:0x812DAF44:1 call:0x81064F90:1 sleep:100 call:0x815B90D8:1 $pre call:0x812DAF4C:0x40234200 call:0x812DAF50:1 call:0x812DAF44:0 $Q sleep:5 $Q sleep:50 $Q sleep:500 $Q $post sleep:1000 $P physsum:0x80400000:0x700000 dump:0xE400:0x2800:/tmp/iram-lte.bin dump:0x80467E00:0x200:/tmp/sh-lte.bin 2>&1 | grep -v 'NV '
EOT
python3 $here/phone-push.py $d/$name.run /tmp/lte.run >/dev/null
python3 $here/phone-sh.py --timeout 40 "sh /sdcard/.weaveros/mocord/phoned stop >/dev/null 2>&1; sleep 2; printf 'open\nstop\nload /sdcard/.weaveros/gsmdsp-3m.bin\nclose\n' | gsmdspd -i >/dev/null 2>&1; echo 10 > /sys/devices/platform/40600000.pmic/watchdog; echo ready" > $out 2>&1
python3 $here/phone-sh.py --live --timeout 150 "sh /tmp/lte.run" >> $out 2>&1
python3 $here/phone-sh.py --timeout 60 "killall mocord 2>/dev/null; sleep 1; sh /sdcard/.weaveros/mocord/phoned start >/dev/null 2>&1; echo restarted; od -An -tx4 -v /tmp/iram-lte.bin | head -24; echo SHARED; od -An -tx4 -v /tmp/sh-lte.bin | head -8; echo FBEC; od -An -tx4 -v -j $((0xFBEC-0xE400)) -N 256 /tmp/iram-lte.bin" >> $out 2>&1
