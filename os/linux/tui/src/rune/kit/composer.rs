//! The compose strip of a chat (phone-only, like `msg_bubble`): the text
//! typed with multi-tap (`Field`: digits type at once, `#` changes the mode,
//! `*` symbols, the right soft key deletes and is Back when empty) in a
//! panel ringed in the accent, the letters of the key being tapped over it,
//! a blinking cursor, and a small value at the right (a count, the mode).
//!
//! One component for every chat: Messages (a legacy screen) paints it with
//! `paint`, Claude (a view) adds `Composer::el`. A strip of one line shows
//! the end of the text; a taller one wraps and grows to its line limit,
//! showing the last lines.

use super::Comp;
use crate::apps::{pending_row, tail_fit_in, Field};
use crate::gfx::{assets, tw, Canvas, Face};
use crate::input::{Ev, Key};
use crate::rune::el::{el, El};
use crate::rune::layout::{line_h, R};
use crate::t9::Mode;
use crate::theme::Theme;
use crate::ui;
use std::time::Instant;

static FACE: &Face = &assets::R13;
/// the text from the strip's sides and its top and bottom
const PX: i32 = 12;
const PY: i32 = 8;

/// What a key did to the composer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
    /// the text changed
    Changed,
    /// taken, the text as it was (a mode change, an open tap)
    Used,
    /// the right soft key with nothing typed: the screen goes back
    Back,
    /// not a composer key
    Unused,
}

pub struct Composer {
    pub field: Field,
    lines: usize,
    hint: &'static str,
}

impl Composer {
    /// A composer of at most `max` characters, `lines` lines tall at most,
    /// with `hint` shown while it is empty.
    pub fn new(mode: Mode, max: usize, lines: usize, hint: &'static str) -> Composer {
        Composer { field: Field::new(mode, max), lines: lines.max(1), hint }
    }
    pub fn text(&self) -> &str {
        &self.field.s
    }
    pub fn is_empty(&self) -> bool {
        self.field.s.is_empty()
    }
    pub fn set(&mut self, s: impl Into<String>) {
        self.field.s = s.into();
        self.field.tap.settle();
    }
    /// The text, leaving the composer empty.
    pub fn take(&mut self) -> String {
        self.field.tap.settle();
        std::mem::take(&mut self.field.s)
    }
    /// The input mode's name ("abc", "ABC", "123", Arabic).
    pub fn mode(&self) -> &'static str {
        self.field.tap.label()
    }
    pub fn key(&mut self, e: Ev) -> Typed {
        if matches!(e, Ev::Press(Key::SoftR)) && self.field.s.is_empty() {
            return Typed::Back;
        }
        let had = self.field.s.clone();
        let used = self.field.key(e);
        if self.field.s != had {
            Typed::Changed
        } else if used {
            Typed::Used
        } else {
            Typed::Unused
        }
    }
    /// How it looks in a strip `w` px wide with `meta` at its right.
    pub fn look(&self, w: i32, meta: impl Into<String>) -> Look {
        let meta = meta.into();
        let s = &self.field.s;
        let area = text_w(w, &meta) - 4;
        let lines = if s.is_empty() {
            Vec::new()
        } else if self.lines == 1 {
            vec![tail_fit_in(FACE, &s.replace('\n', " "), area)]
        } else {
            let mut l = ui::wrap_px(FACE, s, area);
            let cut = l.len().saturating_sub(self.lines);
            l.drain(..cut);
            l
        };
        let pending = self.field.tap.pending_until();
        Look { lines, rtl: crate::gfx::rtl(s), trail: self.lines > 1 && s.ends_with(' '), hint: self.hint, meta, pending }
    }
    /// The strip as an element `w` px wide (its height follows the text).
    pub fn el(&self, w: i32, meta: impl Into<String>) -> El {
        let l = self.look(w, meta);
        el().w(w).h(l.height()).comp(Comp::Composer(Box::new(l)))
    }
}

/// The text's room in a strip `w` wide with `meta` at its right.
fn text_w(w: i32, meta: &str) -> i32 {
    w - 2 * PX - if meta.is_empty() { 0 } else { tw(&assets::R11, meta) + 8 }
}

/// A composer as painted: the visible lines and what goes round them.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub lines: Vec<String>,
    pub rtl: bool,
    /// the text ends in a space the wrapped lines do not show
    pub trail: bool,
    pub hint: &'static str,
    pub meta: String,
    /// the letters of the key being tapped, the next one, until when
    pub pending: Option<(Vec<char>, usize, Instant)>,
}

impl Look {
    pub fn height(&self) -> i32 {
        2 * PY + line_h(FACE) * self.lines.len().max(1) as i32
    }
}

/// Paint a composer in `r`. The lines sit on its bottom, so a strip growing
/// on a spring shows its newest line from the start.
pub fn paint(g: &mut Canvas, t: &Theme, r: R, l: &Look) {
    let R { x, y, w, h } = r;
    g.rr(x, y, w, h, ui::R_CARD, t.accent, 255);
    g.rr(x + 1, y + 1, w - 2, h - 2, ui::R_CARD - 1, t.panel, 255);
    let lh = line_h(FACE);
    let base = y + h - PY - FACE.descent;
    let x0 = x + PX;
    let area = text_w(w, &l.meta);
    if !l.meta.is_empty() {
        g.tx_right(&assets::R11, x + w - PX, base - 1, &l.meta, t.dim);
    }
    let old = g.clip_local(x + 1, y + 1, w - 2, h - 2);
    let cursor = crate::apps::blink();
    let last = l.lines.last().map_or(0, |s| tw(FACE, s)) + if l.trail { tw(FACE, " ") } else { 0 };
    if l.lines.is_empty() {
        g.tx(FACE, x0 + 5, base, l.hint, t.dim);
    }
    let n = l.lines.len() as i32;
    for (i, s) in l.lines.iter().enumerate() {
        g.tx_para(FACE, x0, area, base - (n - 1 - i as i32) * lh, s, l.rtl, t.ink);
    }
    if cursor {
        let cx = if l.rtl { x0 + area - last - 3 } else { x0 + last + 1 };
        g.fill(cx, base - FACE.ascent + 1, 2, FACE.ascent + 1, t.accent);
    }
    g.restore_clip(old);
    if let Some((set, idx, until)) = &l.pending {
        if Instant::now() < *until {
            pending_row(g, t, x0, y - 1, set, *idx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(c: &mut Composer, k: Key) -> Typed {
        c.key(Ev::Press(k))
    }

    #[test]
    fn multi_tap_types_deletes_and_goes_back_when_empty() {
        let mut c = Composer::new(Mode::Lower, 100, 1, "Message");
        c.field.tap.set_mode(Mode::Lower);
        assert_eq!(press(&mut c, Key::Digit(4)), Typed::Changed);
        assert_eq!(press(&mut c, Key::Digit(4)), Typed::Changed);
        assert_eq!(c.text(), "h", "a second tap on the key is its next letter");
        assert_eq!(press(&mut c, Key::Digit(6)), Typed::Changed);
        assert_eq!(c.text(), "hm");
        assert_eq!(press(&mut c, Key::Hash), Typed::Used, "# changes the mode, not the text");
        assert_eq!(c.mode(), "ABC");
        assert_eq!(press(&mut c, Key::SoftR), Typed::Changed);
        assert_eq!(c.text(), "h");
        assert_eq!(c.key(Ev::Long(Key::SoftR)), Typed::Changed);
        assert!(c.is_empty());
        assert_eq!(press(&mut c, Key::SoftR), Typed::Back);
        assert_eq!(press(&mut c, Key::Up), Typed::Unused);
        assert_eq!(press(&mut c, Key::Ok), Typed::Unused);
    }

    #[test]
    fn take_empties_and_set_fills() {
        let mut c = Composer::new(Mode::Lower, 100, 3, "Ask");
        c.set("hello");
        assert_eq!(c.take(), "hello");
        assert!(c.is_empty());
    }

    #[test]
    fn one_line_shows_the_end_and_is_as_tall_as_messages_strip() {
        let mut c = Composer::new(Mode::Lower, 500, 1, "Message");
        let l = c.look(228, "0/160");
        assert!(l.lines.is_empty());
        assert_eq!(l.height(), 2 * PY + line_h(FACE));
        c.set("one two three four five six seven eight nine ten eleven twelve");
        let l = c.look(228, "62/160");
        assert_eq!(l.lines.len(), 1);
        assert!(l.lines[0].ends_with("twelve"), "{:?}", l.lines);
        assert!(tw(FACE, &l.lines[0]) <= text_w(228, "62/160"));
    }

    #[test]
    fn a_taller_strip_grows_to_its_limit_and_keeps_the_last_lines() {
        let mut c = Composer::new(Mode::Lower, 1000, 3, "Ask");
        c.set("short");
        let one = c.look(228, "abc").height();
        c.set("one two three four five six seven eight");
        let two = c.look(228, "abc");
        assert!(two.height() > one && two.lines.len() == 2, "{:?}", two.lines);
        c.set("word ".repeat(80));
        let l = c.look(228, "abc");
        assert_eq!(l.lines.len(), 3);
        assert!(l.trail, "the trailing space moves the cursor");
        assert_eq!(l.height(), 2 * PY + 3 * line_h(FACE));
    }

    #[test]
    fn paint_draws_the_ring_and_the_hint() {
        let t = Theme::default_theme();
        let mut g = Canvas::new();
        g.clear(t.ground);
        let c = Composer::new(Mode::Lower, 100, 1, "Message");
        let l = c.look(228, "");
        paint(&mut g, &t, R::new(6, 230, 228, l.height()), &l);
        let px = |x: i32, y: i32| g.px[(y * crate::gfx::W + x) as usize];
        assert_eq!(px(120, 230), crate::gfx::c565(t.accent), "the accent ring");
        assert_eq!(px(200, 240), crate::gfx::c565(t.panel), "the panel inside");
    }
}
