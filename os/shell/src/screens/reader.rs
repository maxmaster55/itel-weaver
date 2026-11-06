//! E-book reader: wrapped text with smooth spring scrolling. Up/Down move
//! a line, Left/Right (or 4/6) turn a page, 2/8 jump 10%.

use alloc::string::String;
use alloc::vec::Vec;

use wp_living::{palette as P, text, Framebuffer, W};

use crate::motion::Anim;
use crate::platform::{Key, Platform};
use crate::screens::PAPER;
use crate::ui::{self, Ctx};
use crate::{Nav, Screen, Sys};

const COLS: usize = 38;
const TOP: i32 = ui::BODY_Y + 18;
const LINES: usize = ((ui::BODY_H - 26) / text::LINE) as usize;

pub struct Reader {
    title: String,
    body: String,
    /// Byte ranges of each wrapped line, computed once on open: drawing a
    /// page then costs only the lines on screen, however long the book.
    lines: Vec<(u32, u32)>,
    total: usize,
    line: usize,
    y: Anim,
}

impl Reader {
    pub fn new(title: &str, bytes: &[u8]) -> Self {
        let body = ui::printable(bytes);
        let lines = layout(&body, COLS);
        let total = lines.len();
        Reader { title: String::from(title), body, lines, total, line: 0, y: Anim::new(0.0, 0.35, 0.0) }
    }

    fn max_line(&self) -> usize {
        self.total.saturating_sub(LINES)
    }
}

impl Screen for Reader {
    fn key(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        let m = self.max_line();
        match k {
            Key::Down => self.line = (self.line + 1).min(m),
            Key::Up => self.line = self.line.saturating_sub(1),
            Key::Right | Key::Digit(6) | Key::Ok => self.line = (self.line + LINES - 1).min(m),
            Key::Left | Key::Digit(4) => self.line = self.line.saturating_sub(LINES - 1),
            Key::Digit(8) => self.line = (self.line + self.total / 10).min(m),
            Key::Digit(2) => self.line = self.line.saturating_sub(self.total / 10),
            Key::SoftR | Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("", "Page", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        self.y.to(self.line as f32);
        let y = self.y.at(cx.now, cx.policy);
        let first = y as usize;
        let frac = ((y - first as f32) * text::LINE as f32) as i32;

        // Draw one extra line so the scroll can slide; clip to the page.
        fb.rect(0, TOP - 2, W as i32, LINES as i32 * text::LINE + 4, [10, 9, 8]);
        for (i, &(a, b)) in self.lines.iter().skip(first).take(LINES + 1).enumerate() {
            let ln = &self.body[a as usize..b as usize];
            text::draw(fb, 6, TOP - frac + i as i32 * text::LINE, ln, PAPER);
        }
        // Clip what slid outside the page.
        fb.rect(0, ui::BODY_Y, W as i32, TOP - 2 - ui::BODY_Y, P::BG);
        let bottom = TOP + LINES as i32 * text::LINE + 2;
        fb.rect(0, bottom, W as i32, ui::BODY_Y + ui::BODY_H - bottom, P::BG);

        text::draw(fb, 6, ui::BODY_Y + 3, &self.title, P::DIM);
        let pct = if self.max_line() == 0 { 100 } else { self.line * 100 / self.max_line() };
        let mut s = String::new();
        let _ = core::fmt::write(&mut s, format_args!("{}%", pct));
        text::right(fb, W as i32 - 6, ui::BODY_Y + 3, &s, P::DIM);
        // Progress wire under the page.
        let w = (W as i32 - 12) * pct as i32 / 100;
        fb.rect(6, bottom + 2, W as i32 - 12, 1, ui::SEAM);
        fb.rect(6, bottom + 2, w, 1, PAPER);
        self.y.active()
    }
}

/// Greedy word wrap into byte ranges (ASCII text, see `ui::printable`).
fn layout(s: &str, cols: usize) -> Vec<(u32, u32)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i <= b.len() {
        // One paragraph.
        let end = b[i..].iter().position(|&c| c == b'\n').map_or(b.len(), |p| i + p);
        let mut start = i;
        if start == end {
            out.push((start as u32, start as u32));
        }
        while start < end {
            if end - start <= cols {
                out.push((start as u32, end as u32));
                break;
            }
            // Break at the last space within the column limit; a space
            // right after the limit means the word fits exactly.
            let lim = start + cols;
            let cut = b[start..=lim].iter().rposition(|&c| c == b' ').map(|p| start + p);
            match cut {
                Some(c) if c > start => {
                    out.push((start as u32, c as u32));
                    start = c + 1;
                }
                _ => {
                    out.push((start as u32, lim as u32));
                    start = lim;
                }
            }
        }
        i = end + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::layout;

    #[test]
    fn wraps_on_spaces_and_keeps_paragraphs() {
        let s = "aaa bbb ccc\n\nddd";
        let l = layout(s, 7);
        let lines: alloc::vec::Vec<&str> = l.iter().map(|&(a, b)| &s[a as usize..b as usize]).collect();
        assert_eq!(lines, ["aaa bbb", "ccc", "", "ddd"]);
    }
}
