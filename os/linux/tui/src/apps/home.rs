//! Home (Soft): the mascot with a speech bubble, a big clock, the network
//! as a chip and a dock of four pastel tiles whose focus ring glides on a
//! spring. Up, down or the right soft key open the menu grid; digits start
//! dialling; the green key opens the call log.

use super::arrow;
use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, spring_ui, BODY_H};
use weaver_motion::Spring;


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
    started: bool,
}

/// The dock: four big tiles (the rest are in the menu).
const DOCK: [(&str, usize, usize); 4] = [("Phone", 0, 0), ("Messages", 1, 1), ("Agent", 12, 2), ("Menu", 99, 4)];
const TILE: i32 = 46;
const DOCK_Y: i32 = 172;

impl Home {
    pub fn new() -> Self {
        Home { sel: 0, hx: Spring::resting(0.0, spring_ui()), started: false }
    }
    fn tile_x(i: usize) -> i32 {
        let gap = (W - 4 * TILE) / 5;
        gap + i as i32 * (TILE + gap)
    }
    fn open_dock(&self) -> Nav {
        match DOCK[self.sel].1 {
            99 => Nav::Push(Box::new(super::menu::Menu::new())),
            i => Nav::Push(open(i)),
        }
    }
}

/// What the mascot says on the home screen.
fn greeting(cx: &Cx) -> (String, String) {
    let (h, _, _) = crate::local_hm();
    let hello = match h {
        5..=11 => "Good morning!",
        12..=16 => "Good afternoon!",
        17..=21 => "Good evening!",
        _ => "Up late?",
    };
    let sms = cx.notifs.list.iter().filter(|n| !n.read && n.kind == crate::notif::NKind::Sms).count();
    let missed = cx.notifs.list.iter().filter(|n| !n.read && n.kind == crate::notif::NKind::Missed).count();
    let line = if !cx.calls.is_empty() {
        "on a call".to_string()
    } else if missed > 0 {
        format!("{missed} missed call{}", if missed > 1 { "s" } else { "" })
    } else if sms > 0 {
        format!("{sms} new message{}", if sms > 1 { "s" } else { "" })
    } else if cx.batt.1 {
        format!("charging, {}%", cx.batt.0.unwrap_or(0))
    } else if matches!(cx.batt.0, Some(p) if p <= 15) {
        "battery low".to_string()
    } else if !cx.st.registered() {
        "no network yet".to_string()
    } else {
        "all quiet".to_string()
    };
    (hello.to_string(), line)
}

impl Screen for Home {
    fn title(&self) -> String {
        "WeaverOS".into()
    }
    fn kind(&self) -> Kind {
        Kind::Home
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Lock".into(), "Open".into(), "Menu".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            match k {
                Key::Left => self.sel = (self.sel + 3) % 4,
                Key::Right => self.sel = (self.sel + 1) % 4,
                Key::Up | Key::Down => return Nav::Push(Box::new(super::menu::Menu::new())),
                _ => {}
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => self.open_dock(),
            Ev::Press(Key::Call) => Nav::Push(open(3)),
            Ev::Press(Key::SoftL) => {
                cx.locked = true;
                Nav::Stay
            }
            Ev::Press(Key::SoftR) => Nav::Push(Box::new(super::menu::Menu::new())),
            Ev::Press(Key::Digit(d)) => Nav::Push(Box::new(super::dial::Dial::new(((b'0' + d) as char).to_string()))),
            Ev::Press(Key::Star) => Nav::Push(Box::new(super::dial::Dial::new("*".into()))),
            Ev::Press(Key::Hash) => Nav::Push(Box::new(super::dial::Dial::new("#".into()))),
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.hx.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        use crate::gfx::assets::{M11, R11, R13, SB13, SB44};
        // the mascot and what it says
        cx.mascot.draw(g, t, 2, 0, 84, true, ui::calm());
        let (hello, line) = greeting(cx);
        let bw = (crate::gfx::tw(&SB13, &hello).max(crate::gfx::tw(&R11, &line)) + 24).min(W - 98);
        ui::bubble(g, t, 92, 20, bw, 40, 42);
        g.tx_fit(&SB13, 104, 37, &hello, bw - 20, t.ink);
        g.tx_fit(&R11, 104, 52, &line, bw - 20, t.dim);

        // the clock, the date, the network as a chip
        let (h, m, _) = crate::local_hm();
        let h = if cx.prefs.clock24 { h } else { (h + 11) % 12 + 1 };
        g.tx(&SB44, 12, 128, &format!("{h:02}:{m:02}"), t.ink);
        g.tx(&R13, 14, 149, &crate::clock_str("%A, %d %B"), t.dim);
        let net = if !cx.st.up {
            "modem off".to_string()
        } else if cx.st.registered() {
            let o = if cx.st.oper.is_empty() { "network".to_string() } else { cx.st.oper.clone() };
            format!("{o} {}", cx.st.radio())
        } else {
            crate::modem::reg_name(cx.st.creg).to_string()
        };
        // one chip under the bubble: the network, and "data" when attached
        let data = cx.st.cgatt == Some(true);
        let dw = if data { crate::gfx::tw(&M11, "data") + 10 } else { 0 };
        let nw = (crate::gfx::tw(&M11, &net) + 22 + dw).min(W - 100);
        let nx = W - 8 - nw;
        g.rr(nx, 66, nw, 18, 9, t.card, 255);
        g.disc(nx + 10, 75, 3, if cx.st.registered() { t.ok } else { t.danger });
        g.tx_fit(&M11, nx + 17, 79, &net, nw - 22 - dw, t.ink);
        if data {
            g.tx(&M11, nx + nw - dw - 2, 79, "data", t.ok);
        }

        // the dock
        if !self.started {
            self.started = true;
            self.hx.snap(Home::tile_x(self.sel) as f64);
        }
        let tx = Home::tile_x(self.sel) as f64;
        self.hx.set_target(tx);
        if ui::calm() {
            self.hx.snap(tx);
        }
        let hx = self.hx.value().round() as i32;
        g.rr_ring(hx - 4, DOCK_Y - 4, TILE + 8, TILE + 8, TILE / 3 + 4, 2.0, t.accent);
        for (i, (name, item, hue)) in DOCK.iter().enumerate() {
            let x = Home::tile_x(i);
            let icon: &[u8] = if *item == 99 { &ICON_APPS } else { ITEMS[*item].icon };
            ui::tile(g, t, x, DOCK_Y, TILE, *hue, icon, false);
            g.tx_center(&M11, x + TILE / 2, DOCK_Y + TILE + 17, name, if i == self.sel { t.ink } else { t.dim });
            // unread messages on the Messages tile
            let n = match *item {
                1 => cx.notifs.list.iter().filter(|n| !n.read && n.kind == crate::notif::NKind::Sms).count(),
                99 => cx.notifs.unread(),
                _ => 0,
            };
            if n > 0 {
                let s = n.min(99).to_string();
                let bw = crate::gfx::tw(&M11, &s) + 10;
                g.rr(x + TILE - bw / 2 - 2, DOCK_Y - 5, bw.max(16), 16, 8, t.accent, 255);
                g.tx_center(&M11, x + TILE - 2 + (bw.max(16) - bw) / 2, DOCK_Y + 7, &s, t.on_accent);
            }
        }
        // a quiet line of what is set
        let mut bits = Vec::new();
        if cx.clock.alarm_on {
            bits.push(format!("alarm {:02}:{:02}", cx.clock.alarm.0, cx.clock.alarm.1));
        }
        if cx.notifs.unread() > 0 {
            bits.push(format!("{} alerts", cx.notifs.unread()));
        }
        if bits.is_empty() {
            bits.push("0-9 dial \u{b7} up: all apps".into());
        }
        g.tx_center(&R11, W / 2, BODY_H - 10, &bits.join("  \u{b7}  "), t.dim);
    }
}
