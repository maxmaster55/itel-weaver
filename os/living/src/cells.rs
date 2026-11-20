//! The cell grid: 6 px pitch, 1 px seam, 40 x 53 cells on 240 x 320.

use crate::fb::Framebuffer;
use crate::rnd;

/// Pixels per cell (pitch).
pub const CS: i32 = 6;
/// Drawn size of a cell: the pitch minus the seam.
pub const CELL_PX: i32 = 5;
/// Cells across.
pub const COLS: i32 = 40;
/// Cells down (53 * 6 = 318; the last 2 px are seam).
pub const ROWS: i32 = 53;

/// Draw a cell at whole cell coordinates.
#[inline]
pub fn cell_at(fb: &mut Framebuffer, cx: i32, cy: i32, c: [u8; 3]) {
    fb.rect(cx * CS, cy * CS, CELL_PX, CELL_PX, c);
}

/// Draw a cell at fractional cell coordinates, snapped to whole pixels
/// (state may be fractional; geometry is always on the pixel grid).
#[inline]
pub fn cell(fb: &mut Framebuffer, cx: f32, cy: f32, c: [u8; 3]) {
    fb.rect(rnd(cx * CS as f32), rnd(cy * CS as f32), CELL_PX, CELL_PX, c);
}

/// The faint glow around a lit cell: what makes it read as light, not
/// paint. Three thin additive rings around a `size` px square at pixel
/// `(x, y)`: the seam ring at `a`/255 of the colour, then a half and a
/// fifth of that. Where lit cells touch, their rings add up, so the seams
/// inside a glyph glow a little brighter than its outline, like an LED
/// matrix. Draw halos first and the solid cells after them, so the cells
/// themselves stay crisp.
pub fn halo(fb: &mut Framebuffer, x: i32, y: i32, size: i32, c: [u8; 3], a: u32) {
    ring(fb, x - 1, y - 1, size + 2, c, a);
    ring(fb, x - 2, y - 2, size + 4, c, a / 2);
    ring(fb, x - 3, y - 3, size + 6, c, a / 5);
}

fn ring(fb: &mut Framebuffer, x: i32, y: i32, s: i32, c: [u8; 3], a: u32) {
    if a == 0 {
        return;
    }
    fb.add(x, y, s, 1, c, a);
    fb.add(x, y + s - 1, s, 1, c, a);
    fb.add(x, y + 1, 1, s - 2, c, a);
    fb.add(x + s - 1, y + 1, 1, s - 2, c, a);
}

/// `halo` for a whole cell at whole cell coordinates.
#[inline]
pub fn halo_at(fb: &mut Framebuffer, cx: i32, cy: i32, c: [u8; 3], a: u32) {
    halo(fb, cx * CS, cy * CS, CELL_PX, c, a);
}

/// A glowing cell: halo, then the cell.
#[inline]
pub fn cell_glow(fb: &mut Framebuffer, cx: i32, cy: i32, c: [u8; 3], a: u32) {
    halo_at(fb, cx, cy, c, a);
    cell_at(fb, cx, cy, c);
}

/// The glow strength for ordinary lit cells (text, icons, embers).
pub const GLOW: u32 = 36;

/// A cell drawn smaller than usual (`size` px), centred on its slot; used
/// for motes and for cells still in flight.
#[inline]
pub fn cell_sized(fb: &mut Framebuffer, cx: f32, cy: f32, size: i32, c: [u8; 3]) {
    let off = (CELL_PX - size) as f32 * 0.5;
    fb.rect(
        rnd(cx * CS as f32 + off),
        rnd(cy * CS as f32 + off),
        size,
        size,
        c,
    );
}
