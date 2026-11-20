//! Call history: newest first, missed calls marked, Call to call back.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use wp_living::{palette as P, text, Framebuffer, W};

use crate::platform::{CallEntry, CallKind, Contact, Key, Platform};
use crate::screens::{dialer, messages, GREEN, RED};
use crate::ui::{self, Ctx, List, Row};
use crate::{Nav, Screen, Sys};

pub struct Calls {
    log: Option<Vec<CallEntry>>,
    names: Vec<Contact>,
    list: List,
    now_min: u32,
}

impl Default for Calls {
    fn default() -> Self {
        Self::new()
    }
}

impl Calls {
    pub fn new() -> Self {
        Calls { log: None, names: Vec::new(), list: List::new(30), now_min: 0 }
    }

}

fn ago(now_min: u32, then: u32) -> String {
    let d = now_min.saturating_sub(then);
    let mut s = String::new();
    let _ = match d {
        0 => write!(s, "just now"),
        1..=59 => write!(s, "{} min ago", d),
        60..=1439 => write!(s, "{} h ago", d / 60),
        _ => write!(s, "{} d ago", d / 1440),
    };
    s
}

impl Screen for Calls {
    fn uses_call(&self) -> bool {
        true
    }

    fn tick(&mut self, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        if self.log.is_none() {
            let mut l = p.call_log();
            l.sort_by(|a, b| b.when_min.cmp(&a.when_min));
            self.now_min = crate::platform::epoch_min(&p.wall());
            self.log = Some(l);
            self.names = p.contacts();
        }
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        let n = self.log.as_ref().map_or(0, |l| l.len());
        if self.list.key(k, n) {
            return Nav::Stay;
        }
        let sel = self.log.as_ref().and_then(|l| l.get(self.list.sel)).map(|e| e.number.clone());
        match k {
            Key::Call | Key::Ok | Key::SoftL => {
                if let Some(num) = sel {
                    let name = self.names.iter().find(|c| c.number == num).map(|c| c.name.clone());
                    if dialer::place_call(&num, sys, p) {
                        return Nav::Push(Box::new(crate::screens::incall::InCall::outgoing(num, name)));
                    }
                }
                Nav::Stay
            }
            Key::Right => match sel {
                Some(num) => Nav::Push(Box::new(messages::Compose::new(&num))),
                None => Nav::Stay,
            },
            Key::SoftR | Key::End => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Call", "", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::TITLE_Y, "Calls", P::WIRE_REST);
        let Some(log) = &self.log else { return true };
        if log.is_empty() {
            text::centred(fb, W as i32 / 2, 140, "no calls yet", P::DIM);
            return false;
        }
        let subs: Vec<String> = log
            .iter()
            .map(|e| {
                let mut s = String::from(match e.kind {
                    CallKind::Incoming => "in  ",
                    CallKind::Outgoing => "out ",
                    CallKind::Missed => "missed ",
                });
                s.push_str(&ago(self.now_min, e.when_min));
                s
            })
            .collect();
        let rights: Vec<String> = log
            .iter()
            .map(|e| if e.kind == CallKind::Missed { String::new() } else { ui::format_duration(e.secs) })
            .collect();
        let titles: Vec<String> = log
            .iter()
            .map(|e| {
                let n = self.names.iter().find(|c| c.number == e.number);
                n.map_or_else(|| e.number.clone(), |c| c.name.clone())
            })
            .collect();
        let rows: Vec<Row> = log
            .iter()
            .enumerate()
            .map(|(i, e)| Row {
                title: &titles[i],
                sub: &subs[i],
                accent: match e.kind {
                    CallKind::Missed => RED,
                    CallKind::Incoming => P::COLD,
                    CallKind::Outgoing => GREEN,
                },
                right: &rights[i],
            })
            .collect();
        self.list.draw(fb, cx, ui::BODY_Y + 24, ui::BODY_H - 26, &rows)
    }
}
