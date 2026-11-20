//! Settings > Operating system: switch the phone to the stock OS.
//!
//! The UserImg holds both systems (docs/boot-flash-recovery.md): the stock phone, unchanged, and
//! the launcher that hands the phone to Linux. Nothing is written to flash
//! here. The launcher reads one choice file on the card at power-on:
//! present = stay in stock. In stock, dialling *#932837# ("WEAVER") deletes
//! it and restarts into WeaverOS. Taking out the card, or holding 1 while the
//! phone starts, also gives WeaverOS.

use crate::app::{Cx, Nav, Screen};
use crate::gfx::assets::{M11, R11, R13};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::ui;

/// The launcher's choice file (os/userimg/src/launch.c: E:\.weaveros\boot-stock).
pub const CHOICE_FILE: &str = "/sdcard/.weaveros/boot-stock";
/// What to dial in the stock OS to come back.
pub const BACK_CODE: &str = "*#932837#";

pub struct OsSelect {
    armed: bool,
}

impl OsSelect {
    pub fn new() -> Self {
        OsSelect { armed: false }
    }
}

/// Write the choice file and restart. Ok(()) once the restart is under way.
pub fn switch_to_stock(cx: &mut Cx) -> Result<(), String> {
    if cx.host {
        return Err("(PC test) would restart into the stock OS".into());
    }
    if !std::path::Path::new("/sdcard/.weaveros").is_dir() {
        return Err("No SD card: the choice is kept on the card".into());
    }
    std::fs::write(CHOICE_FILE, b"stock\n").map_err(|e| format!("Not switched: {e}"))?;
    super::power::restart();
    Ok(())
}

const LINES: [&str; 7] = [
    "The stock OS is the phone's original",
    "system: its own calls, SMS and menus.",
    "Nothing is erased: WeaverOS stays.",
    "To come back, dial in the stock OS:",
    "",
    "or take out the SD card, or hold 1",
    "while the phone starts.",
];

impl Screen for OsSelect {
    fn title(&self) -> String {
        "System".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), if self.armed { "Sure?".into() } else { "Switch".into() }, "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::Ok) if !self.armed => {
                self.armed = true;
                Nav::Stay
            }
            Ev::Press(Key::Ok) => {
                self.armed = false;
                match switch_to_stock(cx) {
                    Ok(()) => cx.say("Restarting into the stock OS..."),
                    Err(e) => cx.say(e),
                }
                Nav::Stay
            }
            Ev::Press(_) => {
                self.armed = false;
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, 44, "now running");
        g.tx(&M11, ui::CX0, 28, "WeaverOS (Linux)", t.ink);
        ui::panel(g, t, 2, 58, W - 4, 168, "stock OS");
        let mut y = 80;
        for (i, l) in LINES.iter().enumerate() {
            if i == 4 {
                g.tx(&R13, ui::CX0, y - 2, BACK_CODE, t.accent);
            } else {
                g.tx(&R11, ui::CX0, y, l, t.dim);
            }
            y += 18;
        }
        if self.armed {
            g.text_center(W / 2, 240, "press OK again to restart", t.danger);
        }
    }
}
