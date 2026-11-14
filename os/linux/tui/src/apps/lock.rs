//! The lock screen: a big clock; * then OK unlocks. The backlight dims
//! while locked and comes back on a key.

use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{mix, Canvas, W};
use crate::input::{Ev, Key};
use std::time::Instant;

pub struct Lock {
    star: Option<Instant>,
    woke: Instant,
    dim: bool,
}

impl Lock {
    pub fn new() -> Self {
        Lock { star: None, woke: Instant::now(), dim: false }
    }
    fn light(&mut self, cx: &Cx, on: bool) {
        if self.dim == !on || cx.host {
            return;
        }
        self.dim = !on;
        if on {
            cx.apply_display();
        } else {
            let _ = std::fs::write("/sys/class/backlight/ums9117-bl/brightness", "0");
            let _ = std::fs::write("/sys/class/leds/white:kbd_backlight/brightness", "0");
        }
    }
}

impl Screen for Lock {
    fn title(&self) -> String {
        "Locked".into()
    }
    fn kind(&self) -> Kind {
        Kind::Lock
    }
    fn bare(&self) -> bool {
        true
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        let Ev::Press(k) = e else { return Nav::Stay };
        self.woke = Instant::now();
        self.light(cx, true);
        match k {
            Key::Star => self.star = Some(Instant::now()),
            Key::Ok if self.star.is_some_and(|t| t.elapsed().as_secs() < 3) => {
                cx.locked = false;
                return Nav::Pop;
            }
            _ => self.star = None,
        }
        Nav::Stay
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if !cx.locked {
            self.light(cx, true);
            return Nav::Pop;
        }
        if self.woke.elapsed().as_secs() > 8 {
            self.light(cx, false);
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let (h, m, s) = crate::local_hm();
        let cell = 9;
        let txt = format!("{h:02}:{m:02}");
        let tw = 4 * (3 * cell + 3) + cell + 2;
        g.block_digits((W - tw) / 2, 70, &txt, cell, t.accent, mix(t.accent, t.ground, 140), t.panel, s % 2 == 0);
        g.text_center(W / 2, 128, &crate::clock_str("%A %d %B"), t.ink);
        let net = if cx.st.registered() { cx.st.oper.clone() } else { "no network".into() };
        g.text_center(W / 2, 144, &net, t.dim);
        let unread = "";
        let _ = unread;
        let hint = if self.star.is_some_and(|t| t.elapsed().as_secs() < 3) { "now press OK" } else { "press * then OK to unlock" };
        g.text_center(W / 2, 260, hint, if self.star.is_some() { t.accent } else { t.dim });
    }
}
