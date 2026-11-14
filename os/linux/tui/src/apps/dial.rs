//! The dialler: digits in big type, the matching contact under them.
//! Hold 0 for +; the right soft key deletes (hold to clear).

use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, BODY_H};

pub struct Dial {
    num: String,
    matches: Vec<super::contacts::Contact>,
}

impl Dial {
    pub fn new(start: String) -> Self {
        Dial { num: start, matches: Vec::new() }
    }
    fn refresh(&mut self, cx: &Cx) {
        let d = super::contacts::digits(&self.num);
        self.matches = if d.len() < 2 {
            Vec::new()
        } else {
            super::contacts::load(cx).into_iter().filter(|c| super::contacts::digits(&c.num).contains(&d)).take(4).collect()
        };
    }
}

impl Screen for Dial {
    fn title(&self) -> String {
        "Phone".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Save".into(), "Call".into(), if self.num.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.refresh(cx);
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Digit(d)) if self.num.len() < 24 => self.num.push((b'0' + d) as char),
            Ev::Long(Key::Digit(0)) if self.num.ends_with('0') => {
                self.num.pop();
                self.num.push('+');
            }
            Ev::Press(Key::Star) => self.num.push('*'),
            Ev::Press(Key::Hash) => self.num.push('#'),
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) => {
                if self.num.pop().is_none() {
                    return Nav::Pop;
                }
            }
            Ev::Long(Key::SoftR) => self.num.clear(),
            Ev::Press(Key::Ok | Key::Call) => {
                if self.num.is_empty() {
                    return Nav::Replace(Box::new(super::calllog::CallLog::new()));
                }
                let n = if self.matches.len() == 1 && self.num.len() < 6 { self.matches[0].num.clone() } else { self.num.clone() };
                return Nav::Replace(Box::new(super::call::CallScreen::new(Some(n))));
            }
            Ev::Press(Key::SoftL) if !self.num.is_empty() => {
                // save: append a vCard with the number as its name for now
                use std::io::Write;
                let ok = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(cx.path("contacts.vcf"))
                    .and_then(|mut f| write!(f, "BEGIN:VCARD\nVERSION:3.0\nFN:{0}\nTEL:{0}\nEND:VCARD\n", self.num));
                cx.say(if ok.is_ok() { "Saved to contacts" } else { "Cannot save" });
            }
            _ => return Nav::Stay,
        }
        self.refresh(cx);
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, 70, "dial");
        // the number in the big font, right-aligned, scrolled to the end
        let cols = ((W - 24) / 8) as usize;
        let n = self.num.chars().count();
        let vis: String = self.num.chars().skip(n.saturating_sub(cols)).collect();
        let w = 8 * vis.chars().count() as i32;
        g.text_big(W - 14 - w, 26, &vis, t.ink);
        if crate::apps::blink() {
            g.fill(W - 13, 26, 2, 16, t.accent);
        }
        if n == 0 {
            g.text(12, 30, "type a number", t.dim);
        }
        if let Some(c) = self.matches.first() {
            g.text_fit(12, 54, &c.name, 34, t.accent);
        }
        if self.matches.len() > 1 {
            ui::panel(g, t, 2, 86, W - 4, 14 * self.matches.len() as i32 + 12, "matches");
            for (i, c) in self.matches.iter().enumerate() {
                let y = 94 + 14 * i as i32;
                g.text_fit(10, y, &c.name, 18, t.ink);
                g.text_right(W - 10, y, &c.num, t.dim);
            }
        }
        // keypad legend
        let y0 = BODY_H - 92;
        let keys = [("1", ""), ("2", "abc"), ("3", "def"), ("4", "ghi"), ("5", "jkl"), ("6", "mno"), ("7", "pqrs"), ("8", "tuv"), ("9", "wxyz"), ("*", ""), ("0", "+"), ("#", "")];
        for (i, (k, l)) in keys.iter().enumerate() {
            let x = 10 + (i % 3) as i32 * 76;
            let y = y0 + (i / 3) as i32 * 22;
            g.rbox(x, y, 68, 19, t.line);
            g.text_big(x + 8, y + 2, k, t.ink);
            g.text(x + 22, y + 6, l, t.dim);
        }
    }
}
