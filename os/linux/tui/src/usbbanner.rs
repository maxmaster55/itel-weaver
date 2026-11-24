//! The USB banner: when a cable goes in (or the USB mode changes while it is
//! in), a card drops from under the status bar. A plug slides into a socket,
//! sparks fly off the contact, and the mode's name types itself out, then the
//! card rises away. Pixel steps only, no blur: it is drawn every frame while
//! it is up and costs nothing otherwise.

use crate::gfx::{mix, Canvas, W};
use crate::theme::Theme;
use crate::ui::STATUS_H;
use std::time::Instant;

const SHOW_S: f64 = 4.2;
const H_: i32 = 34;

/// The USB modes (Settings > USB, /bin/usbmode): (id, name, what it does).
pub const USB_MODES: [(&str, &str, &str); 5] = [
    ("net", "Network + shell", "USB network and serial console (PC link)"),
    ("charge", "Charge only", "no data, the PC link stops"),
    ("files", "Files", "SD card as a USB drive (modem pauses)"),
    ("keyboard", "Keyboard", "type on the computer with the keypad"),
    ("mouse", "Mouse", "move the pointer with the arrows"),
];
pub fn usb_name(m: &str) -> &'static str {
    USB_MODES.iter().find(|x| x.0 == m).map_or("?", |x| x.1)
}

pub struct UsbBanner {
    plugged: bool,
    mode: String,
    shown: Option<(Instant, String, String)>,
}

/// Is a cable in: the charger input sees power.
fn plugged() -> bool {
    std::fs::read_to_string("/sys/class/power_supply/charger/online").is_ok_and(|s| s.trim() == "1")
}
fn mode() -> String {
    std::fs::read_to_string("/run/usbmode").map(|s| s.trim().to_string()).unwrap_or_else(|_| "net".into())
}
/// "configured" = a computer took the gadget; anything else = a wall charger.
fn host_link() -> bool {
    std::fs::read_dir("/sys/class/udc")
        .ok()
        .and_then(|mut d| d.next())
        .and_then(|e| e.ok())
        .and_then(|e| std::fs::read_to_string(e.path().join("state")).ok())
        .is_some_and(|s| s.trim() == "configured")
}

impl UsbBanner {
    pub fn new(host: bool) -> Self {
        if host {
            // PC test: WTUI_USB=mode shows the banner at start
            let mut b = UsbBanner { plugged: false, mode: "net".into(), shown: None };
            if let Ok(m) = std::env::var("WTUI_USB") {
                b.show(&m);
            }
            return b;
        }
        UsbBanner { plugged: plugged(), mode: mode(), shown: None }
    }

    /// Call a few times a second. Returns true when a cable was just plugged in
    /// or the USB mode changed while plugged in (so a sleeping screen can wake).
    pub fn poll(&mut self, host: bool) -> bool {
        if host {
            return false;
        }
        let p = plugged();
        let m = mode();
        let trigger = (p && !self.plugged) || (p && m != self.mode);
        if trigger {
            self.show(&m);
        }
        self.plugged = p;
        self.mode = m;
        trigger
    }

    pub fn show(&mut self, m: &str) {
        let name = usb_name(m);
        let name = if name == "?" { m.to_string() } else { name.to_string() };
        let sub = match m {
            "charge" => "charging only".to_string(),
            _ if !host_link() && m != "net" => "waiting for the computer".to_string(),
            _ => "USB connected".to_string(),
        };
        self.shown = Some((Instant::now(), sub, name));
    }

    pub fn active(&mut self) -> bool {
        if self.shown.as_ref().is_some_and(|s| s.0.elapsed().as_secs_f64() > SHOW_S) {
            self.shown = None;
        }
        self.shown.is_some()
    }

    pub fn draw(&self, g: &mut Canvas, t: &Theme) {
        let Some((at, sub, name)) = &self.shown else { return };
        let s = at.elapsed().as_secs_f64();
        // drop in with a little overshoot, rise away at the end (whole pixels)
        let drop = if s < 0.45 {
            let k = s / 0.45;
            1.0 - (1.0 - k).powi(3) + (k * std::f64::consts::PI).sin() * 0.12
        } else if s > SHOW_S - 0.35 {
            ((SHOW_S - s) / 0.35).max(0.0)
        } else {
            1.0
        };
        let y = STATUS_H - H_ + ((H_ + 4) as f64 * drop) as i32;
        let x = 8;
        let w = W - 16;
        g.rfill(x + 3, y + 3, w, H_, 0x000000);
        g.rfill(x, y, w, H_, t.panel);
        g.rbox(x, y, w, H_, t.accent);

        // socket on the left, the plug slides in from further left
        let sx = x + 30;
        let sy = y + 9;
        g.fill(sx, sy, 10, 16, t.line);
        g.fill(sx + 2, sy + 4, 6, 8, t.ground);
        let k = ((s - 0.25) / 0.45).clamp(0.0, 1.0);
        let k = 1.0 - (1.0 - k) * (1.0 - k);
        let px = x + 4 + (k * 18.0) as i32; // plug body (8 wide) ends at the socket
        let snapped = k >= 1.0;
        let body = if snapped { t.accent } else { t.dim };
        g.fill(px - 6, sy + 7, 6, 2, t.dim); // the cable
        g.fill(px, sy + 2, 8, 12, body);
        g.fill(px + 8, sy + 5, 4, 6, mix(body, 0xffffff, 150)); // the metal tip
        g.fill(px + 9, sy + 6, 1, 1, t.ground);
        g.fill(px + 9, sy + 9, 1, 1, t.ground);

        // sparks: a burst from the contact when it snaps in, falling as they fade
        if snapped {
            let ts = s - 0.7;
            if ts < 0.9 {
                for i in 0..10 {
                    let a = i as f64 * 0.63 + 0.3;
                    let v = 22.0 + (i * 7 % 11) as f64 * 3.0;
                    let dx = (a.cos() * v * ts) as i32;
                    let dy = (-(a.sin().abs()) * v * ts + 40.0 * ts * ts) as i32;
                    let c = if (i + (ts * 12.0) as usize) % 3 == 0 { 0xffd36b } else { t.accent };
                    let fade = (255.0 * (1.0 - ts / 0.9)) as u32;
                    g.fill_a(sx + 4 + dx, sy + 8 + dy, 2, 2, c, fade);
                }
            }
            // the socket glows on, pulsing gently
            let pulse = ((s * 3.0).sin() * 0.5 + 0.5) * 120.0 + 80.0;
            g.fill_a(sx + 2, sy + 4, 6, 8, t.accent, pulse as u32);
        }

        // text: the small line first, then the mode's name types on
        let tx = x + 52;
        g.text(tx, y + 5, sub, t.dim);
        let shown = (((s - 0.6) * 28.0).max(0.0) as usize).min(name.chars().count());
        let typed: String = name.chars().take(shown).collect();
        let end = tx + g.text(tx, y + 18, &typed, t.ink);
        if shown < name.chars().count() || (s * 2.0) as i32 % 2 == 0 {
            g.fill(end + 1, y + 18, 5, 9, t.accent); // block cursor
        }

        // an ember chase along the bottom edge
        let n = (w - 8) / 6;
        let head = ((s * 14.0) as i32) % n;
        for i in 0..4 {
            let j = (head - i).rem_euclid(n);
            let c = mix(t.accent, t.panel, 255 - (i * 60) as u32);
            g.fill(x + 4 + j * 6, y + H_ - 4, 4, 2, c);
        }
    }
}
