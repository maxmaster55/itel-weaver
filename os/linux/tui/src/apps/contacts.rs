//! Contacts from <data>/contacts.vcf (FN and TEL lines), shared with the
//! weaveros wapps.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H, ROW};

#[derive(Clone)]
pub struct Contact {
    pub name: String,
    pub num: String,
}

pub fn load(cx: &Cx) -> Vec<Contact> {
    let mut out = Vec::new();
    let Ok(s) = std::fs::read_to_string(cx.path("contacts.vcf")) else { return out };
    let mut name = String::new();
    for l in s.lines() {
        let l = l.trim_end();
        if l.starts_with("BEGIN:VCARD") {
            name.clear();
        } else if let Some(n) = l.strip_prefix("FN:") {
            name = n.to_string();
        } else if l.starts_with("TEL") {
            if let Some((_, num)) = l.split_once(':') {
                out.push(Contact { name: name.clone(), num: num.to_string() });
            }
        }
    }
    out.sort_by_key(|c| c.name.to_lowercase());
    out
}

pub fn digits(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect()
}

/// Same number, ignoring +country vs 0 forms by comparing the last 9 digits.
pub fn same(a: &str, b: &str) -> bool {
    let (a, b) = (digits(a), digits(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let ta: String = a.chars().rev().filter(|c| *c != '+').take(9).collect();
    let tb: String = b.chars().rev().filter(|c| *c != '+').take(9).collect();
    ta == tb
}

pub fn name_of(cx: &Cx, num: &str) -> Option<String> {
    load(cx).into_iter().find(|c| same(&c.num, num)).map(|c| c.name).filter(|n| !n.is_empty())
}

pub struct Contacts {
    list: List,
    all: Vec<Contact>,
}

impl Contacts {
    pub fn new() -> Self {
        Contacts { list: List::new(), all: Vec::new() }
    }
}

impl Screen for Contacts {
    fn title(&self) -> String {
        "Contacts".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if self.all.is_empty() {
            return (String::new(), String::new(), "Back".into());
        }
        ("SMS".into(), "Call".into(), "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.all = load(cx);
        self.list.n = self.all.len();
        self.list.set(self.list.sel);
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        let cur = self.all.get(self.list.sel).cloned();
        match (e, cur) {
            (Ev::Press(Key::SoftR), _) => Nav::Pop,
            (Ev::Press(Key::Ok | Key::Call), Some(c)) => Nav::Push(Box::new(super::call::CallScreen::new(Some(c.num)))),
            (Ev::Press(Key::SoftL), Some(c)) => Nav::Push(Box::new(super::msgs::Chat::new(c.num))),
            (Ev::Press(Key::Digit(d)), _) => {
                // jump to the first name starting with a letter of that key
                let set = crate::t9::TEXT[d as usize];
                if let Some(i) = self.all.iter().position(|c| c.name.chars().next().is_some_and(|f| set.contains(f.to_ascii_lowercase()))) {
                    self.list.set(i);
                }
                let _ = cx;
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &format!("contacts {}", self.all.len()));
        if self.all.is_empty() {
            g.text(12, 22, "no contacts", t.dim);
            g.text(12, 36, "put a vCard file at", t.dim);
            g.text_fit(12, 48, &cx.path("contacts.vcf").to_string_lossy(), 35, t.ink);
            return;
        }
        let all = &self.all;
        self.list.draw(g, t, 4, 12, W - 10, BODY_H - 20, ROW + 4, |g, i, y, sel| {
            let c = &all[i];
            g.icon(8, y + 2, &ICON_USER, if sel { t.accent } else { t.dim });
            g.text_fit(26, y + 4, if c.name.is_empty() { &c.num } else { &c.name }, 18, if sel { t.ink } else { t.ink });
            g.text_right(W - 12, y + 4, &c.num.chars().rev().take(9).collect::<String>().chars().rev().collect::<String>(), t.dim);
        });
    }
}
