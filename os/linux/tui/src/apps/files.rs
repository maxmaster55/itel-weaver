//! Files: browse from /sdcard, open text files, delete (OK twice).

use super::{arrow, msgs::wrap};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H, ROW};
use std::path::PathBuf;

struct Ent {
    name: String,
    dir: bool,
    size: u64,
}

pub struct Files {
    cwd: PathBuf,
    ents: Vec<Ent>,
    list: List,
    confirm: bool,
    err: Option<String>,
}

fn human(n: u64) -> String {
    match n {
        0..=1023 => format!("{n} B"),
        1024..=1048575 => format!("{:.1} K", n as f64 / 1024.0),
        _ => format!("{:.1} M", n as f64 / 1048576.0),
    }
}

impl Files {
    pub fn new() -> Self {
        Files { cwd: "/sdcard".into(), ents: Vec::new(), list: List::new(), confirm: false, err: None }
    }
    fn load(&mut self, host: bool) {
        if host && !self.cwd.exists() {
            self.cwd = std::env::var("HOME").unwrap_or("/".into()).into();
        }
        self.ents.clear();
        self.err = None;
        match std::fs::read_dir(&self.cwd) {
            Ok(rd) => {
                for e in rd.flatten() {
                    let m = e.metadata().ok();
                    self.ents.push(Ent { name: e.file_name().to_string_lossy().into(), dir: m.as_ref().is_some_and(|m| m.is_dir()), size: m.map_or(0, |m| m.len()) });
                }
            }
            Err(e) => self.err = Some(e.to_string()),
        }
        self.ents.sort_by(|a, b| b.dir.cmp(&a.dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        self.list = List::new();
        self.list.n = self.ents.len();
    }
}

impl Screen for Files {
    fn title(&self) -> String {
        "Files".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (if self.confirm { "Sure?".into() } else { "Delete".into() }, "Open".into(), "Up".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        if self.ents.is_empty() {
            self.load(cx.host);
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.confirm = false;
            if k == Key::Left {
                return self.key(Ev::Press(Key::SoftR), cx);
            }
            if k == Key::Right {
                return self.key(Ev::Press(Key::Ok), cx);
            }
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftR) => {
                if self.cwd == PathBuf::from("/") || self.cwd == PathBuf::from("/sdcard") {
                    return Nav::Pop;
                }
                let from = self.cwd.file_name().map(|s| s.to_string_lossy().to_string());
                self.cwd.pop();
                self.load(cx.host);
                if let Some(i) = from.and_then(|f| self.ents.iter().position(|e| e.name == f)) {
                    self.list.set(i);
                }
                Nav::Stay
            }
            Ev::Press(Key::Ok) => {
                let Some(en) = self.ents.get(self.list.sel) else { return Nav::Stay };
                let p = self.cwd.join(&en.name);
                if en.dir {
                    self.cwd = p;
                    self.load(cx.host);
                    Nav::Stay
                } else {
                    Nav::Push(Box::new(Viewer::open(p)))
                }
            }
            Ev::Press(Key::SoftL) => {
                let Some(en) = self.ents.get(self.list.sel) else { return Nav::Stay };
                if !self.confirm {
                    self.confirm = true;
                    return Nav::Stay;
                }
                self.confirm = false;
                let p = self.cwd.join(&en.name);
                let r = if en.dir { std::fs::remove_dir(&p) } else { std::fs::remove_file(&p) };
                match r {
                    Ok(_) => cx.say(format!("Deleted {}", en.name)),
                    Err(e) => cx.say(format!("Cannot delete: {e}")),
                }
                let sel = self.list.sel;
                self.load(cx.host);
                self.list.set(sel);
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
        let path = self.cwd.to_string_lossy().to_string();
        let shown: String = if path.chars().count() > 34 { format!("~{}", path.chars().rev().take(33).collect::<String>().chars().rev().collect::<String>()) } else { path };
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &shown);
        if let Some(e) = &self.err {
            g.text_fit(12, 22, e, 35, t.danger);
            return;
        }
        if self.ents.is_empty() {
            g.text(12, 22, "empty folder", t.dim);
            return;
        }
        let (ents, confirm) = (&self.ents, self.confirm);
        self.list.draw(g, t, 4, 12, W - 10, BODY_H - 20, ROW + 2, |g, i, y, sel| {
            let e = &ents[i];
            g.icon(7, y + 1, if e.dir { &ICON_FOLDER } else { &ICON_FILE }, if e.dir { t.accent } else { t.dim });
            g.text_fit(26, y + 3, &e.name, 24, if sel && confirm { t.danger } else { t.ink });
            if !e.dir {
                g.text_right(W - 12, y + 3, &human(e.size), t.dim);
            }
        });
    }
}

// ---------------------------------------------------------------- viewer

pub struct Viewer {
    name: String,
    lines: Vec<String>,
    top: usize,
}

impl Viewer {
    pub fn open(p: PathBuf) -> Self {
        let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let lines = match std::fs::read(&p) {
            Ok(b) => {
                let b = &b[..b.len().min(64 * 1024)];
                if b.iter().take(512).filter(|&&c| c == 0).count() > 0 {
                    vec!["(binary file)".into(), format!("{} bytes", b.len())]
                } else {
                    wrap(&String::from_utf8_lossy(b).replace('\t', "    "), 39)
                }
            }
            Err(e) => vec![e.to_string()],
        };
        Viewer { name, lines, top: 0 }
    }
}

impl Screen for Viewer {
    fn title(&self) -> String {
        self.name.clone()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Top".into(), format!("{}/{}", (self.top + 1).min(self.lines.len()), self.lines.len()), "Back".into())
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        let page = (BODY_H / 10 - 2) as usize;
        let max = self.lines.len().saturating_sub(page);
        match arrow(e) {
            Some(Key::Up) => self.top = self.top.saturating_sub(1),
            Some(Key::Down) => self.top = (self.top + 1).min(max),
            Some(Key::Left) => self.top = self.top.saturating_sub(page),
            Some(Key::Right) => self.top = (self.top + page).min(max),
            _ => match e {
                Ev::Press(Key::SoftR) => return Nav::Pop,
                Ev::Press(Key::SoftL) => self.top = 0,
                _ => {}
            },
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let rows = (BODY_H / 10 - 1) as usize;
        for (i, l) in self.lines.iter().skip(self.top).take(rows).enumerate() {
            g.text(3, 4 + 10 * i as i32, l, t.ink);
        }
    }
}
