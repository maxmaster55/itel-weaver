//! vCard viewer: names and numbers, and Import into wtui's contacts
//! (<data>/contacts.vcf, one FN + TEL per entry).

use crate::app::{Cx, Nav, Screen};
use crate::apps::{arrow, contacts};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H, ROW};
use std::io::Write;

pub fn parse(text: &str) -> Vec<contacts::Contact> {
    // unfold continuation lines
    let mut lines: Vec<String> = Vec::new();
    for l in text.lines() {
        if (l.starts_with(' ') || l.starts_with('\t')) && !lines.is_empty() {
            lines.last_mut().unwrap().push_str(l[1..].trim_end());
        } else {
            lines.push(l.trim_end().to_string());
        }
    }
    let mut out = Vec::new();
    let (mut fname, mut n_name) = (String::new(), String::new());
    let mut nums: Vec<String> = Vec::new();
    for l in lines {
        let up = l.to_ascii_uppercase();
        if up.starts_with("BEGIN:VCARD") {
            fname.clear();
            n_name.clear();
            nums.clear();
        } else if (up.starts_with("FN:") || up.starts_with("FN;")) && l.contains(':') {
            fname = unescape(l.split_once(':').unwrap().1);
        } else if up.starts_with("N:") || up.starts_with("N;") {
            // family;given;additional;prefix;suffix
            let v = l.split_once(':').map_or("", |x| x.1);
            let p: Vec<&str> = v.split(';').collect();
            n_name = format!("{} {}", p.get(1).unwrap_or(&""), p.first().unwrap_or(&"")).trim().to_string();
        } else if up.starts_with("TEL") {
            if let Some((_, v)) = l.split_once(':') {
                let v = v.trim();
                if !v.is_empty() {
                    nums.push(v.to_string());
                }
            }
        } else if up.starts_with("END:VCARD") {
            let name = if fname.is_empty() { n_name.clone() } else { fname.clone() };
            if nums.is_empty() {
                continue; // a card without a number is not a phone contact
            }
            for n in nums.drain(..) {
                out.push(contacts::Contact { name: name.clone(), num: n });
            }
        }
    }
    out
}

fn unescape(s: &str) -> String {
    s.replace("\\n", " ").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\")
}

/// Append the contacts that are not there yet; (added, skipped).
pub fn import(cx: &Cx, list: &[contacts::Contact]) -> std::io::Result<(usize, usize)> {
    let have = contacts::load(cx);
    let path = cx.path("contacts.vcf");
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    let (mut added, mut skipped) = (0, 0);
    let mut seen: Vec<contacts::Contact> = have;
    for c in list {
        if seen.iter().any(|h| contacts::same(&h.num, &c.num)) {
            skipped += 1;
            continue;
        }
        let name = c.name.replace(['\n', '\r'], " ");
        write!(f, "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:{}\r\nTEL:{}\r\nEND:VCARD\r\n", name, c.num.replace(['\n', '\r'], ""))?;
        seen.push(c.clone());
        added += 1;
    }
    Ok((added, skipped))
}

pub struct VcfView {
    name: String,
    list: List,
    all: Vec<contacts::Contact>,
    done: bool,
}

impl VcfView {
    pub fn new(name: &str, text: &str) -> Self {
        let all = parse(text);
        let mut list = List::new();
        list.n = all.len();
        VcfView { name: name.into(), list, all, done: false }
    }
}

impl Screen for VcfView {
    fn title(&self) -> String {
        self.name.clone()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (if self.all.is_empty() || self.done { String::new() } else { "Import".into() }, String::new(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::SoftL) | Ev::Press(Key::Ok) if !self.all.is_empty() && !self.done => {
                match import(cx, &self.all) {
                    Ok((a, s)) => {
                        self.done = true;
                        cx.say(if s > 0 { format!("Imported {a}, {s} already there") } else { format!("Imported {a} contacts") });
                    }
                    Err(e) => cx.say(format!("Import failed: {e}")),
                }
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
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &format!("vcard {}", self.all.len()));
        if self.all.is_empty() {
            g.text(12, 22, "no contacts with a number", t.dim);
            return;
        }
        let all = &self.all;
        let done = self.done;
        self.list.draw(g, t, 4, 12, W - 10, BODY_H - 20, ROW + 4, |g, i, y, sel| {
            let c = &all[i];
            g.icon(8, y + 2, &ICON_USER, if done { t.ok } else if sel { t.accent } else { t.dim });
            g.text_fit(26, y + 4, if c.name.is_empty() { &c.num } else { &c.name }, 15, t.ink);
            g.text_right(W - 12, y + 4, &c.num.chars().take(15).collect::<String>(), t.dim);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_names_and_numbers() {
        let v = parse("BEGIN:VCARD\nVERSION:3.0\nFN:Ann Lee\nTEL;TYPE=CELL:+20 100 111\nTEL:0123\nEND:VCARD\nBEGIN:VCARD\nN:Roe;Bob;;;\nTEL:555\nEND:VCARD\nBEGIN:VCARD\nFN:No Number\nEND:VCARD\n");
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].name, "Ann Lee");
        assert_eq!(v[1].num, "0123");
        assert_eq!(v[2].name, "Bob Roe");
    }
}
