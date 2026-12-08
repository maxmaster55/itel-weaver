//! Audio analysis for apps: what the speaker plays and what the microphone
//! hears go into two small rings; an app polls `dev_audio_analyze` each
//! frame and gets the level, 16 band energies, bass/mid/treble, a beat flag
//! and a tempo guess. The work runs here in native code (one 512-point FFT
//! per poll, about a millisecond on the phone's Cortex-A7), not in wasm.
//!
//! The taps cost nothing while no app analyses: `ON` is checked first.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

/// Samples kept per ring (power of two).
const RING: usize = 4096;
/// FFT size.
pub const N: usize = 512;
pub const BANDS: usize = 16;

/// Set while an open app analyses: the taps copy samples only then.
pub static ON: AtomicBool = AtomicBool::new(false);

pub struct Ring {
    buf: Vec<i16>,
    /// samples written since the start
    total: u64,
    rate: u32,
    /// when the last block was written
    at: Option<Instant>,
    /// samples between being written and being heard (device buffer)
    delay: u64,
}

impl Ring {
    const fn new(rate: u32, delay: u64) -> Ring {
        Ring { buf: Vec::new(), total: 0, rate, at: None, delay }
    }
    pub fn push(&mut self, s: impl Iterator<Item = i16>, rate: u32, delay: u64) {
        if self.buf.len() != RING {
            self.buf = vec![0; RING];
        }
        self.rate = rate;
        self.delay = delay;
        for v in s {
            self.buf[(self.total as usize) & (RING - 1)] = v;
            self.total += 1;
        }
        self.at = Some(Instant::now());
    }
    /// The `N` samples being heard now (oldest first); None when silent for
    /// a while or never written.
    fn window(&self, out: &mut [f32; N]) -> Option<u32> {
        let at = self.at?;
        let since = at.elapsed();
        if since.as_millis() > 400 || self.buf.len() != RING {
            return None;
        }
        // the device buffer plays `delay` samples behind the writer; time
        // since the last write moves the play point on
        let moved = since.as_micros() as u64 * self.rate as u64 / 1_000_000;
        let end = (self.total.saturating_sub(self.delay) + moved).min(self.total);
        if end < N as u64 {
            return None;
        }
        let start = end - N as u64;
        for (i, o) in out.iter_mut().enumerate() {
            *o = self.buf[((start + i as u64) as usize) & (RING - 1)] as f32 / 32768.0;
        }
        Some(self.rate)
    }
}

/// 0 = what the speaker plays (music engine, app tones/PCM, system sounds),
/// 1 = the microphone (while an app captures).
pub static RINGS: [Mutex<Ring>; 2] = [Mutex::new(Ring::new(22050, 0)), Mutex::new(Ring::new(16000, 0))];

/// The speaker taps (media.rs, audio.rs): 22050 Hz mono, written to the
/// device just now; its 4 x 480 frame buffer plays about 87 ms later.
pub fn tap_play(s: &[i16]) {
    if ON.load(Ordering::Relaxed) {
        if let Ok(mut r) = RINGS[0].lock() {
            r.push(s.iter().copied(), 22050, 1920);
        }
    }
}
pub fn tap_play_bytes(b: &[u8]) {
    if ON.load(Ordering::Relaxed) {
        if let Ok(mut r) = RINGS[0].lock() {
            r.push(b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])), 22050, 1920);
        }
    }
}
/// The microphone tap: samples just read from the capture PCM.
pub fn tap_mic(s: &[i16], rate: u32) {
    if let Ok(mut r) = RINGS[1].lock() {
        r.push(s.iter().copied(), rate, 0);
    }
}
/// Forget the speaker samples (so an old song is not analysed again).
pub fn clear(which: usize) {
    if let Ok(mut r) = RINGS[which].lock() {
        r.at = None;
    }
}

/// In-place radix-2 FFT (re, im), N a power of two.
fn fft(re: &mut [f32; N], im: &mut [f32; N]) {
    let mut j = 0usize;
    for i in 1..N {
        let mut bit = N >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= N {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        let mut i = 0;
        while i < N {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (i + k, i + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let n = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = n;
            }
            i += len;
        }
        len <<= 1;
    }
}

/// dBFS mapped to 0..=1000 (-60 dB and below = 0, 0 dB = 1000).
fn scale(amp: f32) -> i32 {
    if amp <= 1e-6 {
        return 0;
    }
    let db = 20.0 * amp.log10();
    ((db + 60.0) / 60.0 * 1000.0).clamp(0.0, 1000.0) as i32
}

/// One analysis result (what `dev_audio_analyze` hands the app).
#[derive(Clone, Copy, Default)]
pub struct Snap {
    pub level: i32,
    pub peak: i32,
    /// a beat since the app's last poll
    pub beat: bool,
    pub beats: i32,
    pub bass: i32,
    pub mid: i32,
    pub treble: i32,
    pub bpm: i32,
    pub bands: [i32; BANDS],
}

impl Snap {
    pub const WORDS: usize = 9 + BANDS;
    pub fn words(&self) -> [i32; Self::WORDS] {
        let mut w = [0i32; Self::WORDS];
        w[0] = self.level;
        w[1] = self.peak;
        w[2] = i32::from(self.beat);
        w[3] = self.beats;
        w[4] = self.bass;
        w[5] = self.mid;
        w[6] = self.treble;
        w[7] = self.bpm;
        w[8] = BANDS as i32;
        w[9..].copy_from_slice(&self.bands);
        w
    }
}

/// Per source: beat tracking state and the last result.
pub struct Analyzer {
    hist: [f32; 43],
    hn: usize,
    last_beat: Option<Instant>,
    intervals: [u32; 8],
    ni: usize,
    beats: i32,
    pub snap: Snap,
    last: Option<Instant>,
    /// running cost of one analysis, microseconds (smoothed)
    pub cost_us: f32,
}

impl Default for Analyzer {
    fn default() -> Self {
        Analyzer { hist: [0.0; 43], hn: 0, last_beat: None, intervals: [0; 8], ni: 0, beats: 0, snap: Snap::default(), last: None, cost_us: 0.0 }
    }
}

impl Analyzer {
    /// Analyse the ring `which` now (at most once per 8 ms; a second poll in
    /// the same frame gets the same numbers).
    pub fn poll(&mut self, which: usize) -> Snap {
        if self.last.is_some_and(|t| t.elapsed().as_millis() < 8) {
            let mut s = self.snap;
            s.beat = false;
            return s;
        }
        let t0 = Instant::now();
        self.last = Some(t0);
        let mut re = [0f32; N];
        let rate = match RINGS[which].lock().ok().and_then(|r| r.window(&mut re)) {
            Some(r) => r,
            None => {
                // silence: decay the numbers, no beats
                self.snap = Snap { beats: self.beats, bpm: self.snap.bpm, ..Snap::default() };
                return self.snap;
            }
        };
        let mut im = [0f32; N];
        let (mut sq, mut pk) = (0f32, 0f32);
        for (i, v) in re.iter_mut().enumerate() {
            sq += *v * *v;
            pk = pk.max(v.abs());
            // Hann window
            let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (N - 1) as f32).cos();
            *v *= w;
        }
        fft(&mut re, &mut im);
        let hz = rate as f32 / N as f32; // per bin
        let mag = |k: usize| (re[k] * re[k] + im[k] * im[k]).sqrt() * 4.0 / N as f32;
        // 16 log-spaced bands from 50 Hz to the top (max 11 kHz)
        let top = (rate as f32 / 2.0).min(11_000.0);
        let (lo, ratio) = (50.0f32, (top / 50.0).powf(1.0 / BANDS as f32));
        let mut bands = [0i32; BANDS];
        let mut edge = lo;
        for b in bands.iter_mut() {
            let next = edge * ratio;
            let (k0, k1) = (((edge / hz) as usize).max(1), ((next / hz) as usize).max(1));
            let k1 = k1.max(k0).min(N / 2 - 1);
            let m = (k0..=k1).map(mag).fold(0f32, f32::max);
            *b = scale(m);
            edge = next;
        }
        let range = |a: f32, b: f32| {
            let (k0, k1) = (((a / hz) as usize).max(1), ((b / hz) as usize).min(N / 2 - 1));
            (k0..=k1.max(k0)).map(mag).fold(0f32, f32::max)
        };
        // beat: bass energy against its own average over the last second
        let e: f32 = {
            let (k0, k1) = (((40.0 / hz) as usize).max(1), ((160.0 / hz) as usize).max(1));
            (k0..=k1).map(|k| re[k] * re[k] + im[k] * im[k]).sum()
        };
        let n = self.hn.min(self.hist.len()).max(1);
        let avg: f32 = self.hist.iter().take(n).sum::<f32>() / n as f32;
        self.hist[self.hn % self.hist.len()] = e;
        self.hn += 1;
        let now = Instant::now();
        let gap = self.last_beat.map_or(u32::MAX, |t| now.duration_since(t).as_millis() as u32);
        let mut beat = false;
        // a kick is loud bass (-39 dBFS or more) well above its own average
        let bass = scale(range(40.0, 250.0));
        if self.hn > 8 && e > avg * 1.45 && bass > 350 && gap > 250 {
            beat = true;
            self.beats += 1;
            if gap < 2000 {
                self.intervals[self.ni % 8] = gap;
                self.ni += 1;
            }
            self.last_beat = Some(now);
        }
        let mut iv: Vec<u32> = self.intervals.iter().take(self.ni.min(8)).copied().collect();
        iv.sort_unstable();
        let bpm = if iv.len() >= 4 { (60_000 / iv[iv.len() / 2].max(1)) as i32 } else { 0 };
        let rms = (sq / N as f32).sqrt();
        self.snap = Snap {
            level: scale(rms * std::f32::consts::SQRT_2),
            peak: scale(pk),
            beat,
            beats: self.beats,
            bass,
            mid: scale(range(250.0, 2000.0)),
            treble: scale(range(2000.0, top)),
            bpm,
            bands,
        };
        let us = t0.elapsed().as_micros() as f32;
        self.cost_us = if self.cost_us == 0.0 { us } else { self.cost_us * 0.95 + us * 0.05 };
        self.snap
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_lands_in_its_band() {
        let mut r = Ring::new(22050, 0);
        let s: Vec<i16> = (0..2048).map(|i| ((i as f32 * 2.0 * std::f32::consts::PI * 1000.0 / 22050.0).sin() * 16000.0) as i16).collect();
        r.push(s.into_iter(), 22050, 0);
        let mut w = [0f32; N];
        assert!(r.window(&mut w).is_some());
        *RINGS[0].lock().unwrap() = r;
        let mut a = Analyzer::default();
        let snap = a.poll(0);
        let best = (0..BANDS).max_by_key(|&b| snap.bands[b]).unwrap();
        // 1 kHz: band edges 50 * (11000/50)^(b/16): band 8 is 431..634? check by range
        let ratio = (11000f32 / 50.0).powf(1.0 / 16.0);
        let lo = 50.0 * ratio.powi(best as i32);
        assert!(lo <= 1000.0 && lo * ratio * 1.2 >= 1000.0, "band {best} lo {lo}");
        assert!(snap.mid > snap.bass && snap.mid > 800, "mid {} bass {}", snap.mid, snap.bass);
        assert!(snap.level > 850);
    }
}
