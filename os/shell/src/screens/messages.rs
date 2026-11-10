//! Messages: the inbox (newest first, OK reads, Right replies, New
//! composes) and composing an SMS with multi-tap entry.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use wp_living::{palette as P, text, Framebuffer, W};

use crate::platform::{Contact, Key, Platform, SmsMessage};
use crate::ui::{self, Ctx, InputMode, List, Row, TextInput};
use crate::{Nav, Screen, Sys};

pub struct Inbox {
    msgs: Option<Vec<SmsMessage>>,
    names: Vec<Contact>,
    list: List,
    seen: usize,
}

impl Default for Inbox {
    fn default() -> Self {
        Self::new()
    }
}

impl Inbox {
    pub fn new() -> Self {
        Inbox { msgs: None, names: Vec::new(), list: List::new(30), seen: usize::MAX }
    }

    fn name_of(&self, number: &str) -> String {
        self.names.iter().find(|c| c.number == number).map_or_else(|| String::from(number), |c| c.name.clone())
    }
}

impl Screen for Inbox {
    fn tick(&mut self, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        // Reload when a message arrives while the inbox is open.
        let mut m = p.messages();
        if self.msgs.is_none() || m.len() != self.seen {
            self.seen = m.len();
            m.reverse();
            self.msgs = Some(m);
            self.names = p.contacts();
        }
    }

    fn key(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        let n = self.msgs.as_ref().map_or(0, |l| l.len());
        if self.list.key(k, n) {
            return Nav::Stay;
        }
        let sel = self.msgs.as_ref().and_then(|l| l.get(self.list.sel)).cloned();
        match k {
            Key::Ok => match sel {
                Some(m) => {
                    let title = self.name_of(&m.from);
                    Nav::Push(Box::new(crate::screens::reader::Reader::new(&title, m.text.as_bytes())))
                }
                None => Nav::Stay,
            },
            Key::Right => match sel {
                Some(m) => Nav::Push(Box::new(Compose::new(&m.from))),
                None => Nav::Stay,
            },
            Key::SoftL => Nav::Push(Box::new(Compose::new(""))),
            Key::SoftR | Key::End => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("New", "Read", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "Messages", P::DIM);
        let Some(msgs) = &self.msgs else { return true };
        if msgs.is_empty() {
            text::centred(fb, W as i32 / 2, 140, "no messages yet", P::DIM);
            text::centred(fb, W as i32 / 2, 160, "New writes one", P::DIM);
            return false;
        }
        let titles: Vec<String> = msgs.iter().map(|m| self.name_of(&m.from)).collect();
        let subs: Vec<String> = msgs
            .iter()
            .map(|m| m.text.chars().map(|c| if c == '\n' { ' ' } else { c }).take(30).collect())
            .collect();
        let rows: Vec<Row> = msgs
            .iter()
            .enumerate()
            .map(|(i, _)| Row { title: &titles[i], sub: &subs[i], accent: P::accent(), right: "" })
            .collect();
        self.list.draw(fb, cx, ui::BODY_Y + 24, ui::BODY_H - 26, &rows)
    }
}

pub struct Compose {
    to: TextInput,
    body: TextInput,
    on_body: bool,
}

impl Compose {
    pub fn new(to: &str) -> Self {
        Compose {
            to: TextInput::with(to, InputMode::Digits),
            body: TextInput::new(InputMode::Sentence),
            on_body: !to.is_empty(),
        }
    }
}

impl Screen for Compose {
    fn long(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        let f = if self.on_body { &mut self.body } else { &mut self.to };
        f.long(k);
        Nav::Stay
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
        let f = if self.on_body { &mut self.body } else { &mut self.to };
        if f.key(k, now) {
            return Nav::Stay;
        }
        match k {
            Key::Up | Key::Down => self.on_body = !self.on_body,
            Key::SoftR => {
                if !f.backspace() {
                    return Nav::Pop;
                }
            }
            Key::SoftL => {
                if self.to.text.is_empty() || self.body.text.is_empty() {
                    sys.say("A number and a message, please.");
                } else if p.send_sms(&self.to.text, &self.body.text) {
                    sys.say("Sending...");
                    return Nav::Pop;
                } else {
                    sys.say("Message not sent: no network or no SMS in this build.");
                }
            }
            Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Send", "", "Del")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "Message", P::DIM);
        text::draw(fb, 12, 46, "To", P::DIM);
        ui::field(fb, 12, 48 + text::line(), 216, &self.to, cx.now, if self.on_body { ui::SEAM } else { P::accent() });
        // The body box grows with the text.
        let y = 56 + 2 * text::line() + 8;
        let h = 254 - y;
        let shown = ((h - 12) / text::line()).max(1) as usize;
        fb.rect(12, y, 216, h, ui::SURFACE);
        fb.rect(12, y + h - 1, 216, 1, if self.on_body { P::accent() } else { ui::SEAM });
        let lines = text::wrap(None, 18, 0, (204 / text::adv()) as usize, &self.body.text, 0, 999, P::INK);
        let skip = lines.saturating_sub(shown);
        text::wrap(Some(fb), 18, y + 6, (204 / text::adv()) as usize, &self.body.text, skip, shown, P::INK);
        let mut n = alloc::string::String::new();
        let _ = core::fmt::write(&mut n, format_args!("{}/160  {}", self.body.text.len(), self.body.mode_label()));
        text::right(fb, W as i32 - 12, y + h + 4, &n, P::DIM);
        true
    }
}
