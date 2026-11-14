//! Torch: the camera flash LED (white:flash), OK toggles.

use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui;
use weaver_motion::Spring;

const LED: &str = "/sys/class/leds/white:flash/brightness";

pub struct Torch {
    on: bool,
    glow: Spring,
}

impl Torch {
    pub fn new() -> Self {
        Torch { on: false, glow: Spring::resting(0.0, ui::spring_soft()) }
    }
    fn set(&mut self, cx: &Cx, on: bool) {
        self.on = on;
        self.glow.set_target(if on { 1.0 } else { 0.0 });
        if !cx.host {
            let max = std::fs::read_to_string("/sys/class/leds/white:flash/max_brightness").ok().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(1);
            let _ = std::fs::write(LED, if on { max.to_string() } else { "0".into() });
        }
    }
}

impl Screen for Torch {
    fn title(&self) -> String {
        "Torch".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), if self.on { "Off".into() } else { "On".into() }, "Back".into())
    }
    fn enter(&mut self, _cx: &mut Cx) {
        self.on = std::fs::read_to_string(LED).map(|s| s.trim() != "0").unwrap_or(false);
        self.glow.snap(if self.on { 1.0 } else { 0.0 });
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Ok) => {
                let on = !self.on;
                self.set(cx, on);
                Nav::Stay
            }
            Ev::Press(Key::SoftR) => Nav::Pop,
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.glow.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let a = self.glow.value().clamp(0.0, 1.2);
        let cx0 = W / 2;
        let cy = 110;
        // light rays grow with the spring
        for k in (1..6).rev() {
            let r = (k * 14) as f64 * a;
            let r = r as i32;
            if r > 0 {
                let c = mix(t.warn, t.ground, (60 - k * 10).max(0) as u32 * 255 / 60);
                g.rfill(cx0 - r, cy - r, 2 * r, 2 * r, c);
            }
        }
        g.rfill(cx0 - 22, cy - 22, 44, 44, if self.on { t.warn } else { t.panel });
        g.rbox(cx0 - 22, cy - 22, 44, 44, t.line);
        g.icon(cx0 - 7, cy - 7, &ICON_TORCH, if self.on { t.ground } else { t.dim });
        g.text_center(W / 2, 200, if self.on { "on" } else { "off" }, if self.on { t.warn } else { t.dim });
        g.text_center(W / 2, 220, "OK switches the flash LED", t.faint);
    }
}
