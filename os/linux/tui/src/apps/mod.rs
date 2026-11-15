//! The screens.

pub mod agent;
pub mod appearance;
pub mod appperms;
pub mod allapps;
pub mod call;
pub mod calllog;
pub mod clock;
pub mod contacts;
pub mod data;
pub mod dial;
pub mod files;
pub mod fview;
pub mod home;
pub mod kit;
pub mod lock;
pub mod menu;
pub mod music;
pub mod msgs;
pub mod notifs;
pub mod power;
pub mod settings;
pub mod term;
pub mod torch;
pub mod usbhid;
pub mod wapps;
pub mod browser;
pub mod calc;
pub mod calendar;
pub mod games;
pub mod notes;
pub mod radio;
pub mod reader;
pub mod recorder;
pub mod simtools;
pub mod textview;
pub mod units;
pub mod worldclock;

use crate::gfx::Canvas;
use crate::input::{Ev, Key};
use crate::t9::{self, MultiTap};
use crate::theme::Theme;

/// A one-line text field typed with multi-tap; the right soft key deletes.
pub struct Field {
    pub s: String,
    pub tap: MultiTap,
    pub max: usize,
}

impl Field {
    pub fn new(mode: t9::Mode, max: usize) -> Self {
        Field { s: String::new(), tap: MultiTap::new(mode, false), max }
    }
    /// true if the key was used
    pub fn key(&mut self, e: Ev) -> bool {
        match e {
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) if !self.s.is_empty() => {
                self.s.pop();
                self.tap.settle();
                true
            }
            Ev::Long(Key::SoftR) => {
                self.s.clear();
                true
            }
            _ => match self.tap.key(e) {
                Some(Some(ed)) => {
                    t9::apply(&mut self.s, ed, self.max);
                    true
                }
                Some(None) => true,
                None => false,
            },
        }
    }
    /// Draw the field at (x,y), `cols` characters wide, with a cursor and the
    /// letters of the key being tapped above it.
    pub fn draw(&self, g: &mut Canvas, t: &Theme, x: i32, y: i32, cols: usize, blink: bool) {
        let n = self.s.chars().count();
        let skip = n.saturating_sub(cols - 1);
        let vis: String = self.s.chars().skip(skip).collect();
        let w = g.text(x, y, &vis, t.ink);
        if blink {
            g.fill(x + w, y, 5, 10, t.accent);
        }
        if let Some((set, idx)) = self.tap.pending() {
            let mut cx = x;
            g.fill(x - 2, y - 13, 6 * set.len() as i32 + 4, 12, t.bar);
            for (i, c) in set.iter().enumerate() {
                let s = c.to_string();
                if i == idx {
                    g.fill(cx, y - 13, 6, 12, t.accent);
                    g.text(cx, y - 12, &s, t.on_accent);
                } else {
                    g.text(cx, y - 12, &s, t.dim);
                }
                cx += 6;
            }
        }
    }
}

/// Arrows from presses and repeats alike.
pub fn arrow(e: Ev) -> Option<Key> {
    match e {
        Ev::Press(k) | Ev::Repeat(k) if matches!(k, Key::Up | Key::Down | Key::Left | Key::Right) => Some(k),
        _ => None,
    }
}

/// Cursor blink phase from the wall clock.
pub fn blink() -> bool {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()) % 1000 < 600
}

/// Run a command in the background (no wait), for actions like data on/off.
pub fn spawn(cmd: &str) {
    let _ = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(cmd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

/// "hh:mm" or "m:ss" for durations
pub fn dur(s: u64) -> String {
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}
