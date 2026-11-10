//! Shared drawing: status bar, softkeys, icons, lists, text entry.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use wp_living::fb::rgb565;
use wp_living::{palette as P, text, Framebuffer, H, W};

use crate::motion::{Anim, Policy};
use crate::platform::{Battery, Key, UsbMode, WallTime};
use crate::prefs::DateFormat;

pub const STATUS_H: i32 = 16;
pub const SOFT_H: i32 = 18;
pub const BODY_Y: i32 = STATUS_H;
pub const BODY_H: i32 = H as i32 - STATUS_H - SOFT_H;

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

pub const SURFACE: [u8; 3] = P::SURFACE;
pub const RAISED: [u8; 3] = P::RAISED;
pub const SEAM: [u8; 3] = P::STONE;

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
    // Glowgrid labels: Silkscreen caps on the dark ground, a stone seam.
    fb.rect(0, 0, W as i32, STATUS_H, P::BG);
    fb.rect(0, STATUS_H - 1, W as i32, 1, SEAM);
    let mut t = hhmm(&cx.wall, cx.clock_24h);
    if !cx.clock_24h {
        t.push(' ');
        t.push_str(am_pm(&cx.wall));
    }
    text::label(fb, 5, LABEL_Y, &t, P::INK);

    let mut x = W as i32 - 4;
    // Battery: 18x9 outline with a nub, fill by level.
    x -= 20;
    battery_icon(fb, x, 3, cx.battery, cx.now);
    if let (Some(p), true) = (cx.battery.pct, cx.show_pct) {
        let mut s = String::new();
        let _ = write!(s, "{}%", p);
        x -= text::label_width(&s) + 4;
        text::label(fb, x, LABEL_Y, &s, P::DIM);
    }
    // Signal: four bars, or a dim cross when this build has no modem.
    x -= 16;
    match cx.signal {
        _ if cx.airplane => {
            text::label(fb, x - 4, LABEL_Y, "AIR", P::decide());
        }
        Some(n) => {
            for i in 0..4 {
                let h = 3 + i * 2;
                let c = if (i as u8) < n { P::INK } else { SEAM };
                fb.rect(x + i * 3, 12 - h, 2, h, c);
            }
        }
        None => {
            text::label(fb, x, LABEL_Y, "--", SEAM);
        }
    }
    let badge = match cx.usb {
        UsbMode::Keyboard => Some("KBD"),
        UsbMode::Mouse => Some("PTR"),
        _ => None,
    };
    if let Some(b) = badge {
        x -= text::label_width(b) + 6;
        text::label(fb, x, LABEL_Y, b, P::decide());
    }
    if saver {
        x -= text::label_width("ECO") + 6;
        text::label(fb, x, LABEL_Y, "ECO", P::ok());
    }
}

pub fn battery_icon(fb: &mut Framebuffer, x: i32, y: i32, b: Battery, now: u32) {
    // Stepped corners: the outline skips its four corner pixels.
    fb.rect(x + 1, y, 15, 9, P::DIM);
    fb.rect(x, y + 1, 17, 7, P::DIM);
    fb.rect(x + 1, y + 1, 15, 7, P::BG);
    fb.rect(x + 17, y + 3, 2, 3, P::DIM);
    let pct = b.pct.unwrap_or(0) as i32;
    let w = (pct * 13 + 50) / 100;
    let c = if b.charging {
        // A warm pulse runs along the fill while charging.
        let t = (now / 40) as i32 % 26;
        fb.rect(x + 2, y + 2, w, 5, P::ember());
        if t < w {
            fb.rect(x + 2 + t, y + 2, 2.min(w - t), 5, P::decide());
        }
        return;
    } else if pct <= 15 {
        P::decide()
    } else {
        P::ok()
    };
    if b.pct.is_some() {
        fb.rect(x + 2, y + 2, w, 5, c);
    } else {
        text::label(fb, x + 6, y, "?", P::DIM);
    }
}

/// The bottom bar with the three softkey labels.
pub fn softkeys(fb: &mut Framebuffer, l: &str, c: &str, r: &str) {
    text::small(|| softkeys_small(fb, l, c, r))
}

fn softkeys_small(fb: &mut Framebuffer, l: &str, c: &str, r: &str) {
    let y = H as i32 - SOFT_H;
    fb.rect(0, y, W as i32, SOFT_H, P::BG);
    fb.rect(0, y, W as i32, 1, SEAM);
    // Silkscreen 16 px; if the three labels would collide (e.g. "Unmute
    // Speaker End"), the whole bar drops to the 8 px face.
    let big = text::Face::LabelBig;
    let cw = if c.is_empty() { 0 } else { text::label_width_in(big, c) + 12 };
    let lw = text::label_width_in(big, l);
    let rw = text::label_width_in(big, r);
    let fits = if cw > 0 {
        5 + lw + 4 <= (W as i32 - cw) / 2 && (W as i32 + cw) / 2 + 4 <= W as i32 - 5 - rw
    } else {
        5 + lw + 8 <= W as i32 - 5 - rw
    };
    let f = if fits { big } else { text::Face::Label };
    let ty = if fits { y + 1 } else { y + 3 };
    text::label_in(fb, f, 5, ty, l, P::INK);
    if !c.is_empty() {
        // The OK key is a Glowgrid button: accent fill, dark label, hard
        // black shadow, stepped corners.
        let w = text::label_width_in(f, c) + 12;
        let x = (W as i32 - w) / 2;
        panel(fb, x, y + 2, w, 14, P::accent(), 2);
        text::label_in(fb, f, x + 6, ty, c, P::BG);
    }
    text::label_in(fb, f, W as i32 - 5 - text::label_width_in(f, r), ty, r, P::INK);
}

/// Where Silkscreen sits in the 16 px status bar.
const LABEL_Y: i32 = 3;

/// A Glowgrid panel: `fill` with stepped (pixel) corners and a hard black
/// offset shadow of `shadow` px. No rounded corners, no soft shadows.
pub fn panel(fb: &mut Framebuffer, x: i32, y: i32, w: i32, h: i32, fill: [u8; 3], shadow: i32) {
    if shadow > 0 {
        step_rect(fb, x + shadow, y + shadow, w, h, P::SHADOW);
    }
    step_rect(fb, x, y, w, h, fill);
}

/// A rectangle with its four corner pixels cut (a one-step pixel corner).
pub fn step_rect(fb: &mut Framebuffer, x: i32, y: i32, w: i32, h: i32, c: [u8; 3]) {
    if w < 3 || h < 3 {
        fb.rect(x, y, w, h, c);
        return;
    }
    fb.rect(x + 1, y, w - 2, h, c);
    fb.rect(x, y + 1, 1, h - 2, c);
    fb.rect(x + w - 1, y + 1, 1, h - 2, c);
}

/// Glowgrid's sub-head marker: a two-step accent square with a hard shadow.
pub fn marker(fb: &mut Framebuffer, x: i32, y: i32, c: [u8; 3]) {
    fb.rect(x + 1, y + 1, 4, 4, P::SHADOW);
    fb.rect(x, y, 4, 4, c);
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
    pub const APPS: [u8; 7] = [0b1101100, 0b1101100, 0b0000000, 0b1101100, 0b1101100, 0b0000000, 0b0000000];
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
        let need = if rows.iter().any(|r| !r.sub.is_empty()) { 2 * lh + 6 } else { lh + 10 };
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

        // Selection bar first, rows on top: a raised panel with a hard
        // shadow, clipped to the list, and the row's light as a marker.
        let bar_y = y0 + (by - sc) as i32;
        let (top_y, bot_y) = (bar_y.max(y0), (bar_y + rh - 1).min(y0 + h));
        if bot_y > top_y {
            fb.rect(4, top_y + 2, W as i32 - 8, bot_y - top_y, P::SHADOW);
            if bar_y >= y0 && bar_y + rh - 1 <= y0 + h {
                step_rect(fb, 2, bar_y, W as i32 - 8, rh - 2, RAISED);
            } else {
                fb.rect(2, top_y, W as i32 - 8, bot_y - top_y - 1, RAISED);
            }
            if let Some(r) = rows.get(self.sel) {
                let my = bar_y + (rh - 4) / 2 - 1;
                if my >= y0 && my + 5 <= y0 + h {
                    marker(fb, 6, my, r.accent);
                }
            }
        }
        // Keep the shadow inside the list area.
        fb.rect(0, y0 + h, W as i32, 2.min(H as i32 - y0 - h).max(0), P::BG);

        for (i, r) in rows.iter().enumerate() {
            let y = y0 + i as i32 * rh - sc as i32;
            if y + rh <= y0 || y >= y0 + h {
                continue;
            }
            let selected = i == self.sel;
            let tc = if selected { P::INK } else { P::mix(P::INK, P::DIM, 0.45) };
            let rw = if r.right.is_empty() { 0 } else { text::width(r.right) + 8 };
            let room = W as i32 - 16 - 14 - rw;
            if r.sub.is_empty() {
                text::draw(fb, 16, y + (rh - lh) / 2 - 1, &text::fit(r.title, room), tc);
            } else {
                text::draw(fb, 16, y + 1, &text::fit(r.title, room), tc);
                text::draw(fb, 16, y + 1 + lh, &text::fit(r.sub, room), P::DIM);
            }
            if !r.right.is_empty() {
                let rc = if selected { P::accent() } else { P::DIM };
                text::right(fb, W as i32 - 12, y + (rh - lh) / 2 - 1, r.right, rc);
            }
            if !selected && i + 1 != self.sel {
                fb.rect(16, y + rh - 1, W as i32 - 32, 1, SURFACE);
            }
        }
        // Clip anything drawn above the list area by the status bar later.
        if n > visible {
            // Scroll position: a thin wire on the right edge.
            let track = h - 4;
            let len = (track * visible as i32 / n as i32).max(8);
            let pos = (track - len) * top / (n - visible) as i32;
            fb.rect(W as i32 - 3, y0 + 2, 2, track, SURFACE);
            fb.rect(W as i32 - 3, y0 + 2 + pos, 2, len, P::STONE_LIT);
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
    let lh = text::line();
    let h = lh + 8;
    step_rect(fb, x, y, w, h, SURFACE);
    fb.rect(x + 1, y + h - 2, w - 2, 2, focus);
    // Show the end of the text: drop characters from the front until it
    // fits with room for the caret.
    let room = w - 14;
    let mut shown: &str = &inp.text;
    while text::width(shown) > room {
        let mut it = shown.chars();
        it.next();
        shown = it.as_str();
    }
    let end = text::draw(fb, x + 5, y + 4, shown, P::INK);
    if inp.composing(now) {
        let last = shown.chars().last().map(|c| {
            let mut b = [0u8; 4];
            text::width(c.encode_utf8(&mut b))
        });
        let lw = last.unwrap_or(4).max(2);
        fb.rect(end - lw, y + 4 + lh - 1, lw, 2, P::decide());
    } else if (now / 500) % 2 == 0 {
        // Glowgrid terminal caret: a block, blinking at 1 Hz.
        fb.rect(end + 1, y + 4, 2, lh - 2, focus);
    }
    let ml = inp.mode_label();
    text::label(fb, x + w - 2 - text::label_width(ml), y - 10, ml, P::DIM);
}

/// A centred screen title: Pixelify Sans in the hot accent with a hard
/// one-step shadow, led by an accent marker. Neutral colours (ink, dim,
/// the accent) become the hot accent; a meaningful light (the agent, a
/// decision, the SIM) is kept.
pub fn title(fb: &mut Framebuffer, y: i32, s: &str, c: [u8; 3]) {
    let neutral = c == P::DIM || c == P::INK || c == P::accent();
    let tc = if neutral { P::accent_hot() } else { c };
    let mc = if neutral { P::accent() } else { c };
    // Long titles (file names, SIM menus) are cut to fit the screen.
    let mut s = s;
    let mut cut = alloc::string::String::new();
    if text::width_of(text::Face::Display, s) > W as i32 - 24 {
        let room = W as i32 - 24 - text::width_of(text::Face::Display, "...");
        let mut w = 0;
        for ch in s.chars() {
            let mut b = [0u8; 4];
            w += text::width_of(text::Face::Display, ch.encode_utf8(&mut b));
            if w > room {
                break;
            }
            cut.push(ch);
        }
        cut.push_str("...");
        s = &cut;
    }
    let tw = text::width_of(text::Face::Display, s);
    let x = (W as i32 - tw + 8) / 2;
    marker(fb, x - 10, y + 5, mc);
    text::display(fb, x, y - 2, s, tc, P::title_shadow());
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
