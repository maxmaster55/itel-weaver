//! Shared drawing: status bar, softkeys, icons, lists, text entry.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use wp_living::fb::rgb565;
use wp_living::{cells, palette as P, text, Framebuffer, H, W};

use crate::motion::{Anim, Policy};
use crate::platform::{Battery, Key, UsbMode, WallTime};
use crate::prefs::DateFormat;

pub const STATUS_H: i32 = 16;
pub const SOFT_H: i32 = 18;
pub const BODY_Y: i32 = STATUS_H;
pub const BODY_H: i32 = H as i32 - STATUS_H - SOFT_H;
/// Body content keeps two cells from the panel edge; the bars keep one.
pub const MARGIN: i32 = 12;
pub const BAR_PAD: i32 = 6;
/// Where a screen's title goes, and where its content starts under it.
pub const TITLE_Y: i32 = BODY_Y + 6;
pub const CONTENT_Y: i32 = BODY_Y + 24;

/// Per-frame facts every screen may draw.
pub struct Ctx {
    pub now: u32,
    pub policy: Policy,
    pub wall: WallTime,
    pub battery: Battery,
    pub signal: Option<u8>,
    pub usb: UsbMode,
    pub clock_24h: bool,
    pub date_format: DateFormat,
    pub show_pct: bool,
    pub airplane: bool,
}

pub const SURFACE: [u8; 3] = [14, 18, 26];
pub const RAISED: [u8; 3] = [24, 31, 44];
pub const SEAM: [u8; 3] = [32, 40, 56];

/// "21:47", or "9:47" in 12-hour mode (see [`am_pm`]).
pub fn hhmm(w: &WallTime, h24: bool) -> String {
    let mut s = String::new();
    if h24 {
        let _ = write!(s, "{:02}:{:02}", w.hour, w.minute);
    } else {
        let h = if w.hour % 12 == 0 { 12 } else { w.hour % 12 };
        let _ = write!(s, "{}:{:02}", h, w.minute);
    }
    s
}

pub fn am_pm(w: &WallTime) -> &'static str {
    if w.hour < 12 {
        "AM"
    } else {
        "PM"
    }
}

/// The date in the user's format, e.g. "FRI 6 NOV 2026" / "FRI NOV 6" / "2026-11-06".
pub fn date_str(w: &WallTime, f: DateFormat) -> String {
    let mut s = String::new();
    let day = DAYS[w.weekday as usize % 7];
    let mon = MONTHS[(w.month as usize + 11) % 12];
    let _ = match f {
        DateFormat::Dmy => write!(s, "{}  {} {} {}", day, w.day, mon, w.year),
        DateFormat::Mdy => write!(s, "{}  {} {}, {}", day, mon, w.day, w.year),
        DateFormat::Ymd => write!(s, "{}  {}-{:02}-{:02}", day, w.year, w.month, w.day),
    };
    s
}

pub const DAYS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];
pub const MONTHS: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];

/// The top bar: time, then from the right battery, signal, mode badges.
pub fn status_bar(fb: &mut Framebuffer, cx: &Ctx, saver: bool) {
    text::small(|| status_bar_small(fb, cx, saver))
}

fn status_bar_small(fb: &mut Framebuffer, cx: &Ctx, saver: bool) {
    fb.rect(0, 0, W as i32, STATUS_H, P::BG);
    fb.rect(0, STATUS_H - 1, W as i32, 1, SEAM);
    let mut t = hhmm(&cx.wall, cx.clock_24h);
    if !cx.clock_24h {
        t.push(' ');
        t.push_str(am_pm(&cx.wall));
    }
    text::draw(fb, BAR_PAD, 2, &t, P::INK);

    let mut x = W as i32 - BAR_PAD;
    // Battery: 18x9 outline with a nub, fill by level.
    x -= 20;
    battery_icon(fb, x, 3, cx.battery, cx.now);
    if let (Some(p), true) = (cx.battery.pct, cx.show_pct) {
        let mut s = String::new();
        let _ = write!(s, "{}%", p);
        x -= text::width(&s) + 3;
        text::draw(fb, x, 2, &s, P::DIM);
    }
    // Signal: four bars, or a dim cross when this build has no modem.
    x -= 16;
    match cx.signal {
        _ if cx.airplane => {
            text::draw(fb, x - 4, 2, "AIR", P::AMBER);
        }
        Some(n) => {
            for i in 0..4 {
                let h = 3 + i * 2;
                let c = if (i as u8) < n { P::INK } else { SEAM };
                fb.rect(x + i * 3, 12 - h, 2, h, c);
            }
        }
        None => {
            text::draw(fb, x, 2, "--", SEAM);
        }
    }
    let badge = match cx.usb {
        UsbMode::Keyboard => Some("KBD"),
        UsbMode::Mouse => Some("PTR"),
        _ => None,
    };
    if let Some(b) = badge {
        x -= text::width(b) + 6;
        text::draw(fb, x, 2, b, P::AMBER);
    }
    if saver {
        x -= text::width("ECO") + 6;
        text::draw(fb, x, 2, "ECO", [120, 200, 120]);
    }
}

pub fn battery_icon(fb: &mut Framebuffer, x: i32, y: i32, b: Battery, now: u32) {
    fb.rect(x, y, 17, 9, P::DIM);
    fb.rect(x + 1, y + 1, 15, 7, P::BG);
    fb.rect(x + 17, y + 3, 2, 3, P::DIM);
    let pct = b.pct.unwrap_or(0) as i32;
    let w = (pct * 13 + 50) / 100;
    let c = if b.charging {
        // A warm pulse runs along the fill while charging.
        let t = (now / 40) as i32 % 26;
        fb.rect(x + 2, y + 2, w, 5, P::EMBER);
        if t < w {
            fb.rect(x + 2 + t, y + 2, 2.min(w - t), 5, P::AMBER);
        }
        return;
    } else if pct <= 15 {
        P::AMBER
    } else {
        P::COLD
    };
    if b.pct.is_some() {
        fb.rect(x + 2, y + 2, w, 5, c);
    } else {
        text::draw(fb, x + 6, y - 2, "?", P::DIM);
    }
}

/// The bottom bar with the three softkey labels.
///
/// The bar is a raised band so the labels read as keys, not as body
/// text. Left is the primary action and stays ink; the centre (OK) sits
/// in a pill; a right label that only dismisses ("Back", "Cancel") is
/// dim so the eye lands on the action first.
pub fn softkeys(fb: &mut Framebuffer, l: &str, c: &str, r: &str) {
    text::small(|| softkeys_small(fb, l, c, r))
}

fn softkeys_small(fb: &mut Framebuffer, l: &str, c: &str, r: &str) {
    let y = H as i32 - SOFT_H;
    let ty = y + (SOFT_H - text::line()) / 2;
    fb.rect(0, y, W as i32, SOFT_H, SURFACE);
    fb.rect(0, y, W as i32, 1, SEAM);
    text::draw(fb, BAR_PAD, ty, l, P::INK);
    if !c.is_empty() {
        let w = text::width(c) + 12;
        let x = (W as i32 - w) / 2;
        fb.rect(x, y + 3, w, SOFT_H - 5, RAISED);
        text::draw(fb, x + 6, ty, c, P::COLD);
    }
    let rc = if matches!(r, "Back" | "Cancel") { P::DIM } else { P::INK };
    text::right(fb, W as i32 - BAR_PAD, ty, r, rc);
}

/// 7x7 cell icons. Bit 6 is the left column.
pub mod icon {
    pub const PHONE: [u8; 7] = [0b1100000, 0b1110000, 0b0110000, 0b0011000, 0b0001101, 0b0000111, 0b0000011];
    pub const CALLS: [u8; 7] = [0b0011100, 0b0100010, 0b1001001, 0b1001101, 0b1000001, 0b0100010, 0b0011100];
    pub const CONTACTS: [u8; 7] = [0b0011100, 0b0011100, 0b0011100, 0b0001000, 0b0111110, 0b1111111, 0b1111111];
    pub const MESSAGES: [u8; 7] = [0b1111111, 0b1000001, 0b1011101, 0b1000001, 0b1111111, 0b0110000, 0b0100000];
    pub const AGENT: [u8; 7] = [0b0001000, 0b0011100, 0b0111110, 0b1111111, 0b0111110, 0b0011100, 0b0001000];
    pub const FILES: [u8; 7] = [0b1110000, 0b1111111, 0b1000001, 0b1000001, 0b1000001, 0b1000001, 0b1111111];
    pub const READER: [u8; 7] = [0b0110110, 0b1001001, 0b1001001, 0b1001001, 0b1001001, 0b1001001, 0b0110110];
    pub const CLOCK: [u8; 7] = [0b0111110, 0b1000001, 0b1001001, 0b1001111, 0b1000001, 0b1000001, 0b0111110];
    pub const BATTERY: [u8; 7] = [0b0011100, 0b0111110, 0b0100010, 0b0111110, 0b0111110, 0b0111110, 0b0111110];
    pub const SETTINGS: [u8; 7] = [0b0101010, 0b1111111, 0b0110110, 0b1100011, 0b0110110, 0b1111111, 0b0101010];
    pub const USB: [u8; 7] = [0b0001000, 0b0011100, 0b0001000, 0b1001001, 0b0101010, 0b0011100, 0b0001000];
    pub const SIM: [u8; 7] = [0b1111100, 0b1000010, 0b1011101, 0b1010101, 0b1011101, 0b1000001, 0b1111111];
    pub const ABOUT: [u8; 7] = [0b0011100, 0b0011100, 0b0000000, 0b0011100, 0b0011100, 0b0011100, 0b0111110];
    pub const RADIO: [u8; 7] = [0b0000010, 0b0000100, 0b0111110, 0b1000001, 0b1011001, 0b1011001, 0b1111111];
}

/// Draw a 7x7 icon with `cs`-pixel cells (cs-1 drawn, 1 px seam).
pub fn draw_icon(fb: &mut Framebuffer, x: i32, y: i32, cs: i32, rows: &[u8; 7], c: [u8; 3]) {
    let v = rgb565(c);
    for (ry, row) in rows.iter().enumerate() {
        for cx in 0..7 {
            if row & (0b1000000 >> cx) != 0 {
                fb.rect565(x + cx * cs, y + ry as i32 * cs, cs - 1, cs - 1, v);
            }
        }
    }
}

/// [`draw_icon`] with a halo of strength `a` around every lit cell.
pub fn draw_icon_glow(fb: &mut Framebuffer, x: i32, y: i32, cs: i32, rows: &[u8; 7], c: [u8; 3], a: u32) {
    for (ry, row) in rows.iter().enumerate() {
        for cx in 0..7 {
            if row & (0b1000000 >> cx) != 0 {
                cells::halo(fb, x + cx * cs, y + ry as i32 * cs, cs - 1, c, a);
            }
        }
    }
    draw_icon(fb, x, y, cs, rows, c);
}

/// A vertical list with a spring-driven selection bar and scroll.
pub struct List {
    pub sel: usize,
    bar: Anim,
    scroll: Anim,
    pub row_h: i32,
}

pub struct Row<'a> {
    pub title: &'a str,
    pub sub: &'a str,
    pub accent: [u8; 3],
    pub right: &'a str,
}

impl List {
    pub fn new(row_h: i32) -> Self {
        List { sel: 0, bar: Anim::snappy(0.0), scroll: Anim::soft(0.0), row_h }
    }

    /// Up/Down move the selection; returns true when the key was used.
    pub fn key(&mut self, k: Key, n: usize) -> bool {
        if n == 0 {
            return false;
        }
        match k {
            Key::Up => self.sel = if self.sel == 0 { n - 1 } else { self.sel - 1 },
            Key::Down => self.sel = (self.sel + 1) % n,
            _ => return false,
        }
        true
    }

    pub fn clamp(&mut self, n: usize) {
        if n == 0 {
            self.sel = 0;
        } else if self.sel >= n {
            self.sel = n - 1;
        }
    }

    /// Draw rows inside `[y0, y0+h)`; returns true while animating.
    pub fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, y0: i32, h: i32, rows: &[Row]) -> bool {
        let n = rows.len();
        self.clamp(n);
        // Rows grow with the text size so titles and subtitles never touch.
        let lh = text::line();
        let need = if rows.iter().any(|r| !r.sub.is_empty()) { 2 * lh + 4 } else { lh + 10 };
        let rh = self.row_h.max(need);
        let visible = (h / rh).max(1) as usize;
        // Keep the selection a row away from the edges when possible.
        let top = if n <= visible {
            0
        } else {
            (self.sel as i32 - visible as i32 / 2).clamp(0, (n - visible) as i32)
        };
        self.scroll.to(top as f32 * rh as f32);
        self.bar.to(self.sel as f32 * rh as f32);
        let sc = self.scroll.at(cx.now, cx.policy);
        let by = self.bar.at(cx.now, cx.policy);

        // Selection bar first, rows on top. The bar stops one cell short of
        // the panel edge, like every other body element; the accent sits
        // on its left edge and the text keeps the body margin from it.
        let (bx, bw) = (BAR_PAD, W as i32 - 2 * BAR_PAD);
        let tx = MARGIN + 2;
        let bar_y = y0 + (by - sc) as i32;
        let (sy, sh) = (bar_y.max(y0), (rh - 1).min(y0 + h - bar_y.max(y0)));
        fb.rect(bx, sy, bw, sh, RAISED);
        if let Some(r) = rows.get(self.sel) {
            // The accent edge casts a little of its colour into the row.
            fb.add(bx + 3, sy, 12, sh, r.accent, 10);
            fb.add(bx + 3, sy, 5, sh, r.accent, 14);
            fb.rect(bx, sy, 3, sh, r.accent);
        }

        for (i, r) in rows.iter().enumerate() {
            let y = y0 + i as i32 * rh - sc as i32;
            if y + rh <= y0 || y >= y0 + h {
                continue;
            }
            let selected = i == self.sel;
            let tc = if selected { P::INK } else { P::mix(P::INK, P::DIM, 0.35) };
            if r.sub.is_empty() {
                text::draw(fb, tx, y + (rh - lh) / 2, r.title, tc);
            } else {
                text::draw(fb, tx, y + 2, r.title, tc);
                text::draw(fb, tx, y + 2 + lh, r.sub, P::DIM);
            }
            if !r.right.is_empty() {
                let rc = if selected { P::INK } else { P::DIM };
                text::right(fb, W as i32 - tx, y + (rh - lh) / 2, r.right, rc);
            }
            fb.rect(tx, y + rh - 1, W as i32 - 2 * tx, 1, SURFACE);
        }
        // Clip anything drawn above the list area by the status bar later.
        if n > visible {
            // Scroll position: a thin wire on the right edge.
            let track = h - 4;
            let len = (track * visible as i32 / n as i32).max(8);
            let pos = (track - len) * top / (n - visible) as i32;
            fb.rect(W as i32 - 4, y0 + 2 + pos, 2, len, P::WIRE_REST);
        }
        self.bar.active() || self.scroll.active()
    }
}

/// Multi-tap keypad text entry, the feature-phone way: press 2 three times
/// for 'c'. `#` cycles case/number mode, `*` inserts punctuation.
pub struct TextInput {
    pub text: String,
    pending: Option<(u8, usize, u32)>, // key, index into its letters, time
    pub mode: InputMode,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    /// Capital at the start and after ". ", lower elsewhere.
    Sentence,
    Lower,
    Upper,
    Digits,
}

const MULTITAP: [&str; 10] = [" 0", ".,?!1'-@", "abc2", "def3", "ghi4", "jkl5", "mno6", "pqrs7", "tuv8", "wxyz9"];
const COMMIT_MS: u32 = 900;

impl TextInput {
    pub fn new(mode: InputMode) -> Self {
        TextInput { text: String::new(), pending: None, mode }
    }

    pub fn with(s: &str, mode: InputMode) -> Self {
        TextInput { text: String::from(s), pending: None, mode }
    }

    /// Handle a key; returns true if it changed the text.
    pub fn key(&mut self, k: Key, now: u32) -> bool {
        match k {
            Key::Digit(d) => {
                if self.mode == InputMode::Digits {
                    self.pending = None;
                    self.text.push((b'0' + d) as char);
                    return true;
                }
                let letters = MULTITAP[d as usize];
                if let Some((pk, idx, t)) = self.pending {
                    if pk == d && now.wrapping_sub(t) < COMMIT_MS {
                        self.text.pop();
                        let ni = (idx + 1) % letters.chars().count();
                        self.push_letter(letters, ni);
                        self.pending = Some((d, ni, now));
                        return true;
                    }
                }
                self.push_letter(letters, 0);
                self.pending = Some((d, 0, now));
                true
            }
            Key::Star => {
                self.pending = None;
                self.text.push(if self.mode == InputMode::Digits { '+' } else { '.' });
                true
            }
            Key::Hash => {
                self.pending = None;
                self.mode = match self.mode {
                    InputMode::Sentence => InputMode::Lower,
                    InputMode::Lower => InputMode::Upper,
                    InputMode::Upper => InputMode::Digits,
                    InputMode::Digits => InputMode::Sentence,
                };
                false
            }
            _ => false,
        }
    }

    fn push_letter(&mut self, letters: &str, i: usize) {
        let mut ch = letters.chars().nth(i).unwrap_or(' ');
        let start = {
            let t = self.text.trim_end_matches(' ');
            t.is_empty() || t.ends_with('.') || t.ends_with('?') || t.ends_with('!')
        };
        if self.mode == InputMode::Upper || self.mode == InputMode::Sentence && start {
            ch = ch.to_ascii_uppercase();
        }
        self.text.push(ch);
    }

    /// A long press: a letter key types its digit instead of the letter
    /// the press already put there; long 0 in number fields is '+'; long
    /// Del clears the field. Returns true if the text changed.
    pub fn long(&mut self, k: Key) -> bool {
        match k {
            Key::Digit(d) => {
                if self.mode == InputMode::Digits {
                    if d == 0 && self.text.ends_with('0') {
                        self.text.pop();
                        self.text.push('+');
                        return true;
                    }
                    return false;
                }
                if matches!(self.pending, Some((pk, _, _)) if pk == d) {
                    self.text.pop();
                }
                self.pending = None;
                self.text.push((b'0' + d) as char);
                true
            }
            Key::SoftR => {
                self.pending = None;
                let had = !self.text.is_empty();
                self.text.clear();
                had
            }
            _ => false,
        }
    }

    pub fn backspace(&mut self) -> bool {
        self.pending = None;
        self.text.pop().is_some()
    }

    pub fn mode_label(&self) -> &'static str {
        match self.mode {
            InputMode::Sentence => "Abc",
            InputMode::Lower => "abc",
            InputMode::Upper => "ABC",
            InputMode::Digits => "123",
        }
    }

    /// True while a letter is still being cycled (draw it underlined).
    pub fn composing(&self, now: u32) -> bool {
        matches!(self.pending, Some((_, _, t)) if now.wrapping_sub(t) < COMMIT_MS)
    }
}

/// A text field box with a blinking caret.
pub fn field(fb: &mut Framebuffer, x: i32, y: i32, w: i32, inp: &TextInput, now: u32, focus: [u8; 3]) {
    let (adv, lh) = (text::adv(), text::line());
    let h = lh + 8;
    fb.rect(x, y, w, h, SURFACE);
    fb.rect(x, y + h - 1, w, 1, focus);
    let cols = ((w - 8) / adv) as usize;
    let n = inp.text.chars().count();
    let skip = n.saturating_sub(cols.saturating_sub(1));
    let shown: String = inp.text.chars().skip(skip).collect();
    let end = text::draw(fb, x + 4, y + 4, &shown, P::INK);
    if inp.composing(now) {
        fb.rect(end - adv, y + 4 + lh, adv - 1, 1, P::AMBER);
    } else if (now / 500) % 2 == 0 {
        fb.rect(end, y + 4, 1, lh, focus);
    }
    text::small(|| text::right(fb, x + w - 3, y - 12, inp.mode_label(), P::DIM));
}

/// A centred screen title in ink, with a thin rule under it in the
/// screen's colour (`accent`): the title is the strongest text on the
/// page, the rule says which app this is.
pub fn title(fb: &mut Framebuffer, y: i32, s: &str, accent: [u8; 3]) {
    text::centred(fb, W as i32 / 2, y, s, P::INK);
    let w = text::width(s);
    fb.rect(W as i32 / 2 - w / 2, y + text::line() + 1, w, 1, accent);
}

/// A small section label with a rule to its right ("Alarms ----").
pub fn section(fb: &mut Framebuffer, y: i32, s: &str) {
    let end = text::small(|| text::draw(fb, MARGIN, y, s, P::DIM));
    fb.rect(end + 6, y + 6, W as i32 - MARGIN - end - 6, 1, SEAM);
}

pub fn format_duration(secs: u32) -> String {
    let mut s = String::new();
    if secs >= 3600 {
        let _ = write!(s, "{}h{:02}m", secs / 3600, secs / 60 % 60);
    } else {
        let _ = write!(s, "{}:{:02}", secs / 60, secs % 60);
    }
    s
}

/// Split bytes into display text, keeping printable ASCII and newlines.
pub fn printable(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len());
    for &c in b {
        match c {
            b'\n' => s.push('\n'),
            b'\r' => {}
            b'\t' => s.push(' '),
            0x20..=0x7e => s.push(c as char),
            _ => s.push('?'),
        }
    }
    s
}

pub fn vec_of<T: Clone>(v: &[T]) -> Vec<T> {
    v.to_vec()
}
