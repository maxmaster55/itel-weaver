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
use crate::motion::{tok, Anim};
use crate::theme::{accent_rgb, auto_accent, contrast, Conf, ACCENTS, BASES};
use crate::ui;
use mascot_core::State;

const ROWS: usize = 7;
const ROW_Y: i32 = 80;
const ROW_H: i32 = 26;
/// rows with ◄ ► choices
const CHOICE: [bool; ROWS] = [true, true, false, true, true, true, false];

pub struct Appearance {
    sel: usize,
    hy: Anim,
    /// the Mascot in accent switch's thumb
    knob: Anim,
    started: bool,
    /// the Mood row: an index into State::ALL
    mood: usize,
}

impl Appearance {
    pub fn new() -> Self {
        Appearance { sel: 0, hy: Anim::px(0.0, tok::SNAP), knob: Anim::frac(0.0, tok::SNAP), started: false, mood: 0 }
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
                cx.say("Look reset: Rune dark");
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
        let a = self.hy.advance(dt);
        self.knob.advance(dt) | a
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let b = &BASES[cx.look.base_idx()];

        // ---- the preview: the mascot as chosen, the theme's numbers
        ui::surface(g, t, ui::GUTTER, 2, W - 2 * ui::GUTTER, 70, ui::R_CARD);
        cx.mascot.draw(g, t, 10, 5, 64, true, ui::calm());
        let x = 82;
        g.tx(&SB16, x, 24, b.name, t.ink);
        let acc = match cx.look.accent_idx() {
            Some(i) => ACCENTS[i].1.to_string(),
            None => format!("auto \u{b7} {}", ACCENTS[auto_accent(b)].1),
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
        // in one grouped card, hairlines between them, the focus gliding
        let on = cx.look.mascot_follows;
        let ty = ROW_Y + self.sel as i32 * ROW_H;
        if !self.started {
            self.started = true;
            self.hy.snap(ty as f64);
            self.knob.snap(on as u8 as f64);
        }
        self.hy.set_target(ty as f64);
        self.knob.set_target(on as u8 as f64);
        let hy = self.hy.value().round() as i32;
        let (cx0, cw) = (ui::GUTTER, W - 2 * ui::GUTTER);
        ui::surface(g, t, cx0, ROW_Y - 3, cw, ROWS as i32 * ROW_H + 6, ui::R_CARD);
        for i in 1..ROWS as i32 {
            let sy = ROW_Y + i * ROW_H;
            if sy < hy - 1 || sy > hy + ROW_H + 1 {
                g.hline(cx0 + ui::PAD, sy, cw - 2 * ui::PAD, t.sep);
            }
        }
        ui::focus_row(g, t, cx0 + 3, hy, cw - 6, ROW_H);

        let row = |g: &mut Canvas, i: usize, label: &str, value: &str| {
            let y = ROW_Y + i as i32 * ROW_H;
            g.tx(&M13, ui::CX0, y + 17, label, t.ink);
            let on = self.sel == i && CHOICE[i];
            let v = if on { format!("\u{2039} {value} \u{203a}") } else { value.to_string() };
            g.tx_right(&M11, ui::CX1, y + 17, &v, if on { t.accent } else { t.dim });
        };
        row(g, 0, "Theme", b.name);

        // accent swatches: auto, then the palette, eight at a time around
        // the chosen one
        let y = ROW_Y + ROW_H;
        g.tx(&M13, ui::CX0, y + 17, "Accent", t.ink);
        let slot = Appearance::slot(&cx.look);
        let n = ACCENTS.len() + 1;
        const SHOWN: usize = 8;
        let first = slot.saturating_sub(SHOWN / 2 - 1).min(n - SHOWN);
        let step = 16;
        for i in first..first + SHOWN {
            let cxp = ui::CX1 - 6 - (first + SHOWN - 1 - i) as i32 * step;
            let cy = y + 13;
            let c: Rgb = accent_rgb(if i == 0 { auto_accent(b) } else { i - 1 }, b.light);
            g.disc(cxp, cy, 5, c);
            if i == 0 {
                g.tx_center(&M11, cxp, cy + 4, "A", ui::ink_on(c));
            }
            if i == slot {
                g.rr_ring(cxp - 8, cy - 8, 17, 17, 8, 1.5, t.ink);
            }
        }

        // mascot colour: a switch
        let y = ROW_Y + 2 * ROW_H;
        g.tx(&M13, ui::CX0, y + 17, "Mascot in accent", t.ink);
        ui::switch(g, t, ui::CX1 - ui::SWITCH_W, y + 5, self.knob.value(), true);

        let fslot = cx.look.finish_slot();
        let fv = if fslot == 0 { format!("Auto ({fname})") } else { LOOKS[fslot as usize - 1].2.to_string() };
        row(g, 3, "Finish", &fv);
        row(g, 4, "Eyes", EYES[cx.look.eyes_idx() as usize].2);
        let mood = if cx.mascot.preview.is_some() { State::ALL[self.mood].name().to_string() } else { "try all 49".into() };
        row(g, 5, "Mood", &mood);
        row(g, 6, "Reset look", BASES[0].name);
        let hidden = mascot::bench_us().map_or(0, |v| v.iter().filter(|&&u| u > mascot::MAX_US).count());
        if hidden > 0 && self.sel == 3 {
            let s = format!("{hidden} slower finish{} hidden (> {} at {} px)", if hidden == 1 { "" } else { "es" }, ms(mascot::MAX_US), mascot::BENCH_PX);
            let _ = tw(&R11, &s);
            g.tx_center(&R11, W / 2, ROW_Y + ROW_H * ROWS as i32 + 14, &s, t.dim);
        }
    }
}
