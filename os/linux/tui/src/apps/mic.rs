//! The microphone: the phone's capture PCM (ums9117-audio.c,
//! /dev/snd/pcmC0D0c, docs/linux.md) recorded on its own thread (a 4 Hz
//! screen tick would overrun the buffer) into an IMA ADPCM WAV file
//! (crate::adpcm), encoded as it comes and kept in RAM: the card gets one
//! write at the end (voice takes) or one per 64 KB (long Recorder takes),
//! never a 32 KB/s stream (design 1.6). `NoMic` when the
//! device is missing (older kernel, PC). Used by the Recorder, the Agent's
//! voice requests and wasm apps (devapi); a call stops every capture first
//! (`stop_for_call`).

pub trait MicBackend {
    fn ready(&self) -> Result<(), String>;
    /// Start capturing 16-bit mono at `rate` into `path` (an ADPCM WAV file,
    /// written when the capture ends, or in 64 KB blocks while it runs).
    fn start(&mut self, path: &std::path::Path, rate: u32) -> Result<(), String>;
    fn stop(&mut self);
    /// Peak level 0..=100 of the last moments.
    fn level(&self) -> u8;
    /// Why a running recording stopped by itself (taken once).
    fn failed(&mut self) -> Option<String> {
        None
    }
}

pub struct NoMic;

impl MicBackend for NoMic {
    fn ready(&self) -> Result<(), String> {
        Err("Microphone driver not ready".into())
    }
    fn start(&mut self, _: &std::path::Path, _: u32) -> Result<(), String> {
        self.ready()
    }
    fn stop(&mut self) {}
    fn level(&self) -> u8 {
        0
    }
}

/// The capture PCM of the phone's microphone.
pub const MIC_DEVICE: &str = "/dev/snd/pcmC0D0c";

/// Records from `MIC_DEVICE`: S16_LE mono, 50 ms periods (whole 320-byte
/// DMA blocks), encoded to ADPCM as they come.
pub struct AlsaMic {
    run: Option<(std::sync::Arc<MicShared>, std::thread::JoinHandle<()>)>,
    last: std::sync::Arc<MicShared>,
    /// a short voice take: all in RAM, levelled, written once
    take: bool,
}

/// The Recorder's take goes to the card in blocks of this many bytes
/// (8 s at 16 kHz); a voice take is written once, at the end, up to
/// [`TAKE_RAM`] (the Agent's 45 s are 360 KB).
const BLOCK_WRITE: usize = 64 * 1024;
const TAKE_RAM: usize = 1 << 20;

/// The take as it is made: encoded blocks in RAM, and on the card only
/// when `limit` bytes are waiting (the file then starts with a header that
/// `finish` rewrites).
struct TakeSink {
    path: std::path::PathBuf,
    rate: u32,
    enc: crate::adpcm::Encoder,
    file: Option<std::fs::File>,
    limit: usize,
    /// bring a quiet take to a healthy level at the end (voice takes)
    level_it: bool,
}

impl TakeSink {
    fn push(&mut self, s: &[i16]) -> std::io::Result<()> {
        self.enc.push(s);
        if self.enc.ready() >= self.limit {
            self.spill()?;
        }
        Ok(())
    }
    fn spill(&mut self) -> std::io::Result<()> {
        use std::io::Write;
        if self.file.is_none() {
            let mut f = std::fs::File::create(&self.path)?;
            f.write_all(&crate::adpcm::header(self.rate, 0, 0))?;
            self.file = Some(f);
        }
        let body = self.enc.take();
        self.file.as_mut().map_or(Ok(()), |f| f.write_all(&body))
    }
    /// The last block, and the file: one atomic write through cardq when
    /// nothing went out before, else the tail and the real header.
    fn finish(mut self) -> std::io::Result<()> {
        use std::io::{Seek, Write};
        self.enc.finish();
        let head = crate::adpcm::header(self.rate, self.enc.samples(), self.enc.blocks());
        match self.file.take() {
            None => {
                let mut all = head.to_vec();
                all.extend(self.enc.take());
                if self.level_it {
                    let mut pcm = crate::adpcm::decode(&all);
                    if crate::adpcm::normalize(&mut pcm) {
                        all = crate::adpcm::adpcm_wav(&pcm, self.rate);
                    }
                }
                crate::cardq::put(&self.path, all, crate::cardq::When::Now)
            }
            Some(mut f) => {
                f.write_all(&self.enc.take())?;
                f.seek(std::io::SeekFrom::Start(0))?;
                f.write_all(&head)?;
                f.sync_all()
            }
        }
    }
}

/// Captures running now, and a count that [`stop_for_call`] bumps: a capture
/// started before the bump ends at its next period.
static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static CALL_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub(crate) fn call_gen() -> u32 {
    CALL_GEN.load(std::sync::atomic::Ordering::Acquire)
}
pub(crate) fn live_enter() {
    LIVE.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
}
pub(crate) fn live_leave() {
    LIVE.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
}

/// A call is coming: end every capture (Agent take, Recorder) before the
/// call screen sets up the codec, and wait up to 300 ms for them to close
/// the PCM. Their owners see "Recording stopped: a call came" and keep what
/// they have. Returns at once when nothing records.
pub fn stop_for_call() {
    use std::sync::atomic::Ordering;
    if LIVE.load(Ordering::Acquire) == 0 {
        return;
    }
    CALL_GEN.fetch_add(1, Ordering::AcqRel);
    let end = std::time::Instant::now() + std::time::Duration::from_millis(300);
    while LIVE.load(Ordering::Acquire) > 0 && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[derive(Default)]
struct MicShared {
    /// samples taken so far
    samples: std::sync::atomic::AtomicU64,
    stop: std::sync::atomic::AtomicBool,
    level: std::sync::atomic::AtomicU8,
    error: std::sync::Mutex<Option<String>>,
}

impl AlsaMic {
    /// The Recorder's microphone: long takes, written in 64 KB blocks.
    pub fn new() -> Self {
        AlsaMic { run: None, last: Default::default(), take: false }
    }
    /// A voice take (Agent, Terminal): all in RAM, levelled, written once.
    pub fn voice() -> Self {
        AlsaMic { run: None, last: Default::default(), take: true }
    }
    /// Seconds recorded so far (of the last take once stopped).
    pub fn secs(&self, rate: u32) -> f64 {
        self.last.samples.load(std::sync::atomic::Ordering::Relaxed) as f64 / rate as f64
    }

    /// Open, set the format and prepare the capture PCM.
    fn open(rate: u32, frames: u32) -> std::io::Result<std::fs::File> {
        use std::os::fd::AsRawFd;
        let f = std::fs::OpenOptions::new().read(true).open(MIC_DEVICE)?;
        let mut p = crate::audio::hw_params(rate, frames, 8);
        // SAFETY: `p` is a live, correctly sized snd_pcm_hw_params.
        if unsafe { libc::ioctl(f.as_raw_fd(), crate::audio::ioctl_hw_params() as _, &mut p as *mut crate::audio::HwParams) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: PREPARE takes no argument. The driver powers the mic here
        // and says EBUSY while a call has it.
        if unsafe { libc::ioctl(f.as_raw_fd(), crate::audio::IOCTL_PREPARE as _) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(f)
    }

    /// The capture loop: read periods, encode them into the take, keep the
    /// level, write the take (see `TakeSink`). A read starts the PCM (start
    /// threshold 1).
    fn record(mut pcm: std::fs::File, mut take: TakeSink, frames: u32, sh: &MicShared) -> std::io::Result<()> {
        use std::io::Read;
        use std::os::fd::AsRawFd;
        use std::sync::atomic::Ordering;
        let mut buf = vec![0u8; frames as usize * 2];
        let mut s = vec![0i16; frames as usize];
        let gen = CALL_GEN.load(Ordering::Acquire);
        let res = (|| {
            // Hard cap on voice takes (45 s) inside the capture thread itself
            // so a detached/backgrounded screen can never record until disk full.
            let max_samples = if take.level_it { Some(take.rate as u64 * 45) } else { None };
            let mut got = 0u64;
            while !sh.stop.load(Ordering::Relaxed) {
                if CALL_GEN.load(Ordering::Acquire) != gen {
                    return Err(std::io::Error::other("a call came"));
                }
                if max_samples.is_some_and(|m| got >= m) {
                    break;
                }
                let n = match pcm.read(&mut buf) {
                    Ok(n) => n & !1,
                    // overrun: prepare again and go on
                    Err(e) if e.raw_os_error() == Some(32) => {
                        // SAFETY: PREPARE takes no argument.
                        if unsafe { libc::ioctl(pcm.as_raw_fd(), crate::audio::IOCTL_PREPARE as _) } < 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let peak = buf[..n].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs()).max().unwrap_or(0);
                sh.level.store((peak as u32 * 100 / 32768) as u8, Ordering::Relaxed);
                for (o, c) in s.iter_mut().zip(buf[..n].chunks_exact(2)) {
                    *o = i16::from_le_bytes([c[0], c[1]]);
                }
                take.push(&s[..n / 2])?;
                let add = n as u64 / 2;
                got += add;
                sh.samples.fetch_add(add, Ordering::Relaxed);
            }
            Ok(())
        })();
        // Release the capture PCM and decrement LIVE *before* take.finish()
        // writes/normalizes on /sdcard, so a call's stop_for_call() returns
        // immediately without hitting launcher's AUDIO_MS kill timer.
        drop(pcm);
        LIVE.fetch_sub(1, Ordering::AcqRel);
        // what was heard is kept, also when the capture ended on an error
        // (a call came); the first error is the one reported
        let done = take.finish();
        res.and(done)
    }
}

impl Drop for AlsaMic {
    fn drop(&mut self) {
        self.stop();
    }
}

impl MicBackend for AlsaMic {
    fn ready(&self) -> Result<(), String> {
        if std::path::Path::new(MIC_DEVICE).exists() { Ok(()) } else { Err("Microphone driver not ready".into()) }
    }
    fn start(&mut self, path: &std::path::Path, rate: u32) -> Result<(), String> {
        self.stop();
        self.ready()?;
        // about 50 ms, in whole 320-byte DMA blocks (160 frames)
        let frames = (rate / 20).div_ceil(160).max(1) * 160;
        let pcm = Self::open(rate, frames).map_err(|e| match e.raw_os_error() {
            Some(16) => "Microphone busy (call?)".to_string(),
            _ => format!("Microphone: {e}"),
        })?;
        // the file is written at the end: say now if that cannot work
        if !path.parent().is_none_or(|d| d.as_os_str().is_empty() || d.is_dir()) {
            return Err("Cannot write: no folder".into());
        }
        let take = TakeSink {
            path: path.to_path_buf(),
            rate,
            enc: crate::adpcm::Encoder::new(),
            file: None,
            limit: if self.take { TAKE_RAM } else { BLOCK_WRITE },
            level_it: self.take,
        };
        let sh = std::sync::Arc::new(MicShared::default());
        let t = sh.clone();
        let h = std::thread::Builder::new()
            .name("mic".into())
            .spawn(move || {
                LIVE.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                let r = Self::record(pcm, take, frames, &t); // closes PCM and decrements LIVE before finish()
                if let Err(e) = r {
                    *t.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(format!("Recording stopped: {e}"));
                }
            })
            .map_err(|e| format!("Microphone: {e}"))?;
        self.last = sh.clone();
        self.run = Some((sh, h));
        Ok(())
    }
    fn stop(&mut self) {
        if let Some((sh, h)) = self.run.take() {
            sh.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let _ = h.join();
            sh.level.store(0, std::sync::atomic::Ordering::Relaxed);
        }
    }
    fn level(&self) -> u8 {
        self.last.level.load(std::sync::atomic::Ordering::Relaxed)
    }
    fn failed(&mut self) -> Option<String> {
        let e = self.last.error.lock().unwrap_or_else(|p| p.into_inner()).take();
        if e.is_some() {
            self.stop();
        }
        e
    }
}

/// The 44-byte header of a 16-bit mono WAV with `data_len` bytes of samples.
pub fn wav_header(rate: u32, data_len: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    h[0..4].copy_from_slice(b"RIFF");
    h[4..8].copy_from_slice(&(36 + data_len).to_le_bytes());
    h[8..16].copy_from_slice(b"WAVEfmt ");
    h[16..20].copy_from_slice(&16u32.to_le_bytes());
    h[20..22].copy_from_slice(&1u16.to_le_bytes());
    h[22..24].copy_from_slice(&1u16.to_le_bytes());
    h[24..28].copy_from_slice(&rate.to_le_bytes());
    h[28..32].copy_from_slice(&(rate * 2).to_le_bytes());
    h[32..34].copy_from_slice(&2u16.to_le_bytes());
    h[34..36].copy_from_slice(&16u16.to_le_bytes());
    h[36..40].copy_from_slice(b"data");
    h[40..44].copy_from_slice(&data_len.to_le_bytes());
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(n: usize) -> Vec<i16> {
        (0..n).map(|i| ((i as f32 * 0.07).sin() * 9000.0 + (i as f32 * 0.31).sin() * 3000.0) as i16).collect()
    }
    fn sink(name: &str, limit: usize, level_it: bool) -> TakeSink {
        let d = std::env::temp_dir().join(format!("wtui-mic-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TakeSink { path: d.join("take.wav"), rate: 16_000, enc: crate::adpcm::Encoder::new(), file: None, limit, level_it }
    }

    /// A voice take (45 s at most) stays in RAM and reaches the card in one write.
    #[test]
    fn a_voice_take_is_written_once_at_the_end() {
        let mut s = sink("voice", TAKE_RAM, false);
        let pcm = signal(16_000 * 45);
        for c in pcm.chunks(800) {
            s.push(c).unwrap();
        }
        assert!(!s.path.exists(), "nothing on the card while recording");
        assert!(s.enc.ready() <= 360 * 1024 + 1024, "{}", s.enc.ready());
        let path = s.path.clone();
        s.finish().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), crate::adpcm::adpcm_wav(&pcm, 16_000));
    }

    /// A long Recorder take goes out in 64 KB pieces and the header is fixed at the end.
    #[test]
    fn a_long_take_is_written_in_blocks() {
        let mut s = sink("long", BLOCK_WRITE, false);
        let pcm = signal(16_000 * 60);
        let mut sizes: Vec<u64> = Vec::new();
        for c in pcm.chunks(800) {
            s.push(c).unwrap();
            if s.file.is_some() {
                let n = std::fs::metadata(&s.path).unwrap().len();
                if sizes.last() != Some(&n) {
                    sizes.push(n);
                }
            }
        }
        // 60 s is 480 KB of ADPCM: seven writes of about 64 KB, not 1200 periods
        assert!((6..=8).contains(&sizes.len()), "{sizes:?}");
        assert!(sizes.windows(2).all(|w| w[1] - w[0] >= BLOCK_WRITE as u64 - 512), "{sizes:?}");
        let path = s.path.clone();
        s.finish().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), crate::adpcm::adpcm_wav(&pcm, 16_000));
    }

    #[test]
    fn a_quiet_voice_take_is_levelled_before_the_write() {
        let mut s = sink("quiet", TAKE_RAM, true);
        let pcm: Vec<i16> = signal(32_000).iter().map(|v| v / 4).collect();
        s.push(&pcm).unwrap();
        let path = s.path.clone();
        s.finish().unwrap();
        let back = crate::adpcm::decode(&std::fs::read(&path).unwrap());
        assert_eq!(back.len(), pcm.len());
        assert!(back.iter().map(|v| v.unsigned_abs()).max().unwrap() > 15_000);
    }
}
