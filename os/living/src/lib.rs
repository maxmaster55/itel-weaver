//! Living Pixels on a 240x320 bar phone.
//!
//! This is the WeaverOS visual language (`kiaos_stuff`, ADR-0005,
//! `07-living-pixels.md`) re-cut for the itel IT9220 panel: the screen is a
//! grid of 6 px square cells with a 1 px seam (5 px drawn), so the panel is
//! 40 x 53 cells. Everything the OS draws is either a cell or sharp 6x12
//! Terminus text; there is no smoothing and no full-screen pixelation pass.
//!
//! Colour language (unchanged from the watch):
//!
//! * WIRE cells pulse from dim `[46,127,143]` to live `[95,211,232]`;
//! * embers are warm `[181,104,58]`, motes cool `[76,126,148]`;
//! * **violet belongs to the agent only**;
//! * **amber means a person must decide**.
//!
//! Motion is sampled from `weave-core` springs at the host timestamp, so a
//! frame is a pure function of time and the simulator and the phone agree.

#![no_std]

extern crate alloc;

pub mod cells;
pub mod fb;
pub mod glyph;
pub mod palette;
pub mod scene;
pub mod style;
pub mod text;

pub use fb::{Framebuffer, H, W};

/// Round half away from zero without `std`.
#[inline]
pub fn rnd(v: f32) -> i32 {
    if v >= 0.0 {
        (v + 0.5) as i32
    } else {
        -((-v + 0.5) as i32)
    }
}

/// A cheap, stable hash to `[0, 1)`: every "random" thing on screen is a
/// function of an index, so replays and screenshots are deterministic.
#[inline]
pub fn unit(i: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297A_2D39);
    x ^= x >> 15;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

/// Signed milliseconds between two wrapping millisecond timestamps.
#[inline]
pub fn since(now: u32, then: u32) -> i32 {
    now.wrapping_sub(then) as i32
}
