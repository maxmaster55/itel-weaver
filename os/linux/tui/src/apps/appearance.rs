//! Settings > Appearance: the theme and the accent colour, changed on the
//! phone. Every change applies at once (the whole screen is the live
//! preview) and is kept in <data>/theme.conf. A small mock-up at the top
//! shows the theme's parts and the measured text contrast.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{mix, Canvas, Rgb, W};
use crate::input::{Ev, Key};
use crate::theme::{contrast, Conf, ACCENTS, BASES};
use crate::ui::{self, spring_ui};
use weaver_motion::Spring;

const ROWS: usize = 4;
const ROW_Y: i32 = 118;
const ROW_H: i32 = 34;

pub struct Appearance {
    sel: usize,
    hy: Spring,
    started: bool,
}

impl Appearance {
    pub fn new() -> Self {
        Appearance { sel: 0, hy: Spring::resting(0.0, spring_ui()), started: false }
    }
    /// accent slot: 0 = auto, 1.. = ACCENTS
    fn slot(c: &Conf) -> usize {
        c.accent_idx().map_or(0, |i| i + 1)
    }
    fn change(&mut self, cx: &mut Cx, dir: i32) {
        match self.sel {
            0 => {
                let n = BASES.len() as i32;
                let i = (cx.look.base_idx() as i32 + dir).rem_euclid(n) as usize;
                cx.set_look(|c| c.base = BASES[i].key.into());
            }
            1 => {
                let n = ACCENTS.len() as i32 + 1;
                let i = (Appearance::slot(&cx.look) as i32 + dir).rem_euclid(n) as usize;
                cx.set_look(|c| c.accent = if i == 0 { "auto".into() } else { ACCENTS[i - 1].0.into() });
            }
            2 => cx.set_look(|c| c.mascot_follows = !c.mascot_follows),
            _ => {
                cx.set_look(|c| *c = Conf::default());
                cx.say("Look reset: Midnight sky");
            }
        }
    }
}

/// A filled circle.
fn disc(g: &mut Canvas, cx: i32, cy: i32, r: i32, c: Rgb) {
    for dy in -r..=r {
        let w = (((r * r - dy * dy) as f64).sqrt() + 0.35) as i32;
        g.fill(cx - w, cy + dy, 2 * w + 1, 1, c);
    }
}
fn circle(g: &mut Canvas, cx: i32, cy: i32, r: i32, c: Rgb) {
    let n = r * 8;
    for i in 0..n {
        let a = i as f64 * std::f64::consts::TAU / n as f64;
        g.pixel(cx + (a.cos() * r as f64).round() as i32, cy + (a.sin() * r as f64).round() as i32, c);
    }
}

impl Screen for Appearance {
    fn title(&self) -> String {
        "Appearance".into()
    }
    fn keys(&self, cx: &Cx) -> (String, String, String) {
        let c = match self.sel {
            0 | 1 => "\u{2190} \u{2192}",
            2 => {
                if cx.look.mascot_follows {
                    "Turn off"
                } else {
                    "Turn on"
                }
            }
            _ => "Reset",
        };
        (String::new(), c.into(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            match k {
                Key::Up => self.sel = (self.sel + ROWS - 1) % ROWS,
                Key::Down => self.sel = (self.sel + 1) % ROWS,
                Key::Left if self.sel < 2 => self.change(cx, -1),
                Key::Right if self.sel < 2 => self.change(cx, 1),
                _ => {}
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                self.change(cx, 1);
                Nav::Stay
            }
            Ev::Press(Key::SoftR) => Nav::Pop,
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.hy.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let b = &BASES[cx.look.base_idx()];

        // ---- the preview: a little phone in the theme, and its numbers
        let (px, py, pw, ph) = (10, 8, 92, 102);
        g.rfill(px - 2, py - 2, pw + 4, ph + 4, t.line);
        g.fill(px, py, pw, ph, t.ground);
        g.fill(px, py, pw, 8, t.bar);
        g.fill(px, py, 26, 8, t.accent);
        g.fill(px + pw - 16, py + 2, 12, 4, t.bar_ink);
        // a mascot-coloured face, a card with text, a selected row, tiles
        disc(g, px + 18, py + 24, 10, t.mascot);
        g.fill(px + 13, py + 20, 3, 6, 0xffffff);
        g.fill(px + 20, py + 20, 3, 6, 0xffffff);
        g.rfill(px + 34, py + 14, pw - 40, 20, t.panel);
        g.fill(px + 38, py + 19, 34, 3, t.ink);
        g.fill(px + 38, py + 26, 24, 2, t.dim);
        g.rfill(px + 4, py + 40, pw - 8, 14, t.sel);
        g.fill(px + 4, py + 40, 2, 14, t.accent);
        g.fill(px + 10, py + 45, 40, 3, t.ink);
        for i in 0..4 {
            let c = [t.accent, t.accent2, t.ok, t.card][i];
            g.rfill(px + 6 + i as i32 * 21, py + 60, 17, 17, mix(c, t.ground, if i == 3 { 255 } else { 110 }));
        }
        g.fill(px, py + ph - 10, pw, 10, t.bar);
        g.rfill(px + pw / 2 - 14, py + ph - 9, 28, 8, t.accent);

        let x = 112;
        g.text(x, 10, b.name, t.ink);
        let acc = match cx.look.accent_idx() {
            Some(i) => ACCENTS[i].1.to_string(),
            None => format!("auto ({})", ACCENTS.iter().find(|a| a.0 == b.accent).map_or("", |a| a.1)),
        };
        g.text_fit(x, 22, &acc, 20, t.accent);
        ui::kv(g, t, x, 40, "text", &format!("{:.1}:1", contrast(t.ink, t.ground)), t.ink);
        ui::kv(g, t, x, 52, "muted", &format!("{:.1}:1", contrast(t.dim, t.ground)), t.dim);
        ui::kv(g, t, x, 64, "accent", &format!("{:.1}:1", contrast(t.accent, t.ground)), t.accent);
        let on = format!("{:.1}:1", contrast(t.on_accent, t.accent));
        g.text(x, 76, "on it", t.dim);
        g.rfill(x + 58, 74, 6 * on.len() as i32 + 6, 12, t.accent);
        g.text(x + 61, 76, &on, t.on_accent);
        g.text(x, 92, if b.light { "light" } else { "dark" }, t.dim);
        g.text(x + 36, 92, "\u{2022} all >= 4.5", t.ok);

        // ---- the rows
        if !self.started {
            self.started = true;
            self.hy.snap((ROW_Y + self.sel as i32 * ROW_H) as f64);
        }
        let ty = ROW_Y + self.sel as i32 * ROW_H;
        self.hy.set_target(ty as f64);
        if ui::calm() {
            self.hy.snap(ty as f64);
        }
        let hy = self.hy.value().round() as i32;
        g.fill(0, hy, W - 2, ROW_H - 2, t.sel);
        g.fill(0, hy, 2, ROW_H - 2, t.accent);

        // theme
        let y = ROW_Y;
        g.text(8, y + 4, "Theme", t.ink);
        g.text(8, y + 17, &format!("{} of {}", cx.look.base_idx() + 1, BASES.len()), t.dim);
        let s = if self.sel == 0 { format!("\u{25c4} {} \u{25ba}", b.name) } else { b.name.to_string() };
        g.text_right(W - 10, y + 11, &s, if self.sel == 0 { t.accent } else { t.ink });

        // accent swatches: auto, then the palette
        let y = ROW_Y + ROW_H;
        g.text(8, y + 4, "Accent", t.ink);
        let slot = Appearance::slot(&cx.look);
        let n = ACCENTS.len() + 1;
        let step = (W - 70) / n as i32;
        for i in 0..n {
            let cxp = 66 + step / 2 + i as i32 * step;
            let cy = y + 15;
            let c = if i == 0 { ACCENTS.iter().find(|a| a.0 == b.accent).map_or(t.accent, |a| a.2) } else { ACCENTS[i - 1].2 };
            disc(g, cxp, cy, 6, c);
            if i == 0 {
                g.text(cxp - 2, cy - 4, "A", 0x0a0f1a);
            }
            if i == slot {
                circle(g, cxp, cy, 9, t.ink);
            }
        }
        g.text(8, y + 17, if slot == 0 { "auto" } else { ACCENTS[slot - 1].1 }, t.dim);

        // mascot
        let y = ROW_Y + 2 * ROW_H;
        g.text(8, y + 4, "Mascot follows accent", t.ink);
        g.text(8, y + 17, if cx.look.mascot_follows { "same colour as the accent" } else { "theme's own colour" }, t.dim);
        let on = cx.look.mascot_follows;
        let xx = W - 32;
        g.rfill(xx, y + 10, 22, 11, if on { t.accent } else { t.faint });
        g.rfill(if on { xx + 12 } else { xx + 1 }, y + 11, 9, 9, if on { t.on_accent } else { t.dim });

        // reset
        let y = ROW_Y + 3 * ROW_H;
        g.text(8, y + 4, "Reset look", t.ink);
        g.text(8, y + 17, "Midnight sky, sky accent", t.dim);

        g.text_center(W / 2, ROW_Y + 4 * ROW_H + 6, "saved to theme.conf, applies at once", t.faint);
    }
}
