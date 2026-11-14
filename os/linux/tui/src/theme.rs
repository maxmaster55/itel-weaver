//! The palette: terminal neutrals plus one accent, derived with
//! weaver-color so tints stay perceptually even and text on the accent stays
//! readable whatever accent is picked.

use crate::gfx::Rgb;
use weaver_color::Color;

pub const ACCENTS: [(&str, &str); 4] = [("Ember", "#ff8a3d"), ("Amber", "#ffc857"), ("Frost", "#5ccfe6"), ("Moss", "#9fe07a")];

#[derive(Clone, Copy)]
pub struct Theme {
    pub ground: Rgb,
    pub panel: Rgb,  // panel fill, a step above ground
    pub bar: Rgb,    // status and key bars
    pub sel: Rgb,    // selected row
    pub line: Rgb,   // borders
    pub faint: Rgb,  // empty gauge cells, unlit segments
    pub ink: Rgb,
    pub dim: Rgb,
    pub accent: Rgb,
    pub accent_soft: Rgb, // accent tint for selection edges and glows
    pub on_accent: Rgb,
    pub ok: Rgb,
    pub warn: Rgb,
    pub danger: Rgb,
    #[allow(dead_code)]
    pub frost: Rgb,
}

fn rgb(c: Color) -> Rgb {
    let [r, g, b, _] = c.to_rgba8();
    ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

impl Theme {
    pub fn new(accent_idx: usize) -> Theme {
        let ground: Color = "#0e1014".parse().unwrap();
        let accent: Color = ACCENTS[accent_idx % ACCENTS.len()].1.parse().unwrap();
        // the selection is the ground lifted and tinted a little toward the accent
        let sel = ground.lighten(0.13).mix(accent, 0.10);
        Theme {
            ground: rgb(ground),
            panel: rgb(ground.lighten(0.025)),
            bar: rgb(ground.lighten(0.06)),
            sel: rgb(sel),
            line: rgb(ground.lighten(0.2).mix(accent, 0.04)),
            faint: rgb(ground.lighten(0.1)),
            ink: rgb("#dde3ee".parse().unwrap()),
            dim: rgb("#8a93a6".parse().unwrap()),
            accent: rgb(accent),
            accent_soft: rgb(accent.darken(0.25).desaturate(0.2)),
            on_accent: rgb(accent.best_text().mix(ground, 0.85)),
            ok: rgb("#9fe07a".parse().unwrap()),
            warn: rgb("#f2cc60".parse().unwrap()),
            danger: rgb("#ff6b6b".parse().unwrap()),
            frost: rgb("#5ccfe6".parse().unwrap()),
        }
    }
}
