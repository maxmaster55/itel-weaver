//! FM radio: the interface (dial, seek, presets, headset hint) and a backend
//! trait. The radio is a function of the Marlin2 combo chip and there is no
//! Linux driver for it yet (docs/58-fm-radio.md), so the only backend is
//! `NoDriver`, which says so. Presets and the last station are kept in
//! <data>/radio.txt.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, BODY_H};

pub const MIN: u32 = 875; // 100 kHz units
pub const MAX: u32 = 1080;

/// What a radio chip driver has to do. Frequencies are in 100 kHz units.
pub trait FmBackend {
    /// Ok when the radio can play, else the reason.
    fn ready(&self) -> Result<(), String>;
    fn tune(&mut self, f100k: u32) -> Result<(), String>;
    /// Seek to the next station up or down; returns it.
    fn seek(&mut self, from: u32, up: bool) -> Result<u32, String>;
    fn mute(&mut self, on: bool);
    /// Signal 0..=4 if known.
    fn signal(&self) -> Option<u8>;
    fn headset(&self) -> Option<bool>;
}

pub struct NoDriver;

impl FmBackend for NoDriver {
    fn ready(&self) -> Result<(), String> {
        Err("FM radio driver not written yet".into())
    }
    fn tune(&mut self, _: u32) -> Result<(), String> {
        self.ready()
    }
    fn seek(&mut self, _: u32, _: bool) -> Result<u32, String> {
        Err("FM radio driver not written yet".into())
    }
    fn mute(&mut self, _: bool) {}
    fn signal(&self) -> Option<u8> {
        None
    }
    fn headset(&self) -> Option<bool> {
        None
    }
}

pub struct Radio {
    be: Box<dyn FmBackend>,
    f: u32,
    presets: [u32; 9],
    muted: bool,
    msg: Option<String>,
}

fn load(cx: &Cx) -> (u32, [u32; 9]) {
    let s = std::fs::read_to_string(cx.path("radio.txt")).unwrap_or_default();
    let mut n = s.split_whitespace().filter_map(|x| x.parse::<u32>().ok());
    let f = n.next().filter(|f| (MIN..=MAX).contains(f)).unwrap_or(987);
    let mut p = [0u32; 9];
    for (i, v) in n.take(9).enumerate() {
        p[i] = v;
    }
    (f, p)
}

impl Radio {
    pub fn new() -> Self {
        Radio { be: Box::new(NoDriver), f: 987, presets: [0; 9], muted: false, msg: None }
    }
    fn save(&self, cx: &Cx) {
        let p: Vec<String> = self.presets.iter().map(|v| v.to_string()).collect();
        let _ = std::fs::write(cx.path("radio.txt"), format!("{} {}\n", self.f, p.join(" ")));
    }
    fn tune(&mut self, f: u32) {
        self.f = f.clamp(MIN, MAX);
        self.msg = self.be.tune(self.f).err();
    }
}

fn fstr(f: u32) -> String {
    format!("{}.{}", f / 10, f % 10)
}

impl Screen for Radio {
    fn title(&self) -> String {
        "FM radio".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Save".into(), if self.muted { "Unmute".into() } else { "Mute".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        let (f, p) = load(cx);
        self.f = f;
        self.presets = p;
        self.msg = self.be.ready().err();
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            match k {
                Key::Left => self.tune(if self.f <= MIN { MAX } else { self.f - 1 }),
                Key::Right => self.tune(if self.f >= MAX { MIN } else { self.f + 1 }),
                Key::Up | Key::Down => {
                    let up = k == Key::Up;
                    match self.be.seek(self.f, up) {
                        Ok(f) => self.f = f,
                        Err(m) => {
                            // no tuner: step a whole MHz so the dial can still be tried
                            self.tune(if up { (self.f + 10).min(MAX) } else { self.f.saturating_sub(10).max(MIN) });
                            self.msg = Some(m);
                        }
                    }
                }
                _ => {}
            }
            self.save(cx);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                self.muted = !self.muted;
                self.be.mute(self.muted);
            }
            Ev::Press(Key::SoftL) => {
                // first free slot, or the one the frequency is already in
                let slot = self.presets.iter().position(|&p| p == self.f).or_else(|| self.presets.iter().position(|&p| p == 0));
                match slot {
                    Some(i) => {
                        self.presets[i] = self.f;
                        cx.say(format!("Saved as {}", i + 1));
                    }
                    None => cx.say("Presets full: hold 1-9 to replace"),
                }
                self.save(cx);
            }
            Ev::Press(Key::Digit(d @ 1..=9)) => {
                let p = self.presets[d as usize - 1];
                if p != 0 {
                    self.tune(p);
                    self.save(cx);
                } else {
                    cx.say(format!("Preset {d} is empty: hold {d} to save"));
                }
            }
            Ev::Long(Key::Digit(d @ 1..=9)) => {
                self.presets[d as usize - 1] = self.f;
                cx.say(format!("{} saved as {d}", fstr(self.f)));
                self.save(cx);
            }
            Ev::Long(Key::Digit(0)) => {
                // clear the preset that matches
                for p in self.presets.iter_mut().filter(|p| **p == self.f) {
                    *p = 0;
                }
                self.save(cx);
            }
            Ev::Press(Key::SoftR) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, "fm radio");
        // the big frequency
        let cell = 7;
        let ip = (self.f / 10).to_string();
        let dw = 3 * cell + 3;
        let total = ip.len() as i32 * dw + 10 + dw;
        let mut x = (W - total) / 2;
        let col = if self.muted { t.dim } else { t.accent };
        let col2 = mix(col, t.ground, 150);
        x += g.block_digits(x, 22, &ip, cell, col, col2, t.faint, true);
        g.fill(x + 1, 22 + 4 * cell, cell - 1, cell - 1, col);
        x += 10;
        g.block_digits(x, 22, &(self.f % 10).to_string(), cell, col, col2, t.faint, true);
        g.text_center(W / 2, 62, "MHz", t.dim);
        // the dial scale 87.5 .. 108.0
        let (x0, w) = (12, W - 24);
        let pos = |f: u32| x0 + ((f - MIN) as i32 * w) / (MAX - MIN) as i32;
        g.hline(x0, 92, w, t.line);
        for f in MIN..=MAX {
            let big = f % 10 == 0;
            if big || f % 5 == 0 {
                g.vline(pos(f), 92, if big { 7 } else { 4 }, t.dim);
            }
            if f % 50 == 0 && f >= 900 {
                let s = (f / 10).to_string();
                g.text(pos(f) - 3 * s.len() as i32, 102, &s, t.dim);
            }
        }
        for &p in self.presets.iter().filter(|&&p| p != 0) {
            g.fill(pos(p) - 1, 86, 3, 4, t.accent_soft);
        }
        let px = pos(self.f);
        g.fill(px - 1, 82, 3, 24, t.accent);
        // signal and headset
        let sig = self.be.signal().unwrap_or(0);
        g.text(14, 122, "signal", t.dim);
        ui::sigbars(g, 62, 120, sig, t.accent, t.faint);
        let hs = match self.be.headset() {
            Some(true) => ("headset in", t.ok),
            Some(false) => ("no headset", t.warn),
            None => ("headset: ?", t.dim),
        };
        g.text_right(W - 14, 122, hs.0, hs.1);
        // presets
        ui::divider(g, t, 6, W - 12, 142, "presets");
        for i in 0..9usize {
            let (cx0, cy) = (14 + (i as i32 % 3) * 76, 152 + (i as i32 / 3) * 14);
            let p = self.presets[i];
            let on = p == self.f && p != 0;
            g.text(cx0, cy, &format!("{}", i + 1), if on { t.accent } else { t.dim });
            g.text(cx0 + 12, cy, &if p == 0 { "--.-".to_string() } else { fstr(p) }, if on { t.accent } else if p == 0 { t.faint } else { t.ink });
        }
        ui::divider(g, t, 6, W - 12, 198, "");
        g.text_center(W / 2, 206, "headset cable is the antenna", t.dim);
        g.text_center(W / 2, 218, "</> tune  up/dn seek  1-9 preset", t.faint);
        g.text_center(W / 2, 230, "hold 1-9 save here  Save: next slot", t.faint);
        if let Some(m) = &self.msg {
            g.fill(8, 244, W - 16, 28, t.sel);
            g.rbox(8, 244, W - 16, 28, t.warn);
            g.text_center(W / 2, 249, m, t.warn);
            g.text_center(W / 2, 260, "(the dial and presets still work)", t.dim);
        }
    }
}
