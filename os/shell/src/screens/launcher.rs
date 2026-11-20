//! The app grid: 3 x 4 tiles. Tiles wake in a staggered wave when the
//! grid opens, the focus frame glides between tiles on a spring and the
//! focused icon grows and glows; the others rest dim. Each of the first
//! nine tiles shows the key that opens it.

use wp_living::cells::GLOW;
use wp_living::{palette as P, text, Framebuffer, W};

use crate::motion::Anim;
use crate::platform::{Key, Platform};
use crate::screens::{self, App, APPS};
use crate::ui::{self, Ctx};
use crate::{Nav, Screen, Sys};

const COLS: usize = 3;
const TILE_W: i32 = 80;
const TILE_H: i32 = 71;
/// Icon cell size at rest; the focused icon grows one pixel per cell.
const ICON_CS: i32 = 5;

pub struct Launcher {
    sel: usize,
    fx: Anim,
    fy: Anim,
    pop: Anim,
    /// 0 -> 1 once, on open: tile `i` wakes at `i * ENTER_STEP`.
    enter: Anim,
    last_sel: usize,
}

const ENTER_STEP: f32 = 0.045;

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
        let mut enter = Anim::new(0.0, 0.7, 0.0);
        enter.to(1.0);
        Launcher { sel: 0, fx: Anim::snappy(0.0), fy: Anim::snappy(0.0), pop, enter, last_sel: 0 }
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
        // The wave runs a little past 1 so the last tile still lands.
        let enter = self.enter.at(cx.now, cx.policy) * (1.0 + ENTER_STEP * (APPS.len() - 1) as f32);
        let y0 = ui::BODY_Y + 2;

        // Focus frame, drawn under the icons: a raised tile with accent
        // corners, the same raised tone as a selected list row.
        let (bx, by) = (fx as i32 + 3, y0 + fy as i32 + 2);
        fb.rect(bx, by, TILE_W - 6, TILE_H - 4, ui::RAISED);
        let accent = APPS[self.sel].accent;
        let corner = |fb: &mut Framebuffer, x: i32, y: i32| fb.rect(x, y, 4, 4, accent);
        corner(fb, bx, by);
        corner(fb, bx + TILE_W - 10, by);
        corner(fb, bx, by + TILE_H - 8);
        corner(fb, bx + TILE_W - 10, by + TILE_H - 8);

        for (i, a) in APPS.iter().enumerate() {
            let (x, y) = tile_xy(i);
            let (x, y) = (x as i32, y0 + y as i32);
            let focused = i == self.sel;
            // Entrance: the tile rises three cells and brightens.
            let k = (enter - i as f32 * ENTER_STEP).clamp(0.0, 1.0);
            let lift = ((1.0 - k) * 18.0) as i32;
            let cs = if focused { ICON_CS + (pop + 0.5) as i32 } else { ICON_CS };
            let size = cs * 7;
            let ix = x + (TILE_W - size) / 2;
            let iy = y + 7 + (42 - size) / 2 + lift;
            let rest = if focused { a.accent } else { P::mix(a.accent, P::DORMANT, 0.55) };
            let c = P::mix(P::DORMANT, rest, k);
            if focused && k >= 1.0 {
                // Soft halo, growing with the pop.
                fb.add(ix - 4, iy - 4, size + 8, size + 8, a.accent, (18.0 + pop * 14.0) as u32);
            }
            // Every icon glows a little; the focused one more.
            let glow = if focused { GLOW + (pop * 24.0) as u32 } else { GLOW / 2 };
            ui::draw_icon_glow(fb, ix, iy, cs, a.icon, c, (glow as f32 * k) as u32);
            let lc = if focused { P::INK } else { P::DIM };
            text::centred(fb, x + TILE_W / 2, y + TILE_H - 17, a.name, P::mix(P::BG, lc, k));
            // The key that opens this tile, in the tile's corner.
            if i < 9 && k >= 1.0 {
                let kc = if focused { P::DIM } else { P::FAINT };
                text::small(|| text::put(fb, x + 7, y + 5, (b'1' + i as u8) as char, kc));
            }
        }
        let _ = W;
        self.fx.active() || self.fy.active() || self.pop.active() || self.enter.active()
    }
}
