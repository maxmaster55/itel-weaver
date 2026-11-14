#!/usr/bin/env bash
# GPRS attach on a running mocord (scripts/phone-mocord-serve.sh start), with
# the local gates that keep stock's GMM from sending the attach forced open
# (2026-11-14, research/gprs/ in agent-scratch; docs/18):
#   - [[0x81C3B374]+12] (NV-loaded config, 424 bytes): must be 1, else
#     0x81817AA4 only marks the attach pending (gmm+2164 = 4, trace 0x30002eb)
#   - GMM byte +2225 "PS available from RR" = 1 and sub-state +2148 = 1: the
#     only cell-info message MM gets (0x2432) comes at the first camp, while the
#     SIM is still busy, and says no PS; RR does not resend it for the same cell
#   - [[0x81C3B4C8]+164] = 1: GSM RAT, so GMM does not hand the attach to the
#     (dead) LTE EMM
# Needs the image with interrupt line 93 (GPRS cipher engine) forwarded,
# 1bad9998 or later; without it the attach goes out but ciphered replies fail.
#   scripts/phone-gprs-attach.sh        then AT+CGATT? / AT+CGREG?
set -euo pipefail
cd "$(dirname "$0")/.."
at() { python3 scripts/phone-at.py "$@" 2>/dev/null | grep '^!\|^+\|OK\|ERROR' || true; }
val() {   # a zero reads back as "= 0"
    local v; v=$(python3 scripts/phone-at.py "!get:$(printf 0x%x "$1")" 2>/dev/null | grep -o '= [0-9a-fx]*' | cut -c3- || true)
    echo "${v:-0}"
}
hex() { printf 0x%x "$1"; }
p=$(val 0x81C3B374); w=$(val $((p + 12)))
g=$(val 0x81C49E40); x=$(val 0x81C3B4C8); f=$(val $((g + 2224)))
at "!set:$(hex $((p + 12))):$(hex $(( (w & ~0xff) | 1 )))" \
   "!set:$(hex $((x + 164))):1" \
   "!set:$(hex $((g + 2224))):$(hex $(( f | 0x100 )))" \
   "!set:$(hex $((g + 2148))):1" "!set:$(hex $((g + 2164))):1"
at '!call:0x8150A118:0:0'
for _ in $(seq 1 10); do
    sleep 4
    r=$(at 'AT+CGATT?' 'AT+CGREG?' | tr '\n' ' ')
    echo "$r"
    echo "$r" | grep -q '+CGATT: 1' && { echo ATTACHED; exit 0; }
done
exit 1
