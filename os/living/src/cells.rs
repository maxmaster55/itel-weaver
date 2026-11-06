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
