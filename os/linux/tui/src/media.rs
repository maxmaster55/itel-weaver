//! The music engine: decodes mp3 / wav / ogg files and streams them to the
//! phone's ALSA PCM (/dev/snd/pcmC0D0p) from its own thread, so the music
//! keeps playing while other screens are open.
//!
//! It opens the PCM itself (the same setup as audio.rs: S16_LE, mono,
//! 22050 Hz; stereo files are mixed down and other rates resampled) and so
//! the earcon player must be stopped first (`cx.snd.stop()`); the device is
//! retried for a few seconds while the earcon player's linger closes it.
//! Pausing closes the device, which powers the codec down.
//!
//! Nothing here touches the interface: screens read `status()` and call the
//! control functions. With no PCM device (a PC) the host build paces the
//! decoder in real time without sound, so the UI can be tried.

use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

pub const DEVICE: &str = "/dev/snd/pcmC0D0p";
const RATE: u32 = 22_050;
const PERIOD: usize = 480;
const PERIODS: u32 = 4;

// ------------------------------------------------------------ PCM (as audio.rs)

#[repr(C)]
#[derive(Clone, Copy)]
struct Interval {
    min: u32,
    max: u32,
    flags: u32,
}

#[repr(C)]
struct HwParams {
    flags: u32,
    masks: [[u32; 8]; 3],
    mres: [[u32; 8]; 5],
    intervals: [Interval; 12],
    ires: [Interval; 9],
    rmask: u32,
    cmask: u32,
    info: u32,
    msbits: u32,
    rate_num: u32,
    rate_den: u32,
    fifo_size: std::ffi::c_ulong,
    reserved: [u8; 64],
}

const fn ioctl_hw_params() -> std::ffi::c_ulong {
    ((3u32 << 30) | ((std::mem::size_of::<HwParams>() as u32) << 16) | (0x41 << 8) | 0x11) as std::ffi::c_ulong
}
const IOCTL_PREPARE: std::ffi::c_ulong = 0x4140;
const IOCTL_DRAIN: std::ffi::c_ulong = 0x4144;
const EPIPE: i32 = 32;

struct Pcm {
    file: File,
}

impl Pcm {
    fn open(path: &str) -> std::io::Result<Pcm> {
        let file = OpenOptions::new().write(true).open(path)?;
        let any = Interval { min: 0, max: u32::MAX, flags: 0 };
        let exact = |v: u32| Interval { min: v, max: v, flags: 4 };
        let mut p = HwParams {
            flags: 0,
            masks: [[u32::MAX; 8]; 3],
            mres: [[u32::MAX; 8]; 5],
            intervals: [any; 12],
            ires: [any; 9],
            rmask: u32::MAX,
            cmask: 0,
            info: u32::MAX,
            msbits: 0,
            rate_num: 0,
            rate_den: 0,
            fifo_size: 0,
            reserved: [0; 64],
        };
        p.masks[0] = [0; 8];
        p.masks[0][0] = 1 << 3; // RW interleaved
        p.masks[1] = [0; 8];
        p.masks[1][0] = 1 << 2; // S16_LE
        p.intervals[2] = exact(1);
        p.intervals[3] = exact(RATE);
        p.intervals[5] = exact(PERIOD as u32);
        p.intervals[7] = exact(PERIODS);
        // SAFETY: `p` is a live, correctly sized snd_pcm_hw_params.
        if unsafe { libc::ioctl(file.as_raw_fd(), ioctl_hw_params() as _, &mut p as *mut HwParams) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: PREPARE takes no argument.
        if unsafe { libc::ioctl(file.as_raw_fd(), IOCTL_PREPARE as _) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Pcm { file })
    }
    fn write(&mut self, buf: &[u8]) -> std::io::Result<()> {
        match self.file.write_all(buf) {
            Err(e) if e.raw_os_error() == Some(EPIPE) => {
                // SAFETY: PREPARE takes no argument.
                if unsafe { libc::ioctl(self.file.as_raw_fd(), IOCTL_PREPARE as _) } < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                self.file.write_all(buf)
            }
            r => r,
        }
    }
}

impl Drop for Pcm {
    fn drop(&mut self) {
        // SAFETY: DRAIN takes no argument.
        unsafe { libc::ioctl(self.file.as_raw_fd(), IOCTL_DRAIN as _) };
    }
}

enum Sink {
    Pcm(Pcm),
    /// no sound device (PC): just keep time
    Null,
}

impl Sink {
    fn open(host: bool) -> Result<Sink, String> {
        if host || !Path::new(DEVICE).exists() {
            return if host { Ok(Sink::Null) } else { Err("No sound device in this kernel".into()) };
        }
        let mut last = String::new();
        // the earcon player may still hold the device for its linger time
        for _ in 0..40 {
            match Pcm::open(DEVICE) {
                Ok(p) => return Ok(Sink::Pcm(p)),
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(format!("Speaker busy or not working: {last}"))
    }
    fn write(&mut self, samples: &[i16]) -> Result<(), String> {
        match self {
            Sink::Pcm(p) => {
                let mut b = Vec::with_capacity(samples.len() * 2);
                for s in samples {
                    b.extend_from_slice(&s.to_le_bytes());
                }
                p.write(&b).map_err(|e| format!("Speaker write failed: {e}"))
            }
            Sink::Null => {
                std::thread::sleep(Duration::from_micros(samples.len() as u64 * 1_000_000 / RATE as u64));
                Ok(())
            }
        }
    }
}

// ------------------------------------------------------------ decoders

enum Dec {
    Mp3(nanomp3::Reader<BufReader<File>, i16>, u8),
    Wav(WavReader),
    Ogg(Box<lewton::inside_ogg::OggStreamReader<BufReader<File>>>, Vec<i16>, usize),
}

struct WavReader {
    f: BufReader<File>,
    start: u64,
    len: u64,
    left: u64,
    ch: u8,
    bits: u8,
    float: bool,
}

struct Info {
    rate: u32,
    ch: u8,
    /// total frames at the native rate, if known
    total: Option<u64>,
}

fn parse_wav(f: &mut BufReader<File>) -> Option<(WavReader, Info)> {
    let mut h = [0u8; 12];
    f.read_exact(&mut h).ok()?;
    if &h[0..4] != b"RIFF" || &h[8..12] != b"WAVE" {
        return None;
    }
    let (mut ch, mut bits, mut rate, mut fmt, mut have) = (0u16, 0u16, 0u32, 1u16, false);
    loop {
        let mut c = [0u8; 8];
        f.read_exact(&mut c).ok()?;
        let n = u32::from_le_bytes([c[4], c[5], c[6], c[7]]) as u64;
        if &c[0..4] == b"fmt " {
            let mut b = vec![0u8; n.min(64) as usize];
            f.read_exact(&mut b).ok()?;
            if n > 64 {
                f.seek(SeekFrom::Current(n as i64 - 64)).ok()?;
            }
            fmt = u16::from_le_bytes([b[0], b[1]]);
            ch = u16::from_le_bytes([b[2], b[3]]);
            rate = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
            bits = u16::from_le_bytes([b[14], b[15]]);
            if fmt == 0xfffe && b.len() >= 26 {
                fmt = u16::from_le_bytes([b[24], b[25]]);
            }
            have = true;
            if n & 1 == 1 {
                f.seek(SeekFrom::Current(1)).ok()?;
            }
        } else if &c[0..4] == b"data" {
            if !have || !(1..=2).contains(&ch) || !matches!((fmt, bits), (1, 8) | (1, 16) | (3, 32)) {
                return None;
            }
            let start = f.stream_position().ok()?;
            let flen = f.get_ref().metadata().ok()?.len().saturating_sub(start);
            let len = n.min(flen);
            let w = WavReader { f: BufReader::new(f.get_ref().try_clone().ok()?), start, len, left: len, ch: ch as u8, bits: bits as u8, float: fmt == 3 };
            let fr = len / (ch as u64 * bits as u64 / 8);
            return Some((w, Info { rate, ch: ch as u8, total: Some(fr) }));
        } else {
            f.seek(SeekFrom::Current((n + (n & 1)) as i64)).ok()?;
        }
    }
}

impl WavReader {
    fn read(&mut self, out: &mut [i16]) -> usize {
        let bps = (self.bits / 8) as usize;
        let want = (out.len() * bps).min(self.left as usize);
        let mut buf = vec![0u8; want];
        if self.f.read_exact(&mut buf).is_err() {
            self.left = 0;
            return 0;
        }
        self.left -= want as u64;
        let n = want / bps;
        for i in 0..n {
            let b = &buf[i * bps..];
            out[i] = match (self.bits, self.float) {
                (8, _) => ((b[0] as i16) - 128) << 8,
                (16, _) => i16::from_le_bytes([b[0], b[1]]),
                _ => (f32::from_le_bytes([b[0], b[1], b[2], b[3]]).clamp(-1.0, 1.0) * 32767.0) as i16,
            };
        }
        n
    }
}

fn open_dec(path: &Path) -> Result<(Dec, Info), String> {
    let f = File::open(path).map_err(|e| format!("Cannot open: {e}"))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "wav" => {
            let mut r = BufReader::new(f);
            let (w, i) = parse_wav(&mut r).ok_or("Unsupported WAV (16-bit PCM wanted)")?;
            Ok((Dec::Wav(w), i))
        }
        "ogg" | "oga" => {
            let o = lewton::inside_ogg::OggStreamReader::new(BufReader::new(f)).map_err(|e| format!("Bad ogg: {e:?}"))?;
            let i = Info { rate: o.ident_hdr.audio_sample_rate, ch: o.ident_hdr.audio_channels, total: None };
            Ok((Dec::Ogg(Box::new(o), Vec::new(), 0), i))
        }
        _ => {
            let r = nanomp3::Reader::<_, i16>::new(BufReader::new(f)).map_err(|e| format!("Bad mp3: {e:?}"))?;
            let ch = r.channels().map_or(2, |c| c as u8);
            let i = Info { rate: r.sample_rate(), ch, total: r.total_samples() };
            Ok((Dec::Mp3(r, ch), i))
        }
    }
}

impl Dec {
    /// Interleaved samples at the native rate; 0 at the end.
    fn read(&mut self, out: &mut [i16]) -> usize {
        match self {
            Dec::Mp3(r, _) => r.read(out).unwrap_or(0),
            Dec::Wav(w) => w.read(out),
            Dec::Ogg(o, buf, at) => {
                let mut n = 0;
                while n < out.len() {
                    if *at >= buf.len() {
                        match o.read_dec_packet_itl() {
                            Ok(Some(p)) => {
                                *buf = p;
                                *at = 0;
                                continue;
                            }
                            _ => break,
                        }
                    }
                    let k = (out.len() - n).min(buf.len() - *at);
                    out[n..n + k].copy_from_slice(&buf[*at..*at + k]);
                    *at += k;
                    n += k;
                }
                n
            }
        }
    }
    /// Seek to a frame (native rate); false if this format cannot.
    fn seek(&mut self, frame: u64) -> bool {
        match self {
            Dec::Mp3(r, _) => r.seek(frame).is_ok(),
            Dec::Wav(w) => {
                let fb = w.ch as u64 * w.bits as u64 / 8;
                let off = (frame * fb).min(w.len);
                if w.f.seek(SeekFrom::Start(w.start + off)).is_ok() {
                    w.left = w.len - off;
                    true
                } else {
                    false
                }
            }
            Dec::Ogg(o, buf, at) => {
                if o.seek_absgp_pg(frame).is_ok() {
                    buf.clear();
                    *at = 0;
                    true
                } else {
                    false
                }
            }
        }
    }
}

// ------------------------------------------------------------ tags

#[derive(Clone, Default, Debug)]
pub struct Tags {
    pub title: String,
    pub artist: String,
}

fn text_frame(b: &[u8]) -> String {
    let Some((&enc, d)) = b.split_first() else { return String::new() };
    let s = match enc {
        0 => d.iter().map(|&c| c as char).collect::<String>(),
        1 | 2 => {
            let (be, d) = match d {
                [0xff, 0xfe, r @ ..] => (false, r),
                [0xfe, 0xff, r @ ..] => (true, r),
                r => (enc == 2, r),
            };
            let u: Vec<u16> = d.chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
            String::from_utf16_lossy(&u)
        }
        _ => String::from_utf8_lossy(d).into_owned(),
    };
    s.split('\0').next().unwrap_or("").trim().to_string()
}

/// Title and artist from an ID3v2 header (frames only, art is skipped) or
/// the ID3v1 block at the end.
pub fn read_tags(path: &Path) -> Tags {
    let mut t = Tags::default();
    let Ok(mut f) = File::open(path) else { return t };
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext != "mp3" {
        return t;
    }
    let mut h = [0u8; 10];
    if f.read_exact(&mut h).is_ok() && &h[0..3] == b"ID3" {
        let ver = h[3];
        let size = ((h[6] as u64) << 21) | ((h[7] as u64) << 14) | ((h[8] as u64) << 7) | h[9] as u64;
        let end = 10 + size;
        let mut pos = 10u64;
        while pos + 10 <= end {
            let idl = if ver == 2 { 6 } else { 10 };
            let mut fh = vec![0u8; idl];
            if f.seek(SeekFrom::Start(pos)).is_err() || f.read_exact(&mut fh).is_err() || fh[0] == 0 {
                break;
            }
            let (id, n) = if ver == 2 {
                (String::from_utf8_lossy(&fh[0..3]).into_owned(), ((fh[3] as u64) << 16) | ((fh[4] as u64) << 8) | fh[5] as u64)
            } else if ver == 4 {
                (String::from_utf8_lossy(&fh[0..4]).into_owned(), ((fh[4] as u64) << 21) | ((fh[5] as u64) << 14) | ((fh[6] as u64) << 7) | fh[7] as u64)
            } else {
                (String::from_utf8_lossy(&fh[0..4]).into_owned(), u32::from_be_bytes([fh[4], fh[5], fh[6], fh[7]]) as u64)
            };
            pos += idl as u64 + n;
            let which = match id.as_str() {
                "TIT2" | "TT2" => 1,
                "TPE1" | "TP1" => 2,
                _ => 0,
            };
            if which != 0 && n < 512 {
                let mut b = vec![0u8; n as usize];
                if f.read_exact(&mut b).is_ok() {
                    let s = text_frame(&b);
                    if which == 1 {
                        t.title = s;
                    } else {
                        t.artist = s;
                    }
                }
            }
            if !t.title.is_empty() && !t.artist.is_empty() {
                return t;
            }
        }
    }
    if t.title.is_empty() {
        if let Ok(len) = f.metadata().map(|m| m.len()) {
            let mut b = [0u8; 128];
            if len > 128 && f.seek(SeekFrom::Start(len - 128)).is_ok() && f.read_exact(&mut b).is_ok() && &b[0..3] == b"TAG" {
                let s = |r: &[u8]| String::from_utf8_lossy(r).trim_matches(|c: char| c == '\0' || c == ' ').to_string();
                t.title = s(&b[3..33]);
                if t.artist.is_empty() {
                    t.artist = s(&b[33..63]);
                }
            }
        }
    }
    t
}

pub fn is_audio(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(), Some("mp3" | "wav" | "ogg" | "oga"))
}

// ------------------------------------------------------------ state

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Off,
    All,
    One,
}

struct Ctl {
    queue: Vec<PathBuf>,
    idx: usize,
    /// bumped to make the worker drop what it is playing
    gen: u32,
    /// a track is selected (playing or paused)
    active: bool,
    paused: bool,
    paused_by_call: bool,
    shuffle: bool,
    repeat: Repeat,
    seek_to: Option<u64>, // seconds
    host: bool,
    error: Option<String>,
    title: String,
    artist: String,
    total_s: u64,
    order: Vec<usize>,
    spawned: bool,
}

static CTL: Mutex<Ctl> = Mutex::new(Ctl {
    queue: Vec::new(),
    idx: 0,
    gen: 0,
    active: false,
    paused: false,
    paused_by_call: false,
    shuffle: false,
    repeat: Repeat::Off,
    seek_to: None,
    host: false,
    error: None,
    title: String::new(),
    artist: String::new(),
    total_s: 0,
    order: Vec::new(),
    spawned: false,
});
static WAKE: Condvar = Condvar::new();
static POS_MS: AtomicU64 = AtomicU64::new(0);
static VOLUME: AtomicU32 = AtomicU32::new(6);
static RNG: AtomicU32 = AtomicU32::new(0x2545_f491);

fn ctl() -> MutexGuard<'static, Ctl> {
    CTL.lock().unwrap_or_else(|e| e.into_inner())
}

fn rnd() -> u32 {
    let mut x = RNG.load(Ordering::Relaxed);
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    RNG.store(x, Ordering::Relaxed);
    x
}

#[derive(Clone)]
pub struct Status {
    pub active: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub pos_s: u64,
    pub total_s: u64,
    pub volume: u32,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub index: usize,
    pub count: usize,
    pub error: Option<String>,
}

pub fn status() -> Status {
    let c = ctl();
    Status {
        active: c.active,
        playing: c.active && !c.paused,
        title: c.title.clone(),
        artist: c.artist.clone(),
        pos_s: POS_MS.load(Ordering::Relaxed) / 1000,
        total_s: c.total_s,
        volume: VOLUME.load(Ordering::Relaxed),
        shuffle: c.shuffle,
        repeat: c.repeat,
        index: c.order.iter().position(|&i| i == c.idx).unwrap_or(0),
        count: c.queue.len(),
        error: c.error.clone(),
    }
}

/// For the status bar: Some(true) playing, Some(false) paused, None idle.
pub fn indicator() -> Option<bool> {
    let c = CTL.try_lock().ok()?;
    c.active.then_some(!c.paused)
}

fn name_of(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn rebuild_order(c: &mut Ctl) {
    c.order = (0..c.queue.len()).collect();
    if c.shuffle {
        for i in (1..c.order.len()).rev() {
            c.order.swap(i, rnd() as usize % (i + 1));
        }
        // the current track first
        if let Some(p) = c.order.iter().position(|&i| i == c.idx) {
            c.order.swap(0, p);
        }
    }
}

/// Play `queue[idx]`, with the rest of the list after it.
pub fn play_list(queue: Vec<PathBuf>, idx: usize, host: bool) {
    let mut c = ctl();
    c.queue = queue;
    c.idx = idx.min(c.queue.len().saturating_sub(1));
    c.host = host;
    c.error = None;
    rebuild_order(&mut c);
    start_current(&mut c);
}

fn start_current(c: &mut Ctl) {
    if c.queue.is_empty() {
        c.active = false;
        return;
    }
    c.gen = c.gen.wrapping_add(1);
    c.active = true;
    c.paused = false;
    c.paused_by_call = false;
    c.seek_to = None;
    POS_MS.store(0, Ordering::Relaxed);
    c.title = name_of(&c.queue[c.idx]);
    c.artist.clear();
    c.total_s = 0;
    if !c.spawned {
        c.spawned = std::thread::Builder::new().name("media".into()).stack_size(256 * 1024).spawn(worker).is_ok();
    }
    WAKE.notify_all();
}

pub fn toggle_pause() {
    let mut c = ctl();
    if c.active {
        c.paused = !c.paused;
        c.paused_by_call = false;
        WAKE.notify_all();
    }
}

/// A call is up: pause, and remember it was us.
pub fn call_pause(on: bool) {
    let mut c = ctl();
    if on && c.active && !c.paused {
        c.paused = true;
        c.paused_by_call = true;
    } else if !on && c.paused_by_call {
        c.paused = false;
        c.paused_by_call = false;
    } else {
        return;
    }
    WAKE.notify_all();
}

pub fn stop() {
    let mut c = ctl();
    if c.active {
        c.gen = c.gen.wrapping_add(1);
        c.active = false;
        c.paused = false;
        WAKE.notify_all();
    }
}

fn step(c: &mut Ctl, d: isize) {
    if c.queue.is_empty() {
        return;
    }
    let pos = c.order.iter().position(|&i| i == c.idx).unwrap_or(0) as isize;
    let n = c.order.len() as isize;
    c.idx = c.order[((pos + d).rem_euclid(n)) as usize];
    c.error = None;
    start_current(c);
}

pub fn next() {
    step(&mut ctl(), 1)
}
/// Restarts the track when it has played more than 3 seconds.
pub fn prev() {
    let mut c = ctl();
    if POS_MS.load(Ordering::Relaxed) > 3000 {
        start_current(&mut c);
    } else {
        step(&mut c, -1);
    }
}

pub fn seek_by(secs: i64) {
    let mut c = ctl();
    if !c.active {
        return;
    }
    let now = POS_MS.load(Ordering::Relaxed) as i64 / 1000;
    let mut to = (now + secs).max(0);
    if c.total_s > 0 {
        to = to.min(c.total_s as i64 - 1).max(0);
    }
    c.seek_to = Some(to as u64);
    WAKE.notify_all();
}

pub fn set_volume(v: u32) {
    VOLUME.store(v.min(10), Ordering::Relaxed);
}

pub fn toggle_shuffle() {
    let mut c = ctl();
    c.shuffle = !c.shuffle;
    rebuild_order(&mut c);
}

pub fn cycle_repeat() {
    let mut c = ctl();
    c.repeat = match c.repeat {
        Repeat::Off => Repeat::All,
        Repeat::All => Repeat::One,
        Repeat::One => Repeat::Off,
    };
}

// ------------------------------------------------------------ the worker

enum End {
    Finished,
    Interrupted,
    Failed(String),
}

fn worker() {
    let mut last_gen = u32::MAX;
    loop {
        // wait for a track we have not played yet
        let (path, gen, host) = {
            let mut c = ctl();
            while !(c.active && c.gen != last_gen) {
                c = WAKE.wait(c).unwrap_or_else(|e| e.into_inner());
            }
            (c.queue[c.idx].clone(), c.gen, c.host)
        };
        last_gen = gen;
        let tags = read_tags(&path);
        {
            let mut c = ctl();
            if c.gen == gen {
                if !tags.title.is_empty() {
                    c.title = tags.title.clone();
                }
                c.artist = tags.artist.clone();
            }
        }
        let end = play_file(&path, gen, host);
        let mut c = ctl();
        if c.gen != gen {
            continue; // someone chose another track meanwhile
        }
        match end {
            End::Interrupted => {}
            End::Failed(e) => {
                c.error = Some(e);
                c.active = false;
            }
            End::Finished => {
                let pos = c.order.iter().position(|&i| i == c.idx).unwrap_or(0);
                match c.repeat {
                    Repeat::One => start_current(&mut c),
                    _ if pos + 1 < c.order.len() => step(&mut c, 1),
                    Repeat::All => step(&mut c, 1),
                    Repeat::Off => {
                        c.active = false;
                        POS_MS.store(0, Ordering::Relaxed);
                    }
                }
            }
        }
    }
}

fn gain(v: u32) -> i32 {
    // squared curve, 0..=10 -> 0..=256
    (v as i32 * v as i32 * 256) / 100
}

fn play_file(path: &Path, gen: u32, host: bool) -> End {
    let (mut dec, info) = match open_dec(path) {
        Ok(x) => x,
        Err(e) => return End::Failed(e),
    };
    {
        let mut c = ctl();
        if c.gen == gen {
            c.total_s = info.total.map_or(0, |t| t / info.rate.max(1) as u64);
        }
    }
    let ch = info.ch.max(1) as usize;
    let mut sink: Option<Sink> = None;
    // resampler: position in source frames, fixed point 16.16
    let step: u64 = ((info.rate as u64) << 16) / RATE as u64;
    let mut src: Vec<i16> = Vec::new(); // mono source frames, one read ahead
    let mut base: u64 = 0; // source frame index of src[0]
    let mut at: u64 = 0; // 16.16 position in source frames
    let mut eof = false;
    let mut raw = vec![0i16; 2048 * ch];
    let mut out = [0i16; PERIOD];
    let mut sent: u64 = 0; // output frames
    let mut offset_ms: u64 = 0;
    loop {
        // controls
        {
            let mut c = ctl();
            if c.gen != gen {
                return End::Interrupted;
            }
            if let Some(s) = c.seek_to.take() {
                if dec.seek(s * info.rate as u64) {
                    src.clear();
                    base = s * info.rate as u64;
                    at = base << 16;
                    eof = false;
                    sent = 0;
                    offset_ms = s * 1000;
                    POS_MS.store(offset_ms, Ordering::Relaxed);
                }
            }
            if c.paused {
                sink = None; // closes the device: the codec powers down
                while c.paused && c.gen == gen && c.seek_to.is_none() {
                    c = WAKE.wait(c).unwrap_or_else(|e| e.into_inner());
                }
                continue;
            }
        }
        if sink.is_none() {
            // the earcon player must not hold the device
            match Sink::open(host) {
                Ok(s) => sink = Some(s),
                Err(e) => return End::Failed(e),
            }
        }
        // fill one period
        let g = gain(VOLUME.load(Ordering::Relaxed));
        let mut done = 0;
        while done < PERIOD {
            let idx = (at >> 16).saturating_sub(base) as usize;
            if idx >= src.len() {
                if eof {
                    break;
                }
                // drop what is behind us and read more
                let drop_to = idx.min(src.len());
                src.drain(..drop_to);
                base += drop_to as u64;
                let n = dec.read(&mut raw);
                if n == 0 {
                    eof = true;
                    continue;
                }
                for f in raw[..n].chunks_exact(ch) {
                    src.push((f.iter().map(|&s| s as i32).sum::<i32>() / ch as i32) as i16);
                }
                continue;
            }
            let frac = (at & 0xffff) as i32;
            let a = src[idx] as i32;
            let b = src.get(idx + 1).copied().unwrap_or(src[idx]) as i32;
            let s = a + (((b - a) * frac) >> 16);
            out[done] = ((s * g) >> 8).clamp(-32768, 32767) as i16;
            done += 1;
            at += step;
        }
        if done == 0 {
            // end of the track: let the buffer play out
            drop(sink);
            return End::Finished;
        }
        for o in &mut out[done..] {
            *o = 0;
        }
        if let Err(e) = sink.as_mut().unwrap().write(&out) {
            return End::Failed(e);
        }
        crate::devapi::dsp::tap_play(&out); // app audio analysis (off unless an app asks)
        sent += done as u64;
        POS_MS.store(offset_ms + sent * 1000 / RATE as u64, Ordering::Relaxed);
        if done < PERIOD {
            drop(sink);
            return End::Finished;
        }
    }
}
