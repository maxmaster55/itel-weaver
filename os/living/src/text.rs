//! Type, after the Glowgrid design system (maxmaster55/pixal_design_system):
//!
//! * **Body**: IBM Plex Sans, anti-aliased, in the user's three sizes
//!   (12/13/15 px). "Never set paragraphs in pixel type."
//! * **Label**: Silkscreen 8 px, upper case, letter-spaced. Status bar,
//!   softkeys, kickers.
//! * **Display**: Pixelify Sans Bold 16 px with a hard one-step shadow.
//!   Screen titles.
//! * **Code**: VT323 16 px and 32 px. Numbers, the dialer, terminals.
//!
//! The faces are rasterised once by `tools/gen_fonts.py` into small `.wf`
//! bitmap files (ASCII only; anything else draws as '?'). The fonts are
//! proportional, so measure with [`width`]; [`adv`] is only an average
//! advance for estimating columns.

use crate::fb::Framebuffer;
use crate::style;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Face {
    /// Running text in the user's size.
    Body,
    /// Silkscreen labels at 8 px (pass upper-case text, or use [`label`]).
    Label,
    /// Silkscreen at 16 px: softkeys.
    LabelBig,
    /// Pixelify Sans titles.
    Display,
    /// VT323 numbers and code.
    Code,
    /// VT323 at 32 px: big numbers.
    CodeBig,
}

static BODY: [&[u8]; 3] = [
    include_bytes!("../assets/body-12.wf"),
    include_bytes!("../assets/body-13.wf"),
    include_bytes!("../assets/body-15.wf"),
];
static LABEL: &[u8] = include_bytes!("../assets/label-8.wf");
static LABEL_BIG: &[u8] = include_bytes!("../assets/label-16.wf");
static DISPLAY: &[u8] = include_bytes!("../assets/display-16.wf");
static CODE: &[u8] = include_bytes!("../assets/code-16.wf");
static CODE_BIG: &[u8] = include_bytes!("../assets/code-32.wf");

pub const SIZES: [&str; 3] = ["Small", "Medium", "Large"];

pub fn set_size(i: usize) {
    style::set_size(i)
}

pub fn size() -> usize {
    style::size()
}

/// Run `f` with the small body size (fixed-size chrome).
pub fn small<R>(f: impl FnOnce() -> R) -> R {
    let old = size();
    set_size(0);
    let r = f();
    set_size(old);
    r
}

fn data(face: Face) -> &'static [u8] {
    match face {
        Face::Body => BODY[size()],
        Face::Label => LABEL,
        Face::LabelBig => LABEL_BIG,
        Face::Display => DISPLAY,
        Face::Code => CODE,
        Face::CodeBig => CODE_BIG,
    }
}

#[derive(Clone, Copy)]
struct Glyph {
    adv: i32,
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    bits: &'static [u8],
}

const HEAD: usize = 8;
const REC: usize = 8;

fn glyph(f: &'static [u8], ch: char) -> Glyph {
    let first = f[6] as u32;
    let count = f[7] as u32;
    let mut i = match ch {
        '\t' => ' ' as u32,
        // Other control characters (a stray '\r' from "\r\n") draw as
        // nothing rather than '?'.
        c if (c as u32) < 32 => return Glyph { adv: 0, x: 0, y: 0, w: 0, h: 0, bits: &[] },
        c => c as u32,
    };
    if i < first || i >= first + count {
        i = '?' as u32;
    }
    let r = HEAD + (i - first) as usize * REC;
    let w = f[r + 3] as usize;
    let h = f[r + 4] as usize;
    let off = HEAD + count as usize * REC + (f[r + 6] as usize | (f[r + 7] as usize) << 8);
    let len = w.div_ceil(2) * h;
    Glyph {
        adv: f[r] as i32,
        x: f[r + 1] as i8 as i32,
        y: f[r + 2] as i8 as i32,
        w,
        h,
        bits: f.get(off..off + len).unwrap_or(&[]),
    }
}

/// Line height of a face.
pub fn line_of(face: Face) -> i32 {
    data(face)[4] as i32
}

/// Pixels from one line to the next in the current body size.
pub fn line() -> i32 {
    line_of(Face::Body)
}

/// Average advance of the body face (the width of 'n'): use it only to
/// estimate how many characters fit.
pub fn adv() -> i32 {
    glyph(data(Face::Body), 'n').adv.max(1)
}

/// Width in pixels of a single line in `face`.
pub fn width_of(face: Face, s: &str) -> i32 {
    let f = data(face);
    s.chars().map(|c| glyph(f, c).adv).sum()
}

/// Width of a single line of body text.
pub fn width(s: &str) -> i32 {
    width_of(Face::Body, s)
}

#[inline]
fn blend565(d: u16, s: u16, a: u32) -> u16 {
    // a in 0..=15
    let (d, s) = (d as u32, s as u32);
    let r = ((d >> 11) * (15 - a) + (s >> 11) * a) / 15;
    let g = ((d >> 5 & 0x3f) * (15 - a) + (s >> 5 & 0x3f) * a) / 15;
    let b = ((d & 0x1f) * (15 - a) + (s & 0x1f) * a) / 15;
    (r << 11 | g << 5 | b) as u16
}

fn put_glyph(fb: &mut Framebuffer, x: i32, y: i32, g: &Glyph, c: u16) {
    let rb = g.w.div_ceil(2);
    for ry in 0..g.h {
        let py = y + g.y + ry as i32;
        if py < 0 || py >= crate::H as i32 {
            continue;
        }
        let row = py as usize * crate::W;
        for rx in 0..g.w {
            let px = x + g.x + rx as i32;
            if px < 0 || px >= crate::W as i32 {
                continue;
            }
            let byte = g.bits.get(ry * rb + rx / 2).copied().unwrap_or(0);
            let a = if rx % 2 == 0 { byte >> 4 } else { byte & 0xF } as u32;
            if a == 0 {
                continue;
            }
            let p = &mut fb.px[row + px as usize];
            *p = if a == 15 { c } else { blend565(*p, c, a) };
        }
    }
}

/// Draw one line in `face`; returns the x after the last character.
pub fn draw_face(fb: &mut Framebuffer, face: Face, x: i32, y: i32, s: &str, c: [u8; 3]) -> i32 {
    let f = data(face);
    let v = crate::fb::rgb565(c);
    let mut cx = x;
    for ch in s.chars() {
        let g = glyph(f, ch);
        put_glyph(fb, cx, y, &g, v);
        cx += g.adv;
    }
    cx
}

/// Draw one character of body text with its cell's top-left at `(x, y)`.
pub fn put(fb: &mut Framebuffer, x: i32, y: i32, ch: char, c: [u8; 3]) {
    let g = glyph(data(Face::Body), ch);
    put_glyph(fb, x, y, &g, crate::fb::rgb565(c));
}

/// Draw a single line of body text; returns the x after the last character.
pub fn draw(fb: &mut Framebuffer, x: i32, y: i32, s: &str, c: [u8; 3]) -> i32 {
    draw_face(fb, Face::Body, x, y, s, c)
}

/// Draw a line of body text centred on `cx`.
pub fn centred(fb: &mut Framebuffer, cx: i32, y: i32, s: &str, c: [u8; 3]) {
    draw(fb, cx - width(s) / 2, y, s, c);
}

/// Draw a line of body text ending at `right`.
pub fn right(fb: &mut Framebuffer, right: i32, y: i32, s: &str, c: [u8; 3]) {
    draw(fb, right - width(s), y, s, c);
}

/// A Silkscreen label: upper-cased on the fly. Returns the end x.
pub fn label(fb: &mut Framebuffer, x: i32, y: i32, s: &str, c: [u8; 3]) -> i32 {
    label_in(fb, Face::Label, x, y, s, c)
}

/// [`label`] in another face (e.g. [`Face::LabelBig`]).
pub fn label_in(fb: &mut Framebuffer, face: Face, x: i32, y: i32, s: &str, c: [u8; 3]) -> i32 {
    let f = data(face);
    let v = crate::fb::rgb565(c);
    let mut cx = x;
    for ch in s.chars() {
        let g = glyph(f, ch.to_ascii_uppercase());
        put_glyph(fb, cx, y, &g, v);
        cx += g.adv;
    }
    cx
}

/// Width of a label (upper-cased).
pub fn label_width(s: &str) -> i32 {
    label_width_in(Face::Label, s)
}

/// Width of a label in `face`.
pub fn label_width_in(face: Face, s: &str) -> i32 {
    let f = data(face);
    s.chars().map(|c| glyph(f, c.to_ascii_uppercase()).adv).sum::<i32>() - if s.is_empty() { 0 } else { 1 }
}

/// A display title with Glowgrid's hard one-step drop shadow.
pub fn display(fb: &mut Framebuffer, x: i32, y: i32, s: &str, c: [u8; 3], shadow: [u8; 3]) -> i32 {
    draw_face(fb, Face::Display, x + 1, y + 1, s, shadow);
    draw_face(fb, Face::Display, x, y, s, c)
}

/// The longest prefix of `s` that fits in `px` pixels of body text, with
/// "..." appended when it had to be cut.
pub fn fit(s: &str, px: i32) -> alloc::borrow::Cow<'_, str> {
    if width(s) <= px {
        return alloc::borrow::Cow::Borrowed(s);
    }
    if px < width("...") {
        return alloc::borrow::Cow::Borrowed("");
    }
    let f = data(Face::Body);
    let room = px - width("...");
    let mut w = 0;
    let mut end = 0;
    for (i, ch) in s.char_indices() {
        w += glyph(f, ch).adv;
        if w > room {
            break;
        }
        end = i + ch.len_utf8();
    }
    let mut out = alloc::string::String::from(s[..end].trim_end());
    out.push_str("...");
    alloc::borrow::Cow::Owned(out)
}

/// Draw `s` word-wrapped into about `cols` average columns (`cols * adv()`
/// pixels, never past the right edge) starting at `(x, y)`, skipping the
/// first `skip` wrapped lines and drawing at most `max` lines. Returns the
/// total number of wrapped lines (for scrolling).
#[allow(clippy::too_many_arguments)]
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
    let lh = line();
    let f = data(Face::Body);
    let maxw = (cols as i32 * adv()).min(crate::fb::W as i32 - x).max(adv());
    let space = glyph(f, ' ').adv;
    let v = crate::fb::rgb565(c);
    let mut line = 0usize;
    let mut pen = 0i32;
    let emit = |fb: &mut Option<&mut Framebuffer>, line: usize, pen: i32, g: &Glyph| {
        if line >= skip && line < skip + max {
            if let Some(fb) = fb.as_deref_mut() {
                put_glyph(fb, x + pen, y + (line - skip) as i32 * lh, g, v);
            }
        }
    };
    for para in s.split('\n') {
        for word in para.split(' ') {
            let ww: i32 = word.chars().map(|ch| glyph(f, ch).adv).sum();
            if pen > 0 && pen + space + ww > maxw {
                line += 1;
                pen = 0;
            } else if pen > 0 {
                pen += space;
            }
            for ch in word.chars() {
                let g = glyph(f, ch);
                if pen > 0 && pen + g.adv > maxw {
                    line += 1;
                    pen = 0;
                }
                emit(&mut fb, line, pen, &g);
                pen += g.adv;
            }
        }
        line += 1;
        pen = 0;
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faces_load() {
        for face in [Face::Label, Face::LabelBig, Face::Display, Face::Code, Face::CodeBig] {
            let f = data(face);
            assert_eq!(&f[..3], b"WF1");
            assert!(glyph(f, 'A').w > 0 && glyph(f, 'A').bits.iter().any(|&b| b != 0));
        }
        for &f in BODY.iter() {
            assert!(glyph(f, 'A').w > 0);
        }
        let lines: [i32; 3] = core::array::from_fn(|i| BODY[i][4] as i32);
        assert!(lines[0] < lines[1] && lines[1] < lines[2]);
    }

    #[test]
    fn non_ascii_is_question_mark() {
        let f = data(Face::Label);
        assert_eq!(glyph(f, 'é').adv, glyph(f, '?').adv);
        assert_eq!(width_of(Face::Body, "a\r"), width_of(Face::Body, "a"));
        assert_eq!(width_of(Face::Body, "\t"), width_of(Face::Body, " "));
    }

    #[test]
    fn wrap_counts_lines() {
        assert_eq!(wrap(None, 0, 0, 40, "a\nb", 0, 99, [0; 3]), 2);
        let n = wrap(None, 0, 0, 10, "hello world again and again", 0, 99, [0; 3]);
        assert!(n >= 2, "{n}");
        // A word wider than the line is split, never drawn past the edge.
        assert!(wrap(None, 0, 0, 3, "abcdefghijklmnop", 0, 99, [0; 3]) >= 3);
    }

    #[test]
    fn fit_cuts() {
        assert_eq!(fit("hi", 100), "hi");
        let s = fit("a very long line of text that will not fit", 60);
        assert!(s.ends_with("...") && width(&s) <= 60);
        assert_eq!(fit("long enough to cut", 2), "");
    }
}
