//! Contacts: a list with type-to-jump, a detail card (call / message),
//! and a two-field editor for new contacts.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use wp_living::{glyph, palette as P, text, Framebuffer, W};

use crate::motion::Anim;
use crate::platform::{Contact, Key, Platform};
use crate::screens::{dialer, messages};
use crate::ui::{self, Ctx, InputMode, List, Row, TextInput};
use crate::{Nav, Screen, Sys};

pub struct Contacts {
    all: Option<Vec<Contact>>,
    list: List,
}

impl Default for Contacts {
    fn default() -> Self {
        Self::new()
    }
}

impl Contacts {
    pub fn new() -> Self {
        Contacts { all: None, list: List::new(30) }
    }
}

impl Screen for Contacts {
    fn uses_call(&self) -> bool {
        true
    }

    fn tick(&mut self, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        if self.all.is_none() {
            let mut v = p.contacts();
            v.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
            self.all = Some(v);
        }
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        let all = self.all.as_ref().map(|v| v.as_slice()).unwrap_or(&[]);
        if self.list.key(k, all.len()) {
            return Nav::Stay;
        }
        let sel = all.get(self.list.sel).cloned();
        match k {
            // A digit jumps to the first name starting with one of its letters.
            Key::Digit(d) if (2..=9).contains(&d) => {
                let letters = ["", "", "abc", "def", "ghi", "jkl", "mno", "pqrs", "tuv", "wxyz"][d as usize];
                if let Some(i) = all.iter().position(|c| {
                    c.name.chars().next().map(|f| letters.contains(f.to_ascii_lowercase())).unwrap_or(false)
                }) {
                    self.list.sel = i;
                }
                Nav::Stay
            }
            Key::Ok => match sel {
                Some(c) => Nav::Push(Box::new(Detail::new(c))),
                None => Nav::Stay,
            },
            Key::Call => {
                if let Some(c) = sel {
                    if dialer::place_call(&c.number, sys, p) {
                        return Nav::Push(Box::new(crate::screens::incall::InCall::outgoing(c.number.clone(), Some(c.name.clone()))));
                    }
                }
                Nav::Stay
            }
            Key::SoftL => {
                self.all = None; // reload when we come back
                Nav::Push(Box::new(NewContact::new()))
            }
            Key::SoftR | Key::End => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("New", "Open", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "Contacts", P::DIM);
        let Some(all) = &self.all else { return true };
        if all.is_empty() {
            text::centred(fb, W as i32 / 2, 140, "no contacts", P::DIM);
            text::centred(fb, W as i32 / 2, 156, "New adds one", P::DIM);
            return false;
        }
        let rows: Vec<Row> = all
            .iter()
            .map(|c| Row { title: &c.name, sub: &c.number, accent: P::ok(), right: if c.is_sim { "SIM" } else { "" } })
            .collect();
        self.list.draw(fb, cx, ui::BODY_Y + 24, ui::BODY_H - 26, &rows)
    }
}

/// One contact: initials badge, number, and actions.
pub struct Detail {
    c: Contact,
    rise: Anim,
}

impl Detail {
    pub fn new(c: Contact) -> Self {
        let mut rise = Anim::new(1.0, 0.5, 0.2);
        rise.to(0.0);
        Detail { c, rise }
    }
}

impl Screen for Detail {
    fn uses_call(&self) -> bool {
        true
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::Call | Key::Ok | Key::SoftL => {
                if dialer::place_call(&self.c.number, sys, p) {
                    return Nav::Push(Box::new(crate::screens::incall::InCall::outgoing(self.c.number.clone(), Some(self.c.name.clone()))));
                }
                Nav::Stay
            }
            Key::Right | Key::Down => Nav::Push(Box::new(messages::Compose::new(&self.c.number))),
            Key::SoftR | Key::End => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Call", "Message >", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let r = self.rise.at(cx.now, cx.policy);
        let dy = (r * 40.0) as i32;
        let initials: String = self
            .c
            .name
            .split(' ')
            .filter_map(|w| w.chars().next())
            .take(2)
            .collect::<String>()
            .to_ascii_uppercase();
        // Badge: a 12x9-cell block with the initials cut out.
        let (bx, by) = (14, 7 + dy / 6);
        for cy in by..by + 9 {
            for cxl in bx..bx + 12 {
                fb.rect(cxl * 6, cy * 6, 5, 5, P::scale(P::ok(), 0.28));
            }
        }
        let iw = glyph::advance(1, &initials);
        glyph::text(fb, bx + (12 - iw) / 2, by + 2, 1, &initials, P::INK);
        text::centred(fb, W as i32 / 2, 130 + dy, &self.c.name, P::INK);
        text::centred(fb, W as i32 / 2, 148 + dy, &self.c.number, P::DIM);
        if self.c.is_sim {
            text::centred(fb, W as i32 / 2, 166 + dy, "SIM contact", P::accent());
        }
        text::centred(fb, W as i32 / 2, 200 + dy, "Call key: call", P::DIM);
        text::centred(fb, W as i32 / 2, 216 + dy, "Right: message", P::DIM);
        self.rise.active()
    }
}

/// Name, then number, typed on the keypad.
pub struct NewContact {
    name: TextInput,
    number: TextInput,
    on_number: bool,
}

impl Default for NewContact {
    fn default() -> Self {
        Self::new()
    }
}

impl NewContact {
    pub fn new() -> Self {
        NewContact {
            name: TextInput::new(InputMode::Sentence),
            number: TextInput::new(InputMode::Digits),
            on_number: false,
        }
    }
}

impl Screen for NewContact {
    fn long(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        let f = if self.on_number { &mut self.number } else { &mut self.name };
        f.long(k);
        Nav::Stay
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
        let field = if self.on_number { &mut self.number } else { &mut self.name };
        if field.key(k, now) {
            return Nav::Stay;
        }
        match k {
            Key::Up | Key::Down => self.on_number = !self.on_number,
            Key::SoftR => {
                if !field.backspace() {
                    return Nav::Pop;
                }
            }
            Key::SoftL | Key::Ok => {
                if self.name.text.trim().is_empty() || self.number.text.is_empty() {
                    sys.say("Name and number, please.");
                } else {
                    let c = Contact { name: String::from(self.name.text.trim()), number: self.number.text.clone(), is_sim: false };
                    if p.save_contact(&c) {
                        sys.say("Saved.");
                    } else {
                        sys.say("This build cannot save contacts yet.");
                    }
                    return Nav::Pop;
                }
            }
            Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Save", "", "Del")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "New contact", P::DIM);
        let lh = text::line();
        text::draw(fb, 12, 54, "Name", P::DIM);
        ui::field(fb, 12, 56 + lh, 216, &self.name, cx.now, if self.on_number { ui::SEAM } else { P::accent() });
        let y2 = 56 + 2 * lh + 18;
        text::draw(fb, 12, y2, "Number", P::DIM);
        ui::field(fb, 12, y2 + 2 + lh, 216, &self.number, cx.now, if self.on_number { P::accent() } else { ui::SEAM });
        let y3 = y2 + 2 * lh + 22;
        text::draw(fb, 12, y3, "Up/Down: switch field", P::DIM);
        text::draw(fb, 12, y3 + lh, "#: abc / ABC / 123", P::DIM);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contacts_sim_badge() {
        let sim_c = Contact { name: "SIM Person".into(), number: "123".into(), is_sim: true };
        let phone_c = Contact { name: "Phone Person".into(), number: "456".into(), is_sim: false };
        let row_sim = Row { title: &sim_c.name, sub: &sim_c.number, accent: P::ok(), right: if sim_c.is_sim { "SIM" } else { "" } };
        let row_phone = Row { title: &phone_c.name, sub: &phone_c.number, accent: P::ok(), right: if phone_c.is_sim { "SIM" } else { "" } };
        assert_eq!(row_sim.right, "SIM");
        assert_eq!(row_phone.right, "");
    }
}
