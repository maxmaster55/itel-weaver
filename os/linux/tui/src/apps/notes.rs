//! Notes: <data>/notes/<time>.txt, the first line is the title. Typed with
//! multi-tap (# cycles abc / ABC / 123, 0 is space, OK is a new line).

use super::{arrow, kit, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::t9::Mode;
use crate::ui::{self, List, BODY_H, ROW};
use std::path::PathBuf;

fn dir(cx: &Cx) -> PathBuf {
    cx.path("notes")
}

pub struct Notes {
    list: List,
    files: Vec<(PathBuf, String)>,
    confirm: bool,
}

impl Notes {
    pub fn new() -> Self {
        Notes { list: List::new(), files: Vec::new(), confirm: false }
    }
    fn reload(&mut self, cx: &Cx) {
        self.files.clear();
        if let Ok(rd) = std::fs::read_dir(dir(cx)) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "txt") {
                    let s = std::fs::read_to_string(&p).unwrap_or_default();
                    let title = s.lines().next().unwrap_or("").to_string();
                    self.files.push((p, title));
                }
            }
        }
        self.files.sort_by(|a, b| b.0.cmp(&a.0));
        self.list.n = self.files.len();
        self.list.set(self.list.sel);
    }
}

impl Screen for Notes {
    fn title(&self) -> String {
        "Notes".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("New".into(), if self.files.is_empty() { String::new() } else if self.confirm { "Sure?".into() } else { "Open".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.reload(cx);
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.confirm = false;
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftL) => return Nav::Push(Box::new(Edit::new(None, String::new()))),
            Ev::Press(Key::Ok) => {
                if let Some((p, _)) = self.files.get(self.list.sel) {
                    let s = std::fs::read_to_string(p).unwrap_or_default();
                    return Nav::Push(Box::new(Edit::new(Some(p.clone()), s)));
                }
            }
            Ev::Long(Key::Ok) | Ev::Press(Key::Digit(0)) => {
                if let Some((p, _)) = self.files.get(self.list.sel) {
                    if self.confirm {
                        let _ = std::fs::remove_file(p);
                        self.confirm = false;
                        self.reload(cx);
                        cx.say("Note deleted");
                    } else {
                        self.confirm = true;
                        cx.say("Press 0 again to delete");
                    }
                }
            }
            Ev::Press(Key::SoftR) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &format!("{} notes", self.files.len()));
        if self.files.is_empty() {
            g.text(ui::CX0, 22, "no notes yet: press New", t.dim);
            return;
        }
        let files = &self.files;
        self.list.draw(g, t, ui::GUTTER + 2, 16, W - 2 * ui::GUTTER - 4, BODY_H - 34 - 4, ROW + 8, |g, i, y, _| {
            let title = if files[i].1.is_empty() { "(empty)" } else { files[i].1.as_str() };
            g.text_fit(14, y + 5, title, 35, t.ink);
        });
        g.text_center(W / 2, BODY_H - 18, "0 deletes (twice)", t.dim);
    }
}

// ---------------------------------------------------------------- editor

struct Edit {
    path: Option<PathBuf>,
    f: Field,
    asking: bool,
    dirty: bool,
}

impl Edit {
    fn new(path: Option<PathBuf>, text: String) -> Self {
        let mut f = Field::new(Mode::Upper, 4000);
        f.s = text.trim_end().to_string();
        Edit { path, f, asking: false, dirty: false }
    }
    fn save(&mut self, cx: &Cx) {
        let s = self.f.s.trim().to_string();
        match &self.path {
            _ if s.is_empty() => {
                if let Some(p) = &self.path {
                    let _ = std::fs::remove_file(p);
                }
            }
            Some(p) => {
                let _ = std::fs::write(p, &s);
            }
            None => {
                let _ = std::fs::create_dir_all(dir(cx));
                let _ = std::fs::write(dir(cx).join(format!("{:013}.txt", kit::now_nanos() / 1_000_000)), &s);
            }
        }
    }
}

impl Screen for Edit {
    fn title(&self) -> String {
        "Note".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if self.asking {
            return ("Save".into(), "Discard".into(), "Keep editing".into());
        }
        ("Save".into(), self.f.tap.label().into(), if self.f.s.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if self.asking {
            match e {
                Ev::Press(Key::SoftL) => {
                    self.save(cx);
                    return Nav::Pop;
                }
                Ev::Press(Key::Ok) => return Nav::Pop,
                Ev::Press(Key::SoftR) => self.asking = false,
                _ => {}
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftL) => {
                self.save(cx);
                cx.say("Saved");
                return Nav::Pop;
            }
            Ev::Press(Key::SoftR) if self.f.s.is_empty() => {
                if self.dirty {
                    self.asking = true;
                    return Nav::Stay;
                }
                return Nav::Pop;
            }
            Ev::Press(Key::Ok) => {
                self.f.tap.settle();
                if self.f.s.chars().count() < 4000 {
                    self.f.s.push('\n');
                }
                self.dirty = true;
            }
            Ev::Press(Key::Up | Key::Down | Key::Left | Key::Right) => {}
            _ => {
                if self.f.key(e) {
                    self.dirty = true;
                }
            }
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, if self.path.is_some() { "edit" } else { "new note" });
        let mut shown = self.f.s.clone();
        shown.push('\u{2588}'); // the cursor
        let lines = kit::wrap(&shown, 37);
        let rows = ((BODY_H - 44) / 12) as usize;
        let from = lines.len().saturating_sub(rows);
        for (i, l) in lines[from..].iter().enumerate() {
            let l = l.replace('\u{2588}', if super::blink() { "\u{2588}" } else { " " });
            g.text(ui::CX0, 24 + i as i32 * 12, &l, t.ink);
        }
        if let Some((set, idx)) = self.f.tap.pending() {
            let mut x = 10;
            let y = BODY_H - 18;
            for (i, c) in set.iter().enumerate() {
                if i == idx {
                    g.fill(x, y - 1, 6, 11, t.accent);
                    g.text(x, y, &c.to_string(), t.on_accent);
                } else {
                    g.text(x, y, &c.to_string(), t.dim);
                }
                x += 7;
            }
        } else {
            g.text(ui::CX0, BODY_H - 18, "OK = new line, # mode", t.dim);
        }
        g.text_right(ui::CX1, BODY_H - 18, &format!("{}", self.f.s.chars().count()), t.dim);
        if self.asking {
            g.fill(20, 120, W - 40, 50, t.sel);
            g.rbox(20, 120, W - 40, 50, t.warn);
            g.text_center(W / 2, 130, "Save this note?", t.ink);
            g.text_center(W / 2, 146, "Save / Discard / Keep", t.dim);
        }
    }
}
