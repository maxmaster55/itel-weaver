//! Settings: accent colour, screen brightness, keypad light. Left/Right
//! change the selected one; OK saves.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::theme::{Theme, ACCENTS};
use crate::ui::{self, List, BODY_H};

pub struct Settings {
    list: List,
}

impl Settings {
    pub fn new() -> Self {
        let mut list = List::new();
        list.n = 4;
        Settings { list }
    }
}

const ROWS: [&str; 4] = ["Accent", "Brightness", "Keypad light", "About"];

impl Screen for Settings {
    fn title(&self) -> String {
        "Settings".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("\u{2190}\u{2192}".into(), "Save".into(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            if self.list.key(k) {
                return Nav::Stay;
            }
            let d: i32 = if k == Key::Left { -1 } else { 1 };
            match self.list.sel {
                0 => {
                    cx.prefs.theme = (cx.prefs.theme as i32 + d).rem_euclid(ACCENTS.len() as i32) as usize;
                    cx.t = Theme::new(cx.prefs.theme);
                }
                1 => {
                    cx.prefs.bright = (cx.prefs.bright as i32 + 10 * d).clamp(10, 100) as u8;
                    cx.apply_display();
                }
                2 => {
                    cx.prefs.keylight = !cx.prefs.keylight;
                    cx.apply_display();
                }
                _ => {}
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                cx.save_prefs();
                Nav::Stay
            }
            Ev::Press(Key::SoftR) => Nav::Pop,
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = cx.t;
        ui::panel(g, &t, 2, 6, W - 4, 4 * 30 + 12, "display");
        let p = &cx.prefs;
        self.list.draw(g, &t, 4, 12, W - 10, 4 * 30, 30, |g, i, y, sel| {
            g.text(12, y + 4, ROWS[i], if sel { t.ink } else { t.dim });
            match i {
                0 => {
                    for (k, a) in ACCENTS.iter().enumerate() {
                        let c = Theme::new(k).accent;
                        let x = 12 + k as i32 * 54;
                        g.rfill(x, y + 16, 10, 8, c);
                        g.text(x + 13, y + 16, a.0, if k == p.theme { t.ink } else { t.faint });
                    }
                }
                1 => {
                    ui::gauge(g, &t, 12, y + 17, 160, 6, p.bright as f64 / 100.0, t.accent);
                    g.text_right(W - 14, y + 4, &format!("{}%", p.bright), t.ink);
                }
                2 => {
                    ui::state(g, &t, 12, y + 16, Some(p.keylight), if p.keylight { "on" } else { "off" });
                }
                _ => {
                    g.text(12, y + 16, "WeaverOS on Linux, wtui 0.2", t.faint);
                }
            }
        });
        ui::panel(g, &t, 2, 148, W - 4, 60, "preview");
        ui::keycap(g, &t, 12, 162, "OK");
        g.text(44, 162, "selected text", t.ink);
        g.text(44, 176, "dim text", t.dim);
        ui::gauge(g, &t, 12, 192, 100, 5, 0.6, t.accent);
        let _ = BODY_H;
    }
}
