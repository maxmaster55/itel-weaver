//! The agent. Violet is the agent's colour and only the agent's.
//!
//! A core of violet cells orbits while it listens. The question is typed
//! with multi-tap; sending needs a network link, which this build does not
//! have yet, and the screen says so plainly. Apps are built by the agent
//! on the itel hub (`/build`, by voice) and installed from the SD card;
//! `*` here opens Apps.

use alloc::string::String;

use wp_living::cells::{cell_sized, COLS};
use wp_living::{palette as P, text, unit, Framebuffer, W};

use crate::motion::{Anim, Policy};
use crate::platform::{Key, Platform};
use crate::ui::{self, Ctx, InputMode, TextInput};
use crate::{Nav, Screen, Sys};

pub struct Agent {
    q: TextInput,
    excite: Anim,
    answer: Option<String>,
}

impl Default for Agent {
    fn default() -> Self {
        Self::new()
    }
}

impl Agent {
    pub fn new() -> Self {
        Agent { q: TextInput::new(InputMode::Sentence), excite: Anim::new(0.0, 0.6, 0.3), answer: None }
    }
}

impl Screen for Agent {
    fn long(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        self.q.long(k);
        Nav::Stay
    }

    fn key(&mut self, k: Key, sys: &mut Sys, _p: &mut dyn Platform, now: u32) -> Nav {
        if k == Key::Star && self.q.text.is_empty() {
            return Nav::Push(alloc::boxed::Box::new(super::apps::AppList::new()));
        }
        if self.q.key(k, now) {
            self.excite.kick(3.0);
            return Nav::Stay;
        }
        match k {
            Key::SoftL | Key::Ok => {
                if self.q.text.is_empty() {
                    sys.say("Type a question first.");
                } else {
                    self.excite.kick(12.0);
                    self.answer = Some(String::from(
                        "No internet in this build yet. To have the agent build an app, say it at \
                         itel-hub.onrender.com/build, then put the file in the SD card's apps folder. \
                         Press * for Apps.",
                    ));
                }
            }
            Key::SoftR => {
                if !self.q.backspace() {
                    return Nav::Pop;
                }
            }
            Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Ask", "", if self.q.text.is_empty() { "Back" } else { "Del" })
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let e = self.excite.at(cx.now, cx.policy);
        self.excite.to(0.0);
        let t = cx.now as f32 / 1000.0;
        let (ccx, ccy) = (COLS as f32 / 2.0 - 0.5, 13.0);
        // Orbiting motes around a breathing core.
        let n = if cx.policy == Policy::Full { 22 } else { 10 };
        for i in 0..n {
            let r = 3.5 + unit(i * 3) * 5.0 + e * 0.15;
            let speed = 0.6 + unit(i * 7) * 0.9;
            let a = unit(i * 11) * 6.283 + t * speed * if i % 2 == 0 { 1.0 } else { -1.0 };
            let x = ccx + libm::cosf(a) * r;
            let y = ccy + libm::sinf(a) * r * 0.8;
            let c = P::mix(P::agent(), P::DORMANT, (r - 3.5) / 7.0);
            cell_sized(fb, x, y, 3, c);
        }
        let pulse = libm::sinf(t * 2.2) * 0.5 + 0.5;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let core = dx == 0 && dy == 0;
                let c = if core { P::agent_core() } else { P::mix(P::agent(), P::agent_core(), pulse * 0.4) };
                cell_sized(fb, ccx + dx as f32, ccy + dy as f32, 5, c);
            }
        }
        fb.add((ccx * 6.0) as i32 - 14, (ccy * 6.0) as i32 - 14, 34, 34, P::agent(), (25.0 + pulse * 25.0 + e * 4.0).min(120.0) as u32);

        text::centred(fb, W as i32 / 2, 140, "Ask the agent", P::agent());
        ui::field(fb, 12, 166, 216, &self.q, cx.now, P::agent());
        if let Some(a) = &self.answer {
            text::wrap(Some(fb), 14, 200, 35, a, 0, 6, P::DIM);
        }
        true
    }
}
