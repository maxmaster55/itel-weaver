//! Home: the cell clock, the date, and a ground that is alive. Embers rise
//! from the strata; while charging the strata become a cell battery that
//! fills with a moving wave. Battery saver freezes the ambient motion.

use alloc::boxed::Box;
use alloc::string::String;
use core::fmt::Write;

use wp_living::cells::{COLS, CS};
use wp_living::{glyph, palette as P, text, unit, Framebuffer, W};

use crate::motion::Policy;
use crate::platform::{Key, Platform};
use crate::screens;
use crate::ui::{self, Ctx};
use crate::{Nav, Screen, Sys};

const NP: usize = 34;
const GROUND: i32 = 46; // first strata row (cells)
const CLOCK_ROW: i32 = 6;

#[derive(Clone, Copy, Default)]
struct Ember {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    cool: bool,
}

pub struct Home {
    embers: [Ember; NP],
    seed: u32,
    last_ms: u32,
    digits: [u8; 4],
    changed_ms: [u32; 4],
}

impl Default for Home {
    fn default() -> Self {
        Self::new()
    }
}

impl Home {
    pub fn new() -> Self {
        Home { embers: [Ember::default(); NP], seed: 7, last_ms: 0, digits: [255; 4], changed_ms: [0; 4] }
    }

    fn rnd(&mut self) -> f32 {
        self.seed = self.seed.wrapping_add(1);
        unit(self.seed)
    }

    fn spawn(&mut self, i: usize, ground: i32) {
        let cool = self.rnd() < 0.25;
        self.embers[i] = Ember {
            x: self.rnd() * COLS as f32,
            y: ground as f32 - 0.5,
            vx: (self.rnd() - 0.5) * 1.2,
            vy: -(4.0 + self.rnd() * 6.0),
            life: 3.0 + self.rnd() * 4.0,
            cool,
        };
    }

    fn step(&mut self, dt: f32, ground: i32) {
        for i in 0..NP {
            if self.embers[i].life <= 0.0 {
                self.spawn(i, ground);
                continue;
            }
            let r = self.rnd() - 0.5;
            let e = &mut self.embers[i];
            e.life -= dt;
            e.vx += r * 2.0 * dt;
            e.x += e.vx * dt;
            e.y += e.vy * dt;
            if e.y < (CLOCK_ROW + 13) as f32 || e.x < 0.0 || e.x >= COLS as f32 {
                e.life = 0.0;
            }
        }
    }

    fn draw_embers(&self, fb: &mut Framebuffer) {
        for e in &self.embers {
            if e.life <= 0.0 {
                continue;
            }
            let fade = (e.life / 1.5).min(1.0);
            let c = if e.cool { P::mix(P::DORMANT, P::MOTE, fade) } else { P::mix(P::DORMANT, P::EMBER, fade) };
            let x = e.x as i32;
            let y = e.y as i32;
            fb.rect(x * CS, y * CS, 5, 5, c);
            // A short cooling trail below.
            fb.rect(x * CS, (y + 1) * CS, 5, 5, P::scale(c, 0.4));
            if fade > 0.8 && !e.cool {
                fb.add(x * CS - 1, y * CS - 1, 7, 7, P::AMBER, 40);
            }
        }
    }

    fn draw_ground(&self, fb: &mut Framebuffer) {
        for cy in GROUND..53 {
            for cxl in 0..COLS {
                let top = GROUND + ((cxl / 7 + cxl / 3) % 3);
                if cy < top {
                    continue;
                }
                let c = match cy - top {
                    0 => P::STRATA_TOP,
                    1 | 2 => P::STRATA_MID,
                    _ => P::STRATA_LOW,
                };
                fb.rect(cxl * CS, cy * CS, 5, 5, c);
            }
        }
    }

    /// The cell battery shown while charging: outline, wave fill, pct.
    fn draw_charging(&self, fb: &mut Framebuffer, cx: &Ctx) {
        let pct = cx.battery.pct.unwrap_or(0) as f32 / 100.0;
        let (x0, y0, w, h) = (7, 38, 26, 10);
        let t = cx.now as f32 / 1000.0;
        for cy in y0..y0 + h {
            for cxl in x0..x0 + w {
                let edge = cy == y0 || cy == y0 + h - 1 || cxl == x0 || cxl == x0 + w - 1;
                let c = if edge {
                    P::DIM
                } else {
                    let fx = (cxl - x0 - 1) as f32 / (w - 2) as f32;
                    let wave = libm::sinf(cy as f32 * 0.9 + t * 3.0) * 0.02;
                    if fx < pct + wave {
                        let shimmer = libm::sinf(fx * 12.0 - t * 4.0) * 0.5 + 0.5;
                        P::mix(P::EMBER, P::AMBER, shimmer * 0.6)
                    } else {
                        P::DORMANT
                    }
                };
                fb.rect(cxl * CS, cy * CS, 5, 5, c);
            }
        }
        // Nub.
        for cy in y0 + 3..y0 + h - 3 {
            fb.rect((x0 + w) * CS, cy * CS, 5, 5, P::DIM);
        }
        let mut s = String::new();
        match cx.battery.pct {
            Some(p) => {
                let _ = write!(s, "{}%", p);
            }
            None => s.push_str("CHG"),
        }
        // Clear a calm box so rising embers never cut through the number.
        let tw = glyph::advance(1, &s);
        let tx = (COLS - tw) / 2;
        fb.rect((tx - 1) * CS, 30 * CS, (tw + 2) * CS, 7 * CS, P::BG);
        glyph::text(fb, tx, 31, 1, &s, P::AMBER);
        text::centred(fb, W as i32 / 2, (y0 + h) * CS + 4, "charging", P::DIM);
    }
}

impl Screen for Home {
    fn torch_shortcut(&self) -> bool { true }
    fn key(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::Ok | Key::SoftL => Nav::Push(Box::new(screens::launcher::Launcher::new())),
            Key::SoftR => Nav::Push(Box::new(screens::agent::Agent::new())),
            Key::Call => Nav::Push(Box::new(screens::calls::Calls::new())),
            Key::Digit(d) => Nav::Push(Box::new(screens::dialer::Dialer::with_digit(d))),
            Key::Up => Nav::Push(Box::new(screens::contacts::Contacts::new())),
            Key::Down => Nav::Push(Box::new(screens::messages::Compose::new(""))),
            Key::Right => Nav::Push(Box::new(screens::clock::ClockApp::new())),
            Key::Left => Nav::Push(Box::new(screens::files::Files::new("/"))),
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Apps", "", "Agent")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, sys: &Sys) -> bool {
        let full = cx.policy == Policy::Full;
        let dt = (cx.now.wrapping_sub(self.last_ms)).min(100) as f32 / 1000.0;
        self.last_ms = cx.now;

        // Ambient first, so the clock and text always sit on top of it.
        let ground = if cx.battery.charging { 38 } else { GROUND };
        if full {
            self.step(dt, ground);
            self.draw_embers(fb);
        }

        // Clock: HH:MM in scale-2 cells. A digit that just changed flares.
        let w = cx.wall;
        let hour = if cx.clock_24h { w.hour } else if w.hour % 12 == 0 { 12 } else { w.hour % 12 };
        let d = [hour / 10, hour % 10, w.minute / 10, w.minute % 10];
        for i in 0..4 {
            if d[i] != self.digits[i] {
                if self.digits[i] != 255 {
                    self.changed_ms[i] = cx.now;
                }
                self.digits[i] = d[i];
            }
        }
        let breath = if full { libm::sinf(cx.now as f32 / 900.0) * 0.5 + 0.5 } else { 0.5 };
        let base = P::wire(0.45 + breath * 0.15);
        let x0 = (COLS - glyph::advance(2, "00:00")) / 2;
        let mut flaring = false;
        for (i, slot) in [0usize, 1, 3, 4].iter().enumerate() {
            if i == 0 && !cx.clock_24h && d[0] == 0 {
                continue; // "9:47", not "09:47", in 12-hour mode
            }
            let ch = (b'0' + d[i]) as char;
            let since = cx.now.wrapping_sub(self.changed_ms[i]) as f32;
            let flare = if self.changed_ms[i] != 0 && since < 900.0 { 1.0 - since / 900.0 } else { 0.0 };
            flaring |= flare > 0.0;
            let c = P::mix(base, P::VIOLET_CORE, flare * flare);
            let mut buf = [0u8; 4];
            glyph::text(fb, x0 + *slot as i32 * 8, CLOCK_ROW, 2, ch.encode_utf8(&mut buf), c);
        }
        let colon_on = !full || w.second % 2 == 0;
        glyph::text(fb, x0 + 2 * 8, CLOCK_ROW, 2, ":", if colon_on { base } else { P::scale(base, 0.25) });

        // Date and a line of context. AM/PM rides on the date line: the
        // clock already spans the screen.
        let mut s = ui::date_str(&w, cx.date_format);
        if !cx.clock_24h {
            s.push_str("  ");
            s.push_str(ui::am_pm(&w));
        }
        text::centred(fb, W as i32 / 2, (CLOCK_ROW + 11) * CS + 2, &s, P::INK);
        let mut info = String::new();
        if let Some(a) = sys.prefs.alarms.iter().find(|a| a.on) {
            let _ = write!(info, "alarm {:02}:{:02}", a.hour, a.minute);
        } else if cx.airplane {
            info.push_str("airplane mode");
        } else if cx.signal.is_none() {
            info.push_str("no network in this build");
        }
        if !info.is_empty() {
            text::centred(fb, W as i32 / 2, (CLOCK_ROW + 11) * CS + 18, &info, P::DIM);
        }

        if cx.battery.charging {
            self.draw_charging(fb, cx);
        } else {
            self.draw_ground(fb);
        }
        full || flaring
    }
}
