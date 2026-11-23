//! The call log: <data>/calls.txt, one line per call
//! "dir number epoch seconds", dir o (out), i (in), m (missed).

use super::{arrow, dur};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H};

#[derive(Clone)]
pub struct Rec {
    pub dir: char,
    pub num: String,
    pub when: i64,
    pub secs: u64,
}

pub fn load(cx: &Cx) -> Vec<Rec> {
    let s = crate::cardq::read_to_string(cx.path("calls.txt")).unwrap_or_default();
    let mut v: Vec<Rec> = s
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            Some(Rec { dir: f.first()?.chars().next()?, num: f.get(1)?.to_string(), when: f.get(2)?.parse().ok()?, secs: f.get(3)?.parse().ok()? })
        })
        .collect();
    v.reverse();
    v
}

pub fn log(cx: &Cx, dir: char, num: &str, when: i64, secs: u64) {
    // held in RAM while the call that is just ending is still up
    let line = format!("{dir} {} {when} {secs}\n", if num.is_empty() { "?" } else { num });
    let _ = crate::cardq::append(cx.path("calls.txt"), line, crate::cardq::When::Now);
}

pub fn when_str(t: i64) -> String {
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let tt = t as libc::time_t;
    unsafe { libc::localtime_r(&tt, &mut tm) };
    let now = unsafe { libc::time(std::ptr::null_mut()) } as i64;
    if now - t < 20 * 3600 {
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    } else {
        format!("{:02}/{:02}", tm.tm_mday, tm.tm_mon + 1)
    }
}

pub struct CallLog {
    list: List,
    recs: Vec<Rec>,
    names: Vec<Option<String>>,
}

impl CallLog {
    #[inline(never)] // several openers (drawer, Home, routes): one copy in the core
    pub fn new() -> Self {
        CallLog { list: List::new(), recs: Vec::new(), names: Vec::new() }
    }
}

impl Screen for CallLog {
    fn title(&self) -> String {
        "Call log".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if self.recs.is_empty() {
            (String::new(), String::new(), "Back".into())
        } else {
            ("SMS".into(), "Call".into(), "Back".into())
        }
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.recs = load(cx);
        self.recs.truncate(100);
        let book = super::contacts::load(cx);
        self.names = self.recs.iter().map(|r| book.iter().find(|c| super::contacts::same(&c.num, &r.num)).map(|c| c.name.clone())).collect();
        self.list.n = self.recs.len();
        self.list.set(self.list.sel);
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        let cur = self.recs.get(self.list.sel).map(|r| r.num.clone()).filter(|n| n != "?");
        match (e, cur) {
            (Ev::Press(Key::SoftR), _) => Nav::Pop,
            (Ev::Press(Key::Ok | Key::Call), Some(n)) => Nav::Push(Box::new(super::call::CallScreen::new(Some(n)))),
            (Ev::Press(Key::SoftL), Some(n)) => Nav::Push(Box::new(super::msgs::Chat::new(n))),
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        if self.recs.is_empty() {
            ui::empty(g, t, cx, "No calls yet", "type a number on home to call");
            return;
        }
        let (recs, names) = (&self.recs, &self.names);
        self.list.draw(g, t, ui::GUTTER, 2, W - 2 * ui::GUTTER, BODY_H - 4, 38, |g, i, y, _sel| {
            let r = &recs[i];
            let (ic, c, what): (&[u8], _, _) = match r.dir {
                'i' => (&ICON_PHONE_IN, t.ok, "Incoming"),
                'm' => (&ICON_PHONE_OFF, t.danger, "Missed"),
                _ => (&ICON_PHONE, t.accent, "Outgoing"),
            };
            g.rr(14, y + 6, 26, 26, 9, crate::gfx::mix(c, t.ground, 60), 255);
            g.icon(19, y + 11, ic, c);
            let name = names[i].clone().unwrap_or_else(|| r.num.clone());
            let when = when_str(r.when);
            g.tx_fit(&M13, 48, y + 17, &name, W - 64 - crate::gfx::tw(&R11, &when) - 8, if r.dir == 'm' { t.danger } else { t.ink });
            g.tx_right(&R11, ui::CX1, y + 17, &when, t.dim);
            let sub = if r.dir == 'm' { what.to_string() } else { format!("{what} \u{b7} {}", dur(r.secs)) };
            g.tx(&R11, 48, y + 31, &sub, t.dim);
        });
    }
}
