//! YouTube live streaming player & offline MP3 downloader.
//!
//! Supports three modes:
//! 1. **Live Video + Audio (`Mode::Video`)**: connects to `{relay}/video?id=...&q=edge|wifi&start=...`,
//!    demuxes the lightweight `WYT1` packet stream (interleaved MP3 audio + JPEG video frames),
//!    decodes MP3 to `crate::media::PcmOut` (`audio::CALL_GATE`-safe ALSA PCM) and decodes JPEG
//!    video frames into RGB565 for direct LCD blitting synced to audio playback.
//! 2. **Live Audio-Only (`Mode::Audio`)**: connects to `{relay}/audio?id=...&q=edge|wifi&start=...`,
//!    decodes mono 22050 Hz MP3 (~2-3 KB/s on EDGE!) directly to `PcmOut`. Keeps playing in the
//!    background when the YouTube screen is closed!
//! 3. **Offline Download (`/sdcard/YouTube/<title> [<id>].mp3`)**: downloads the MP3 with progress
//!    and plays locally through `crate::media::play_list(...)`.

use crate::apps::fview::image::decode_jpeg;
use crate::media::{self, PcmOut, OUT_RATE};
use crate::net;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const OFFLINE_DIR: &str = "/sdcard/YouTube";
/// A stream paused this long is stopped, so the app process can exit (a
/// paused session would otherwise keep it in the background forever).
const PAUSE_LIMIT: Duration = Duration::from_secs(10 * 60);
/// With a legacy relay (no end marker) a close this near the known duration
/// is taken as the end of the track; earlier, it is a cut and is resumed.
const END_SLACK_S: u64 = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayMode {
    Video,
    Audio,
}

#[derive(Clone)]
pub struct VideoFrame {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u16>,
    pub pts_ms: u32,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub active: bool,
    pub paused: bool,
    pub buffering: bool,
    pub video_id: String,
    pub title: String,
    pub mode: PlayMode,
    pub quality: String,
    pub pos_ms: u64,
    pub dur_s: u32,
    pub kb_recv: u64,
    pub frames: u32,
    pub ended: bool,
    pub error: Option<String>,
}

impl Default for Status {
    fn default() -> Self {
        Status {
            active: false,
            paused: false,
            buffering: false,
            video_id: String::new(),
            title: String::new(),
            mode: PlayMode::Audio,
            quality: String::new(),
            pos_ms: 0,
            dur_s: 0,
            kb_recv: 0,
            frames: 0,
            ended: false,
            error: None,
        }
    }
}

struct Session {
    gen: u32,
    relay: String,
    video_id: String,
    title: String,
    mode: PlayMode,
    quality: String,
    dur_s: u32,
    host: bool,
    active: bool,
    paused: bool,
    /// when `paused` was set (background() ends a long pause)
    paused_at: Option<Instant>,
    buffering: bool,
    ended: bool,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
    frame: Option<VideoFrame>,
    frame_seq: u32,
}

impl Default for Session {
    fn default() -> Self {
        Session {
            gen: 0,
            relay: String::new(),
            video_id: String::new(),
            title: String::new(),
            mode: PlayMode::Audio,
            quality: String::new(),
            dur_s: 0,
            host: false,
            active: false,
            paused: false,
            paused_at: None,
            buffering: false,
            ended: false,
            error: None,
            cancel: Arc::new(AtomicBool::new(false)),
            frame: None,
            frame_seq: 0,
        }
    }
}

static STATE: Mutex<Option<Session>> = Mutex::new(None);
static POS_MS: AtomicU64 = AtomicU64::new(0);
static BYTES_RECV: AtomicU64 = AtomicU64::new(0);
static FRAMES_DEC: AtomicU32 = AtomicU32::new(0);

fn lock() -> std::sync::MutexGuard<'static, Option<Session>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn status() -> Status {
    let g = lock();
    let Some(s) = g.as_ref() else { return Status::default() };
    Status {
        active: s.active,
        paused: s.paused,
        buffering: s.buffering,
        video_id: s.video_id.clone(),
        title: s.title.clone(),
        mode: s.mode,
        quality: s.quality.clone(),
        pos_ms: POS_MS.load(Ordering::Relaxed),
        dur_s: s.dur_s,
        kb_recv: BYTES_RECV.load(Ordering::Relaxed) / 1024,
        frames: FRAMES_DEC.load(Ordering::Relaxed),
        ended: s.ended,
        error: s.error.clone(),
    }
}

/// Latest decoded video frame (returns `(seq, frame)` only when `seq != last_seq` to avoid copying every tick).
pub fn take_frame(last_seq: u32) -> Option<(u32, VideoFrame)> {
    let g = lock();
    let s = g.as_ref()?;
    if s.frame_seq == last_seq {
        return None;
    }
    Some((s.frame_seq, s.frame.clone()?))
}

/// Background hook for `apps::card::YOUTUBE`: keeps process alive while either
/// live YouTube streaming OR offline downloaded MP3 playback (`crate::media`) is active!
pub fn background(cx: &mut crate::app::Cx, shown: bool) -> Option<crate::apps::card::Bg> {
    let stale = lock().as_ref().is_some_and(|s| s.active && s.paused && s.paused_at.is_some_and(|t| t.elapsed() >= PAUSE_LIMIT));
    if stale {
        stop();
    }
    let st = status();
    if st.active {
        let on = !st.paused;
        let label = format!("YouTube · {} · {}", if st.title.is_empty() { &st.video_id } else { &st.title }, if on { "playing" } else { "paused" });
        return Some(crate::apps::card::Bg { label, playing: Some(on) });
    }
    media::background(cx, shown)
}

/// Start streaming a video or audio track from `start_s` seconds.
pub fn start(relay: String, video_id: String, title: String, dur_s: u32, mode: PlayMode, quality: String, start_s: u32, host: bool) {
    // Stop offline media player if running so it releases ALSA PCM
    media::stop();
    let (gen, cancel) = {
        let mut g = lock();
        let s = g.get_or_insert_with(Session::default);
        s.cancel.store(true, Ordering::Relaxed);
        s.gen = s.gen.wrapping_add(1);
        s.relay = relay.clone();
        s.video_id = video_id.clone();
        s.title = title.clone();
        s.mode = mode;
        s.quality = quality.clone();
        s.dur_s = dur_s;
        s.host = host;
        s.active = true;
        s.paused = false;
        s.paused_at = None;
        s.buffering = true;
        s.ended = false;
        s.error = None;
        s.frame = None;
        s.frame_seq = s.frame_seq.wrapping_add(1);
        s.cancel = Arc::new(AtomicBool::new(false));
        (s.gen, s.cancel.clone())
    };
    POS_MS.store(start_s as u64 * 1000, Ordering::Relaxed);
    BYTES_RECV.store(0, Ordering::Relaxed);
    FRAMES_DEC.store(0, Ordering::Relaxed);

    let _ = std::thread::Builder::new().name("yt-play".into()).stack_size(512 * 1024).spawn(move || {
        let res = match mode {
            PlayMode::Video => run_video_stream(gen, &relay, &video_id, &quality, start_s, host, &cancel),
            PlayMode::Audio => run_audio_stream(gen, &relay, &video_id, &quality, start_s, host, &cancel),
        };
        let mut g = lock();
        if let Some(s) = g.as_mut() {
            if s.gen == gen {
                s.buffering = false;
                match res {
                    Ok(Fin::Ended) => {
                        if !s.paused && !cancel.load(Ordering::Relaxed) {
                            s.active = false;
                            s.ended = true;
                        }
                    }
                    // paused, not ended: the Watch screen must not autoplay
                    // the next video during a call; Play resumes at POS_MS
                    Ok(Fin::Call) => {
                        if !cancel.load(Ordering::Relaxed) && !s.paused {
                            s.paused = true;
                            s.paused_at = Some(Instant::now());
                        }
                    }
                    Ok(Fin::Cancelled) => {}
                    Err(e) => {
                        if !cancel.load(Ordering::Relaxed) {
                            s.error = Some(e);
                            s.active = false;
                        }
                    }
                }
            }
        }
    });
}

/// Pause (closes PCM & stops network cleanly, remembering `pos_ms`) or resume from `pos_ms`!
pub fn toggle_pause() {
    let resume = {
        let mut g = lock();
        let Some(s) = g.as_mut() else { return };
        if !s.active {
            return;
        }
        if !s.paused {
            s.paused = true;
            s.paused_at = Some(Instant::now());
            s.buffering = false;
            s.cancel.store(true, Ordering::Relaxed);
            None
        } else {
            Some((s.relay.clone(), s.video_id.clone(), s.title.clone(), s.dur_s, s.mode, s.quality.clone(), (POS_MS.load(Ordering::Relaxed) / 1000) as u32, s.host))
        }
    };
    if let Some((relay, id, title, dur, mode, q, start_s, host)) = resume {
        start(relay, id, title, dur, mode, q, start_s, host);
    }
}

/// Seek relative to current playback position (reconnects relay at new `start_s`).
pub fn seek_by(delta_s: i32) {
    let job = {
        let g = lock();
        let Some(s) = g.as_ref() else { return };
        if !s.active {
            return;
        }
        let cur = (POS_MS.load(Ordering::Relaxed) / 1000) as i32;
        let mut to = (cur + delta_s).max(0) as u32;
        if s.dur_s > 0 {
            to = to.min(s.dur_s.saturating_sub(1));
        }
        (s.relay.clone(), s.video_id.clone(), s.title.clone(), s.dur_s, s.mode, s.quality.clone(), to, s.host)
    };
    start(job.0, job.1, job.2, job.3, job.4, job.5, job.6, job.7);
}

pub fn stop() {
    let mut g = lock();
    if let Some(s) = g.as_mut() {
        s.cancel.store(true, Ordering::Relaxed);
        s.gen = s.gen.wrapping_add(1);
        s.active = false;
        s.paused = false;
        s.paused_at = None;
        s.buffering = false;
        s.ended = false;
        s.frame = None;
    }
}

// ---------------------------------------------------------------- MP3 & WYT1 streaming decoders

struct Mp3Pcm {
    dec: nanomp3::Decoder,
    buf: Vec<u8>,
    pcm: Option<PcmOut>,
    host: bool,
    samples_played: u64,
    start_ms: u64,
}

impl Mp3Pcm {
    fn new(start_s: u32, host: bool) -> Self {
        Mp3Pcm {
            dec: nanomp3::Decoder::new(),
            buf: Vec::with_capacity(8192),
            pcm: None,
            host,
            samples_played: 0,
            start_ms: start_s as u64 * 1000,
        }
    }

    fn feed(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.buf.extend_from_slice(bytes);
        let mut out_raw = [0f32; nanomp3::MAX_SAMPLES_PER_FRAME];
        let mut mono = Vec::with_capacity(2048);
        while self.buf.len() >= 1024 {
            // Obey phone call gate immediately!
            if crate::audio::CALL_GATE.on() {
                self.pcm = None;
                return Err("Paused for call".into());
            }
            let (consumed, info) = self.dec.decode(&self.buf, &mut out_raw);
            if consumed == 0 {
                break;
            }
            self.buf.drain(..consumed);
            let Ok(info) = info else { continue };
            let ch = match info.channels {
                nanomp3::Channels::Mono => 1usize,
                nanomp3::Channels::Stereo => 2usize,
            };
            let src_rate = info.sample_rate.max(8000);
            let frames = info.samples_produced;
            if frames == 0 {
                continue;
            }
            mono.clear();
            for i in 0..frames {
                let mut sum = 0.0f32;
                for c in 0..ch {
                    sum += out_raw[i * ch + c];
                }
                let s = ((sum / ch as f32).clamp(-1.0, 1.0) * 32767.0) as i16;
                mono.push(s);
            }
            // Resample linearly to OUT_RATE (22050 Hz) if needed
            let out_pcm: Vec<i16> = if src_rate == OUT_RATE {
                mono.clone()
            } else {
                let out_len = ((mono.len() as u64 * OUT_RATE as u64) / src_rate as u64).max(1) as usize;
                let mut res = Vec::with_capacity(out_len);
                for oi in 0..out_len {
                    let pos = (oi as u64 * ((mono.len() as u64) << 16)) / out_len as u64;
                    let idx = (pos >> 16) as usize;
                    let frac = (pos & 0xffff) as i32;
                    let a = mono[idx.min(mono.len() - 1)] as i32;
                    let b = mono[(idx + 1).min(mono.len() - 1)] as i32;
                    res.push((a + (((b - a) * frac) >> 16)) as i16);
                }
                res
            };
            if self.pcm.is_none() {
                self.pcm = Some(PcmOut::open(self.host)?);
            }
            if let Some(p) = self.pcm.as_mut() {
                p.write(&out_pcm)?;
            }
            self.samples_played += out_pcm.len() as u64;
            let played_ms = self.samples_played * 1000 / OUT_RATE as u64;
            POS_MS.store(self.start_ms + played_ms, Ordering::Relaxed);
        }
        Ok(())
    }
}

/// How a stream thread finished without an error.
enum Fin {
    /// the track played to its end
    Ended,
    /// stop, pause, seek or a newer start: the caller already set the state
    Cancelled,
    /// a phone call took the audio: pause (never `ended`)
    Call,
}

/// Why the stream thread should stop now, if it should.
fn interrupted(cancel: &AtomicBool) -> Option<Fin> {
    if cancel.load(Ordering::Relaxed) {
        Some(Fin::Cancelled)
    } else if crate::audio::CALL_GATE.on() {
        Some(Fin::Call)
    } else {
        None
    }
}

/// Did a relay response that ended without an error finish the track?
/// `marker`: the stream's own end packet (WYT1 `Eof`) was seen.
fn reached_end(gen: u32, end: net::StreamEnd, marker: bool) -> bool {
    match end {
        net::StreamEnd::Framed => true,
        net::StreamEnd::Stopped => marker,
        // a relay without chunking: a close is the end or a dropped tunnel;
        // trust it only near the known duration (unknown: as before, the end)
        net::StreamEnd::Unframed => {
            let dur = lock().as_ref().filter(|s| s.gen == gen).map_or(0, |s| s.dur_s as u64);
            marker || dur == 0 || POS_MS.load(Ordering::Relaxed) / 1000 + END_SLACK_S >= dur
        }
    }
}

/// A failed or cut relay stream: wait, then resume where playback is. Err
/// (with `why`) after three tries in a row that did not advance playback.
fn resume_after(gen: u32, cur_start: &mut u32, fails: &mut u32, why: String) -> Result<(), String> {
    let pos = (POS_MS.load(Ordering::Relaxed) / 1000) as u32;
    if pos > *cur_start {
        *fails = 0;
    }
    *fails += 1;
    if *fails >= 3 {
        return Err(why);
    }
    *cur_start = pos;
    if let Some(s) = lock().as_mut() {
        if s.gen == gen {
            s.buffering = true;
        }
    }
    std::thread::sleep(Duration::from_millis(1200));
    Ok(())
}

fn run_audio_stream(gen: u32, relay: &str, id: &str, quality: &str, start_s: u32, host: bool, cancel: &AtomicBool) -> Result<Fin, String> {
    if relay.is_empty() {
        return Err("No yt-relay configured".into());
    }
    let (mut cur_start, mut fails) = (start_s, 0);
    loop {
        if let Some(f) = interrupted(cancel) {
            return Ok(f);
        }
        let url = format!("{}/audio?id={}&q={}&start={cur_start}", relay.trim_end_matches('/'), net::url_encode(id), quality);
        let mut player = Mp3Pcm::new(cur_start, host);
        let mut err: Option<String> = None;
        let mut err_body = Vec::new();
        let mut got_audio = false;
        let res = net::stream_get(&url, &[], Some(cancel), &mut |head, chunk| {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            if head.code >= 400 {
                if err_body.len() < 4096 {
                    err_body.extend_from_slice(chunk);
                }
                if err.is_none() {
                    err = Some(format!("Relay HTTP {}", head.code));
                }
                return err_body.len() < 4096;
            }
            if chunk.is_empty() {
                return !crate::audio::CALL_GATE.on();
            }
            BYTES_RECV.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            if !got_audio {
                got_audio = true;
                if let Some(s) = lock().as_mut() {
                    if s.gen == gen {
                        s.buffering = false;
                    }
                }
            }
            if let Err(e) = player.feed(chunk) {
                err = Some(e);
                return false;
            }
            true
        });
        // a call stops the sink (and fails `feed`): a pause, not an end or error
        if let Some(f) = interrupted(cancel) {
            return Ok(f);
        }
        if !err_body.is_empty() {
            let s = String::from_utf8_lossy(&err_body);
            if let Some(msg) = net::json_str(&s, "error") {
                return Err(msg);
            }
        }
        if let Some(e) = err {
            return Err(e);
        }
        let why = match res {
            Ok((_, end)) if reached_end(gen, end, false) => return Ok(Fin::Ended),
            Ok(_) => "The stream was cut".to_string(),
            Err(e) => e.msg,
        };
        resume_after(gen, &mut cur_start, &mut fails, why)?;
    }
}

/// WYT1 packet demuxer state (tested directly in unit tests!).
pub struct WytDemux {
    buf: Vec<u8>,
    pub header_ok: bool,
    pub width: u16,
    pub height: u16,
    pub fps_x10: u16,
    pub dur_s: u32,
}

#[derive(Debug, PartialEq)]
pub enum WytPacket {
    Audio { pts_ms: u32, data: Vec<u8> },
    Video { pts_ms: u32, jpeg: Vec<u8> },
    Eof,
}

impl WytDemux {
    pub fn new() -> Self {
        WytDemux { buf: Vec::with_capacity(16 * 1024), header_ok: false, width: 0, height: 0, fps_x10: 0, dur_s: 0 }
    }

    pub fn push(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    pub fn next_packet(&mut self) -> Result<Option<WytPacket>, String> {
        if !self.header_ok {
            if self.buf.len() < 16 {
                return Ok(None);
            }
            if &self.buf[0..4] != b"WYT1" {
                return Err("Invalid WYT1 stream header".into());
            }
            self.width = u16::from_le_bytes([self.buf[4], self.buf[5]]);
            self.height = u16::from_le_bytes([self.buf[6], self.buf[7]]);
            self.fps_x10 = u16::from_le_bytes([self.buf[8], self.buf[9]]);
            // bytes 10..12 = audio_rate
            self.dur_s = u32::from_le_bytes([self.buf[12], self.buf[13], self.buf[14], self.buf[15]]);
            self.buf.drain(..16);
            self.header_ok = true;
        }
        if self.buf.len() < 9 {
            return Ok(None);
        }
        let kind = self.buf[0];
        let pts_ms = u32::from_le_bytes([self.buf[1], self.buf[2], self.buf[3], self.buf[4]]);
        let len = u32::from_le_bytes([self.buf[5], self.buf[6], self.buf[7], self.buf[8]]) as usize;
        if len > 512 * 1024 {
            return Err("WYT1 packet too large".into());
        }
        if self.buf.len() < 9 + len {
            return Ok(None);
        }
        let payload = self.buf[9..9 + len].to_vec();
        self.buf.drain(..9 + len);
        Ok(Some(match kind {
            1 => WytPacket::Audio { pts_ms, data: payload },
            2 => WytPacket::Video { pts_ms, jpeg: payload },
            _ => WytPacket::Eof,
        }))
    }
}

fn run_video_stream(gen: u32, relay: &str, id: &str, quality: &str, start_s: u32, host: bool, cancel: &AtomicBool) -> Result<Fin, String> {
    if relay.is_empty() {
        return Err("No yt-relay configured".into());
    }
    let (mut cur_start, mut fails) = (start_s, 0);
    loop {
        if let Some(f) = interrupted(cancel) {
            return Ok(f);
        }
        let url = format!("{}/video?id={}&q={}&start={cur_start}", relay.trim_end_matches('/'), net::url_encode(id), quality);
        let mut demux = WytDemux::new();
        let mut player = Mp3Pcm::new(cur_start, host);
        let mut err: Option<String> = None;
        let mut err_body = Vec::new();
        let mut cleared_buf = false;
        let mut eof = false;
        let mut last_dec = std::time::Instant::now() - std::time::Duration::from_secs(1);

        let res = net::stream_get(&url, &[], Some(cancel), &mut |head, chunk| {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            if head.code >= 400 {
                if err_body.len() < 4096 {
                    err_body.extend_from_slice(chunk);
                }
                if err.is_none() {
                    err = Some(format!("Relay HTTP {}", head.code));
                }
                return err_body.len() < 4096;
            }
            if chunk.is_empty() {
                return !crate::audio::CALL_GATE.on();
            }
            BYTES_RECV.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            demux.push(chunk);
            loop {
                match demux.next_packet() {
                    Ok(None) => break,
                    Ok(Some(WytPacket::Eof)) => {
                        eof = true;
                        return false;
                    }
                    Ok(Some(WytPacket::Audio { data, .. })) => {
                        if !cleared_buf {
                            cleared_buf = true;
                            if let Some(s) = lock().as_mut() {
                                if s.gen == gen {
                                    s.buffering = false;
                                    if s.dur_s == 0 && demux.dur_s > 0 {
                                        s.dur_s = demux.dur_s;
                                    }
                                }
                            }
                        }
                        if let Err(e) = player.feed(&data) {
                            err = Some(e);
                            return false;
                        }
                    }
                    Ok(Some(WytPacket::Video { pts_ms, jpeg })) => {
                        if !cleared_buf {
                            cleared_buf = true;
                            if let Some(s) = lock().as_mut() {
                                if s.gen == gen {
                                    s.buffering = false;
                                    if s.dur_s == 0 && demux.dur_s > 0 {
                                        s.dur_s = demux.dur_s;
                                    }
                                }
                            }
                        }
                        // Pace JPEG decodes so audio playback never stutters on single-core ARMv7
                        let min_gap = if quality == "wifi" { 90 } else { 220 };
                        if last_dec.elapsed().as_millis() >= min_gap {
                            if let Ok(pic) = decode_jpeg(std::io::Cursor::new(&jpeg)) {
                                last_dec = std::time::Instant::now();
                                let fr = VideoFrame { w: pic.w, h: pic.h, px: pic.px, pts_ms };
                                FRAMES_DEC.fetch_add(1, Ordering::Relaxed);
                                if let Some(s) = lock().as_mut() {
                                    if s.gen == gen {
                                        s.frame = Some(fr);
                                        s.frame_seq = s.frame_seq.wrapping_add(1);
                                    }
                                }
                            }
                        }
                    }
                    Err(e) => {
                        err = Some(e);
                        return false;
                    }
                }
            }
            true
        });
        if let Some(f) = interrupted(cancel) {
            return Ok(f);
        }
        if !err_body.is_empty() {
            let s = String::from_utf8_lossy(&err_body);
            if let Some(msg) = net::json_str(&s, "error") {
                return Err(msg);
            }
        }
        if let Some(e) = err {
            return Err(e);
        }
        let why = match res {
            Ok((_, end)) if reached_end(gen, end, eof) => return Ok(Fin::Ended),
            Ok(_) => "The stream was cut".to_string(),
            Err(e) => e.msg,
        };
        resume_after(gen, &mut cur_start, &mut fails, why)?;
    }
}

// ---------------------------------------------------------------- offline download

pub struct DownloadJob {
    pub kb: Arc<AtomicU64>,
    pub done: std::sync::mpsc::Receiver<Result<PathBuf, String>>,
    pub cancel: Arc<AtomicBool>,
}

impl Drop for DownloadJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn offline_dir(host: bool, data: &Path) -> PathBuf {
    if host {
        data.join("youtube_offline")
    } else {
        PathBuf::from(OFFLINE_DIR)
    }
}

pub fn list_offline(host: bool, data: &Path) -> Vec<PathBuf> {
    let dir = offline_dir(host, data);
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut v: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp3")))
        .collect();
    v.sort();
    v
}

pub fn start_download(relay: String, id: String, title: String, quality: String, dir: PathBuf) -> DownloadJob {
    let kb = Arc::new(AtomicU64::new(0));
    let kb2 = kb.clone();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name("yt-dl".into()).stack_size(256 * 1024).spawn(move || {
        let r = (|| -> Result<PathBuf, String> {
            if relay.is_empty() {
                return Err("No yt-relay configured".into());
            }
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let safe: String = title
                .chars()
                .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
                .take(40)
                .collect();
            let safe = safe.trim();
            let fname = if safe.is_empty() { format!("{id}.mp3") } else { format!("{safe} [{id}].mp3") };
            let final_path = dir.join(fname);
            let tmp_path = dir.join(format!(".{id}.mp3.part"));
            let mut file = File::create(&tmp_path).map_err(|e| e.to_string())?;
            let url = format!("{}/audio?id={}&q={}", relay.trim_end_matches('/'), net::url_encode(&id), quality);
            let mut written = 0u64;
            let mut err: Option<String> = None;
            let res = net::stream_get(&url, &[], Some(&c2), &mut |head, chunk| {
                if c2.load(Ordering::Relaxed) {
                    return false;
                }
                if head.code >= 400 {
                    err = Some(format!("Relay HTTP {}", head.code));
                    return false;
                }
                if !chunk.is_empty() {
                    if let Err(e) = file.write_all(chunk) {
                        err = Some(e.to_string());
                        return false;
                    }
                    written += chunk.len() as u64;
                    kb2.store(written / 1024, Ordering::Relaxed);
                }
                true
            });
            drop(file);
            // only the relay's end marker (chunked) proves the MP3 is whole: an
            // unframed close may be a dropped tunnel, and is never kept
            let whole = matches!(res, Ok((_, net::StreamEnd::Framed)));
            if c2.load(Ordering::Relaxed) || err.is_some() || !whole || written < 1024 {
                let _ = fs::remove_file(&tmp_path);
                let why = match res {
                    Ok((_, net::StreamEnd::Unframed)) => "Download incomplete (no end marker: update yt-relay)".to_string(),
                    Ok(_) => "Download incomplete".to_string(),
                    Err(e) => e.msg,
                };
                return Err(err.unwrap_or(why));
            }
            fs::rename(&tmp_path, &final_path).map_err(|e| e.to_string())?;
            Ok(final_path)
        })();
        let _ = tx.send(r);
    });
    DownloadJob { kb, done: rx, cancel }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wyt1_demuxes_header_audio_video_and_eof_across_arbitrary_splits() {
        let mut raw = Vec::new();
        raw.extend_from_slice(b"WYT1");
        raw.extend_from_slice(&160u16.to_le_bytes());
        raw.extend_from_slice(&90u16.to_le_bytes());
        raw.extend_from_slice(&25u16.to_le_bytes()); // 2.5 fps
        raw.extend_from_slice(&22050u16.to_le_bytes());
        raw.extend_from_slice(&185u32.to_le_bytes());
        // Audio packet
        raw.push(1);
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw.extend_from_slice(&4u32.to_le_bytes());
        raw.extend_from_slice(b"MP3!");
        // Video packet
        raw.push(2);
        raw.extend_from_slice(&400u32.to_le_bytes());
        raw.extend_from_slice(&3u32.to_le_bytes());
        raw.extend_from_slice(&[0xff, 0xd8, 0xff]);
        // EOF packet
        raw.push(3);
        raw.extend_from_slice(&800u32.to_le_bytes());
        raw.extend_from_slice(&0u32.to_le_bytes());

        let mut d = WytDemux::new();
        let mut pkts = Vec::new();
        for chunk in raw.chunks(5) {
            d.push(chunk);
            while let Some(p) = d.next_packet().unwrap() {
                pkts.push(p);
            }
        }
        assert!(d.header_ok);
        assert_eq!((d.width, d.height, d.fps_x10, d.dur_s), (160, 90, 25, 185));
        assert_eq!(
            pkts,
            vec![
                WytPacket::Audio { pts_ms: 0, data: b"MP3!".to_vec() },
                WytPacket::Video { pts_ms: 400, jpeg: vec![0xff, 0xd8, 0xff] },
                WytPacket::Eof,
            ]
        );
    }
}
