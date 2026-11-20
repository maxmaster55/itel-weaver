//! The microphone: the phone's capture PCM (ums9117-audio.c,
//! /dev/snd/pcmC0D0c, docs/linux.md) recorded on its own thread (a 4 Hz
//! screen tick would overrun the buffer) into a WAV file. `NoMic` when the
//! device is missing (older kernel, PC). Used by the Recorder, the Agent's
//! voice requests and wasm apps (devapi); a call stops every capture first
//! (`stop_for_call`).

pub trait MicBackend {
    fn ready(&self) -> Result<(), String>;
    /// Start capturing 16-bit mono at `rate` into `path` (a WAV file).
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
/// DMA blocks), written to the WAV as they come.
pub struct AlsaMic {
    run: Option<(std::sync::Arc<MicShared>, std::thread::JoinHandle<()>)>,
    last: std::sync::Arc<MicShared>,
}

/// Captures running now, and a count that [`stop_for_call`] bumps: a capture
/// started before the bump ends at its next period.
static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static CALL_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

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
    stop: std::sync::atomic::AtomicBool,
    level: std::sync::atomic::AtomicU8,
    error: std::sync::Mutex<Option<String>>,
}

impl AlsaMic {
    pub fn new() -> Self {
        AlsaMic { run: None, last: Default::default() }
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

    /// The capture loop: read periods into the WAV, keep the level, fix the
    /// header at the end. A read starts the PCM (start threshold 1).
    fn record(mut pcm: std::fs::File, mut wav: std::fs::File, rate: u32, frames: u32, sh: &MicShared) -> std::io::Result<()> {
        use std::io::{Read, Seek, Write};
        use std::os::fd::AsRawFd;
        use std::sync::atomic::Ordering;
        let mut buf = vec![0u8; frames as usize * 2];
        let mut len: u32 = 0;
        let gen = CALL_GEN.load(Ordering::Acquire);
        let res = (|| {
            while !sh.stop.load(Ordering::Relaxed) {
                if CALL_GEN.load(Ordering::Acquire) != gen {
                    return Err(std::io::Error::other("a call came"));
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
                wav.write_all(&buf[..n])?;
                len = len.saturating_add(n as u32);
            }
            Ok(())
        })();
        wav.seek(std::io::SeekFrom::Start(0))?;
        wav.write_all(&wav_header(rate, len))?;
        res
    }
}

impl MicBackend for AlsaMic {
    fn ready(&self) -> Result<(), String> {
        if std::path::Path::new(MIC_DEVICE).exists() { Ok(()) } else { Err("Microphone driver not ready".into()) }
    }
    fn start(&mut self, path: &std::path::Path, rate: u32) -> Result<(), String> {
        use std::io::Write;
        self.stop();
        self.ready()?;
        // about 50 ms, in whole 320-byte DMA blocks (160 frames)
        let frames = (rate / 20).div_ceil(160).max(1) * 160;
        let pcm = Self::open(rate, frames).map_err(|e| match e.raw_os_error() {
            Some(16) => "Microphone busy (call?)".to_string(),
            _ => format!("Microphone: {e}"),
        })?;
        let mut wav = std::fs::File::create(path).map_err(|e| format!("Cannot write: {e}"))?;
        wav.write_all(&wav_header(rate, 0)).map_err(|e| format!("Cannot write: {e}"))?;
        let sh = std::sync::Arc::new(MicShared::default());
        let t = sh.clone();
        let h = std::thread::Builder::new()
            .name("mic".into())
            .spawn(move || {
                LIVE.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                let r = Self::record(pcm, wav, rate, frames, &t); // closes the PCM
                LIVE.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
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
