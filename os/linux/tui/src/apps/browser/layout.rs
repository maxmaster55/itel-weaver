//! Proportional pixel layout & rendering for the WeaverOS Browser.
//!
//! Lays out a parsed `Document` onto a 240 px wide scrolling canvas using the
//! baked Inter + Noto Sans Arabic faces (`gfx::tw`, `gfx::tx_para`, `gfx::rtl`),
//! tracking exact vertical spans (`y0..y1`) for every block and every focusable
//! interactive item (link, form control, image).

use super::html::{Block, ControlKind, Document};
use crate::gfx::{assets::*, mix, rtl, tw, Canvas, Face, W};
use crate::theme::Theme;
use std::collections::HashMap;

/// Decoded inline image ready to blit onto the canvas (RGB565). The compressed
/// bytes are not kept; zooming refetches them.
#[derive(Clone)]
pub struct InlineImg {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u16>,
    pub kind: crate::apps::fview::sniff::Kind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FocusAction {
    Link(String),
    Control(usize),
    Image { src: String, link: Option<String> },
}

#[derive(Clone, Debug)]
pub struct FocusItem {
    pub y0: i32,
    pub y1: i32,
    pub block_idx: usize,
    pub action: FocusAction,
}

pub enum LaidKind {
    Heading { level: u8, lines: Vec<String>, rtl: bool, link: bool },
    Paragraph { lines: Vec<String>, rtl: bool },
    Link { lines: Vec<String>, rtl: bool },
    Quote { lines: Vec<String>, rtl: bool },
    Code { lines: Vec<String> },
    ListItem { bullet: String, lines: Vec<String>, rtl: bool, link: bool },
    Control { ctrl_idx: usize },
    Image { src: String, alt: String, link: bool },
    Rule,
}

pub struct LaidBlock {
    pub y0: i32,
    pub y1: i32,
    pub kind: LaidKind,
    pub focus_idx: Option<usize>,
}

pub struct LayoutDoc {
    pub blocks: Vec<LaidBlock>,
    pub focusables: Vec<FocusItem>,
    pub total_h: i32,
}

pub const PAD_X: i32 = 8;
pub const CONTENT_W: i32 = W - PAD_X * 2 - 4; // room for right scrollbar

/// Word-wrap `text` to `max_w` pixels in proportional face `f`.
pub fn wrap_px(f: &Face, text: &str, max_w: i32) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        if para.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut cur = String::new();
        for word in para.split_whitespace() {
            if cur.is_empty() {
                if tw(f, word) <= max_w {
                    cur.push_str(word);
                } else {
                    push_long_word(f, word, max_w, &mut lines, &mut cur);
                }
            } else {
                let cand = format!("{cur} {word}");
                if tw(f, &cand) <= max_w {
                    cur = cand;
                } else {
                    lines.push(std::mem::take(&mut cur));
                    if tw(f, word) <= max_w {
                        cur.push_str(word);
                    } else {
                        push_long_word(f, word, max_w, &mut lines, &mut cur);
                    }
                }
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn push_long_word(f: &Face, word: &str, max_w: i32, lines: &mut Vec<String>, cur: &mut String) {
    for ch in word.chars() {
        cur.push(ch);
        if tw(f, cur) > max_w && cur.chars().count() > 1 {
            cur.pop();
            lines.push(std::mem::take(cur));
            cur.push(ch);
        }
    }
}

/// Lay out `doc` vertically using decoded `images` where already fetched.
pub fn layout(doc: &Document, images: &HashMap<String, InlineImg>, show_images: bool) -> LayoutDoc {
    let mut blocks = Vec::with_capacity(doc.blocks.len());
    let mut focusables = Vec::new();
    let mut y = 6i32;

    for (bi, b) in doc.blocks.iter().enumerate() {
        match b {
            Block::Heading { level, text, link } => {
                if y > 6 {
                    y += 4;
                }
                let (face, lh) = match level {
                    1 => (&SB16, 19),
                    2 => (&SB13, 16),
                    _ => (&M13, 15),
                };
                let lines = wrap_px(face, text, CONTENT_W);
                let h = lines.len() as i32 * lh + 4;
                let y0 = y;
                let y1 = y + h;
                let focus_idx = link.as_ref().map(|href| {
                    let fi = focusables.len();
                    focusables.push(FocusItem { y0, y1, block_idx: bi, action: FocusAction::Link(href.clone()) });
                    fi
                });
                blocks.push(LaidBlock { y0, y1, kind: LaidKind::Heading { level: *level, lines, rtl: rtl(text), link: link.is_some() }, focus_idx });
                y = y1 + 4;
            }
            Block::Paragraph { text } => {
                let lines = wrap_px(&R11, text, CONTENT_W);
                let h = lines.len() as i32 * 14;
                let y0 = y;
                let y1 = y + h;
                blocks.push(LaidBlock { y0, y1, kind: LaidKind::Paragraph { lines, rtl: rtl(text) }, focus_idx: None });
                y = y1 + 6;
            }
            Block::Link { text, href } => {
                let lines = wrap_px(&M11, text, CONTENT_W - 10);
                let h = lines.len() as i32 * 14 + 6;
                let y0 = y;
                let y1 = y + h;
                let fi = focusables.len();
                focusables.push(FocusItem { y0, y1, block_idx: bi, action: FocusAction::Link(href.clone()) });
                blocks.push(LaidBlock { y0, y1, kind: LaidKind::Link { lines, rtl: rtl(text) }, focus_idx: Some(fi) });
                y = y1 + 3;
            }
            Block::Quote { text } => {
                let lines = wrap_px(&R11, text, CONTENT_W - 12);
                let h = lines.len() as i32 * 14 + 6;
                let y0 = y;
                let y1 = y + h;
                blocks.push(LaidBlock { y0, y1, kind: LaidKind::Quote { lines, rtl: rtl(text) }, focus_idx: None });
                y = y1 + 6;
            }
            Block::Code { text } => {
                let mut lines = Vec::new();
                for raw_l in text.lines().take(60) {
                    let cols = ((CONTENT_W - 8) / 6).max(12) as usize;
                    let chars: Vec<char> = raw_l.chars().collect();
                    if chars.is_empty() {
                        lines.push(String::new());
                    } else {
                        for chunk in chars.chunks(cols) {
                            lines.push(chunk.iter().collect());
                        }
                    }
                }
                if lines.is_empty() {
                    lines.push(String::new());
                }
                let h = lines.len() as i32 * 12 + 8;
                let y0 = y;
                let y1 = y + h;
                blocks.push(LaidBlock { y0, y1, kind: LaidKind::Code { lines }, focus_idx: None });
                y = y1 + 6;
            }
            Block::ListItem { bullet, text, link } => {
                let bw = (tw(&M11, bullet) + 6).clamp(12, 26);
                let lines = wrap_px(&R11, text, CONTENT_W - bw);
                let h = lines.len() as i32 * 14 + 4;
                let y0 = y;
                let y1 = y + h;
                let focus_idx = link.as_ref().map(|href| {
                    let fi = focusables.len();
                    focusables.push(FocusItem { y0, y1, block_idx: bi, action: FocusAction::Link(href.clone()) });
                    fi
                });
                blocks.push(LaidBlock { y0, y1, kind: LaidKind::ListItem { bullet: bullet.clone(), lines, rtl: rtl(text), link: link.is_some() }, focus_idx });
                y = y1 + 2;
            }
            Block::Control(ci) => {
                let h = match doc.controls.get(*ci).map(|c| &c.kind) {
                    Some(ControlKind::Textarea { .. }) => 38,
                    Some(ControlKind::Submit { .. }) => 24,
                    _ => 26,
                };
                let y0 = y;
                let y1 = y + h;
                let fi = focusables.len();
                focusables.push(FocusItem { y0, y1, block_idx: bi, action: FocusAction::Control(*ci) });
                blocks.push(LaidBlock { y0, y1, kind: LaidKind::Control { ctrl_idx: *ci }, focus_idx: Some(fi) });
                y = y1 + 5;
            }
            Block::Image { src, alt, link } => {
                let h = if show_images {
                    images.get(src).map_or(28, |img| (img.h as i32).min(180) + 6)
                } else {
                    22
                };
                let y0 = y;
                let y1 = y + h;
                let fi = focusables.len();
                focusables.push(FocusItem { y0, y1, block_idx: bi, action: FocusAction::Image { src: src.clone(), link: link.clone() } });
                blocks.push(LaidBlock { y0, y1, kind: LaidKind::Image { src: src.clone(), alt: alt.clone(), link: link.is_some() }, focus_idx: Some(fi) });
                y = y1 + 5;
            }
            Block::Rule => {
                let y0 = y;
                let y1 = y + 9;
                blocks.push(LaidBlock { y0, y1, kind: LaidKind::Rule, focus_idx: None });
                y = y1 + 4;
            }
        }
    }

    LayoutDoc { blocks, focusables, total_h: y + 12 }
}

/// Find blocks whose text contains `needle` (case-insensitive) and return their Y positions.
pub fn find_matches(laid: &LayoutDoc, needle: &str) -> Vec<i32> {
    let q = needle.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for b in &laid.blocks {
        let hit = match &b.kind {
            LaidKind::Heading { lines, .. }
            | LaidKind::Paragraph { lines, .. }
            | LaidKind::Link { lines, .. }
            | LaidKind::Quote { lines, .. }
            | LaidKind::Code { lines }
            | LaidKind::ListItem { lines, .. } => lines.iter().any(|l| l.to_ascii_lowercase().contains(&q)),
            LaidKind::Image { alt, .. } => alt.to_ascii_lowercase().contains(&q),
            _ => false,
        };
        if hit {
            hits.push(b.y0);
        }
    }
    hits
}

/// Render the laid-out document into `g` inside viewport `(0, top_y, W, view_h)` at scroll `scroll_y`.
pub fn draw(
    g: &mut Canvas,
    t: &Theme,
    doc: &Document,
    laid: &LayoutDoc,
    images: &HashMap<String, InlineImg>,
    top_y: i32,
    view_h: i32,
    scroll_y: i32,
    focused: Option<usize>,
    highlight: Option<&str>,
) {
    let old_clip = g.clip_local(0, top_y, W, view_h);
    let hl_low = highlight.map(|s| s.to_ascii_lowercase()).filter(|s| !s.is_empty());

    for b in &laid.blocks {
        let sy0 = top_y + b.y0 - scroll_y;
        let sy1 = top_y + b.y1 - scroll_y;
        if sy1 < top_y || sy0 > top_y + view_h {
            continue;
        }
        let is_focus = focused.is_some() && b.focus_idx == focused;

        match &b.kind {
            LaidKind::Heading { level, lines, rtl, link } => {
                let (face, lh, asc) = match level {
                    1 => (&SB16, 19, 14),
                    2 => (&SB13, 16, 12),
                    _ => (&M13, 15, 11),
                };
                if is_focus {
                    g.rr(PAD_X - 4, sy0 - 1, CONTENT_W + 8, (b.y1 - b.y0) + 1, 6, t.sel, 255);
                    g.rr_ring(PAD_X - 4, sy0 - 1, CONTENT_W + 8, (b.y1 - b.y0) + 1, 6, 1.0, t.accent);
                }
                let col = if *link { t.accent } else { t.ink };
                for (li, line) in lines.iter().enumerate() {
                    let c = match_tint(line, hl_low.as_deref(), col, t.warn);
                    g.tx_para(face, PAD_X, CONTENT_W, sy0 + asc + li as i32 * lh, line, *rtl, c);
                }
                if *level == 1 {
                    g.hline(PAD_X, sy1 - 2, CONTENT_W / 2, mix(t.accent, t.edge, 140));
                }
            }
            LaidKind::Paragraph { lines, rtl } => {
                for (li, line) in lines.iter().enumerate() {
                    let c = match_tint(line, hl_low.as_deref(), t.ink, t.warn);
                    g.tx_para(&R11, PAD_X, CONTENT_W, sy0 + 10 + li as i32 * 14, line, *rtl, c);
                }
            }
            LaidKind::Link { lines, rtl } => {
                let bh = b.y1 - b.y0;
                if is_focus {
                    g.rr(PAD_X - 3, sy0, CONTENT_W + 6, bh, 6, t.sel, 255);
                    g.rr_ring(PAD_X - 3, sy0, CONTENT_W + 6, bh, 6, 1.0, t.accent);
                } else {
                    g.rr(PAD_X - 3, sy0, CONTENT_W + 6, bh, 6, mix(t.accent, t.ground, 22), 255);
                }
                g.fill(PAD_X - 1, sy0 + 4, 2, (bh - 8).max(4), t.accent);
                for (li, line) in lines.iter().enumerate() {
                    let col = if is_focus { t.ink } else { t.accent };
                    let c = match_tint(line, hl_low.as_deref(), col, t.warn);
                    g.tx_para(&M11, PAD_X + 5, CONTENT_W - 8, sy0 + 12 + li as i32 * 14, line, *rtl, c);
                }
            }
            LaidKind::Quote { lines, rtl } => {
                let bh = b.y1 - b.y0;
                g.fill(PAD_X, sy0 + 2, 2, (bh - 4).max(4), t.dim);
                for (li, line) in lines.iter().enumerate() {
                    let c = match_tint(line, hl_low.as_deref(), t.dim, t.warn);
                    g.tx_para(&R11, PAD_X + 8, CONTENT_W - 10, sy0 + 12 + li as i32 * 14, line, *rtl, c);
                }
            }
            LaidKind::Code { lines } => {
                let bh = b.y1 - b.y0;
                g.rr(PAD_X - 2, sy0, CONTENT_W + 4, bh, 6, t.panel, 255);
                g.rr_ring(PAD_X - 2, sy0, CONTENT_W + 4, bh, 6, 1.0, t.edge);
                for (li, line) in lines.iter().enumerate() {
                    g.text_mono(PAD_X + 2, sy0 + 4 + li as i32 * 12, line, t.ink);
                }
            }
            LaidKind::ListItem { bullet, lines, rtl, link } => {
                let bh = b.y1 - b.y0;
                if is_focus {
                    g.rr(PAD_X - 3, sy0, CONTENT_W + 6, bh, 6, t.sel, 255);
                    g.rr_ring(PAD_X - 3, sy0, CONTENT_W + 6, bh, 6, 1.0, t.accent);
                }
                let bw = (tw(&M11, bullet) + 6).clamp(12, 26);
                g.tx(&M11, PAD_X, sy0 + 11, bullet, t.accent);
                let col = if *link && !is_focus { t.accent } else { t.ink };
                for (li, line) in lines.iter().enumerate() {
                    let c = match_tint(line, hl_low.as_deref(), col, t.warn);
                    g.tx_para(&R11, PAD_X + bw, CONTENT_W - bw, sy0 + 11 + li as i32 * 14, line, *rtl, c);
                }
            }
            LaidKind::Control { ctrl_idx } => {
                if let Some(ctrl) = doc.controls.get(*ctrl_idx) {
                    draw_control(g, t, ctrl, PAD_X, sy0, CONTENT_W, b.y1 - b.y0, is_focus);
                }
            }
            LaidKind::Image { src, alt, link } => {
                let bh = b.y1 - b.y0;
                let border = if is_focus { t.accent } else { t.edge };
                g.rr(PAD_X - 2, sy0, CONTENT_W + 4, bh, 6, t.panel, 255);
                if let Some(img) = images.get(src) {
                    let dw = (img.w as i32).min(CONTENT_W);
                    let dh = (img.h as i32).min(bh - 4);
                    let ox = PAD_X + (CONTENT_W - dw) / 2;
                    let oy = sy0 + (bh - dh) / 2;
                    g.blit(ox, oy, dw, dh, &img.px, img.w as usize);
                } else {
                    let lbl = if alt.is_empty() { "[Image]" } else { alt.as_str() };
                    let col = if is_focus || *link { t.accent } else { t.dim };
                    g.tx_fit(&R11, PAD_X + 6, sy0 + bh / 2 + 4, lbl, CONTENT_W - 12, col);
                }
                g.rr_ring(PAD_X - 2, sy0, CONTENT_W + 4, bh, 6, if is_focus { 1.5 } else { 1.0 }, border);
            }
            LaidKind::Rule => {
                g.hline(PAD_X, sy0 + 4, CONTENT_W, t.edge);
            }
        }
    }

    // Scrollbar
    if laid.total_h > view_h {
        let track_h = view_h - 6;
        let thumb_h = (track_h * view_h / laid.total_h).clamp(12, track_h);
        let max_s = (laid.total_h - view_h).max(1);
        let thumb_y = top_y + 3 + (track_h - thumb_h) * scroll_y.clamp(0, max_s) / max_s;
        g.fill(W - 3, thumb_y, 2, thumb_h, t.line);
    }

    g.restore_clip(old_clip);
}

fn match_tint(line: &str, needle: Option<&str>, normal: u32, warn: u32) -> u32 {
    if let Some(q) = needle {
        if line.to_ascii_lowercase().contains(q) {
            return warn;
        }
    }
    normal
}

fn draw_control(g: &mut Canvas, t: &Theme, ctrl: &super::html::FormControl, x: i32, y: i32, w: i32, h: i32, focus: bool) {
    match &ctrl.kind {
        ControlKind::Text { password, placeholder } => {
            g.rr(x, y, w, h, 7, if focus { t.sel } else { t.panel }, 255);
            g.rr_ring(x, y, w, h, 7, if focus { 1.5 } else { 1.0 }, if focus { t.accent } else { t.edge });
            let (shown, col) = if ctrl.value.is_empty() {
                (placeholder.clone(), t.dim)
            } else if *password {
                ("•".repeat(ctrl.value.chars().count().min(28)), t.ink)
            } else {
                (ctrl.value.clone(), t.ink)
            };
            g.tx_fit_dir(&R11, x + 7, y + h / 2 + 4, &shown, w - 14, col);
        }
        ControlKind::Textarea { placeholder } => {
            g.rr(x, y, w, h, 7, if focus { t.sel } else { t.panel }, 255);
            g.rr_ring(x, y, w, h, 7, if focus { 1.5 } else { 1.0 }, if focus { t.accent } else { t.edge });
            let (shown, col) = if ctrl.value.is_empty() { (placeholder.as_str(), t.dim) } else { (ctrl.value.as_str(), t.ink) };
            let lines = wrap_px(&R11, shown, w - 14);
            for (li, l) in lines.iter().take(2).enumerate() {
                g.tx_fit_dir(&R11, x + 7, y + 13 + li as i32 * 14, l, w - 14, col);
            }
        }
        ControlKind::Checkbox { checked } => {
            if focus {
                g.rr(x - 2, y, w + 4, h, 7, t.sel, 255);
                g.rr_ring(x - 2, y, w + 4, h, 7, 1.0, t.accent);
            }
            let bx = x + 4;
            let by = y + (h - 14) / 2;
            g.rr(bx, by, 14, 14, 4, if *checked { t.accent } else { t.panel }, 255);
            g.rr_ring(bx, by, 14, 14, 4, 1.0, if *checked { t.accent } else { t.edge });
            if *checked {
                g.tx_center(&M11, bx + 7, by + 11, "✓", t.on_accent);
            }
            let lbl = if ctrl.name.is_empty() { "Option" } else { &ctrl.name };
            g.tx_fit(&R11, bx + 20, y + h / 2 + 4, lbl, w - 28, t.ink);
        }
        ControlKind::Radio { checked, value } => {
            if focus {
                g.rr(x - 2, y, w + 4, h, 7, t.sel, 255);
                g.rr_ring(x - 2, y, w + 4, h, 7, 1.0, t.accent);
            }
            let cx = x + 11;
            let cy = y + h / 2;
            g.rr_ring(cx - 6, cy - 6, 12, 12, 6, 1.5, if *checked { t.accent } else { t.dim });
            if *checked {
                g.disc(cx, cy, 3, t.accent);
            }
            let lbl = if value.is_empty() { &ctrl.name } else { value };
            g.tx_fit(&R11, x + 24, y + h / 2 + 4, lbl, w - 28, t.ink);
        }
        ControlKind::Select { options, selected } => {
            g.rr(x, y, w, h, 7, if focus { t.sel } else { t.panel }, 255);
            g.rr_ring(x, y, w, h, 7, if focus { 1.5 } else { 1.0 }, if focus { t.accent } else { t.edge });
            let lbl = options.get(*selected).map_or("(none)", |(_, l)| l.as_str());
            g.tx_fit(&R11, x + 7, y + h / 2 + 4, lbl, w - 24, t.ink);
            g.tx_right(&M11, x + w - 7, y + h / 2 + 4, "▾", t.accent);
        }
        ControlKind::Submit { label } => {
            let bw = (tw(&M11, label) + 28).clamp(84, w);
            let bg = if focus { t.accent } else { t.card };
            let fg = if focus { t.on_accent } else { t.ink };
            g.rr(x, y, bw, h, 8, bg, 255);
            if !focus {
                g.rr_ring(x, y, bw, h, 8, 1.0, t.accent);
            }
            g.tx_center(&M11, x + bw / 2, y + h / 2 + 4, label, fg);
        }
    }
}
