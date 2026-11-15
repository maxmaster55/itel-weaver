//! Terminal-style widgets on the canvas: titled panels with rounded corners,
//! dividers, key caps, segmented gauges, signal bars, state dots, and a list
//! whose selection bar and scroll glide on weaver-motion springs.

use crate::gfx::{mix, Canvas, Rgb};
use crate::input::Key;
use crate::theme::Theme;
use weaver_motion::{Spring, SpringConfig};

pub const STATUS_H: i32 = 16;
pub const KEYBAR_H: i32 = 22;
/// Soft's shape scale: card and pill radii, the outer margin, the gap.
pub const R_CARD: i32 = 12;
pub const R_ROW: i32 = 10;
pub const MARGIN: i32 = 8;
/// The layout grid: every card and list focus sits GUTTER from the screen's
/// sides; content sits PAD inside its card (so text starts at GUTTER + PAD).
pub const GUTTER: i32 = 6;
pub const PAD: i32 = 8;
/// the left and right x of content in a full-width card or list row
pub const CX0: i32 = GUTTER + PAD;
pub const CX1: i32 = crate::gfx::W - GUTTER - PAD;
/// A gap between the status bar and the screen's content, so a card's
/// focus ring at the top has as much room as at the sides (GUTTER).
pub const BODY_TOP: i32 = 4;
pub const BODY_Y: i32 = STATUS_H + BODY_TOP;
pub const BODY_H: i32 = crate::gfx::H - BODY_Y - KEYBAR_H;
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

/// A Soft card with a small title chip on its top edge.
pub fn panel(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, title: &str) {
    // a full-width panel snaps to the gutters, so all screens line up
    let (x, w) = if x < GUTTER && x + w > crate::gfx::W - GUTTER { (GUTTER, crate::gfx::W - 2 * GUTTER) } else { (x, w) };
    g.rr(x, y, w, h, R_CARD, t.panel, 255);
    if !title.is_empty() {
        let tw = crate::gfx::tw(&crate::gfx::assets::M11, title);
        // the chip rides the top edge, clear of the status bar above
        g.rr(x + PAD, y - 5, tw + 12, 13, 6, t.card, 255);
        g.tx(&crate::gfx::assets::M11, x + PAD + 6, y + 5, title, t.accent);
    }
}
/// A plain Soft card (focus: lifted with an accent ring).
pub fn card(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, focus: bool) {
    if focus {
        g.shadow(x, y, w, h, R_CARD, 0x000000, 90);
        g.rr(x, y, w, h, R_CARD, t.card, 255);
        g.rr_ring(x - 2, y - 2, w + 4, h + 4, R_CARD + 2, 2.0, t.accent);
    } else {
        g.rr(x, y, w, h, R_CARD, t.panel, 255);
    }
}
/// A pill (buttons, chips): filled with `bg`, label centred in `fg`.
pub fn pill(g: &mut Canvas, x: i32, y: i32, w: i32, h: i32, bg: Rgb, label: &str, fg: Rgb) {
    g.rr(x, y, w, h, h / 2, bg, 255);
    let f = &crate::gfx::assets::M11;
    g.tx_center(f, x + w / 2, y + h / 2 + 4, label, fg);
}
/// An app tile: a pastel squircle with a 20 px icon (focus: accent ring).
pub fn tile(g: &mut Canvas, t: &Theme, x: i32, y: i32, size: i32, hue: usize, icon: &[u8], focus: bool) {
    if focus {
        g.rr_ring(x - 3, y - 3, size + 6, size + 6, size / 3 + 3, 2.0, t.accent);
    }
    g.rr(x, y, size, size, size / 3, t.tiles[hue % 5], 255);
    let ic = crate::gfx::assets::icon20(icon);
    g.icon(x + (size - 20) / 2, y + (size - 20) / 2, ic, t.ink);
}
/// A speech bubble whose tail points left at (x, tail_y): the mascot's voice.
pub fn bubble(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, tail_y: i32) {
    g.rr(x, y, w, h, R_CARD, t.card, 255);
    for i in 0..6 {
        g.fill(x - 6 + i, tail_y - i / 2, 1, 1 + i, t.card);
    }
}
/// A divider inside a card, with an optional small label.
pub fn divider(g: &mut Canvas, t: &Theme, x: i32, w: i32, y: i32, label: &str) {
    if label.is_empty() {
        g.hline(x + 8, y, w - 16, t.faint);
    } else {
        // the label, then the rule after it
        let tw = g.tx(&crate::gfx::assets::M11, x + 10, y + 4, label, t.dim);
        g.hline(x + 16 + tw, y, w - 24 - tw, t.faint);
    }
}
/// A key cap: the label on an accent pill. Returns its width.
pub fn keycap(g: &mut Canvas, t: &Theme, x: i32, y: i32, label: &str) -> i32 {
    let w = crate::gfx::tw(&crate::gfx::assets::M11, label) + 10;
    g.rr(x, y - 2, w, 14, 7, t.accent, 255);
    g.tx(&crate::gfx::assets::M11, x + 5, y + 8, label, t.on_accent);
    w
}
/// A rounded progress bar; frac 0..1.
pub fn gauge(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, frac: f64, c: Rgb) {
    let h = h.max(4);
    g.rr(x, y, w, h, h / 2, t.faint, 255);
    let fw = (frac.clamp(0.0, 1.0) * w as f64).round() as i32;
    if fw > 0 {
        g.rr(x, y, fw.max(h), h, h / 2, c, 255);
    }
}
/// Signal: four rounded bars, n lit.
pub fn sigbars(g: &mut Canvas, x: i32, y: i32, n: u8, on: Rgb, off: Rgb) {
    for i in 0..4 {
        let h = 3 + i * 2;
        g.rr(x + i * 4, y + 9 - h, 3, h, 1, if (i as u8) < n { on } else { off }, 255);
    }
}
pub fn dot(g: &mut Canvas, x: i32, y: i32, c: Rgb) {
    g.disc(x + 2, y + 2, 3, c);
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

/// Word-wrap `s` to lines at most `maxw` px wide in face `f`.
pub fn wrap_px(f: &crate::gfx::Face, s: &str, maxw: i32) -> Vec<String> {
    let mut out = Vec::new();
    for para in s.split('\n') {
        let mut line = String::new();
        for w in para.split_whitespace() {
            let cand = if line.is_empty() { w.to_string() } else { format!("{line} {w}") };
            if crate::gfx::tw(f, &cand) > maxw && !line.is_empty() {
                out.push(std::mem::take(&mut line));
                line = w.to_string();
            } else {
                line = cand;
            }
            // a single word longer than the line: cut it
            while crate::gfx::tw(f, &line) > maxw && line.chars().count() > 1 {
                let mut cut = line.chars().count() - 1;
                while cut > 1 && crate::gfx::tw(f, &line.chars().take(cut).collect::<String>()) > maxw {
                    cut -= 1;
                }
                out.push(line.chars().take(cut).collect());
                line = line.chars().skip(cut).collect();
            }
        }
        out.push(line);
    }
    out
}
/// A round action button (Answer, Reject, End): a disc with a 20 px icon
/// and a label under it.
pub fn action(g: &mut Canvas, t: &Theme, cx: i32, cy: i32, r: i32, bg: Rgb, icon: &[u8], fg: Rgb, label: &str) {
    g.disc(cx, cy + 2, r, mix(0x000000, t.ground, 90));
    g.disc(cx, cy, r, bg);
    g.icon(cx - 10, cy - 10, crate::gfx::assets::icon20(icon), fg);
    if !label.is_empty() {
        g.tx_center(&crate::gfx::assets::M11, cx, cy + r + 14, label, t.dim);
    }
}
/// A round avatar: the initial on a pastel tile colour picked from the name.
pub fn avatar(g: &mut Canvas, t: &Theme, x: i32, y: i32, size: i32, name: &str) {
    let h = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32)) as usize;
    let r = size / 2;
    g.disc(x + r, y + r, r, t.tiles[h % 5]);
    // a number has no initial: a person glyph instead
    let ini: String = match name.chars().find(|c| c.is_alphanumeric() || *c == '+') {
        Some(c) if c.is_alphabetic() => c.to_uppercase().collect(),
        _ => {
            let ic: &[u8] = if size >= 20 { crate::gfx::assets::icon20(&crate::gfx::assets::ICON_USER) } else { &crate::gfx::assets::ICON_USER };
            let s = if size >= 20 { 20 } else { 16 };
            g.icon(x + r - s / 2, y + r - s / 2, ic, t.ink);
            return;
        }
    };
    let f = if size >= 28 { &crate::gfx::assets::SB13 } else { &crate::gfx::assets::M11 };
    g.tx_center(f, x + r, y + r + if size >= 28 { 5 } else { 4 }, &ini, t.ink);
}
/// An empty state: the mascot with what is (not) here, and a hint.
pub fn empty(g: &mut Canvas, t: &Theme, cx: &crate::app::Cx, msg: &str, hint: &str) {
    let w = crate::gfx::W;
    cx.mascot.draw(g, t, (w - 64) / 2, 40, 64, true, calm());
    g.tx_center(&crate::gfx::assets::SB13, w / 2, 130, msg, t.ink);
    if !hint.is_empty() {
        g.tx_center(&crate::gfx::assets::R11, w / 2, 148, hint, t.dim);
    }
}
/// Black or white, whichever reads on `bg`.
pub fn ink_on(bg: Rgb) -> Rgb {
    let l = 0.2126 * ((bg >> 16) & 255) as f32 + 0.7152 * ((bg >> 8) & 255) as f32 + 0.0722 * (bg & 255) as f32;
    if l > 150.0 { 0x101418 } else { 0xffffff }
}

/// Battery icon 16x8 with the level.
pub fn battery(g: &mut Canvas, t: &Theme, x: i32, y: i32, pct: Option<u8>, charging: bool) {
    let c = match pct {
        Some(p) if p < 15 && !charging => t.danger,
        _ if charging => t.ok,
        _ => t.ink,
    };
    g.rr_ring(x, y, 16, 9, 3, 1.0, t.dim);
    g.rr(x + 16, y + 3, 2, 3, 1, t.dim, 255);
    if let Some(p) = pct {
        let w = (p as i32 * 12 + 50) / 100;
        g.rr(x + 2, y + 2, w.max(2), 5, 2, c, 255);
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
        let old = g.clip_local(x - 2, y, w + 4, h);
        if self.n > 0 {
            // the focused row: a raised card over exactly (x, w), ringed
            g.rr(x, hy + 1, w, rh - 2, R_ROW, t.card, 255);
            g.rr_ring(x - 1, hy, w + 2, rh, R_ROW + 1, 1.5, t.accent);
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
            g.rr(x + w + 2, by, 2, bh, 1, t.line, 255);
        }
    }
}

/// Fade a colour toward the ground (for things moving in or out).
#[allow(dead_code)]
pub fn fade(t: &Theme, c: Rgb, a: f64) -> Rgb {
    mix(c, t.ground, (a.clamp(0.0, 1.0) * 255.0) as u32)
}
