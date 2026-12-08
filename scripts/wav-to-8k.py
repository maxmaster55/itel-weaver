#!/usr/bin/env python3
"""wav-to-8k.py IN.wav OUT.pcm : mono 8 kHz S16LE for the phone's call speech
(mocord `!say`, docs/calls-and-sms.md). Any rate, 16-bit PCM, mono or stereo (left used).
Windowed-sinc resampler with a 3.4 kHz cut-off (the GSM voice band), peak
normalised to -3 dBFS. Pure Python: a few seconds of speech take a second.
"""
import math, struct, sys, wave

def main(src, dst):
    w = wave.open(src, "rb")
    rate, ch, sw = w.getframerate(), w.getnchannels(), w.getsampwidth()
    if sw != 2:
        sys.exit("only 16-bit WAV")
    raw = w.readframes(w.getnframes())
    x = struct.unpack("<%dh" % (len(raw) // 2), raw)[::ch]
    out_rate, cut, half = 8000, 3400.0, 24       # taps each side, at the input rate
    fc = cut / rate
    step = rate / out_rate
    n_out = int(len(x) / step)
    y = []
    for i in range(n_out):
        t = i * step
        c = int(t)
        acc = 0.0
        for k in range(c - half + 1, c + half + 1):
            if 0 <= k < len(x):
                d = t - k
                s = 2 * fc if d == 0 else math.sin(2 * math.pi * fc * d) / (math.pi * d)
                win = 0.5 + 0.5 * math.cos(math.pi * d / half)  # Hann
                acc += x[k] * s * win
        y.append(acc)
    peak = max((abs(v) for v in y), default=1.0) or 1.0
    g = 0.707 * 32767 / peak
    pcm = struct.pack("<%dh" % len(y), *(max(-32768, min(32767, int(v * g))) for v in y))
    open(dst, "wb").write(pcm)
    print(f"{dst}: {len(y)} samples, {len(y) / 8000:.2f} s")

if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(sys.argv[1], sys.argv[2])
