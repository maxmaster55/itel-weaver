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

    /// Wrap caller-owned memory (e.g. the LCD scan-out buffer) as the
    /// framebuffer, so WeaverOS renders straight into it with no allocation.
    /// The memory is NOT freed on drop, so the resulting `Framebuffer` must
    /// never be dropped — the caller keeps ownership of `ptr`.
    ///
    /// # Safety
    /// `ptr` must point at `W * H` writable `u16` and stay valid for as long
    /// as the returned `Framebuffer` (and anything it is moved into) lives.
    pub unsafe fn from_leaked(ptr: *mut u16) -> Self {
        let slice = core::slice::from_raw_parts_mut(ptr, W * H);
        Framebuffer {
            px: Box::from_raw(slice as *mut [u16]),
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

    /// Write a pixel already converted to RGB565 (hot paths convert once).
    #[inline]
    pub fn set565(&mut self, x: i32, y: i32, v: u16) {
        if x >= 0 && y >= 0 && (x as usize) < W && (y as usize) < H {
            self.px[y as usize * W + x as usize] = v;
        }
    }

    /// Fill a clipped rectangle with an RGB565 value.
    pub fn rect565(&mut self, x: i32, y: i32, w: i32, h: i32, v: u16) {
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(W as i32);
        let y1 = (y + h).min(H as i32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for yy in y0..y1 {
            let row = yy as usize * W;
            self.px[row + x0 as usize..row + x1 as usize].fill(v);
        }
    }

    /// Darken a rectangle to `k`/256 of its brightness, in RGB565 directly
    /// (scrims behind dialogs, fading screens).
    pub fn dim(&mut self, x: i32, y: i32, w: i32, h: i32, k: u32) {
        let x0 = x.clamp(0, W as i32) as usize;
        let y0 = y.clamp(0, H as i32) as usize;
        let x1 = (x + w).clamp(0, W as i32) as usize;
        let y1 = (y + h).clamp(0, H as i32) as usize;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for yy in y0..y1 {
            for p in &mut self.px[yy * W + x0..yy * W + x1] {
                let v = *p as u32;
                let r = ((v >> 11) & 0x1f) * k >> 8;
                let g = ((v >> 5) & 0x3f) * k >> 8;
                let b = (v & 0x1f) * k >> 8;
                *p = (r << 11 | g << 5 | b) as u16;
            }
        }
    }

    /// Add `c` scaled by `a`/255 to a rectangle (cheap additive glow).
    pub fn add(&mut self, x: i32, y: i32, w: i32, h: i32, c: [u8; 3], a: u32) {
        let x0 = x.clamp(0, W as i32) as usize;
        let y0 = y.clamp(0, H as i32) as usize;
        let x1 = (x + w).clamp(0, W as i32) as usize;
        let y1 = (y + h).clamp(0, H as i32) as usize;
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let ar = (c[0] as u32 * a / 255) >> 3;
        let ag = (c[1] as u32 * a / 255) >> 2;
        let ab = (c[2] as u32 * a / 255) >> 3;
        for yy in y0..y1 {
            for p in &mut self.px[yy * W + x0..yy * W + x1] {
                let v = *p as u32;
                let r = (((v >> 11) & 0x1f) + ar).min(31);
                let g = (((v >> 5) & 0x3f) + ag).min(63);
                let b = ((v & 0x1f) + ab).min(31);
                *p = (r << 11 | g << 5 | b) as u16;
            }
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
