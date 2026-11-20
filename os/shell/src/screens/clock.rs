//! Clock: the time with a seconds ring, alarms (add, toggle, delete), and
//! the ringing screen. Amber is used because ringing needs a decision.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use wp_living::cells::{CS, GLOW};
use wp_living::{glyph, palette as P, text, Framebuffer, W};

use crate::motion::{Anim, Policy};
use crate::platform::{Key, Platform};
use crate::ui::{self, Ctx, List, Row};
use crate::{Alarm, Nav, Screen, Sys};

pub struct ClockApp {
    list: List,
}

impl Default for ClockApp {
    fn default() -> Self {
        Self::new()
    }
}

impl ClockApp {
    pub fn new() -> Self {
        ClockApp { list: List::new(26) }
    }
}

impl Screen for ClockApp {
    fn key(&mut self, k: Key, sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        let n = sys.prefs.alarms.len();
        if self.list.key(k, n) {
            return Nav::Stay;
        }
        match k {
            Key::SoftL => return Nav::Push(Box::new(AlarmEdit::new(7, 0))),
            Key::Ok => {
                if let Some(a) = sys.prefs.alarms.get_mut(self.list.sel) {
                    a.on = !a.on;
                    let msg = if a.on { "Alarm on." } else { "Alarm off." };
                    sys.changed();
                    sys.say(msg);
                }
            }
            Key::Star => {
                if self.list.sel < n {
                    sys.prefs.alarms.remove(self.list.sel);
                    sys.changed();
                    sys.say("Alarm deleted.");
                }
            }
            Key::SoftR | Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Add", "On/Off", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, sys: &Sys) -> bool {
        let w = cx.wall;
        let s = ui::hhmm(&w, cx.clock_24h);
        glyph::text_centred_glow(fb, 5, 2, &s, P::wire(0.55), GLOW);
        // Seconds as a row of 60 tiny cells filling left to right, spanning
        // the body margins like the list under it.
        let y = 18 * CS;
        let span = W as i32 - 2 * ui::MARGIN - 2;
        for i in 0..60 {
            let c = if (i as u8) <= w.second { P::COLD } else { ui::SEAM };
            fb.rect(ui::MARGIN + i * span / 59, y, 2, 4, c);
        }
        ui::section(fb, 124, "Alarms");
        text::small(|| text::draw(fb, ui::MARGIN, 268, "* deletes the selected alarm", P::DIM));
        if sys.prefs.alarms.is_empty() {
            text::draw(fb, ui::MARGIN + 2, 146, "No alarms yet", P::INK);
            text::draw(fb, ui::MARGIN + 2, 146 + text::line() + 2, "Add sets one", P::DIM);
            return cx.policy == Policy::Full;
        }
        let labels: Vec<String> = sys
            .prefs
            .alarms
            .iter()
            .map(|a| {
                let mut s = String::new();
                let _ = write!(s, "{:02}:{:02}", a.hour, a.minute);
                s
            })
            .collect();
        let rows: Vec<Row> = sys
            .prefs
            .alarms
            .iter()
            .enumerate()
            .map(|(i, a)| Row {
                title: &labels[i],
                sub: "",
                accent: if a.on { P::AMBER } else { P::DIM },
                right: if a.on { "on" } else { "off" },
            })
            .collect();
        self.list.draw(fb, cx, 140, 120, &rows);
        true
    }
}

/// Set hours and minutes with Up/Down; Left/Right switch field; digits type.
pub struct AlarmEdit {
    h: u8,
    m: u8,
    on_min: bool,
    bump: Anim,
}

impl AlarmEdit {
    pub fn new(h: u8, m: u8) -> Self {
        AlarmEdit { h, m, on_min: false, bump: Anim::new(0.0, 0.3, 0.4) }
    }
}

impl Screen for AlarmEdit {
    fn key(&mut self, k: Key, sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::Up | Key::Down => {
                let d: i32 = if k == Key::Up { 1 } else { -1 };
                if self.on_min {
                    self.m = ((self.m as i32 + d * 5 + 60) % 60) as u8;
                } else {
                    self.h = ((self.h as i32 + d + 24) % 24) as u8;
                }
                self.bump.kick(if d > 0 { -30.0 } else { 30.0 });
            }
            Key::Left | Key::Right => self.on_min = !self.on_min,
            Key::Digit(n) => {
                if self.on_min {
                    self.m = (self.m % 10 * 10 + n) % 60;
                } else {
                    self.h = (self.h % 10 * 10 + n) % 24;
                }
            }
            Key::SoftL | Key::Ok => {
                sys.prefs.alarms.push(Alarm { hour: self.h, minute: self.m, on: true });
                sys.changed();
                let mut s = String::new();
                let _ = write!(s, "Alarm set for {:02}:{:02}.", self.h, self.m);
                sys.say(&s);
                return Nav::Pop;
            }
            Key::SoftR | Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Save", "", "Cancel")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::TITLE_Y, "New alarm", P::WIRE_REST);
        let b = self.bump.at(cx.now, cx.policy) as i32 / 6;
        let mut hs = String::new();
        let _ = write!(hs, "{:02}", self.h);
        let mut ms = String::new();
        let _ = write!(ms, "{:02}", self.m);
        let row = 14;
        let hx = 3;
        let mx = 23;
        let hc = if self.on_min { P::DIM } else { P::AMBER };
        let mc = if self.on_min { P::AMBER } else { P::DIM };
        glyph::text_glow(fb, hx, row + if self.on_min { 0 } else { b }, 2, &hs, hc, if self.on_min { 0 } else { GLOW });
        glyph::text(fb, 19, row, 2, ":", P::DIM);
        glyph::text_glow(fb, mx, row + if self.on_min { b } else { 0 }, 2, &ms, mc, if self.on_min { GLOW } else { 0 });
        // Field names under the digits; the live field carries the amber.
        let ly = (row + 10) * CS + 4;
        let half = glyph::advance(2, "00") * CS / 2;
        text::small(|| {
            text::centred(fb, hx * CS + half, ly, "hour", hc);
            text::centred(fb, mx * CS + half, ly, "minute", mc);
        });
        text::centred(fb, W as i32 / 2, 186, "Up/Down change, Left/Right switch", P::DIM);
        self.bump.active()
    }
}

/// The ringing alarm: the whole screen breathes amber.
pub struct Ringing {
    h: u8,
    m: u8,
}

impl Ringing {
    pub fn new(h: u8, m: u8) -> Self {
        Ringing { h, m }
    }
}

impl Screen for Ringing {
    fn fullscreen(&self) -> bool {
        true
    }

    fn keeps_awake(&self) -> bool {
        true
    }

    /// Red stops the alarm (then the lock screen, if any, is under it).
    fn owns_end(&self) -> bool {
        true
    }

    fn key(&mut self, k: Key, sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::SoftL => {
                let t = self.h as u32 * 60 + self.m as u32 + 5;
                sys.prefs.alarms.push(Alarm { hour: (t / 60 % 24) as u8, minute: (t % 60) as u8, on: true });
                sys.changed();
                sys.say("Snoozed 5 minutes.");
                Nav::Pop
            }
            _ => Nav::Pop,
        }
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let k = libm::sinf(cx.now as f32 / 260.0) * 0.5 + 0.5;
        fb.clear(P::scale(P::AMBER, 0.06 + k * 0.10));
        let mut s = String::new();
        let _ = write!(s, "{:02}:{:02}", self.h, self.m);
        glyph::text_centred_glow(fb, 14, 2, &s, P::mix(P::AMBER, P::INK, k * 0.4), GLOW + (k * 40.0) as u32);
        text::centred(fb, W as i32 / 2, 170, "ALARM", P::AMBER);
        ui::softkeys(fb, "Snooze", "", "Stop");
        true
    }
}
