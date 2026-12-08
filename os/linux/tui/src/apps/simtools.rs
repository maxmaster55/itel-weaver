//! SIM tools (from the old shell's simpin.rs): PIN status, enter the PIN,
//! turn the PIN lock on or off, change the PIN, unblock with the PUK, and
//! USSD codes, all as AT commands through the modem module (AT+CPIN,
//! AT+CLCK, AT+CPWD, AT+CUSD). The SIM Toolkit menu (stk.rs in the old
//! shell) needs the modem's proactive-command channel, which the Linux
//! modem module does not expose, so it is a stub that says so.

use super::{arrow, kit};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::modem::Event;
use crate::ui::{self, List, BODY_H, ROW};

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Enter,
    Lock(bool),
    Change,
    Puk,
}

const MENU: &[(&str, &str)] = &[
    ("Enter PIN", "when the SIM asks for it"),
    ("PIN lock on", "ask for the PIN at start"),
    ("PIN lock off", "needs the current PIN"),
    ("Change PIN", "old PIN, then the new one"),
    ("Unblock (PUK)", "after 3 wrong PINs"),
    ("USSD code", "balance, services: *123#"),
    ("SIM menu (STK)", "carrier menu: not wired"),
];

pub struct SimTools {
    list: List,
    status: String,
    id: u32,
}

impl SimTools {
    pub fn new() -> Self {
        let mut list = List::new();
        list.n = MENU.len();
        SimTools { list, status: "checking...".into(), id: 0 }
    }
}

impl Screen for SimTools {
    fn title(&self) -> String {
        "SIM tools".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Open".into(), "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.id = cx.at("AT+CPIN?", 5000);
    }
    fn event(&mut self, e: &Event, _cx: &mut Cx) {
        if let Event::Done(id, ok, t) = e {
            if *id == self.id {
                let t = t.replace('\r', "");
                self.status = if !*ok {
                    "no answer from the SIM".into()
                } else if let Some(l) = t.lines().find(|l| l.contains("+CPIN")) {
                    l.trim().trim_start_matches("+CPIN:").trim().to_string()
                } else {
                    t.lines().next().unwrap_or("?").to_string()
                };
            }
        }
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                return match self.list.sel {
                    0 => Nav::Push(Box::new(Pin::new(Op::Enter))),
                    1 => Nav::Push(Box::new(Pin::new(Op::Lock(true)))),
                    2 => Nav::Push(Box::new(Pin::new(Op::Lock(false)))),
                    3 => Nav::Push(Box::new(Pin::new(Op::Change))),
                    4 => Nav::Push(Box::new(Pin::new(Op::Puk))),
                    5 => Nav::Push(Box::new(Ussd::new())),
                    _ => Nav::Push(Box::new(Note::stk())),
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
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, "sim");
        let c = if self.status.contains("READY") { t.ok } else { t.warn };
        ui::state(g, t, ui::CX0, 18, Some(self.status.contains("READY")), &self.status);
        let _ = c;
        self.list.draw(g, t, ui::GUTTER, 34, W - 2 * ui::GUTTER, BODY_H - 44, ROW + 12, |g, i, y, sel| {
            g.icon(12, y + 6, if i == 5 { &ICON_SEND } else if i == 6 { &ICON_APPS } else { &ICON_LOCK }, if sel { t.accent } else { t.dim });
            g.text(30, y + 3, MENU[i].0, t.ink);
            g.text_fit(30, y + 14, MENU[i].1, 30, t.dim);
        });
    }
}

// ---------------------------------------------------------------- PIN entry

struct Pin {
    op: Op,
    step: usize,
    vals: Vec<String>,
    cur: String,
    id: u32,
    result: Option<(bool, String)>,
}

impl Pin {
    fn new(op: Op) -> Self {
        Pin { op, step: 0, vals: Vec::new(), cur: String::new(), id: 0, result: None }
    }
    fn prompts(&self) -> &'static [&'static str] {
        match self.op {
            Op::Enter => &["SIM PIN"],
            Op::Lock(_) => &["Current PIN"],
            Op::Change => &["Old PIN", "New PIN", "New PIN again"],
            Op::Puk => &["PUK (8 digits)", "New PIN", "New PIN again"],
        }
    }
    fn limits(&self) -> (usize, usize) {
        if self.op == Op::Puk && self.step == 0 { (8, 8) } else { (4, 8) }
    }
}

impl Screen for Pin {
    fn title(&self) -> String {
        "SIM PIN".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if self.result.is_some() {
            return (String::new(), "Done".into(), String::new());
        }
        (String::new(), "OK".into(), if self.cur.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if self.result.is_some() {
            if let Ev::Press(Key::Ok | Key::SoftR) = e {
                return Nav::Pop;
            }
            return Nav::Stay;
        }
        if self.id != 0 {
            if let Ev::Press(Key::SoftR) = e {
                return Nav::Pop;
            }
            return Nav::Stay; // waiting for the SIM
        }
        let (min, max) = self.limits();
        match e {
            Ev::Press(Key::Digit(d)) if self.cur.len() < max => self.cur.push((b'0' + d) as char),
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) => {
                if self.cur.pop().is_none() {
                    return Nav::Pop;
                }
            }
            Ev::Press(Key::Ok) => {
                if self.cur.len() < min {
                    cx.say(if min == 8 { "The PUK has 8 digits" } else { "4 to 8 digits please" });
                    return Nav::Stay;
                }
                self.vals.push(std::mem::take(&mut self.cur));
                self.step += 1;
                if self.step < self.prompts().len() {
                    return Nav::Stay;
                }
                let v = &self.vals;
                if self.op != Op::Enter && !matches!(self.op, Op::Lock(_)) && v[1] != v[2] {
                    cx.say("The two new PINs differ");
                    self.vals.clear();
                    self.step = 0;
                    return Nav::Stay;
                }
                let cmd = match self.op {
                    Op::Enter => format!("AT+CPIN=\"{}\"", v[0]),
                    Op::Lock(on) => format!("AT+CLCK=\"SC\",{},\"{}\"", on as u8, v[0]),
                    Op::Change => format!("AT+CPWD=\"SC\",\"{}\",\"{}\"", v[0], v[1]),
                    Op::Puk => format!("AT+CPIN=\"{}\",\"{}\"", v[0], v[1]),
                };
                self.id = cx.at(&cmd, 20000);
                self.vals.clear();
            }
            _ => {}
        }
        Nav::Stay
    }
    fn event(&mut self, e: &Event, _cx: &mut Cx) {
        if let Event::Done(id, ok, t) = e {
            if *id == self.id && self.id != 0 {
                self.id = 0;
                let t = t.replace('\r', "");
                let msg = t.lines().find(|l| l.contains("ERROR")).or_else(|| t.lines().next()).unwrap_or("").trim().to_string();
                self.result = Some((*ok && !t.contains("ERROR"), if *ok && !t.contains("ERROR") { "Done".into() } else if msg.is_empty() { "The SIM refused".into() } else { msg }));
            }
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, match self.op {
            Op::Enter => "enter pin",
            Op::Lock(true) => "pin lock on",
            Op::Lock(false) => "pin lock off",
            Op::Change => "change pin",
            Op::Puk => "unblock",
        });
        if let Some((ok, m)) = &self.result {
            g.text_center(W / 2, 60, if *ok { "OK" } else { "Not done" }, if *ok { t.ok } else { t.danger });
            for (i, l) in kit::wrap(m, 34).iter().take(4).enumerate() {
                g.text_center(W / 2, 80 + i as i32 * 12, l, t.ink);
            }
            return;
        }
        if self.id != 0 {
            g.text_center(W / 2, 80, "asking the SIM...", t.accent);
            return;
        }
        g.text_center(W / 2, 40, self.prompts()[self.step.min(self.prompts().len() - 1)], t.dim);
        g.rfill(30, 60, W - 60, 28, t.sel);
        g.rbox(30, 60, W - 60, 28, t.accent_soft);
        let stars: String = self.cur.chars().map(|_| '*').collect();
        g.text_big(((W - 8 * stars.len() as i32) / 2).max(34), 66, &stars, t.ink);
        g.text_center(W / 2, 110, &format!("step {} of {}", self.step + 1, self.prompts().len()), t.dim);
        if self.op == Op::Puk {
            g.text_center(W / 2, 140, "10 wrong PUKs lock the SIM", t.warn);
            g.text_center(W / 2, 152, "for good: be careful", t.warn);
        }
    }
}

// ---------------------------------------------------------------- USSD

struct Ussd {
    code: String,
    id: u32,
    reply: Option<String>,
}

impl Ussd {
    fn new() -> Self {
        Ussd { code: String::new(), id: 0, reply: None }
    }
}

impl Screen for Ussd {
    fn title(&self) -> String {
        "USSD".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), if self.reply.is_some() { "New".into() } else { "Send".into() }, if self.code.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if self.id != 0 {
            if let Ev::Press(Key::SoftR) = e {
                return Nav::Pop;
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Digit(d)) if self.code.len() < 40 => {
                self.reply = None;
                self.code.push((b'0' + d) as char)
            }
            Ev::Press(Key::Star) if self.code.len() < 40 => self.code.push('*'),
            Ev::Press(Key::Hash) if self.code.len() < 40 => self.code.push('#'),
            Ev::Press(Key::Ok) => {
                if self.reply.is_some() {
                    self.reply = None;
                    self.code.clear();
                } else if !self.code.is_empty() {
                    self.id = cx.at(&format!("AT+CUSD=1,\"{}\",15", self.code), 30000);
                }
            }
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) => {
                if self.code.pop().is_none() {
                    return Nav::Pop;
                }
            }
            _ => {}
        }
        Nav::Stay
    }
    fn event(&mut self, e: &Event, _cx: &mut Cx) {
        if let Event::Done(id, ok, t) = e {
            if *id == self.id && self.id != 0 {
                self.id = 0;
                let t = t.replace('\r', "");
                self.reply = Some(if *ok { t.lines().filter(|l| !l.trim().is_empty() && l.trim() != "OK").collect::<Vec<_>>().join("\n") } else { format!("Failed: {t}") });
            }
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, "ussd");
        g.text_big(ui::CX0, 24, &self.code.chars().rev().take(26).collect::<Vec<_>>().into_iter().rev().collect::<String>(), t.ink);
        if self.id != 0 {
            g.text_center(W / 2, 70, "waiting for the network...", t.accent);
        } else if let Some(r) = &self.reply {
            for (i, l) in kit::wrap(r, 36).iter().take(14).enumerate() {
                g.text(ui::CX0, 56 + i as i32 * 12, l, t.ink);
            }
        } else {
            g.text(ui::CX0, 56, "type a code like *#06# or *123#", t.dim);
            g.text(ui::CX0, 68, "then OK. * and # are on the keys.", t.dim);
        }
    }
}

// ---------------------------------------------------------------- stub

struct Note {
    title: &'static str,
    lines: &'static [&'static str],
}

impl Note {
    fn stk() -> Self {
        Note {
            title: "SIM menu",
            lines: &[
                "The carrier's SIM menu (balance,",
                "bundles, mobile money) is driven",
                "by the SIM through the modem's",
                "proactive-command channel.",
                "",
                "The Linux modem module does not",
                "expose that channel yet, so this",
                "is not available.",
                "",
                "Meanwhile: USSD codes work from",
                "SIM tools > USSD code.",
            ],
        }
    }
}

impl Screen for Note {
    fn title(&self) -> String {
        self.title.into()
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::SoftR | Key::Ok) => Nav::Pop,
            _ => Nav::Stay,
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, "not wired");
        for (i, l) in self.lines.iter().enumerate() {
            g.text(ui::CX0, 22 + i as i32 * 12, l, t.dim);
        }
    }
}
