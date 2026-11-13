//! The dialer: digits appear as cells that settle into place, a matching
//! contact shows under the number, Call dials.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use wp_living::{glyph, palette as P, text, Framebuffer, W};

use crate::motion::Anim;
use crate::platform::{Contact, Key, Platform};
use crate::ui::{self, Ctx};
use crate::{Nav, Screen, Sys};

pub struct Dialer {
    number: String,
    typed_ms: u32,
    shake: Anim,
    contacts: Option<Vec<Contact>>,
}

impl Default for Dialer {
    fn default() -> Self {
        Self::new()
    }
}

impl Dialer {
    pub fn new() -> Self {
        Dialer { number: String::new(), typed_ms: 0, shake: Anim::new(0.0, 0.35, 0.5), contacts: None }
    }

    pub fn with_digit(d: u8) -> Self {
        let mut s = Self::new();
        s.number.push((b'0' + d) as char);
        s
    }

    pub fn with_number(n: &str) -> Self {
        let mut s = Self::new();
        s.number.push_str(n);
        s
    }
}

/// Place a call or explain why not. Shared by every screen with a Call key.
pub fn place_call(number: &str, sys: &mut Sys, p: &mut dyn Platform) -> bool {
    if number.is_empty() {
        return false;
    }
    if p.dial(number) {
        // The in-call screen shows the number; no toast to outlive it.
        true
    } else {
        // A build that reports call state has a modem: the call itself failed.
        sys.say(if p.call_phase().is_some() {
            "Could not call. Check the SIM and the signal."
        } else {
            "Calling needs the modem build (MOCOR). This build has no modem."
        });
        false
    }
}

impl Screen for Dialer {
    fn long(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::Digit(0) if self.number.ends_with('0') => {
                self.number.pop();
                self.number.push('+');
            }
            Key::SoftR => self.number.clear(),
            _ => {}
        }
        Nav::Stay
    }

    fn uses_call(&self) -> bool {
        true
    }

    fn tick(&mut self, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        if self.contacts.is_none() {
            self.contacts = Some(p.contacts());
        }
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
        match k {
            Key::Digit(d) => {
                if self.number.len() < 20 {
                    self.number.push((b'0' + d) as char);
                    self.typed_ms = now;
                }
            }
            Key::Star => self.number.push(if self.number.is_empty() { '+' } else { '*' }),
            Key::Hash => self.number.push('#'),
            Key::Call | Key::Ok | Key::SoftL => {
                if !self.number.is_empty() && place_call(&self.number, sys, p) {
                    let name = self.contacts.as_ref().and_then(|cs| {
                        cs.iter().find(|c| c.number.ends_with(&self.number) || self.number.ends_with(&c.number)).map(|c| c.name.clone())
                    });
                    return Nav::Push(Box::new(crate::screens::incall::InCall::outgoing(self.number.clone(), name)));
                } else {
                    self.shake.kick(40.0);
                }
            }
            Key::SoftR => {
                if self.number.pop().is_none() {
                    return Nav::Pop;
                }
            }
            Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Call", "", if self.number.is_empty() { "Back" } else { "Delete" })
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let shake = self.shake.at(cx.now, cx.policy);
        ui::title(fb, ui::BODY_Y + 8, "Phone", P::DIM);
        // Number in cells; scale 2 while short, scale 1 when long.
        let n = self.number.as_str();
        let s = if glyph::advance(2, n) <= 38 { 2 } else { 1 };
        let row = if s == 2 { 9 } else { 11 };
        let x0 = (40 - glyph::advance(s, n)).max(0) / 2;
        let just = cx.now.wrapping_sub(self.typed_ms) < 250;
        // Draw all but the last digit plainly, the last one bright while new.
        let shown: String = n.chars().collect();
        glyph::text(fb, x0 + shake as i32 / 6, row, s, &shown, P::INK);
        if just && !n.is_empty() {
            let last = &n[n.len() - 1..];
            let lx = x0 + glyph::advance(s, &n[..n.len() - 1]) + if n.len() > 1 { s } else { 0 };
            glyph::text(fb, lx, row, s, last, P::accent_hot());
        }
        if n.is_empty() {
            text::centred(fb, W as i32 / 2, 80, "type a number", P::DIM);
        }
        // Who is this?
        if let Some(cs) = &self.contacts {
            if let Some(c) = cs.iter().find(|c| !n.is_empty() && c.number.ends_with(n) && n.len() >= 3) {
                text::centred(fb, W as i32 / 2, 140, &c.name, P::ok());
            }
        }
        // A keypad hint at the bottom.
        let y = 190;
        for (i, row) in ["1 2 3", "4 5 6", "7 8 9", "* 0 #"].iter().enumerate() {
            text::centred(fb, W as i32 / 2, y + i as i32 * 16, row, ui::SEAM);
        }
        just || self.shake.active()
    }
}
