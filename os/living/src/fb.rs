//! The 240x320 RGB565 framebuffer.
//!
//! RGB565 because that is what the phone's SPI panel takes (`0x3a = 0x05`
//! in every UMS9117 panel init sequence), so the kernel can stream this
//! buffer to the LCD without converting it.

use alloc::boxed::Box;
use alloc::vec;

pub const W: usize = 240;
pub const H: usize = 320;

#[inline]
pub const fn rgb565(c: [u8; 3]) -> u16 {
    ((c[0] as u16 & 0xF8) << 8) | ((c[1] as u16 & 0xFC) << 3) | (c[2] as u16 >> 3)
}

#[inline]
pub const fn rgb888(p: u16) -> [u8; 3] {
    let r = ((p >> 11) & 0x1F) as u8;
    let g = ((p >> 5) & 0x3F) as u8;
    let b = (p & 0x1F) as u8;
    [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]
}

pub struct Framebuffer {
    pub px: Box<[u16]>,
}

impl Default for Framebuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl Framebuffer {
    pub fn new() -> Self {
        Framebuffer {
            px: vec![0u16; W * H].into_boxed_slice(),
        }
    }

    pub fn clear(&mut self, c: [u8; 3]) {
        let v = rgb565(c);
        self.px.fill(v);
    }

    #[inline]
    pub fn set(&mut self, x: i32, y: i32, c: [u8; 3]) {
        if x >= 0 && y >= 0 && (x as usize) < W && (y as usize) < H {
            self.px[y as usize * W + x as usize] = rgb565(c);
        }
    }

    #[inline]
    pub fn get(&self, x: i32, y: i32) -> [u8; 3] {
        if x >= 0 && y >= 0 && (x as usize) < W && (y as usize) < H {
            rgb888(self.px[y as usize * W + x as usize])
        } else {
            [0; 3]
        }
    }

    /// Fill a clipped rectangle.
    pub fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: [u8; 3]) {
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(W as i32);
        let y1 = (y + h).min(H as i32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let v = rgb565(c);
        for yy in y0..y1 {
            let row = yy as usize * W;
            self.px[row + x0 as usize..row + x1 as usize].fill(v);
        }
    }

    /// Blend `c` over a pixel with coverage `a` (0..=255).
    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, c: [u8; 3], a: u8) {
        if a == 0 {
            return;
        }
        if a == 255 {
            return self.set(x, y, c);
        }
        let d = self.get(x, y);
        let mix = |s: u8, d: u8| ((s as u32 * a as u32 + d as u32 * (255 - a as u32)) / 255) as u8;
        self.set(x, y, [mix(c[0], d[0]), mix(c[1], d[1]), mix(c[2], d[2])]);
    }
}
