//! Boot animation: the WEAVER wordmark assembles from scattered cells,
//! a light sweeps across it, the name settles and the screen dissolves
//! into Home. Any key skips it.

use alloc::vec::Vec;

use wp_living::cells::{cell_sized, halo_at, COLS, GLOW, ROWS};
use wp_living::{glyph, palette as P, text, unit, Framebuffer, W};

use crate::ui::Ctx;

const WORD: &str = "WEAVER";
const TOTAL_MS: u32 = 2900;

pub struct Boot {
    t0: Option<u32>,
    end_ms: u32,
    cells: Vec<(f32, f32)>,
}

/// Overshooting ease (a spring's first swing): 0 -> 1 with ~8% overshoot.
fn back_out(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    let s = 1.6;
    let x = k - 1.0;
    1.0 + x * x * ((s + 1.0) * x + s)
}

impl Default for Boot {
    fn default() -> Self {
        Self::new()
    }
}

impl Boot {
    pub fn new() -> Self {
        let mut cells = Vec::new();
        let x0 = (COLS - glyph::advance(1, WORD)) / 2;
        glyph::for_each_cell(x0, 21, 1, WORD, |x, y| cells.push((x as f32, y as f32)));
        Boot { t0: None, end_ms: TOTAL_MS, cells }
    }

    /// A key during boot jumps to the end; returns true (key consumed).
    pub fn skip(&mut self, now: u32) -> bool {
        if let Some(t0) = self.t0 {
            let t = now.wrapping_sub(t0);
            if t + 300 < self.end_ms {
                self.end_ms = t + 300;
            }
        }
        true
    }

    pub fn done(&self, now: u32) -> bool {
        matches!(self.t0, Some(t0) if now.wrapping_sub(t0) >= self.end_ms)
    }

    pub fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx) -> bool {
        let t0 = *self.t0.get_or_insert(cx.now);
        let t = cx.now.wrapping_sub(t0) as f32;
        fb.clear(P::BG);

        // The dormant grid wakes first, centre outwards.
        let wake = (t / 500.0).min(1.0);
        if wake > 0.0 {
            for cy in 0..ROWS {
                for cxl in 0..COLS {
                    let dx = (cxl - COLS / 2) as f32;
                    let dy = (cy - 24) as f32;
                    let d = libm::sqrtf(dx * dx + dy * dy) / 32.0;
                    if d < wake {
                        let a = ((wake - d) * 3.0).min(1.0) * 0.55;
                        fb.rect(cxl * 6, cy * 6, 5, 5, P::scale(P::DORMANT, a));
                    }
                }
            }
        }

        // The light sweep runs once the letters have landed.
        let sweep = (t - 1450.0) / 520.0 * (COLS as f32 + 10.0) - 5.0;
        let n = self.cells.len();
        for (i, &(tx, ty)) in self.cells.iter().enumerate() {
            let delay = 150.0 + tx * 22.0 + unit(i as u32 * 7 + 3) * 160.0;
            let k = (t - delay) / 720.0;
            if k <= 0.0 {
                continue;
            }
            let e = back_out(k);
            let sx = unit(i as u32 * 13 + 1) * COLS as f32;
            let sy = if i % 2 == 0 { -2.0 } else { ROWS as f32 + 1.0 } + (unit(i as u32 * 5) - 0.5) * 10.0;
            let x = sx + (tx - sx) * e;
            let y = sy + (ty - sy) * e;
            let landed = k >= 1.0;
            let glow = libm::expf(-((tx - sweep) * (tx - sweep)) / 5.0);
            let c = if landed {
                P::mix(P::wire(0.5), P::VIOLET_CORE, glow * 0.9)
            } else {
                P::mix(P::MOTE, P::COLD, k)
            };
            if landed {
                // A landed cell glows like every lit cell; the sweep front
                // burns brighter and shows a white-hot core.
                halo_at(fb, tx as i32, ty as i32, c, GLOW + (glow * 60.0) as u32);
            }
            cell_sized(fb, x, y, if landed { 5 } else { 3 }, c);
            if landed && glow > 0.6 {
                fb.rect(tx as i32 * 6 + 2, ty as i32 * 6 + 2, 2, 2, P::VIOLET_CORE);
            }
        }
        let _ = n;

        // The subtitle fades in under the mark.
        let sub = ((t - 1700.0) / 400.0).clamp(0.0, 1.0);
        if sub > 0.0 {
            text::centred(fb, W as i32 / 2, 21 * 6 + 42, "O P E R A T I N G   S Y S T E M", P::scale(P::DIM, sub));
        }
        // A resting wire weaves out from the centre under the name: the
        // first thread of the ground the home screen stands on.
        let thread = ((t - 1900.0) / 600.0).clamp(0.0, 1.0);
        if thread > 0.0 {
            let half = (thread * 14.0) as i32;
            for i in -half..=half {
                let fade = 1.0 - (i.abs() as f32 / 14.0) * 0.6;
                cell_sized(fb, (COLS / 2 + i) as f32 - 0.5, 32.0, 3, P::scale(P::WIRE_REST, fade));
            }
        }

        // Fade out into the first screen.
        let out = (t - (self.end_ms as f32 - 350.0)) / 350.0;
        if out > 0.0 {
            fb.dim(0, 0, W as i32, 320, ((1.0 - out.min(1.0)) * 256.0) as u32);
        }
        true
    }
}
