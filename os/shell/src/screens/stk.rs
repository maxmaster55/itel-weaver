//! SIM services: the SIM Toolkit menu the carrier puts on the SIM card
//! (balance, bundles, mobile money...). The SIM drives it page by page;
//! this screen only shows menus, text and input boxes and sends back what
//! the user picked.

use alloc::string::String;
use alloc::vec::Vec;

use wp_living::{palette as P, text, Framebuffer, W};

use crate::motion::Anim;
use crate::platform::{Key, Platform, StkPage, StkResponse};
use crate::ui::{self, Ctx, InputMode, List, Row, TextInput};
use crate::{Nav, Screen, Sys};

use crate::screens::SIM_GOLD as SIM;

pub struct Stk {
    slot: u8,
    page: Option<StkPage>,
    /// How many pages deep we are below the SIM's main menu.
    depth: u32,
    asked: bool,
    list: List,
    input: TextInput,
    enter: Anim,
}

impl Stk {
    pub fn new(slot: u8) -> Self {
        Stk {
            slot,
            page: None,
            depth: 0,
            asked: false,
            list: List::new(26),
            input: TextInput::new(InputMode::Digits),
            enter: Anim::snappy(0.0),
        }
    }

    fn show(&mut self, page: StkPage, p: &mut dyn Platform) {
        let page = if matches!(page, StkPage::End) {
            // The session ended: back to the SIM's main menu.
            self.depth = 0;
            p.stk_menu(self.slot).unwrap_or(StkPage::End)
        } else {
            page
        };
        if let StkPage::Input { digits_only, .. } = &page {
            self.input = TextInput::new(if *digits_only { InputMode::Digits } else { InputMode::Sentence });
        }
        self.list.sel = 0;
        self.enter.snap(-30.0);
        self.enter.to(0.0);
        self.page = Some(page);
    }

    fn answer(&mut self, r: StkResponse, p: &mut dyn Platform) {
        let back = matches!(r, StkResponse::Back);
        if back {
            self.depth = self.depth.saturating_sub(1);
        } else {
            self.depth += 1;
        }
        let next = p.stk_respond(self.slot, r);
        self.show(next, p);
    }
}

impl Screen for Stk {
    fn long(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        if matches!(self.page, Some(StkPage::Input { .. })) {
            self.input.long(k);
        }
        Nav::Stay
    }

    fn tick(&mut self, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        if !self.asked {
            self.asked = true;
            if let Some(m) = p.stk_menu(self.slot) {
                self.show(m, p);
            }
        }
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
        let Some(page) = self.page.clone() else {
            return if matches!(k, Key::SoftR | Key::End | Key::Ok) { Nav::Pop } else { Nav::Stay };
        };
        if k == Key::End {
            if self.depth > 0 {
                p.stk_respond(self.slot, StkResponse::Cancel);
            }
            return Nav::Pop;
        }
        match page {
            StkPage::Menu { items, .. } => {
                if self.list.key(k, items.len()) {
                    return Nav::Stay;
                }
                match k {
                    Key::Ok | Key::SoftL | Key::Right if !items.is_empty() => self.answer(StkResponse::Select(self.list.sel), p),
                    Key::Digit(d) if d >= 1 && (d as usize) <= items.len() => self.answer(StkResponse::Select(d as usize - 1), p),
                    Key::SoftR | Key::Left => {
                        if self.depth == 0 {
                            return Nav::Pop;
                        }
                        self.answer(StkResponse::Back, p);
                    }
                    _ => {}
                }
            }
            StkPage::Text { .. } => match k {
                Key::Ok | Key::SoftL => self.answer(StkResponse::Ok, p),
                Key::SoftR => self.answer(StkResponse::Back, p),
                _ => {}
            },
            StkPage::Input { min, max, .. } => {
                if self.input.text.chars().count() < max as usize && self.input.key(k, now) {
                    return Nav::Stay;
                }
                match k {
                    Key::Ok | Key::SoftL => {
                        if self.input.text.chars().count() < min as usize {
                            sys.say("Too short for the SIM.");
                        } else {
                            let t = core::mem::take(&mut self.input.text);
                            self.answer(StkResponse::Input(t), p);
                        }
                    }
                    Key::SoftR => {
                        if !self.input.backspace() {
                            self.answer(StkResponse::Back, p);
                        }
                    }
                    _ => {}
                }
            }
            StkPage::End => return Nav::Pop,
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        match &self.page {
            Some(StkPage::Menu { .. }) => ("Select", "", "Back"),
            Some(StkPage::Text { .. }) => ("OK", "", "Back"),
            Some(StkPage::Input { .. }) => ("Send", "", if self.input.text.is_empty() { "Back" } else { "Del" }),
            _ => ("", "", "Back"),
        }
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let dx = self.enter.at(cx.now, cx.policy) as i32;
        let mut moving = self.enter.active();
        // A gold SIM-card notch marks carrier pages.
        fb.rect(0, ui::BODY_Y, W as i32, 2, SIM);
        match &self.page {
            None => {
                ui::title(fb, ui::BODY_Y + 6, "SIM services", P::DIM);
                text::centred(fb, W as i32 / 2, 140, "This SIM has no services menu,", P::DIM);
                text::centred(fb, W as i32 / 2, 154, "or there is no modem in this build.", P::DIM);
            }
            Some(StkPage::Menu { title, items }) => {
                ui::title(fb, ui::BODY_Y + 6, if title.is_empty() { "SIM services" } else { title }, SIM);
                let rows: Vec<Row> = items.iter().map(|s| Row { title: s, sub: "", accent: SIM, right: "" }).collect();
                let y = ui::BODY_Y + 24 + dx.abs() / 3;
                moving |= self.list.draw(fb, cx, y, ui::BODY_H - 26, &rows);
            }
            Some(StkPage::Text { text: t }) => {
                ui::title(fb, ui::BODY_Y + 6, "SIM", SIM);
                let max = ((ui::BODY_Y + ui::BODY_H - 74) / text::line()).max(1) as usize;
                text::wrap(Some(fb), 14 + dx, 70, (212 / text::adv()) as usize, t, 0, max, P::INK);
            }
            Some(StkPage::Input { prompt, digits_only, max, .. }) => {
                ui::title(fb, ui::BODY_Y + 6, "SIM", SIM);
                let lines = ((156 - 70) / text::line()).max(1) as usize;
                text::wrap(Some(fb), 14 + dx, 70, (212 / text::adv()) as usize, prompt, 0, lines, P::INK);
                ui::field(fb, 12, 170, 216, &self.input, cx.now, SIM);
                let mut s = String::new();
                if !digits_only {
                    s.push_str(self.input.mode_label());
                    s.push_str("  ");
                }
                use core::fmt::Write;
                let _ = write!(s, "{}/{}", self.input.text.chars().count(), max);
                text::right(fb, 228, 196, &s, P::DIM);
                moving |= self.input.composing(cx.now);
            }
            Some(StkPage::End) => {}
        }
        moving
    }
}
