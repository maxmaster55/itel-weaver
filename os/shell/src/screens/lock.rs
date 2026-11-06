//! The lock screen. Keylock opens with Left soft then `*`, the way
//! keypad phones always did; with a phone lock a PIN follows. The padlock
//! breathes, its shackle lifts as you unlock, and a wrong PIN shakes.

use alloc::string::String;

use wp_living::cells::CS;
use wp_living::{glyph, palette as P, text, Framebuffer, W};

use crate::motion::{Anim, Policy};
use crate::platform::{Key, Platform};
use crate::screens::settings::pin_dots;
use crate::ui::{self, Ctx};
use crate::{Nav, Screen, Sys};

/// How long `*` is accepted after Left soft.
const ARM_MS: u32 = 1800;

enum Stage {
    Keys,
    Armed(u32),
    Pin,
}

pub struct Lock {
    stage: Stage,
    pin: String,
    shackle: Anim,
    shake: Anim,
    hint: Anim,
}

impl Default for Lock {
    fn default() -> Self {
        Self::new()
    }
}

impl Lock {
    pub fn new() -> Self {
        Lock {
            stage: Stage::Keys,
            pin: String::new(),
            shackle: Anim::new(0.0, 0.35, 0.45),
            shake: Anim::new(0.0, 0.35, 0.7),
            hint: Anim::snappy(0.0),
        }
    }
}

const BODY: [u8; 4] = [0b1111111, 0b1110111, 0b1110111, 0b1111111];

fn padlock(fb: &mut Framebuffer, cx0: i32, y0: i32, cs: i32, lift: f32, c: [u8; 3]) {
    let v = wp_living::fb::rgb565(c);
    let x0 = cx0 - 7 * cs / 2;
    // Shackle: an arch three cells tall, lifted by `lift` cells.
    let sy = y0 - (lift * cs as f32) as i32;
    for (dx, rows) in [(1, 1..3), (2, 0..1), (3, 0..1), (4, 0..1), (5, 1..3)] {
        for ry in rows {
            // The right leg leaves the body as the shackle opens.
            if dx == 5 && ry == 2 && lift > 0.6 {
                continue;
            }
            fb.rect565(x0 + dx * cs, sy + ry * cs, cs - 1, cs - 1, v);
        }
    }
    for (ry, row) in BODY.iter().enumerate() {
        for dx in 0..7 {
            if row & (0b1000000 >> dx) != 0 {
                fb.rect565(x0 + dx * cs, y0 + (3 + ry as i32) * cs, cs - 1, cs - 1, v);
            }
        }
    }
}

impl Screen for Lock {
    fn torch_shortcut(&self) -> bool { true }
    fn fullscreen(&self) -> bool {
        true
    }

    fn is_lock(&self) -> bool {
        true
    }

    fn key(&mut self, k: Key, sys: &mut Sys, _p: &mut dyn Platform, now: u32) -> Nav {
        match self.stage {
            Stage::Keys | Stage::Armed(_) => {
                let armed = matches!(self.stage, Stage::Armed(t) if now.wrapping_sub(t) < ARM_MS);
                if k == Key::SoftL {
                    self.stage = Stage::Armed(now);
                    self.shackle.to(0.5);
                } else if k == Key::Star && armed {
                    if sys.prefs.phone_lock {
                        self.stage = Stage::Pin;
                        self.shackle.to(0.3);
                    } else {
                        self.shackle.to(2.0);
                        return Nav::Pop;
                    }
                } else {
                    self.stage = Stage::Keys;
                    self.shackle.to(0.0);
                    self.hint.kick(-60.0);
                }
            }
            Stage::Pin => match k {
                Key::Digit(d) if self.pin.len() < 8 => self.pin.push((b'0' + d) as char),
                Key::SoftR => {
                    if self.pin.pop().is_none() {
                        self.stage = Stage::Keys;
                        self.shackle.to(0.0);
                    }
                }
                Key::Ok | Key::SoftL => {
                    if self.pin == sys.prefs.lock_pin {
                        return Nav::Pop;
                    }
                    self.pin.clear();
                    self.shake.kick(900.0);
                    sys.say("Wrong PIN.");
                }
                Key::End => {
                    self.pin.clear();
                    self.stage = Stage::Keys;
                    self.shackle.to(0.0);
                }
                _ => {}
            },
        }
        Nav::Stay
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, sys: &Sys) -> bool {
        fb.clear(P::BG);
        if let Stage::Armed(t) = self.stage {
            if cx.now.wrapping_sub(t) >= ARM_MS {
                self.stage = Stage::Keys;
                self.shackle.to(0.0);
            }
        }
        let full = cx.policy == Policy::Full;
        let w = cx.wall;
        glyph::text_centred(fb, 6, 2, &ui::hhmm(&w, cx.clock_24h), P::wire(0.5));
        let mut date = ui::date_str(&w, cx.date_format);
        if !cx.clock_24h {
            date.push_str("  ");
            date.push_str(ui::am_pm(&w));
        }
        text::centred(fb, W as i32 / 2, 17 * CS + 2, &date, P::INK);

        let breath = if full { libm::sinf(cx.now as f32 / 700.0) * 0.5 + 0.5 } else { 0.5 };
        let lift = self.shackle.at(cx.now, cx.policy);
        let pin = matches!(self.stage, Stage::Pin);
        let accent = if pin || matches!(self.stage, Stage::Armed(_)) { P::AMBER } else { P::mix(P::DIM, P::INK, breath * 0.5) };
        let ly = if pin { 150 } else { 168 };
        padlock(fb, W as i32 / 2, ly, 6, lift, accent);

        let hy = 250 + self.hint.at(cx.now, cx.policy) as i32 / 8;
        self.hint.to(0.0);
        match self.stage {
            Stage::Keys => text::centred(fb, W as i32 / 2, hy, "Unlock: Left soft, then *", P::DIM),
            Stage::Armed(_) => text::centred(fb, W as i32 / 2, hy, "Now press *", P::AMBER),
            Stage::Pin => {
                let s = self.shake.at(cx.now, cx.policy);
                self.shake.to(0.0);
                let s = libm::sinf(s / 40.0) * s / 60.0;
                pin_dots(fb, 222, self.pin.len(), self.pin.len().max(4), s, P::AMBER);
                text::centred(fb, W as i32 / 2, hy, "Enter PIN", P::DIM);
            }
        }
        if cx.battery.charging {
            text::centred(fb, W as i32 / 2, 268, "charging", P::EMBER);
        }
        ui::status_bar(fb, cx, sys.prefs.saver);
        let (l, r) = match self.stage {
            Stage::Pin => ("OK", if self.pin.is_empty() { "Back" } else { "Del" }),
            _ => ("Unlock", ""),
        };
        ui::softkeys(fb, l, "", r);
        full || self.shackle.active() || self.shake.active() || self.hint.active() || matches!(self.stage, Stage::Armed(_))
    }
}
