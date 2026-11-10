//! The lock screen. Keylock opens with Left soft then `*`, the way
//! keypad phones always did; with a phone lock a PIN follows. The padlock
//! breathes, its shackle lifts as you unlock, and a wrong PIN shakes.

use alloc::boxed::Box;
use alloc::string::String;

use wp_living::cells::CS;
use wp_living::scene::{Chamber, Layout, Scene};
use wp_living::{glyph, palette as P, text, Framebuffer, W};

use crate::motion::{Anim, Policy};
use crate::platform::{Key, Platform};
use crate::screens::settings::pin_dots;
use crate::ui::{self, Ctx};
use crate::{Nav, Screen, Sys};

/// How long `*` is accepted after Left soft.
const ARM_MS: u32 = 1800;

pub fn is_emergency(s: &str) -> bool {
    matches!(s, "112" | "911" | "122" | "999")
}

/// Dial an emergency number from the lock screen (after the green key).
fn emergency_call(num: String, sys: &mut Sys, p: &mut dyn Platform) -> Nav {
    if p.dial(&num) {
        Nav::Push(Box::new(crate::screens::incall::InCall::outgoing(num, Some(String::from("Emergency")))))
    } else {
        sys.say("Calling needs the modem build (MOCOR). This build has no modem.");
        Nav::Stay
    }
}

enum Stage {
    Keys,
    Armed(u32),
    Pin,
}

pub struct Lock {
    stage: Stage,
    pin: String,
    emergency: String,
    shackle: Anim,
    shake: Anim,
    hint: Anim,
    /// The Glowgrid cave behind the lock, made on first draw. The padlock
    /// is its focal light.
    scene: Option<Scene>,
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
            emergency: String::new(),
            shackle: Anim::new(0.0, 0.35, 0.45),
            shake: Anim::new(0.0, 0.35, 0.7),
            hint: Anim::snappy(0.0),
            scene: None,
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

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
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
                } else if let Key::Digit(d) = k {
                    self.stage = Stage::Keys;
                    self.shackle.to(0.0);
                    // Digits never dial by themselves (pocket presses);
                    // the green key confirms, see below.
                    if self.emergency.len() < 8 {
                        self.emergency.push((b'0' + d) as char);
                    }
                } else if k == Key::Call || k == Key::Ok {
                    if is_emergency(&self.emergency) {
                        let num = core::mem::take(&mut self.emergency);
                        return emergency_call(num, sys, p);
                    } else {
                        if !self.emergency.is_empty() {
                            sys.say("Only emergency numbers can be called while locked.");
                        }
                        self.stage = Stage::Keys;
                        self.shackle.to(0.0);
                        self.hint.kick(-60.0);
                    }
                } else if k == Key::SoftR && !self.emergency.is_empty() {
                    self.emergency.clear();
                } else {
                    self.stage = Stage::Keys;
                    self.shackle.to(0.0);
                    self.hint.kick(-60.0);
                }
            }
            Stage::Pin => match k {
                Key::Digit(d) => {
                    // A PIN may start with 112 or 911: digits never dial.
                    if self.pin.len() < 8 {
                        self.pin.push((b'0' + d) as char);
                    }
                }
                Key::Call => {
                    if is_emergency(&self.pin) {
                        let num = core::mem::take(&mut self.pin);
                        return emergency_call(num, sys, p);
                    }
                }
                Key::SoftR => {
                    if self.pin.pop().is_none() {
                        self.stage = Stage::Keys;
                        self.shackle.to(0.0);
                    }
                }
                Key::Ok | Key::SoftL => {
                    if is_emergency(&self.pin) {
                        let num = core::mem::take(&mut self.pin);
                        return emergency_call(num, sys, p);
                    } else if self.pin == sys.prefs.lock_pin {
                        return Nav::Pop;
                    } else {
                        self.pin.clear();
                        self.shake.kick(900.0);
                        sys.say("Wrong PIN.");
                    }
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
        let full_motion = cx.policy == Policy::Full;
        let scene = self.scene.get_or_insert_with(|| {
            Scene::new(Layout {
                seed: 2605,
                title: Chamber { cx: 30.0, cy: 17.0, rx: 31.0, ry: 17.0 },
                focal: None,
                glow_at: Some((30, 44)),
                pool_y: 70,
                // The hint and PIN line.
                extra: Some(Chamber { cx: 30.0, cy: 61.0, rx: 34.0, ry: 6.0 }),
            })
        });
        scene.draw(fb, cx.now, !full_motion);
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
        let accent = if pin || matches!(self.stage, Stage::Armed(_)) { P::decide() } else { P::mix(P::DIM, P::INK, breath * 0.5) };
        let ly = if pin { 150 } else { 168 };
        padlock(fb, W as i32 / 2, ly, 6, lift, accent);

        let hy = 250 + self.hint.at(cx.now, cx.policy) as i32 / 8;
        self.hint.to(0.0);
        match self.stage {
            Stage::Keys => text::centred(fb, W as i32 / 2, hy, "Unlock: Left soft, then *", P::DIM),
            Stage::Armed(_) => text::centred(fb, W as i32 / 2, hy, "Now press *", P::decide()),
            Stage::Pin => {
                let s = self.shake.at(cx.now, cx.policy);
                self.shake.to(0.0);
                let s = libm::sinf(s / 40.0) * s / 60.0;
                pin_dots(fb, 222, self.pin.len(), self.pin.len().max(4), s, P::decide());
                text::centred(fb, W as i32 / 2, hy, "Enter PIN", P::DIM);
            }
        }
        if !self.emergency.is_empty() {
            text::centred(fb, W as i32 / 2, 130, &self.emergency, P::ember());
        }
        if cx.battery.charging {
            text::centred(fb, W as i32 / 2, 268, "charging", P::ember());
        }
        ui::status_bar(fb, cx, sys.prefs.saver);
        let (l, c, r) = match self.stage {
            Stage::Pin => ("OK", if is_emergency(&self.pin) { "Call" } else { "" }, if self.pin.is_empty() { "Back" } else { "Del" }),
            _ => {
                if !self.emergency.is_empty() {
                    ("Unlock", if is_emergency(&self.emergency) { "Call" } else { "" }, "Clear")
                } else {
                    ("Unlock", "", "")
                }
            }
        };
        ui::softkeys(fb, l, c, r);
        full || self.shackle.active() || self.shake.active() || self.hint.active() || matches!(self.stage, Stage::Armed(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::MockPlatform;
    use crate::prefs::Prefs;

    #[test]
    fn lock_emergency_bypass_112_911_122_999() {
        for emergency_num in ["112", "911", "122", "999"] {
            let mut p = MockPlatform::new();
            let mut sys = Sys {
                prefs: Prefs::default(),
                prefs_dirty: false,
                toast: None,
                files: Default::default(),
                auto_saver: false, power_request: None,
            };
            let mut lock = Lock::new();

            // Typing the digits on lock screen
            let mut nav = Nav::Stay;
            for b in emergency_num.bytes() {
                nav = lock.key(Key::Digit(b - b'0'), &mut sys, &mut p, 1000);
            }
            // Digits alone never dial; the green key does.
            assert!(matches!(nav, Nav::Stay));
            assert!(p.dialed.is_empty());
            let nav = lock.key(Key::Call, &mut sys, &mut p, 1100);
            assert!(matches!(nav, Nav::Push(_)));
            assert_eq!(p.dialed, alloc::vec![String::from(emergency_num)]);
        }
    }

    #[test]
    fn pin_stage_emergency_bypass() {
        let mut p = MockPlatform::new();
        let mut sys = Sys {
            prefs: Prefs { phone_lock: true, lock_pin: "4321".into(), ..Prefs::default() },
            prefs_dirty: false,
            toast: None,
            files: Default::default(),
            auto_saver: false, power_request: None,
        };
        let mut lock = Lock::new();
        // Go to Pin stage: SoftL then Star
        lock.key(Key::SoftL, &mut sys, &mut p, 1000);
        lock.key(Key::Star, &mut sys, &mut p, 1100);
        assert!(matches!(lock.stage, Stage::Pin));

        // Enter 112 instead of PIN 4321
        let _ = lock.key(Key::Digit(1), &mut sys, &mut p, 1200);
        let _ = lock.key(Key::Digit(1), &mut sys, &mut p, 1300);
        let nav = lock.key(Key::Digit(2), &mut sys, &mut p, 1400);
        assert!(matches!(nav, Nav::Stay));
        assert!(p.dialed.is_empty());
        let nav = lock.key(Key::Call, &mut sys, &mut p, 1450);
        assert!(matches!(nav, Nav::Push(_)));
        assert_eq!(p.dialed, alloc::vec![String::from("112")]);
    }

    #[test]
    fn pin_starting_with_an_emergency_number_unlocks() {
        let mut p = MockPlatform::new();
        let mut sys = Sys {
            prefs: Prefs { phone_lock: true, lock_pin: "1122".into(), ..Prefs::default() },
            prefs_dirty: false,
            toast: None,
            files: Default::default(),
            auto_saver: false, power_request: None,
        };
        let mut lock = Lock::new();
        lock.key(Key::SoftL, &mut sys, &mut p, 1000);
        lock.key(Key::Star, &mut sys, &mut p, 1100);
        for (i, d) in [1u8, 1, 2, 2].iter().enumerate() {
            assert!(matches!(lock.key(Key::Digit(*d), &mut sys, &mut p, 1200 + i as u32), Nav::Stay));
        }
        assert!(matches!(lock.key(Key::Ok, &mut sys, &mut p, 1300), Nav::Pop));
        assert!(p.dialed.is_empty());
    }

    #[test]
    fn longer_entry_containing_911_does_not_dial() {
        let mut p = MockPlatform::new();
        let mut sys = Sys {
            prefs: Prefs::default(),
            prefs_dirty: false,
            toast: None,
            files: Default::default(),
            auto_saver: false, power_request: None,
        };
        let mut lock = Lock::new();
        for d in [5u8, 9, 1, 1] {
            lock.key(Key::Digit(d), &mut sys, &mut p, 1000);
        }
        assert!(matches!(lock.key(Key::Call, &mut sys, &mut p, 1100), Nav::Stay));
        assert!(p.dialed.is_empty());
    }

    #[test]
    fn normal_digits_do_not_dial_or_unlock() {
        let mut p = MockPlatform::new();
        let mut sys = Sys {
            prefs: Prefs::default(),
            prefs_dirty: false,
            toast: None,
            files: Default::default(),
            auto_saver: false, power_request: None,
        };
        let mut lock = Lock::new();
        let _ = lock.key(Key::Digit(1), &mut sys, &mut p, 1000);
        let _ = lock.key(Key::Digit(2), &mut sys, &mut p, 1100);
        let nav = lock.key(Key::Digit(3), &mut sys, &mut p, 1200);
        assert!(matches!(nav, Nav::Stay));
        assert!(p.dialed.is_empty());
    }
}
