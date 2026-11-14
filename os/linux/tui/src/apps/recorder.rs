//! Voice recorder. The microphone path (ADC in the SC2720 codec, docs/54)
//! is not in the Linux driver yet, so the backend is `NoMic`, which says so.
//! Everything else is in place: recordings are WAV files in
//! <card>/Recordings, listed here and played through the music engine.
//! A real backend has to capture on its own thread (a 4 Hz screen tick
//! would overrun the buffer), writing 16-bit mono WAV with `wav_header`.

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

/// The 44-byte header of a 16-bit mono WAV with `data_len` bytes of samples.
#[allow(dead_code)]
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
                    match self.be.start(&self.dir.join(name), 16000) {
                        Ok(()) => self.recording = Some(std::time::Instant::now()),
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
                g.text_center(W / 2, 101, "recording is not possible yet", t.dim);
            }
            None => g.text_center(W / 2, 92, if rec { "recording..." } else { "OK to record" }, t.dim),
        }
        ui::divider(g, t, 6, W - 12, 122, "recordings");
        if self.files.is_empty() {
            g.text(12, 134, "none yet", t.dim);
            return;
        }
        let files = &self.files;
        self.list.draw(g, t, 4, 128, W - 10, BODY_H - 140, ROW, |g, i, y, _| {
            let n = files[i].file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let sz = std::fs::metadata(&files[i]).map_or(0, |m| m.len().saturating_sub(44) / 32000);
            g.text_fit(8, y + 2, &n, 24, t.ink);
            g.text_right(W - 10, y + 2, &dur(sz), t.dim);
        });
    }
}
