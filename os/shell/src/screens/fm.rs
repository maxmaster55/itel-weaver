//! FM Radio application screen: interactive frequency tuner with analog scale,
//! presets 1-9, stereo/mono indicator, signal strength, fine-tuning and seek.

use alloc::format;
use alloc::string::String;

use wp_living::{glyph, palette as P, text, Framebuffer, W};

use crate::motion::Anim;
use crate::platform::{Key, Platform};
use crate::ui::{self, Ctx};
use crate::{Nav, Screen, Sys};

pub const MIN_FREQ_KHZ: u32 = 87_500;
pub const MAX_FREQ_KHZ: u32 = 108_000;
pub const STEP_KHZ: u32 = 100; // 0.1 MHz

/// Radio accent: cold cyan (amber is reserved for decisions).
const ACCENT: [u8; 3] = P::COLD;

pub const DEFAULT_PRESETS: [u32; 9] = [
    88_700, 91_200, 94_900, 98_200, 100_000, 101_500, 103_000, 104_200, 107_000,
];

pub struct FmRadio {
    pub freq: u32,
    pub presets: [u32; 9],
    pub muted: bool,
    pub dial_anim: Anim,
    pub hardware_supported: bool,
    /// The receiver was switched on (first tick).
    started: bool,
    /// Measured reception from the platform; None when not measured.
    signal: Option<(u8, bool)>,
    /// Frequency before the last digit press, so holding a digit saves
    /// the station you were on, not the preset the press tuned to.
    before_press: Option<u32>,
}

impl Default for FmRadio {
    fn default() -> Self {
        Self::new()
    }
}

impl FmRadio {
    pub fn new() -> Self {
        let initial_freq = 94_900;
        let mut dial_anim = Anim::snappy(initial_freq as f32);
        dial_anim.to(initial_freq as f32);
        FmRadio {
            freq: initial_freq,
            presets: DEFAULT_PRESETS,
            muted: false,
            dial_anim,
            hardware_supported: true,
            started: false,
            signal: None,
            before_press: None,
        }
    }
}

impl Screen for FmRadio {
    fn keeps_awake(&self) -> bool {
        true
    }

    fn tick(&mut self, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        // Switch on and tune once; after that only read the signal.
        if !self.started {
            self.started = true;
            let on = p.set_fm_power(true);
            if let Some(f) = p.fm_freq() {
                self.freq = f;
                self.dial_anim.to(f as f32);
            }
            self.hardware_supported = p.set_fm_freq(self.freq) || on;
        }
        self.signal = if self.hardware_supported { p.fm_signal() } else { None };
    }

    fn leave(&mut self, p: &mut dyn Platform) {
        if self.hardware_supported {
            p.set_fm_power(false);
        }
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        if !matches!(k, Key::Digit(_)) {
            self.before_press = None;
        }
        match k {
            Key::Up => {
                self.freq = (self.freq + STEP_KHZ).min(MAX_FREQ_KHZ);
                self.hardware_supported = p.set_fm_freq(self.freq);
                self.dial_anim.to(self.freq as f32);
            }
            Key::Down => {
                self.freq = self.freq.saturating_sub(STEP_KHZ).max(MIN_FREQ_KHZ);
                self.hardware_supported = p.set_fm_freq(self.freq);
                self.dial_anim.to(self.freq as f32);
            }
            Key::Right => {
                // Seek up: next preset or station > current
                let next = self.presets.iter().copied().filter(|&f| f > self.freq).min()
                    .unwrap_or_else(|| (self.freq + 400).min(MAX_FREQ_KHZ));
                self.freq = next;
                self.hardware_supported = p.set_fm_freq(self.freq);
                self.dial_anim.to(self.freq as f32);
            }
            Key::Left => {
                // Seek down: prev preset or station < current
                let prev = self.presets.iter().copied().filter(|&f| f < self.freq).max()
                    .unwrap_or_else(|| self.freq.saturating_sub(400).max(MIN_FREQ_KHZ));
                self.freq = prev;
                self.hardware_supported = p.set_fm_freq(self.freq);
                self.dial_anim.to(self.freq as f32);
            }
            Key::Digit(d) if (1..=9).contains(&d) => {
                let idx = (d - 1) as usize;
                self.before_press = Some(self.freq);
                self.freq = self.presets[idx];
                self.hardware_supported = p.set_fm_freq(self.freq);
                self.dial_anim.to(self.freq as f32);
            }
            Key::Ok | Key::SoftL => {
                if p.set_fm_mute(!self.muted) {
                    self.muted = !self.muted;
                    sys.say(if self.muted { "Muted" } else { "Unmuted" });
                } else {
                    sys.say("Mute is not available in this build.");
                }
            }
            Key::SoftR => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn long(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        if let Key::Digit(d) = k {
            if (1..=9).contains(&d) {
                let idx = (d - 1) as usize;
                // The press already tuned to the preset: go back to the
                // station you were on and store that one.
                if let Some(f) = self.before_press.take() {
                    self.freq = f;
                    self.hardware_supported = p.set_fm_freq(f);
                    self.dial_anim.to(f as f32);
                }
                self.presets[idx] = self.freq;
                sys.say(&format!("Saved preset {}: {}.{} MHz", d, self.freq / 1000, (self.freq % 1000) / 100));
            }
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        (if self.muted { "Unmute" } else { "Mute" }, "", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "FM Radio", ACCENT);

        // Signal bars and stereo badge only when the receiver measures
        // them; nothing is made up.
        if let Some((bars, stereo)) = self.signal {
            for bar in 0..5 {
                let bx = 16 + bar * 5;
                let bh = 3 + bar * 2;
                let by = 62 - bh;
                let c = if bar < bars as i32 { crate::screens::GREEN } else { ui::SEAM };
                fb.rect(bx, by, 3, bh, c);
            }
            let (mode_str, mode_c) = if stereo { ("STEREO", P::COLD) } else { ("MONO", P::DIM) };
            text::small(|| text::right(fb, W as i32 - 16, 52, mode_str, mode_c));
        }

        // Frequency readout in clean characters
        let mhz_main = self.freq / 1000;
        let mhz_dec = (self.freq % 1000) / 100;
        let freq_str = format!("{}.{}", mhz_main, mhz_dec);
        let s = 1;
        let fw = glyph::advance(s, &freq_str);
        let fx = (40 - fw - 4) / 2;
        glyph::text(fb, fx.max(2), 11, s, &freq_str, if self.muted { P::DIM } else { P::INK });
        text::draw(fb, (fx + fw + 2) * 6, 80, "MHz", ACCENT);

        // Analog dial ruler
        fb.rect(16, 118, W as i32 - 32, 28, ui::SURFACE);
        // Ticks
        for mhz in 88..=108 {
            let f = mhz * 1000;
            let pct = (f as f32 - MIN_FREQ_KHZ as f32) / (MAX_FREQ_KHZ - MIN_FREQ_KHZ) as f32;
            let tx = 20 + (pct * (W as f32 - 40.0)) as i32;
            let is_major = mhz % 4 == 0;
            let th = if is_major { 10 } else { 5 };
            fb.rect(tx, 118, 1, th, ui::SEAM);
            if is_major && mhz <= 108 {
                let s = format!("{}", mhz);
                text::small(|| text::centred(fb, tx, 132, &s, P::DIM));
            }
        }

        // Dial needle
        let needle_f = self.dial_anim.at(cx.now, cx.policy);
        let pct = (needle_f - MIN_FREQ_KHZ as f32) / (MAX_FREQ_KHZ - MIN_FREQ_KHZ) as f32;
        let needle_x = 20 + (pct * (W as f32 - 40.0)).clamp(0.0, W as f32 - 40.0) as i32;
        fb.rect(needle_x - 1, 116, 3, 30, ACCENT);

        // Presets row 1..9
        let start_px = 12;
        let btn_w = 21;
        let btn_gap = 3;
        for i in 0..9 {
            let bx = start_px + i as i32 * (btn_w + btn_gap);
            let by = 162;
            let active = self.freq == self.presets[i];
            let bg = if active { ACCENT } else { ui::SURFACE };
            let fg = if active { P::BG } else { P::INK };
            fb.rect(bx, by, btn_w, 20, bg);
            let digit = [(b'1' + i as u8) as char];
            let d_str: String = digit.iter().collect();
            text::centred(fb, bx + btn_w / 2, by + 4, &d_str, fg);
        }

        // Status or guidance at bottom
        let cols = ((W as i32 - 28) / text::adv()) as usize;
        if !self.hardware_supported {
            text::wrap(Some(fb), 14, 196, cols, "FM radio needs the MOCOR build and headphones (the antenna).", 0, 3, P::DIM);
        } else if self.muted {
            text::centred(fb, W as i32 / 2, 200, "[MUTED]", P::INK);
            text::centred(fb, W as i32 / 2, 200 + text::line() + 4, "Left soft: unmute", P::DIM);
        } else {
            // Two short lines fit every text size.
            let l = text::line() + 2;
            text::centred(fb, W as i32 / 2, 194, "< > seek   ^ v tune", P::DIM);
            text::centred(fb, W as i32 / 2, 194 + l, "1-9 preset, hold: save", P::DIM);
        }

        self.dial_anim.active()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::MockPlatform;
    use crate::prefs::Prefs;

    #[test]
    fn fm_tuning_presets_and_mute() {
        let mut p = MockPlatform::new();
        let mut sys = Sys {
            prefs: Prefs::default(),
            prefs_dirty: false,
            toast: None,
            files: Default::default(),
            auto_saver: false, low_latched: false, snooze: None,
        };
        let mut radio = FmRadio::new();
        assert_eq!(radio.freq, 94_900);

        // Fine tune Up
        radio.key(Key::Up, &mut sys, &mut p, 1000);
        assert_eq!(radio.freq, 95_000);
        assert_eq!(p.fm_freq, Some(95_000));

        // Fine tune Down
        radio.key(Key::Down, &mut sys, &mut p, 1100);
        assert_eq!(radio.freq, 94_900);

        // Tune to preset 1 (88.7 MHz)
        radio.key(Key::Digit(1), &mut sys, &mut p, 1200);
        assert_eq!(radio.freq, 88_700);

        // On 90.0 MHz, hold 1: the press tunes to preset 1 first, the
        // hold goes back and stores 90.0 in preset 1.
        radio.freq = 90_000;
        radio.key(Key::Digit(1), &mut sys, &mut p, 1250);
        radio.long(Key::Digit(1), &mut sys, &mut p, 1300);
        assert_eq!(radio.presets[0], 90_000);
        assert_eq!(radio.freq, 90_000);
        assert_eq!(p.fm_freq, Some(90_000));

        // Leaving switches the receiver off.
        radio.tick(&mut sys, &mut p, 1320);
        assert!(p.fm_power);
        radio.leave(&mut p);
        assert!(!p.fm_power);

        // Mute toggle
        assert!(!radio.muted);
        radio.key(Key::Ok, &mut sys, &mut p, 1400);
        assert!(radio.muted);
        radio.key(Key::SoftL, &mut sys, &mut p, 1500);
        assert!(!radio.muted);

        // Hardware unavailable feedback
        p.fm_supported = false;
        radio.key(Key::Up, &mut sys, &mut p, 1600);
        assert!(!radio.hardware_supported);
    }
}
