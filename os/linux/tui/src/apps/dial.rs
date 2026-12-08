//! The dialler: digits in big type, the matching contact under them.
//! Hold 0 for +; the right soft key deletes (hold to clear). Hold 1 calls
//! voicemail, hold 2-9 the speed dial numbers (crate::incall, calls.conf).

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
            // hold 1: voicemail; hold 2-9: speed dial (Settings > Calls)
            Ev::Long(Key::Digit(d)) if (1..=9).contains(&d) && self.num == ((b'0' + d) as char).to_string() => {
                let n = if d == 1 { crate::incall::voicemail() } else { crate::incall::speed(d) };
                return match n {
                    Some(n) => Nav::Replace(Box::new(super::call::CallScreen::new(Some(n)))),
                    None => {
                        cx.say(if d == 1 { "Set the voicemail number in Settings > Calls" } else { "No speed dial on this key: Settings > Calls" });
                        Nav::Stay
                    }
                };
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
                if ok.is_ok() {
                    cx.mascot.react(crate::mascot::Ev::Saved);
                }
                cx.say(if ok.is_ok() { "Saved to contacts" } else { "Cannot save" });
            }
            _ => return Nav::Stay,
        }
        self.refresh(cx);
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        use crate::gfx::assets::{M11, M13, R11, R13, SB16, SB28};
        use crate::gfx::tw;
        let t = &cx.t;
        // the number in big type, centred, cut at the front when long
        let f = if tw(&SB28, &self.num) <= W - 24 { &SB28 } else { &SB16 };
        let mut vis = self.num.clone();
        while tw(f, &vis) > W - 24 && !vis.is_empty() {
            vis.remove(0);
        }
        if self.num.is_empty() {
            g.tx_center(&R13, W / 2, 40, "Type a number", t.dim);
        } else {
            let w = g.tx_center(f, W / 2, 44, &vis, t.ink);
            if crate::apps::blink() {
                g.fill(W / 2 + w / 2 + 2, 22, 2, 26, t.accent);
            }
        }
        // the matching contacts, as chips
        let mut y = 58;
        for (i, c) in self.matches.iter().take(3).enumerate() {
            let s = format!("{}  {}", c.name, c.num);
            let cw = (tw(&M11, &s) + 34).min(W - 24);
            let x = (W - cw) / 2;
            g.rr(x, y, cw, 20, 10, if i == 0 { t.card } else { t.panel }, 255);
            ui::avatar(g, t, x + 3, y + 3, 14, &c.name);
            g.tx_fit(&M11, x + 24, y + 14, &s, cw - 32, if i == 0 { t.ink } else { t.dim });
            y += 24;
        }
        // the keypad, as soft keys
        let y0 = BODY_H - 4 * 30 - 6;
        let keys = [("1", ""), ("2", "abc"), ("3", "def"), ("4", "ghi"), ("5", "jkl"), ("6", "mno"), ("7", "pqrs"), ("8", "tuv"), ("9", "wxyz"), ("*", ""), ("0", "+"), ("#", "")];
        let kw = (W - 2 * ui::GUTTER - 2 * 6) / 3;
        for (i, (k, l)) in keys.iter().enumerate() {
            let x = ui::GUTTER + (i % 3) as i32 * (kw + 6);
            let y = y0 + (i / 3) as i32 * 30;
            g.rr(x, y, kw, 26, 13, t.panel, 255);
            if l.is_empty() {
                g.tx_center(&SB16, x + kw / 2, y + 19, k, t.ink);
            } else {
                let w = tw(&SB16, k) + 6 + tw(&R11, l);
                let lx = x + (kw - w) / 2;
                g.tx(&SB16, lx, y + 19, k, t.ink);
                g.tx(&R11, lx + tw(&SB16, k) + 6, y + 18, l, t.dim);
            }
        }
        let _ = &M13;
    }
}
