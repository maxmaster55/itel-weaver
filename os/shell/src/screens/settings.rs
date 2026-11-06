//! Settings, the USB mode selector (HID only when the user picks it and
//! confirms), battery and about.

use alloc::boxed::Box;
use alloc::string::String;
use core::fmt::Write;

use wp_living::{glyph, palette as P, text, Framebuffer, W};

use crate::motion::{Anim, Policy};
use crate::platform::{Key, Platform, UsbMode};
use crate::screens::GREEN;
use crate::ui::{self, Ctx, List, Row};
use crate::{Nav, Screen, Sys};

pub const VERSION: &str = "WeaverOS 0.1 (it9220)";

pub struct Settings {
    list: List,
}

impl Default for Settings {
    fn default() -> Self {
        Self::new()
    }
}

impl Settings {
    pub fn new() -> Self {
        Settings { list: List::new(30) }
    }
}

fn usb_name(m: UsbMode) -> &'static str {
    match m {
        UsbMode::Charge => "Charge only",
        UsbMode::Files => "File transfer",
        UsbMode::Keyboard => "Keyboard (HID)",
        UsbMode::Mouse => "Mouse (HID)",
    }
}

impl Screen for Settings {
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        if self.list.key(k, 5) {
            return Nav::Stay;
        }
        match k {
            Key::Ok | Key::Right | Key::SoftL => match self.list.sel {
                0 => {
                    sys.saver = !sys.saver;
                    let b = if sys.saver { 40 } else { sys.brightness };
                    p.set_brightness(b);
                    sys.say(if sys.saver { "Battery saver on: calmer motion, 15 fps, dimmer screen." } else { "Battery saver off." });
                }
                1 => {
                    sys.brightness = match sys.brightness {
                        0..=30 => 50,
                        31..=55 => 70,
                        56..=80 => 100,
                        _ => 25,
                    };
                    p.set_brightness(sys.brightness);
                }
                2 => return Nav::Push(Box::new(UsbScreen::new())),
                3 => return Nav::Push(Box::new(crate::screens::clock::ClockApp::new())),
                _ => return Nav::Push(Box::new(About::new())),
            },
            Key::SoftR | Key::Left | Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Change", "", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "Settings", P::DIM);
        let mut bright = String::new();
        let _ = write!(bright, "{}%", sys.brightness);
        let rows = [
            Row { title: "Battery saver", sub: "15 fps, calm motion, dim", accent: GREEN, right: if sys.saver { "on" } else { "off" } },
            Row { title: "Brightness", sub: "", accent: P::INK, right: &bright },
            Row { title: "USB mode", sub: usb_name(cx.usb), accent: P::COLD, right: ">" },
            Row { title: "Alarms", sub: "", accent: P::AMBER, right: ">" },
            Row { title: "About", sub: "", accent: P::DIM, right: ">" },
        ];
        self.list.draw(fb, cx, ui::BODY_Y + 24, ui::BODY_H - 26, &rows)
    }
}

/// Pick what the USB port does. HID modes need an explicit confirmation.
pub struct UsbScreen {
    list: List,
}

impl Default for UsbScreen {
    fn default() -> Self {
        Self::new()
    }
}

const USB_MODES: [(UsbMode, &str); 4] = [
    (UsbMode::Charge, "Only charge, no data"),
    (UsbMode::Files, "Browse the SD card from a PC"),
    (UsbMode::Keyboard, "Type on the computer with the keypad"),
    (UsbMode::Mouse, "Move the pointer with the arrows"),
];

impl UsbScreen {
    pub fn new() -> Self {
        UsbScreen { list: List::new(32) }
    }
}

impl Screen for UsbScreen {
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        if self.list.key(k, USB_MODES.len()) {
            return Nav::Stay;
        }
        match k {
            Key::Ok | Key::SoftL => {
                let m = USB_MODES[self.list.sel].0;
                if matches!(m, UsbMode::Keyboard | UsbMode::Mouse) {
                    return Nav::Push(Box::new(ConfirmHid::new(m)));
                }
                if p.set_usb_mode(m) {
                    sys.say(usb_name(m));
                } else {
                    sys.say("That USB mode is not available in this build yet.");
                }
                Nav::Stay
            }
            Key::SoftR | Key::End => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Select", "", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "USB", P::DIM);
        let rows: [Row; 4] = core::array::from_fn(|i| {
            let (m, sub) = USB_MODES[i];
            Row {
                title: usb_name(m),
                sub,
                accent: if matches!(m, UsbMode::Keyboard | UsbMode::Mouse) { P::AMBER } else { P::COLD },
                right: if cx.usb == m { "*" } else { "" },
            }
        });
        let a = self.list.draw(fb, cx, ui::BODY_Y + 24, 4 * 32, &rows);
        text::draw(fb, 10, 200, "HID modes stay on only until you", P::DIM);
        text::draw(fb, 10, 212, "pick another mode or unplug.", P::DIM);
        a
    }
}

/// Amber: a person must decide. The phone is about to act as an input
/// device on whatever computer it is plugged into.
pub struct ConfirmHid {
    mode: UsbMode,
    grow: Anim,
}

impl ConfirmHid {
    pub fn new(mode: UsbMode) -> Self {
        let mut grow = Anim::new(0.0, 0.4, 0.25);
        grow.to(1.0);
        ConfirmHid { mode, grow }
    }
}

impl Screen for ConfirmHid {
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::Ok | Key::SoftL => {
                if p.set_usb_mode(self.mode) {
                    sys.say(if self.mode == UsbMode::Keyboard {
                        "Keyboard mode on. The keypad now types on the computer."
                    } else {
                        "Mouse mode on. Arrows move, OK clicks."
                    });
                } else {
                    sys.say("HID is not available in this build yet.");
                }
                Nav::Pop
            }
            _ => Nav::Pop,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Turn on", "", "Cancel")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let g = self.grow.at(cx.now, cx.policy);
        let h = (150.0 * g) as i32;
        let y = 170 - h / 2;
        fb.rect(14, y, W as i32 - 28, h, ui::SURFACE);
        fb.rect(14, y, W as i32 - 28, 2, P::AMBER);
        if g > 0.8 {
            let what = if self.mode == UsbMode::Keyboard { "a keyboard" } else { "a mouse" };
            let mut s = String::from("Act as ");
            s.push_str(what);
            s.push_str(" on the connected computer?");
            text::wrap(Some(fb), 24, y + 16, 32, &s, 0, 4, P::INK);
            text::wrap(Some(fb), 24, y + 70, 32, "You can switch back in USB settings at any time.", 0, 3, P::DIM);
        }
        self.grow.active()
    }
}

pub struct BatteryScreen {
    fill: Anim,
}

impl Default for BatteryScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl BatteryScreen {
    pub fn new() -> Self {
        BatteryScreen { fill: Anim::new(0.0, 0.8, 0.1) }
    }
}

impl Screen for BatteryScreen {
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::SoftL | Key::Ok => {
                sys.saver = !sys.saver;
                p.set_brightness(if sys.saver { 40 } else { sys.brightness });
                sys.say(if sys.saver { "Battery saver on." } else { "Battery saver off." });
                Nav::Stay
            }
            Key::SoftR | Key::End => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Saver", "", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "Battery", P::DIM);
        let pct = cx.battery.pct;
        self.fill.to(pct.unwrap_or(0) as f32);
        let f = self.fill.at(cx.now, cx.policy);
        // A tall cell battery that fills on a spring.
        let (x0, y0, w, h) = (15, 7, 10, 22);
        let level = (f / 100.0 * (h - 2) as f32) as i32;
        for cy in y0..y0 + h {
            for cxl in x0..x0 + w {
                let edge = cy == y0 || cy == y0 + h - 1 || cxl == x0 || cxl == x0 + w - 1;
                let filled = cy >= y0 + h - 1 - level;
                let c = if edge {
                    P::DIM
                } else if filled {
                    if cx.battery.charging { P::EMBER } else if f <= 15.0 { P::AMBER } else { GREEN }
                } else {
                    P::DORMANT
                };
                fb.rect(cxl * 6, cy * 6, 5, 5, c);
            }
        }
        for cxl in x0 + 3..x0 + w - 3 {
            fb.rect(cxl * 6, (y0 - 1) * 6, 5, 5, P::DIM);
        }
        let mut s = String::new();
        match pct {
            Some(p) => {
                let _ = write!(s, "{}%", p);
            }
            None => s.push_str("?"),
        }
        glyph::text_centred(fb, 31, 1, &s, P::INK);
        let state = if cx.battery.charging { "charging" } else if pct.is_none() { "no fuel gauge in this build" } else { "on battery" };
        text::centred(fb, W as i32 / 2, 222, state, P::DIM);
        text::centred(fb, W as i32 / 2, 240, if sys.saver { "saver: on" } else { "saver: off" }, if sys.saver { GREEN } else { P::DIM });
        self.fill.active() || cx.policy == Policy::Full && cx.battery.charging
    }
}

pub struct About {
    t0: Option<u32>,
}

impl Default for About {
    fn default() -> Self {
        Self::new()
    }
}

impl About {
    pub fn new() -> Self {
        About { t0: None }
    }
}

impl Screen for About {
    fn key(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::SoftR | Key::End | Key::Ok => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let t0 = *self.t0.get_or_insert(cx.now);
        let t = cx.now.wrapping_sub(t0) as f32 / 1000.0;
        glyph::text_centred(fb, 7, 1, "WEAVER", P::wire(0.5 + 0.2 * libm::sinf(t * 2.0)));
        let lines = [
            VERSION,
            "",
            "itel IT9220 - Unisoc UMS9117",
            "Cortex-A7, 64 MB RAM, 240x320",
            "",
            "Living Pixels UI",
            "weave-core springs",
        ];
        for (i, l) in lines.iter().enumerate() {
            text::centred(fb, W as i32 / 2, 96 + i as i32 * 15, l, if i == 0 { P::INK } else { P::DIM });
        }
        cx.policy == Policy::Full
    }
}
