//! Home (a Rune view): a big clock with the mascot beside it, the date, a
//! grouped card of what is going on (network, messages or missed calls,
//! the alarm, apps at work off screen) and the dock: the first three pinned
//! apps and Apps (design 3.4; the pins are the drawer's, `drawer::Conf`).
//! The dock's focus ring glides on a spring. Up, down or the right soft key
//! open the app drawer; digits start dialling; the green key opens the call
//! log.

use super::drawer;
use super::registry::{self, Entry};
use crate::app::{Cx, Kind, Nav};
use crate::gfx::assets::*;
use crate::input::{Ev, Key};
use crate::rune::kit::{self, type_, AppIcon, Comp, MASCOT};
use crate::rune::{act, act_arg, canvas, col, row, text, Act, El, Hl, Id, Tok, View, ViewScreen, Vx, C};
use crate::ui::{self, BODY_H};

/// The dock: this many pins, then Apps.
const DOCK_PINS: usize = 3;
const TILE: i32 = 44;
const DOCK_Y: i32 = BODY_H - TILE - 24;
/// A status card row.
const RH: i32 = 28;
const DOCK: u16 = 1;
/// The Apps tile's place in `DOCK`'s argument.
const APPS: u16 = u16::MAX;

pub struct Home {
    /// the pinned apps on the dock
    dock: Vec<Entry>,
    /// the drawer state they were read from
    gen: u64,
}

pub fn screen() -> ViewScreen {
    ViewScreen::new(Home { dock: Vec::new(), gen: 0 })
}

fn drawer_screen() -> Nav {
    Nav::Push(Box::new(drawer::screen()))
}

impl Home {
    /// The first pins, as apps (a wasm pin needs the index: read only then,
    /// and not in a call).
    fn load_dock(&mut self, cx: &Cx) {
        let conf = drawer::conf(&cx.data);
        self.gen = drawer::generation(&cx.data);
        let pins: Vec<&String> = conf.pinned.iter().take(DOCK_PINS).collect();
        let wasm = pins.iter().any(|p| p.starts_with("wasm:")) && cx.calls.is_empty();
        let all = if wasm { registry::entries(&cx.data, true).0 } else { registry::builtins() };
        self.dock = pins.iter().filter_map(|p| all.iter().find(|e| e.id == **p).cloned()).collect();
    }

    fn tile(&self, vx: &Vx, i: u16, ic: AppIcon, name: &str, badge: usize) -> El {
        let k = vx.kit();
        let key = Id::of("dock").mix(i as u64);
        let focus = vx.focused(key);
        let mut cell = col()
            .w(TILE)
            .items_center()
            .focus_highlight(Hl::Tile)
            .child(kit::app_tile(ic, focus, false, TILE).key(key).on_press(act(DOCK, i)))
            .child(text(name.to_string()).font(type_::LABEL).color(if focus { k.c.text_base } else { k.c.text_muted }).mt(5));
        if badge > 0 {
            let w = Comp::Badge(badge.min(99) as u8).size().0;
            cell = cell.child(kit::badge(k, badge).absolute(TILE - 2 - w / 2, -5));
        }
        cell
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

/// The status card's rows: (dot colour, what, value; a value of "data" is
/// green).
fn rows(cx: &Cx) -> Vec<(Tok, String, String)> {
    let net = if !cx.st.up {
        "Modem off".to_string()
    } else if cx.st.registered() {
        let o = if cx.st.oper.is_empty() { "Network".to_string() } else { cx.st.oper.clone() };
        format!("{o} \u{b7} {}", cx.st.radio())
    } else {
        crate::modem::reg_name(cx.st.creg).to_string()
    };
    let data = if cx.st.cgatt == Some(true) { "data" } else { "" };
    let mut rows = vec![(if cx.st.registered() { Tok::Ok } else { Tok::Danger }, net, data.to_string())];
    let (hello, line) = greeting(cx);
    let news = cx.notifs.list.iter().any(|n| !n.read && matches!(n.kind, crate::notif::NKind::Sms | crate::notif::NKind::Missed));
    if news || !cx.calls.is_empty() {
        let who = cx.notifs.list.iter().rev().find(|n| !n.read).map_or(String::new(), |n| n.title.clone());
        rows.push((Tok::Accent, capital(&line), who));
    }
    if cx.clock.alarm_on {
        rows.push((Tok::Dim, "Alarm".into(), format!("{:02}:{:02}", cx.clock.alarm.0, cx.clock.alarm.1)));
    }
    // apps still at work off screen (music playing, a reply coming): what
    // they say, and which app (room for four rows above the dock)
    for (app, label, _) in cx.apps.background().into_iter().take(3) {
        if rows.len() < 4 {
            rows.push((Tok::Accent, label, app.name.into()));
        }
    }
    if rows.len() == 1 {
        rows.push((Tok::Dim, hello, capital(&line)));
    }
    rows
}

fn clock(cx: &Cx) -> String {
    let (h, m, _) = crate::local_hm();
    let h = if cx.prefs.clock24 { h } else { (h + 11) % 12 + 1 };
    format!("{h:02}:{m:02}")
}

impl View for Home {
    fn title(&self) -> String {
        "WeaverOS".into()
    }
    fn kind(&self) -> Kind {
        Kind::Home
    }
    fn keys(&self, _vx: &Vx, _cx: &Cx) -> (String, String, String) {
        ("Lock".into(), "Open".into(), "Apps".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        if self.gen != drawer::generation(&cx.data) || self.dock.is_empty() {
            self.load_dock(cx);
        }
    }
    fn stamp(&self, cx: &Cx) -> u64 {
        // what the view shows from `cx`: the clock to the minute, the date,
        // the card's rows, the badges, the pins
        let mut id = Id::of(&clock(cx)).bytes(crate::clock_str("%A, %d %B").as_bytes());
        for (c, what, val) in rows(cx) {
            id = id.mix(c as u64).bytes(what.as_bytes()).bytes(val.as_bytes());
        }
        id.mix(cx.notifs.unread() as u64).mix(drawer::generation(&cx.data)).0
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        drawer::flush(&cx.data, !cx.calls.is_empty());
        if self.gen != drawer::generation(&cx.data) {
            self.load_dock(cx);
        }
        Nav::Stay
    }
    fn key(&mut self, e: Ev, _vx: &mut Vx, cx: &mut Cx) -> Option<Nav> {
        match e {
            Ev::Press(Key::Up | Key::Down) | Ev::Press(Key::SoftR) => Some(drawer_screen()),
            Ev::Press(Key::Call) => Some(Nav::Push(Box::new(super::calllog::CallLog::new()))),
            Ev::Press(Key::SoftL) => {
                cx.locked = true;
                Some(Nav::Stay)
            }
            // digits, * and # start dialling
            Ev::Press(k @ (Key::Digit(_) | Key::Star | Key::Hash)) => {
                let c = match k {
                    Key::Digit(d) => (b'0' + d) as char,
                    Key::Star => '*',
                    _ => '#',
                };
                Some(Nav::Push(Box::new(super::dial::Dial::new(c.to_string()))))
            }
            _ => None,
        }
    }
    fn on(&mut self, a: Act, _vx: &mut Vx, cx: &mut Cx) -> Nav {
        let i = act_arg(a);
        if i == APPS {
            return drawer_screen();
        }
        let Some(e) = self.dock.get(i as usize) else { return Nav::Stay };
        let id = e.id.clone();
        let nav = e.open(cx);
        if matches!(nav, Nav::Push(_)) {
            drawer::update(&cx.data, !cx.calls.is_empty(), &mut |c| c.launched(&id));
        }
        nav
    }
    fn view(&self, vx: &Vx, cx: &Cx) -> El {
        let k = vx.kit();
        let sms = cx.notifs.list.iter().filter(|n| !n.read && n.kind == crate::notif::NKind::Sms).count();
        let unread = cx.notifs.unread();
        let rows = rows(cx);
        let card = kit::card(k).absolute(ui::GUTTER, 86).w(crate::gfx::W - 2 * ui::GUTTER).separators().children(rows.into_iter().map(|(dot, what, val)| {
            let green = val == "data";
            row().h(RH).px(ui::PAD).items_start()
                .child(kit::dot(C::T(dot)).size(6, 6).mt(11))
                .child(text(what).font(type_::BODY).truncate().grow().ml(6).mt(5))
                .maybe((!val.is_empty()).then(|| text(val).font(type_::CAPTION).color(if green { k.c.success } else { k.c.text_muted }).truncate().max_w(80).ml(8).mt(7)))
        }));
        let n = self.dock.len() as i32 + 1;
        let gap = (crate::gfx::W - n * TILE) / (n + 1);
        let tiles = self.dock.iter().enumerate().map(|(i, e)| {
            let badge = match e.id.as_str() {
                "messages" => sms,
                "alerts" => unread,
                _ => 0,
            };
            self.tile(vx, i as u16, e.icon, &e.name, badge)
        });
        let dock = row().key("dock").absolute(0, DOCK_Y).w_full().px(gap).gap(gap).role("menubar").focus_group().children(tiles).child(self.tile(vx, APPS, AppIcon::Mask(&ICON_APPS), "Apps", unread));
        col().w_full().h_full()
            .child(text(clock(cx)).font(&M52).absolute(ui::CX0 - 2, 50 - M52.ascent))
            .child(text(crate::clock_str("%A, %d %B")).font(&R13).color(k.c.text_muted).absolute(ui::CX0, 72 - R13.ascent))
            .child(canvas(MASCOT).size(60, 60).absolute(crate::gfx::W - ui::GUTTER - 62, 2))
            .child(card)
            .child(dock)
    }
}

/// "all quiet" -> "All quiet"
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rune::focus::Dir;
    use crate::rune::tree::Tree;

    #[test]
    fn the_dock_is_the_first_three_pins_and_apps() {
        let _l = drawer::test_lock();
        let d = std::env::temp_dir().join(format!("wtui-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let cx = Cx::new(d.clone(), true, crate::modem::Modem::proxy().0, crate::notif::Store::memory());
        let mut h = Home { dock: Vec::new(), gen: 0 };
        h.load_dock(&cx);
        assert_eq!(h.dock.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Phone", "Messages", "Claude"]);
        drawer::update(&d, false, &mut |c| {
            c.unpin("phone");
            c.pin("music");
            c.pin("calc");
        });
        h.load_dock(&cx);
        assert_eq!(h.dock.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Messages", "Claude", "Music"]);
        let mut t = Tree::new(240, BODY_H);
        t.commit(h.view(&Vx::default(), &cx), &cx.t);
        assert_eq!(t.focus_key(), Some(Id::of("dock").mix(0)));
        // Left from the first wraps to Apps (a menubar)
        assert!(t.move_focus(Dir::Left));
        assert_eq!(t.focus_key(), Some(Id::of("dock").mix(APPS as u64)));
        let _ = std::fs::remove_dir_all(&d);
    }
}
