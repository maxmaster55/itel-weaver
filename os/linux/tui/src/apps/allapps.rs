//! All apps: the list of everything beyond the twelve home tiles.
use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H, ROW};

pub struct App {
    pub name: &'static str,
    pub hint: &'static str,
    pub icon: &'static [u8],
    pub open: fn(&Cx) -> Box<dyn Screen>,
}

pub const APPS: &[App] = &[
    App { name: "Music", hint: "mp3 wav ogg player", icon: &ICON_MUSIC, open: |_| Box::new(super::music::Music::new()) },
];

pub struct AllApps {
    list: List,
}

impl AllApps {
    pub fn new() -> Self {
        let mut list = List::new();
        list.n = APPS.len();
        AllApps { list }
    }
}

impl Screen for AllApps {
    fn title(&self) -> String {
        "All apps".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Open".into(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            match k {
                Key::Left => return Nav::Pop,
                Key::Right => return Nav::Push((APPS[self.list.sel].open)(cx)),
                _ => {
                    self.list.key(k);
                }
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => Nav::Push((APPS[self.list.sel].open)(cx)),
            Ev::Press(Key::SoftR) => Nav::Pop,
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &format!("{} apps", APPS.len()));
        self.list.draw(g, t, 4, 12, W - 10, BODY_H - 20, ROW + 12, |g, i, y, sel| {
            g.icon(8, y + 6, APPS[i].icon, if sel { t.accent } else { t.ink });
            g.text(30, y + 3, APPS[i].name, t.ink);
            g.text_fit(30, y + 14, APPS[i].hint, 30, t.dim);
        });
    }
}
