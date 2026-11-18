//! Power: lock, restart, power off. Restart and power off ask for OK twice.
//! Holding the red key opens this page from any screen but a call.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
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
        ui::panel(g, t, 2, 6, W - 4, 3 * 30 + 12, "power");
        let armed = self.armed;
        self.list.draw(g, t, ui::GUTTER + 2, 16, W - 2 * ui::GUTTER - 4, 3 * 30 - 4, 30, |g, i, y, sel| {
            let ic: &[u8] = if i == 0 { &ICON_LOCK } else { &ICON_POWER };
            let danger = i > 0 && armed == Some(i);
            g.icon(14, y + 8, ic, if danger { t.danger } else if sel { t.accent } else { t.dim });
            g.text(30, y + 5, ROWS[i].0, if danger { t.danger } else { t.ink });
            g.text(30, y + 17, if danger { "press OK again" } else { ROWS[i].1 }, t.dim);
        });
        ui::panel(g, t, 2, 116, W - 4, 44, "battery");
        let (p, ch) = cx.batt;
        ui::gauge(g, t, 10, 130, 160, 8, p.unwrap_or(0) as f64 / 100.0, if ch { t.ok } else { t.accent });
        g.text_right(ui::CX1, 130, &p.map_or("?".into(), |p| format!("{p}%")), t.ink);
        g.text(ui::CX0, 144, if ch { "charging" } else { "on battery" }, t.dim);
    }
}
