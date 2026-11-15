//! Call screens outside the call itself: the emergency dialler (lock screen,
//! no SIM), and Settings > Calls pages: voicemail number, speed dial, quick
//! replies, call forwarding (AT+CCFC) and call barring (AT+CLCK). Values the
//! phone keeps are in <data>/calls.conf (crate::incall); forwarding and
//! barring live in the network and are read back from it.

use super::{arrow, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, tw, Canvas, W};
use crate::incall;
use crate::input::{Ev, Key};
use crate::modem::Event;
use crate::ui::{self, List, BODY_H};

// ---------------------------------------------------------------- emergency

/// Emergency calls only: from the lock screen, without unlocking.
pub struct Emergency {
    num: String,
}
impl Emergency {
    pub fn new() -> Self {
        Emergency { num: String::new() }
    }
}
impl Screen for Emergency {
    fn title(&self) -> String {
        "Emergency call".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Call".into(), if self.num.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Digit(d)) if self.num.len() < 6 => self.num.push((b'0' + d) as char),
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) => {
                if self.num.pop().is_none() {
                    return Nav::Pop;
                }
            }
            Ev::Press(Key::Ok | Key::Call) => {
                if incall::is_emergency(&self.num) {
                    return Nav::Replace(Box::new(super::call::CallScreen::new(Some(self.num.clone()))));
                }
                cx.say("Emergency numbers only: 112 122 123 180");
            }
            Ev::Press(Key::End) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        g.rr(ui::GUTTER, 8, W - 2 * ui::GUTTER, 26, 13, crate::gfx::mix(t.danger, t.ground, 60), 255);
        g.tx_center(&M13, W / 2, 26, "Emergency calls only", t.ink);
        if self.num.is_empty() {
            g.tx_center(&R13, W / 2, 80, "Type the number", t.dim);
        } else {
            let ok = incall::is_emergency(&self.num);
            g.tx_center(&SB28, W / 2, 86, &self.num, if ok { t.danger } else { t.ink });
        }
        let lines = [("112", "emergency (GSM)"), ("122", "police"), ("123", "ambulance"), ("180", "fire")];
        for (i, (n, what)) in lines.iter().enumerate() {
            let y = 120 + i as i32 * 26;
            g.rr(ui::GUTTER, y, W - 2 * ui::GUTTER, 22, ui::R_ROW, t.panel, 255);
            g.tx(&M13, ui::CX0, y + 16, n, t.ink);
            g.tx(&R11, ui::CX0 + 40, y + 15, what, t.dim);
        }
        g.tx_center(&R11, W / 2, BODY_H - 8, "works without a SIM and while locked", t.dim);
    }
}

// ---------------------------------------------------------------- text value

/// Edit one calls.conf value (voicemail number, a quick reply).
pub struct EditValue {
    title: &'static str,
    key: String,
    f: Field,
    hint: &'static str,
}
impl EditValue {
    pub fn number(title: &'static str, key: &str, hint: &'static str) -> Self {
        let mut f = Field::new(crate::t9::Mode::Digit, 24);
        f.s = incall::conf_get(key).unwrap_or_default();
        EditValue { title, key: key.into(), f, hint }
    }
    pub fn text(title: &'static str, key: &str, now: &str) -> Self {
        let mut f = Field::new(crate::t9::Mode::Lower, 120);
        f.s = now.to_string();
        EditValue { title, key: key.into(), f, hint: "# case, * symbols" }
    }
}
impl Screen for EditValue {
    fn title(&self) -> String {
        self.title.into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (self.f.tap.label().into(), "Save".into(), if self.f.s.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Ok) => {
                let ok = incall::conf_set(&self.key, self.f.s.trim());
                cx.say(if ok { "Saved" } else { "Cannot save" });
                Nav::Pop
            }
            Ev::Press(Key::SoftL) => {
                self.f.key(Ev::Press(Key::Hash));
                Nav::Stay
            }
            Ev::Press(Key::SoftR) if self.f.s.is_empty() => Nav::Pop,
            _ => {
                self.f.key(e);
                Nav::Stay
            }
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 4, 30, W - 8, 30, self.title);
        self.f.draw(g, t, 12, 42, 36, super::blink());
        g.text(12, 76, self.hint, t.dim);
        g.text(12, 90, "empty + Save: remove", t.dim);
    }
}

// ---------------------------------------------------------------- speed dial

pub struct SpeedDial {
    list: List,
}
impl SpeedDial {
    pub fn new() -> Self {
        let mut list = List::new();
        list.n = 8;
        SpeedDial { list }
    }
}
impl Screen for SpeedDial {
    fn title(&self) -> String {
        "Speed dial".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Clear".into(), "Contact".into(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        let k = self.list.sel as u8 + 2;
        match e {
            Ev::Press(Key::Ok) => Nav::Push(Box::new(Pick::new(format!("speed{k}")))),
            Ev::Press(Key::Hash) => Nav::Push(Box::new(EditValue::number("Speed dial number", &format!("speed{k}"), "a number for this key"))),
            Ev::Press(Key::SoftL) => {
                incall::conf_set(&format!("speed{k}"), "");
                cx.say(format!("Key {k} cleared"));
                Nav::Stay
            }
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::Digit(d)) if (2..=9).contains(&d) => {
                self.list.set(d as usize - 2);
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
        let data = cx.data.clone();
        self.list.draw(g, t, ui::GUTTER, 2, W - 2 * ui::GUTTER, BODY_H - 22, 34, |g, i, y, _sel| {
            let k = i as u8 + 2;
            ui::keycap(g, t, ui::CX0, y + 8, &k.to_string());
            match incall::speed(k) {
                Some(n) => {
                    let name = super::contacts::name_in(&data, &n);
                    g.tx_fit(&M13, ui::CX0 + 28, y + 15, name.as_deref().unwrap_or(&n), W - 80, t.ink);
                    if name.is_some() {
                        g.tx_fit(&R11, ui::CX0 + 28, y + 28, &n, W - 80, t.dim);
                    }
                }
                None => {
                    g.tx(&R13, ui::CX0 + 28, y + 21, "not set", t.faint);
                }
            }
        });
        g.tx_center(&R11, W / 2, BODY_H - 6, "hold the key in the dialler \u{b7} # types a number", t.dim);
    }
}

/// Pick a contact; its number goes to calls.conf under `key`.
pub struct Pick {
    key: String,
    list: List,
    all: Vec<super::contacts::Contact>,
}
impl Pick {
    pub fn new(key: String) -> Self {
        Pick { key, list: List::new(), all: Vec::new() }
    }
}
impl Screen for Pick {
    fn title(&self) -> String {
        "Choose a contact".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), if self.all.is_empty() { String::new() } else { "Choose".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.all = super::contacts::load(cx);
        self.list.n = self.all.len();
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                if let Some(c) = self.all.get(self.list.sel) {
                    incall::conf_set(&self.key, &c.num);
                    cx.say(format!("Set: {}", if c.name.is_empty() { &c.num } else { &c.name }));
                    return Nav::Pop;
                }
                Nav::Stay
            }
            Ev::Press(Key::SoftR) => Nav::Pop,
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        if self.all.is_empty() {
            ui::empty(g, t, cx, "No contacts", "add some in Contacts first");
            return;
        }
        let all = &self.all;
        self.list.draw(g, t, ui::GUTTER, 2, W - 2 * ui::GUTTER, BODY_H - 4, 34, |g, i, y, _sel| {
            let c = &all[i];
            let name = if c.name.is_empty() { &c.num } else { &c.name };
            ui::avatar(g, t, 14, y + 5, 24, name);
            g.tx_fit(&M13, 46, y + 15, name, W - 64, t.ink);
            g.tx_fit(&R11, 46, y + 28, &c.num, W - 64, t.dim);
        });
    }
}

// ---------------------------------------------------------------- quick replies

pub struct Replies {
    list: List,
}
impl Replies {
    pub fn new() -> Self {
        let mut list = List::new();
        list.n = 4;
        Replies { list }
    }
}
impl Screen for Replies {
    fn title(&self) -> String {
        "Quick replies".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Default".into(), "Edit".into(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        let i = self.list.sel;
        match e {
            Ev::Press(Key::Ok) => Nav::Push(Box::new(EditValue::text("Quick reply", &format!("reply{}", i + 1), &incall::replies()[i]))),
            Ev::Press(Key::SoftL) => {
                incall::set_reply(i, "");
                cx.say("Back to the default");
                Nav::Stay
            }
            Ev::Press(Key::SoftR) => Nav::Pop,
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let r = incall::replies();
        self.list.draw(g, t, ui::GUTTER, 2, W - 2 * ui::GUTTER, BODY_H - 22, 40, |g, i, y, _sel| {
            g.tx(&M11, ui::CX0, y + 15, &format!("{}", i + 1), t.accent);
            let lines = ui::wrap_px(&R13, &r[i], W - 2 * ui::CX0 - 16);
            for (k, l) in lines.iter().take(2).enumerate() {
                g.tx(&R13, ui::CX0 + 14, y + 15 + 15 * k as i32, l, t.ink);
            }
        });
        g.tx_center(&R11, W / 2, BODY_H - 6, "a ringing call: right key, then a reply", t.dim);
    }
}

// ---------------------------------------------------------------- forwarding

const FWD: [(&str, &str); 4] = [("Always", "every call"), ("When busy", "in another call"), ("No answer", "after about 20 s"), ("Unreachable", "phone off or no signal")];

/// Call forwarding as the network has it: OK sets a number, the left key
/// turns one off (AT+CCFC=<reason>,4 erases it).
pub struct Forwarding {
    list: List,
    val: [String; 4],
    ids: Vec<(u32, usize)>,
}
impl Forwarding {
    pub fn new() -> Self {
        let mut list = List::new();
        list.n = 4;
        Forwarding { list, val: Default::default(), ids: Vec::new() }
    }
    fn query(&mut self, cx: &mut Cx) {
        self.ids.clear();
        for i in 0..4 {
            self.val[i] = "asking\u{2026}".into();
            let id = cx.at(&format!("AT+CCFC={i},2"), 30000);
            self.ids.push((id, i));
        }
    }
}
impl Screen for Forwarding {
    fn title(&self) -> String {
        "Call forwarding".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Off".into(), "Set".into(), "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.query(cx);
    }
    fn event(&mut self, e: &Event, _cx: &mut Cx) {
        if let Event::Done(id, ok, txt) = e {
            if let Some(p) = self.ids.iter().position(|x| x.0 == *id) {
                let i = self.ids.remove(p).1;
                self.val[i] = if !*ok {
                    format!("not available ({})", txt.trim())
                } else {
                    // +CCFC: <status>,<class>[,"<number>",<type>]  (voice = class 1)
                    let mut v = "off".to_string();
                    for l in txt.lines().filter_map(|l| l.trim().strip_prefix("+CCFC:")) {
                        let on = l.trim().starts_with('1');
                        let num = l.split('"').nth(1).unwrap_or("");
                        if on {
                            v = if num.is_empty() { "on".into() } else { format!("to {num}") };
                        }
                    }
                    v
                };
            }
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        let i = self.list.sel;
        match e {
            Ev::Press(Key::Ok) => Nav::Push(Box::new(FwdSet::new(i))),
            Ev::Press(Key::SoftL) => {
                cx.at(&format!("AT+CCFC={i},4"), 30000);
                cx.say(format!("Forwarding off: {}", FWD[i].0));
                self.query(cx);
                Nav::Stay
            }
            Ev::Press(Key::SoftR) => Nav::Pop,
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let val = &self.val;
        self.list.draw(g, t, ui::GUTTER, 2, W - 2 * ui::GUTTER, BODY_H - 4, 34, |g, i, y, _sel| {
            g.tx(&M13, ui::CX0, y + 15, FWD[i].0, t.ink);
            g.tx_fit(&R11, ui::CX0, y + 28, FWD[i].1, 110, t.dim);
            let v = &val[i];
            let c = if v.starts_with("to ") || v == "on" { t.accent } else { t.dim };
            g.tx_right(&R11, ui::CX1, y + 21, &crate::apps::msgs::wrap(v, 22).first().cloned().unwrap_or_default(), c);
        });
    }
}

/// Type the number to forward to.
struct FwdSet {
    reason: usize,
    f: Field,
}
impl FwdSet {
    fn new(reason: usize) -> Self {
        FwdSet { reason, f: Field::new(crate::t9::Mode::Digit, 24) }
    }
}
impl Screen for FwdSet {
    fn title(&self) -> String {
        format!("Forward: {}", FWD[self.reason].0)
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Forward".into(), if self.f.s.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Ok) => {
                let n: String = self.f.s.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect();
                if n.len() < 3 {
                    cx.say("Type a number");
                    return Nav::Stay;
                }
                let ty = if n.starts_with('+') { 145 } else { 129 };
                cx.at(&format!("AT+CCFC={},3,\"{n}\",{ty}", self.reason), 30000);
                cx.say("Asked the network");
                Nav::Pop
            }
            Ev::Press(Key::SoftR) if self.f.s.is_empty() => Nav::Pop,
            Ev::Long(Key::Digit(0)) => {
                if self.f.s.ends_with('0') {
                    self.f.s.pop();
                }
                self.f.s.push('+');
                Nav::Stay
            }
            _ => {
                self.f.key(e);
                Nav::Stay
            }
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 4, 30, W - 8, 30, "forward to");
        self.f.draw(g, t, 12, 42, 36, super::blink());
        g.text(12, 76, "hold 0 for +", t.dim);
    }
}

// ---------------------------------------------------------------- barring

const BAR: [(&str, &str, &str); 4] = [("AO", "All outgoing", "no calls out"), ("OI", "Outgoing abroad", "no international calls"), ("AI", "All incoming", "no calls in"), ("IR", "Incoming roaming", "no calls in abroad")];

/// Call barring (AT+CLCK): needs the barring password from the operator
/// (often 0000).
pub struct Barring {
    list: List,
    val: [String; 4],
    ids: Vec<(u32, usize)>,
    pw: Field,
    asking: Option<usize>,
}
impl Barring {
    pub fn new() -> Self {
        let mut list = List::new();
        list.n = 4;
        Barring { list, val: Default::default(), ids: Vec::new(), pw: Field::new(crate::t9::Mode::Digit, 8), asking: None }
    }
    fn query(&mut self, cx: &mut Cx) {
        self.ids.clear();
        for (i, b) in BAR.iter().enumerate() {
            self.val[i] = "asking\u{2026}".into();
            let id = cx.at(&format!("AT+CLCK=\"{}\",2", b.0), 30000);
            self.ids.push((id, i));
        }
    }
}
impl Screen for Barring {
    fn title(&self) -> String {
        "Call barring".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if self.asking.is_some() {
            return (String::new(), "OK".into(), if self.pw.s.is_empty() { "Back".into() } else { "Del".into() });
        }
        (String::new(), "Change".into(), "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        if self.ids.is_empty() && self.val[0].is_empty() {
            self.query(cx);
        }
    }
    fn event(&mut self, e: &Event, _cx: &mut Cx) {
        if let Event::Done(id, ok, txt) = e {
            if let Some(p) = self.ids.iter().position(|x| x.0 == *id) {
                let i = self.ids.remove(p).1;
                self.val[i] = if !*ok {
                    "not available".into()
                } else if txt.lines().any(|l| l.trim().strip_prefix("+CLCK:").is_some_and(|v| v.trim().starts_with('1'))) {
                    "on".into()
                } else {
                    "off".into()
                };
            }
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(i) = self.asking {
            match e {
                Ev::Press(Key::Ok) => {
                    let on = self.val[i] != "on";
                    let pw: String = self.pw.s.chars().filter(|c| c.is_ascii_digit()).collect();
                    cx.at(&format!("AT+CLCK=\"{}\",{},\"{pw}\"", BAR[i].0, if on { "01" } else { "0" }), 30000);
                    cx.say("Asked the network");
                    self.asking = None;
                    self.pw.s.clear();
                    self.query(cx);
                }
                Ev::Press(Key::SoftR) if self.pw.s.is_empty() => self.asking = None,
                _ => {
                    self.pw.key(e);
                }
            }
            return Nav::Stay;
        }
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => self.asking = Some(self.list.sel),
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
        let val = &self.val;
        self.list.draw(g, t, ui::GUTTER, 2, W - 2 * ui::GUTTER, BODY_H - 4, 34, |g, i, y, _sel| {
            g.tx(&M13, ui::CX0, y + 15, BAR[i].1, t.ink);
            g.tx(&R11, ui::CX0, y + 28, BAR[i].2, t.dim);
            g.tx_right(&R11, ui::CX1, y + 21, &val[i], if val[i] == "on" { t.accent } else { t.dim });
        });
        if let Some(i) = self.asking {
            g.fill(4, 88, W - 8, 74, t.ground);
            ui::panel(g, t, 4, 90, W - 8, 70, "barring password");
            let dots: String = "\u{2022}".repeat(self.pw.s.chars().count());
            g.tx(&M13, 14, 120, &dots, t.ink);
            let what = format!("{} {}", if val[i] == "on" { "turn off:" } else { "turn on:" }, BAR[i].1);
            g.tx_fit(&R11, 14, 144, &what, W - 28, t.dim);
            let _ = tw;
        }
    }
}
