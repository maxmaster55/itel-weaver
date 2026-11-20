//! The living pixel typeface: 3x5 glyphs set in cells.
//!
//! Copied from the watch shell (`living/pixel.rs`) so the phone's clock and
//! titles are the same type as the watch's. At scale 1 a glyph is 3x5
//! cells (18x30 px); at scale 2 it is 36x60 px.

use crate::cells::{cell_at, halo_at};
use crate::fb::Framebuffer;

pub fn rows(ch: char) -> [u8; 5] {
    match ch.to_ascii_uppercase() {
        'A' => [0b010, 0b101, 0b111, 0b101, 0b101],
        'B' => [0b110, 0b101, 0b110, 0b101, 0b110],
        'C' => [0b011, 0b100, 0b100, 0b100, 0b011],
        'D' => [0b110, 0b101, 0b101, 0b101, 0b110],
        'E' => [0b111, 0b100, 0b110, 0b100, 0b111],
        'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'G' => [0b011, 0b100, 0b101, 0b101, 0b011],
        'H' => [0b101, 0b101, 0b111, 0b101, 0b101],
        'I' => [0b111, 0b010, 0b010, 0b010, 0b111],
        'J' => [0b001, 0b001, 0b101, 0b101, 0b010],
        'K' => [0b101, 0b110, 0b110, 0b101, 0b101],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'M' => [0b101, 0b111, 0b111, 0b101, 0b101],
        'N' => [0b110, 0b101, 0b101, 0b101, 0b101],
        'O' => [0b010, 0b101, 0b101, 0b101, 0b010],
        'P' => [0b110, 0b101, 0b110, 0b100, 0b100],
        'Q' => [0b010, 0b101, 0b101, 0b011, 0b001],
        'R' => [0b110, 0b101, 0b110, 0b101, 0b101],
        'S' => [0b011, 0b100, 0b010, 0b001, 0b110],
        'T' => [0b111, 0b010, 0b010, 0b010, 0b010],
        'U' => [0b101, 0b101, 0b101, 0b101, 0b111],
        'V' => [0b101, 0b101, 0b101, 0b101, 0b010],
        'W' => [0b101, 0b101, 0b111, 0b111, 0b101],
        'X' => [0b101, 0b101, 0b010, 0b101, 0b101],
        'Y' => [0b101, 0b101, 0b010, 0b010, 0b010],
        'Z' => [0b111, 0b001, 0b010, 0b100, 0b111],
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b001, 0b001],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        '%' => [0b101, 0b001, 0b010, 0b100, 0b101],
        '/' => [0b001, 0b001, 0b010, 0b100, 0b100],
        ':' => [0b000, 0b010, 0b000, 0b010, 0b000],
        '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
        '+' => [0b000, 0b010, 0b111, 0b010, 0b000],
        '.' => [0b000, 0b000, 0b000, 0b000, 0b010],
        '?' => [0b110, 0b001, 0b010, 0b000, 0b010],
        '!' => [0b010, 0b010, 0b010, 0b000, 0b010],
        _ => [0; 5],
    }
}

/// Cells a string occupies at scale `s` (no trailing gap).
pub fn advance(s: i32, text: &str) -> i32 {
    let n = text.chars().count() as i32;
    if n == 0 {
        0
    } else {
        n * 4 * s - s
    }
}

/// Call `f(cx, cy)` for every lit cell of `text` set at `(x0, y0)` cells.
/// The flock uses this to know where cells should land.
pub fn for_each_cell(x0: i32, y0: i32, s: i32, text: &str, mut f: impl FnMut(i32, i32)) {
    let mut x = x0;
    for ch in text.chars() {
        let r = rows(ch);
        for (ry, row) in r.iter().enumerate() {
            for c in 0..3 {
                // Bit 2 is the left column.
                if row & (0b100 >> c) == 0 {
                    continue;
                }
                for dx in 0..s {
                    for dy in 0..s {
                        f(x + c * s + dx, y0 + ry as i32 * s + dy);
                    }
                }
            }
        }
        x += 4 * s;
    }
}

/// Draw `text` statically in cells.
pub fn text(fb: &mut Framebuffer, x0: i32, y0: i32, s: i32, text: &str, c: [u8; 3]) {
    for_each_cell(x0, y0, s, text, |x, y| cell_at(fb, x, y, c));
}

/// Draw `text` with a faint glow around every lit cell (see
/// [`cells::halo`]). All halos go down first, then the cells, so the
/// glyphs stay sharp. `a` is the glow strength; [`cells::GLOW`] is the
/// usual one.
pub fn text_glow(fb: &mut Framebuffer, x0: i32, y0: i32, s: i32, t: &str, c: [u8; 3], a: u32) {
    for_each_cell(x0, y0, s, t, |x, y| halo_at(fb, x, y, c, a));
    text(fb, x0, y0, s, t, c);
}

/// Draw `text` centred on the grid horizontally.
pub fn text_centred(fb: &mut Framebuffer, y0: i32, s: i32, t: &str, c: [u8; 3]) {
    let x0 = (crate::cells::COLS - advance(s, t)) / 2;
    text(fb, x0, y0, s, t, c);
}

/// [`text_glow`], centred on the grid horizontally.
pub fn text_centred_glow(fb: &mut Framebuffer, y0: i32, s: i32, t: &str, c: [u8; 3], a: u32) {
    let x0 = (crate::cells::COLS - advance(s, t)) / 2;
    text_glow(fb, x0, y0, s, t, c, a);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advance_counts_columns_and_gaps() {
        assert_eq!(advance(1, "OFF"), 11);
        assert_eq!(advance(2, "42"), 14);
        assert_eq!(advance(1, ""), 0);
    }

    #[test]
    fn one_is_lit_where_expected() {
        let mut lit = alloc::vec::Vec::new();
        for_each_cell(0, 0, 1, "1", |x, y| lit.push((x, y)));
        // Row 0 of '1' is 0b010: only the middle column.
        assert!(lit.contains(&(1, 0)));
        assert!(!lit.contains(&(0, 0)));
        // Row 4 is 0b111.
        assert!(lit.contains(&(0, 4)) && lit.contains(&(2, 4)));
    }
}
