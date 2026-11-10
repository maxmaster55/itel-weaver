//! Glowgrid scenes: a dark cave lit from within, generated from a seed on
//! a small art grid (60 x 80 art pixels, upscaled 4x with hard edges to the
//! 240 x 320 panel), then given a soft additive bloom.
//!
//! The pipeline follows the design system's RULES.md section 5:
//! cellular-automaton terrain with carved chambers, point lights with
//! i / (1 + d^2/r^2) falloff, stone/air ramps with a 4x4 Bayer dither and a
//! tint of the light's colour, one focal light, a glowing pool, then the
//! bloom. Motion (section 6) runs at 12 fps with held frames: sparks rise in
//! whole art pixels and flicker, the focal light pulses on a 3.9 s sine and
//! its highlight pixels wink.
//!
//! The still frame is baked once into a full-size RGB565 buffer (150 KB);
//! a frame then costs a copy plus the sparks.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use crate::fb::{rgb565, Framebuffer, H, W};
use crate::palette::{self as P, scale};
use crate::unit;

pub const AW: i32 = 60;
pub const AH: i32 = 80;
pub const PX: i32 = 4;

/// An elliptic chamber kept open in the rock: centre, radii (art px).
#[derive(Clone, Copy)]
pub struct Chamber {
    pub cx: f32,
    pub cy: f32,
    pub rx: f32,
    pub ry: f32,
}

/// What a scene holds.
#[derive(Clone, Copy)]
pub struct Layout {
    pub seed: u32,
    /// Open space for text (the clock, a title).
    pub title: Chamber,
    /// The focal light's position (art px), or None when the screen draws
    /// its own focal object (the lock screen's padlock).
    pub focal: Option<(i32, i32)>,
    /// Extra light where the screen draws its own focal object.
    pub glow_at: Option<(i32, i32)>,
    /// Art row of the pool surface (the pool fills down to the bottom).
    pub pool_y: i32,
    /// One more open space for text (a hint line), if any.
    pub extra: Option<Chamber>,
}

#[derive(Clone, Copy, Default)]
struct Spark {
    x: f32,
    y0: f32,
    speed: f32,
    phase: f32,
    cool: bool,
}

pub struct Scene {
    bg: Box<[u16]>,
    layout: Layout,
    theme: usize,
    sparks: Vec<Spark>,
    /// The focal object's highlight pixels (art coords), winked in turn.
    highlights: Vec<(i32, i32)>,
}

fn rng(seed: u32, i: u32) -> f32 {
    unit(seed.wrapping_mul(0x9E37_79B9) ^ i)
}

fn inside(c: &Chamber, x: f32, y: f32) -> bool {
    let dx = (x - c.cx) / c.rx;
    let dy = (y - c.cy) / c.ry;
    dx * dx + dy * dy <= 1.0
}

/// The focal crystal: a 7 x 11 diamond, rows of (start, len) around x = 0.
const CRYSTAL: [(i32, i32); 11] = [(0, 1), (-1, 3), (-2, 5), (-3, 7), (-3, 7), (-3, 7), (-3, 7), (-2, 5), (-2, 5), (-1, 3), (0, 1)];

impl Scene {
    pub fn new(layout: Layout) -> Self {
        let mut s = Scene { bg: vec![0u16; W * H].into_boxed_slice(), layout, theme: usize::MAX, sparks: Vec::new(), highlights: Vec::new() };
        s.bake();
        s
    }

    fn carve(&self, solid: &mut [bool]) {
        let l = &self.layout;
        let mut chambers: Vec<Chamber> = vec![l.title];
        chambers.extend(l.extra);
        if let Some((fx, fy)) = l.focal.or(l.glow_at) {
            chambers.push(Chamber { cx: fx as f32, cy: fy as f32, rx: 15.0, ry: 13.0 });
        }
        chambers.push(Chamber { cx: AW as f32 / 2.0, cy: l.pool_y as f32 + 4.0, rx: AW as f32 * 0.45, ry: 9.0 });
        for y in 0..AH {
            for x in 0..AW {
                if chambers.iter().any(|c| inside(c, x as f32 + 0.5, y as f32 + 0.5)) {
                    solid[(y * AW + x) as usize] = false;
                }
            }
        }
    }

    /// Generate and light the still frame for the current theme.
    pub fn bake(&mut self) {
        self.theme = P::theme_index();
        let l = self.layout;
        let t = P::theme();
        let n = (AW * AH) as usize;
        // 1. Terrain: random fill, 5 smoothing passes, chambers re-carved.
        let mut solid: Vec<bool> = (0..n as u32).map(|i| rng(l.seed, i) < 0.49).collect();
        self.carve(&mut solid);
        for _ in 0..5 {
            let prev = solid.clone();
            for y in 0..AH {
                for x in 0..AW {
                    let mut k = 0;
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            if dx == 0 && dy == 0 {
                                continue;
                            }
                            let (nx, ny) = (x + dx, y + dy);
                            if nx < 0 || ny < 0 || nx >= AW || ny >= AH || prev[(ny * AW + nx) as usize] {
                                k += 1;
                            }
                        }
                    }
                    let i = (y * AW + x) as usize;
                    if k >= 5 {
                        solid[i] = true;
                    } else if k <= 3 {
                        solid[i] = false;
                    }
                }
            }
            self.carve(&mut solid);
        }

        // 2. Lights.
        let mut lights: Vec<(f32, f32, f32, f32, [u8; 3])> = Vec::new(); // x, y, r, i, colour
        if let Some((fx, fy)) = l.focal {
            lights.push((fx as f32, fy as f32, 16.0, 1.0, t.accent));
        }
        if let Some((gx, gy)) = l.glow_at {
            lights.push((gx as f32, gy as f32, 14.0, 0.7, t.accent));
        }
        lights.push((AW as f32 / 2.0, l.pool_y as f32 + 3.0, 22.0, 0.7, t.glow1));
        lights.push((l.title.cx, l.title.cy, 26.0, 0.25, t.glow3));

        // 3. Shade every art pixel.
        let mut art = vec![[0u8; 3]; n];
        for y in 0..AH {
            for x in 0..AW {
                let i = (y * AW + x) as usize;
                let (mut li, mut tint) = (0.0f32, [0.0f32; 3]);
                for &(lx, ly, r, k, c) in &lights {
                    let d2 = (x as f32 - lx) * (x as f32 - lx) + (y as f32 - ly) * (y as f32 - ly);
                    let v = k / (1.0 + d2 / (r * r));
                    li += v;
                    for j in 0..3 {
                        tint[j] += c[j] as f32 * v;
                    }
                }
                let li = li.min(1.4);
                let c = if solid[i] {
                    let edge = [(0, -1), (0, 1), (-1, 0), (1, 0)].iter().any(|&(dx, dy)| {
                        let (nx, ny) = (x + dx, y + dy);
                        nx >= 0 && ny >= 0 && nx < AW && ny < AH && !solid[(ny * AW + nx) as usize]
                    });
                    let v = 0.05 + li * 0.55 + if edge { 0.28 * li.min(1.0) + 0.06 } else { 0.0 };
                    let base = P::dither(&P::STONE_RAMP, v, x, y);
                    add_tint(base, tint, 0.22)
                } else {
                    let v = 0.04 + li * 0.42;
                    let base = P::dither(&P::AIR_RAMP, v, x, y);
                    add_tint(base, tint, 0.10)
                };
                art[i] = c;
            }
        }

        // 4. The pool: a foam line, then dithered depth in the pool light.
        for y in l.pool_y..AH {
            for x in 0..AW {
                let i = (y * AW + x) as usize;
                if solid[i] {
                    continue;
                }
                let depth = (y - l.pool_y) as f32 / (AH - l.pool_y).max(1) as f32;
                art[i] = if y == l.pool_y {
                    scale(t.glow1, 0.85)
                } else {
                    let v = 1.0 - depth;
                    let ramp = [scale(t.glow1, 0.08), scale(t.glow1, 0.15), scale(t.glow1, 0.25), scale(t.glow1, 0.4)];
                    P::dither(&ramp, v, x, y)
                };
            }
        }

        // 5. The focal object, with highlight pixels that wink later.
        self.highlights.clear();
        if let Some((fx, fy)) = l.focal {
            for (ry, &(sx, len)) in CRYSTAL.iter().enumerate() {
                for k in 0..len {
                    let x = fx + sx + k;
                    let y = fy - 5 + ry as i32;
                    if x < 0 || y < 0 || x >= AW || y >= AH {
                        continue;
                    }
                    let edge = k == 0 || k == len - 1;
                    let c = if edge { t.accent_deep } else if k < len / 2 { t.accent_hot } else { t.accent };
                    art[(y * AW + x) as usize] = c;
                    if !edge && k == 1 && ry % 3 == 1 {
                        self.highlights.push((x, y));
                    }
                }
            }
        }

        // 6. Upscale 4x, hard edges.
        for y in 0..H as i32 {
            for x in 0..W as i32 {
                let c = art[((y / PX).min(AH - 1) * AW + (x / PX).min(AW - 1)) as usize];
                self.bg[y as usize * W + x as usize] = rgb565(c);
            }
        }

        // 7. Bloom: big soft halos for the focal light, the pool and the
        // title chamber (kept mellow, Glowgrid "glow strengths").
        let mut fb = Framebuffer { px: core::mem::take(&mut self.bg) };
        if let Some((fx, fy)) = l.focal {
            halo(&mut fb, fx * PX + 2, fy * PX + 2, 34 * PX / 2, t.accent, 0.22);
            halo(&mut fb, fx * PX + 2, fy * PX + 2, 12 * PX / 2, t.accent_hot, 0.10);
        }
        if let Some((gx, gy)) = l.glow_at {
            halo(&mut fb, gx * PX, gy * PX, 26 * PX / 2, t.accent, 0.12);
        }
        halo(&mut fb, W as i32 / 2, l.pool_y * PX + 8, 46 * PX / 2, t.glow1, 0.12);
        self.bg = fb.px;

        // Sparks: 14, seeded.
        self.sparks = (0..14u32)
            .map(|i| Spark {
                x: 2.0 + rng(l.seed ^ 0x55, i * 4) * (AW - 4) as f32,
                y0: rng(l.seed ^ 0x55, i * 4 + 1) * AH as f32,
                speed: 1.8 + rng(l.seed ^ 0x55, i * 4 + 2) * 3.0,
                phase: rng(l.seed ^ 0x55, i * 4 + 3) * 6.28,
                cool: i % 5 == 4,
            })
            .collect();
    }

    /// Draw the scene at `now` ms. `still` freezes motion (battery saver,
    /// reduced motion). Returns the 12 fps step, so callers can tell when
    /// the picture changes.
    pub fn draw(&mut self, fb: &mut Framebuffer, now: u32, still: bool) -> u32 {
        if self.theme != P::theme_index() {
            self.bake();
        }
        fb.px.copy_from_slice(&self.bg);
        // Time folds over a period that is a whole number of 12 fps steps
        // (about 78 s), so the f32 maths below stays exact however long
        // the phone has been up, and the u32 wrap is seamless enough.
        const PERIOD_MS: u32 = 83 * 936;
        let step = if still { 0 } else { (now % PERIOD_MS) / 83 };
        let t = step as f32 * 83.0 / 1000.0;
        let th = P::theme();
        let l = self.layout;
        // The focal pulse: halo 80..120 % on a 3.9 s sine, one highlight
        // pixel winks off every 0.25 s.
        if let Some((fx, fy)) = l.focal {
            let pulse = libm::sinf(t * 6.283 / 3.9) * 0.5 + 0.5;
            halo(fb, fx * PX + 2, fy * PX + 2, 14 * PX / 2, th.accent, 0.10 * pulse);
            if !still && !self.highlights.is_empty() {
                let k = (now / 250) as usize % (self.highlights.len() + 2);
                if let Some(&(hx, hy)) = self.highlights.get(k) {
                    fb.rect(hx * PX, hy * PX, PX, PX, th.accent);
                }
            }
        }
        // Sparks rise 1.8-4.8 art px/s from the pool, wobble +-1 px on a
        // 4.8 s sine, flicker at ~6 Hz, with a two-pixel fading trail.
        let top = (l.title.cy + l.title.ry * 0.6) as i32;
        let span = (l.pool_y - top).max(1) as f32;
        for (i, s) in self.sparks.iter().enumerate() {
            let travel = (s.y0 + s.speed * t) % span;
            let y = l.pool_y - 1 - travel as i32;
            let wob = libm::sinf(t * 6.283 / 4.8 + s.phase);
            let x = (s.x + if wob > 0.5 { 1.0 } else if wob < -0.5 { -1.0 } else { 0.0 }) as i32;
            let flick = unit((step / 2) ^ (i as u32 * 7919));
            let c = if s.cool { th.glow3 } else { th.accent };
            let c = if flick < 0.25 { scale(c, 0.45) } else { c };
            let fade = ((y - top) as f32 / 10.0).clamp(0.0, 1.0);
            if fade <= 0.0 {
                continue;
            }
            let c = scale(c, 0.35 + 0.65 * fade);
            fb.rect(x * PX, y * PX, PX, PX, c);
            fb.rect(x * PX, (y + 1) * PX, PX, PX, scale(c, 0.5));
            fb.rect(x * PX, (y + 2) * PX, PX, PX, scale(c, 0.25));
            fb.add(x * PX - 6, y * PX - 6, PX + 12, PX + 12, c, 14);
        }
        step
    }
}

fn add_tint(base: [u8; 3], tint: [f32; 3], k: f32) -> [u8; 3] {
    [
        P::clamp8(base[0] as f32 + tint[0] * k),
        P::clamp8(base[1] as f32 + tint[1] * k),
        P::clamp8(base[2] as f32 + tint[2] * k),
    ]
}

/// A soft additive halo: alpha peaks at the centre and falls to 0 at `r`.
pub fn halo(fb: &mut Framebuffer, cx: i32, cy: i32, r: i32, c: [u8; 3], peak: f32) {
    let r = r.max(1);
    let x0 = (cx - r).max(0);
    let x1 = (cx + r).min(W as i32 - 1);
    let y0 = (cy - r).max(0);
    let y1 = (cy + r).min(H as i32 - 1);
    let r2 = (r * r) as f32;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let d2 = ((x - cx) * (x - cx) + (y - cy) * (y - cy)) as f32;
            if d2 >= r2 {
                continue;
            }
            let f = 1.0 - d2 / r2;
            let a = (peak * f * f * 255.0) as u32;
            if a > 0 {
                fb.add(x, y, 1, 1, c, a);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        Layout {
            seed: 1337,
            title: Chamber { cx: 30.0, cy: 18.0, rx: 30.0, ry: 14.0 },
            focal: Some((30, 50)),
            glow_at: None,
            pool_y: 68,
            extra: None,
        }
    }

    #[test]
    fn same_seed_same_picture() {
        let a = Scene::new(layout());
        let b = Scene::new(layout());
        assert!(a.bg == b.bg);
        let mut c = layout();
        c.seed = 7;
        assert!(Scene::new(c).bg != a.bg);
    }

    #[test]
    fn title_chamber_is_dark() {
        // Text goes in the title chamber: it must stay near the background.
        let s = Scene::new(layout());
        let p = crate::fb::rgb888(s.bg[(18 * PX as usize) * W + 120]);
        assert!(p.iter().map(|&v| v as u32).sum::<u32>() < 200, "{p:?}");
    }

    #[test]
    fn draws_without_panicking() {
        let mut s = Scene::new(layout());
        let mut fb = Framebuffer::new();
        for t in [0u32, 83, 5000, 60_000, u32::MAX - 100] {
            s.draw(&mut fb, t, false);
        }
    }
}
