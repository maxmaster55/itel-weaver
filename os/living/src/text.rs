//! Sharp 6x12 text from the Terminus PSF2 font the watch daemon embeds
//! (`runtime/assets/ter-112n.psf`). 240 px / 6 = 40 columns of text, which
//! matches the 40-cell grid exactly: one character per cell column.

use crate::fb::Framebuffer;

static FONT: &[u8] = include_bytes!("../assets/ter-112n.psf");

pub const ADV: i32 = 6;
pub const LINE: i32 = 12;

struct Psf {
    header: usize,
    count: usize,
    bytes_per_glyph: usize,
    height: usize,
    width: usize,
}

const fn psf() -> Psf {
    const fn u32le(b: &[u8], o: usize) -> usize {
        (b[o] as usize) | (b[o + 1] as usize) << 8 | (b[o + 2] as usize) << 16 | (b[o + 3] as usize) << 24
    }
    // PSF2: magic 72 b5 4a 86, then version, headersize, flags, length,
    // charsize, height, width.
    Psf {
        header: u32le(FONT, 8),
        count: u32le(FONT, 16),
        bytes_per_glyph: u32le(FONT, 20),
        height: u32le(FONT, 24),
        width: u32le(FONT, 28),
    }
}

const P: Psf = psf();

fn glyph(ch: char) -> &'static [u8] {
    let mut i = ch as usize;
    if i >= P.count || !ch.is_ascii() {
        i = b'?' as usize;
    }
    let o = P.header + i * P.bytes_per_glyph;
    &FONT[o..o + P.bytes_per_glyph]
}

/// Draw one character with its top-left at `(x, y)` px.
pub fn put(fb: &mut Framebuffer, x: i32, y: i32, ch: char, c: [u8; 3]) {
    put565(fb, x, y, ch, crate::fb::rgb565(c));
}

/// `put` with the colour already in RGB565.
pub fn put565(fb: &mut Framebuffer, x: i32, y: i32, ch: char, c: u16) {
    let g = glyph(ch);
    let row_bytes = P.width.div_ceil(8);
    for ry in 0..P.height {
        for rx in 0..P.width {
            let byte = g[ry * row_bytes + rx / 8];
            if byte & (0x80 >> (rx % 8)) != 0 {
                fb.set565(x + rx as i32, y + ry as i32, c);
            }
        }
    }
}

/// Draw a single line; returns the x after the last character.
pub fn draw(fb: &mut Framebuffer, x: i32, y: i32, s: &str, c: [u8; 3]) -> i32 {
    let v = crate::fb::rgb565(c);
    let mut cx = x;
    for ch in s.chars() {
        put565(fb, cx, y, ch, v);
        cx += ADV;
    }
    cx
}

/// Width in pixels of a single line.
pub fn width(s: &str) -> i32 {
    s.chars().count() as i32 * ADV
}

/// Draw a line centred on `cx`.
pub fn centred(fb: &mut Framebuffer, cx: i32, y: i32, s: &str, c: [u8; 3]) {
    draw(fb, cx - width(s) / 2, y, s, c);
}

/// Draw a line ending at `right`.
pub fn right(fb: &mut Framebuffer, right: i32, y: i32, s: &str, c: [u8; 3]) {
    draw(fb, right - width(s), y, s, c);
}

/// Draw `s` word-wrapped into `cols` columns starting at `(x, y)`,
/// skipping the first `skip` wrapped lines and drawing at most `max`
/// lines. Returns the total number of wrapped lines (for scrolling).
pub fn wrap(
    fb: Option<&mut Framebuffer>,
    x: i32,
    y: i32,
    cols: usize,
    s: &str,
    skip: usize,
    max: usize,
    c: [u8; 3],
) -> usize {
    let mut fb = fb;
    let mut line = 0usize;
    let mut col = 0usize;
    let emit = |fb: &mut Option<&mut Framebuffer>, line: usize, col: usize, ch: char| {
        if line >= skip && line < skip + max {
            if let Some(fb) = fb.as_deref_mut() {
                put(fb, x + col as i32 * ADV, y + (line - skip) as i32 * LINE, ch, c);
            }
        }
    };
    for para in s.split('\n') {
        for word in para.split(' ') {
            let len = word.chars().count();
            if col > 0 && col + 1 + len > cols {
                line += 1;
                col = 0;
            } else if col > 0 {
                col += 1;
            }
            for ch in word.chars() {
                if col >= cols {
                    line += 1;
                    col = 0;
                }
                emit(&mut fb, line, col, ch);
                col += 1;
            }
        }
        line += 1;
        col = 0;
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_font_is_6x12() {
        assert_eq!((P.width, P.height), (6, 12));
        assert!(P.count >= 128);
    }

    #[test]
    fn wrap_counts_lines() {
        assert_eq!(wrap(None, 0, 0, 10, "hello world again", 0, 99, [0; 3]), 3);
        assert_eq!(wrap(None, 0, 0, 40, "a\nb", 0, 99, [0; 3]), 2);
    }
}
