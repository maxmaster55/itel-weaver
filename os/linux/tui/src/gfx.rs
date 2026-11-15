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

#[inline]
pub fn c565(c: Rgb) -> u16 {
    (((c >> 8) & 0xf800) | ((c >> 5) & 0x07e0) | ((c >> 3) & 0x1f)) as u16
}
#[inline]
fn rgb_of(p: u16) -> (u32, u32, u32) {
    let r = (p >> 11) as u32 & 31;
    let g = (p >> 5) as u32 & 63;
    let b = p as u32 & 31;
    ((r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2))
}
/// a over b, a in 0..=255
pub fn mix(a: Rgb, b: Rgb, t: u32) -> Rgb {
    let f = |s: u32| -> u32 { (((a >> s) & 255) * t + ((b >> s) & 255) * (255 - t)) / 255 };
    (f(16) << 16) | (f(8) << 8) | f(0)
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
            if a >= 255 {
                self.px[i] = c565(c);
                return;
            }
            let (r, g, b) = rgb_of(self.px[i]);
            self.px[i] = c565(mix(c, (r << 16) | (g << 8) | b, a));
        }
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
    pub fn pixel(&mut self, x: i32, y: i32, c: Rgb) {
        self.put(x, y, c565(c));
    }

    pub fn clear(&mut self, c: Rgb) {
        let v = c565(c);
        self.px.fill(v);
    }
    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        let v = c565(c);
        let k = self.clip;
        let x0 = (x + self.ox).max(k.x);
        let y0 = (y + self.oy).max(k.y);
        let x1 = (x + self.ox + w).min(k.x + k.w);
        let y1 = (y + self.oy + h).min(k.y + k.h);
        for yy in y0..y1 {
            let row = (yy * W) as usize;
            for xx in x0..x1 {
                self.px[row + xx as usize] = v;
            }
        }
    }
    /// Translucent fill, alpha 0..=255.
    pub fn fill_a(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb, a: u32) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.blend(xx, yy, c, a);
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
    pub fn text(&mut self, x: i32, y: i32, s: &str, c: Rgb) -> i32 {
        let mut cx = x;
        for ch in s.chars() {
            self.glyph(cx, y, cp437(ch), c, &Font::Small);
            cx += 6;
        }
        cx - x
    }
    pub fn text_big(&mut self, x: i32, y: i32, s: &str, c: Rgb) -> i32 {
        let mut cx = x;
        for ch in s.chars() {
            self.glyph(cx, y, cp437(ch), c, &Font::Big);
            cx += 8;
        }
        cx - x
    }
    /// Text cut to at most n characters (with "~" at the cut).
    pub fn text_fit(&mut self, x: i32, y: i32, s: &str, n: usize, c: Rgb) -> i32 {
        if s.chars().count() <= n {
            return self.text(x, y, s, c);
        }
        let t: String = s.chars().take(n.saturating_sub(1)).collect::<String>() + "~";
        self.text(x, y, &t, c)
    }
    pub fn text_right(&mut self, right: i32, y: i32, s: &str, c: Rgb) {
        self.text(right - 6 * s.chars().count() as i32, y, s, c);
    }
    pub fn text_center(&mut self, cx: i32, y: i32, s: &str, c: Rgb) {
        self.text(cx - 3 * s.chars().count() as i32, y, s, c);
    }

    pub fn icon(&mut self, x: i32, y: i32, mask: &[u8], c: Rgb) {
        let s = assets::ICON_SIZE as i32;
        for yy in 0..s {
            for xx in 0..s {
                let a = mask[(yy * s + xx) as usize] as u32;
                self.blend(x + xx, y + yy, c, a);
            }
        }
    }

    /// Block digits "12:34": 3x5 cells of `cell` px with 1 px gaps, a
    /// colour ramp from top to bottom, and a faint "unlit segment" layer
    /// like an LED panel. Returns the width.
    pub fn block_digits(&mut self, x: i32, y: i32, s: &str, cell: i32, top: Rgb, bot: Rgb, unlit: Rgb, colon_on: bool) -> i32 {
        const D: [[u8; 5]; 10] = [
            [7, 5, 5, 5, 7], [2, 6, 2, 2, 7], [7, 1, 7, 4, 7], [7, 1, 7, 1, 7], [5, 5, 7, 1, 1],
            [7, 4, 7, 1, 7], [7, 4, 7, 5, 7], [7, 1, 1, 1, 1], [7, 5, 7, 5, 7], [7, 5, 7, 1, 7],
        ];
        let mut cx = x;
        for ch in s.chars() {
            if ch == ':' {
                let c = if colon_on { top } else { unlit };
                self.fill(cx, y + cell + 1, cell - 1, cell - 1, c);
                self.fill(cx, y + 3 * (cell) + 1, cell - 1, cell - 1, c);
                cx += cell + 2;
                continue;
            }
            let Some(d) = ch.to_digit(10) else {
                cx += 3 * cell + 3;
                continue;
            };
            for r in 0..5 {
                let col = mix(bot, top, (r * 255 / 4) as u32);
                for k in 0..3 {
                    let on = D[d as usize][r as usize] & (4 >> k) != 0;
                    self.fill(cx + k * cell, y + r * cell, cell - 1, cell - 1, if on { col } else { unlit });
                }
            }
            cx += 3 * cell + 3;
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
