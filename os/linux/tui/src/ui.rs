//! Terminal-style widgets on the canvas: titled panels with rounded corners,
//! dividers, key caps, segmented gauges, signal bars, state dots, and a list
//! whose selection bar and scroll glide on weaver-motion springs.

use crate::gfx::{mix, Canvas, Rgb};
use crate::input::Key;
use crate::theme::Theme;
use weaver_motion::{Spring, SpringConfig};

pub const STATUS_H: i32 = 14;
pub const KEYBAR_H: i32 = 14;
pub const BODY_Y: i32 = STATUS_H;
pub const BODY_H: i32 = crate::gfx::H - STATUS_H - KEYBAR_H;
pub const ROW: i32 = 14; // list row height

static CALM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Reduce motion (setting or battery saver): things jump to place.
pub fn calm() -> bool {
    CALM.load(std::sync::atomic::Ordering::Relaxed)
}
pub fn set_calm(on: bool) {
    CALM.store(on, std::sync::atomic::Ordering::Relaxed)
}

pub fn spring_ui() -> SpringConfig {
    SpringConfig::from_duration_bounce(0.26, 0.12).unwrap()
}
pub fn spring_soft() -> SpringConfig {
    SpringConfig::from_duration_bounce(0.34, 0.0).unwrap()
}
pub fn spring_screen() -> SpringConfig {
    SpringConfig::from_duration_bounce(0.32, 0.04).unwrap()
}

/// ╭─ title ───╮ box
pub fn panel(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, title: &str) {
    g.rbox(x, y, w, h, t.line);
    if !title.is_empty() {
        let tw = 6 * title.chars().count() as i32;
        g.fill(x + 7, y, tw + 6, 1, t.ground);
        g.text(x + 10, y - 4, title, t.accent);
    }
}
/// ├─ label ──┤ inside a panel
pub fn divider(g: &mut Canvas, t: &Theme, x: i32, w: i32, y: i32, label: &str) {
    g.hline(x, y, w, t.line);
    if !label.is_empty() {
        let tw = 6 * label.chars().count() as i32;
        g.fill(x + 7, y, tw + 6, 1, t.ground);
        g.text(x + 10, y - 4, label, t.dim);
    }
}
/// A key cap: the label reversed on the accent. Returns its width.
pub fn keycap(g: &mut Canvas, t: &Theme, x: i32, y: i32, label: &str) -> i32 {
    let w = 6 * label.chars().count() as i32 + 6;
    g.rfill(x, y - 1, w, 12, t.accent);
    g.text(x + 3, y, label, t.on_accent);
    w
}
/// Segmented gauge (btop style): cells of 3 px with 1 px gaps; frac 0..1.
pub fn gauge(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, frac: f64, c: Rgb) {
    let cells = (w + 1) / 4;
    let lit = (frac.clamp(0.0, 1.0) * cells as f64).round() as i32;
    for i in 0..cells {
        g.fill(x + i * 4, y, 3, h, if i < lit { c } else { t.faint });
    }
}
/// Signal: four bars, n lit.
pub fn sigbars(g: &mut Canvas, x: i32, y: i32, n: u8, on: Rgb, off: Rgb) {
    for i in 0..4 {
        let h = 3 + i * 2;
        g.fill(x + i * 3, y + 9 - h, 2, h, if (i as u8) < n { on } else { off });
    }
}
pub fn dot(g: &mut Canvas, x: i32, y: i32, c: Rgb) {
    g.fill(x + 1, y, 3, 5, c);
    g.fill(x, y + 1, 5, 3, c);
}
/// ● text, with the dot green / red / grey
pub fn state(g: &mut Canvas, t: &Theme, x: i32, y: i32, ok: Option<bool>, s: &str) {
    dot(g, x, y + 2, match ok {
        Some(true) => t.ok,
        Some(false) => t.danger,
        None => t.dim,
    });
    g.text(x + 9, y, s, t.ink);
}
/// label at x, value at x + 60
pub fn kv(g: &mut Canvas, t: &Theme, x: i32, y: i32, k: &str, v: &str, vc: Rgb) {
    g.text(x, y, k, t.dim);
    g.text_fit(x + 60, y, v, 24, vc);
}

/// Battery icon 16x8 with the level.
pub fn battery(g: &mut Canvas, t: &Theme, x: i32, y: i32, pct: Option<u8>, charging: bool) {
    let c = match pct {
        Some(p) if p < 15 && !charging => t.danger,
        _ if charging => t.ok,
        _ => t.ink,
    };
    g.rbox(x, y, 15, 9, t.dim);
    g.fill(x + 15, y + 3, 1, 3, t.dim);
    if let Some(p) = pct {
        let w = (p as i32 * 11 + 50) / 100;
        g.fill(x + 2, y + 2, w.max(1), 5, c);
    }
}

/// A vertical list with an animated selection bar and scroll.
pub struct List {
    pub sel: usize,
    pub n: usize,
    hl: Spring,
    scroll: Spring,
    started: bool,
}

impl List {
    pub fn new() -> Self {
        List { sel: 0, n: 0, hl: Spring::resting(0.0, spring_ui()), scroll: Spring::resting(0.0, spring_soft()), started: false }
    }
    /// Up/Down move (wrapping); returns true if the key was used.
    pub fn key(&mut self, k: Key) -> bool {
        if self.n == 0 {
            return false;
        }
        match k {
            Key::Up => self.sel = (self.sel + self.n - 1) % self.n,
            Key::Down => self.sel = (self.sel + 1) % self.n,
            _ => return false,
        }
        true
    }
    pub fn set(&mut self, sel: usize) {
        self.sel = sel.min(self.n.saturating_sub(1));
    }
    pub fn advance(&mut self, dt: f64) -> bool {
        let a = self.hl.advance(dt);
        let b = self.scroll.advance(dt);
        a | b
    }
    /// Draw rows of height `rh` in (x, y, w, h); `row(g, i, y, selected)`
    /// draws one row's content at its (animated) position.
    pub fn draw(&mut self, g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, rh: i32, mut row: impl FnMut(&mut Canvas, usize, i32, bool)) {
        let vis = (h / rh).max(1) as usize;
        // keep the selection in view, with a row of context above and below
        let mut first = (self.scroll.target() / rh as f64).round() as usize;
        if self.sel < first + 1 {
            first = self.sel.saturating_sub(1);
        }
        if self.sel + 2 > first + vis {
            first = self.sel + 2 - vis;
        }
        let new_scroll = first.min(self.n.saturating_sub(vis));
        if !self.started {
            self.started = true;
            self.scroll.snap((new_scroll as i32 * rh) as f64);
            self.hl.snap((self.sel as i32 * rh) as f64);
        }
        self.scroll.set_target((new_scroll as i32 * rh) as f64);
        self.hl.set_target((self.sel as i32 * rh) as f64);
        if calm() {
            self.scroll.snap((new_scroll as i32 * rh) as f64);
            self.hl.snap((self.sel as i32 * rh) as f64);
        }
        let sc = self.scroll.value().round() as i32;
        let hy = y + self.hl.value().round() as i32 - sc;
        let old = g.clip_local(x, y, w + 3, h);
        if self.n > 0 {
            g.fill(x, hy, w, rh, t.sel);
            g.fill(x, hy, 2, rh, t.accent);
        }
        for i in 0..self.n {
            let ry = y + i as i32 * rh - sc;
            if ry + rh <= y || ry >= y + h {
                continue;
            }
            row(g, i, ry, i == self.sel);
        }
        g.restore_clip(old);
        // scroll indicator on the right edge
        if self.n > vis {
            let total = self.n as i32 * rh;
            let bh = (h * h / total).max(6);
            let by = y + (sc * (h - bh)) / (total - h).max(1);
            g.fill(x + w, by, 2, bh, t.line);
        }
    }
}

/// Fade a colour toward the ground (for things moving in or out).
#[allow(dead_code)]
pub fn fade(t: &Theme, c: Rgb, a: f64) -> Rgb {
    mix(c, t.ground, (a.clamp(0.0, 1.0) * 255.0) as u32)
}
