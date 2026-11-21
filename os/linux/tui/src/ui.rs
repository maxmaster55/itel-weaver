//! The shared components, in the design language of the Rune UI framework:
//! grouped inset cards with a hairline edge and hairline separators, small
//! muted section labels, a focused row that is a step lighter with an accent
//! ring, pill switches whose thumb glides, segmented controls, quiet chips.
//! The list's focus and scroll glide on rune-motion springs (src/motion.rs).
//!
//! Rune's scale at the phone's size: spacing 4 / 8 / 12, radii 8 (rows,
//! buttons) and 12 (cards).

use crate::gfx::{mix, Canvas, Rgb};
use crate::input::Key;
use crate::motion::{tok, Anim};
use crate::theme::Theme;

pub const STATUS_H: i32 = 18;
pub const KEYBAR_H: i32 = 26;
/// Card and focused-row radii.
pub const R_CARD: i32 = 12;
pub const R_ROW: i32 = 8;
/// The layout grid: every card sits GUTTER from the screen's sides; content
/// sits PAD inside its card (so text starts at GUTTER + PAD).
pub const GUTTER: i32 = 6;
pub const PAD: i32 = 8;
/// the left and right x of content in a full-width card or list row
pub const CX0: i32 = GUTTER + PAD;
pub const CX1: i32 = crate::gfx::W - GUTTER - PAD;
/// A gap between the status bar and the screen's content.
pub const BODY_TOP: i32 = 2;
pub const BODY_Y: i32 = STATUS_H + BODY_TOP;
pub const BODY_H: i32 = crate::gfx::H - BODY_Y - KEYBAR_H;
pub const ROW: i32 = 14; // list row height
/// How far a titled panel's card reaches above its y, for the label row.
pub const LABEL_H: i32 = 6;

static CALM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Reduce motion (setting or battery saver): things jump to place.
pub fn calm() -> bool {
    CALM.load(std::sync::atomic::Ordering::Relaxed)
}
pub fn set_calm(on: bool) {
    CALM.store(on, std::sync::atomic::Ordering::Relaxed)
}

/// A card: the panel colour with a hairline edge (Rune's grouped card).
pub fn surface(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, r: i32) {
    surface_c(g, x, y, w, h, r, t.edge, t.panel);
}
/// `surface` in given colours: a hairline `edge` round a `fill` (the Rune
/// layer's filled, edged boxes).
pub fn surface_c(g: &mut Canvas, x: i32, y: i32, w: i32, h: i32, r: i32, edge: Rgb, fill: Rgb) {
    g.rr(x, y, w, h, r, edge, 255);
    g.rr(x + 1, y + 1, w - 2, h - 2, r - 1, fill, 255);
}
/// A card with a small muted label in its top left corner. The card reaches
/// LABEL_H above `y` for the label, so content laid out from `y` keeps its
/// place. A full-width panel snaps to the gutters, so all screens line up.
pub fn panel(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, title: &str) {
    let (x, w) = if x < GUTTER && x + w > crate::gfx::W - GUTTER { (GUTTER, crate::gfx::W - 2 * GUTTER) } else { (x, w) };
    if title.is_empty() {
        surface(g, t, x, y, w, h, R_CARD);
        return;
    }
    surface(g, t, x, y - LABEL_H, w, h + LABEL_H, R_CARD);
    label(g, x + PAD + 2, y + 5, title, w - 2 * PAD - 4, t.dim);
}
/// A label in sentence case (callers pass "mobile data"; Rune shows
/// "Mobile data"), without allocating (also rune-kit's `section`).
pub fn label(g: &mut Canvas, x: i32, base: i32, s: &str, w: i32, c: Rgb) {
    let f = &crate::gfx::assets::M11;
    let mut it = s.chars();
    let Some(first) = it.next() else { return };
    let mut b = [0u8; 4];
    let up = first.to_ascii_uppercase().encode_utf8(&mut b);
    let fw = g.tx(f, x, base, up, c);
    g.tx_fit(f, x + fw, base, it.as_str(), w - fw, c);
}
/// A raised card (sheets, dialogs, menus over a screen): a soft shadow,
/// then a surface.
pub fn raised(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32) {
    g.shadow(x, y, w, h, R_CARD, 0x000000, 110);
    surface(g, t, x, y, w, h, R_CARD);
}
/// The dim layer under a sheet or dialog.
pub fn scrim(g: &mut Canvas, t: &Theme) {
    scrim_at(g, t, 0, 0, crate::gfx::W, BODY_H, 1.0);
}
/// The scrim over a box, at `alpha` of its strength (fading in or out).
pub fn scrim_at(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, alpha: f32) {
    g.fill_a(x, y, w, h, t.ground, (170.0 * alpha.clamp(0.0, 1.0)) as u32);
}
/// A section label above a card (Rune's grouped lists).
pub fn section(g: &mut Canvas, t: &Theme, x: i32, base: i32, text: &str) {
    label(g, x + PAD + 2, base, text, crate::gfx::W - x - 2 * PAD, t.dim);
}
/// A plain card; focused, it is raised with an accent ring.
pub fn card(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, focus: bool) {
    if focus {
        g.rr(x, y, w, h, R_CARD, t.card, 255);
        g.rr_ring(x - 1, y - 1, w + 2, h + 2, R_CARD + 1, 1.5, t.accent);
    } else {
        surface(g, t, x, y, w, h, R_CARD);
    }
}
/// The focused row inside a card: a step lighter, ringed in the accent.
pub fn focus_row(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32) {
    g.rr(x, y, w, h, R_ROW, t.sel, 255);
    g.rr_ring(x, y, w, h, R_ROW, 1.0, t.accent);
}
/// A pill (chips, badges): filled with `bg`, label centred in `fg`.
pub fn pill(g: &mut Canvas, x: i32, y: i32, w: i32, h: i32, bg: Rgb, label: &str, fg: Rgb) {
    button(g, x, y, w, h, h / 2, bg, label, fg);
}
/// A button: a rounded box with its label centred.
pub fn button(g: &mut Canvas, x: i32, y: i32, w: i32, h: i32, r: i32, bg: Rgb, label: &str, fg: Rgb) {
    g.rr(x, y, w, h, r, bg, 255);
    let f = &crate::gfx::assets::M11;
    g.tx_center(f, x + w / 2, y + h / 2 + 4, label, fg);
}
/// A big two-line button (Answer, Decline): the action and the key for it.
pub fn key_button(g: &mut Canvas, x: i32, y: i32, w: i32, h: i32, bg: Rgb, label: &str, fg: Rgb, key: &str, kc: Rgb) {
    g.rr(x, y, w, h, R_CARD, bg, 255);
    g.tx_center(&crate::gfx::assets::SB13, x + w / 2, y + h / 2 + 1, label, fg);
    g.tx_center(&crate::gfx::assets::R11, x + w / 2, y + h / 2 + 14, key, kc);
}
/// A count badge in the accent (unread messages, alerts), centred on (cx, cy).
pub fn badge(g: &mut Canvas, t: &Theme, cx: i32, cy: i32, n: usize) {
    let mut b = [0u8; 4];
    let s = fmt_count(n, &mut b);
    let w = (crate::gfx::tw(&crate::gfx::assets::M11, s) + 8).max(15);
    pill(g, cx - w / 2, cy - 7, w, 15, t.accent, s, t.on_accent);
}
fn fmt_count(n: usize, b: &mut [u8; 4]) -> &str {
    let n = n.min(99);
    let len = if n >= 10 {
        b[0] = b'0' + (n / 10) as u8;
        b[1] = b'0' + (n % 10) as u8;
        2
    } else {
        b[0] = b'0' + n as u8;
        1
    };
    std::str::from_utf8(&b[..len]).unwrap_or("")
}
/// An app tile: a card squircle with a 20 px icon, in the accent when
/// focused. The focus ring is `tile_ring`, drawn where the focus glides.
pub fn tile(g: &mut Canvas, t: &Theme, x: i32, y: i32, size: i32, icon: &[u8], focus: bool) {
    tile_c(g, t, x, y, size, icon, if focus { t.accent } else { t.ink });
}
/// `tile` with its icon in `fg` (a greyed tile: an app that cannot open now).
pub fn tile_c(g: &mut Canvas, t: &Theme, x: i32, y: i32, size: i32, icon: &[u8], fg: Rgb) {
    surface(g, t, x, y, size, size, tile_r(size));
    let ic = crate::gfx::assets::icon20(icon);
    g.icon(x + (size - 20) / 2, y + (size - 20) / 2, ic, fg);
}
/// An app tile with a letter for an icon (a wasm app): the letter in `fg`
/// on a squircle tinted with `hue`, so apps without an icon still differ.
pub fn tile_letter(g: &mut Canvas, t: &Theme, x: i32, y: i32, size: i32, ch: char, hue: Rgb, fg: Rgb) {
    surface_c(g, x, y, size, size, tile_r(size), t.edge, mix(hue, t.panel, 64));
    let f = if size >= 32 { &crate::gfx::assets::SB20 } else { &crate::gfx::assets::SB13 };
    let mut b = [0u8; 4];
    let s = ch.encode_utf8(&mut b);
    g.tx_center(f, x + size / 2, y + (size + f.ascent - f.descent) / 2 + 1, s, fg);
}
fn tile_r(size: i32) -> i32 {
    size * 2 / 7
}
/// The accent ring round a tile of `size` at (x, y).
pub fn tile_ring(g: &mut Canvas, t: &Theme, x: i32, y: i32, size: i32) {
    g.rr_ring(x - 3, y - 3, size + 6, size + 6, tile_r(size) + 3, 1.5, t.accent);
}
/// A speech bubble whose tail points left at (x, tail_y): the mascot's voice.
pub fn bubble(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, tail_y: i32) {
    for i in 0..6 {
        g.fill(x - 6 + i, tail_y - i / 2, 1, 1 + i, t.card);
    }
    g.rr(x, y, w, h, R_CARD, t.card, 255);
}
/// A chat bubble (Rune's): mine on the accent, theirs on a surface; the
/// corner by the sender, at the bottom, is nearly square.
pub fn msg_bubble(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, mine: bool) {
    let (r, s) = (R_CARD - 1, 3);
    let cx = if mine { x + w - r } else { x };
    if mine {
        g.rr(x, y, w, h, r, t.accent, 255);
        g.rr(cx, y + h - r, r, r, s, t.accent, 255);
    } else {
        g.rr(x, y, w, h, r, t.edge, 255);
        g.rr(cx, y + h - r, r, r, s, t.edge, 255);
        g.rr(x + 1, y + 1, w - 2, h - 2, r - 1, t.panel, 255);
        g.rr(cx + 1, y + h - r, r - 1, r - 1, s - 1, t.panel, 255);
    }
}
/// A hairline inside a card, with an optional small label.
pub fn divider(g: &mut Canvas, t: &Theme, x: i32, w: i32, y: i32, label: &str) {
    if label.is_empty() {
        g.hline(x + PAD, y, w - 2 * PAD, t.sep);
    } else {
        // the label, then the rule after it
        let tw = g.tx(&crate::gfx::assets::M11, x + PAD + 2, y + 4, label, t.dim);
        g.hline(x + PAD + 8 + tw, y, w - 2 * PAD - 8 - tw, t.sep);
    }
}
/// A key cap: the key's name on a quiet raised chip. Returns its width.
pub fn keycap(g: &mut Canvas, t: &Theme, x: i32, y: i32, label: &str) -> i32 {
    let w = crate::gfx::tw(&crate::gfx::assets::SB13, label).max(6) + 12;
    g.rr(x, y - 3, w, 16, 5, t.card, 255);
    g.tx(&crate::gfx::assets::SB13, x + 6, y + 9, label, t.ink);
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
pub const SWITCH_W: i32 = 28;
/// A pill switch at (x, y), 28x16: `on` from 0 (off) to 1 (on), animated;
/// the thumb glides and the track fades to the accent.
pub fn switch(g: &mut Canvas, t: &Theme, x: i32, y: i32, on: f64, enabled: bool) {
    let p = on.clamp(0.0, 1.0);
    let track = if enabled { mix(t.accent, t.faint, (p * 255.0) as u32) } else { t.faint };
    g.rr(x, y, SWITCH_W, 16, 8, track, 255);
    let tx = x + 2 + (p * (SWITCH_W - 16) as f64).round() as i32;
    let knob = if t.light || enabled { 0xffffff } else { t.dim };
    g.disc(tx + 6, y + 8, 6, knob);
}
/// A segmented control: the labels side by side in a track, the thumb at
/// `pos` (the chosen index, animated between them).
pub fn segmented(g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, labels: &[&str], pos: f64, sel: usize) {
    let n = labels.len().max(1) as i32;
    g.rr(x, y, w, h, R_ROW, t.faint, 255);
    let sw = (w - 4) / n;
    let tx = x + 2 + (pos * sw as f64).round() as i32;
    g.rr(tx, y + 2, sw, h - 4, R_ROW - 2, t.line, 255);
    let f = &crate::gfx::assets::M11;
    for (i, l) in labels.iter().enumerate() {
        let cx = x + 2 + i as i32 * sw + sw / 2;
        g.tx_center(f, cx, y + h / 2 + 4, l, if i == sel { t.ink } else { t.dim });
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
/// A round avatar: the initial on a quiet tint picked from the name.
pub fn avatar(g: &mut Canvas, t: &Theme, x: i32, y: i32, size: i32, name: &str) {
    let h = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32)) as usize;
    let r = size / 2;
    g.disc(x + r, y + r, r, t.tiles[h % 5]);
    // a number has no initial: a person glyph instead
    let ini = match name.chars().find(|c| c.is_alphanumeric() || *c == '+') {
        Some(c) if c.is_alphabetic() => c,
        _ => {
            let ic: &[u8] = if size >= 20 { crate::gfx::assets::icon20(&crate::gfx::assets::ICON_USER) } else { &crate::gfx::assets::ICON_USER };
            let s = if size >= 20 { 20 } else { 16 };
            g.icon(x + r - s / 2, y + r - s / 2, ic, t.ink);
            return;
        }
    };
    let mut b = [0u8; 4];
    let ini = ini.to_uppercase().next().unwrap_or(ini).encode_utf8(&mut b);
    let f = if size >= 28 { &crate::gfx::assets::SB13 } else { &crate::gfx::assets::M11 };
    g.tx_center(f, x + r, y + r + if size >= 28 { 5 } else { 4 }, ini, t.ink);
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

/// A vertical list in a grouped card: hairline separators between rows,
/// the focused row a step lighter with an accent ring; the focus and the
/// scroll glide.
pub struct List {
    pub sel: usize,
    pub n: usize,
    hl: Anim,
    scroll: Anim,
    started: bool,
}

/// The card's padding above the first row and below the last.
const LIST_PAD: i32 = 3;

impl List {
    pub fn new() -> Self {
        List { sel: 0, n: 0, hl: Anim::px(0.0, tok::SNAP), scroll: Anim::px(0.0, tok::GLIDE), started: false }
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
    /// Draw rows of height `rh` in a card in (x, y, w, h) (the card is only
    /// as tall as its rows); `row(g, i, y, selected)` draws one row's
    /// content at its (animated) position.
    pub fn draw(&mut self, g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, rh: i32, mut row: impl FnMut(&mut Canvas, usize, i32, bool)) {
        if self.n == 0 {
            return;
        }
        let ch = h.min(self.n as i32 * rh + 2 * LIST_PAD);
        surface(g, t, x, y, w, ch, R_CARD);
        self.rows(g, t, x, y + LIST_PAD, w, ch - 2 * LIST_PAD, rh, &mut row);
    }
    /// `draw` inside a card the screen drew itself (a titled panel).
    pub fn draw_plain(&mut self, g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, rh: i32, mut row: impl FnMut(&mut Canvas, usize, i32, bool)) {
        self.rows(g, t, x, y, w, h, rh, &mut row);
    }
    /// The rows; not generic and not inlined, so the ~40 lists share one
    /// copy (inlined, it cost 2.8 KB per list).
    #[inline(never)]
    fn rows(&mut self, g: &mut Canvas, t: &Theme, x: i32, y: i32, w: i32, h: i32, rh: i32, row: &mut dyn FnMut(&mut Canvas, usize, i32, bool)) {
        let vis = (h / rh).max(1) as usize;
        // keep the selection in view, with a row of context above and below
        let mut first = (self.scroll.target() / rh as f64).round() as usize;
        if self.sel < first + 1 {
            first = self.sel.saturating_sub(1);
        }
        if self.sel + 2 > first + vis {
            first = self.sel + 2 - vis;
        }
        let new_scroll = (first.min(self.n.saturating_sub(vis)) as i32 * rh) as f64;
        let hl = (self.sel as i32 * rh) as f64;
        if !self.started {
            self.started = true;
            self.scroll.snap(new_scroll);
            self.hl.snap(hl);
        }
        self.scroll.set_target(new_scroll);
        self.hl.set_target(hl);
        let sc = self.scroll.value().round() as i32;
        let hy = y + self.hl.value().round() as i32 - sc;
        let old = g.clip_local(x, y - LIST_PAD, w, h + 2 * LIST_PAD);
        // hairlines between rows, not next to the focus (tall rows only:
        // dense lists read better without)
        if rh >= 24 {
            for i in 1..self.n {
                let sy = y + i as i32 * rh - sc;
                if sy > y + h {
                    break;
                }
                if sy >= y && (sy < hy - 1 || sy > hy + rh + 1) {
                    g.hline(x + PAD, sy, w - 2 * PAD, t.sep);
                }
            }
        }
        focus_row(g, t, x + LIST_PAD, hy, w - 2 * LIST_PAD, rh);
        for i in 0..self.n {
            let ry = y + i as i32 * rh - sc;
            if ry + rh <= y || ry >= y + h {
                continue;
            }
            row(g, i, ry, i == self.sel);
        }
        g.restore_clip(old);
        // scroll position, inside the card's right edge
        if self.n > vis {
            let total = self.n as i32 * rh;
            let bh = (h * h / total).max(6);
            let by = y + (sc * (h - bh)) / (total - h).max(1);
            g.rr(x + w - 4, by, 2, bh, 1, t.line, 255);
        }
    }
}

/// Fade a colour toward the ground (for things moving in or out).
#[allow(dead_code)]
pub fn fade(t: &Theme, c: Rgb, a: f64) -> Rgb {
    mix(c, t.ground, (a.clamp(0.0, 1.0) * 255.0) as u32)
}
