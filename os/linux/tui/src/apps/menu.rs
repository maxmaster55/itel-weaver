//! Menu (Rune): every app as a tile in a three-column grid. The focused
//! cell is a step lighter with its icon in the accent; the focus and the
//! scroll glide on springs; OK opens.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::M11, Canvas, W};
use crate::input::{Ev, Key};
use crate::motion::{tok, Anim};
use crate::ui::{self, BODY_H};

const COLS: usize = 3;
const CW: i32 = 76;
const CH: i32 = 66;
const TILE: i32 = 40;
const X0: i32 = (W - COLS as i32 * CW) / 2;
const Y0: i32 = 4;

/// The home items but "Apps" (that list is this grid), then the extra apps.
fn home_items() -> impl Iterator<Item = (usize, &'static super::home::Item)> {
    super::home::ITEMS.iter().enumerate().filter(|(_, it)| it.name != "Apps")
}
fn count() -> usize {
    home_items().count() + super::allapps::APPS.len()
}
/// App `i`'s name and icon.
fn entry(i: usize) -> (&'static str, &'static [u8]) {
    match home_items().nth(i) {
        Some((_, it)) => (it.name, it.icon),
        None => {
            let a = &super::allapps::APPS[i - home_items().count()];
            (a.name, a.icon)
        }
    }
}
/// Where the app called `name` sits in the grid, as (row, column); tests use
/// it to reach an app with the arrow keys instead of a hard-coded path.
pub fn cell_of(name: &str) -> Option<(usize, usize)> {
    (0..count()).find(|&i| entry(i).0 == name).map(|i| (i / COLS, i % COLS))
}
fn open(i: usize, cx: &mut Cx) -> Nav {
    match home_items().nth(i) {
        Some((k, _)) => Nav::Push(super::home::open(k)),
        None => (super::allapps::APPS[i - home_items().count()].open)(cx),
    }
}

pub struct Menu {
    sel: usize,
    n: usize,
    fx: Anim,
    fy: Anim,
    scroll: Anim,
    started: bool,
}

impl Menu {
    pub fn new() -> Self {
        Menu { sel: 0, n: count(), fx: Anim::px(0.0, tok::SNAP), fy: Anim::px(0.0, tok::SNAP), scroll: Anim::px(0.0, tok::GLIDE), started: false }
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
            Ev::Press(Key::Ok) => open(self.sel, cx),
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
        let sc = self.scroll.value().round() as i32;
        let old = g.clip_local(0, 0, W, BODY_H);
        // the focus: the cell a step lighter, behind the tile and its name
        let (hx, hy) = (self.fx.value().round() as i32, self.fy.value().round() as i32 - sc);
        g.rr(hx + 3, hy, CW - 6, CH - 2, ui::R_CARD, t.sel, 255);
        let unread = cx.notifs.unread();
        for i in 0..self.n {
            let (x, y) = Menu::cell(i);
            let y = y - sc;
            if y + CH < 0 || y > BODY_H {
                continue;
            }
            let (name, icon) = entry(i);
            let on = i == self.sel;
            ui::tile(g, t, x + (CW - TILE) / 2, y + 5, TILE, icon, on);
            g.tx_fit(&M11, x + (CW - crate::gfx::tw(&M11, name).min(CW - 6)) / 2, y + TILE + 19, name, CW - 6, if on { t.ink } else { t.dim });
            if name == "Alerts" && unread > 0 {
                ui::badge(g, t, x + (CW + TILE) / 2 - 2, y + 7, unread);
            }
        }
        g.restore_clip(old);
        // scroll position
        let total = ((self.n + COLS - 1) / COLS) as i32 * CH;
        if total > BODY_H {
            let bh = (BODY_H * BODY_H / total).max(12);
            let by = sc * (BODY_H - bh) / (total - BODY_H).max(1);
            g.rr(W - 3, by, 2, bh, 1, t.line, 255);
        }
    }
}
