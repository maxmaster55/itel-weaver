//! Home (Rune): a big clock with the mascot beside it, the date, a grouped
//! card of what is going on (network, messages or missed calls, the alarm)
//! and a dock of four tiles whose focus ring glides on a spring. Up, down or
//! the right soft key open the menu grid; digits start dialling; the green
//! key opens the call log.

use super::arrow;
use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::motion::{tok, Anim};
use crate::ui::{self, BODY_H};

pub struct Item {
    pub name: &'static str,
    pub icon: &'static [u8],
}

pub const ITEMS: [Item; 15] = [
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
    Item { name: "Claude", icon: &ICON_SPARKLES },
];

/// Open item `i` of `ITEMS`: a core screen, or a card app (launcher).
pub fn open(i: usize, cx: &mut Cx) -> Nav {
    use super::card;
    use crate::launcher::open as card_app;
    let s: Box<dyn Screen> = match i {
        0 => Box::new(super::dial::Dial::new(String::new())),
        1 => Box::new(super::msgs::Inbox::new()),
        2 => Box::new(super::contacts::Contacts::new()),
        3 => Box::new(super::calllog::CallLog::new()),
        4 => return card_app(cx, &card::NETWORK),
        5 => return card_app(cx, &card::TERMINAL),
        6 => return card_app(cx, &card::WAPPS),
        7 => return card_app(cx, &card::FILES),
        8 => return card_app(cx, &card::CLOCK),
        9 => return card_app(cx, &card::TORCH),
        10 => return card_app(cx, &card::SETTINGS),
        12 => return card_app(cx, &card::AGENT),
        13 => Box::new(super::notifs::screen()),
        14 => return card_app(cx, &card::CLAUDE),
        _ => Box::new(super::power::screen()),
    };
    Nav::Push(s)
}

pub struct Home {
    sel: usize,
    hx: Anim,
    started: bool,
}

/// The dock: four big tiles (the rest are in the menu): Phone, Messages,
/// Claude and Apps, the grid of everything (the owner's choice, design 3.4).
const DOCK: [(&str, usize); 4] = [("Phone", 0), ("Messages", 1), ("Claude", 14), ("Apps", 99)];
const TILE: i32 = 44;
const DOCK_Y: i32 = BODY_H - TILE - 24;

impl Home {
    pub fn new() -> Self {
        Home { sel: 0, hx: Anim::px(0.0, tok::SNAP), started: false }
    }
    fn tile_x(i: usize) -> i32 {
        let gap = (W - 4 * TILE) / 5;
        gap + i as i32 * (TILE + gap)
    }
    fn open_dock(&self, cx: &mut Cx) -> Nav {
        match DOCK[self.sel].1 {
            99 => Nav::Push(Box::new(super::menu::Menu::new())),
            i => open(i, cx),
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
        ("Lock".into(), "Open".into(), "Apps".into())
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
            Ev::Press(Key::Ok) => self.open_dock(cx),
            Ev::Press(Key::Call) => open(3, cx),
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
        use crate::gfx::assets::{M11, M13, M52, R11, R13};
        // the clock, the date, and the mascot beside them
        let (h, m, _) = crate::local_hm();
        let h = if cx.prefs.clock24 { h } else { (h + 11) % 12 + 1 };
        g.tx(&M52, ui::CX0 - 2, 50, &format!("{h:02}:{m:02}"), t.ink);
        g.tx(&R13, ui::CX0, 72, &crate::clock_str("%A, %d %B"), t.dim);
        cx.mascot.draw(g, t, W - ui::GUTTER - 62, 2, 60, true, ui::calm());

        // what is going on, one row each: a dot, what, a value
        let net = if !cx.st.up {
            "Modem off".to_string()
        } else if cx.st.registered() {
            let o = if cx.st.oper.is_empty() { "Network".to_string() } else { cx.st.oper.clone() };
            format!("{o} \u{b7} {}", cx.st.radio())
        } else {
            crate::modem::reg_name(cx.st.creg).to_string()
        };
        let data = if cx.st.cgatt == Some(true) { "data" } else { "" };
        let mut rows: Vec<(u32, String, String)> = vec![(if cx.st.registered() { t.ok } else { t.danger }, net, data.into())];
        let (hello, line) = greeting(cx);
        let news = cx.notifs.list.iter().any(|n| !n.read && matches!(n.kind, crate::notif::NKind::Sms | crate::notif::NKind::Missed));
        if news || !cx.calls.is_empty() {
            let who = cx.notifs.list.iter().rev().find(|n| !n.read).map_or(String::new(), |n| n.title.clone());
            rows.push((t.accent, capital(&line), who));
        }
        if cx.clock.alarm_on {
            rows.push((t.dim, "Alarm".into(), format!("{:02}:{:02}", cx.clock.alarm.0, cx.clock.alarm.1)));
        }
        // apps still at work off screen (music playing, a reply coming):
        // what they say, and which app (room for four rows above the dock)
        for (app, label, _) in cx.apps.background().into_iter().take(3) {
            if rows.len() < 4 {
                rows.push((t.accent, label, app.name.into()));
            }
        }
        if rows.len() == 1 {
            rows.push((t.dim, hello, capital(&line)));
        }
        const RH: i32 = 28;
        let (x0, w) = (ui::GUTTER, W - 2 * ui::GUTTER);
        let y0 = 86;
        ui::surface(g, t, x0, y0, w, rows.len() as i32 * RH, ui::R_CARD);
        for (i, (dot, what, val)) in rows.iter().enumerate() {
            let y = y0 + i as i32 * RH;
            if i > 0 {
                g.hline(x0 + ui::PAD, y, w - 2 * ui::PAD, t.sep);
            }
            g.disc(ui::CX0 + 3, y + RH / 2, 3, *dot);
            let vw = if val.is_empty() { 0 } else { crate::gfx::tw(&R11, val).min(80) + 8 };
            g.tx_fit(&M13, ui::CX0 + 12, y + 18, what, ui::CX1 - ui::CX0 - 12 - vw, t.ink);
            if !val.is_empty() {
                g.tx_fit(&R11, ui::CX1 - vw + 8, y + 18, val, vw - 8, if *val == "data" { t.ok } else { t.dim });
            }
        }

        // the dock
        let tx = Home::tile_x(self.sel) as f64;
        if !self.started {
            self.started = true;
            self.hx.snap(tx);
        }
        self.hx.set_target(tx);
        ui::tile_ring(g, t, self.hx.value().round() as i32, DOCK_Y, TILE);
        for (i, (name, item)) in DOCK.iter().enumerate() {
            let x = Home::tile_x(i);
            let icon: &[u8] = if *item == 99 { &ICON_APPS } else { ITEMS[*item].icon };
            ui::tile(g, t, x, DOCK_Y, TILE, icon, i == self.sel);
            g.tx_center(&M11, x + TILE / 2, DOCK_Y + TILE + 16, name, if i == self.sel { t.ink } else { t.dim });
            // unread messages on the Messages tile, every alert on Apps
            let n = match *item {
                1 => cx.notifs.list.iter().filter(|n| !n.read && n.kind == crate::notif::NKind::Sms).count(),
                99 => cx.notifs.unread(),
                _ => 0,
            };
            if n > 0 {
                ui::badge(g, t, x + TILE - 2, DOCK_Y + 2, n);
            }
        }
    }
}

/// "all quiet" -> "All quiet"
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}
