//! Hex + ASCII viewer for anything else, with a header of size and type.

use super::sniff::{human, Kind};
use super::text::Src;
use crate::app::{Cx, Nav, Screen};
use crate::apps::arrow;
use crate::gfx::Canvas;
use crate::input::{Ev, Key};
use crate::ui::BODY_H;

const PER: u64 = 8;

pub struct Hex {
    name: String,
    src: Src,
    size: u64,
    kind: Kind,
    top: u64, // row
}

impl Hex {
    pub fn new(name: &str, src: Src, kind: Kind) -> Self {
        let size = src.size();
        Hex { name: name.into(), src, size, kind, top: 0 }
    }
    fn rows(&self) -> u64 {
        ((BODY_H - 30) / 10) as u64
    }
    fn last_row(&self) -> u64 {
        (self.size.saturating_sub(1) / PER).saturating_sub(self.rows() - 1)
    }
    /// One row as text: "0001a0 de ad be ef 00 11 22 33 |........|"
    pub fn row(off: u64, b: &[u8]) -> String {
        let mut s = format!("{:06x} ", off & 0xff_ffff);
        for i in 0..PER as usize {
            match b.get(i) {
                Some(v) => s.push_str(&format!("{v:02x} ")),
                None => s.push_str("   "),
            }
        }
        s.push('|');
        for &c in b {
            s.push(if (32..127).contains(&c) { c as char } else { '.' });
        }
        s
    }
}

impl Screen for Hex {
    fn title(&self) -> String {
        self.name.clone()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Top".into(), format!("{}%", if self.size == 0 { 100 } else { ((self.top + self.rows()) * PER * 100 / self.size).min(100) }), "Back".into())
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        let last = self.last_row();
        let page = self.rows();
        match arrow(e) {
            Some(Key::Up) => self.top = self.top.saturating_sub(1),
            Some(Key::Down) => self.top = (self.top + 1).min(last),
            Some(Key::Left) => self.top = self.top.saturating_sub(page),
            Some(Key::Right) => self.top = (self.top + page).min(last),
            _ => match e {
                Ev::Press(Key::SoftR) => return Nav::Pop,
                Ev::Press(Key::SoftL) | Ev::Press(Key::Digit(0)) => self.top = 0,
                Ev::Press(Key::Digit(9)) => self.top = last,
                _ => {}
            },
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        g.text_fit(3, 2, &format!("{}  {}", human(self.size), self.kind.label()), 39, t.accent);
        if self.kind == Kind::Pdf {
            g.text(3, 13, "PDF: no viewer", t.warn);
        } else {
            g.text_fit(3, 13, &format!("{} bytes", self.size), 39, t.dim);
        }
        g.hline(0, 25, 240, t.line);
        let n = self.rows();
        let buf = self.src.read_at(self.top * PER, (n * PER) as usize);
        for (i, chunk) in buf.chunks(PER as usize).enumerate() {
            let line = Hex::row((self.top + i as u64) * PER, chunk);
            g.text(0, 29 + 10 * i as i32, &line, t.ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn row_format() {
        let r = Hex::row(0x1a0, b"AB\x00");
        assert!(r.starts_with("0001a0 41 42 00 "));
        assert!(r.ends_with("|AB."));
        assert_eq!(r.len(), 7 + 24 + 1 + 3);
    }
}
