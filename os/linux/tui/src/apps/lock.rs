//! The lock screen: a big clock; * then OK unlocks. The backlight dims
//! while locked and comes back on a key.

use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{mix, Canvas, W};
use crate::input::{Ev, Key};
use std::time::Instant;

pub struct Lock {
    pin: String,
    wrong: u8,
    star: Option<Instant>,
    woke: Instant,
    dim: bool,
}

impl Lock {
    pub fn new() -> Self {
        Lock { pin: String::new(), wrong: 0, star: None, woke: Instant::now(), dim: false }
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
        if !cx.prefs.lock_pin.is_empty() {
            // phone lock: the PIN, then OK
            match k {
                Key::Digit(d) if self.pin.len() < 8 => self.pin.push((b'0' + d) as char),
                Key::SoftR => {
                    self.pin.pop();
                }
                Key::Ok => {
                    if self.pin == cx.prefs.lock_pin {
                        cx.locked = false;
                        return Nav::Pop;
                    }
                    self.pin.clear();
                    self.wrong += 1;
                }
                _ => {}
            }
            return Nav::Stay;
        }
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
        let h = if cx.prefs.clock24 { h } else { (h + 11) % 12 + 1 };
        // the mascot rests above the clock (sleepy while locked)
        cx.mascot.draw(g, t, (W - 72) / 2, 0, 72, true, crate::ui::calm());
        let cell = 9;
        let txt = format!("{h:02}:{m:02}");
        let tw = 4 * (3 * cell + 3) + cell + 2;
        g.block_digits((W - tw) / 2, 70, &txt, cell, t.accent, mix(t.accent, t.ground, 140), t.panel, s % 2 == 0);
        g.text_center(W / 2, 128, &crate::clock_str("%A %d %B"), t.ink);
        let net = if cx.st.registered() { cx.st.oper.clone() } else { "no network".into() };
        g.text_center(W / 2, 144, &net, t.dim);
        // unread alerts: up to three small cards (who, not what: the text
        // of a message stays private until unlocked)
        let unread: Vec<&crate::notif::Notif> = cx.notifs.list.iter().filter(|n| !n.read).take(3).collect();
        for (i, n) in unread.iter().enumerate() {
            let y = 158 + i as i32 * 19;
            let c = n.kind.color(t);
            g.rfill(16, y, W - 32, 17, t.panel);
            g.fill(16, y + 3, 2, 11, c);
            g.icon(22, y + 1, n.kind.icon(), c);
            let what = match n.kind {
                crate::notif::NKind::Sms => format!("Message: {}", n.title),
                crate::notif::NKind::Missed => format!("Missed call: {}", n.body),
                _ => n.title.clone(),
            };
            g.text_fit(40, y + 4, &what, ((W - 32 - 60) / 6) as usize, t.ink);
            g.text_right(W - 20, y + 4, &super::calllog::when_str(n.when), t.dim);
        }
        let more = cx.notifs.unread().saturating_sub(3);
        if more > 0 {
            g.text_center(W / 2, 158 + 3 * 19, &format!("+{more} more"), t.dim);
        }
        if !cx.prefs.lock_pin.is_empty() {
            let n = self.pin.len() as i32;
            for i in 0..n.max(4) {
                let x = W / 2 - n.max(4) * 8 + i * 16 + 3;
                if i < n {
                    g.rfill(x, 220, 10, 10, t.accent);
                } else {
                    g.rbox(x, 220, 10, 10, t.faint);
                }
            }
            let hint = if self.wrong > 0 { "wrong PIN, try again" } else { "PIN, then OK" };
            g.text_center(W / 2, 260, hint, if self.wrong > 0 { t.danger } else { t.dim });
            return;
        }
        let hint = if self.star.is_some_and(|t| t.elapsed().as_secs() < 3) { "now press OK" } else { "press * then OK to unlock" };
        g.text_center(W / 2, 260, hint, if self.star.is_some() { t.accent } else { t.dim });
    }
}
