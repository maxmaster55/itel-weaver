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
//! Audiobooks (`play_book`) use the same path: their MP3s are opened
//! without the length scan and seeked by byte offset (constant bitrate),
//! can be time-stretched with Sonic (speed without a pitch change), have a
//! sleep timer that fades out, and report their position to a save hook.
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
use std::time::{Duration, Instant};

pub const DEVICE: &str = "/dev/snd/pcmC0D0p";
pub const OUT_RATE: u32 = RATE;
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
    Pcm(Gated),
    /// no sound device (PC): just keep time
    Null,
}

/// The playback PCM, counted as a holder of `audio::CALL_GATE` from before
/// it is opened until after it is closed (drained). So a call's
/// `audio::call_audio(true)` waits for a stream too, as for the earcon
/// player: in a card app that is what makes `AudioReleased` true (nothing
/// may hold the PCM when stock's voice path takes the codec).
struct Gated(Option<Pcm>);

impl Drop for Gated {
    fn drop(&mut self) {
        // drain and close first, then stop counting
        self.0.take();
        crate::audio::CALL_GATE.release();
    }
}

impl Sink {
    fn open(host: bool) -> Result<Sink, String> {
        if host || !Path::new(DEVICE).exists() {
            return if host { Ok(Sink::Null) } else { Err("No sound device in this kernel".into()) };
        }
        let gate = &crate::audio::CALL_GATE;
        let mut last = String::new();
        // the earcon player may still hold the device for its linger time
        for _ in 0..40 {
            // counted before the check: a call that starts after it waits
            // for this open to be closed again (CallGate::set)
            gate.hold();
            if gate.on() {
                gate.release();
                // stock's voice path has the codec (crate::audio::call_audio)
                return Err("Not during a call".into());
            }
            match Pcm::open(DEVICE) {
                Ok(p) => return Ok(Sink::Pcm(Gated(Some(p)))),
                Err(e) => last = e.to_string(),
            }
            gate.release();
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(format!("Speaker busy or not working: {last}"))
    }
    fn write(&mut self, samples: &[i16]) -> Result<(), String> {
        match self {
            Sink::Pcm(Gated(Some(p))) => {
                let mut b = Vec::with_capacity(samples.len() * 2);
                for s in samples {
                    b.extend_from_slice(&s.to_le_bytes());
                }
                p.write(&b).map_err(|e| format!("Speaker write failed: {e}"))
            }
            Sink::Pcm(Gated(None)) => Ok(()),
            Sink::Null => {
                std::thread::sleep(Duration::from_micros(samples.len() as u64 * 1_000_000 / RATE as u64));
                Ok(())
            }
        }
    }
}

/// Direct mono 22050 Hz S16_LE PCM output gated by `audio::CALL_GATE`
/// (shared by live streams such as YouTube). Dropping it drains and closes
/// the codec cleanly.
pub struct PcmOut(Sink);

impl PcmOut {
    pub fn open(host: bool) -> Result<Self, String> {
        Sink::open(host).map(PcmOut)
    }
    pub fn write(&mut self, samples: &[i16]) -> Result<(), String> {
        let g = gain(VOLUME.load(Ordering::Relaxed));
        if g == 256 {
            return self.0.write(samples);
        }
        let scaled: Vec<i16> = samples.iter().map(|&s| ((s as i32 * g) >> 8).clamp(-32768, 32767) as i16).collect();
        self.0.write(&scaled)
    }
}

/// Current media volume (0..=10).
pub fn volume() -> u32 {
    VOLUME.load(Ordering::Relaxed)
}

// ------------------------------------------------------------ decoders

enum Dec {
    /// the reader, and for a book (start byte, bytes per second)
    Mp3(nanomp3::Reader<BufReader<File>, i16>, Option<(u64, u64)>),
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
    /// IMA ADPCM (a Recorder or voice take, crate::adpcm): decoded a block
    /// at a time into `pending`, from `at`
    ima: bool,
    pending: Vec<i16>,
    at: usize,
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
    let mut fact: Option<u64> = None;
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
            if b.len() < 16 {
                return None;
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
            let ima = fmt == crate::adpcm::FORMAT && ch == 1 && bits == 4;
            if !have || !(1..=2).contains(&ch) || !(ima || matches!((fmt, bits), (1, 8) | (1, 16) | (3, 32))) {
                return None;
            }
            let start = f.stream_position().ok()?;
            let flen = f.get_ref().metadata().ok()?.len().saturating_sub(start);
            let len = n.min(flen);
            let mut w = WavReader { f: BufReader::new(f.get_ref().try_clone().ok()?), start, len, left: len, ch: ch as u8, bits: bits as u8, float: fmt == 3, ima, pending: Vec::new(), at: 0 };
            let fr = if ima {
                fact.unwrap_or(len / crate::adpcm::BLOCK as u64 * crate::adpcm::SPB as u64)
            } else {
                len / (ch as u64 * bits as u64 / 8)
            };
            // the clone shares the file offset, which the parse reader has read ahead of
            w.f.seek(SeekFrom::Start(start)).ok()?;
            return Some((w, Info { rate, ch: ch as u8, total: Some(fr) }));
        } else if &c[0..4] == b"fact" && n >= 4 {
            let mut b = [0u8; 4];
            f.read_exact(&mut b).ok()?;
            fact = Some(u32::from_le_bytes(b) as u64);
            f.seek(SeekFrom::Current((n - 4 + (n & 1)) as i64)).ok()?;
        } else {
            f.seek(SeekFrom::Current((n + (n & 1)) as i64)).ok()?;
        }
    }
}

impl WavReader {
    /// IMA ADPCM: samples of the block in hand, then the next block.
    fn read_ima(&mut self, out: &mut [i16]) -> usize {
        let mut n = 0;
        while n < out.len() {
            if self.at >= self.pending.len() {
                let want = (self.left as usize).min(crate::adpcm::BLOCK);
                let mut blk = vec![0u8; want];
                if want <= 4 || self.f.read_exact(&mut blk).is_err() {
                    self.left = 0;
                    break;
                }
                self.left -= want as u64;
                self.pending.clear();
                self.at = 0;
                crate::adpcm::decode_block(&blk, &mut self.pending);
            }
            let k = (self.pending.len() - self.at).min(out.len() - n);
            out[n..n + k].copy_from_slice(&self.pending[self.at..self.at + k]);
            self.at += k;
            n += k;
        }
        n
    }
    fn read(&mut self, out: &mut [i16]) -> usize {
        if self.ima {
            return self.read_ima(out);
        }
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

/// A constant-bitrate MP3's (first audio byte, bytes per second, length
/// in ms) from its first frames, without reading the rest of the file.
pub fn cbr(path: &Path) -> Option<(u64, u64, u64)> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut b = vec![0u8; 8192];
    f.read_exact(&mut b[..10]).ok()?;
    let mut start = nanomp3::id3v2_len(&b[..10]) as u64;
    f.seek(SeekFrom::Start(start)).ok()?;
    let n = f.read(&mut b).ok()?;
    // the first frame may be a Xing/Info tag, written at another bitrate
    let tag = |d: &[u8]| d[..d.len().min(64)].windows(4).any(|w| w == b"Xing" || w == b"Info");
    let fr = nanomp3::frames(&b[..n]).find(|fr| fr.bitrate_kbps > 0 && !tag(fr.data))?;
    start += fr.offset as u64;
    let bps = fr.bitrate_kbps as u64 * 125;
    Some((start, bps, len.saturating_sub(start) * 1000 / bps))
}

fn open_dec(path: &Path, book: bool) -> Result<(Dec, Info), String> {
    let f = File::open(path).map_err(|e| format!("Cannot open: {e}"))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "wav" => {
            let mut r = BufReader::new(f);
            let (w, i) = parse_wav(&mut r).ok_or("Unsupported WAV (16-bit PCM or IMA ADPCM wanted)")?;
            Ok((Dec::Wav(w), i))
        }
        "ogg" | "oga" => {
            let o = lewton::inside_ogg::OggStreamReader::new(BufReader::new(f)).map_err(|e| format!("Bad ogg: {e:?}"))?;
            let i = Info { rate: o.ident_hdr.audio_sample_rate, ch: o.ident_hdr.audio_channels, total: None };
            Ok((Dec::Ogg(Box::new(o), Vec::new(), 0), i))
        }
        _ => {
            // a book is hours long: no length scan (it reads the whole file
            // and keeps a frame index of megabytes); length and seeks by bitrate
            let cbr = if book { cbr(path) } else { None };
            let opt = nanomp3::Options::default().skip_scan(cbr.is_some());
            let r = nanomp3::Reader::<_, i16>::with_options(BufReader::new(f), opt).map_err(|e| format!("Bad mp3: {e:?}"))?;
            let ch = r.channels().map_or(2, |c| c as u8);
            let rate = r.sample_rate();
            let total = cbr.map_or(r.total_samples(), |c| Some(c.2 * rate as u64 / 1000));
            Ok((Dec::Mp3(r, cbr.map(|c| (c.0, c.1))), Info { rate, ch, total }))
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
    /// Seek to `ms` (`rate`: the native rate); false if this format cannot.
    fn seek(&mut self, ms: u64, rate: u32) -> bool {
        let frame = ms * rate as u64 / 1000;
        match self {
            Dec::Mp3(r, Some((start, bps))) => r.seek_to_byte(*start + ms * *bps / 1000).is_ok(),
            Dec::Mp3(r, None) => r.seek(frame).is_ok(),
            Dec::Wav(w) if w.ima => {
                // to the block that holds the frame, then past its start
                let (blk, skip) = (frame / crate::adpcm::SPB as u64, (frame % crate::adpcm::SPB as u64) as usize);
                let off = (blk * crate::adpcm::BLOCK as u64).min(w.len);
                if w.f.seek(SeekFrom::Start(w.start + off)).is_err() {
                    return false;
                }
                w.left = w.len - off;
                w.pending.clear();
                w.at = 0;
                let mut skipped = vec![0i16; skip];
                w.read_ima(&mut skipped);
                true
            }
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
    seek_to: Option<u64>, // ms
    host: bool,
    /// an audiobook (play_book): parts in order, no repeat or shuffle
    book: bool,
    /// speed in percent (books; music plays at 100)
    speed: u32,
    sleep: Option<Sleep>,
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
    book: false,
    speed: 100,
    sleep: None,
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
/// Called with (file, position ms) for a book: every 60 s of playing, on
/// pause, and when the file is left. Runs on its own short thread.
static SAVE: Mutex<Option<fn(&Path, u64)>> = Mutex::new(None);

/// The sleep timer: pause at a time, or at a position (file index in the
/// queue, ms in it: the end of a chapter); the sound fades over the last 10 s.
#[derive(Clone, Copy, PartialEq)]
pub enum Sleep {
    At(Instant),
    Pos(usize, u64),
}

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
    pub pos_ms: u64,
    /// the file playing or paused
    pub file: Option<PathBuf>,
    /// seconds of play before the sleep timer pauses
    pub sleep_s: Option<u64>,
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
        pos_ms: POS_MS.load(Ordering::Relaxed),
        file: c.active.then(|| c.queue.get(c.idx).cloned()).flatten(),
        sleep_s: sleep_left(&c).map(|ms| ms / 1000),
    }
}

/// ms of play left before the sleep timer pauses (at the current speed).
fn sleep_left(c: &Ctl) -> Option<u64> {
    Some(match c.sleep? {
        Sleep::At(t) => t.saturating_duration_since(Instant::now()).as_millis() as u64,
        // a later part: not yet; an earlier one (the end was past the end
        // of its part): now
        Sleep::Pos(i, p) => match c.idx.cmp(&i) {
            std::cmp::Ordering::Less => u64::MAX,
            std::cmp::Ordering::Equal => p.saturating_sub(POS_MS.load(Ordering::Relaxed)) * 100 / c.speed.max(1) as u64,
            _ => 0,
        },
    })
}

/// A player app's background work (apps::card): while a track or a book is
/// playing or paused the process stays when its screen closes.
#[cfg(feature = "apps")]
pub fn background(_cx: &mut crate::app::Cx, _shown: bool) -> Option<crate::apps::card::Bg> {
    // the lock, waited for: a busy worker is not the end of the work
    let c = ctl();
    let on = c.active.then_some(!c.paused)?;
    let title = c.title.clone();
    drop(c);
    Some(crate::apps::card::Bg { label: format!("{} \u{b7} {}", if title.is_empty() { "Music" } else { &title }, if on { "playing" } else { "paused" }), playing: Some(on) })
}

/// Some(true) playing, Some(false) paused, None idle (waits for the lock).
pub fn state() -> Option<bool> {
    let c = ctl();
    c.active.then_some(!c.paused)
}

/// For the status bar: Some(true) playing, Some(false) paused, None idle;
/// None too while the worker holds the lock (never waits).
pub fn indicator() -> Option<bool> {
    let c = CTL.try_lock().ok()?;
    c.active.then_some(!c.paused)
}

fn name_of(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn rebuild_order(c: &mut Ctl) {
    c.order = (0..c.queue.len()).collect();
    if c.shuffle && !c.book {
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
    c.book = false;
    c.speed = 100;
    c.sleep = None;
    rebuild_order(&mut c);
    start_current(&mut c);
}

/// Play a book's parts from `parts[idx]` at `at_ms`, at `speed` percent.
pub fn play_book(parts: Vec<PathBuf>, idx: usize, at_ms: u64, speed: u32, host: bool) {
    let mut c = ctl();
    c.queue = parts;
    c.idx = idx.min(c.queue.len().saturating_sub(1));
    c.host = host;
    c.error = None;
    c.book = true;
    c.speed = speed;
    clear_spent_sleep(&mut c);
    rebuild_order(&mut c);
    start_current(&mut c);
    c.seek_to = Some(at_ms);
    POS_MS.store(at_ms, Ordering::Relaxed);
}

/// A timed sleep that ran out while nothing played must not pause the next play.
fn clear_spent_sleep(c: &mut Ctl) {
    if matches!(c.sleep, Some(Sleep::At(t)) if t <= Instant::now()) {
        c.sleep = None;
    }
}

/// Jump to `ms` in the current file.
pub fn seek_ms(ms: u64) {
    let mut c = ctl();
    if c.active {
        c.seek_to = Some(ms);
        POS_MS.store(ms, Ordering::Relaxed);
        WAKE.notify_all();
    }
}

pub fn set_speed(pct: u32) {
    ctl().speed = pct.clamp(50, 300);
}

pub fn set_sleep(s: Option<Sleep>) {
    ctl().sleep = s;
}

pub fn sleep() -> Option<Sleep> {
    ctl().sleep
}

/// The hook that keeps a book's position (see SAVE).
pub fn on_save(f: fn(&Path, u64)) {
    *SAVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(f);
}

fn save(path: &Path, ms: u64) {
    if let Some(f) = *SAVE.lock().unwrap_or_else(|e| e.into_inner()) {
        let p = path.to_path_buf();
        let _ = std::thread::Builder::new().stack_size(64 * 1024).spawn(move || f(&p, ms));
    }
}

/// Keep a book's position now, on this thread (before power off).
pub fn save_now() {
    // the card write runs after the lock is let go: the interface takes it every frame
    let job = {
        let c = ctl();
        if c.book && c.active { c.queue.get(c.idx).cloned() } else { None }
    };
    if let (Some(p), Some(f)) = (job, *SAVE.lock().unwrap_or_else(|e| e.into_inner())) {
        f(&p, POS_MS.load(Ordering::Relaxed));
    }
}

/// The decoder thread's stack: 256 KB in a release build; an unoptimised
/// (test) build's decoder frames need more.
const MEDIA_STACK: usize = if cfg!(debug_assertions) { 1 << 20 } else { 256 * 1024 };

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
        c.spawned = std::thread::Builder::new().name("media".into()).stack_size(MEDIA_STACK).spawn(worker).is_ok();
    }
    WAKE.notify_all();
}

pub fn toggle_pause() {
    let mut c = ctl();
    // during a call nothing plays (the headset button must not start the
    // book over the ring or the call); call_pause resumes it afterwards
    if c.active && !c.paused_by_call {
        c.paused = !c.paused;
        if !c.paused {
            clear_spent_sleep(&mut c);
        }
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
    c.seek_to = Some(to as u64 * 1000);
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
        let (path, gen, host, book) = {
            let mut c = ctl();
            while !(c.active && c.gen != last_gen) {
                c = WAKE.wait(c).unwrap_or_else(|e| e.into_inner());
            }
            (c.queue[c.idx].clone(), c.gen, c.host, c.book)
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
        let end = play_file(&path, gen, host, book);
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
                match if c.book { Repeat::Off } else { c.repeat } {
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

fn play_file(path: &Path, gen: u32, host: bool, book: bool) -> End {
    let (mut dec, info) = match open_dec(path, book) {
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
    let rate = info.rate.max(1) as u64;
    let mut sink: Option<Sink> = None;
    // resampler: position in source frames, fixed point 16.16
    let step: u64 = (rate << 16) / RATE as u64;
    let mut src: Vec<i16> = Vec::new(); // mono source frames, one read ahead
    let mut base: u64 = 0; // source frame index of src[0]
    let mut at: u64 = 0; // 16.16 position in source frames
    let mut eof = false;
    let mut raw = vec![0i16; 2048 * ch];
    let mut blk = [0i16; PERIOD];
    // time-stretch (speed without a pitch change), made at the first speed
    // other than 1x and kept until a seek so nothing buffered is lost
    let mut sonic: Option<libsonic::SonicStream> = None;
    let mut ms: u64 = 0; // where we are, for the save hook
    let mut saved = Instant::now();
    loop {
        // controls
        let (speed, fade) = {
            let mut c = ctl();
            if c.gen != gen {
                if book {
                    save(path, ms);
                }
                return End::Interrupted;
            }
            let seek_req = c.seek_to.take();
            if let Some(s) = seek_req {
                // Perform slow SD seek without holding CTL so the UI thread's
                // status()/background() calls never stall waiting on CTL.
                drop(c);
                if dec.seek(s, info.rate) {
                    src.clear();
                    base = s * rate / 1000;
                    at = base << 16;
                    eof = false;
                    sonic = None;
                    ms = s;
                    POS_MS.store(ms, Ordering::Relaxed);
                }
                c = ctl();
                if c.gen != gen {
                    if book {
                        save(path, ms);
                    }
                    return End::Interrupted;
                }
            }
            let mut fade = 256;
            if let Some(left) = sleep_left(&c) {
                if left == 0 {
                    c.paused = true;
                    c.sleep = None;
                }
                fade = (left.saturating_mul(256) / 10_000).min(256) as i32;
            }
            if c.paused {
                // close the device (the codec powers down; the rest of the
                // buffer drains) without holding the lock the interface takes
                drop(c);
                sink = None;
                if book {
                    save(path, ms);
                }
                c = ctl();
                while c.paused && c.gen == gen && c.seek_to.is_none() {
                    c = WAKE.wait(c).unwrap_or_else(|e| e.into_inner());
                }
                continue;
            }
            (c.speed, fade)
        };
        if sink.is_none() {
            // the earcon player must not hold the device
            match Sink::open(host) {
                Ok(s) => sink = Some(s),
                Err(e) => return End::Failed(e),
            }
        }
        // fill one period at our rate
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
            blk[done] = (a + (((b - a) * frac) >> 16)) as i16;
            done += 1;
            at += step;
        }
        let mut out: Vec<i16> = if speed == 100 && sonic.is_none() {
            blk[..done].to_vec()
        } else {
            let s = sonic.get_or_insert_with(|| libsonic::SonicStream::new(RATE, 1).expect("rate"));
            s.set_speed(speed as f32 / 100.0);
            s.write_f32(&blk[..done].iter().map(|&v| v as f32 / 32768.0).collect::<Vec<_>>());
            if done < PERIOD {
                s.flush();
            }
            s.read_f32(usize::MAX).iter().map(|&v| (v * 32767.0) as i16).collect()
        };
        let g = gain(VOLUME.load(Ordering::Relaxed)) * fade;
        for o in &mut out {
            *o = ((*o as i32 * g) >> 16).clamp(-32768, 32767) as i16;
        }
        if !out.is_empty() {
            if let Err(e) = sink.as_mut().unwrap().write(&out) {
                return End::Failed(e);
            }
            crate::devapi::dsp::tap_play(&out); // app audio analysis (off unless an app asks)
        }
        ms = (at >> 16) * 1000 / rate;
        POS_MS.store(ms, Ordering::Relaxed);
        // pause, stop, a part's end, a call (pause) and power-off save too
        if book && saved.elapsed() >= Duration::from_secs(60) {
            saved = Instant::now();
            save(path, ms);
        }
        if done < PERIOD {
            // end of the track: let the buffer play out
            drop(sink);
            if book {
                save(path, ms);
            }
            return End::Finished;
        }
    }
}

#[cfg(test)]
mod adpcm_tests {
    use super::*;

    fn take() -> (std::path::PathBuf, Vec<i16>) {
        let pcm: Vec<i16> = (0..20_000).map(|i| ((i as f32 * 0.05).sin() * 8000.0) as i16).collect();
        // one file per call: the tests in this module run in parallel
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("wtui-media-ima-{}-{n}.wav", std::process::id()));
        std::fs::write(&p, crate::adpcm::adpcm_wav(&pcm, 16_000)).unwrap();
        (p, pcm)
    }

    #[test]
    fn the_player_decodes_a_recorder_take() {
        let (p, pcm) = take();
        let (mut dec, info) = open_dec(&p, false).unwrap();
        assert_eq!((info.rate, info.ch, info.total), (16_000, 1, Some(pcm.len() as u64)));
        let mut got = Vec::new();
        let mut buf = vec![0i16; 700];
        loop {
            let n = dec.read(&mut buf);
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buf[..n]);
        }
        // the last block is padding: the player may play it, nothing before it differs
        let want = crate::adpcm::decode(&std::fs::read(&p).unwrap());
        assert_eq!(&got[..want.len()], &want[..]);
        assert!(got.len() >= pcm.len() && got.len() < pcm.len() + crate::adpcm::SPB);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn seeking_a_take_lands_on_the_frame() {
        let (p, _) = take();
        let all = crate::adpcm::decode(&std::fs::read(&p).unwrap());
        let (mut dec, _) = open_dec(&p, false).unwrap();
        assert!(dec.seek(600, 16_000)); // frame 9600, inside block 9
        let mut b = [0i16; 50];
        assert_eq!(dec.read(&mut b), 50);
        assert_eq!(&b[..], &all[9600..9650]);
        let _ = std::fs::remove_file(p);
    }
}
