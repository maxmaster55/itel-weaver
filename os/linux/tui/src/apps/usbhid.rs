//! USB keyboard and mouse: the phone as a HID device for a computer
//! (USB mode "keyboard" / "mouse", set up by /bin/usbmode: a configfs HID
//! function at /dev/hidg0). Keyboard: multi-tap typing, arrows, OK = Enter,
//! right key = Backspace. Mouse: arrows move (faster while held), OK left
//! click, left key right click, 2/8 scroll.

use super::Field;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::t9::{Edit, Mode};
use crate::ui;
use std::fs::File;
use std::io::Write;
use std::time::Instant;

const DEV: &str = "/dev/hidg0";

/// HID usage and shift for a character (US layout).
fn usage(c: char) -> Option<(u8, bool)> {
    Some(match c {
        'a'..='z' => (4 + (c as u8 - b'a'), false),
        'A'..='Z' => (4 + (c as u8 - b'A'), true),
        '1'..='9' => (30 + (c as u8 - b'1'), false),
        '0' => (39, false),
        ' ' => (44, false),
        '-' => (45, false),
        '_' => (45, true),
        '=' => (46, false),
        '+' => (46, true),
        '[' => (47, false),
        '{' => (47, true),
        ']' => (48, false),
        '}' => (48, true),
        '\\' => (49, false),
        '|' => (49, true),
        ';' => (51, false),
        ':' => (51, true),
        '\'' => (52, false),
        '"' => (52, true),
        '`' => (53, false),
        '~' => (53, true),
        ',' => (54, false),
        '<' => (54, true),
        '.' => (55, false),
        '>' => (55, true),
        '/' => (56, false),
        '?' => (56, true),
        '!' => (30, true),
        '@' => (31, true),
        '#' => (32, true),
        '$' => (33, true),
        '%' => (34, true),
        '^' => (35, true),
        '&' => (36, true),
        '*' => (37, true),
        '(' => (38, true),
        ')' => (39, true),
        _ => return None,
    })
}

pub struct Hid {
    mouse: bool,
    dev: Option<File>,
    f: Field,
    sent: usize,
    held: Option<(Key, Instant)>,
    log: String,
}

impl Hid {
    pub fn new(mouse: bool) -> Self {
        Hid { mouse, dev: None, f: Field::new(Mode::Lower, 1000), sent: 0, held: None, log: String::new() }
    }
    fn report(&mut self, r: &[u8]) {
        if let Some(d) = &mut self.dev {
            if d.write_all(r).is_err() {
                self.log = "computer not listening".into();
            }
        }
    }
    fn key(&mut self, code: u8, shift: bool) {
        self.report(&[if shift { 2 } else { 0 }, 0, code, 0, 0, 0, 0, 0]);
        self.report(&[0; 8]);
    }
    fn mouse_rep(&mut self, b: u8, x: i8, y: i8, wheel: i8) {
        self.report(&[b, x as u8, y as u8, wheel as u8]);
    }
}

impl Screen for Hid {
    fn title(&self) -> String {
        if self.mouse { "USB mouse".into() } else { "USB keyboard".into() }
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if self.mouse {
            ("R-click".into(), "Click".into(), "hold: back".into())
        } else {
            (self.f.tap.label().into(), "Enter".into(), "Bksp".into())
        }
    }
    fn enter(&mut self, cx: &mut Cx) {
        if self.dev.is_none() && !cx.host {
            use std::os::unix::fs::OpenOptionsExt;
            // O_NONBLOCK prevents f_hid writes from blocking indefinitely when
            // no USB host is polling HID IN (which would trigger HANG_MS kill).
            match std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(DEV) {
                Ok(f) => self.dev = Some(f),
                Err(e) => self.log = format!("{DEV}: {e}"),
            }
        }
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        if let Ev::Long(Key::SoftR) = e {
            return Nav::Pop;
        }
        if self.mouse {
            match e {
                Ev::Press(k @ (Key::Up | Key::Down | Key::Left | Key::Right)) | Ev::Repeat(k @ (Key::Up | Key::Down | Key::Left | Key::Right)) => {
                    if !matches!(self.held, Some((h, _)) if h == k) {
                        self.held = Some((k, Instant::now()));
                    }
                    let held = self.held.map_or(0.0, |h| h.1.elapsed().as_secs_f64());
                    let step = (4.0 + held * 40.0).min(60.0) as i8;
                    let (x, y) = match k {
                        Key::Up => (0, -step),
                        Key::Down => (0, step),
                        Key::Left => (-step, 0),
                        _ => (step, 0),
                    };
                    self.mouse_rep(0, x, y, 0);
                }
                Ev::Release(_) => self.held = None,
                Ev::Press(Key::Ok) => {
                    self.mouse_rep(1, 0, 0, 0);
                    self.mouse_rep(0, 0, 0, 0);
                }
                Ev::Press(Key::SoftL) => {
                    self.mouse_rep(2, 0, 0, 0);
                    self.mouse_rep(0, 0, 0, 0);
                }
                Ev::Press(Key::Digit(2)) => self.mouse_rep(0, 0, 0, 1),
                Ev::Press(Key::Digit(8)) => self.mouse_rep(0, 0, 0, -1),
                _ => {}
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => self.key(40, false),
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) => {
                self.key(42, false);
                self.f.s.pop();
                self.sent = self.f.s.chars().count();
                self.f.tap.settle();
            }
            Ev::Press(Key::SoftL) => {
                self.f.key(Ev::Press(Key::Hash));
            }
            Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => self.key(82, false),
            Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => self.key(81, false),
            Ev::Press(Key::Left) | Ev::Repeat(Key::Left) => self.key(80, false),
            Ev::Press(Key::Right) | Ev::Repeat(Key::Right) => self.key(79, false),
            Ev::Press(Key::End) => self.key(41, false), // Esc
            Ev::Press(Key::Call) => self.key(43, false), // Tab
            _ => {
                if let Some(Some(ed)) = self.f.tap.key(e) {
                    let c = match ed {
                        Edit::Insert(c) => c,
                        Edit::Replace(c) => {
                            self.key(42, false); // the computer has the previous letter
                            self.f.s.pop();
                            c
                        }
                    };
                    self.f.s.push(c);
                    if let Some((u, sh)) = usage(c) {
                        self.key(u, sh);
                    }
                    if self.f.s.chars().count() > 200 {
                        self.f.s = self.f.s.chars().skip(100).collect();
                    }
                }
            }
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let ok = self.dev.is_some() || cx.host;
        ui::state(g, t, 8, 8, Some(ok), if ok { "connected as a USB device" } else { "not available" });
        if !self.log.is_empty() {
            g.text_fit(8, 22, &self.log, 38, t.warn);
        }
        if self.mouse {
            ui::panel(g, t, 4, 44, W - 8, 120, "mouse");
            for (i, l) in ["arrows   move (hold: faster)", "OK       left click", "left key right click", "2 / 8    scroll", "hold right key: back"].iter().enumerate() {
                g.text(14, 58 + 18 * i as i32, l, t.ink);
            }
        } else {
            ui::panel(g, t, 4, 44, W - 8, 60, "typed");
            self.f.draw(g, t, 12, 74, 36, super::blink());
            for (i, l) in ["keys type like a text message", "OK Enter  green Tab  red Esc", "# or left key: abc ABC 123", "hold right key: back"].iter().enumerate() {
                g.text(ui::CX0, 120 + 16 * i as i32, l, t.dim);
            }
        }
    }
}
