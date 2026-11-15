//! Alerts: the notification list (crate::notif). OK opens what it is about
//! (the chat for a message, a call back for a missed call), left soft key
//! removes one, long left clears all. Opening the screen marks all read.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::notif::NKind;
use crate::ui::{self, List, BODY_H};

pub struct Alerts {
    list: List,
}

impl Alerts {
    pub fn new() -> Self {
        Alerts { list: List::new() }
    }
}

impl Screen for Alerts {
    fn title(&self) -> String {
        "Alerts".into()
    }
    fn keys(&self, cx: &Cx) -> (String, String, String) {
        if cx.notifs.list.is_empty() {
            (String::new(), String::new(), "Back".into())
        } else {
            ("Remove".into(), "Open".into(), "Back".into())
        }
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.list.n = cx.notifs.list.len();
        self.list.set(self.list.sel);
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        let cur = cx.notifs.list.get(self.list.sel).cloned();
        match (e, cur) {
            (Ev::Press(Key::SoftR), _) => {
                cx.notifs.mark_all_read();
                Nav::Pop
            }
            (Ev::Long(Key::SoftL), Some(_)) => {
                cx.notifs.clear();
                self.list.n = 0;
                cx.say("Alerts cleared");
                Nav::Stay
            }
            (Ev::Press(Key::SoftL), Some(_)) => {
                cx.notifs.remove(self.list.sel);
                self.list.n = cx.notifs.list.len();
                self.list.set(self.list.sel);
                Nav::Stay
            }
            (Ev::Press(Key::Ok), Some(n)) => {
                cx.notifs.mark_all_read();
                match n.kind {
                    NKind::Sms if !n.num.is_empty() => Nav::Push(Box::new(super::msgs::Chat::new(n.num))),
                    NKind::Missed if !n.num.is_empty() && n.num != "?" => Nav::Push(Box::new(super::calllog::CallLog::new())),
                    _ => Nav::Stay,
                }
            }
            (Ev::Press(Key::Call), Some(n)) if !n.num.is_empty() && n.num != "?" => {
                cx.notifs.mark_all_read();
                Nav::Push(Box::new(super::call::CallScreen::new(Some(n.num))))
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        use crate::gfx::assets::{M13, R11};
        let items = &cx.notifs.list;
        if items.is_empty() {
            ui::empty(g, t, cx, "All caught up", "nothing new");
            return;
        }
        self.list.n = items.len();
        self.list.draw(g, t, ui::GUTTER, 2, W - 2 * ui::GUTTER, BODY_H - 4, 40, |g, i, y, _sel| {
            let it = &items[i];
            let c = it.kind.color(t);
            g.rr(14, y + 7, 26, 26, 9, crate::gfx::mix(c, t.ground, 60), 255);
            g.icon(19, y + 12, it.kind.icon(), c);
            let when = super::calllog::when_str(it.when);
            let ww = crate::gfx::tw(&R11, &when);
            g.tx_fit(&M13, 48, y + 18, &it.title, W - 64 - ww - 12, t.ink);
            g.tx_right(&R11, ui::CX1, y + 17, &when, t.dim);
            if !it.read {
                g.disc(ui::CX1 - 6 - ww, y + 13, 3, t.accent);
            }
            g.tx_fit(&R11, 48, y + 32, &it.body, W - 62 - 4, t.dim);
        });
    }
}
