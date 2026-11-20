//! Voice recorder. Recordings are WAV files in <card>/Recordings, listed
//! here and played through the music engine. `AlsaMic` records from the
//! phone's capture PCM (ums9117-audio.c, /dev/snd/pcmC0D0c, docs/linux.md) on its
//! own thread (a 4 Hz screen tick would overrun the buffer); without that
//! device (older kernel, PC) the backend is `NoMic`, which says so.

use super::{arrow, dur, kit};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H, ROW};
use std::path::PathBuf;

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

pub struct Recorder {
    be: Box<dyn MicBackend>,
    recording: Option<std::time::Instant>,
    dir: PathBuf,
    files: Vec<PathBuf>,
    list: List,
    msg: Option<String>,
}

impl Recorder {
    pub fn new() -> Self {
        Recorder { be: Box::new(NoMic), recording: None, dir: PathBuf::new(), files: Vec::new(), list: List::new(), msg: None }
    }
}

impl Screen for Recorder {
    fn title(&self) -> String {
        "Recorder".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (if self.files.is_empty() { String::new() } else { "Play".into() }, if self.recording.is_some() { "Stop".into() } else { "Record".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.dir = kit::card(cx).join("Recordings");
        self.files = std::fs::read_dir(&self.dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "wav")).collect()).unwrap_or_default();
        self.files.sort();
        self.files.reverse();
        self.list.n = self.files.len();
        if self.recording.is_none() && std::path::Path::new(MIC_DEVICE).exists() {
            self.be = Box::new(AlsaMic::new());
        }
        self.msg = self.be.ready().err();
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                if self.recording.take().is_some() {
                    self.be.stop();
                } else {
                    let _ = std::fs::create_dir_all(&self.dir);
                    let name = format!("rec-{}.wav", crate::clock_str("%Y%m%d-%H%M%S"));
                    let path = self.dir.join(name);
                    match self.be.start(&path, 16000) {
                        Ok(()) => {
                            self.recording = Some(std::time::Instant::now());
                            self.msg = None;
                            if !self.files.contains(&path) {
                                self.files.insert(0, path);
                                self.list.n = self.files.len();
                            }
                        }
                        Err(m) => {
                            self.msg = Some(m.clone());
                            cx.say(m);
                        }
                    }
                }
            }
            Ev::Press(Key::SoftL) => {
                if let Some(p) = self.files.get(self.list.sel) {
                    cx.snd.stop();
                    crate::media::play_list(vec![p.clone()], 0, cx.host);
                    return Nav::Push(Box::new(super::music::NowPlaying::new()));
                }
            }
            Ev::Press(Key::SoftR) => {
                if self.recording.take().is_some() {
                    self.be.stop();
                }
                return Nav::Pop;
            }
            _ => {}
        }
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        if let Some(m) = self.be.failed() {
            self.recording = None;
            self.msg = Some(m);
        }
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, "voice recorder");
        let secs = self.recording.map_or(0, |s| s.elapsed().as_secs());
        let rec = self.recording.is_some();
        g.icon(W / 2 - 7, 20, &ICON_MIC, if rec { t.danger } else { t.dim });
        g.block_digits((W - 4 * 21 - 8) / 2, 40, &format!("{:02}:{:02}", secs / 60 % 100, secs % 60), 5, if rec { t.danger } else { t.accent }, t.faint, t.faint, rec && secs % 2 == 0);
        // level meter
        ui::gauge(g, t, 20, 72, W - 40, 6, self.be.level() as f64 / 100.0, if rec { t.danger } else { t.dim });
        match &self.msg {
            Some(m) => {
                g.rbox(10, 86, W - 20, 26, t.warn);
                g.text_center(W / 2, 90, m, t.warn);
                let hint = if std::path::Path::new(MIC_DEVICE).exists() { "press OK to try again" } else { "recording is not possible yet" };
                g.text_center(W / 2, 101, hint, t.dim);
            }
            None => g.text_center(W / 2, 92, if rec { "recording..." } else { "OK to record" }, t.dim),
        }
        ui::divider(g, t, 6, W - 12, 122, "recordings");
        if self.files.is_empty() {
            g.text(ui::CX0, 134, "none yet", t.dim);
            return;
        }
        let files = &self.files;
        self.list.draw(g, t, ui::GUTTER, 128, W - 2 * ui::GUTTER, BODY_H - 140, ROW, |g, i, y, _| {
            let n = files[i].file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let sz = std::fs::metadata(&files[i]).map_or(0, |m| m.len().saturating_sub(44) / 32000);
            g.text_fit(ui::CX0, y + 2, &n, 24, t.ink);
            g.text_right(ui::CX1, y + 2, &dur(sz), t.dim);
        });
    }
}
