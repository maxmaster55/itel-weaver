//! Sharp 6x12 text from the Terminus PSF2 font the watch daemon embeds
//! (`runtime/assets/ter-112n.psf`). 240 px / 6 = 40 columns of text, which
//! matches the 40-cell grid exactly: one character per cell column.

#[cfg(not(feature = "ext-state"))]
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::fb::Framebuffer;

/// Three sizes of Terminus (SIL OFL 1.1): 6x12 (40 columns), 8x14 and
/// 8x16 (30 columns). The 14/16 px files are converted from terminus-font
/// 4.49.1 by `tools/psf1_to_ascii_psf2.py`.
static FONTS: [&[u8]; 3] = [
    include_bytes!("../assets/ter-112n.psf"),
    include_bytes!("../assets/ter-114n.psf"),
    include_bytes!("../assets/ter-116n.psf"),
];

/// The user's text size (Settings > Display). Bars stay small; see `small`.
///
/// This is the only mutable static in `wp-living`/`wp-shell`. The MOCOR
/// UserImg blob is demand-paged read-only memory (docs/15), so it may hold
/// no writable section at all. With the `ext-state` feature the size lives
/// in the host's state block instead: the host defines
/// `wp_text_size_slot`, returning a pointer to one `usize` inside that
/// block. The block is zeroed when it is allocated, so the default is 0
/// (Small), exactly like the static. The simulator and the RAM build keep
/// the static (feature off).
#[cfg(not(feature = "ext-state"))]
static SIZE: AtomicUsize = AtomicUsize::new(0);

#[cfg(feature = "ext-state")]
extern "C" {
    fn wp_text_size_slot() -> *mut usize;
}

pub const SIZES: [&str; 3] = ["Small", "Medium", "Large"];

pub fn set_size(i: usize) {
    #[cfg(not(feature = "ext-state"))]
    SIZE.store(i.min(2), Ordering::Relaxed);
    #[cfg(feature = "ext-state")]
    // SAFETY: the host returns a valid, aligned slot for the whole run;
    // only the P_APP thread draws, so there is no concurrent access.
    unsafe {
        *wp_text_size_slot() = i.min(2)
    };
}

pub fn size() -> usize {
    #[cfg(not(feature = "ext-state"))]
    let s = SIZE.load(Ordering::Relaxed);
    #[cfg(feature = "ext-state")]
    // SAFETY: see `set_size`.
    let s = unsafe { *wp_text_size_slot() };
    // Clamp: FONTS is indexed with this, so a bad slot can never index out
    // of bounds (that would panic and drop WeaverOS to pass-through).
    s.min(2)
}

/// Run `f` with the small font (status bar, softkeys, fixed-size chrome).
pub fn small<R>(f: impl FnOnce() -> R) -> R {
    let old = size();
    set_size(0);
    let r = f();
    set_size(old);
    r
}

#[derive(Clone, Copy)]
struct Psf {
    font: &'static [u8],
    header: usize,
    count: usize,
    bytes_per_glyph: usize,
    height: usize,
    width: usize,
}

const fn psf(font: &'static [u8]) -> Psf {
    const fn u32le(b: &[u8], o: usize) -> usize {
        (b[o] as usize) | (b[o + 1] as usize) << 8 | (b[o + 2] as usize) << 16 | (b[o + 3] as usize) << 24
    }
    // PSF2: magic 72 b5 4a 86, then version, headersize, flags, length,
    // charsize, height, width.
    Psf {
        font,
        header: u32le(font, 8),
        count: u32le(font, 16),
        bytes_per_glyph: u32le(font, 20),
        height: u32le(font, 24),
        width: u32le(font, 28),
    }
}

const PS: [Psf; 3] = [psf(FONTS[0]), psf(FONTS[1]), psf(FONTS[2])];

fn cur() -> &'static Psf {
    &PS[size()]
}

/// Pixels from one character to the next in the current size.
pub fn adv() -> i32 {
    cur().width as i32
}

/// Pixels from one line to the next in the current size.
pub fn line() -> i32 {
    cur().height as i32
}

fn glyph(p: &Psf, ch: char) -> &'static [u8] {
    let mut i = ch as usize;
    if i >= p.count || !ch.is_ascii() {
        i = b'?' as usize;
    }
    let o = p.header + i * p.bytes_per_glyph;
    &p.font[o..o + p.bytes_per_glyph]
}

/// Draw one character with its top-left at `(x, y)` px.
pub fn put(fb: &mut Framebuffer, x: i32, y: i32, ch: char, c: [u8; 3]) {
    put565(fb, x, y, ch, crate::fb::rgb565(c));
}

/// `put` with the colour already in RGB565.
pub fn put565(fb: &mut Framebuffer, x: i32, y: i32, ch: char, c: u16) {
    let p = cur();
    let g = glyph(p, ch);
    let row_bytes = p.width.div_ceil(8);
    for ry in 0..p.height {
        for rx in 0..p.width {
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
        cx += adv();
    }
    cx
}

/// Width in pixels of a single line.
pub fn width(s: &str) -> i32 {
    s.chars().count() as i32 * adv()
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
    // Never wrap past the right edge, whatever the size.
    let (adv, lh) = (adv(), line());
    let cols = cols.min(((crate::fb::W as i32 - x).max(adv) / adv) as usize).max(1);
    let mut line = 0usize;
    let mut col = 0usize;
    let emit = |fb: &mut Option<&mut Framebuffer>, line: usize, col: usize, ch: char| {
        if line >= skip && line < skip + max {
            if let Some(fb) = fb.as_deref_mut() {
                put(fb, x + col as i32 * adv, y + (line - skip) as i32 * lh, ch, c);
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
    fn the_three_sizes() {
        let dims: [(usize, usize); 3] = core::array::from_fn(|i| (PS[i].width, PS[i].height));
        assert_eq!(dims, [(6, 12), (8, 14), (8, 16)]);
        assert!(PS.iter().all(|p| p.count >= 128));
        // 'A' must not be blank in any size (the conversion kept ASCII order).
        assert!(PS.iter().all(|p| glyph(p, 'A').iter().any(|&b| b != 0)));
    }

    #[test]
    fn wrap_counts_lines() {
        assert_eq!(wrap(None, 0, 0, 10, "hello world again", 0, 99, [0; 3]), 3);
        assert_eq!(wrap(None, 0, 0, 40, "a\nb", 0, 99, [0; 3]), 2);
    }
}
