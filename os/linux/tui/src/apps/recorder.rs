//! Voice recorder. Recordings are WAV files in <card>/Recordings, listed
//! here and played through the music engine; the microphone is mic.rs
//! (`AlsaMic`, or `NoMic` without the device, which says so).

use super::{arrow, dur, kit};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H, ROW};
use std::path::PathBuf;

pub use super::mic::*;

pub struct Recorder {
    be: Box<dyn MicBackend>,
    recording: Option<std::time::Instant>,
    dir: PathBuf,
    files: Vec<PathBuf>,
    /// length in seconds of each file, read once when the list is made
    secs: Vec<u64>,
    list: List,
    msg: Option<String>,
}

impl Recorder {
    pub fn new() -> Self {
        Recorder { be: Box::new(NoMic), recording: None, dir: PathBuf::new(), files: Vec::new(), secs: Vec::new(), list: List::new(), msg: None }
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
        self.secs = self.files.iter().map(|p| super::agent::voice::packed_secs(p).map_or_else(|| std::fs::metadata(p).map_or(0, |m| m.len().saturating_sub(44) / 32000), |s| s as u64)).collect();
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
                    // the file is written now: its length for the list
                    if let (Some(p), Some(s)) = (self.files.first(), self.secs.first_mut()) {
                        *s = super::agent::voice::packed_secs(p).map_or(0, |v| v as u64);
                    }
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
                                self.secs.insert(0, 0);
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
                if self.recording.take().is_some() {
                    self.be.stop();
                }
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
        let (files, secs) = (&self.files, &self.secs);
        self.list.draw(g, t, ui::GUTTER, 128, W - 2 * ui::GUTTER, BODY_H - 140, ROW, |g, i, y, _| {
            let n = files[i].file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let sz = secs.get(i).copied().unwrap_or(0);
            g.text_fit(ui::CX0, y + 2, &n, 24, t.ink);
            g.text_right(ui::CX1, y + 2, &dur(sz), t.dim);
        });
    }
}
