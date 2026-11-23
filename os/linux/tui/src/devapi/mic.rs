//! Microphone capture for apps: the capture PCM (/dev/snd/pcmC0D0c, the
//! same setup as the Recorder) read on its own thread in 20 ms periods.
//! Every period goes to the analysis ring (dsp::tap_mic) and keeps a level;
//! when the app asked, it is also written to a WAV file in its folder.

use std::io::{Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

pub const RATE: u32 = 16_000;
/// 20 ms: two of the driver's 320-byte DMA blocks.
const FRAMES: u32 = 320;
/// A recording stops by itself at this size (about 30 minutes).
const MAX_BYTES: u32 = 60 << 20;

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    level: AtomicU8,
    /// bytes written to the WAV
    written: AtomicU32,
    error: Mutex<Option<String>>,
    /// a WAV to start writing (path), or stop (None) — taken by the thread
    wav: Mutex<Option<Option<std::path::PathBuf>>>,
    recording: AtomicBool,
}

pub struct Mic {
    sh: Arc<Shared>,
    h: Option<std::thread::JoinHandle<()>>,
}

fn open() -> std::io::Result<std::fs::File> {
    let f = std::fs::OpenOptions::new().read(true).open(crate::apps::mic::MIC_DEVICE)?;
    let mut p = crate::audio::hw_params(RATE, FRAMES, 8);
    // SAFETY: `p` is a live, correctly sized snd_pcm_hw_params.
    if unsafe { libc::ioctl(f.as_raw_fd(), crate::audio::ioctl_hw_params() as _, &mut p as *mut crate::audio::HwParams) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: PREPARE takes no argument; EBUSY while a call has the mic.
    if unsafe { libc::ioctl(f.as_raw_fd(), crate::audio::IOCTL_PREPARE as _) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(f)
}

fn finish(w: &mut Option<(std::fs::File, u32)>) {
    if let Some((mut f, len)) = w.take() {
        let _ = f.seek(std::io::SeekFrom::Start(0));
        let _ = f.write_all(&crate::apps::mic::wav_header(RATE, len));
    }
}

fn run(mut pcm: std::fs::File, sh: &Shared) -> std::io::Result<()> {
    let mut buf = vec![0u8; FRAMES as usize * 2];
    let mut s = vec![0i16; FRAMES as usize];
    let mut wav: Option<(std::fs::File, u32)> = None;
    let gen = crate::apps::mic::call_gen();
    let res = (|| {
        while !sh.stop.load(Ordering::Relaxed) {
            if crate::apps::mic::call_gen() != gen {
                return Err(std::io::Error::other("a call came"));
            }
            if let Some(req) = sh.wav.lock().ok().and_then(|mut g| g.take()) {
                finish(&mut wav);
                sh.recording.store(false, Ordering::Relaxed);
                if let Some(p) = req {
                    let mut f = std::fs::File::create(&p)?;
                    f.write_all(&crate::apps::mic::wav_header(RATE, 0))?;
                    wav = Some((f, 0));
                    sh.written.store(0, Ordering::Relaxed);
                    sh.recording.store(true, Ordering::Relaxed);
                }
            }
            let n = match pcm.read(&mut buf) {
                Ok(n) => n & !1,
                Err(e) if e.raw_os_error() == Some(32) => {
                    // overrun: prepare again
                    // SAFETY: PREPARE takes no argument.
                    if unsafe { libc::ioctl(pcm.as_raw_fd(), crate::audio::IOCTL_PREPARE as _) } < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    continue;
                }
                Err(e) => return Err(e),
            };
            let k = n / 2;
            for (i, c) in buf[..n].chunks_exact(2).enumerate() {
                s[i] = i16::from_le_bytes([c[0], c[1]]);
            }
            let peak = s[..k].iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
            sh.level.store((peak as u32 * 100 / 32768) as u8, Ordering::Relaxed);
            crate::devapi::dsp::tap_mic(&s[..k], RATE);
            if let Some((f, len)) = wav.as_mut() {
                f.write_all(&buf[..n])?;
                *len = len.saturating_add(n as u32);
                sh.written.store(*len, Ordering::Relaxed);
                if *len >= MAX_BYTES {
                    finish(&mut wav);
                    sh.recording.store(false, Ordering::Relaxed);
                }
            }
        }
        Ok(())
    })();
    finish(&mut wav);
    sh.recording.store(false, Ordering::Relaxed);
    res
}

impl Mic {
    pub fn available() -> bool {
        std::path::Path::new(crate::apps::mic::MIC_DEVICE).exists()
    }
    pub fn start() -> Result<Mic, String> {
        if !Self::available() {
            return Err("no microphone driver".into());
        }
        let pcm = open().map_err(|e| match e.raw_os_error() {
            Some(16) => "microphone busy (call?)".to_string(),
            _ => format!("microphone: {e}"),
        })?;
        let sh = Arc::new(Shared::default());
        let t = sh.clone();
        let h = std::thread::Builder::new()
            .name("app-mic".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                crate::apps::mic::live_enter();
                let r = run(pcm, &t);
                crate::apps::mic::live_leave();
                if let Err(e) = r {
                    *t.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(format!("microphone stopped: {e}"));
                }
            })
            .map_err(|e| format!("microphone: {e}"))?;
        Ok(Mic { sh, h: Some(h) })
    }
    pub fn level(&self) -> u8 {
        self.sh.level.load(Ordering::Relaxed)
    }
    /// Start writing a WAV (Some) or stop writing (None).
    pub fn record(&self, path: Option<std::path::PathBuf>) {
        if let Ok(mut g) = self.sh.wav.lock() {
            *g = Some(path);
        }
    }
    pub fn recording(&self) -> bool {
        self.sh.recording.load(Ordering::Relaxed)
    }
    pub fn written(&self) -> u32 {
        self.sh.written.load(Ordering::Relaxed)
    }
    pub fn error(&self) -> Option<String> {
        self.sh.error.lock().ok()?.clone()
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.sh.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.h.take() {
            let _ = h.join();
        }
        crate::devapi::dsp::clear(1);
    }
}
