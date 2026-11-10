//! SIM PIN / PUK entry. Shown when the SIM asks for its PIN at start-up
//! (the radio stays off until it is entered). With `puk`, the SIM is
//! blocked: the PUK and a new PIN are asked for, one after the other.

use alloc::string::String;

use wp_living::{palette as P, text, Framebuffer, W};

use crate::platform::{Key, Platform};
use crate::ui::{self, Ctx};
use crate::{Nav, Screen, Sys};

pub struct SimPin {
    puk: bool,
    /// PUK entered, now asking for the new PIN.
    puk_value: Option<String>,
    digits: String,
    wrong: bool,
}

impl SimPin {
    pub fn new(puk: bool, wrong: bool) -> Self {
        SimPin { puk, puk_value: None, digits: String::new(), wrong }
    }

    fn prompt(&self) -> &'static str {
        match (self.puk, self.puk_value.is_some()) {
            (false, _) => "SIM PIN",
            (true, false) => "PUK code",
            (true, true) => "New SIM PIN",
        }
    }

    fn limits(&self) -> (usize, usize) {
        if self.puk && self.puk_value.is_none() { (8, 8) } else { (4, 8) }
    }
}

impl Screen for SimPin {
    fn is_sim_pin(&self) -> bool {
        true
    }

    fn owns_end(&self) -> bool {
        true
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        let (min, max) = self.limits();
        match k {
            Key::Digit(d) if self.digits.len() < max => {
                self.digits.push((b'0' + d) as char);
                Nav::Stay
            }
            Key::SoftR => {
                if self.digits.pop().is_none() {
                    sys.say("No calls or messages until the SIM PIN is entered.");
                    return Nav::Pop;
                }
                Nav::Stay
            }
            Key::Ok | Key::SoftL => {
                if self.digits.len() < min {
                    sys.say(if min == 8 { "The PUK has 8 digits." } else { "4 to 8 digits, please." });
                    return Nav::Stay;
                }
                if self.puk && self.puk_value.is_none() {
                    self.puk_value = Some(core::mem::take(&mut self.digits));
                    return Nav::Stay;
                }
                let ok = match self.puk_value.take() {
                    Some(puk) => p.submit_sim_pin(&puk, Some(&self.digits)),
                    None => p.submit_sim_pin(&self.digits, None),
                };
                self.digits.clear();
                if ok {
                    sys.say("Checking...");
                    self.wrong = false;
                } else {
                    sys.say("Not in this build: no SIM access.");
                }
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("OK", "", if self.digits.is_empty() { "Later" } else { "Del" })
    }

    fn draw(&mut self, fb: &mut Framebuffer, _cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, self.prompt(), P::DIM);
        if self.wrong {
            text::centred(fb, W as i32 / 2, 70, "Wrong code, try again", P::decide());
        }
        let stars: String = self.digits.chars().map(|_| '*').collect();
        fb.rect(40, 110, W as i32 - 80, 36, ui::SURFACE);
        text::centred(fb, W as i32 / 2, 120, &stars, P::INK);
        let hint = if self.puk { "the SIM is blocked" } else { "the SIM is locked" };
        text::centred(fb, W as i32 / 2, 170, hint, P::DIM);
        false
    }
}
