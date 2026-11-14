//! A scrolling page of wrapped text, shared by the reader and the browser.
//! Link markers like "[3]" are drawn in the accent colour.

use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::theme::Theme;
use crate::ui::BODY_H;

pub const COLS: usize = 38;
const LH: i32 = 12;

pub struct TextView {
    pub lines: Vec<String>,
    pub top: usize,
}

pub fn rows() -> usize {
    ((BODY_H - 12) / LH) as usize
}

impl TextView {
    pub fn new(text: &str) -> Self {
        TextView { lines: super::kit::wrap(text, COLS), top: 0 }
    }
    fn max(&self) -> usize {
        self.lines.len().saturating_sub(rows())
    }
    pub fn pct(&self) -> usize {
        if self.max() == 0 { 100 } else { self.top * 100 / self.max() }
    }
    /// true if the key scrolled
    pub fn key(&mut self, e: Ev) -> bool {
        let page = rows().saturating_sub(1).max(1);
        let m = self.max();
        match e {
            Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => self.top = (self.top + 1).min(m),
            Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => self.top = self.top.saturating_sub(1),
            Ev::Press(Key::Right) | Ev::Repeat(Key::Right) | Ev::Press(Key::Digit(6)) => self.top = (self.top + page).min(m),
            Ev::Press(Key::Left) | Ev::Repeat(Key::Left) | Ev::Press(Key::Digit(4)) => self.top = self.top.saturating_sub(page),
            Ev::Press(Key::Digit(8)) => self.top = (self.top + self.lines.len() / 10).min(m),
            Ev::Press(Key::Digit(2)) => self.top = self.top.saturating_sub(self.lines.len() / 10),
            Ev::Press(Key::Digit(1)) => self.top = 0,
            Ev::Press(Key::Digit(7)) => self.top = m,
            _ => return false,
        }
        true
    }
    pub fn draw(&self, g: &mut Canvas, t: &Theme) {
        for (i, l) in self.lines.iter().skip(self.top).take(rows()).enumerate() {
            let y = 4 + i as i32 * LH;
            let mut x = 4;
            let b: Vec<char> = l.chars().collect();
            let mut k = 0;
            let mut seg = String::new();
            while k < b.len() {
                // a [n] marker
                let mut e = 0;
                if b[k] == '[' {
                    let mut j = k + 1;
                    while j < b.len() && b[j].is_ascii_digit() {
                        j += 1;
                    }
                    if j > k + 1 && j < b.len() && b[j] == ']' {
                        e = j + 1;
                    }
                }
                if e > 0 {
                    x += g.text(x, y, &seg, t.ink);
                    seg.clear();
                    let m: String = b[k..e].iter().collect();
                    x += g.text(x, y, &m, t.accent);
                    k = e;
                } else {
                    seg.push(b[k]);
                    k += 1;
                }
            }
            g.text(x, y, &seg, t.ink);
        }
        // scroll bar
        let n = self.lines.len();
        if n > rows() {
            let h = BODY_H - 8;
            let bh = (h * rows() as i32 / n as i32).max(6);
            let by = 4 + (h - bh) * self.top as i32 / self.max().max(1) as i32;
            g.fill(W - 3, by, 2, bh, t.line);
        }
    }
}
