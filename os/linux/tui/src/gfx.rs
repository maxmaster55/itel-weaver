//! The canvas: 240x320 RGB565 pixels with an origin offset and a clip
//! rectangle (screens draw in their own coordinates; transitions move them),
//! the console fonts, icon masks and a few drawing primitives in a terminal
//! style (1 px lines, rounded corners, block digits).

#![allow(dead_code)]

pub mod assets {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

pub const W: i32 = 240;
pub const H: i32 = 320;

/// 0xRRGGBB
pub type Rgb = u32;

/// The nearest RGB565 colour. Rounding, not truncating: truncation drops
/// red and blue up to a whole 5-bit step but green only half as far, so
/// light neutrals turned pink (Rune light's ground, #f0f1f4, showed as a
/// magenta-tinted #f7f3f7).
#[inline]
pub fn c565(c: Rgb) -> u16 {
    let ch = |v: u32, max: u32| ((v & 0xff) * max + 127) / 255;
    ((ch(c >> 16, 31) << 11) | (ch(c >> 8, 63) << 5) | ch(c, 31)) as u16
}
#[inline]
fn rgb_of(p: u16) -> (u32, u32, u32) {
    let r = (p >> 11) as u32 & 31;
    let g = (p >> 5) as u32 & 63;
    let b = p as u32 & 31;
    ((r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2))
}
/// `src` over `dst` in RGB565 at alpha `a` (0..=255): the three channels
/// spread into one word (green high, red and blue low) blend with one
/// multiply, at 1/32 steps.
#[inline]
fn blend565(dst: u16, src: u16, a: u32) -> u16 {
    let a = (a + 4) >> 3;
    let d = (dst as u32 | (dst as u32) << 16) & 0x07e0_f81f;
    let s = (src as u32 | (src as u32) << 16) & 0x07e0_f81f;
    let r = (s.wrapping_sub(d).wrapping_mul(a) >> 5).wrapping_add(d) & 0x07e0_f81f;
    (r | r >> 16) as u16
}
/// a over b, a in 0..=255
pub fn mix(a: Rgb, b: Rgb, t: u32) -> Rgb {
    let f = |s: u32| -> u32 { (((a >> s) & 255) * t + ((b >> s) & 255) * (255 - t)) / 255 };
    (f(16) << 16) | (f(8) << 8) | f(0)
}

/// One glyph in a face's atlas: advance in 1/4 px, offsets from the pen on
/// the baseline, size and where its coverage starts.
pub struct Glyph {
    pub c: u32,
    pub adv: u16,
    pub x: i16,
    pub y: i16,
    pub w: u16,
    pub h: u16,
    pub off: u32,
}
/// A face's coverage bytes: deflated in the binary by build.rs and inflated
/// the first time the face is drawn (the atlases are 220 KB raw, 89 KB
/// deflated, and a face no screen shows, most often an Arabic one, never
/// takes RAM).
pub struct Atlas {
    z: &'static [u8],
    len: usize,
    raw: std::sync::OnceLock<Box<[u8]>>,
}
impl Atlas {
    pub const fn new(z: &'static [u8], len: usize) -> Atlas {
        Atlas { z, len, raw: std::sync::OnceLock::new() }
    }
    pub fn get(&self) -> &[u8] {
        self.raw.get_or_init(|| {
            let v = miniz_oxide::inflate::decompress_to_vec_with_limit(self.z, self.len).unwrap_or_default();
            // build.rs made it: anything else is a bad build; blank, not a crash
            if v.len() == self.len {
                v.into()
            } else {
                vec![0; self.len].into()
            }
        })
    }
}

/// A rasterised face (build.rs).
pub struct Face {
    pub ascent: i32,
    pub descent: i32,
    pub glyphs: &'static [Glyph],
    pub alpha: Atlas,
    /// where characters this face lacks come from (the Arabic faces)
    pub ext: Option<&'static Face>,
}
impl Face {
    /// The glyph and the face whose atlas holds it.
    pub fn get(&self, ch: char) -> Option<(&Glyph, &Face)> {
        let c = ch as u32;
        // the ASCII faces are in order from the space
        if let Some(g) = c.checked_sub(32).and_then(|i| self.glyphs.get(i as usize)) {
            if g.c == c {
                return Some((g, self));
            }
        }
        if let Some(g) = self.glyphs.iter().find(|g| g.c == c) {
            return Some((g, self));
        }
        self.ext.and_then(|e| e.get(ch))
    }
    fn adv(&self, ch: char) -> i32 {
        self.get(ch).map_or(24, |g| g.0.adv as i32)
    }
}
/// Width of `s` in face `f`, px (shaped: Arabic is measured as drawn).
pub fn tw(f: &Face, s: &str) -> i32 {
    let q: i32 = if crate::arabic::has_rtl(s) {
        crate::arabic::shape_logical(s).into_iter().map(|ch| f.adv(ch)).sum()
    } else {
        s.chars().map(|ch| f.adv(ch)).sum()
    };
    (q + 2) / 4
}
/// true if `s` reads right to left (its first strong letter is Arabic):
/// screens right-align such text in its box.
pub fn rtl(s: &str) -> bool {
    crate::arabic::has_rtl(s) && crate::arabic::rtl_para(s)
}
/// `s` cut at its logical end with "…" to fit `maxw` px in `f` (as it is
/// when it fits).
pub fn fit(f: &Face, s: &str, maxw: i32) -> String {
    if tw(f, s) <= maxw {
        return s.to_string();
    }
    let ell = f.adv('\u{2026}');
    let max4 = maxw * 4;
    let mut cut = String::new();
    if crate::arabic::has_rtl(s) {
        // Arabic forms change at the cut: measure the shaped prefixes
        for ch in s.chars() {
            cut.push(ch);
            if tw(f, &cut) * 4 + ell > max4 {
                cut.pop();
                break;
            }
        }
    } else {
        let mut acc = 0;
        for ch in s.chars() {
            acc += f.adv(ch);
            if acc + ell > max4 {
                break;
            }
            cut.push(ch);
        }
    }
    let t = cut.trim_end().len();
    cut.truncate(t);
    cut.push('\u{2026}');
    cut
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }
}

pub struct Canvas {
    pub px: Vec<u16>,
    ox: i32,
    oy: i32,
    clip: Rect,
}

pub enum Font {
    Small, // 6x10
    Big,   // 8x16
}

impl Canvas {
    pub fn new() -> Self {
        Canvas { px: vec![0; (W * H) as usize], ox: 0, oy: 0, clip: Rect::new(0, 0, W, H) }
    }
    /// Draw from here on with (0,0) at (x,y) of the screen, clipped to r
    /// (screen coordinates).
    pub fn view(&mut self, x: i32, y: i32, r: Rect) {
        self.ox = x;
        self.oy = y;
        let x0 = r.x.max(0);
        let y0 = r.y.max(0);
        let x1 = (r.x + r.w).min(W);
        let y1 = (r.y + r.h).min(H);
        self.clip = Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0));
    }
    /// Narrow the clip to a rectangle in local coordinates; returns the old
    /// clip for `restore_clip`.
    pub fn clip_local(&mut self, x: i32, y: i32, w: i32, h: i32) -> Rect {
        let old = self.clip;
        let x0 = (x + self.ox).max(old.x);
        let y0 = (y + self.oy).max(old.y);
        let x1 = (x + self.ox + w).min(old.x + old.w);
        let y1 = (y + self.oy + h).min(old.y + old.h);
        self.clip = Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0));
        old
    }
    pub fn restore_clip(&mut self, r: Rect) {
        self.clip = r;
    }
    pub fn reset(&mut self) {
        self.view(0, 0, Rect::new(0, 0, W, H));
    }

    #[inline]
    fn put(&mut self, x: i32, y: i32, c: u16) {
        let (x, y) = (x + self.ox, y + self.oy);
        let k = self.clip;
        if x >= k.x && y >= k.y && x < k.x + k.w && y < k.y + k.h {
            self.px[(y * W + x) as usize] = c;
        }
    }
    #[inline]
    fn blend(&mut self, x: i32, y: i32, c: Rgb, a: u32) {
        if a == 0 {
            return;
        }
        let (x, y) = (x + self.ox, y + self.oy);
        let k = self.clip;
        if x >= k.x && y >= k.y && x < k.x + k.w && y < k.y + k.h {
            let i = (y * W + x) as usize;
            self.px[i] = if a >= 255 { c565(c) } else { blend565(self.px[i], c565(c), a) };
        }
    }
    /// The part of the local box (x, y, w, h) inside the clip, in screen
    /// coordinates: (x0, y0, x1, y1), empty when x0 >= x1 or y0 >= y1.
    #[inline]
    fn clipped(&self, x: i32, y: i32, w: i32, h: i32) -> (i32, i32, i32, i32) {
        let k = self.clip;
        ((x + self.ox).max(k.x), (y + self.oy).max(k.y), (x + self.ox + w).min(k.x + k.w), (y + self.oy + h).min(k.y + k.h))
    }
    /// An 8-bit coverage mask (`w` wide, rows from `off`) in colour `c` with
    /// its top left at local (x, y): clipped once, then straight loops.
    fn mask(&mut self, x: i32, y: i32, w: i32, h: i32, alpha: &[u8], off: usize, c: Rgb) {
        let (x0, y0, x1, y1) = self.clipped(x, y, w, h);
        if x0 >= x1 {
            return;
        }
        let v = c565(c);
        let (sx, sy) = (x + self.ox, y + self.oy);
        for yy in y0..y1 {
            let src = off + ((yy - sy) * w + (x0 - sx)) as usize;
            let row = &mut self.px[(yy * W + x0) as usize..(yy * W + x1) as usize];
            for (p, &a) in row.iter_mut().zip(&alpha[src..]) {
                match a {
                    0 => {}
                    255 => *p = v,
                    a => *p = blend565(*p, v, a as u32),
                }
            }
        }
    }
    /// Anti-aliased filled rounded rectangle (radius r), alpha 0..=255.
    pub fn rr(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: Rgb, a: u32) {
        let r = r.min(w / 2).min(h / 2).max(0);
        if a >= 255 {
            // straight middle and sides solid, corners shaded
            self.fill(x + r, y, w - 2 * r, h, c);
            self.fill(x, y + r, r, h - 2 * r, c);
            self.fill(x + w - r, y + r, r, h - 2 * r, c);
        } else {
            self.fill_a(x + r, y, w - 2 * r, h, c, a);
            self.fill_a(x, y + r, r, h - 2 * r, c, a);
            self.fill_a(x + w - r, y + r, r, h - 2 * r, c, a);
        }
        let rf = r as f32;
        for yy in 0..r {
            for xx in 0..r {
                let (dx, dy) = (rf - xx as f32 - 0.5, rf - yy as f32 - 0.5);
                let cov = (rf - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let al = (cov * a.min(255) as f32) as u32;
                self.blend(x + xx, y + yy, c, al);
                self.blend(x + w - 1 - xx, y + yy, c, al);
                self.blend(x + xx, y + h - 1 - yy, c, al);
                self.blend(x + w - 1 - xx, y + h - 1 - yy, c, al);
            }
        }
    }
    /// Anti-aliased rounded outline, `th` px thick, inside the box.
    pub fn rr_ring(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, th: f32, c: Rgb) {
        let r = r.min(w / 2).min(h / 2).max(0);
        let t = th.ceil() as i32;
        let solid = (th >= 1.0) as u32 * 255;
        if solid > 0 {
            for k in 0..t.min(th as i32) {
                self.fill(x + r, y + k, w - 2 * r, 1, c);
                self.fill(x + r, y + h - 1 - k, w - 2 * r, 1, c);
                self.fill(x + k, y + r, 1, h - 2 * r, c);
                self.fill(x + w - 1 - k, y + r, 1, h - 2 * r, c);
            }
        }
        let rf = r as f32;
        for yy in 0..r {
            for xx in 0..r {
                let (dx, dy) = (rf - xx as f32 - 0.5, rf - yy as f32 - 0.5);
                let d = (dx * dx + dy * dy).sqrt();
                let cov = (rf - d + 0.5).clamp(0.0, 1.0) - (rf - th - d + 0.5).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let al = (cov * 255.0) as u32;
                self.blend(x + xx, y + yy, c, al);
                self.blend(x + w - 1 - xx, y + yy, c, al);
                self.blend(x + xx, y + h - 1 - yy, c, al);
                self.blend(x + w - 1 - xx, y + h - 1 - yy, c, al);
            }
        }
    }
    /// A soft shadow under a rounded box: a few widening, fading rings.
    pub fn shadow(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, c: Rgb, a: u32) {
        for k in (1..=3).rev() {
            self.rr(x - k, y - k + 2, w + 2 * k, h + 2 * k, r + k, c, a / (k as u32 + 1));
        }
    }
    pub fn disc(&mut self, cx: i32, cy: i32, r: i32, c: Rgb) {
        self.rr(cx - r, cy - r, 2 * r, 2 * r, r, c, 255);
    }
    /// A square of RGB565 pixels with 8-bit alpha (the mascot's cache).
    pub fn blit_alpha(&mut self, x: i32, y: i32, size: i32, px: &[u16], a: &[u8]) {
        for yy in 0..size {
            for xx in 0..size {
                let k = (yy * size + xx) as usize;
                match a[k] {
                    0 => {}
                    255 => self.put(x + xx, y + yy, px[k]),
                    al => {
                        let (r, g, b) = rgb_of(px[k]);
                        self.blend(x + xx, y + yy, (r << 16) | (g << 8) | b, al as u32);
                    }
                }
            }
        }
    }
    /// Opaque RGB565 rows (`w` x `h`, `stride` pixels apart in `px`) with
    /// their top left at local (x, y): a card app's frame (launcher.rs).
    pub fn blit(&mut self, x: i32, y: i32, w: i32, h: i32, px: &[u16], stride: usize) {
        let (x0, y0, x1, y1) = self.clipped(x, y, w, h);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let (sx, sy) = (x + self.ox, y + self.oy);
        for yy in y0..y1 {
            let src = (yy - sy) as usize * stride + (x0 - sx) as usize;
            let n = (x1 - x0) as usize;
            let Some(row) = px.get(src..src + n) else { break };
            self.px[(yy * W + x0) as usize..(yy * W + x1) as usize].copy_from_slice(row);
        }
    }
    pub fn pixel(&mut self, x: i32, y: i32, c: Rgb) {
        self.put(x, y, c565(c));
    }

    pub fn clear(&mut self, c: Rgb) {
        let v = c565(c);
        self.px.fill(v);
    }
    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        let v = c565(c);
        let (x0, y0, x1, y1) = self.clipped(x, y, w, h);
        if x0 >= x1 {
            return;
        }
        for yy in y0..y1 {
            self.px[(yy * W + x0) as usize..(yy * W + x1) as usize].fill(v);
        }
    }
    /// Lay screen rows `y0..y0 + h` of `src` over this canvas at alpha
    /// 0..=255 (a whole screen fading in: the drawer rising over Home).
    pub fn blend_rows(&mut self, src: &Canvas, y0: i32, h: i32, a: u32) {
        let (y0, y1) = (y0.clamp(0, H), (y0 + h).clamp(0, H));
        let r = (y0 * W) as usize..(y1 * W) as usize;
        if a >= 255 {
            self.px[r.clone()].copy_from_slice(&src.px[r]);
            return;
        }
        for (d, s) in self.px[r.clone()].iter_mut().zip(&src.px[r]) {
            *d = blend565(*d, *s, a);
        }
    }
    /// Translucent fill, alpha 0..=255.
    pub fn fill_a(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb, a: u32) {
        if a >= 255 {
            return self.fill(x, y, w, h, c);
        }
        if a == 0 {
            return;
        }
        let v = c565(c);
        let (x0, y0, x1, y1) = self.clipped(x, y, w, h);
        if x0 >= x1 {
            return;
        }
        for yy in y0..y1 {
            for p in &mut self.px[(yy * W + x0) as usize..(yy * W + x1) as usize] {
                *p = blend565(*p, v, a);
            }
        }
    }
    pub fn hline(&mut self, x: i32, y: i32, w: i32, c: Rgb) {
        self.fill(x, y, w, 1, c);
    }
    pub fn vline(&mut self, x: i32, y: i32, h: i32, c: Rgb) {
        self.fill(x, y, 1, h, c);
    }
    /// 1 px outline with rounded (2 px) corners.
    pub fn rbox(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        self.hline(x + 2, y, w - 4, c);
        self.hline(x + 2, y + h - 1, w - 4, c);
        self.vline(x, y + 2, h - 4, c);
        self.vline(x + w - 1, y + 2, h - 4, c);
        for (dx, dy) in [(1, 1), (w - 2, 1), (1, h - 2), (w - 2, h - 2)] {
            self.pixel(x + dx, y + dy, c);
        }
    }
    /// Filled rounded rectangle (1 px corner cut).
    pub fn rfill(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        self.fill(x + 1, y, w - 2, h, c);
        self.fill(x, y + 1, 1, h - 2, c);
        self.fill(x + w - 1, y + 1, 1, h - 2, c);
    }

    // ---- text
    pub fn glyph(&mut self, x: i32, y: i32, ch: u8, c: Rgb, f: &Font) {
        let (w, h, data): (i32, i32, &[u8]) = match f {
            Font::Small => (6, 10, &assets::FONT6X10[..]),
            Font::Big => (8, 16, &assets::FONT8X16[..]),
        };
        let v = c565(c);
        let base = ch as usize * h as usize;
        for r in 0..h {
            let bits = data[base + r as usize];
            if bits == 0 {
                continue;
            }
            for b in 0..w {
                if bits & (0x80 >> b) != 0 {
                    self.put(x + b, y + r, v);
                }
            }
        }
    }
    /// Text in the 6x10 font; returns its width. Characters outside ASCII
    /// are taken as CP437 codes (the font is CP437).
    /// Text in the UI face (Inter 11) on the 6x10 grid's baseline:
    /// `y` is the top of a 10 px row, as with the old console font.
    /// Returns its width.
    pub fn text(&mut self, x: i32, y: i32, s: &str, c: Rgb) -> i32 {
        self.tx(&assets::R11, x, y + 8, s, c)
    }
    /// Old fixed-width console text (the terminal's grid).
    /// Arabic in it is shaped, reordered and drawn from the 11 px Arabic
    /// face at its own width (the grid shifts after it on that line).
    pub fn text_mono(&mut self, x: i32, y: i32, s: &str, c: Rgb) -> i32 {
        let mut cx = x;
        let v = crate::arabic::visual(s);
        for ch in v.chars() {
            if crate::arabic::is_rtl_char(ch) {
                if let Some((g, f)) = assets::AR11.get(ch) {
                    self.glyph_a(f, g, cx * 4, y + 8, c);
                    cx += ((g.adv as i32 + 3) / 4).max(1);
                    continue;
                }
            }
            self.glyph(cx, y, cp437(ch), c, &Font::Small);
            cx += 6;
        }
        cx - x
    }
    /// The bigger line (names, numbers): Inter SemiBold 16 in a 16 px row.
    pub fn text_big(&mut self, x: i32, y: i32, s: &str, c: Rgb) -> i32 {
        self.tx(&assets::SB16, x, y + 13, s, c)
    }
    /// Text cut to fit about n old 6 px cells (with "…" at the cut).
    pub fn text_fit(&mut self, x: i32, y: i32, s: &str, n: usize, c: Rgb) -> i32 {
        self.tx_fit(&assets::R11, x, y + 8, s, 6 * n as i32, c)
    }
    pub fn text_right(&mut self, right: i32, y: i32, s: &str, c: Rgb) {
        let w = tw(&assets::R11, s);
        self.text(right - w, y, s, c);
    }
    pub fn text_center(&mut self, cx: i32, y: i32, s: &str, c: Rgb) {
        let w = tw(&assets::R11, s);
        self.text(cx - w / 2, y, s, c);
    }

    // ---- the type scale (Inter atlases baked by build.rs)
    fn glyph_a(&mut self, f: &Face, g: &Glyph, pen: i32, base: i32, c: Rgb) {
        let gx = (pen + 2) / 4 + g.x as i32;
        let gy = base + g.y as i32;
        self.mask(gx, gy, g.w as i32, g.h as i32, f.alpha.get(), g.off as usize, c);
    }
    /// Draw `s` in face `f` with its baseline at `base`. Returns the width.
    /// Arabic is shaped and the line put in visual order (src/arabic.rs).
    pub fn tx(&mut self, f: &Face, x: i32, base: i32, s: &str, c: Rgb) -> i32 {
        let v = crate::arabic::visual(s);
        let mut pen = x * 4;
        for ch in v.chars() {
            match f.get(ch) {
                Some((g, gf)) => {
                    self.glyph_a(gf, g, pen, base, c);
                    pen += g.adv as i32;
                }
                None => {
                    self.glyph((pen + 2) / 4, base - 8, cp437(ch), c, &Font::Small);
                    pen += 24;
                }
            }
        }
        (pen + 2) / 4 - x
    }
    /// `tx`, cut with "…" to `maxw` px (cut at the logical end, so a
    /// right-to-left line loses its left end).
    pub fn tx_fit(&mut self, f: &Face, x: i32, base: i32, s: &str, maxw: i32, c: Rgb) -> i32 {
        if tw(f, s) <= maxw {
            return self.tx(f, x, base, s, c);
        }
        let cut = fit(f, s, maxw);
        self.tx(f, x, base, &cut, c)
    }
    /// `tx_fit` in the box (x, maxw), right-aligned when the text reads
    /// right to left. Returns the width drawn.
    pub fn tx_fit_dir(&mut self, f: &Face, x: i32, base: i32, s: &str, maxw: i32, c: Rgb) -> i32 {
        if rtl(s) {
            let cut = if tw(f, s) <= maxw { s.to_string() } else { fit(f, s, maxw) };
            let w = tw(f, &cut);
            return self.tx(f, x + maxw - w, base, &cut, c);
        }
        self.tx_fit(f, x, base, s, maxw, c)
    }
    /// One wrapped line of a paragraph whose direction is `rtl` (from
    /// `rtl(whole paragraph)`), aligned to that side of the box (x, w).
    pub fn tx_para(&mut self, f: &Face, x: i32, w: i32, base: i32, s: &str, rtl: bool, c: Rgb) -> i32 {
        if !rtl {
            return self.tx(f, x, base, s, c);
        }
        let v: String = crate::arabic::visual_dir(s, true).into_iter().collect();
        let sw = tw(f, &v);
        // the visual string is already shaped and ordered: draw it as is
        let mut pen = (x + w - sw) * 4;
        for ch in v.chars() {
            match f.get(ch) {
                Some((g, gf)) => {
                    self.glyph_a(gf, g, pen, base, c);
                    pen += g.adv as i32;
                }
                None => {
                    self.glyph((pen + 2) / 4, base - 8, cp437(ch), c, &Font::Small);
                    pen += 24;
                }
            }
        }
        sw
    }
    /// A line in the box (x, w): left-aligned, or right-aligned when it
    /// reads right to left (paragraphs, bubbles).
    pub fn tx_dir(&mut self, f: &Face, x: i32, w: i32, base: i32, s: &str, c: Rgb) -> i32 {
        if rtl(s) {
            let sw = tw(f, s);
            return self.tx(f, x + w - sw, base, s, c);
        }
        self.tx(f, x, base, s, c)
    }
    pub fn tx_right(&mut self, f: &Face, right: i32, base: i32, s: &str, c: Rgb) -> i32 {
        let w = tw(f, s);
        self.tx(f, right - w, base, s, c)
    }
    pub fn tx_center(&mut self, f: &Face, cx: i32, base: i32, s: &str, c: Rgb) -> i32 {
        let w = tw(f, s);
        self.tx(f, cx - w / 2, base, s, c)
    }

    pub fn icon(&mut self, x: i32, y: i32, mask: &[u8], c: Rgb) {
        let s = if mask.len() == 400 { 20 } else { assets::ICON_SIZE as i32 };
        self.mask(x, y, s, s, mask, 0, c);
    }

    /// Block digits "12:34": 3x5 cells of `cell` px with 1 px gaps, a
    /// colour ramp from top to bottom, and a faint "unlit segment" layer
    /// like an LED panel. Returns the width.
    /// Big digits in Inter, laid out on the old LED-block grid (each
    /// digit gets a 3*cell+3 slot, a colon cell+2, the height is 5*cell) so
    /// screens keep their layout; the slots also keep the figures from
    /// jittering. `bot` and `unlit` are kept for the callers (the colon
    /// blinks to `unlit`). Returns the width.
    pub fn block_digits(&mut self, x: i32, y: i32, s: &str, cell: i32, top: Rgb, _bot: Rgb, unlit: Rgb, colon_on: bool) -> i32 {
        let h = 5 * cell;
        // the biggest face whose figures fit the slot and the height (a
        // figure's advance carries about 4 px of side bearing at these sizes)
        let slot_w = 3 * cell + 3;
        let (f, cap) = [(&assets::L60, 44), (&assets::M52, 38), (&assets::SB28, 20)]
            .into_iter()
            .find(|(f, cap)| *cap <= h && tw(f, "8") <= slot_w + 4)
            .unwrap_or((&assets::SB28, 20));
        let base = y + (h + cap) / 2;
        let mut cx = x;
        for ch in s.chars() {
            let slot = if ch == ':' || ch == '.' { cell + 2 } else { 3 * cell + 3 };
            let c = if ch == ':' && !colon_on { unlit } else { top };
            let mut b = [0u8; 4];
            let st = ch.encode_utf8(&mut b);
            let w = tw(f, st);
            self.tx(f, cx + (slot - w) / 2, base, st, c);
            cx += slot;
        }
        cx - x
    }
}

/// Unicode to the console font's CP437 codes (the few we use).
pub fn cp437(c: char) -> u8 {
    match c {
        ' '..='~' => c as u8,
        '·' => 0xfa,
        '►' | '▶' => 0x10,
        '◄' | '◀' => 0x11,
        '▲' => 0x1e,
        '▼' => 0x1f,
        '█' => 0xdb,
        '░' => 0xb0,
        '▒' => 0xb1,
        '•' => 0x07,
        '°' => 0xf8,
        '─' => 0xc4,
        '│' => 0xb3,
        '←' => 0x1b,
        '→' => 0x1a,
        '↑' => 0x18,
        '↓' => 0x19,
        _ => b'?',
    }
}

#[cfg(test)]
mod tests {
    use super::assets::*;

    #[test]
    fn every_atlas_inflates_and_holds_its_glyphs() {
        for f in [&R11, &R13, &M11, &M13, &SB13, &SB16, &SB20, &SB28, &M52, &L60, &AR11, &AR13, &ASB13, &ASB16, &ASB20] {
            let a = f.alpha.get();
            assert_eq!(a.len(), f.alpha.len);
            assert!(a.contains(&255));
            assert!(f.glyphs.iter().all(|g| g.off as usize + (g.w as usize * g.h as usize) <= a.len()));
        }
    }
}
