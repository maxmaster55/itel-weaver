"""Stats of a mono S16 WAV: is it silence, a constant, white noise, or
something with structure (speech/music)? Prints RMS per second, zero-crossing
rate, spectral flatness (1 = white noise, near 0 = tonal/structured) and the
loudest frequency bands."""
import sys, wave, struct, math

w = wave.open(sys.argv[1])
rate = w.getframerate()
n = w.getnframes()
data = w.readframes(n)
s = struct.unpack('<%dh' % (len(data) // 2), data)
print(f'rate {rate} frames {len(s)} ({len(s)/rate:.1f} s)')
if not s:
    sys.exit()
uniq = len(set(s[:20000]))
print(f'min {min(s)} max {max(s)} distinct values in first 20000: {uniq}')
sec = rate
for i in range(0, len(s), sec):
    seg = s[i:i + sec]
    rms = math.sqrt(sum(x * x for x in seg) / len(seg))
    mean = sum(seg) / len(seg)
    zc = sum(1 for a, b in zip(seg, seg[1:]) if (a < 0) != (b < 0)) / len(seg)
    print(f'  t={i/rate:4.0f}s rms {rms:8.1f} dc {mean:8.1f} zcr {zc:.3f}')

try:
    import numpy as np
except ImportError:
    sys.exit()
a = np.array(s, dtype=float)
a -= a.mean()
N = 4096
frames = [a[i:i + N] * np.hanning(N) for i in range(0, len(a) - N, N)]
if frames:
    P = np.mean([np.abs(np.fft.rfft(f)) ** 2 for f in frames], axis=0) + 1e-9
    flat = np.exp(np.mean(np.log(P))) / np.mean(P)
    print(f'spectral flatness {flat:.3f} (white noise ~0.56 with this window, speech/music < 0.2)')
    f = np.fft.rfftfreq(N, 1 / rate)
    bands = [(0, 300), (300, 1000), (1000, 3000), (3000, 8000), (8000, 16000), (16000, rate / 2)]
    tot = P.sum()
    for lo, hi in bands:
        m = (f >= lo) & (f < hi)
        print(f'  {lo:5.0f}-{hi:5.0f} Hz: {100 * P[m].sum() / tot:5.1f} %')
    # per-second energy variation (speech/music fluctuate, steady noise does not)
    e = [np.sqrt(np.mean(a[i:i + rate // 10] ** 2)) for i in range(0, len(a) - rate // 10, rate // 10)]
    e = np.array(e)
    print(f'100 ms energy: mean {e.mean():.1f} std/mean {e.std() / max(e.mean(), 1e-9):.2f}')
