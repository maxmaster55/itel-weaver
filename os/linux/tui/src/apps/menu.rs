//! Menu (Soft): every app as a pastel tile in a three-column grid. The
//! focus ring and the scroll glide on springs; OK opens.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::M11, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, spring_soft, spring_ui, BODY_H};
use weaver_motion::Spring;

const COLS: usize = 3;
const CW: i32 = 76;
const CH: i32 = 72;
const TILE: i32 = 44;
const X0: i32 = (W - COLS as i32 * CW) / 2;
const Y0: i32 = 10;

/// (name, icon, open)
fn items() -> Vec<(&'static str, &'static [u8], Box<dyn Fn(&Cx) -> Box<dyn Screen>>)> {
    let mut v: Vec<(&'static str, &'static [u8], Box<dyn Fn(&Cx) -> Box<dyn Screen>>)> = Vec::new();
    for (i, it) in super::home::ITEMS.iter().enumerate() {
        // the old "Apps" list is this grid now
        if it.name == "Apps" {
            continue;
        }
        v.push((it.name, it.icon, Box::new(move |_| super::home::open(i))));
    }
    for a in super::allapps::APPS {
        v.push((a.name, a.icon, Box::new(a.open)));
    }
    v
}

pub struct Menu {
    sel: usize,
    n: usize,
    fx: Spring,
    fy: Spring,
    scroll: Spring,
    started: bool,
}

impl Menu {
    pub fn new() -> Self {
        Menu { sel: 0, n: items().len(), fx: Spring::resting(0.0, spring_ui()), fy: Spring::resting(0.0, spring_ui()), scroll: Spring::resting(0.0, spring_soft()), started: false }
    }
    fn cell(i: usize) -> (i32, i32) {
        (X0 + (i % COLS) as i32 * CW, Y0 + (i / COLS) as i32 * CH)
    }
}

impl Screen for Menu {
    fn title(&self) -> String {
        "Menu".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Open".into(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            let n = self.n;
            self.sel = match k {
                Key::Left => (self.sel + n - 1) % n,
                Key::Right => (self.sel + 1) % n,
                Key::Up => {
                    if self.sel >= COLS {
                        self.sel - COLS
                    } else {
                        // to the last row, same column (or the last item)
                        let last_row = (n - 1) / COLS;
                        (last_row * COLS + self.sel).min(n - 1)
                    }
                }
                _ => {
                    if self.sel + COLS < n {
                        self.sel + COLS
                    } else if self.sel / COLS < (n - 1) / COLS {
                        n - 1
                    } else {
                        self.sel % COLS
                    }
                }
            };
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                let it = items();
                Nav::Push((it[self.sel].2)(cx))
            }
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::Digit(d)) if d >= 1 && (d as usize) <= self.n => {
                self.sel = d as usize - 1;
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        let a = self.fx.advance(dt);
        let b = self.fy.advance(dt);
        let c = self.scroll.advance(dt);
        a | b | c
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let it = items();
        // keep the focused row in view
        let (fx, fy) = Menu::cell(self.sel);
        let rows_vis = (BODY_H - Y0) / CH;
        let row = (self.sel / COLS) as i32;
        let mut top = (self.scroll.target() / CH as f64).round() as i32;
        if row < top {
            top = row;
        }
        if row >= top + rows_vis {
            top = row - rows_vis + 1;
        }
        let target = (top * CH) as f64;
        if !self.started {
            self.started = true;
            self.fx.snap(fx as f64);
            self.fy.snap(fy as f64);
            self.scroll.snap(target);
        }
        self.fx.set_target(fx as f64);
        self.fy.set_target(fy as f64);
        self.scroll.set_target(target);
        if ui::calm() {
            self.fx.snap(fx as f64);
            self.fy.snap(fy as f64);
            self.scroll.snap(target);
        }
        let sc = self.scroll.value().round() as i32;
        let old = g.clip_local(0, 0, W, BODY_H);
        // the focus: a soft card behind the tile and its name
        let (hx, hy) = (self.fx.value().round() as i32, self.fy.value().round() as i32 - sc);
        g.rr(hx + 4, hy, CW - 8, CH - 4, 14, t.card, 255);
        g.rr_ring(hx + 2, hy, CW - 4, CH - 4, 16, 1.5, t.accent);
        for (i, (name, icon, _)) in it.iter().enumerate() {
            let (x, y) = Menu::cell(i);
            let y = y - sc;
            if y + CH < 0 || y > BODY_H {
                continue;
            }
            ui::tile(g, t, x + (CW - TILE) / 2, y + 6, TILE, i % 5, icon, false);
            g.tx_fit(&M11, x + (CW - crate::gfx::tw(&M11, name).min(CW - 6)) / 2, y + TILE + 20, name, CW - 6, if i == self.sel { t.ink } else { t.dim });
            if name == &"Alerts" && cx.notifs.unread() > 0 {
                let s = cx.notifs.unread().min(99).to_string();
                let bx = x + (CW + TILE) / 2 - 8;
                g.rr(bx, y + 1, 16, 16, 8, t.accent, 255);
                g.tx_center(&M11, bx + 8, y + 13, &s, t.on_accent);
            }
        }
        g.restore_clip(old);
        // scroll position
        let total = ((self.n + COLS - 1) / COLS) as i32 * CH;
        if total > BODY_H {
            let bh = (BODY_H * BODY_H / total).max(12);
            let by = sc * (BODY_H - bh) / (total - BODY_H).max(1);
            g.rr(W - 4, by, 3, bh, 1, t.line, 255);
        }
    }
}
