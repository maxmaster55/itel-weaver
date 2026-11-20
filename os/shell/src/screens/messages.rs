//! Compose and send an SMS with multi-tap entry.

use wp_living::{palette as P, text, Framebuffer, W};

use crate::platform::{Key, Platform};
use crate::ui::{self, Ctx, InputMode, TextInput};
use crate::{Nav, Screen, Sys};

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
                    sys.say("Sent.");
                    return Nav::Pop;
                } else {
                    sys.say("SMS needs the modem build (MOCOR). This build has no modem.");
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
        ui::title(fb, ui::TITLE_Y, "Message", P::WIRE_REST);
        text::draw(fb, 12, 50, "To", P::DIM);
        ui::field(fb, 12, 64, 216, &self.to, cx.now, if self.on_body { ui::SEAM } else { P::COLD });
        // The body box grows with the text.
        let y = 100;
        let h = 150;
        fb.rect(12, y, 216, h, ui::SURFACE);
        fb.rect(12, y + h - 1, 216, 1, if self.on_body { P::COLD } else { ui::SEAM });
        let lines = text::wrap(None, 0, 0, 34, &self.body.text, 0, 999, P::INK);
        let skip = lines.saturating_sub(11);
        text::wrap(Some(fb), 18, y + 6, 34, &self.body.text, skip, 11, P::INK);
        let mut n = alloc::string::String::new();
        let _ = core::fmt::write(&mut n, format_args!("{}/160  {}", self.body.text.len(), self.body.mode_label()));
        text::right(fb, W as i32 - 12, y + h + 4, &n, P::DIM);
        true
    }
}
