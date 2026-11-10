//! E-book reader: wrapped text with smooth spring scrolling. Up/Down move
//! a line, Left/Right (or 4/6) turn a page, 2/8 jump 10%.

use alloc::string::String;
use alloc::vec::Vec;

use wp_living::{palette as P, text, Framebuffer, W};

use crate::motion::Anim;
use crate::platform::{Key, Platform};
use crate::ui::{self, Ctx};
use crate::{Nav, Screen, Sys};

const TOP: i32 = ui::BODY_Y + 18;

/// Lines per page and the line width in pixels for the current text size.
fn page() -> (usize, usize) {
    (((ui::BODY_H - 26) / text::line()) as usize, (W as i32 - 16) as usize)
}

pub struct Reader {
    title: String,
    body: String,
    /// Byte ranges of each wrapped line, computed once on open: drawing a
    /// page then costs only the lines on screen, however long the book.
    lines: Vec<(u32, u32)>,
    total: usize,
    line: usize,
    y: Anim,
    /// Text size the layout was made for; re-wrapped when it changes.
    size: usize,
}

impl Reader {
    pub fn new(title: &str, bytes: &[u8]) -> Self {
        let body = ui::printable(bytes);
        let lines = layout(&body, page().1, text::width);
        let total = lines.len();
        Reader { title: String::from(title), body, lines, total, line: 0, y: Anim::new(0.0, 0.35, 0.0), size: text::size() }
    }

    fn max_line(&self) -> usize {
        self.total.saturating_sub(page().0)
    }
}

impl Screen for Reader {
    fn key(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        let m = self.max_line();
        let lines = page().0;
        match k {
            Key::Down => self.line = (self.line + 1).min(m),
            Key::Up => self.line = self.line.saturating_sub(1),
            Key::Right | Key::Digit(6) | Key::Ok => self.line = (self.line + lines - 1).min(m),
            Key::Left | Key::Digit(4) => self.line = self.line.saturating_sub(lines - 1),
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
        let (lines, maxw) = page();
        let lh = text::line();
        if text::size() != self.size {
            // Keep the reading position as a fraction of the book.
            let f = self.line as f32 / self.total.max(1) as f32;
            self.size = text::size();
            self.lines = layout(&self.body, maxw, text::width);
            self.total = self.lines.len();
            self.line = ((f * self.total as f32) as usize).min(self.max_line());
            self.y.snap(self.line as f32);
        }
        self.y.to(self.line as f32);
        let y = self.y.at(cx.now, cx.policy);
        let first = y as usize;
        let frac = ((y - first as f32) * lh as f32) as i32;

        // Glowgrid: colour on dark covers, ink on paper inside. The page is
        // the theme's paper tint with ink text. Draw one extra line so the
        // scroll can slide; clip to the page.
        let paper = P::paper();
        fb.rect(0, TOP - 4, W as i32, lines as i32 * lh + 8, paper);
        for (i, &(a, b)) in self.lines.iter().skip(first).take(lines + 1).enumerate() {
            let ln = &self.body[a as usize..b as usize];
            text::draw(fb, 8, TOP - frac + i as i32 * lh, ln, P::PAPER_INK);
        }
        // Clip what slid outside the page: the margins stay paper, the
        // rest is the dark ground.
        fb.rect(0, TOP - 4, W as i32, 4, paper);
        fb.rect(0, TOP + lines as i32 * lh, W as i32, 4, paper);
        fb.rect(0, ui::BODY_Y, W as i32, TOP - 4 - ui::BODY_Y, P::BG);
        let bottom = TOP + lines as i32 * lh + 4;
        fb.rect(0, bottom, W as i32, ui::BODY_Y + ui::BODY_H - bottom, P::BG);

        let pct = if self.max_line() == 0 { 100 } else { self.line * 100 / self.max_line() };
        let mut s = String::new();
        let _ = core::fmt::write(&mut s, format_args!("{}%", pct));
        // Running head in Silkscreen, like a book's folio.
        let pw = text::label_width(&s);
        let t = text::fit(&self.title, W as i32 - 24 - pw);
        text::label(fb, 6, ui::BODY_Y + 4, &t, P::accent());
        text::label(fb, W as i32 - 6 - pw, ui::BODY_Y + 4, &s, P::DIM);
        // Progress under the page: stone track, accent fill, hard pixels.
        let w = (W as i32 - 12) * pct as i32 / 100;
        fb.rect(6, bottom + 3, W as i32 - 12, 2, ui::SEAM);
        fb.rect(6, bottom + 3, w, 2, P::accent());
        self.y.active()
    }
}

/// Greedy word wrap into byte ranges (ASCII text, see `ui::printable`),
/// `maxw` pixels wide as measured by `width`.
fn layout(s: &str, maxw: usize, width: impl Fn(&str) -> i32) -> Vec<(u32, u32)> {
    let maxw = maxw as i32;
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
            // The first byte that no longer fits (at least one per line),
            // measured one character at a time so long books open fast.
            let mut w = 0;
            let mut lim = start;
            while lim < end {
                w += width(&s[lim..lim + 1]);
                if w > maxw && lim > start {
                    break;
                }
                lim += 1;
            }
            if lim == end {
                out.push((start as u32, end as u32));
                break;
            }
            // Break at the last space within the limit; a space right
            // after the limit means the word fits exactly.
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
        let l = layout(s, 7, |t| t.len() as i32);
        let lines: alloc::vec::Vec<&str> = l.iter().map(|&(a, b)| &s[a as usize..b as usize]).collect();
        assert_eq!(lines, ["aaa bbb", "ccc", "", "ddd"]);
    }
}
