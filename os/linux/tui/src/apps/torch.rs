//! Torch: the camera flash LED (white:flash), OK toggles.

use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::motion::{tok, Anim};

const LED: &str = "/sys/class/leds/white:flash/brightness";

pub struct Torch {
    on: bool,
    glow: Anim,
}

impl Torch {
    pub fn new() -> Self {
        Torch { on: false, glow: Anim::frac(0.0, tok::SETTLE) }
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
    // The LED stays lit with the screen off, so the torch must not hold the
    // screen on (or the keys unlocked): pocket presses and battery.
    fn keeps_awake(&self) -> bool {
        false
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
        // the glow: soft rings that grow with the spring
        for k in (1..5).rev() {
            let r = 34 + ((k * 12) as f64 * a) as i32;
            if a > 0.01 {
                g.disc(cx0, cy, r, mix(t.warn, t.ground, ((5 - k) * 18) as u32));
            }
        }
        g.disc(cx0, cy, 35, if self.on { t.warn } else { t.edge });
        g.disc(cx0, cy, 34, if self.on { t.warn } else { t.panel });
        g.icon(cx0 - 10, cy - 10, icon20(&ICON_TORCH), if self.on { t.ground } else { t.ink });
        g.tx_center(&SB16, W / 2, 200, if self.on { "On" } else { "Off" }, if self.on { t.warn } else { t.ink });
        g.tx_center(&R11, W / 2, 218, "OK switches the flash LED", t.dim);
    }
}
