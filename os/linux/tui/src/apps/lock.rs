//! The lock screen: a big clock; * then OK unlocks. The backlight dims
//! while locked and comes back on a key.

use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui;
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
        // emergency calls without unlocking: left soft key or green
        if matches!(k, Key::SoftL | Key::Call) {
            return Nav::Push(Box::new(super::emergency::Emergency::new()));
        }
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
                    cx.mascot.react(crate::mascot::Ev::WrongPin);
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
        use crate::gfx::assets::{L60, M11, M13, R11, R13};
        use crate::gfx::{tw, H};
        let t = &cx.t;
        let (h, m, _) = crate::local_hm();
        let h = if cx.prefs.clock24 { h } else { (h + 11) % 12 + 1 };
        // the mascot rests above the clock (sleepy while locked)
        cx.mascot.draw(g, t, (W - 52) / 2, 6, 52, true, crate::ui::calm());
        g.tx_center(&L60, W / 2, 114, &format!("{h:02}:{m:02}"), t.ink);
        g.tx_center(&R13, W / 2, 134, &crate::clock_str("%A, %d %B"), t.dim);
        // the network as one quiet chip
        let net = if cx.st.registered() { cx.st.oper.clone() } else { "No network".into() };
        let bat = if cx.st.cgatt == Some(true) { format!(" \u{b7} {}", cx.st.radio()) } else { String::new() };
        let line = format!("{net}{bat}");
        let cw = (tw(&M11, &line) + 26).min(W - 40);
        let cxp = (W - cw) / 2;
        ui::surface(g, t, cxp, 144, cw, 20, 10);
        g.disc(cxp + 11, 154, 3, if cx.st.registered() { t.ok } else { t.danger });
        g.tx_fit(&M11, cxp + 19, 158, &line, cw - 26, t.ink);
        // unread alerts: up to two cards (who, not what: the text of a
        // message stays private until unlocked)
        let cy0 = 174;
        for (i, n) in cx.notifs.list.iter().filter(|n| !n.read).take(2).enumerate() {
            let y = cy0 + i as i32 * 30;
            let c = n.kind.color(t);
            ui::surface(g, t, ui::GUTTER, y, W - 2 * ui::GUTTER, 27, 10);
            g.rr(ui::GUTTER + 5, y + 4, 19, 19, 6, mix(c, t.panel, 70), 255);
            g.icon(ui::GUTTER + 7, y + 6, n.kind.icon(), c);
            let what = match n.kind {
                crate::notif::NKind::Sms => format!("Message \u{b7} {}", n.title),
                crate::notif::NKind::Missed => format!("Missed call \u{b7} {}", n.body),
                _ => n.title.clone(),
            };
            let when = super::calllog::when_str(n.when);
            let ww = tw(&R11, &when);
            g.tx_fit(&M13, ui::GUTTER + 31, y + 18, &what, ui::CX1 - ui::GUTTER - 31 - ww - 8, t.ink);
            g.tx_right(&R11, ui::CX1, y + 17, &when, t.dim);
        }
        let more = cx.notifs.unread().saturating_sub(2);
        if more > 0 {
            g.tx_center(&R11, W / 2, cy0 + 2 * 30 + 8, &format!("+{more} more"), t.dim);
        }
        // the soft key: emergency calls work while locked
        let by = H - crate::ui::BODY_Y - crate::ui::KEYBAR_H;
        g.hline(0, by, W, mix(t.ink, t.ground, 20));
        g.tx(&M11, 10, by + 17, "Emergency", t.danger);
        let hy = by - 22;
        if !cx.prefs.lock_pin.is_empty() {
            let n = self.pin.len() as i32;
            for i in 0..n.max(4) {
                let x = W / 2 - n.max(4) * 9 + i * 18 + 9;
                if i < n {
                    g.disc(x, hy - 20, 5, t.accent);
                } else {
                    g.rr_ring(x - 5, hy - 25, 11, 11, 5, 1.0, t.faint);
                }
            }
            let hint = if self.wrong > 0 { "wrong PIN, try again" } else { "PIN, then OK" };
            g.tx_center(&R11, W / 2, hy + 8, hint, if self.wrong > 0 { t.danger } else { t.dim });
            return;
        }
        // the unlock hint: the keys as caps
        let armed = self.star.is_some_and(|t| t.elapsed().as_secs() < 3);
        let (msg, k1, k2) = if armed { ("Now press", "OK", "") } else { ("Press", "*", "OK") };
        let mid = if k2.is_empty() { "" } else { "then" };
        let cap = |s: &str| if s.is_empty() { 0 } else { tw(&crate::gfx::assets::SB13, s).max(6) + 12 };
        let w = tw(&M11, msg) + 8 + cap(k1) + if mid.is_empty() { 0 } else { 8 + tw(&M11, mid) + 8 + cap(k2) };
        let mut x = (W - w) / 2;
        x += g.tx(&M11, x, hy + 9, msg, t.dim) + 8;
        x += crate::ui::keycap(g, t, x, hy, k1);
        if !mid.is_empty() {
            x += 8 + g.tx(&M11, x + 8, hy + 9, mid, t.dim) + 8;
            crate::ui::keycap(g, t, x, hy, k2);
        }
    }
}
