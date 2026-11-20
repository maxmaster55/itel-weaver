//! The Living Pixels palette, verbatim from the watch shell
//! (`runtime/apps/watch-shell/src/living/mod.rs`).

/// Living Cells sit on true black.
pub const BG: [u8; 3] = [0, 0, 0];
/// Body text.
pub const INK: [u8; 3] = [214, 222, 235];
/// Secondary text.
pub const DIM: [u8; 3] = [112, 124, 142];
/// Focus and active controls.
pub const COLD: [u8; 3] = [95, 211, 232];
/// Wire at rest: the dim teal of idle lines and scroll bars.
pub const WIRE_REST: [u8; 3] = [46, 127, 143];
/// Warm cells: embers, charging, the reader's paper glow.
pub const EMBER: [u8; 3] = [181, 104, 58];
/// Cool drifting cells.
pub const MOTE: [u8; 3] = [76, 126, 148];
/// The agent's colour, and only the agent's.
pub const VIOLET: [u8; 3] = [169, 155, 255];
/// The agent's hot centre.
pub const VIOLET_CORE: [u8; 3] = [232, 224, 255];
/// A sleeping cell: the darkest visible colour.
pub const DORMANT: [u8; 3] = [20, 26, 36];
/// Hints and key numbers: visible on the panel, never competing with
/// `DIM` text (`SEAM`-coloured text was too dark to read on the LCD).
pub const FAINT: [u8; 3] = [64, 72, 86];
/// A person must decide.
pub const AMBER: [u8; 3] = [255, 176, 80];
/// Strata (the stepped ground at the bottom of the home screen).
pub const STRATA_TOP: [u8; 3] = [44, 54, 70];
pub const STRATA_MID: [u8; 3] = [30, 37, 49];
pub const STRATA_LOW: [u8; 3] = [20, 25, 34];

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

/// The WIRE material: dim at rest, live at e = 0.45, glowing towards white.
#[inline]
pub fn wire(e: f32) -> [u8; 3] {
    [
        clamp8(46.0 + e * 109.0),
        clamp8(127.0 + e * 144.0),
        clamp8(143.0 + e * 169.0),
    ]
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
