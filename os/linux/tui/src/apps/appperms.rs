//! Settings > Apps: what each app was allowed (calls, SMS, microphone,
//! internet, contacts). OK switches allow/deny; Forget makes the app ask
//! again next time. Kept in <data>/wapps/perms.txt (crate::devapi::perms).

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::devapi::perms;
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H};

pub struct AppPerms {
    list: List,
    rows: Vec<(String, String, bool)>,
}

impl AppPerms {
    pub fn new() -> Self {
        AppPerms { list: List::new(), rows: Vec::new() }
    }
    fn reload(&mut self, cx: &Cx) {
        self.rows = perms::load(&cx.data);
        self.rows.sort();
        self.list.n = self.rows.len();
        self.list.set(self.list.sel.min(self.rows.len().saturating_sub(1)));
    }
}

impl Screen for AppPerms {
    fn title(&self) -> String {
        "Apps".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        match self.rows.get(self.list.sel) {
            Some((_, _, ok)) => ("Forget".into(), if *ok { "Deny".into() } else { "Allow".into() }, "Back".into()),
            None => (String::new(), String::new(), "Back".into()),
        }
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.reload(cx);
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        let cur = self.rows.get(self.list.sel).cloned();
        match (e, cur) {
            (Ev::Press(Key::SoftR), _) => return Nav::Pop,
            (Ev::Press(Key::Ok), Some((a, p, ok))) => {
                perms::set(&cx.data, &a, &p, Some(!ok));
                cx.say(format!("{a}: {p} {}", if ok { "denied" } else { "allowed" }));
            }
            (Ev::Press(Key::SoftL), Some((a, p, _))) => {
                perms::set(&cx.data, &a, &p, None);
                cx.say(format!("{a} will ask again"));
            }
            _ => return Nav::Stay,
        }
        self.reload(cx);
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        if self.rows.is_empty() {
            ui::empty(g, t, cx, "No app permissions yet", "apps ask the first time they need one");
            return;
        }
        let rows = &self.rows;
        self.list.draw(g, t, ui::GUTTER, 2, W - 2 * ui::GUTTER, BODY_H - 4, 38, |g, i, y, _sel| {
            let (a, p, ok) = &rows[i];
            let c = if *ok { t.ok } else { t.danger };
            g.tx_fit(&M13, ui::CX0, y + 17, a, W - 2 * ui::CX0 - 60, t.ink);
            g.tx_right(&R11, ui::CX1, y + 17, if *ok { "allowed" } else { "denied" }, c);
            g.tx_fit(&R11, ui::CX0, y + 31, perms::what(p), W - 2 * ui::CX0, t.dim);
        });
    }
}
