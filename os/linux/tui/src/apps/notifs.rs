//! Alerts: the notification list (crate::notif). OK opens what it is about
//! (the chat for a message, a call back for a missed call), left soft key
//! removes one, long left clears all. Opening the screen marks all read.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::notif::NKind;
use crate::ui::{self, List, BODY_H, ROW};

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
        let n = cx.notifs.unread();
        let head = if n > 0 { format!("{n} new") } else { "notifications".to_string() };
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &head);
        let items = &cx.notifs.list;
        if items.is_empty() {
            g.icon(W / 2 - 7, 40, &crate::gfx::assets::ICON_BELL, t.faint);
            g.text_center(W / 2, 62, "nothing new", t.dim);
            return;
        }
        self.list.n = items.len();
        self.list.draw(g, t, 4, 12, W - 10, BODY_H - 20, ROW + 12, |g, i, y, _sel| {
            let it = &items[i];
            let c = it.kind.color(t);
            g.icon(8, y + 6, it.kind.icon(), c);
            if !it.read {
                ui::dot(g, W - 50, y + 5, t.accent);
            }
            g.text_fit(28, y + 3, &it.title, 22, if it.read { t.ink } else { c });
            g.text_right(W - 12, y + 3, &super::calllog::when_str(it.when), t.dim);
            g.text_fit(28, y + 14, &it.body, 34, t.dim);
        });
    }
}
