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
    pub open: fn(&mut Cx) -> Nav,
}

pub const APPS: &[App] = &[
    App { name: "Music", hint: "mp3 wav ogg player", icon: &ICON_MUSIC, open: |_| Nav::Push(Box::new(super::music::Music::new())) },
    App { name: "Audiobooks", hint: "books from /sdcard/Audiobooks", icon: &ICON_HEADPHONES, open: |_| Nav::Push(Box::new(super::audiobooks::Library::new())) },
    App { name: "FM radio", hint: "Marlin2 FM to the speaker, presets", icon: &ICON_RADIO, open: |_| Nav::Push(Box::new(super::radio::Radio::new())) },
    App { name: "Calculator", hint: "keypad arithmetic", icon: &ICON_CALC, open: |cx| crate::launcher::open(cx, &super::card::CALC) },
    App { name: "Calendar", hint: "month view and events", icon: &ICON_CALENDAR, open: |_| Nav::Push(Box::new(super::calendar::Calendar::new())) },
    App { name: "Notes", hint: "type and keep notes", icon: &ICON_NOTES, open: |_| Nav::Push(Box::new(super::notes::Notes::new())) },
    App { name: "Recorder", hint: "voice notes (mic not ready)", icon: &ICON_MIC, open: |_| Nav::Push(Box::new(super::recorder::Recorder::new())) },
    App { name: "Browser", hint: "text web pages and links", icon: &ICON_GLOBE, open: |_| Nav::Push(Box::new(super::browser::Browser::new())) },
    App { name: "Reader", hint: "txt and epub books", icon: &ICON_BOOK, open: |_| Nav::Push(Box::new(super::reader::Reader::new())) },
    App { name: "Converter", hint: "length, weight, temperature...", icon: &ICON_RULER, open: |_| Nav::Push(Box::new(super::units::Units::new())) },
    App { name: "World clock", hint: "time in other cities", icon: &ICON_WORLD, open: |_| Nav::Push(Box::new(super::worldclock::WorldClock::new())) },
    App { name: "SIM tools", hint: "PIN, PUK, USSD codes", icon: &ICON_SIMCARD, open: |_| Nav::Push(Box::new(super::simtools::SimTools::new())) },
    App { name: "Games", hint: "Trail and Fuse", icon: &ICON_GAME, open: |_| Nav::Push(Box::new(super::games::Games::new())) },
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
                Key::Right => return (APPS[self.list.sel].open)(cx),
                _ => {
                    self.list.key(k);
                }
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => (APPS[self.list.sel].open)(cx),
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
        self.list.draw(g, t, ui::GUTTER + 2, 16, W - 2 * ui::GUTTER - 4, BODY_H - 20 - 4, ROW + 12, |g, i, y, sel| {
            g.icon(12, y + 6, APPS[i].icon, if sel { t.accent } else { t.ink });
            g.text(30, y + 3, APPS[i].name, t.ink);
            g.text_fit(30, y + 14, APPS[i].hint, 30, t.dim);
        });
    }
}
