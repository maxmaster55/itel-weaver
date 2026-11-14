//! What screens share: the context (theme, modem, settings, clock state)
//! and the Screen trait.

use crate::gfx::Canvas;
use crate::input::Ev;
use crate::modem::{Call, Event, Modem, Status};
use crate::theme::Theme;
use std::path::PathBuf;
use std::time::Instant;

pub enum Nav {
    Stay,
    Push(Box<dyn Screen>),
    Replace(Box<dyn Screen>),
    Pop,
    Home,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Normal,
    Home,
    Call,
    Lock,
    Term,
    Clock,
}

pub trait Screen {
    /// Name in the status bar.
    fn title(&self) -> String;
    /// Soft key labels: left, centre (OK), right.
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), String::new(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav;
    /// Draw the body: (0,0) is the top left of the area between the bars,
    /// BODY_H high (the whole screen below the status bar when `bare`).
    fn draw(&mut self, g: &mut Canvas, cx: &Cx);
    /// Move animations on by dt seconds; true while something moves.
    fn advance(&mut self, _dt: f64) -> bool {
        false
    }
    /// About four times a second.
    fn tick(&mut self, _cx: &mut Cx) -> Nav {
        Nav::Stay
    }
    fn event(&mut self, _e: &Event, _cx: &mut Cx) {}
    /// Shown again (pushed, or the screen above it closed).
    fn enter(&mut self, _cx: &mut Cx) {}
    fn kind(&self) -> Kind {
        Kind::Normal
    }
    /// No key bar (the body gets its height too).
    fn bare(&self) -> bool {
        false
    }
}

pub struct Prefs {
    pub theme: usize,
    pub bright: u8,
    pub keylight: bool,
}

/// Alarm and timer live here so they ring with any screen open.
#[derive(Default)]
pub struct ClockState {
    pub alarm_on: bool,
    pub alarm: (u8, u8),
    pub timer_end: Option<Instant>,
    pub timer_left: u64,
    pub timer_set: u64,
    pub sw_start: Option<Instant>,
    pub sw_acc: u64,
    pub ringing: u8, // 0 no, 1 timer, 2 alarm
    pub ring_since: Option<Instant>,
}

pub struct Cx {
    pub t: Theme,
    pub prefs: Prefs,
    pub modem: Modem,
    pub st: Status,
    pub calls: Vec<Call>,
    pub data: PathBuf,
    pub host: bool,
    pub toast: Option<String>,
    pub batt: (Option<u8>, bool),
    pub clock: ClockState,
    /// A program to hand the screen and keypad to (a wapp), set by a screen.
    pub ext: Option<Vec<String>>,
    pub locked: bool,
    pub reqid: u32,
}

impl Cx {
    pub fn path(&self, f: &str) -> PathBuf {
        self.data.join(f)
    }
    pub fn say(&mut self, s: impl Into<String>) {
        self.toast = Some(s.into());
    }
    pub fn next_id(&mut self) -> u32 {
        self.reqid += 1;
        self.reqid
    }
    pub fn load_prefs(data: &std::path::Path) -> Prefs {
        let mut p = Prefs { theme: 0, bright: 80, keylight: true };
        if let Ok(s) = std::fs::read_to_string(data.join("prefs.txt")) {
            for l in s.lines() {
                if let Some(v) = l.strip_prefix("theme=") {
                    if let Some(i) = crate::theme::ACCENTS.iter().position(|a| a.0 == v.trim()) {
                        p.theme = i;
                    }
                }
                if let Some(v) = l.strip_prefix("brightness=") {
                    p.bright = v.trim().parse().unwrap_or(80u8).clamp(10, 100);
                }
                if let Some(v) = l.strip_prefix("keylight=") {
                    p.keylight = v.trim() != "0";
                }
            }
        }
        p
    }
    pub fn save_prefs(&mut self) {
        let f = self.path("prefs.txt");
        let keep: String = std::fs::read_to_string(&f)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.starts_with("theme=") && !l.starts_with("brightness=") && !l.starts_with("keylight="))
            .map(|l| format!("{l}\n"))
            .collect();
        let s = format!("{keep}theme={}\nbrightness={}\nkeylight={}\n", crate::theme::ACCENTS[self.prefs.theme].0, self.prefs.bright, self.prefs.keylight as u8);
        match std::fs::write(&f, s) {
            Ok(_) => self.say("Saved"),
            Err(e) => self.say(format!("Cannot save: {e}")),
        }
    }
    /// Backlight and keypad light from the settings.
    pub fn apply_display(&self) {
        if self.host {
            return;
        }
        let bl = "/sys/class/backlight/ums9117-bl/";
        if let Ok(m) = std::fs::read_to_string(format!("{bl}max_brightness")) {
            if let Ok(m) = m.trim().parse::<u32>() {
                let _ = std::fs::write(format!("{bl}brightness"), format!("{}", (m * self.prefs.bright as u32 + 50) / 100));
            }
        }
        let _ = std::fs::write("/sys/class/leds/white:kbd_backlight/brightness", if self.prefs.keylight { "15" } else { "0" });
    }
    pub fn name_of(&self, num: &str) -> Option<String> {
        crate::apps::contacts::name_of(self, num)
    }
    pub fn vibrate(&self, on: bool) {
        if !self.host {
            let _ = std::fs::write("/sys/class/leds/vibrator/brightness", if on { "7" } else { "0" });
        }
    }
}
