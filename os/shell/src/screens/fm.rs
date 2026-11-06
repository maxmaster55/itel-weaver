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

pub const DEFAULT_PRESETS: [u32; 9] = [
    88_700, 91_200, 94_900, 98_200, 100_000, 101_500, 103_000, 104_200, 107_000,
];

pub struct FmRadio {
    pub freq: u32,
    pub presets: [u32; 9],
    pub muted: bool,
    pub dial_anim: Anim,
    pub hardware_supported: bool,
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
        }
    }
}

impl Screen for FmRadio {
    fn keeps_awake(&self) -> bool {
        true
    }

    fn tick(&mut self, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        if let Some(f) = p.fm_freq() {
            self.hardware_supported = true;
            if f != self.freq {
                self.freq = f;
                self.dial_anim.to(f as f32);
            }
        } else {
            self.hardware_supported = p.set_fm_freq(self.freq);
        }
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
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
                let next = self.presets.iter().copied().find(|&f| f > self.freq)
                    .unwrap_or_else(|| (self.freq + 400).min(MAX_FREQ_KHZ));
                self.freq = next;
                self.hardware_supported = p.set_fm_freq(self.freq);
                self.dial_anim.to(self.freq as f32);
            }
            Key::Left => {
                // Seek down: prev preset or station < current
                let prev = self.presets.iter().copied().rfind(|&f| f < self.freq)
                    .unwrap_or_else(|| self.freq.saturating_sub(400).max(MIN_FREQ_KHZ));
                self.freq = prev;
                self.hardware_supported = p.set_fm_freq(self.freq);
                self.dial_anim.to(self.freq as f32);
            }
            Key::Digit(d) if (1..=9).contains(&d) => {
                let idx = (d - 1) as usize;
                self.freq = self.presets[idx];
                self.hardware_supported = p.set_fm_freq(self.freq);
                self.dial_anim.to(self.freq as f32);
            }
            Key::Ok | Key::SoftL => {
                self.muted = !self.muted;
                if self.muted {
                    sys.say("Muted");
                } else {
                    sys.say("Unmuted");
                }
            }
            Key::SoftR | Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn long(&mut self, k: Key, sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        if let Key::Digit(d) = k {
            if (1..=9).contains(&d) {
                let idx = (d - 1) as usize;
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
        ui::title(fb, ui::BODY_Y + 6, "FM Radio", P::AMBER);

        // Signal strength and stereo/mono calculation
        let (signal_bars, is_stereo) = if !self.hardware_supported {
            (0, false)
        } else {
            let dist = self.presets.iter().map(|&f| (f as i32 - self.freq as i32).abs()).min().unwrap_or(9999);
            let bars = if dist == 0 { 5 } else if dist <= 100 { 4 } else if dist <= 200 { 3 } else if dist <= 400 { 2 } else { 1 };
            let stereo = bars >= 4 && !self.muted;
            (bars, stereo)
        };

        // 5 signal strength bars
        for bar in 0..5 {
            let bx = 16 + bar * 5;
            let bh = 3 + bar * 2;
            let by = 62 - bh;
            let c = if bar < signal_bars { crate::screens::GREEN } else { ui::SEAM };
            fb.rect(bx, by, 3, bh, c);
        }

        // Stereo / mono badge
        let mode_str = if is_stereo { "STEREO" } else { "MONO" };
        let mode_c = if is_stereo { P::COLD } else { P::DIM };
        text::small(|| text::right(fb, W as i32 - 16, 52, mode_str, mode_c));

        // Frequency readout in clean characters
        let mhz_main = self.freq / 1000;
        let mhz_dec = (self.freq % 1000) / 100;
        let freq_str = format!("{}.{}", mhz_main, mhz_dec);
        let s = 1;
        let fw = glyph::advance(s, &freq_str);
        let fx = (40 - fw - 4) / 2;
        glyph::text(fb, fx.max(2), 11, s, &freq_str, if self.muted { P::DIM } else { P::INK });
        text::draw(fb, (fx + fw + 2) * 6, 80, "MHz", P::AMBER);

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
        fb.rect(needle_x - 1, 116, 3, 30, P::AMBER);

        // Presets row 1..9
        let start_px = 12;
        let btn_w = 21;
        let btn_gap = 3;
        for i in 0..9 {
            let bx = start_px + i as i32 * (btn_w + btn_gap);
            let by = 162;
            let active = self.freq == self.presets[i];
            let bg = if active { P::AMBER } else { ui::SURFACE };
            let fg = if active { P::BG } else { P::INK };
            fb.rect(bx, by, btn_w, 20, bg);
            let digit = [(b'1' + i as u8) as char];
            let d_str: String = digit.iter().collect();
            text::centred(fb, bx + btn_w / 2, by + 4, &d_str, fg);
        }

        // Status or guidance at bottom
        if !self.hardware_supported {
            text::wrap(Some(fb), 14, 200, 26, "FM radio requires MOCOR driver and headphone antenna.", 0, 3, P::AMBER);
        } else if self.muted {
            text::centred(fb, W as i32 / 2, 200, "[MUTED]", P::AMBER);
            text::centred(fb, W as i32 / 2, 218, "Press Soft L to unmute", P::DIM);
        } else {
            text::centred(fb, W as i32 / 2, 198, "Left/Right: Seek  Up/Down: Tune", P::DIM);
            text::centred(fb, W as i32 / 2, 216, "1-9: Presets (hold to save)", P::DIM);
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
            auto_saver: false,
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

        // Tune Up to 90.0 MHz then long-press 1 to save
        radio.freq = 90_000;
        radio.long(Key::Digit(1), &mut sys, &mut p, 1300);
        assert_eq!(radio.presets[0], 90_000);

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
