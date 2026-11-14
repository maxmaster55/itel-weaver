//! Apps: the wapps (WeaverOS apps written in Rust: built in, or .wapp files
//! in /sdcard/apps), run by the weaveros binary which gets the screen and
//! keypad until the app closes.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H, ROW};

struct Wapp {
    id: String,
    name: String,
    builtin: bool,
}

pub struct Wapps {
    list: List,
    apps: Vec<Wapp>,
    scanned: bool,
}

pub fn bin() -> String {
    std::env::var("WEAVEROS").unwrap_or_else(|_| "/bin/weaveros".into())
}

impl Wapps {
    pub fn new() -> Self {
        Wapps { list: List::new(), apps: Vec::new(), scanned: false }
    }
    fn scan(&mut self, cx: &Cx) {
        self.scanned = true;
        self.apps.clear();
        let out = if cx.host {
            "tip\tTips\tbuiltin\nsnake\tSnake\tbuiltin\nnotes\tNotes\tbuiltin\nstopwatch\tStopwatch\tbuiltin\ndice\tDice\tbuiltin\nunits\tUnits\tbuiltin\n".to_string()
        } else {
            std::process::Command::new(bin()).args(["--list-apps", "--tty", "none"]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
        };
        for l in out.lines() {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() >= 3 {
                self.apps.push(Wapp { id: f[0].into(), name: f[1].into(), builtin: f[2].starts_with("builtin") });
            }
        }
        self.list.n = self.apps.len();
        self.list.set(self.list.sel);
    }
}

impl Screen for Wapps {
    fn title(&self) -> String {
        "Apps".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Reload".into(), if self.apps.is_empty() { String::new() } else { "Open".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        if !self.scanned {
            self.scan(cx);
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::SoftL) => {
                self.scan(cx);
                cx.say(format!("{} apps", self.apps.len()));
                Nav::Stay
            }
            Ev::Press(Key::Ok) => {
                if let Some(a) = self.apps.get(self.list.sel) {
                    let d = |f: &str| cx.path(f).to_string_lossy().into_owned();
                    cx.ext = Some(vec![bin(), "--app".into(), a.id.clone(), "--root".into(), "/sdcard".into(), "--prefs".into(), d("prefs-gui.txt"), "--contacts".into(), d("contacts.vcf")]);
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
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &format!("weave apps {}", self.apps.len()));
        if self.apps.is_empty() {
            g.text(12, 22, "no apps found", t.dim);
            g.text(12, 36, "put .wapp files in /sdcard/apps", t.dim);
            return;
        }
        let apps = &self.apps;
        self.list.draw(g, t, 4, 12, W - 10, BODY_H - 20, ROW + 6, |g, i, y, sel| {
            let a = &apps[i];
            g.icon(8, y + 3, &ICON_GRID, if sel { t.accent } else { t.dim });
            g.text_fit(28, y + 5, &a.name, 22, t.ink);
            g.text_right(W - 12, y + 5, if a.builtin { "built in" } else { "card" }, t.faint);
        });
    }
}
