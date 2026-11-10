//! The app grid: 3 x 4 tiles. The focus frame glides between tiles on a
//! spring and the focused icon grows and glows; the others rest dim.

use wp_living::{palette as P, text, Framebuffer, W};

use crate::motion::Anim;
use crate::platform::{Key, Platform};
use crate::screens::{self, App, APPS};
use crate::ui::{self, Ctx};
use crate::{Nav, Screen, Sys};

const COLS: usize = 3;
const TILE_W: i32 = 80;
const TILE_H: i32 = 71;

pub struct Launcher {
    sel: usize,
    fx: Anim,
    fy: Anim,
    pop: Anim,
    last_sel: usize,
}

impl Default for Launcher {
    fn default() -> Self {
        Self::new()
    }
}

fn tile_xy(i: usize) -> (f32, f32) {
    ((i % COLS) as f32 * TILE_W as f32, (i / COLS) as f32 * TILE_H as f32)
}

impl Launcher {
    pub fn new() -> Self {
        let mut pop = Anim::new(0.0, 0.45, 0.35);
        pop.to(1.0);
        Launcher { sel: 0, fx: Anim::snappy(0.0), fy: Anim::snappy(0.0), pop, last_sel: 0 }
    }

    pub fn open(app: App) -> Nav {
        Nav::Push(screens::open(app))
    }
}

impl Screen for Launcher {
    fn key(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        let n = APPS.len();
        match k {
            Key::Left => self.sel = (self.sel + n - 1) % n,
            Key::Right => self.sel = (self.sel + 1) % n,
            Key::Up => self.sel = (self.sel + n - COLS) % n,
            Key::Down => self.sel = (self.sel + COLS) % n,
            Key::Ok | Key::SoftL => return Self::open(APPS[self.sel].app),
            Key::Digit(d) if d >= 1 && (d as usize) <= n => {
                self.sel = d as usize - 1;
                return Self::open(APPS[self.sel].app);
            }
            Key::SoftR | Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Open", "", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        if self.sel != self.last_sel {
            self.last_sel = self.sel;
            self.pop.snap(0.0);
            self.pop.to(1.0);
        }
        let (tx, ty) = tile_xy(self.sel);
        self.fx.to(tx);
        self.fy.to(ty);
        let fx = self.fx.at(cx.now, cx.policy);
        let fy = self.fy.at(cx.now, cx.policy);
        let pop = self.pop.at(cx.now, cx.policy);
        let y0 = ui::BODY_Y + 2;

        // Focus frame, drawn under the icons.
        let (bx, by) = (fx as i32 + 3, y0 + fy as i32 + 2);
        fb.rect(bx, by, TILE_W - 6, TILE_H - 4, ui::SURFACE);
        let accent = (APPS[self.sel].accent)();
        let corner = |fb: &mut Framebuffer, x: i32, y: i32| fb.rect(x, y, 4, 4, accent);
        corner(fb, bx, by);
        corner(fb, bx + TILE_W - 10, by);
        corner(fb, bx, by + TILE_H - 8);
        corner(fb, bx + TILE_W - 10, by + TILE_H - 8);

        for (i, a) in APPS.iter().enumerate() {
            let (x, y) = tile_xy(i);
            let (x, y) = (x as i32, y0 + y as i32);
            let focused = i == self.sel;
            let cs = if focused { 5 + (pop + 0.5) as i32 } else { 5 };
            let size = cs * 7;
            let ix = x + (TILE_W - size) / 2;
            let iy = y + 7 + (42 - size) / 2;
            let light = (a.accent)();
            let c = if focused { light } else { P::mix(light, P::DORMANT, 0.55) };
            if focused {
                // Soft halo, growing with the pop.
                fb.add(ix - 4, iy - 4, size + 8, size + 8, light, (18.0 + pop * 14.0) as u32);
            }
            ui::draw_icon(fb, ix, iy, cs, a.icon, c);
            let lc = if focused { P::INK } else { P::DIM };
            // Fixed-size label so the bottom row never reaches the softkeys.
            text::small(|| text::centred(fb, x + TILE_W / 2, y + TILE_H - 18, a.name, lc));
        }
        let _ = W;
        self.fx.active() || self.fy.active() || self.pop.active()
    }
}
