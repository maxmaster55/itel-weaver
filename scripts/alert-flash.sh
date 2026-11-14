#!/usr/bin/env bash
# Loud alert on the PC: the owner is needed (usually to flash an image).
#   scripts/alert-flash.sh ["text to speak"]
# Plays a siren-like tone three times and speaks the text. Needs PipeWire
# (pw-play) and python3; spd-say for the spoken part.
set -u
text=${1:-"The phone needs flashing. Please come to the computer."}
wav=$(mktemp --suffix=.wav); trap 'rm -f "$wav"' EXIT
python3 - "$wav" <<'PY'
import math, struct, sys, wave
rate = 44100
with wave.open(sys.argv[1], "w") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(rate)
    frames = bytearray()
    for i in range(int(rate * 1.6)):
        t = i / rate
        f = 700 + 500 * (0.5 + 0.5 * math.sin(2 * math.pi * 2.5 * t))   # sweeping tone
        frames += struct.pack("<h", int(30000 * math.sin(2 * math.pi * f * t)))
    w.writeframes(bytes(frames))
PY
for _ in 1 2 3; do
    pw-play --volume 1.0 "$wav" 2>/dev/null || true
    spd-say -w "$text" 2>/dev/null || true
done
