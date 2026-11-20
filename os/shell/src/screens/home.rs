//! Home: the cell clock, the date, and a ground that is alive.
//!
//! The clock is WIRE material: every lit cell glows faintly, and signals
//! run through the digits now and then, a pulse front that leaves each
//! cell excited (bright, with a white-hot core) and cooling back to the
//! resting teal. The ground is mineral strata with a grain of noise, a
//! few teal ore cells and hot ember cells that the embers rise from.
//! While charging the strata become a cell battery that fills with a
//! moving wave. Battery saver freezes the ambient motion.

use alloc::boxed::Box;
use alloc::string::String;
use core::fmt::Write;

use wp_living::cells::{self, COLS, CS, GLOW};
use wp_living::{glyph, palette as P, text, unit, Framebuffer, W};

use crate::motion::Policy;
use crate::platform::{Key, Platform};
use crate::screens;
use crate::ui::{self, Ctx};
use crate::{Nav, Screen, Sys};

const NP: usize = 34;
const GROUND: i32 = 46; // first strata row (cells)
const CLOCK_ROW: i32 = 6;
/// Embers go out above this row, so they never cross the date lines.
const EMBER_TOP: i32 = CLOCK_ROW + 17;
/// The clock's excitation map: the 40 columns of the grid by the 10 rows
/// a scale-2 glyph is tall, one byte per cell (no allocation).
const CLOCK_ROWS: usize = 10;
const EXC: usize = COLS as usize * CLOCK_ROWS;
/// How fast a pulse front travels, in cells per second.
const PULSE_SPEED: f32 = 11.0;
/// Columns of the four digits inside the "00:00" layout.
const SLOTS: [i32; 4] = [0, 8, 24, 32];
/// At most this many hot cells in the ground (there are about 6).
const HOT_MAX: usize = 16;

#[derive(Clone, Copy, Default)]
struct Ember {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: f32,
    cool: bool,
}

/// A signal running through one digit from an origin cell.
#[derive(Clone, Copy)]
struct Pulse {
    digit: usize,
    t0: u32,
    ox: f32,
    oy: f32,
}

pub struct Home {
    embers: [Ember; NP],
    seed: u32,
    last_ms: u32,
    digits: [u8; 4],
    changed_ms: [u32; 4],
    exc: [u8; EXC],
    pulse: Option<Pulse>,
    next_pulse: u32,
    hot: [(i32, i32); HOT_MAX],
    hot_n: usize,
}

impl Default for Home {
    fn default() -> Self {
        Self::new()
    }
}

/// Where the strata start in column `cxl`.
fn strata_top(cxl: i32) -> i32 {
    GROUND + ((cxl / 7 + cxl / 3) % 3)
}

/// Ore and ember cells are a stable function of the cell index.
fn ore_of(cy: i32, cxl: i32) -> f32 {
    unit((cy * COLS + cxl) as u32 * 17 + 5)
}

impl Home {
    pub fn new() -> Self {
        let mut hot = [(0, 0); HOT_MAX];
        let mut hot_n = 0;
        for cy in GROUND..53 {
            for cxl in 0..COLS {
                let depth = cy - strata_top(cxl);
                if (0..3).contains(&depth) && ore_of(cy, cxl) > 0.965 && hot_n < HOT_MAX {
                    hot[hot_n] = (cxl, cy);
                    hot_n += 1;
                }
            }
        }
        Home {
            embers: [Ember::default(); NP],
            seed: 7,
            last_ms: 0,
            digits: [255; 4],
            changed_ms: [0; 4],
            exc: [0; EXC],
            pulse: None,
            next_pulse: 0,
            hot,
            hot_n,
        }
    }

    fn rnd(&mut self) -> f32 {
        self.seed = self.seed.wrapping_add(1);
        unit(self.seed)
    }

    fn spawn(&mut self, i: usize, ground: i32) {
        let cool = self.rnd() < 0.25;
        // Most warm embers leave a hot seam in the ground; the rest, and
        // the cool ones, drift up from anywhere along it.
        let x = if !cool && self.hot_n > 0 && ground == GROUND && self.rnd() < 0.6 {
            let h = self.hot[(self.rnd() * self.hot_n as f32) as usize % self.hot_n];
            h.0 as f32 + (self.rnd() - 0.5) * 3.0
        } else {
            self.rnd() * COLS as f32
        };
        self.embers[i] = Ember {
            x,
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
            if e.y < EMBER_TOP as f32 || e.x < 0.0 || e.x >= COLS as f32 {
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
            // A short cooling trail below, then the glowing ember on top.
            fb.rect(x * CS, (y + 1) * CS, 5, 5, P::scale(c, 0.4));
            cells::halo_at(fb, x, y, c, (fade * GLOW as f32) as u32);
            fb.rect(x * CS, y * CS, 5, 5, c);
            if fade > 0.8 && !e.cool {
                fb.add(x * CS - 1, y * CS - 1, 7, 7, P::AMBER, 40);
            }
        }
    }

    /// The strata: stepped layers with a grain of noise, teal ore deeper
    /// down and a few hot ember cells near the top that flicker. With full
    /// motion a slow teal tide also runs along the top row.
    fn draw_ground(&self, fb: &mut Framebuffer, now: u32, full: bool) {
        let t = now as f32 / 1000.0;
        let flick_seed = now / 110;
        for cy in GROUND..53 {
            for cxl in 0..COLS {
                let top = strata_top(cxl);
                if cy < top {
                    continue;
                }
                let depth = cy - top;
                let i = (cy * COLS + cxl) as u32;
                let ore = ore_of(cy, cxl);
                let c = if depth < 3 && ore > 0.965 {
                    // Hot: ember to amber, flickering, with a warm halo.
                    let f = if full { unit(i * 7 + flick_seed) } else { 0.3 };
                    let c = P::mix(P::EMBER, P::AMBER, f * 0.6);
                    cells::halo_at(fb, cxl, cy, P::EMBER, 24 + (f * 20.0) as u32);
                    c
                } else if depth > 1 && ore < 0.045 {
                    P::WIRE_REST
                } else {
                    let base = match depth {
                        0 if full => {
                            let tide = libm::sinf(cxl as f32 * 0.4 - t * 1.1) * 0.5 + 0.5;
                            P::mix(P::STRATA_TOP, P::WIRE_REST, tide * 0.4)
                        }
                        0 => P::STRATA_TOP,
                        1 | 2 => P::STRATA_MID,
                        _ => P::STRATA_LOW,
                    };
                    // Mineral grain: a stable -5..5 per cell.
                    let n = unit(i * 31) * 10.0 - 5.0;
                    [
                        P::clamp8(base[0] as f32 + n),
                        P::clamp8(base[1] as f32 + n),
                        P::clamp8(base[2] as f32 + n),
                    ]
                };
                fb.rect(cxl * CS, cy * CS, 5, 5, c);
            }
        }
    }

    /// Cool the excitation map and run the current pulse, starting a new
    /// one when it is time. `shown` says which digits are on screen.
    fn step_pulses(&mut self, now: u32, dt: f32, x0: i32, d: [u8; 4], shown: [bool; 4]) {
        // Excitation decays to a fifth in a second.
        let k = (libm::expf(-dt * 1.6) * 256.0) as u32;
        for e in self.exc.iter_mut() {
            *e = ((*e as u32 * k) >> 8) as u8;
        }
        if let Some(p) = self.pulse {
            let r = now.wrapping_sub(p.t0) as f32 / 1000.0 * PULSE_SPEED;
            if r > 12.0 || !shown[p.digit] {
                self.pulse = None;
            } else {
                let ch = (b'0' + d[p.digit]) as char;
                let mut buf = [0u8; 4];
                let exc = &mut self.exc;
                glyph::for_each_cell(x0 + SLOTS[p.digit], CLOCK_ROW, 2, ch.encode_utf8(&mut buf), |x, y| {
                    let (dx, dy) = (x as f32 - p.ox, y as f32 - p.oy);
                    let dist = libm::sqrtf(dx * dx + dy * dy);
                    if (dist - r).abs() < 1.0 {
                        exc[(y - CLOCK_ROW) as usize * COLS as usize + x as usize] = 255;
                    }
                });
            }
        }
        if self.pulse.is_none() && now.wrapping_sub(self.next_pulse) as i32 >= 0 {
            // A pulse starts at a random lit cell of a random digit.
            let digit = (self.rnd() * 4.0) as usize % 4;
            if shown[digit] {
                let ch = (b'0' + d[digit]) as char;
                let mut buf = [0u8; 4];
                let s = ch.encode_utf8(&mut buf);
                let mut n = 0;
                glyph::for_each_cell(0, 0, 2, s, |_, _| n += 1);
                let pick = (self.rnd() * n as f32) as i32;
                let (mut i, mut ox, mut oy) = (0, 0.0, 0.0);
                glyph::for_each_cell(x0 + SLOTS[digit], CLOCK_ROW, 2, s, |x, y| {
                    if i == pick {
                        ox = x as f32;
                        oy = y as f32;
                    }
                    i += 1;
                });
                self.pulse = Some(Pulse { digit, t0: now, ox, oy });
            }
            self.next_pulse = now + 700 + (self.rnd() * 1100.0) as u32;
        }
    }

    /// One digit: halos first, then the cells, each coloured by its
    /// excitation; a cell at the pulse front gets a white-hot core.
    fn draw_digit(&self, fb: &mut Framebuffer, x: i32, s: &str, base: [u8; 3], flare: f32) {
        let hot = P::wire(1.0);
        let exc = &self.exc;
        let e_of = |x: i32, y: i32| exc[(y - CLOCK_ROW) as usize * COLS as usize + x as usize] as f32 / 255.0;
        glyph::for_each_cell(x, CLOCK_ROW, 2, s, |cx, cy| {
            let e = e_of(cx, cy);
            cells::halo_at(fb, cx, cy, P::mix(base, hot, e), GLOW + (e * 50.0) as u32);
        });
        glyph::for_each_cell(x, CLOCK_ROW, 2, s, |cx, cy| {
            let e = e_of(cx, cy);
            let c = P::mix(P::mix(base, hot, e), P::VIOLET_CORE, flare * flare);
            cells::cell_at(fb, cx, cy, c);
            if e > 0.8 {
                fb.rect(cx * CS + 2, cy * CS + 2, 2, 2, P::VIOLET_CORE);
            }
        });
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
        // Clear a calm box so rising embers never cut through the number
        // or its caption, which sits between the number and the battery
        // (under the battery it ran into the softkey bar).
        let tw = glyph::advance(1, &s);
        let tx = (COLS - tw) / 2;
        fb.rect((tx - 1) * CS, 30 * CS, (tw + 2) * CS, 8 * CS, P::BG);
        glyph::text_glow(fb, tx, 31, 1, &s, P::AMBER, GLOW);
        text::small(|| text::centred(fb, W as i32 / 2, 36 * CS, "charging", P::DIM));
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
        // "9:47", not "09:47", in 12-hour mode.
        let shown = [cx.clock_24h || d[0] != 0, true, true, true];
        let breath = if full { libm::sinf(cx.now as f32 / 900.0) * 0.5 + 0.5 } else { 0.5 };
        let base = P::wire(0.45 + breath * 0.15);
        let x0 = (COLS - glyph::advance(2, "00:00")) / 2;
        if full {
            self.step_pulses(cx.now, dt, x0, d, shown);
        }
        let mut flaring = false;
        for i in 0..4 {
            if !shown[i] {
                continue;
            }
            let ch = (b'0' + d[i]) as char;
            let since = cx.now.wrapping_sub(self.changed_ms[i]) as f32;
            let flare = if self.changed_ms[i] != 0 && since < 900.0 { 1.0 - since / 900.0 } else { 0.0 };
            flaring |= flare > 0.0;
            let mut buf = [0u8; 4];
            self.draw_digit(fb, x0 + SLOTS[i], ch.encode_utf8(&mut buf), base, flare);
        }
        let colon_on = !full || w.second % 2 == 0;
        let colon = if colon_on { base } else { P::scale(base, 0.25) };
        glyph::text_glow(fb, x0 + 2 * 8, CLOCK_ROW, 2, ":", colon, if colon_on { GLOW } else { 0 });

        // Date and a line of context. AM/PM rides on the date line: the
        // clock already spans the screen.
        let mut s = ui::date_str(&w, cx.date_format);
        if !cx.clock_24h {
            s.push_str("  ");
            s.push_str(ui::am_pm(&w));
        }
        let date_y = (CLOCK_ROW + 11) * CS + 2;
        text::centred(fb, W as i32 / 2, date_y, &s, P::INK);
        let mut info = String::new();
        if let Some(a) = sys.prefs.alarms.iter().find(|a| a.on) {
            let _ = write!(info, "alarm {:02}:{:02}", a.hour, a.minute);
        } else if cx.airplane {
            info.push_str("airplane mode");
        } else if cx.signal.is_none() {
            info.push_str("no network in this build");
        }
        if !info.is_empty() {
            text::centred(fb, W as i32 / 2, date_y + text::line() + 4, &info, P::DIM);
        }

        if cx.battery.charging {
            self.draw_charging(fb, cx);
        } else {
            self.draw_ground(fb, cx.now, full);
        }
        full || flaring
    }
}
