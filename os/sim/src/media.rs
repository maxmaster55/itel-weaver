//! Host decoders for the simulator. The phone uses the same shell but
//! supplies its own platform decoders once MOCOR storage/audio is wired.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use wp_shell::{MediaInfo, MediaState, Picture};

const TOOL_ERROR: &str =
    "Could not decode this file. The decoder may be unavailable, or the file is unsupported or damaged.";

fn ffmpeg() -> Command {
    let mut c = Command::new("ffmpeg");
    c.args([
        "-v",
        "error",
        "-nostdin",
        "-threads",
        "1",
        "-filter_threads",
        "1",
        "-max_alloc",
        "33554432",
        "-protocol_whitelist",
        "file,pipe",
    ]);
    c
}

/// Collect only bounded output, with a deadline; close/reap failed tools.
fn output(mut c: Command, limit: usize) -> Result<Vec<u8>, &'static str> {
    let mut child =
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| TOOL_ERROR)?;
    let stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut b = Vec::new();
        stdout.take(limit as u64 + 1).read_to_end(&mut b).map(|_| b)
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let b = reader.join().map_err(|_| TOOL_ERROR)?.map_err(|_| TOOL_ERROR)?;
    if b.len() > limit {
        return Err("Decoded file exceeds the preview memory limit.");
    }
    if !status.is_some_and(|s| s.success()) {
        return Err(TOOL_ERROR);
    }
    Ok(b)
}

/// A bounded queue isolates the simulator from decoder stalls. A decoder
/// owns its child process, and killing/reaping it also closes stdout.
pub struct Decoder {
    child: Child,
    blocks: Receiver<Vec<u8>>,
    first: Option<Vec<u8>>,
}

impl Decoder {
    fn spawn(mut command: Command, block_bytes: usize) -> Result<Self, &'static str> {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| TOOL_ERROR)?;
        let mut stdout = child.stdout.take().unwrap();
        let (send, blocks) = mpsc::sync_channel(2);
        std::thread::spawn(move || loop {
            let mut b = vec![0; block_bytes];
            let mut used = 0;
            while used < b.len() {
                match stdout.read(&mut b[used..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => used += n,
                }
            }
            if used == 0 {
                break;
            }
            b.truncate(used);
            if send.send(b).is_err() || used < block_bytes {
                break;
            }
        });
        let mut decoder = Self { child, blocks, first: None };
        decoder.first = Some(decoder.block().ok_or("This media stream could not be decoded.")?);
        Ok(decoder)
    }

    pub fn audio(path: &Path, at: u32) -> Result<Self, &'static str> {
        let mut c = ffmpeg();
        c.args(["-ss", &format!("{:.3}", at as f64 / 1000.0), "-i"])
            .arg(path)
            .args(["-map", "0:a:0", "-vn", "-ac", "1", "-ar", "22050", "-f", "s16le", "pipe:1"]);
        Self::spawn(c, 8192)
    }

    fn video(path: &Path, at: u32) -> Result<Self, &'static str> {
        let mut c = ffmpeg();
        c.args(["-ss", &format!("{:.3}", at as f64 / 1000.0), "-i"]).arg(path).args([
            "-map",
            "0:v:0",
            "-an",
            "-vf",
            "fps=10,scale=240:200:force_original_aspect_ratio=decrease,pad=240:200:(ow-iw)/2:(oh-ih)/2",
            "-pix_fmt",
            "rgb565le",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        Self::spawn(c, 240 * 200 * 2)
    }

    pub fn block(&mut self) -> Option<Vec<u8>> {
        self.first.take().or_else(|| self.blocks.recv_timeout(Duration::from_secs(5)).ok())
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn image(path: &Path) -> Result<Picture, &'static str> {
    let mut c = ffmpeg();
    c.arg("-i").arg(path).args([
        "-vf",
        "scale=w='min(1024,iw)':h='min(1024,ih)':force_original_aspect_ratio=decrease",
        "-frames:v",
        "1",
        "-f",
        "image2pipe",
        "-c:v",
        "ppm",
        "pipe:1",
    ]);
    ppm(&output(c, 1024 * 1024 * 3 + 1024)?)
}

fn ppm(b: &[u8]) -> Result<Picture, &'static str> {
    let mut i = 0;
    let mut token = || -> Option<&[u8]> {
        loop {
            while b.get(i).is_some_and(u8::is_ascii_whitespace) {
                i += 1;
            }
            if b.get(i) == Some(&b'#') {
                while b.get(i).is_some_and(|&c| c != b'\n') {
                    i += 1;
                }
            } else {
                break;
            }
        }
        let start = i;
        while b.get(i).is_some_and(|c| !c.is_ascii_whitespace()) {
            i += 1;
        }
        b.get(start..i).filter(|s| !s.is_empty())
    };
    if token() != Some(b"P6") {
        return Err("Invalid decoded image.");
    }
    let mut number = || token().and_then(|b| std::str::from_utf8(b).ok()).and_then(|s| s.parse::<u32>().ok());
    let w = number().ok_or("Invalid image width.")?;
    let h = number().ok_or("Invalid image height.")?;
    if number() != Some(255) || w == 0 || h == 0 || w > 1024 || h > 1024 {
        return Err("Image is too large or unsupported.");
    }
    if !b.get(i).is_some_and(u8::is_ascii_whitespace) {
        return Err("Invalid image separator.");
    }
    i += 1;
    let len = w as usize * h as usize * 3;
    let raw = b.get(i..i + len).ok_or("Truncated decoded image.")?;
    Ok(Picture {
        width: w,
        height: h,
        pixels: raw.chunks_exact(3).map(|c| wp_living::fb::rgb565([c[0], c[1], c[2]])).collect(),
    })
}

pub fn pdf(path: &Path) -> Result<String, &'static str> {
    let mut c = Command::new("pdftotext");
    c.args(["-f", "1", "-l", "50", "-layout", "-enc", "UTF-8"]).arg(path).arg("-");
    let b = output(c, wp_shell::file::TEXT_LIMIT)?;
    let text = String::from_utf8_lossy(&b);
    if text.trim().is_empty() {
        return Err("This PDF has no extractable text. Scanned pages need OCR.");
    }
    Ok(format!("PDF text preview (first 50 pages)\n\n{}", text.replace('\u{c}', "\n\n")))
}

pub fn document(path: &Path) -> Result<String, &'static str> {
    let mut c = Command::new("bsdtar");
    c.arg("-tf").arg(path);
    let bytes = output(c, 128 * 1024)?;
    let listing = String::from_utf8_lossy(&bytes);
    let mut entries: Vec<&str> = listing
        .lines()
        .filter(|name| {
            *name == "word/document.xml"
                || *name == "content.xml"
                || *name == "xl/sharedStrings.xml"
                || (name.starts_with("ppt/slides/slide") && name.ends_with(".xml"))
                || name.ends_with(".xhtml")
                || name.ends_with(".html")
                || name.ends_with(".htm")
        })
        .collect();
    if entries.is_empty() {
        return Err("No readable document text found. Legacy Office and encrypted files are not supported.");
    }
    entries.sort_unstable();
    let mut text = String::from(
        "Document text preview\nFormatting, images and layout are omitted. E-book sections are listed by filename.\n\n",
    );
    for name in entries.iter().take(32) {
        let mut c = Command::new("bsdtar");
        c.arg("-xOf").arg(path).arg("--").arg(name);
        let xml = output(c, wp_shell::file::TEXT_LIMIT.saturating_sub(text.len()))?;
        text.push_str(&wp_shell::file::html_text(&String::from_utf8_lossy(&xml)));
        text.push_str("\n\n");
    }
    if entries.len() > 32 {
        text.push_str("First 32 sections shown.\n");
    }
    Ok(text)
}

pub struct Media {
    pub info: MediaInfo,
    pub path: PathBuf,
    pub has_audio: bool,
    video: Option<Decoder>,
    at: u32,
    position: u32,
    paused: bool,
    next_frame: u32,
}

impl Media {
    pub fn open(path: PathBuf, video: bool, now: u32) -> Result<Self, &'static str> {
        let mut c = Command::new("ffprobe");
        c.args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-show_entries",
            "format=duration:stream=codec_type",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(&path);
        let b = output(c, 65536)?;
        let t = String::from_utf8_lossy(&b);
        let has_audio = t.lines().any(|s| s == "codec_type=audio");
        let has_video = t.lines().any(|s| s == "codec_type=video");
        if (video && !has_video) || (!video && !has_audio) {
            return Err("No playable stream in this file. MIDI synthesis is not in this build.");
        }
        let duration = t
            .lines()
            .find_map(|s| s.strip_prefix("duration=")?.parse::<f64>().ok())
            .filter(|s| s.is_finite() && *s > 0.0 && *s <= 86400.0)
            .ok_or("Could not determine this file's duration.")?;
        let info = MediaInfo { duration_ms: (duration * 1000.0).max(1.0) as u32, video };
        let decoder = if video { Some(Decoder::video(&path, 0)?) } else { None };
        Ok(Self { info, path, has_audio, video: decoder, at: now, position: 0, paused: true, next_frame: 0 })
    }
    pub fn state(&self, now: u32) -> MediaState {
        let position_ms = self
            .position
            .saturating_add(if self.paused { 0 } else { now.wrapping_sub(self.at) })
            .min(self.info.duration_ms);
        let ended = position_ms >= self.info.duration_ms;
        MediaState { active: true, position_ms, paused: self.paused || ended, ended }
    }
    pub fn pause(&mut self, paused: bool, now: u32) {
        self.position = self.state(now).position_ms;
        self.at = now;
        self.paused = paused;
    }
    pub fn seek(&mut self, position: u32, now: u32) -> Result<(), &'static str> {
        let paused = self.state(now).paused;
        let position = position.min(self.info.duration_ms.saturating_sub(1));
        let decoder = if self.info.video { Some(Decoder::video(&self.path, position)?) } else { None };
        self.video = decoder;
        self.position = position;
        self.next_frame = position;
        self.at = now;
        self.paused = paused;
        Ok(())
    }
    pub fn frame(&mut self, now: u32) -> Option<Picture> {
        let position = self.state(now).position_ms;
        let video = self.video.as_mut()?;
        let mut frame = None;
        while self.next_frame <= position {
            self.next_frame = self.next_frame.saturating_add(100);
            match video.block().filter(|b| b.len() == 240 * 200 * 2) {
                Some(raw) => {
                    frame = Some(Picture {
                        width: 240,
                        height: 200,
                        pixels: raw.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect(),
                    })
                }
                None => {
                    self.video = None;
                    break;
                }
            }
        }
        frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ppm_keeps_whitespace_valued_pixels_and_rejects_large_dimensions() {
        let p = ppm(b"P6\n# comment\n1 1\n255\n\x20\x0a\xff").unwrap();
        assert_eq!(p.pixels, [wp_living::fb::rgb565([32, 10, 255])]);
        assert!(ppm(b"P6\n9999999 1\n255\n").is_err());
        assert!(ppm(b"P6\n1 1\n255\n\0").is_err());
    }

    #[test]
    #[ignore = "requires pinned decoder tools and tests/make-files.py fixtures"]
    fn real_file_decoders_seek_pause_and_reject_damage() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/file-fixtures");
        for name in ["07-image.png", "08-photo.jpg", "09-animation.gif", "10-bitmap.bmp", "11-icon.webp"] {
            let p = image(&root.join(name)).unwrap();
            assert_eq!(p.pixels.len(), p.width as usize * p.height as usize);
            assert!(p.pixels.iter().any(|&p| p != 0));
        }
        assert!(image(&root.join("25-broken.png")).is_err());
        assert!(pdf(&root.join("20-document.pdf")).unwrap().contains("WeaverOS PDF text preview"));
        assert!(document(&root.join("21-document.docx")).unwrap().contains("Word document preview"));
        assert!(document(&root.join("22-book.epub")).unwrap().contains("Chapter one"));
        for name in ["12-sound.wav", "13-song.mp3", "14-song.flac", "15-song.ogg", "16-song.m4a"] {
            let path = root.join(name);
            let mut m = Media::open(path.clone(), false, 0).unwrap();
            assert!(m.state(1000).paused);
            assert_eq!(m.state(1000).position_ms, 0);
            m.pause(false, 1000);
            assert_eq!(m.state(2000).position_ms, 1000);
            m.pause(true, 2000);
            assert_eq!(m.state(6000).position_ms, 1000);
            m.seek(5000, 6000).unwrap();
            assert_eq!(m.state(7000).position_ms, 5000);
            let mut d = Decoder::audio(&path, 5000).unwrap();
            assert!(d.block().unwrap().iter().any(|&b| b != 0));
        }
        for name in ["17-movie.mp4", "18-movie.avi", "19-movie.3gp"] {
            let mut m = Media::open(root.join(name), true, 0).unwrap();
            let first = m.frame(0).unwrap();
            m.pause(false, 0);
            let second = m.frame(1200).unwrap();
            assert_ne!(first.pixels, second.pixels);
            m.seek(5000, 1200).unwrap();
            assert!(m.frame(1200).is_some());
            assert!(m.state(20000).ended);
        }
    }
}
