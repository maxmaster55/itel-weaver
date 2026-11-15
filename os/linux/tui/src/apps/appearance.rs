//! Settings > Appearance: the theme, the accent colour and the mascot (its
//! colour, finish, eyes), changed on the phone. Every change applies at once
//! (the whole screen is the live preview) and is kept in <data>/theme.conf.
//! The mascot at the top shows the choice; the Mood row walks it through all
//! of its states. Finishes this phone draws slower than mascot::MAX_US at
//! mascot::BENCH_PX are not offered (measured once per binary at start).

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::assets::{M11, M13, R11, SB16};
use crate::gfx::{tw, Canvas, Rgb, W};
use crate::input::{Ev, Key};
use crate::mascot::{self, EYES, LOOKS};
use crate::theme::{contrast, Conf, ACCENTS, BASES};
use crate::ui::{self, spring_ui};
use mascot_core::State;
use weaver_motion::Spring;

const ROWS: usize = 7;
const ROW_Y: i32 = 76;
const ROW_H: i32 = 28;
/// rows with ◄ ► choices
const CHOICE: [bool; ROWS] = [true, true, false, true, true, true, false];

pub struct Appearance {
    sel: usize,
    hy: Spring,
    started: bool,
    /// the Mood row: an index into State::ALL
    mood: usize,
}

impl Appearance {
    pub fn new() -> Self {
        Appearance { sel: 0, hy: Spring::resting(0.0, spring_ui()), started: false, mood: 0 }
    }
    /// accent slot: 0 = auto, 1.. = ACCENTS
    fn slot(c: &Conf) -> usize {
        c.accent_idx().map_or(0, |i| i + 1)
    }
    /// finish slots on offer: auto, then the fast ones (and the current one)
    fn finishes(c: &Conf) -> Vec<u8> {
        let cur = c.finish_slot();
        let mut v = vec![0u8];
        for i in 0..LOOKS.len() {
            if mascot::look_fast(i) || cur == i as u8 + 1 {
                v.push(i as u8 + 1);
            }
        }
        v
    }
    fn change(&mut self, cx: &mut Cx, dir: i32) {
        let step = |i: usize, n: usize| (i as i32 + dir).rem_euclid(n as i32) as usize;
        match self.sel {
            0 => {
                let i = step(cx.look.base_idx(), BASES.len());
                cx.set_look(|c| c.base = BASES[i].key.into());
            }
            1 => {
                let i = step(Appearance::slot(&cx.look), ACCENTS.len() + 1);
                cx.set_look(|c| c.accent = if i == 0 { "auto".into() } else { ACCENTS[i - 1].0.into() });
            }
            2 => cx.set_look(|c| c.mascot_follows = !c.mascot_follows),
            3 => {
                let v = Appearance::finishes(&cx.look);
                let at = v.iter().position(|&s| s == cx.look.finish_slot()).unwrap_or(0);
                let s = v[step(at, v.len())];
                cx.set_look(|c| c.finish = if s == 0 { "auto".into() } else { LOOKS[s as usize - 1].1.into() });
                cx.mascot.react(mascot::Ev::LookChanged);
            }
            4 => {
                let i = step(cx.look.eyes_idx() as usize, EYES.len());
                cx.set_look(|c| c.eyes = EYES[i].1.into());
                cx.mascot.react(mascot::Ev::LookChanged);
            }
            5 => {
                self.mood = step(self.mood, State::ALL.len());
                cx.mascot.preview = Some(State::ALL[self.mood]);
            }
            _ => {
                cx.set_look(|c| *c = Conf::default());
                cx.mascot.react(mascot::Ev::LookReset);
                cx.say("Look reset: Midnight sky");
            }
        }
    }
}

/// "9.8 ms" from microseconds
fn ms(us: u32) -> String {
    format!("{:.1} ms", us as f64 / 1000.0)
}

impl Screen for Appearance {
    fn title(&self) -> String {
        "Appearance".into()
    }
    fn keys(&self, cx: &Cx) -> (String, String, String) {
        let c = match self.sel {
            2 => {
                if cx.look.mascot_follows {
                    "Turn off"
                } else {
                    "Turn on"
                }
            }
            6 => "Reset",
            _ => "Next",
        };
        (String::new(), c.into(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            match k {
                Key::Up => self.sel = (self.sel + ROWS - 1) % ROWS,
                Key::Down => self.sel = (self.sel + 1) % ROWS,
                Key::Left if CHOICE[self.sel] => self.change(cx, -1),
                Key::Right if CHOICE[self.sel] => self.change(cx, 1),
                _ => {}
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                self.change(cx, 1);
                Nav::Stay
            }
            Ev::Press(Key::SoftR) => {
                cx.mascot.preview = None;
                Nav::Pop
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.hy.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let b = &BASES[cx.look.base_idx()];

        // ---- the preview: the mascot as chosen, the theme's numbers
        g.rr(ui::GUTTER, 2, W - 2 * ui::GUTTER, 70, ui::R_CARD, t.panel, 255);
        cx.mascot.draw(g, t, 10, 7, 64, true, ui::calm());
        let x = 82;
        g.tx(&SB16, x, 24, b.name, t.ink);
        let acc = match cx.look.accent_idx() {
            Some(i) => ACCENTS[i].1.to_string(),
            None => format!("auto \u{b7} {}", ACCENTS.iter().find(|a| a.0 == b.accent).map_or("", |a| a.1)),
        };
        g.tx_fit(&M11, x, 39, &acc, W - x - 14, t.accent);
        let nums = format!("contrast {:.1} \u{b7} {:.1} \u{b7} {:.1}", contrast(t.ink, t.ground), contrast(t.dim, t.ground), contrast(t.accent, t.ground));
        g.tx_fit(&R11, x, 54, &nums, W - x - 14, t.dim);
        let fin = mascot::look_for(t, 84);
        let fname = LOOKS.iter().find(|l| l.0 == fin).map_or("", |l| l.2);
        let cost = mascot::bench_us().and_then(|v| LOOKS.iter().position(|l| l.0 == fin).map(|i| v[i]));
        let line = match cost {
            Some(us) => format!("{fname} \u{b7} {} a frame", ms(us)),
            None => format!("{fname} \u{b7} measuring\u{2026}"),
        };
        g.tx_fit(&R11, x, 68, &line, W - x - 14, t.dim);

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
        g.rr(ui::GUTTER, hy + 1, W - 2 * ui::GUTTER, ROW_H - 2, ui::R_ROW, t.card, 255);
        g.rr_ring(ui::GUTTER - 1, hy, W - 2 * ui::GUTTER + 2, ROW_H, ui::R_ROW + 1, 1.5, t.accent);

        let row = |g: &mut Canvas, i: usize, label: &str, value: &str| {
            let y = ROW_Y + i as i32 * ROW_H;
            g.tx(&M13, ui::CX0, y + 18, label, t.ink);
            let on = self.sel == i && CHOICE[i];
            let v = if on { format!("\u{2039} {value} \u{203a}") } else { value.to_string() };
            g.tx_right(&M11, ui::CX1, y + 18, &v, if on { t.accent } else { t.dim });
        };
        row(g, 0, "Theme", b.name);

        // accent swatches: auto, then the palette
        let y = ROW_Y + ROW_H;
        g.tx(&M13, ui::CX0, y + 18, "Accent", t.ink);
        let slot = Appearance::slot(&cx.look);
        let n = ACCENTS.len() + 1;
        let step = (W - 92) / n as i32;
        for i in 0..n {
            let cxp = 76 + step / 2 + i as i32 * step;
            let cy = y + 14;
            let c: Rgb = if i == 0 { ACCENTS.iter().find(|a| a.0 == b.accent).map_or(t.accent, |a| a.2) } else { ACCENTS[i - 1].2 };
            g.disc(cxp, cy, 5, c);
            if i == 0 {
                g.tx_center(&M11, cxp, cy + 4, "A", ui::ink_on(c));
            }
            if i == slot {
                g.rr_ring(cxp - 8, cy - 8, 17, 17, 8, 1.5, t.ink);
            }
        }

        // mascot colour: a pill toggle
        let y = ROW_Y + 2 * ROW_H;
        g.tx(&M13, ui::CX0, y + 18, "Mascot in accent", t.ink);
        let on = cx.look.mascot_follows;
        let xx = ui::CX1 - 28;
        g.rr(xx, y + 7, 28, 15, 7, if on { t.accent } else { t.faint }, 255);
        g.disc(if on { xx + 20 } else { xx + 7 }, y + 14, 5, if on { t.on_accent } else { t.dim });

        let fslot = cx.look.finish_slot();
        let fv = if fslot == 0 { format!("Auto ({fname})") } else { LOOKS[fslot as usize - 1].2.to_string() };
        row(g, 3, "Finish", &fv);
        row(g, 4, "Eyes", EYES[cx.look.eyes_idx() as usize].2);
        let mood = if cx.mascot.preview.is_some() { State::ALL[self.mood].name().to_string() } else { "try all 49".into() };
        row(g, 5, "Mood", &mood);
        row(g, 6, "Reset look", "Midnight sky");
        let hidden = mascot::bench_us().map_or(0, |v| v.iter().filter(|&&u| u > mascot::MAX_US).count());
        if hidden > 0 && self.sel == 3 {
            let s = format!("{hidden} slower finish{} hidden (> {} at {} px)", if hidden == 1 { "" } else { "es" }, ms(mascot::MAX_US), mascot::BENCH_PX);
            let _ = tw(&R11, &s);
            g.tx_center(&R11, W / 2, ROW_Y + ROW_H * ROWS as i32 + 1, &s, t.dim);
        }
    }
}
