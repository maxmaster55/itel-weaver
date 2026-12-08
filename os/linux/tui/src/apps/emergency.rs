//! The emergency dialler: from the lock screen, without unlocking, and
//! without a SIM. In the core (it must work without the card).

use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::incall;
use crate::input::{Ev, Key};
use crate::ui::{self, BODY_H};

/// Emergency calls only: from the lock screen, without unlocking.
pub struct Emergency {
    num: String,
}
impl Emergency {
    pub fn new() -> Self {
        Emergency { num: String::new() }
    }
}
impl Screen for Emergency {
    fn title(&self) -> String {
        "Emergency call".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Call".into(), if self.num.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Digit(d)) if self.num.len() < 6 => self.num.push((b'0' + d) as char),
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) => {
                if self.num.pop().is_none() {
                    return Nav::Pop;
                }
            }
            Ev::Press(Key::Ok | Key::Call) => {
                if incall::is_emergency(&self.num) {
                    return Nav::Replace(Box::new(super::call::CallScreen::new(Some(self.num.clone()))));
                }
                cx.say("Emergency numbers only: 112 122 123 180");
            }
            Ev::Press(Key::End) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        g.rr(ui::GUTTER, 8, W - 2 * ui::GUTTER, 26, 13, crate::gfx::mix(t.danger, t.ground, 60), 255);
        g.tx_center(&M13, W / 2, 26, "Emergency calls only", t.ink);
        if self.num.is_empty() {
            g.tx_center(&R13, W / 2, 80, "Type the number", t.dim);
        } else {
            let ok = incall::is_emergency(&self.num);
            g.tx_center(&SB28, W / 2, 86, &self.num, if ok { t.danger } else { t.ink });
        }
        let lines = [("112", "emergency (GSM)"), ("122", "police"), ("123", "ambulance"), ("180", "fire")];
        for (i, (n, what)) in lines.iter().enumerate() {
            let y = 120 + i as i32 * 26;
            g.rr(ui::GUTTER, y, W - 2 * ui::GUTTER, 22, ui::R_ROW, t.panel, 255);
            g.tx(&M13, ui::CX0, y + 16, n, t.ink);
            g.tx(&R11, ui::CX0 + 40, y + 15, what, t.dim);
        }
        g.tx_center(&R11, W / 2, BODY_H - 8, "works without a SIM and while locked", t.dim);
    }
}
