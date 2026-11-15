//! Home: a clock panel (LED block digits), a status line, and a 4x3 grid of
//! apps with a highlight that glides between cells on springs. Digits start
//! dialling; the green key opens the call log.

use super::arrow;
use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{assets::*, mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, spring_ui, BODY_H};
use weaver_motion::Spring;

const COLS: usize = 4;
const ROWS: usize = 4;
const CW: i32 = 58;
const CH: i32 = 42;
const GX: i32 = (W - COLS as i32 * CW) / 2;
const GY: i32 = 116;

pub struct Item {
    pub name: &'static str,
    pub icon: &'static [u8],
}

pub const ITEMS: [Item; 14] = [
    Item { name: "Phone", icon: &ICON_PHONE },
    Item { name: "Messages", icon: &ICON_MESSAGE },
    Item { name: "Contacts", icon: &ICON_CONTACT },
    Item { name: "Calls", icon: &ICON_HISTORY },
    Item { name: "Network", icon: &ICON_SIGNAL },
    Item { name: "Terminal", icon: &ICON_TERMINAL },
    Item { name: "Apps", icon: &ICON_APPS },
    Item { name: "Files", icon: &ICON_FOLDER },
    Item { name: "Clock", icon: &ICON_ALARM },
    Item { name: "Torch", icon: &ICON_TORCH },
    Item { name: "Settings", icon: &ICON_SETTINGS },
    Item { name: "Power", icon: &ICON_POWER },
    Item { name: "Agent", icon: &ICON_AGENT },
    Item { name: "Alerts", icon: &ICON_BELL },
];

pub fn open(i: usize) -> Box<dyn Screen> {
    match i {
        0 => Box::new(super::dial::Dial::new(String::new())),
        1 => Box::new(super::msgs::Inbox::new()),
        2 => Box::new(super::contacts::Contacts::new()),
        3 => Box::new(super::calllog::CallLog::new()),
        4 => Box::new(super::data::Data::new()),
        5 => Box::new(super::term::Term::new()),
        6 => Box::new(super::wapps::Wapps::new()),
        7 => Box::new(super::files::Files::new()),
        8 => Box::new(super::clock::Clock::new()),
        9 => Box::new(super::torch::Torch::new()),
        10 => Box::new(super::settings::main_page()),
        12 => Box::new(super::agent::Agent::new()),
        13 => Box::new(super::notifs::Alerts::new()),
        _ => Box::new(super::power::Power::new()),
    }
}

pub struct Home {
    sel: usize,
    hx: Spring,
    hy: Spring,
    started: bool,
}

impl Home {
    pub fn new() -> Self {
        Home { sel: 0, hx: Spring::resting(0.0, spring_ui()), hy: Spring::resting(0.0, spring_ui()), started: false }
    }
    fn cell(i: usize) -> (i32, i32) {
        (GX + (i % COLS) as i32 * CW, GY + (i / COLS) as i32 * CH)
    }
}

impl Screen for Home {
    fn title(&self) -> String {
        "WeaverOS".into()
    }
    fn kind(&self) -> Kind {
        Kind::Home
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Lock".into(), "Open".into(), "Apps".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            // the last row may be short: left/right wrap within the items
            // there, up/down skip cells with no item
            let n = ITEMS.len();
            let (c, r) = (self.sel % COLS, self.sel / COLS);
            let in_row = (n - r * COLS).min(COLS);
            self.sel = match k {
                Key::Left => r * COLS + (c + in_row - 1) % in_row,
                Key::Right => r * COLS + (c + 1) % in_row,
                Key::Up => (1..=ROWS).map(|d| ((r + ROWS * d - d) % ROWS) * COLS + c).find(|&i| i < n).unwrap_or(self.sel),
                _ => (1..=ROWS).map(|d| ((r + d) % ROWS) * COLS + c).find(|&i| i < n).unwrap_or(self.sel),
            };
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => Nav::Push(open(self.sel)),
            Ev::Press(Key::Call) => Nav::Push(open(3)),
            Ev::Press(Key::SoftL) => {
                cx.locked = true;
                Nav::Stay
            }
            Ev::Press(Key::SoftR) => Nav::Push(Box::new(super::allapps::AllApps::new())),
            Ev::Press(Key::Digit(d)) => Nav::Push(Box::new(super::dial::Dial::new(((b'0' + d) as char).to_string()))),
            Ev::Press(Key::Star) => Nav::Push(Box::new(super::dial::Dial::new("*".into()))),
            Ev::Press(Key::Hash) => Nav::Push(Box::new(super::dial::Dial::new("#".into()))),
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        let a = self.hx.advance(dt);
        let b = self.hy.advance(dt);
        a | b
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        // clock panel: the mascot on the left, the clock beside it
        ui::panel(g, t, 2, 6, W - 4, 74, &crate::clock_str("%a %d %b").to_lowercase());
        cx.mascot.draw(g, t, 6, 10, 68, true, ui::calm());
        let (h, m, s) = crate::local_hm();
        let h = if cx.prefs.clock24 { h } else { (h + 11) % 12 + 1 };
        let txt = format!("{h:02}:{m:02}");
        let cell = 5;
        let tw = 4 * (3 * cell + 3) + cell + 2;
        let cx0 = W - 14 - tw;
        g.block_digits(cx0, 18, &txt, cell, t.accent, mix(t.accent, t.ground, 150), t.faint, s % 2 == 0);
        // seconds ticker under the digits
        for i in 0..60 {
            let x = cx0 + 1 + i * tw / 60;
            g.fill(x, 48, 1, if i % 15 == 0 { 3 } else { 2 }, if (i as u8) <= s { t.accent_soft } else { t.faint });
        }
        let date = cx.date();
        g.text_center(cx0 + tw / 2, 58, &date, t.dim);

        // status line
        let y = 88;
        let net = if !cx.st.up {
            "modem off".to_string()
        } else if cx.st.registered() {
            let o = if cx.st.oper.is_empty() { "network".to_string() } else { cx.st.oper.clone() };
            format!("{o} {}", cx.st.radio())
        } else {
            crate::modem::reg_name(cx.st.creg).to_string()
        };
        ui::state(g, t, 6, y, Some(cx.st.registered()), &net);
        let data = match cx.st.cgatt {
            Some(true) => ("data on", Some(true)),
            Some(false) => ("data off", None),
            None => ("", None),
        };
        if !data.0.is_empty() {
            g.text_right(W - 8, y, data.0, if data.1.is_some() { t.ok } else { t.dim });
        }
        ui::divider(g, t, 2, W - 4, 104, "");

        // the grid
        if !self.started {
            self.started = true;
            let (x, y) = Home::cell(self.sel);
            self.hx.snap(x as f64);
            self.hy.snap(y as f64);
        }
        let (tx, ty) = Home::cell(self.sel);
        self.hx.set_target(tx as f64);
        self.hy.set_target(ty as f64);
        if ui::calm() {
            self.hx.snap(tx as f64);
            self.hy.snap(ty as f64);
        }
        let (hx, hy) = (self.hx.value().round() as i32, self.hy.value().round() as i32);
        g.rfill(hx + 2, hy + 2, CW - 4, CH - 4, t.sel);
        g.rbox(hx + 2, hy + 2, CW - 4, CH - 4, t.accent);
        for (i, it) in ITEMS.iter().enumerate() {
            let (x, y) = Home::cell(i);
            let sel = i == self.sel;
            g.icon(x + (CW - 14) / 2, y + 7, it.icon, if sel { t.accent } else { t.ink });
            let n = it.name;
            g.text_center(x + CW / 2, y + 25, n, if sel { t.ink } else { t.dim });
            // unread badge on Alerts
            if i == 13 && cx.notifs.unread() > 0 {
                let s = cx.notifs.unread().min(99).to_string();
                let bw = 6 * s.len() as i32 + 6;
                let bx = x + CW / 2 + 4;
                g.rfill(bx, y + 3, bw, 11, t.danger);
                g.text(bx + 3, y + 4, &s, 0xffffff);
            }
        }
        // hint row
        let hy = GY + ROWS as i32 * CH + 4;
        if hy + 10 < BODY_H {
            g.text_center(W / 2, hy, "0-9 dial  right soft key: all apps", t.faint);
        }
    }
}
