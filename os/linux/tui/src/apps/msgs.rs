//! Messages: threads by number, a chat view with the reply typed in
//! multi-tap below it, and a new-message screen.

use super::{arrow, contacts, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::modem::{Event, Req, Sms};
use crate::t9::Mode;
use crate::ui::{self, List, BODY_H, ROW};

struct Thread {
    num: String,
    name: Option<String>,
    last: String,
    date: String,
    n: usize,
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
                    }),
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
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &format!("inbox {}", self.th.len()));
        if self.th.is_empty() {
            g.text(12, 22, if self.loading { "reading the SIM..." } else { "no messages" }, t.dim);
            return;
        }
        let th = &self.th;
        self.list.draw(g, t, 4, 12, W - 10, BODY_H - 20, ROW + 14, |g, i, y, sel| {
            let m = &th[i];
            g.icon(8, y + 7, &ICON_MESSAGE, if sel { t.accent } else { t.dim });
            g.text_fit(28, y + 3, m.name.as_deref().unwrap_or(&m.num), 22, t.ink);
            g.text_right(W - 12, y + 3, &short_date(&m.date), t.dim);
            let last: String = m.last.replace('\n', " ");
            g.text_fit(28, y + 15, &last, 28, t.dim);
            if m.n > 1 {
                g.text_right(W - 12, y + 15, &m.n.to_string(), t.accent_soft);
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
    sending: bool,
}

impl Chat {
    pub fn new(num: String) -> Self {
        Chat { num, name: None, msgs: Vec::new(), field: Field::new(Mode::Lower, 160), scroll: 0, sending: false }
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
        cx.modem.send(Req::SmsList);
    }
    fn event(&mut self, e: &Event, cx: &mut Cx) {
        match e {
            Event::Sms(all) => {
                self.msgs = all.iter().filter(|m| contacts::same(&m.num, &self.num)).cloned().collect();
                self.scroll = 0;
            }
            Event::SmsSent(ok, err) => {
                self.sending = false;
                if *ok {
                    cx.say("Sent");
                    cx.modem.send(Req::SmsList);
                } else {
                    cx.say(format!("Not sent: {err}"));
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::SoftR) if self.field.s.is_empty() => return Nav::Pop,
            Ev::Press(Key::SoftL) if self.field.s.is_empty() => return Nav::Push(Box::new(super::call::CallScreen::new(Some(self.num.clone())))),
            Ev::Press(Key::SoftL) | Ev::Press(Key::Call) if !self.sending && !self.field.s.trim().is_empty() => {
                self.sending = true;
                let text = std::mem::take(&mut self.field.s);
                self.msgs.push(Sms { idx: 0, mine: true, num: self.num.clone(), date: String::new(), text: text.clone() });
                cx.modem.send(Req::SmsSend(self.num.clone(), text));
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
        self.field.key(e);
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let cols = 26usize;
        // lay the bubbles out bottom-up
        let area_h = BODY_H - 44;
        let mut items: Vec<(bool, Vec<String>, String)> = self.msgs.iter().map(|m| (m.mine, wrap(&m.text, cols), short_date(&m.date))).collect();
        items.reverse();
        let mut y = area_h + self.scroll * 10;
        let old = g.clip_local(0, 0, W, area_h + 2);
        for (mine, lines, date) in &items {
            let h = lines.len() as i32 * 10 + 8;
            y -= h + 6;
            if y + h < 0 {
                break;
            }
            let bw = lines.iter().map(|l| l.chars().count()).max().unwrap_or(1).max(date.len()) as i32 * 6 + 10;
            let x = if *mine { W - 6 - bw } else { 6 };
            g.rfill(x, y, bw, h, if *mine { t.sel } else { t.panel });
            g.rbox(x, y, bw, h, if *mine { t.accent_soft } else { t.line });
            for (i, l) in lines.iter().enumerate() {
                g.text(x + 5, y + 4 + 10 * i as i32, l, t.ink);
            }
            if !date.is_empty() {
                g.text_right(x + bw - 4, y - 9, date, t.faint);
            }
        }
        g.restore_clip(old);
        if self.msgs.is_empty() {
            g.text_center(W / 2, area_h / 2, "no messages yet", t.dim);
        }
        // the reply box
        let by = BODY_H - 36;
        ui::panel(g, t, 2, by, W - 4, 32, &format!("reply {}/160", self.field.s.chars().count()));
        self.field.draw(g, t, 10, by + 12, 36, super::blink());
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
        ui::panel(g, t, 2, 6, W - 4, 32, "to");
        g.text_big(10, 15, &self.num, t.ink);
        if super::blink() {
            g.fill(10 + 8 * self.num.len() as i32, 15, 2, 16, t.accent);
        }
        let shown = self.shown();
        ui::panel(g, t, 2, 48, W - 4, BODY_H - 50, "contacts");
        if shown.is_empty() {
            g.text(12, 62, "type the number", t.dim);
            return;
        }
        let names: Vec<(String, String)> = shown.iter().map(|c| (c.name.clone(), c.num.clone())).collect();
        self.list.draw(g, t, 4, 54, W - 10, BODY_H - 60, ROW + 2, |g, i, y, _| {
            g.text_fit(10, y + 3, &names[i].0, 18, t.ink);
            g.text_right(W - 12, y + 3, &names[i].1, t.dim);
        });
    }
}
