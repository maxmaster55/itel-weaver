//! Audio player screen: WAV and MP3 through the phone's speaker (crate::pcm
//! decodes to 22050 Hz mono, crate::audio's sound thread plays it). Nobody
//! has heard this speaker path yet, so every failure shows as text.

use super::sniff::human;
use crate::app::{Cx, Nav, Screen};
use crate::apps::{arrow, dur};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::pcm::{self, AudioInfo, StreamState, OUT_RATE};
use crate::ui;
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

pub struct AudioView {
    name: String,
    path: PathBuf,
    mp3: bool,
    size: u64,
    info: AudioInfo,
    st: Arc<StreamState>,
    /// why nothing plays (decoder error, no device)
    problem: Option<String>,
    playing: bool,
    shown_secs: u64,
}

impl AudioView {
    pub fn new(path: PathBuf, mp3: bool, cx: &mut Cx) -> Self {
        let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let size = std::fs::metadata(&path).map_or(0, |m| m.len());
        let mut v = AudioView { name, path, mp3, size, info: AudioInfo::default(), st: StreamState::new(), problem: None, playing: false, shown_secs: 0 };
        v.start(cx, 0);
        v
    }

    fn start(&mut self, cx: &mut Cx, from: u32) {
        self.st.stop.store(true, Relaxed);
        let vol = self.st.vol.load(Relaxed);
        self.st = StreamState::new();
        self.st.vol.store(vol, Relaxed);
        self.playing = false;
        self.problem = None;
        match pcm::open(&self.path, self.mp3) {
            Ok((mut src, info)) => {
                self.info = info;
                if from > 0 && src.seek(from) {
                    self.st.frames.store(from as u64 * OUT_RATE as u64, Relaxed);
                }
                if cx.snd.stream(src, self.st.clone()) {
                    self.playing = true;
                } else {
                    self.problem = Some("No working speaker in this build".into());
                    self.st.done.store(true, Relaxed);
                }
            }
            Err(e) => {
                self.problem = Some(e);
                self.st.done.store(true, Relaxed);
            }
        }
    }

    fn pos(&self) -> u64 {
        self.st.frames.load(Relaxed) / OUT_RATE as u64
    }
    fn finished(&self) -> bool {
        self.st.done.load(Relaxed)
    }
}

impl Drop for AudioView {
    fn drop(&mut self) {
        self.st.stop.store(true, Relaxed);
    }
}

impl Screen for AudioView {
    fn title(&self) -> String {
        "Audio".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        let mid = if self.problem.is_some() {
            ""
        } else if self.finished() {
            "Play"
        } else if self.st.paused.load(Relaxed) {
            "Play"
        } else {
            "Pause"
        };
        (if self.problem.is_none() && !self.finished() { "Stop".into() } else { String::new() }, mid.into(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            let v = self.st.vol.load(Relaxed);
            match k {
                Key::Up => self.st.vol.store((v + 1).min(8), Relaxed),
                Key::Down => self.st.vol.store(v.saturating_sub(1), Relaxed),
                Key::Left | Key::Right if self.playing && !self.finished() => {
                    let p = self.pos() as i64 + if k == Key::Left { -10 } else { 10 };
                    let end = self.info.secs.map_or(i64::MAX, |s| s as i64);
                    self.st.seek_to.store(p.clamp(0, end.max(0)) as u32 + 1, Relaxed);
                }
                _ => {}
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftR) => return Nav::Pop,
            Ev::Press(Key::SoftL) if self.playing && !self.finished() => {
                self.st.stop.store(true, Relaxed);
                self.st.frames.store(0, Relaxed);
                self.st.done.store(true, Relaxed);
            }
            Ev::Press(Key::Ok) if self.problem.is_none() => {
                if self.finished() {
                    self.start(cx, 0);
                } else {
                    let p = self.st.paused.load(Relaxed);
                    self.st.paused.store(!p, Relaxed);
                }
            }
            _ => {}
        }
        Nav::Stay
    }
    fn advance(&mut self, _dt: f64) -> bool {
        // redraw when the shown second changes, or the state flips
        let s = self.pos();
        let changed = s != self.shown_secs;
        self.shown_secs = s;
        changed || (self.playing && !self.finished() && !self.st.paused.load(Relaxed))
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, 150, &self.info.format.to_lowercase());
        let title = if self.info.title.is_empty() { &self.name } else { &self.info.title };
        g.text_fit(12, 24, title, 34, t.ink);
        if !self.info.artist.is_empty() {
            g.text_fit(12, 38, &self.info.artist, 34, t.dim);
        }
        let ch = match self.info.channels {
            1 => " mono",
            2 => " stereo",
            _ => "",
        };
        let rate = if self.info.rate > 0 { format!("{} Hz{}  {}", self.info.rate, ch, human(self.size)) } else { human(self.size) };
        g.text_fit(12, 52, &rate, 34, t.dim);
        // progress
        let pos = self.pos();
        let frac = match self.info.secs {
            Some(s) if s > 0 => pos as f64 / s as f64,
            _ => 0.0,
        };
        ui::gauge(g, t, 12, 76, W - 28, 8, frac, t.accent);
        let total = self.info.secs.map_or("--:--".to_string(), |s| dur(s as u64));
        g.text(12, 90, &dur(pos), t.ink);
        g.text_right(W - 14, 90, &total, t.dim);
        // state
        let (label, c, ok) = if let Some(p) = &self.problem {
            (p.as_str(), t.danger, Some(false))
        } else if self.finished() {
            ("Finished", t.dim, None)
        } else if self.st.paused.load(Relaxed) {
            ("Paused", t.warn, None)
        } else {
            ("Playing", t.ok, Some(true))
        };
        ui::state(g, t, 12, 108, ok, label);
        let _ = c;
        // volume
        g.text(12, 130, "Volume", t.dim);
        ui::gauge(g, t, 70, 131, 100, 6, self.st.vol.load(Relaxed) as f64 / 8.0, t.accent);
        g.text(12, 168, "OK pause   Up/Down volume", t.dim);
        g.text(12, 180, "Left/Right skip 10 s", t.dim);
        if self.problem.is_some() && self.problem.as_deref().is_some_and(|p| p.contains("speaker")) {
            g.text(12, 200, "The decoder works; the speaker", t.dim);
            g.text(12, 212, "path has not been heard yet.", t.dim);
        }
    }
}
