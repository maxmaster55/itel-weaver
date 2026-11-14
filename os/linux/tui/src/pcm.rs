//! Decoders that turn a sound file into 22050 Hz mono S16 samples, the format
//! the phone's PCM device takes (audio.rs). WAV (8/16/24/32-bit PCM and
//! 32-bit float, any channels, any rate) and MP3 (nanomp3, a pure Rust
//! minimp3). Files are read as a stream: RAM use stays at a few KB.
//! Resampling is linear and channels are averaged.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8};
use std::sync::Arc;

pub const OUT_RATE: u32 = 22_050;

/// A stream of 22050 Hz mono samples, played by the sound thread.
pub trait PcmSource: Send {
    /// Fill `out`; the count written, 0 at the end of the sound.
    fn read(&mut self, out: &mut [i16]) -> usize;
    /// Jump to `secs` from the start (false: this source cannot).
    fn seek(&mut self, _secs: u32) -> bool {
        false
    }
}

/// Shared between the screen and the sound thread.
pub struct StreamState {
    pub paused: AtomicBool,
    pub done: AtomicBool,
    pub stop: AtomicBool,
    /// output frames played (22050 per second of sound)
    pub frames: AtomicU64,
    /// 0..=8, 8 = full scale
    pub vol: AtomicU8,
    /// 0 = none, else seconds + 1 to jump to
    pub seek_to: AtomicU32,
}

impl StreamState {
    pub fn new() -> Arc<Self> {
        Arc::new(StreamState {
            paused: AtomicBool::new(false),
            done: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            frames: AtomicU64::new(0),
            vol: AtomicU8::new(6),
            seek_to: AtomicU32::new(0),
        })
    }
}

#[derive(Clone, Default, Debug)]
pub struct AudioInfo {
    pub title: String,
    pub artist: String,
    pub rate: u32,
    pub channels: u8,
    pub secs: Option<u32>,
    pub format: &'static str,
}

/// Linear resampler to 22050 Hz pulling mono input samples.
pub struct Lin {
    step: f64,
    pos: f64,
    a: i32,
    b: i32,
    primed: bool,
    ended: bool,
}

impl Lin {
    pub fn new(in_rate: u32) -> Self {
        Lin { step: in_rate.max(1) as f64 / OUT_RATE as f64, pos: 0.0, a: 0, b: 0, primed: false, ended: false }
    }
    pub fn reset(&mut self) {
        self.pos = 0.0;
        self.primed = false;
        self.ended = false;
    }
    pub fn pull(&mut self, mut next: impl FnMut() -> Option<i16>) -> Option<i16> {
        if !self.primed {
            self.a = next()? as i32;
            self.b = match next() {
                Some(v) => v as i32,
                None => {
                    self.ended = true;
                    self.a
                }
            };
            self.primed = true;
        }
        if self.ended && self.pos >= 1.0 {
            return None;
        }
        let v = self.a + ((self.b - self.a) as f64 * self.pos) as i32;
        self.pos += self.step;
        while self.pos >= 1.0 {
            if self.ended {
                break;
            }
            self.pos -= 1.0;
            self.a = self.b;
            match next() {
                Some(x) => self.b = x as i32,
                None => self.ended = true,
            }
        }
        Some(v as i16)
    }
}

// ------------------------------------------------------------------ WAV

pub struct WavSrc {
    r: BufReader<File>,
    ch: usize,
    bytes: usize,
    float: bool,
    data_start: u64,
    frames_total: u64,
    left: u64,
    rate: u32,
    lin: Lin,
}

struct WavFmt {
    tag: u16,
    ch: u16,
    rate: u32,
    bits: u16,
}

fn le16(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn le32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

impl WavSrc {
    pub fn open(path: &Path) -> Result<(WavSrc, AudioInfo), String> {
        let f = File::open(path).map_err(|e| e.to_string())?;
        let len = f.metadata().map_or(0, |m| m.len());
        let mut r = BufReader::new(f);
        let mut h = [0u8; 12];
        r.read_exact(&mut h).map_err(|_| "short file".to_string())?;
        if &h[..4] != b"RIFF" || &h[8..12] != b"WAVE" {
            return Err("not a WAV file".into());
        }
        let mut fmt: Option<WavFmt> = None;
        let mut pos = 12u64;
        let (mut data_start, mut data_len) = (0u64, 0u64);
        let mut title = String::new();
        let mut artist = String::new();
        while pos + 8 <= len {
            let mut ch = [0u8; 8];
            r.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
            if r.read_exact(&mut ch).is_err() {
                break;
            }
            let size = le32(&ch, 4) as u64;
            match &ch[..4] {
                b"fmt " => {
                    let mut b = vec![0u8; size.min(64) as usize];
                    r.read_exact(&mut b).map_err(|_| "bad fmt chunk".to_string())?;
                    if b.len() < 16 {
                        return Err("bad fmt chunk".into());
                    }
                    let mut tag = le16(&b, 0);
                    if tag == 0xFFFE && b.len() >= 26 {
                        tag = le16(&b, 24); // WAVE_FORMAT_EXTENSIBLE sub-format
                    }
                    fmt = Some(WavFmt { tag, ch: le16(&b, 2), rate: le32(&b, 4), bits: le16(&b, 14) });
                }
                b"data" => {
                    data_start = pos + 8;
                    data_len = if size == 0 || data_start + size > len { len.saturating_sub(data_start) } else { size };
                    break;
                }
                b"LIST" if size < 4096 => {
                    let mut b = vec![0u8; size as usize];
                    if r.read_exact(&mut b).is_ok() && b.starts_with(b"INFO") {
                        let mut i = 4;
                        while i + 8 <= b.len() {
                            let sz = le32(&b, i + 4) as usize;
                            let end = (i + 8 + sz).min(b.len());
                            let v = String::from_utf8_lossy(&b[i + 8..end]).trim_matches('\0').to_string();
                            match &b[i..i + 4] {
                                b"INAM" => title = v,
                                b"IART" => artist = v,
                                _ => {}
                            }
                            i += 8 + sz + (sz & 1);
                        }
                    }
                }
                _ => {}
            }
            pos += 8 + size + (size & 1);
        }
        let f = fmt.ok_or("no fmt chunk")?;
        if data_start == 0 {
            return Err("no audio data".into());
        }
        let float = f.tag == 3;
        if !(f.tag == 1 || float) {
            return Err(format!("WAV format {} not supported (PCM only)", f.tag));
        }
        if f.ch == 0 || f.rate == 0 || !matches!(f.bits, 8 | 16 | 24 | 32) {
            return Err(format!("{}-bit WAV not supported", f.bits));
        }
        let bytes = f.bits as usize / 8;
        let frame = bytes * f.ch as usize;
        let frames_total = data_len / frame as u64;
        r.seek(SeekFrom::Start(data_start)).map_err(|e| e.to_string())?;
        let info = AudioInfo {
            title,
            artist,
            rate: f.rate,
            channels: f.ch as u8,
            secs: Some((frames_total / f.rate as u64) as u32),
            format: "WAV",
        };
        Ok((WavSrc { r, ch: f.ch as usize, bytes, float, data_start, frames_total, left: frames_total, rate: f.rate, lin: Lin::new(f.rate) }, info))
    }
}

fn wav_next(r: &mut BufReader<File>, ch: usize, bytes: usize, float: bool, left: &mut u64) -> Option<i16> {
    if *left == 0 {
        return None;
    }
    let mut buf = [0u8; 4 * 8];
    let n = ch * bytes;
    if n > buf.len() || r.read_exact(&mut buf[..n]).is_err() {
        *left = 0;
        return None;
    }
    *left -= 1;
    let mut sum = 0i32;
    for c in 0..ch {
        let s = &buf[c * bytes..(c + 1) * bytes];
        sum += match (bytes, float) {
            (1, _) => (s[0] as i32 - 128) << 8,
            (2, _) => i16::from_le_bytes([s[0], s[1]]) as i32,
            (3, _) => i16::from_le_bytes([s[1], s[2]]) as i32,
            (4, true) => (f32::from_le_bytes([s[0], s[1], s[2], s[3]]).clamp(-1.0, 1.0) * 32767.0) as i32,
            _ => i16::from_le_bytes([s[2], s[3]]) as i32,
        };
    }
    Some((sum / ch as i32) as i16)
}

impl PcmSource for WavSrc {
    fn read(&mut self, out: &mut [i16]) -> usize {
        let (ch, bytes, float) = (self.ch, self.bytes, self.float);
        let mut n = 0;
        while n < out.len() {
            let r = &mut self.r;
            let left = &mut self.left;
            match self.lin.pull(|| wav_next(r, ch, bytes, float, left)) {
                Some(v) => {
                    out[n] = v;
                    n += 1;
                }
                None => break,
            }
        }
        n
    }
    fn seek(&mut self, secs: u32) -> bool {
        let f = (secs as u64 * self.rate as u64).min(self.frames_total);
        let at = self.data_start + f * (self.ch * self.bytes) as u64;
        if self.r.seek(SeekFrom::Start(at)).is_err() {
            return false;
        }
        self.left = self.frames_total - f;
        self.lin.reset();
        true
    }
}

// ------------------------------------------------------------------ MP3

const MP3_BUF: usize = 16 * 1024;

pub struct Mp3Src {
    f: File,
    dec: nanomp3::Decoder,
    buf: Vec<u8>,
    eof: bool,
    mono: Vec<i16>,
    at: usize,
    pcm: Vec<f32>,
    id3_end: u64,
    pub rate: u32,
    pub kbps: u32,
    lin: Lin,
    lin_rate: u32,
    pending_rate: Option<u32>,
    pub chans: u8,
}

fn synchsafe(b: &[u8]) -> usize {
    ((b[0] as usize & 0x7f) << 21) | ((b[1] as usize & 0x7f) << 14) | ((b[2] as usize & 0x7f) << 7) | (b[3] as usize & 0x7f)
}

/// Text frame content (ISO-8859-1, UTF-16 with BOM, UTF-8).
fn id3_text(b: &[u8]) -> String {
    if b.is_empty() {
        return String::new();
    }
    let t = &b[1..];
    let s = match b[0] {
        1 | 2 if t.len() >= 2 => {
            let (be, t) = if t.starts_with(&[0xFE, 0xFF]) { (true, &t[2..]) } else if t.starts_with(&[0xFF, 0xFE]) { (false, &t[2..]) } else { (b[0] == 2, t) };
            let u: Vec<u16> = t.chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
            String::from_utf16_lossy(&u)
        }
        3 => String::from_utf8_lossy(t).into_owned(),
        _ => t.iter().map(|&c| c as char).collect(),
    };
    s.trim_matches('\0').trim().to_string()
}

/// (title, artist, tag size incl. header) from an ID3v2 tag at the start.
pub fn id3v2(head: &[u8]) -> (String, String, usize) {
    if head.len() < 10 || !head.starts_with(b"ID3") {
        return (String::new(), String::new(), 0);
    }
    let size = synchsafe(&head[6..10]);
    let ver = head[3];
    let (mut title, mut artist) = (String::new(), String::new());
    let mut i = 10;
    let end = (10 + size).min(head.len());
    while i + 10 <= end {
        let id = &head[i..i + 4];
        if id[0] == 0 {
            break;
        }
        let sz = if ver == 4 { synchsafe(&head[i + 4..i + 8]) } else { u32::from_be_bytes([head[i + 4], head[i + 5], head[i + 6], head[i + 7]]) as usize };
        if i + 10 + sz > head.len() {
            break;
        }
        let body = &head[i + 10..i + 10 + sz];
        match id {
            b"TIT2" => title = id3_text(body),
            b"TPE1" => artist = id3_text(body),
            _ => {}
        }
        i += 10 + sz;
    }
    (title, artist, 10 + size)
}

impl Mp3Src {
    pub fn open(path: &Path) -> Result<(Mp3Src, AudioInfo), String> {
        let mut f = File::open(path).map_err(|e| e.to_string())?;
        let len = f.metadata().map_or(0, |m| m.len());
        let mut head = vec![0u8; 8192];
        let n = f.read(&mut head).map_err(|e| e.to_string())?;
        head.truncate(n);
        let (mut title, mut artist, skip) = id3v2(&head);
        if skip > head.len() {
            // a big tag (cover art): only the text frames at the front are read
        }
        if title.is_empty() && len > 128 {
            // ID3v1 at the end
            let mut t = [0u8; 128];
            if f.seek(SeekFrom::End(-128)).is_ok() && f.read_exact(&mut t).is_ok() && &t[..3] == b"TAG" {
                let s = |a: &[u8]| String::from_utf8_lossy(a).trim_matches(|c: char| c == '\0' || c == ' ').to_string();
                title = s(&t[3..33]);
                artist = s(&t[33..63]);
            }
        }
        f.seek(SeekFrom::Start(skip as u64)).map_err(|e| e.to_string())?;
        let mut s = Mp3Src { f, dec: nanomp3::Decoder::new(), buf: Vec::new(), eof: false, mono: Vec::new(), at: 0, pcm: vec![0.0; nanomp3::MAX_SAMPLES_PER_FRAME], id3_end: skip as u64, rate: 0, kbps: 0, lin: Lin::new(OUT_RATE), lin_rate: 0, pending_rate: None, chans: 0 };
        // decode the first frame to learn the rate and bitrate
        if !s.more() {
            return Err("no MP3 audio found".into());
        }
        s.at = 0;
        let secs = if s.kbps > 0 { Some(((len.saturating_sub(skip as u64)) * 8 / (s.kbps as u64 * 1000)) as u32) } else { None };
        let info = AudioInfo { title, artist, rate: s.rate, channels: s.chans, secs, format: "MP3" };
        Ok((s, info))
    }

    /// Decode one more frame into `mono`; false at the end.
    fn more(&mut self) -> bool {
        loop {
            if self.buf.len() < MP3_BUF && !self.eof {
                let mut chunk = vec![0u8; MP3_BUF * 2 - self.buf.len()];
                let n = self.f.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    self.eof = true;
                } else {
                    self.buf.extend_from_slice(&chunk[..n]);
                }
            }
            if self.buf.is_empty() {
                return false;
            }
            let (used, info) = self.dec.decode(&self.buf, &mut self.pcm);
            let used = used.min(self.buf.len());
            self.buf.drain(..used);
            if let Some(i) = info {
                let ch = i.channels.num() as usize;
                self.mono.clear();
                self.at = 0;
                for k in 0..i.samples_produced {
                    let mut sum = 0.0f32;
                    for c in 0..ch {
                        sum += self.pcm[k * ch + c];
                    }
                    self.mono.push(((sum / ch as f32) * 32767.0).clamp(-32768.0, 32767.0) as i16);
                }
                self.chans = ch as u8;
                self.rate = i.sample_rate;
                self.kbps = i.bitrate;
                if self.lin_rate != i.sample_rate {
                    self.pending_rate = Some(i.sample_rate);
                    self.lin_rate = i.sample_rate;
                }
                return true;
            }
            if used == 0 {
                if self.eof {
                    self.buf.clear();
                    return false;
                }
                // no sync in what we hold: drop a byte and go on
                self.buf.remove(0);
            }
        }
    }
}

impl PcmSource for Mp3Src {
    fn read(&mut self, out: &mut [i16]) -> usize {
        let mut n = 0;
        while n < out.len() {
            if let Some(r) = self.pending_rate.take() {
                self.lin = Lin::new(r);
            }
            let mut lin = std::mem::replace(&mut self.lin, Lin::new(OUT_RATE));
            let v = lin.pull(|| loop {
                if self.at < self.mono.len() {
                    let v = self.mono[self.at];
                    self.at += 1;
                    return Some(v);
                }
                if !self.more() {
                    return None;
                }
            });
            if self.pending_rate.is_none() {
                self.lin = lin;
            }
            match v {
                Some(v) => {
                    out[n] = v;
                    n += 1;
                }
                None => break,
            }
        }
        n
    }
    fn seek(&mut self, secs: u32) -> bool {
        if self.kbps == 0 {
            return false;
        }
        let at = self.id3_end + secs as u64 * self.kbps as u64 * 125;
        if self.f.seek(SeekFrom::Start(at)).is_err() {
            return false;
        }
        self.buf.clear();
        self.eof = false;
        self.mono.clear();
        self.at = 0;
        self.dec = nanomp3::Decoder::new();
        self.lin.reset();
        true
    }
}

/// Open an audio file for playing: its decoder and what it says about itself.
pub fn open(path: &Path, kind_is_mp3: bool) -> Result<(Box<dyn PcmSource>, AudioInfo), String> {
    if kind_is_mp3 {
        let (s, i) = Mp3Src::open(path)?;
        Ok((Box::new(s), i))
    } else {
        let (s, i) = WavSrc::open(path)?;
        Ok((Box::new(s), i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_wav(path: &Path, rate: u32, ch: u16, secs: f64) {
        let n = (rate as f64 * secs) as usize;
        let mut d = Vec::new();
        for i in 0..n {
            let v = ((i as f64 * 440.0 * std::f64::consts::TAU / rate as f64).sin() * 12000.0) as i16;
            for _ in 0..ch {
                d.extend_from_slice(&v.to_le_bytes());
            }
        }
        let mut h = Vec::new();
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + d.len() as u32).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&ch.to_le_bytes());
        h.extend_from_slice(&rate.to_le_bytes());
        h.extend_from_slice(&(rate * ch as u32 * 2).to_le_bytes());
        h.extend_from_slice(&(ch * 2).to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&(d.len() as u32).to_le_bytes());
        h.extend_from_slice(&d);
        std::fs::write(path, h).unwrap();
    }

    #[test]
    fn wav_44k_stereo_becomes_22k_mono_of_the_same_length() {
        let p = std::env::temp_dir().join(format!("wtui-pcm-{}.wav", std::process::id()));
        write_wav(&p, 44100, 2, 1.0);
        let (mut s, info) = WavSrc::open(&p).unwrap();
        assert_eq!(info.secs, Some(1));
        let mut total = 0;
        let mut peak = 0i16;
        let mut buf = [0i16; 1000];
        loop {
            let n = s.read(&mut buf);
            if n == 0 {
                break;
            }
            total += n;
            peak = peak.max(buf[..n].iter().copied().max().unwrap());
        }
        assert!((total as i64 - 22050).abs() < 4, "{total}");
        assert!(peak > 10000);
        assert!(s.seek(0));
        assert!(s.read(&mut buf) > 0);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn upsampling_8k_gives_more_samples() {
        let p = std::env::temp_dir().join(format!("wtui-pcm8-{}.wav", std::process::id()));
        write_wav(&p, 8000, 1, 0.5);
        let (mut s, _) = WavSrc::open(&p).unwrap();
        let mut v = vec![0i16; 20000];
        let n = s.read(&mut v);
        assert!((n as i64 - 11025).abs() < 4, "{n}");
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn id3_title_is_read() {
        let mut t = Vec::new();
        let body = [&[3u8][..], b"Song"].concat();
        t.extend_from_slice(b"TIT2");
        t.extend_from_slice(&(body.len() as u32).to_be_bytes());
        t.extend_from_slice(&[0, 0]);
        t.extend_from_slice(&body);
        let mut tag = b"ID3\x03\x00\x00".to_vec();
        let n = t.len();
        tag.extend_from_slice(&[0, 0, (n >> 7) as u8 & 0x7f, n as u8 & 0x7f]);
        tag.extend_from_slice(&t);
        assert_eq!(id3v2(&tag).0, "Song");
    }
}
