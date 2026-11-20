//! Messages: threads by number, a chat view with the reply typed in
//! multi-tap below it, and a new-message screen.

use super::{arrow, contacts, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::modem::{Event, Req, Sms};
use crate::t9::Mode;
use crate::ui::{self, List, BODY_H};
use std::time::{Duration, Instant};

struct Thread {
    num: String,
    name: Option<String>,
    last: String,
    date: String,
    n: usize,
    draft: Option<String>,
}

// ---------------------------------------------------------------- drafts

/// Unsent text per conversation, kept in <data>/sms_drafts as
/// "number<TAB>text" lines (backslash, newline and tab escaped).
pub fn drafts(cx: &Cx) -> Vec<(String, String)> {
    let s = std::fs::read_to_string(cx.path("sms_drafts")).unwrap_or_default();
    s.lines()
        .filter_map(|l| {
            let (n, t) = l.split_once('\t')?;
            let mut out = String::new();
            let mut it = t.chars();
            while let Some(c) = it.next() {
                if c == '\\' {
                    match it.next() {
                        Some('n') => out.push('\n'),
                        Some('t') => out.push('\t'),
                        Some(o) => out.push(o),
                        None => {}
                    }
                } else {
                    out.push(c);
                }
            }
            Some((n.to_string(), out))
        })
        .collect()
}

pub fn draft_of(cx: &Cx, num: &str) -> Option<String> {
    drafts(cx).into_iter().find(|(n, _)| contacts::same(n, num)).map(|d| d.1)
}

/// Keep (or, with empty text, drop) the draft for `num`.
pub fn set_draft(cx: &Cx, num: &str, text: &str) {
    let mut all: Vec<(String, String)> = drafts(cx).into_iter().filter(|(n, _)| !contacts::same(n, num)).collect();
    if !text.trim().is_empty() {
        all.push((num.to_string(), text.to_string()));
    }
    let body: String = all.iter().map(|(n, t)| format!("{n}\t{}\n", t.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t"))).collect();
    let p = cx.path("sms_drafts");
    if body.is_empty() {
        let _ = std::fs::remove_file(p);
    } else {
        let _ = std::fs::write(p, body);
    }
}

pub struct Inbox {
    list: List,
    th: Vec<Thread>,
    loading: bool,
}

impl Inbox {
    pub fn new() -> Self {
        Inbox { list: List::new(), th: Vec::new(), loading: true }
    }
}

fn short_date(d: &str) -> String {
    // "26/11/14,13:58:00+08" -> "13:58" (time is enough on a phone list)
    d.split(',').nth(1).map(|t| t.chars().take(5).collect()).unwrap_or_default()
}

impl Screen for Inbox {
    fn title(&self) -> String {
        "Messages".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("New".into(), if self.th.is_empty() { String::new() } else { "Open".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        cx.modem.send(Req::SmsList);
        if self.loading {
            cx.mascot.react(crate::mascot::Ev::Loading);
        }
    }
    fn event(&mut self, e: &Event, cx: &mut Cx) {
        if let Event::Sms(all) = e {
            self.loading = false;
            let book = contacts::load(cx);
            let mut th: Vec<Thread> = Vec::new();
            for m in all {
                match th.iter_mut().find(|t| contacts::same(&t.num, &m.num)) {
                    Some(t) => {
                        t.n += 1;
                        t.last = m.text.clone();
                        if !m.date.is_empty() {
                            t.date = m.date.clone();
                        }
                    }
                    None => th.push(Thread {
                        num: m.num.clone(),
                        name: book.iter().find(|c| contacts::same(&c.num, &m.num)).map(|c| c.name.clone()),
                        last: m.text.clone(),
                        date: m.date.clone(),
                        n: 1,
                        draft: None,
                    }),
                }
            }
            // drafts: on their thread, or a thread of their own
            for (num, text) in drafts(cx) {
                match th.iter_mut().find(|t| contacts::same(&t.num, &num)) {
                    Some(t) => t.draft = Some(text),
                    None => th.push(Thread { name: book.iter().find(|c| contacts::same(&c.num, &num)).map(|c| c.name.clone()), num, last: String::new(), date: String::new(), n: 0, draft: Some(text) }),
                }
            }
            th.sort_by(|a, b| b.date.cmp(&a.date));
            self.th = th;
            self.list.n = self.th.len();
            self.list.set(self.list.sel);
        }
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::SoftL) => Nav::Push(Box::new(NewTo::new())),
            Ev::Press(Key::Ok) => match self.th.get(self.list.sel) {
                Some(t) => Nav::Push(Box::new(Chat::new(t.num.clone()))),
                None => Nav::Stay,
            },
            Ev::Press(Key::Call) => match self.th.get(self.list.sel) {
                Some(t) => Nav::Push(Box::new(super::call::CallScreen::new(Some(t.num.clone())))),
                None => Nav::Stay,
            },
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        if self.th.is_empty() {
            let msg = if self.loading { "Reading the SIM\u{2026}" } else { "No messages yet" };
            ui::empty(g, t, cx, msg, if self.loading { "" } else { "left soft key: new message" });
            return;
        }
        let th = &self.th;
        self.list.draw(g, t, ui::GUTTER, 2, W - 2 * ui::GUTTER, BODY_H - 4, 40, |g, i, y, sel| {
            let m = &th[i];
            let who = m.name.as_deref().unwrap_or(&m.num);
            ui::avatar(g, t, 14, y + 6, 28, who);
            let when = short_date(&m.date);
            let ww = crate::gfx::tw(&R11, &when);
            g.tx_fit(&M13, 50, y + 18, who, W - 60 - ww - 8, t.ink);
            g.tx_right(&R11, ui::CX1, y + 17, &when, t.dim);
            let nw = if m.n > 1 { crate::gfx::tw(&M11, &m.n.to_string()) + 12 } else { 0 };
            if let Some(d) = &m.draft {
                // the unsent text, marked
                let dw = g.tx(&M11, 50, y + 32, "Draft:", t.warn) + 4;
                g.tx_fit(&R11, 50 + dw, y + 32, &d.replace('\n', " "), W - 68 - nw - dw, if sel { t.ink } else { t.dim });
            } else {
                let last: String = m.last.replace('\n', " ");
                g.tx_fit(&R11, 50, y + 32, &last, W - 68 - nw, if sel { t.ink } else { t.dim });
            }
            if m.n > 1 {
                let x = ui::CX1 - nw;
                g.rr(x, y + 22, nw, 14, 7, t.card, 255);
                g.tx_center(&M11, x + nw / 2, y + 33, &m.n.to_string(), t.accent);
            }
        });
    }
}

// ---------------------------------------------------------------- chat

pub struct Chat {
    num: String,
    name: Option<String>,
    msgs: Vec<Sms>,
    field: Field,
    scroll: i32,
    /// until when a message being sent may take (its parts, 60 s each, and the queue)
    sending: Option<Instant>,
    /// "ask each time": the text waiting for the SIM choice (docs/modem.md)
    ask: Option<String>,
    drafted: bool,
}

/// The longest text the compose box takes (3 GSM parts, 7 Arabic ones).
const MAX_SMS: usize = 459;

impl Chat {
    pub fn new(num: String) -> Self {
        Chat { num, name: None, msgs: Vec::new(), field: Field::new(Mode::Lower, MAX_SMS), scroll: 0, sending: None, ask: None, drafted: false }
    }
}

/// Word-wrap to `cols` characters.
pub fn wrap(s: &str, cols: usize) -> Vec<String> {
    let mut out = Vec::new();
    for para in s.split('\n') {
        let mut line = String::new();
        for w in para.split(' ') {
            let mut w = w.to_string();
            while w.chars().count() > cols {
                if !line.is_empty() {
                    out.push(std::mem::take(&mut line));
                }
                out.push(w.chars().take(cols).collect());
                w = w.chars().skip(cols).collect();
            }
            if line.chars().count() + w.chars().count() + (!line.is_empty()) as usize > cols {
                out.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(&w);
        }
        out.push(line);
    }
    out
}

impl Screen for Chat {
    fn title(&self) -> String {
        self.name.clone().unwrap_or_else(|| self.num.clone())
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (
            if self.field.s.is_empty() { "Call".into() } else { "Send".into() },
            self.field.tap.label().into(),
            if self.field.s.is_empty() { "Back".into() } else { "Del".into() },
        )
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.name = cx.name_of(&self.num);
        if !self.drafted {
            self.drafted = true;
            if let Some(d) = draft_of(cx, &self.num) {
                self.field.s = d;
            }
        }
        cx.modem.send(Req::SmsList);
    }
    fn event(&mut self, e: &Event, cx: &mut Cx) {
        match e {
            Event::Sms(all) => {
                self.msgs = all.iter().filter(|m| contacts::same(&m.num, &self.num)).cloned().collect();
                self.scroll = 0;
            }
            // a failure is said by bin/wtui.rs (also when this screen is not on top)
            Event::SmsSent(ok, _) => {
                self.sending = None;
                if *ok {
                    cx.mascot.react(crate::mascot::Ev::SmsSent);
                    cx.say("Sent");
                    cx.modem.send(Req::SmsList);
                }
            }
            _ => {}
        }
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        // back from the SIM choice: send on the SIM picked, or keep the text
        if let Some(text) = self.ask.take() {
            match super::simcards::take_pick() {
                Some(sim) => {
                    cx.modem.send(Req::SmsSendOn(sim, self.num.clone(), text));
                    cx.say("Sending...");
                }
                None => {
                    self.sending = None;
                    self.msgs.pop();
                    self.field.s = text;
                }
            }
        }
        // no answer from the modem in time: say so, and let the next one go
        if self.sending.is_some_and(|t| Instant::now() >= t) {
            self.sending = None;
            cx.say("Message not sent: no answer from the modem");
        }
        Nav::Stay
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::SoftR) if self.field.s.is_empty() => return Nav::Pop,
            Ev::Press(Key::SoftL) if self.field.s.is_empty() => return Nav::Push(Box::new(super::call::CallScreen::new(Some(self.num.clone())))),
            Ev::Press(Key::SoftL) | Ev::Press(Key::Call) if self.sending.is_none() && !self.field.s.trim().is_empty() => {
                let parts = crate::smspdu::count(&self.field.s).2 as u64;
                self.sending = Some(Instant::now() + Duration::from_secs(60 * parts.max(1) + 60));
                let text = std::mem::take(&mut self.field.s);
                set_draft(cx, &self.num, "");
                self.msgs.push(Sms { idx: 0, mine: true, num: self.num.clone(), date: String::new(), text: text.clone() });
                if super::simcards::must_ask(cx, cx.prefs.sim_sms) {
                    // "ask each time": sent from tick once a SIM is picked
                    self.ask = Some(text);
                    return Nav::Push(super::simcards::pick_page("Send with"));
                }
                cx.modem.send(Req::SmsSendOn(super::simcards::default_sim(cx, cx.prefs.sim_sms), self.num.clone(), text));
                cx.say("Sending...");
                return Nav::Stay;
            }
            Ev::Press(Key::Ok) => {
                // OK cycles the input mode like # does
                let _ = self.field.key(Ev::Press(Key::Hash));
                return Nav::Stay;
            }
            _ => {}
        }
        if let Some(k) = arrow(e) {
            match k {
                Key::Up => self.scroll += 2,
                Key::Down => self.scroll = (self.scroll - 2).max(0),
                _ => {}
            }
            return Nav::Stay;
        }
        let had = self.field.s.clone();
        self.field.key(e);
        if self.field.s != had {
            set_draft(cx, &self.num, &self.field.s);
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        // lay the bubbles out bottom-up (Rune's): theirs on the left on a
        // card with a hairline edge, mine on the right in the accent; the
        // corner by the sender is squared off
        let maxw = W * 3 / 4 - 16;
        let area_h = BODY_H - 44;
        // a message of mine without a date has not gone out (yet)
        let when = |m: &Sms| match (m.mine && m.date.is_empty(), self.sending.is_some()) {
            (true, true) => "sending\u{2026}".to_string(),
            (true, false) => "not sent".to_string(),
            _ => short_date(&m.date),
        };
        let mut items: Vec<(bool, Vec<String>, String, bool)> = self.msgs.iter().map(|m| (m.mine, ui::wrap_px(&R13, &m.text, maxw), when(m), crate::gfx::rtl(&m.text))).collect();
        items.reverse();
        let mut y = area_h + self.scroll * 10;
        let old = g.clip_local(0, 0, W, area_h + 2);
        for (mine, lines, date, rtl) in &items {
            let h = lines.len() as i32 * 16 + 10;
            y -= h + if date.is_empty() { 6 } else { 18 };
            if y + h < 0 {
                break;
            }
            let bw = lines.iter().map(|l| crate::gfx::tw(&R13, l)).max().unwrap_or(1) + 20;
            let x = if *mine { W - ui::GUTTER - bw } else { ui::GUTTER };
            let fg = if *mine { t.on_accent } else { t.ink };
            ui::msg_bubble(g, t, x, y, bw, h, *mine);
            for (i, l) in lines.iter().enumerate() {
                // an Arabic message: every line right-aligned
                g.tx_para(&R13, x + 10, bw - 20, y + 17 + 16 * i as i32, l, *rtl, fg);
            }
            if !date.is_empty() {
                if *mine {
                    let dc = if date == "not sent" { t.danger } else { t.dim };
                    g.tx_right(&R11, x + bw - 4, y + h + 12, date, dc);
                } else {
                    g.tx(&R11, x + 4, y + h + 12, date, t.dim);
                }
            }
        }
        g.restore_clip(old);
        if self.msgs.is_empty() {
            g.tx_center(&R13, W / 2, area_h / 2, "Say hello", t.dim);
        }
        // the reply box: a field ringed in the accent, with the count
        let by = BODY_H - 38;
        g.rr(ui::GUTTER, by, W - 2 * ui::GUTTER, 32, ui::R_CARD, t.accent, 255);
        g.rr(ui::GUTTER + 1, by + 1, W - 2 * ui::GUTTER - 2, 30, ui::R_CARD - 1, t.panel, 255);
        // GSM text: 160 (153 per part); Arabic (UCS-2): 70 (67 per part)
        let (n, lim, parts, _) = crate::smspdu::count(&self.field.s);
        let cnt = if parts > 1 { format!("{n}/{lim} \u{00B7}{parts}") } else { format!("{n}/{lim}") };
        let cw = g.tx_right(&R11, ui::CX1, by + 20, &cnt, t.dim);
        if self.field.s.is_empty() {
            g.tx(&R13, 26, by + 21, "Message", t.dim);
        }
        let cols = ((ui::CX1 - cw - 8 - 18) / 6).max(4) as usize;
        self.field.draw(g, t, 18, by + 12, cols, super::blink());
    }
}

// ---------------------------------------------------------------- new

pub struct NewTo {
    num: String,
    list: List,
    book: Vec<contacts::Contact>,
}

impl NewTo {
    pub fn new() -> Self {
        NewTo { num: String::new(), list: List::new(), book: Vec::new() }
    }
    fn shown(&self) -> Vec<&contacts::Contact> {
        let d = contacts::digits(&self.num);
        self.book.iter().filter(|c| d.is_empty() || contacts::digits(&c.num).contains(&d)).collect()
    }
}

impl Screen for NewTo {
    fn title(&self) -> String {
        "New message".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Next".into(), if self.num.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.book = contacts::load(cx);
        self.list.n = self.shown().len();
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Digit(d)) => self.num.push((b'0' + d) as char),
            Ev::Long(Key::Digit(0)) if self.num.ends_with('0') => {
                self.num.pop();
                self.num.push('+');
            }
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) => {
                if self.num.pop().is_none() {
                    return Nav::Pop;
                }
            }
            Ev::Press(Key::Ok) => {
                let pick = self.shown().get(self.list.sel).map(|c| c.num.clone());
                let to = if self.num.len() >= 6 || pick.is_none() { self.num.clone() } else { pick.unwrap() };
                if !to.is_empty() {
                    return Nav::Replace(Box::new(Chat::new(to)));
                }
            }
            _ => {}
        }
        self.list.n = self.shown().len();
        self.list.set(self.list.sel);
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        g.rr(ui::GUTTER, 6, W - 2 * ui::GUTTER, 34, 17, t.panel, 255);
        g.tx(&R11, 18, 27, "To", t.dim);
        let w = g.tx(&SB16, 42, 29, &self.num, t.ink);
        if super::blink() {
            g.fill(43 + w, 15, 2, 17, t.accent);
        }
        let shown = self.shown();
        if shown.is_empty() {
            g.tx_center(&R13, W / 2, 90, "Type the number", t.dim);
            return;
        }
        let names: Vec<(String, String)> = shown.iter().map(|c| (c.name.clone(), c.num.clone())).collect();
        self.list.draw(g, t, ui::GUTTER, 48, W - 2 * ui::GUTTER, BODY_H - 50, 34, |g, i, y, _| {
            ui::avatar(g, t, 14, y + 5, 24, &names[i].0);
            g.tx_fit(&M13, 46, y + 15, &names[i].0, W - 60, t.ink);
            g.tx_fit(&R11, 46, y + 28, &names[i].1, W - 60, t.dim);
        });
    }
}
