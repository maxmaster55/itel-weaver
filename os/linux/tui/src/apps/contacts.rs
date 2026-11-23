//! Contacts from <data>/contacts.vcf (FN and TEL lines), shared with the
//! weaveros wapps.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H};

#[derive(Clone)]
pub struct Contact {
    pub name: String,
    pub num: String,
}

/// The phone's contacts and then the SIM's (sim.vcf, read from the SIM by
/// the Contacts screen), without repeating a number.
pub fn load(cx: &Cx) -> Vec<Contact> {
    load_from(&cx.data)
}

/// `load` for code without the context (devlink, apps): <data> given.
pub fn load_from(data: &std::path::Path) -> Vec<Contact> {
    let mut out = read_vcf(&data.join("contacts.vcf"));
    for c in read_vcf(&data.join("sim.vcf")) {
        if !out.iter().any(|o| same(&o.num, &c.num)) {
            out.push(c);
        }
    }
    crate::sort::by_key(&mut out, |c| c.name.to_lowercase());
    out
}

pub fn sim_numbers(cx: &Cx) -> Vec<String> {
    read_vcf(&cx.path("sim.vcf")).into_iter().map(|c| c.num).collect()
}

fn read_vcf(p: &std::path::Path) -> Vec<Contact> {
    let mut out = Vec::new();
    let Ok(s) = std::fs::read_to_string(p) else { return out };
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
    out
}

pub fn digits(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect()
}

/// A number in its national form: digits only, "+20" / "0020" / "20"
/// (Egypt, 12 digits) become the leading 0, other "+cc" / "00cc" keep the
/// country code without the + (so "+44 20 ..." and "004420..." match).
pub fn norm(s: &str) -> String {
    let d: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    let d = if s.trim_start().starts_with('+') { d } else if let Some(r) = d.strip_prefix("00") { r.to_string() } else { d };
    match d.strip_prefix("20") {
        Some(r) if d.len() >= 11 && !r.starts_with('0') && (s.trim_start().starts_with('+') || s.trim_start().starts_with("00") || d.len() == 12) => format!("0{r}"),
        _ => d,
    }
}

/// Same number: equal national forms (see `norm`), or, for numbers of 9
/// digits or more, the same last 9 digits (+country vs 0 forms elsewhere).
pub fn same(a: &str, b: &str) -> bool {
    let (na, nb) = (norm(a), norm(b));
    if !na.is_empty() && na == nb {
        return true;
    }
    let (a, b) = (digits(a), digits(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if na.len() < 9 || nb.len() < 9 {
        return false;
    }
    let ta: String = a.chars().rev().filter(|c| *c != '+').take(9).collect();
    let tb: String = b.chars().rev().filter(|c| *c != '+').take(9).collect();
    ta == tb
}

pub fn name_of(cx: &Cx, num: &str) -> Option<String> {
    name_in(&cx.data, num)
}

/// The contact's name for a number in any form (+20..., 0020..., 0...).
pub fn name_in(data: &std::path::Path, num: &str) -> Option<String> {
    if num.trim().is_empty() {
        return None;
    }
    load_from(data).into_iter().find(|c| same(&c.num, num)).map(|c| c.name).filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
    use super::{norm, same};
    #[test]
    fn numbers() {
        assert_eq!(norm("+201029914996"), "01029914996");
        assert_eq!(norm("00201029914996"), "01029914996");
        assert_eq!(norm("201029914996"), "01029914996");
        assert_eq!(norm("010 2991 4996"), "01029914996");
        assert!(same("+201029914996", "01029914996"));
        assert!(same("0020 102 991 4996", "+20 10 2991 4996"));
        assert!(same("+442071234567", "00442071234567"));
        assert!(!same("01029914996", "01029914997"));
        assert!(same("123", "123") && !same("123", "0123"));
    }
}

pub struct Contacts {
    list: List,
    all: Vec<Contact>,
    sim: Vec<String>,
    reading: bool,
}

impl Contacts {
    #[inline(never)] // several openers (drawer, routes): one copy in the core
    pub fn new() -> Self {
        Contacts { list: List::new(), all: Vec::new(), sim: Vec::new(), reading: false }
    }
}

impl Contacts {
    fn reload(&mut self, cx: &Cx) {
        self.all = load(cx);
        self.sim = sim_numbers(cx);
        self.list.n = self.all.len();
        self.list.set(self.list.sel.min(self.all.len().saturating_sub(1)));
    }
    fn read_sim(&mut self, cx: &mut Cx) {
        self.reading = true;
        cx.modem.send(crate::modem::Req::SimBook);
        cx.say("Reading SIM contacts");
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
        self.reload(cx);
        // the SIM's contacts are read once, then kept in sim.vcf (hold * reads again)
        if !cx.path("sim.vcf").exists() && !self.reading {
            self.read_sim(cx);
        }
    }
    fn event(&mut self, e: &crate::modem::Event, cx: &mut Cx) {
        if let crate::modem::Event::SimBook(r) = e {
            self.reading = false;
            match r {
                Ok(v) => {
                    let mut f = String::new();
                    for (n, num) in v {
                        f.push_str(&format!("BEGIN:VCARD\nVERSION:3.0\nFN:{n}\nTEL:{num}\nEND:VCARD\n"));
                    }
                    let _ = std::fs::write(cx.path("sim.vcf"), f);
                    cx.say(format!("{} SIM contacts", v.len()));
                    self.reload(cx);
                }
                Err(e) => cx.say(format!("SIM contacts: {e}")),
            }
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        let cur = self.all.get(self.list.sel).cloned();
        match (e, cur) {
            (Ev::Press(Key::SoftR), _) => Nav::Pop,
            (Ev::Long(Key::Star), _) => {
                self.read_sim(cx);
                Nav::Stay
            }
            (Ev::Press(Key::Ok | Key::Call), Some(c)) => Nav::Push(Box::new(super::call::CallScreen::new(Some(c.num)))),
            (Ev::Press(Key::SoftL), Some(c)) => Nav::Push(Box::new(super::msgs::Chat::new(c.num))),
            (Ev::Press(Key::Digit(d)), _) => {
                // jump to the first name starting with a letter of that key
                // (Latin letters, or the Arabic keypad's: 8 finds ف ق ك ل م)
                let set = format!("{}{}", crate::t9::TEXT[d as usize], crate::t9::ARABIC[d as usize]);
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
        if self.all.is_empty() {
            if self.reading {
                ui::empty(g, t, cx, "Reading the SIM\u{2026}", "");
            } else {
                ui::empty(g, t, cx, "No contacts", "put a vCard file at");
                let p = cx.path("contacts.vcf").to_string_lossy().to_string();
                g.tx_fit(&crate::gfx::assets::R11, 12, 166, &p, W - 24, t.ink);
            }
            return;
        }
        use crate::gfx::assets::{M11, M13, R11};
        let all = &self.all;
        let simn = &self.sim;
        self.list.draw(g, t, ui::GUTTER, 2, W - 2 * ui::GUTTER, BODY_H - 4, 34, |g, i, y, _sel| {
            let c = &all[i];
            let name = if c.name.is_empty() { &c.num } else { &c.name };
            ui::avatar(g, t, 14, y + 5, 24, name);
            let sim = simn.iter().any(|n| n == &c.num);
            let sw = if sim { crate::gfx::tw(&M11, "SIM") + 10 } else { 0 };
            g.tx_fit(&M13, 46, y + 15, name, W - 64 - sw, t.ink);
            g.tx_fit(&R11, 46, y + 28, &c.num, W - 64, t.dim);
            if sim {
                let x = ui::CX1 - sw;
                g.rr(x, y + 4, sw, 14, 7, t.panel, 255);
                g.tx_center(&M11, x + sw / 2, y + 15, "SIM", t.accent);
            }
        });
    }
}
