//! Round-display geometry for smartwatch-class panels.
//!
//! A rectangular grid wastes its corners on a round panel: they fall
//! under the bezel and cannot be drawn to. Everything here answers one
//! question -- which cells are visible -- and builds layouts that follow
//! the curve: indented rows, a ring of dots, a vertical carousel centred
//! on the equator.
//!
//! The circle is computed in integer arithmetic. `core` has no sin, cos
//! or sqrt for floats and the guest has no allocator, so trig comes from
//! a table and square roots from a search. A watch UI needs only degree
//! resolution, which a 91-entry table gives comfortably.

use crate::{draw_char, ink};

/// `SIN_Q12[d]` = round(sin(d degrees) * 4096), for d in 0..=90.
///
/// Q12 means 12 fractional bits: 1/4096 steps. That is far finer than a
/// cell (6x12 px), so table rounding never moves a dot by a visible
/// amount. Only one quadrant is stored; `sin_q12` reflects the rest.
const SIN_Q12: [i16; 91] = [
    0, 71, 143, 214, 286, 357, 428, 499, 570, 641, 711, 782, 852, 921, 991, 1060, 1129, 1198, 1266,
    1334, 1401, 1468, 1534, 1600, 1666, 1731, 1796, 1860, 1923, 1986, 2048, 2110, 2171, 2231, 2290,
    2349, 2408, 2465, 2522, 2578, 2633, 2687, 2741, 2793, 2845, 2896, 2946, 2996, 3044, 3091, 3138,
    3183, 3228, 3271, 3314, 3355, 3396, 3435, 3474, 3511, 3547, 3582, 3617, 3650, 3681, 3712, 3742,
    3770, 3798, 3824, 3849, 3873, 3896, 3917, 3937, 3956, 3974, 3991, 4006, 4021, 4034, 4046, 4056,
    4065, 4074, 4080, 4086, 4090, 4094, 4095, 4096,
];

/// sin(deg) in Q12, for any angle; `deg` is reduced modulo 360.
pub fn sin_q12(deg: i32) -> i32 {
    let d = deg.rem_euclid(360);
    match d {
        0..=90 => SIN_Q12[d as usize] as i32,
        91..=180 => SIN_Q12[(180 - d) as usize] as i32,
        181..=270 => -(SIN_Q12[(d - 180) as usize] as i32),
        _ => -(SIN_Q12[(360 - d) as usize] as i32),
    }
}

/// cos(deg) in Q12. Cosine is sine a quarter turn ahead.
pub fn cos_q12(deg: i32) -> i32 {
    sin_q12(deg + 90)
}

/// Integer square root: the largest `r` with `r*r <= n`. Negative input
/// returns 0 rather than panicking, since callers pass in differences.
pub fn isqrt(n: i32) -> i32 {
    if n <= 0 {
        return 0;
    }
    let n = n as u64;
    // sqrt(i32::MAX) < 46341, so this bound never truncates the answer.
    let (mut lo, mut hi) = (0u64, 46341u64);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if mid * mid <= n {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo as i32
}

/// Geometry of a round display expressed in grid cells.
///
/// Coordinates are cell indices. The centre is stored doubled, because
/// with an even number of columns it falls between two cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Round {
    pub cols: i32,
    pub rows: i32,
    /// Centre in cell coordinates, times two: `cols - 1` and `rows - 1`.
    pub cx2: i32,
    pub cy2: i32,
}

// Radius, in the "half-column" unit used by `visible`.
//
// Cell centres in pixels are at (6x+3, 12y+6) and the grid centre is at
// (3*cols, 6*rows). Dividing the pixel offsets by 3 gives, for the
// horizontal axis, `dx2 = 2x - cx2` (half-cell steps) and for the
// vertical axis, `6*dy2 / 3 = 2*dy2` where `dy2 = 2y - cy2`. The circle
// is inscribed in the grid, so its radius is min(6*cols, 12*rows)/2 px,
// which in the same /3 unit is `min(cols, 2*rows)`.
//
// So the test is `dx2^2 + (2*dy2)^2 <= r^2`. The factor of 2 on the
// vertical term is the aspect ratio: a cell is 6 px wide and 12 px tall,
// so one row is twice the pixel distance of one column. Dropping it
// would make a circle that is visibly squashed into an ellipse.
impl Round {
    /// Build for a grid of `cols` x `rows` cells inscribed in a circle.
    /// Negative sizes are clamped to zero, which yields an empty grid.
    pub fn new(cols: i32, rows: i32) -> Round {
        let cols = cols.max(0);
        let rows = rows.max(0);
        Round {
            cols,
            rows,
            cx2: cols - 1,
            cy2: rows - 1,
        }
    }

    /// Radius in the /3-pixel unit (see the comment above).
    fn radius(&self) -> i32 {
        self.cols.min(2 * self.rows)
    }

    /// Is this cell inside the visible circle? Cells outside fall under
    /// the bezel and must not be drawn to.
    pub fn visible(&self, x: i32, y: i32) -> bool {
        if x < 0 || y < 0 || x >= self.cols || y >= self.rows {
            return false;
        }
        let dx2 = 2 * x - self.cx2;
        let v = 2 * (2 * y - self.cy2);
        let r = self.radius();
        dx2 * dx2 + v * v <= r * r
    }

    /// First and last visible column on a given row, or None if the row
    /// is entirely outside the circle. This is what lets a layout
    /// indent each row to follow the curve.
    pub fn row_span(&self, y: i32) -> Option<(i32, i32)> {
        if y < 0 || y >= self.rows {
            return None;
        }
        let v = 2 * (2 * y - self.cy2);
        let r = self.radius();
        let rem = r * r - v * v;
        if rem < 0 {
            return None;
        }
        // Largest |dx2| on this row; columns satisfy 2x - cx2 in [-h, h].
        let h = isqrt(rem);
        // Floor/ceil of (cx2 +- h) / 2, using euclidean division so the
        // rounding is right for negative numerators too.
        let hi = (self.cx2 + h).div_euclid(2);
        let lo = (self.cx2 - h + 1).div_euclid(2);
        let lo = lo.max(0);
        let hi = hi.min(self.cols - 1);
        if lo > hi {
            None
        } else {
            Some((lo, hi))
        }
    }

    /// Row with the widest usable run of columns. Several rows near the
    /// equator are often equally wide, so ties go to the row nearest the
    /// true centre (and to the upper one when the centre falls between).
    pub fn widest_row(&self) -> i32 {
        let mut best = 0;
        let mut best_key = (-1, i32::MIN);
        for y in 0..self.rows {
            if let Some((lo, hi)) = self.row_span(y) {
                let key = (hi - lo + 1, -(2 * y - self.cy2).abs());
                if key > best_key {
                    best_key = key;
                    best = y;
                }
            }
        }
        best
    }

    /// Centre a string of `len` cells on a row, within that row's visible
    /// span. Returns the x to draw at, or None if the text cannot fit.
    pub fn centre_x(&self, y: i32, len: i32) -> Option<i32> {
        let (lo, hi) = self.row_span(y)?;
        let width = hi - lo + 1;
        let len = len.max(0);
        if len > width {
            return None;
        }
        Some(lo + (width - len) / 2)
    }

    /// Centre cell, rounded half-up for even dimensions.
    ///
    /// Public because any app placing a single mark at the middle of a
    /// round display needs it, and recomputing it from `cx2`/`cy2` at each
    /// call site is how the rounding rule drifts.
    pub fn centre_cell(&self) -> (i32, i32) {
        ((self.cx2 + 1).div_euclid(2), (self.cy2 + 1).div_euclid(2))
    }
}

/// A ring of dots around the rim, used as a clock face or a progress
/// indicator. `count` dots evenly spaced; `lit` of them drawn bright.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DotRing {
    pub count: i32,
    /// Radius in tenths of a cell, measured horizontally. Vertically the
    /// same physical radius is half as many rows, because a row is 12 px
    /// and a column is 6 px; `dot_pos` applies that factor.
    pub radius_cells_x10: i32,
}

impl DotRing {
    pub fn new(count: i32, radius_cells_x10: i32) -> DotRing {
        DotRing {
            count,
            radius_cells_x10,
        }
    }

    /// Cell position of dot `i`, measured clockwise from 12 o'clock.
    /// Degenerate rings (count <= 0) return the centre rather than panic.
    pub fn dot_pos(&self, r: &Round, i: i32) -> (i32, i32) {
        let (ccx, ccy) = r.centre_cell();
        if self.count <= 0 {
            return (ccx, ccy);
        }
        let i = i.rem_euclid(self.count);
        // Integer degrees. Dot spacing is 360/count, rounded down, which
        // is at most one degree off for any ring a 12-cell watch uses.
        let deg = i * 360 / self.count;
        let s = sin_q12(deg);
        let c = cos_q12(deg);
        // Work in tenths of a cell. Horizontal offset is R*sin. Vertical
        // offset is R*cos/2, because one row is twice a column in pixels.
        let rad = self.radius_cells_x10;
        let x10 = r.cx2 * 5 + (rad * s) / 4096;
        let y10 = r.cy2 * 5 - (rad * c) / 8192;
        // Round tenths of a cell to the nearest cell, half up.
        ((x10 + 5).div_euclid(10), (y10 + 5).div_euclid(10))
    }

    /// Draw the ring: dots `0..lit` in `lit_ink`, the rest in `dim_ink`.
    pub fn draw(&self, r: &Round, lit: i32, lit_ink: i32, dim_ink: i32) {
        self.draw_with(r, lit, lit_ink, dim_ink, &mut |x, y, ch, i| {
            draw_char(x, y, ch, i)
        });
    }

    /// Draw a single marker dot at index `i` (e.g. a second hand).
    pub fn draw_marker(&self, r: &Round, i: i32, ch: char, ink: i32) {
        self.marker_with(r, i, ch, ink, &mut |x, y, c, i| draw_char(x, y, c, i));
    }

    fn draw_with(
        &self,
        r: &Round,
        lit: i32,
        lit_ink: i32,
        dim_ink: i32,
        put: &mut dyn FnMut(i32, i32, char, i32),
    ) {
        for i in 0..self.count.max(0) {
            let (x, y) = self.dot_pos(r, i);
            if !r.visible(x, y) {
                continue;
            }
            if i < lit {
                put(x, y, '█', lit_ink);
            } else {
                put(x, y, '·', dim_ink);
            }
        }
    }

    fn marker_with(
        &self,
        r: &Round,
        i: i32,
        ch: char,
        ink: i32,
        put: &mut dyn FnMut(i32, i32, char, i32),
    ) {
        if self.count <= 0 {
            return;
        }
        let (x, y) = self.dot_pos(r, i);
        if r.visible(x, y) {
            put(x, y, ch, ink);
        }
    }
}

/// A vertical carousel: the watch-native list. The selected item sits on
/// the widest row, neighbours fade above and below. Rectangular grids
/// favour a 3x3 launcher; a circle does not, because the corners are
/// gone -- so a centred vertical list is the right form here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Carousel {
    pub len: i32,
    pub index: i32,
}

impl Carousel {
    pub fn new(len: i32) -> Carousel {
        Carousel {
            len: len.max(0),
            index: 0,
        }
    }

    /// Advance, wrapping from the last item to the first. No-op when empty.
    pub fn next(&mut self) {
        if self.len > 0 {
            self.index = (self.index + 1).rem_euclid(self.len);
        }
    }

    /// Step back, wrapping from the first item to the last.
    pub fn prev(&mut self) {
        if self.len > 0 {
            self.index = (self.index - 1).rem_euclid(self.len);
        }
    }

    /// Draw up to `visible` rows centred on the selection. `label(i, buf)`
    /// fills `buf` with the text for item i and returns it, so the caller
    /// needs no allocator.
    pub fn draw<F>(&self, r: &Round, visible: i32, label: F)
    where
        F: Fn(i32, &mut [u8]) -> &str,
    {
        self.draw_with(r, visible, &label, &mut |x, y, ch, i| {
            draw_char(x, y, ch, i)
        });
    }

    fn draw_with<F>(
        &self,
        r: &Round,
        visible: i32,
        label: &F,
        put: &mut dyn FnMut(i32, i32, char, i32),
    ) where
        F: Fn(i32, &mut [u8]) -> &str,
    {
        if self.len <= 0 || visible <= 0 {
            return;
        }
        let sel = self.index.clamp(0, self.len - 1);
        let mid = r.widest_row();
        // Offsets from the selection, -(visible-1)/2 ..= visible/2. This
        // gives exactly `visible` rows whether visible is odd or even.
        let lo = -((visible - 1) / 2);
        let hi = visible / 2;
        for k in lo..=hi {
            let item = sel + k;
            if item < 0 || item >= self.len {
                continue;
            }
            let y = mid + k;
            let Some((x0, x1)) = r.row_span(y) else {
                continue;
            };
            let width = x1 - x0 + 1;

            // Fade by distance from the selection: the selection is the
            // inverse bar, then INK, DIM, and GHOST further out. That
            // gradient is what reads as a carousel rather than a menu.
            let (ink_for, selected) = match k.abs() {
                0 => (ink::INV, true),
                1 => (ink::INK, false),
                2 => (ink::DIM, false),
                _ => (ink::GHOST, false),
            };

            let mut buf = [0u8; 64];
            let text = label(item, &mut buf);
            let fitted = truncate_chars(text, width as usize);
            let n = fitted.chars().count() as i32;
            let x = match r.centre_x(y, n) {
                Some(x) => x,
                None => continue,
            };

            if selected {
                // The bar spans the whole visible row, not just the text.
                for cx in x0..=x1 {
                    put(cx, y, ' ', ink::INV);
                }
            }
            for (j, ch) in fitted.chars().enumerate() {
                put(x + j as i32, y, ch, ink_for);
            }
        }
    }
}

/// The longest prefix of `s` that is at most `max` characters.
fn truncate_chars(s: &str, max: usize) -> &str {
    match s.char_indices().nth(max) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// Fill a region with a dither of a given density (0..=4), using the
/// shade glyphs. Respects the circle.
///
/// Density 0 draws nothing and 4 is solid. Only cells inside each row's
/// visible span are touched, so the fill never bleeds under the bezel.
pub fn dither_arc(r: &Round, y0: i32, y1: i32, density: i32, ink: i32) {
    dither_arc_with(r, y0, y1, density, ink, &mut |x, y, ch, i| {
        draw_char(x, y, ch, i)
    });
}

fn dither_arc_with(
    r: &Round,
    y0: i32,
    y1: i32,
    density: i32,
    ink: i32,
    put: &mut dyn FnMut(i32, i32, char, i32),
) {
    let glyph = match density.clamp(0, 4) {
        0 => return,
        1 => '░',
        2 => '▒',
        3 => '▓',
        _ => '█',
    };
    for y in y0.max(0)..=y1.min(r.rows - 1) {
        if let Some((lo, hi)) = r.row_span(y) {
            for x in lo..=hi {
                put(x, y, glyph, ink);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The crate is no_std; the host test harness has std, so a Vec sink
    // is available here. Guest builds never see this module.
    extern crate std;
    use std::vec::Vec;

    /// Test sink: records every put call instead of touching the host.
    type Sink = Vec<(i32, i32, char, i32)>;

    fn numbered(i: i32, buf: &mut [u8]) -> &str {
        buf[0] = b'A' + i as u8;
        core::str::from_utf8(&buf[..1]).unwrap()
    }

    fn empty_label(_: i32, _: &mut [u8]) -> &str {
        ""
    }

    #[test]
    fn sin_known_values() {
        assert_eq!(sin_q12(0), 0);
        assert_eq!(sin_q12(30), 2048);
        assert_eq!(sin_q12(90), 4096);
        assert_eq!(sin_q12(180), 0);
        assert_eq!(sin_q12(270), -4096);
        assert_eq!(cos_q12(0), 4096);
        assert_eq!(cos_q12(90), 0);
        assert_eq!(sin_q12(360), 0);
        assert_eq!(sin_q12(-90), -4096);
    }

    #[test]
    fn sin_quadrant_signs() {
        assert!(sin_q12(45) > 0); // Q1
        assert!(sin_q12(135) > 0); // Q2
        assert!(sin_q12(225) < 0); // Q3
        assert!(sin_q12(315) < 0); // Q4
        assert!(cos_q12(45) > 0);
        assert!(cos_q12(135) < 0);
        assert!(cos_q12(225) < 0);
        assert!(cos_q12(315) > 0);
    }

    #[test]
    fn isqrt_values() {
        assert_eq!(isqrt(0), 0);
        assert_eq!(isqrt(1), 1);
        assert_eq!(isqrt(2), 1);
        assert_eq!(isqrt(15), 3);
        assert_eq!(isqrt(16), 4);
        assert_eq!(isqrt(17), 4);
        assert_eq!(isqrt(10000), 100);
        assert_eq!(isqrt(-5), 0);
        assert_eq!(isqrt(i32::MAX), 46340);
    }

    #[test]
    fn visible_centre_and_corners() {
        let r = Round::new(40, 26);
        assert!(r.visible(19, 12));
        assert!(!r.visible(0, 0));
        assert!(!r.visible(39, 0));
        assert!(!r.visible(0, 25));
        assert!(!r.visible(39, 25));
        assert!(!r.visible(-1, 0));
        assert!(!r.visible(40, 0));
    }

    #[test]
    fn row_span_narrow_at_edges_and_none_outside() {
        let r = Round::new(40, 26);
        let (a0, a1) = r.row_span(12).unwrap();
        let (t0, t1) = r.row_span(3).unwrap();
        let (b0, b1) = r.row_span(22).unwrap();
        assert!(t1 - t0 < a1 - a0);
        assert!(b1 - b0 < a1 - a0);
        assert_eq!(r.row_span(0), None);
        assert_eq!(r.row_span(25), None);
        assert_eq!(r.row_span(-1), None);
        assert_eq!(r.row_span(26), None);
    }

    #[test]
    fn row_span_agrees_with_visible() {
        for (cols, rows) in [(40, 26), (30, 30), (1, 1), (2, 3), (7, 4)] {
            let r = Round::new(cols, rows);
            for y in 0..rows {
                let span = r.row_span(y);
                for x in 0..cols {
                    let inside = span.is_some_and(|(a, b)| x >= a && x <= b);
                    assert_eq!(inside, r.visible(x, y), "{cols}x{rows} at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn widest_row_is_equator() {
        let r = Round::new(40, 26);
        let w = r.widest_row();
        assert!(w == 12 || w == 13);
        let (a, b) = r.row_span(w).unwrap();
        assert_eq!(b - a + 1, 40);
    }

    #[test]
    fn centre_x_rejects_wide_text() {
        let r = Round::new(40, 26);
        let (a, b) = r.row_span(3).unwrap();
        let width = b - a + 1;
        assert!(r.centre_x(3, width).is_some());
        assert_eq!(r.centre_x(3, width + 1), None);
        assert_eq!(r.centre_x(0, 1), None); // row outside the circle
        let x = r.centre_x(12, 10).unwrap();
        assert_eq!(x, (40 - 10) / 2);
    }

    #[test]
    fn dot_ring_quadrants() {
        let r = Round::new(40, 26);
        let ring = DotRing::new(12, 100);
        let (cx, cy) = r.centre_cell();
        let (tx, ty) = ring.dot_pos(&r, 0);
        assert!((tx - cx).abs() <= 1, "dot 0 x {tx} vs centre {cx}");
        assert!(ty < cy, "dot 0 should be above centre");
        let (rx, ry) = ring.dot_pos(&r, 3);
        assert!(rx > cx, "dot 3 should be on the right");
        assert!((ry - cy).abs() <= 1);
        let (bx, by) = ring.dot_pos(&r, 6);
        assert!((bx - cx).abs() <= 1 && by > cy);
        let (lx, ly) = ring.dot_pos(&r, 9);
        assert!(lx < cx && (ly - cy).abs() <= 1);
    }

    #[test]
    fn dot_ring_draw_stays_visible() {
        let r = Round::new(40, 26);
        let ring = DotRing::new(60, 110);
        let mut out = Sink::new();
        ring.draw_with(&r, 15, ink::INK, ink::GHOST, &mut |x, y, c, i| {
            out.push((x, y, c, i))
        });
        assert!(!out.is_empty());
        for (x, y, _, _) in &out {
            assert!(r.visible(*x, *y));
        }
    }

    #[test]
    fn carousel_wraps() {
        let mut c = Carousel::new(3);
        c.next();
        c.next();
        assert_eq!(c.index, 2);
        c.next();
        assert_eq!(c.index, 0);
        c.prev();
        assert_eq!(c.index, 2);
    }

    #[test]
    fn carousel_draw_clips_and_highlights() {
        let r = Round::new(40, 26);
        let c = Carousel::new(5);
        let mut out = Sink::new();
        c.draw_with(&r, 5, &numbered, &mut |x, y, ch, i| out.push((x, y, ch, i)));
        for (x, y, _, _) in &out {
            assert!(r.visible(*x, *y), "drew outside circle at {x},{y}");
        }
        assert!(out.iter().any(|p| p.3 == ink::INV));
        assert!(out.iter().any(|p| p.3 == ink::INK));
    }

    #[test]
    fn dither_respects_circle() {
        let r = Round::new(40, 26);
        let mut out = Sink::new();
        dither_arc_with(&r, 0, 25, 2, ink::GHOST, &mut |x, y, c, i| {
            out.push((x, y, c, i))
        });
        assert!(!out.is_empty());
        for (x, y, _, _) in &out {
            assert!(r.visible(*x, *y));
        }
    }

    #[test]
    fn degenerate_inputs_do_not_panic() {
        let mut out = Sink::new();
        let mut put = |x: i32, y: i32, c: char, i: i32| out.push((x, y, c, i));

        let empty = Carousel::new(0);
        empty.draw_with(&Round::new(40, 26), 5, &empty_label, &mut put);
        let mut e2 = Carousel::new(0);
        e2.next();
        e2.prev();

        let ring = DotRing::new(0, 100);
        ring.draw_with(&Round::new(40, 26), 3, ink::INK, ink::DIM, &mut put);
        ring.marker_with(&Round::new(40, 26), 2, '|', ink::INK, &mut put);
        let _ = ring.dot_pos(&Round::new(40, 26), 5);

        let one = Round::new(1, 1);
        assert!(one.visible(0, 0));
        assert_eq!(one.widest_row(), 0);
        let _ = one.row_span(0);
        dither_arc_with(&one, 0, 0, 4, ink::INK, &mut put);
        assert_eq!(Round::new(0, 0).widest_row(), 0);
        assert_eq!(Round::new(0, 0).centre_x(0, 1), None);
        assert!(out.iter().all(|p| p.0 == 0 && p.1 == 0));
    }
}
