//! Power: lock, restart, power off. Restart and power off ask for OK twice.
//! Holding the red key opens this page from any screen but a call.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List};

pub struct Power {
    list: List,
    armed: Option<usize>,
}

impl Power {
    pub fn new() -> Self {
        let mut list = List::new();
        list.n = 3;
        Power { list, armed: None }
    }
}

/// PID 1 is the init script (rootfs/init), which ignores the signals plain
/// `reboot`/`poweroff` send it, so both go straight to the kernel (-f) after
/// the modem service has stopped (a radio left mid-session is what makes the
/// GSM DSP assert on the next start) and the card is synced.
const SHUTDOWN: &str = "sync; sh /sdcard/.weaveros/mocord/phoned stop >/dev/null 2>&1; sync; sleep 1";

pub fn restart() {
    crate::media::save_now(); // an audiobook's place
    super::spawn(&format!("{SHUTDOWN}; reboot -f"));
}

pub fn power_off() {
    crate::media::save_now();
    super::spawn(&format!("{SHUTDOWN}; poweroff -f"));
}

const ROWS: [(&str, &str); 3] = [("Lock", "keys off until * then OK"), ("Restart", "reboot the phone"), ("Power off", "shut down")];

impl Screen for Power {
    fn title(&self) -> String {
        "Power".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), if self.armed.is_some() { "Sure?".into() } else { "OK".into() }, "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            self.armed = None;
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::Ok) => {
                let i = self.list.sel;
                if i == 0 {
                    cx.locked = true;
                    return Nav::Pop;
                }
                if self.armed != Some(i) {
                    self.armed = Some(i);
                    return Nav::Stay;
                }
                if cx.host {
                    cx.say("(PC test) would power off");
                    return Nav::Stay;
                }
                cx.say(if i == 1 { "Restarting..." } else { "Powering off..." });
                if i == 1 {
                    restart();
                } else {
                    power_off();
                }
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        g.tx(&SB20, ui::CX0, 26, "Power", t.ink);
        g.tx_fit(&R11, ui::CX0, 43, "The modem stops safely first.", ui::CX1 - ui::CX0, t.dim);
        let armed = self.armed;
        self.list.draw(g, t, ui::GUTTER, 54, W - 2 * ui::GUTTER, 3 * 40 + 6, 40, |g, i, y, sel| {
            let ic: &[u8] = if i == 0 { &ICON_LOCK } else { &ICON_POWER };
            let danger = i > 0 && armed == Some(i);
            // the icon on a small square: the accent when focused, a red
            // tint for power off
            let (bg, fg) = if danger {
                (t.danger, t.ground)
            } else if sel {
                (t.accent, t.on_accent)
            } else if i == 2 {
                (mix(t.danger, t.panel, 40), t.danger)
            } else {
                (t.card, t.ink)
            };
            g.rr(ui::CX0 - 2, y + 7, 26, 26, 8, bg, 255);
            g.icon(ui::CX0 + 4, y + 13, ic, fg);
            g.tx(if sel { &SB13 } else { &M13 }, ui::CX0 + 34, y + 18, ROWS[i].0, if danger { t.danger } else { t.ink });
            g.tx(&R11, ui::CX0 + 34, y + 32, if danger { "press OK again" } else { ROWS[i].1 }, t.dim);
        });
        let (p, ch) = cx.batt;
        let y = 196;
        ui::section(g, t, ui::GUTTER, y, "Battery");
        ui::surface(g, t, ui::GUTTER, y + 6, W - 2 * ui::GUTTER, 38, ui::R_CARD);
        ui::gauge(g, t, ui::CX0, y + 17, 150, 6, p.unwrap_or(0) as f64 / 100.0, if ch { t.ok } else { t.accent });
        g.tx_right(&M13, ui::CX1, y + 24, &p.map_or("?".into(), |p| format!("{p}%")), t.ink);
        g.tx(&R11, ui::CX0, y + 37, if ch { "Charging" } else { "On battery" }, t.dim);
    }
}
