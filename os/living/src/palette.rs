//! Colour, after the Glowgrid design system (maxmaster55/pixal_design_system,
//! `tokens.json`): the world is dark and every bright pixel is a light.
//!
//! The dark world (background, surfaces, stone, text on dark) is shared;
//! a theme only changes the lights. Three themes ship, matching the design
//! system: Ember (default), Forge and Frost. The theme is a user setting
//! (Settings > Display), stored next to the text size in [`crate::style`].
//!
//! Meanings that hold in every theme:
//!
//! * `accent` is the primary light: focus, the active control, markers;
//! * `accent_hot` is for titles and the hottest pixels;
//! * `agent` (glow-2, the focal light) belongs to the agent only;
//! * `decide` means a person must decide;
//! * `ok` (glow-1) is success, `danger` is loss or hang-up.

use crate::style;

/// The lights of one theme (Glowgrid `themes/*.css`).
pub struct Theme {
    pub name: &'static str,
    pub accent: [u8; 3],
    pub accent_hot: [u8; 3],
    pub accent_deep: [u8; 3],
    pub title_shadow: [u8; 3],
    pub glow1: [u8; 3],
    pub glow2: [u8; 3],
    pub glow3: [u8; 3],
    /// "A person must decide": the light that contrasts with the accent.
    pub decide: [u8; 3],
    /// The paper tint for book pages (`--tint-accent`).
    pub paper: [u8; 3],
}

const fn hex(v: u32) -> [u8; 3] {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

pub static THEMES: [Theme; 3] = [
    Theme {
        name: "Ember",
        accent: hex(0xFF8A2A),
        accent_hot: hex(0xFFD36B),
        accent_deep: hex(0xB24D0A),
        title_shadow: hex(0x3A1206),
        glow1: hex(0x7CF36B),
        glow2: hex(0xE94BD6),
        glow3: hex(0x4BC6E9),
        decide: hex(0xFFD36B),
        paper: hex(0xFFF1E4),
    },
    Theme {
        name: "Forge",
        accent: hex(0xFF9A3C),
        accent_hot: hex(0xFFC56A),
        accent_deep: hex(0xC25A12),
        title_shadow: hex(0x3A1206),
        glow1: hex(0xFFE08A),
        glow2: hex(0xF07A22),
        glow3: hex(0xBDF0FF),
        decide: hex(0xBDF0FF),
        paper: hex(0xFFF0E0),
    },
    Theme {
        name: "Frost",
        accent: hex(0x4BC6E9),
        accent_hot: hex(0xBDF0FF),
        accent_deep: hex(0x17607A),
        title_shadow: hex(0x0B2A3A),
        glow1: hex(0x8FE3F7),
        glow2: hex(0xE6FBFF),
        glow3: hex(0xFFD36B),
        decide: hex(0xFFD36B),
        paper: hex(0xEEF7FB),
    },
];

/// The agent keeps its own colour in Frost, whose glow-2 is near white.
const FROST_AGENT: [u8; 3] = hex(0xB49BFF);

pub fn theme() -> &'static Theme {
    &THEMES[style::theme()]
}

pub fn set_theme(i: usize) {
    style::set_theme(i)
}

pub fn theme_index() -> usize {
    style::theme()
}

// ---- the dark world (shared) ----

/// Deepest background, screen ground.
pub const BG: [u8; 3] = hex(0x0B0714);
/// Cards, panels and fields on dark.
pub const SURFACE: [u8; 3] = hex(0x170D24);
/// A raised surface: the selection bar, toasts.
pub const RAISED: [u8; 3] = hex(0x241433);
/// Stone: dividers and outlines on dark.
pub const STONE: [u8; 3] = hex(0x3B2A3F);
/// Stone near a light: idle scroll bars, rests.
pub const STONE_LIT: [u8; 3] = hex(0x8A5A5A);
/// Text on dark.
pub const INK: [u8; 3] = hex(0xE9DEF0);
/// Secondary text and captions on dark.
pub const DIM: [u8; 3] = hex(0xA493B0);
/// Ink on paper (the reader's page).
pub const PAPER_INK: [u8; 3] = hex(0x1C1226);
/// Shadows are hard and black.
pub const SHADOW: [u8; 3] = [0, 0, 0];
/// The stone ramp, darkest first.
pub const STONE_RAMP: [[u8; 3]; 7] = [
    hex(0x120A1A),
    hex(0x1F1229),
    hex(0x2C1A35),
    hex(0x3B2A3F),
    hex(0x5A3D52),
    hex(0x8A5A5A),
    hex(0xC4825F),
];
/// The air ramp, darkest first.
pub const AIR_RAMP: [[u8; 3]; 6] = [
    hex(0x0B0714),
    hex(0x100A1B),
    hex(0x150C22),
    hex(0x1B1029),
    hex(0x241433),
    hex(0x2F1A44),
];
/// A sleeping cell: the darkest visible colour.
pub const DORMANT: [u8; 3] = hex(0x1F1229);
/// Loss, hang-up, delete. Glowgrid has no red light; this one is warm.
pub const DANGER: [u8; 3] = hex(0xF0505A);

// ---- the lights (per theme) ----

pub fn accent() -> [u8; 3] {
    theme().accent
}
pub fn accent_hot() -> [u8; 3] {
    theme().accent_hot
}
pub fn accent_deep() -> [u8; 3] {
    theme().accent_deep
}
pub fn title_shadow() -> [u8; 3] {
    theme().title_shadow
}
/// The paper of a book page.
pub fn paper() -> [u8; 3] {
    theme().paper
}
/// Success, pools, terminal text.
pub fn ok() -> [u8; 3] {
    theme().glow1
}
/// The cold counter-light: kickers, links, cool motes.
pub fn cold() -> [u8; 3] {
    theme().glow3
}
/// The agent's colour, and only the agent's.
pub fn agent() -> [u8; 3] {
    if style::theme() == 2 {
        FROST_AGENT
    } else {
        theme().glow2
    }
}
/// The agent's hot centre.
pub fn agent_core() -> [u8; 3] {
    mix(agent(), [255, 255, 255], 0.6)
}
/// A person must decide.
pub fn decide() -> [u8; 3] {
    theme().decide
}
/// Warm cells: embers, charging.
pub fn ember() -> [u8; 3] {
    theme().accent_deep
}
/// Cool drifting cells.
pub fn mote() -> [u8; 3] {
    scale(theme().glow3, 0.6)
}

#[inline]
pub fn clamp8(v: f32) -> u8 {
    if v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        v as u8
    }
}

/// A light at energy `e`: stone-lit at rest, the accent at e = 0.45,
/// glowing towards the hot accent and white.
#[inline]
pub fn wire(e: f32) -> [u8; 3] {
    let t = theme();
    if e < 0.45 {
        mix(STONE_LIT, t.accent, e / 0.45)
    } else if e < 0.8 {
        mix(t.accent, t.accent_hot, (e - 0.45) / 0.35)
    } else {
        mix(t.accent_hot, [255, 255, 255], (e - 0.8) / 0.6)
    }
}

/// Scale a colour (fade), for trails and receding things.
#[inline]
pub fn scale(c: [u8; 3], f: f32) -> [u8; 3] {
    [
        clamp8(c[0] as f32 * f),
        clamp8(c[1] as f32 * f),
        clamp8(c[2] as f32 * f),
    ]
}

/// Linear mix from `a` (t = 0) to `b` (t = 1).
#[inline]
pub fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        clamp8(a[0] as f32 + (b[0] as f32 - a[0] as f32) * t),
        clamp8(a[1] as f32 + (b[1] as f32 - a[1] as f32) * t),
        clamp8(a[2] as f32 + (b[2] as f32 - a[2] as f32) * t),
    ]
}

/// The 4x4 Bayer matrix (0..16), for ramp dithering.
pub const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Pick from a ramp at `v` (0..=1) with ordered dither at pixel `(x, y)`.
#[inline]
pub fn dither(ramp: &[[u8; 3]], v: f32, x: i32, y: i32) -> [u8; 3] {
    let n = ramp.len() as f32 - 1.0;
    let p = (v.clamp(0.0, 1.0) * n).min(n);
    let i = p as usize;
    let f = p - i as f32;
    let th = (BAYER[(y & 3) as usize][(x & 3) as usize] as f32 + 0.5) / 16.0;
    if f > th && i + 1 < ramp.len() {
        ramp[i + 1]
    } else {
        ramp[i]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dither_ends() {
        assert_eq!(dither(&STONE_RAMP, 0.0, 0, 0), STONE_RAMP[0]);
        assert_eq!(dither(&STONE_RAMP, 1.0, 3, 3), STONE_RAMP[6]);
    }

    #[test]
    fn wire_rest_is_stone_lit() {
        assert_eq!(wire(0.0), STONE_LIT);
    }
}
