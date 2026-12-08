//! Image viewer: PNG, JPEG, GIF (animated), BMP. Pictures are shrunk while
//! they decode (box filter by a whole factor, JPEG by DCT scaling) so the
//! kept copy is at most MAXPX pixels of RGB565, about 0.8 MB. A second small
//! copy, area-averaged to fit the screen, is what "fit" draws. Zoom steps
//! work on the kept copy with nearest-neighbour sampling.

use super::sniff::{human, Kind};
use crate::app::{Cx, Nav, Screen};
use crate::apps::arrow;
use crate::gfx::{Canvas, Rgb, W};
use crate::input::{Ev, Key};
use crate::ui::BODY_H;
use std::fs::File;
use std::io::{BufReader, Cursor, Read};
use std::path::PathBuf;

/// Pixels kept (RGB565, 2 bytes each).
pub const MAXPX: u64 = 400_000;
/// Pictures with more pixels than this are refused (decode time and RAM).
const MAX_SRC_PX: u64 = 64_000_000;
const GROUND: [u8; 3] = [0x0e, 0x10, 0x14];

pub struct Pic {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u16>,
    /// whole-number shrink applied while decoding (1 = full size)
    pub factor: u32,
    pub src_w: u32,
    pub src_h: u32,
}

fn to565(r: u32, g: u32, b: u32) -> u16 {
    (((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)) as u16
}
fn from565(c: u16) -> Rgb {
    let (r, g, b) = ((c >> 11) as u32 & 31, (c >> 5) as u32 & 63, c as u32 & 31);
    ((r << 3 | r >> 2) << 16) | ((g << 2 | g >> 4) << 8) | (b << 3 | b >> 2)
}

/// Factor so that ceil(w/f) * ceil(h/f) <= MAXPX.
pub fn factor_for(w: u32, h: u32) -> u32 {
    let mut f = 1;
    while (w.div_ceil(f) as u64) * (h.div_ceil(f) as u64) > MAXPX {
        f += 1;
    }
    f
}

/// Box-filters rows (RGB, 3 bytes per pixel) down by `f` into RGB565.
struct Shrink {
    w: u32,
    f: u32,
    ow: u32,
    oh: u32,
    acc: Vec<[u32; 3]>,
    rows: u32,
    y: u32,
    out: Vec<u16>,
    total_h: u32,
}

impl Shrink {
    fn new(w: u32, h: u32, f: u32) -> Self {
        let (ow, oh) = (w.div_ceil(f), h.div_ceil(f));
        Shrink { w, f, ow, oh, acc: vec![[0; 3]; ow as usize], rows: 0, y: 0, out: Vec::with_capacity((ow * oh) as usize), total_h: h }
    }
    fn flush(&mut self) {
        if self.rows == 0 {
            return;
        }
        let ox_n = self.ow;
        for ox in 0..ox_n {
            let cols = (self.w - ox * self.f).min(self.f);
            let n = cols * self.rows;
            let a = self.acc[ox as usize];
            self.out.push(to565(a[0] / n, a[1] / n, a[2] / n));
        }
        for a in self.acc.iter_mut() {
            *a = [0; 3];
        }
        self.rows = 0;
    }
    fn push(&mut self, rgb: &[u8]) {
        if self.y >= self.total_h {
            return;
        }
        for (x, p) in rgb.chunks_exact(3).take(self.w as usize).enumerate() {
            let a = &mut self.acc[x / self.f as usize];
            a[0] += p[0] as u32;
            a[1] += p[1] as u32;
            a[2] += p[2] as u32;
        }
        self.rows += 1;
        self.y += 1;
        if self.rows == self.f || self.y == self.total_h {
            self.flush();
        }
    }
    fn finish(mut self, src_w: u32, src_h: u32, f: u32) -> Pic {
        self.flush();
        self.out.resize((self.ow * self.oh) as usize, 0);
        Pic { w: self.ow, h: self.oh, px: self.out, factor: f, src_w, src_h }
    }
}

/// Convert one decoded row of `bpp` channels to RGB (alpha over the ground).
fn row_rgb(src: &[u8], color: ColorKind, out: &mut Vec<u8>) {
    out.clear();
    match color {
        ColorKind::Gray => src.iter().for_each(|&g| out.extend_from_slice(&[g, g, g])),
        ColorKind::GrayA => src.chunks_exact(2).for_each(|p| {
            let g = blend(p[0], GROUND[0], p[1]);
            out.extend_from_slice(&[g, g, g])
        }),
        ColorKind::Rgb => out.extend_from_slice(src),
        ColorKind::Rgba => src.chunks_exact(4).for_each(|p| out.extend_from_slice(&[blend(p[0], GROUND[0], p[3]), blend(p[1], GROUND[1], p[3]), blend(p[2], GROUND[2], p[3])])),
    }
}
fn blend(c: u8, bg: u8, a: u8) -> u8 {
    ((c as u32 * a as u32 + bg as u32 * (255 - a as u32)) / 255) as u8
}

#[derive(Clone, Copy)]
enum ColorKind {
    Gray,
    GrayA,
    Rgb,
    Rgba,
}

// ------------------------------------------------------------------ decoders

pub fn decode_png<R: std::io::BufRead + std::io::Seek>(r: R) -> Result<Pic, String> {
    let mut dec = png::Decoder::new(r);
    // 16-bit to 8, palettes and low bit depths to 8-bit RGB(A)
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut rd = dec.read_info().map_err(|e| e.to_string())?;
    let (w, h) = (rd.info().width, rd.info().height);
    if w == 0 || h == 0 || w as u64 * h as u64 > MAX_SRC_PX {
        return Err(format!("{w}x{h} is too big"));
    }
    if rd.info().interlaced && w as u64 * h as u64 * 4 > 6_000_000 {
        return Err(format!("{w}x{h} interlaced PNG is too big"));
    }
    let (ct, _) = rd.output_color_type();
    let color = match ct {
        png::ColorType::Grayscale => ColorKind::Gray,
        png::ColorType::GrayscaleAlpha => ColorKind::GrayA,
        png::ColorType::Rgb => ColorKind::Rgb,
        png::ColorType::Rgba => ColorKind::Rgba,
        png::ColorType::Indexed => return Err("indexed PNG".into()),
    };
    let f = factor_for(w, h);
    let mut sh = Shrink::new(w, h, f);
    let mut rgb = Vec::new();
    while let Some(row) = rd.next_row().map_err(|e| e.to_string())? {
        row_rgb(row.data(), color, &mut rgb);
        sh.push(&rgb);
    }
    Ok(sh.finish(w, h, f))
}

pub fn decode_jpeg<R: Read>(r: R) -> Result<Pic, String> {
    let mut d = jpeg_decoder::Decoder::new(std::io::BufReader::new(r));
    d.read_info().map_err(|e| e.to_string())?;
    let info = d.info().ok_or("no JPEG header")?;
    let (w, h) = (info.width as u32, info.height as u32);
    if w == 0 || h == 0 {
        return Err("empty JPEG".into());
    }
    if w as u64 * h as u64 > MAX_SRC_PX {
        return Err(format!("{w}x{h} is too big"));
    }
    let f = factor_for(w, h);
    // DCT scaling: 1/2, 1/4, 1/8 for nearly free; the box filter does the rest
    let want = f.min(8);
    let (rw, rh) = ((w / want).max(1) as u16, (h / want).max(1) as u16);
    let (sw, sh_) = d.scale(rw, rh).map_err(|e| e.to_string())?;
    let data = d.decode().map_err(|e| e.to_string())?;
    let color = match d.info().map(|i| i.pixel_format) {
        Some(jpeg_decoder::PixelFormat::L8) => ColorKind::Gray,
        Some(jpeg_decoder::PixelFormat::RGB24) => ColorKind::Rgb,
        _ => return Err("this JPEG colour format is not supported".into()),
    };
    let bpp = if matches!(color, ColorKind::Gray) { 1 } else { 3 };
    let scale = (w as f64 / sw as f64).round().max(1.0) as u32;
    let f2 = (f / scale).max(1);
    let mut s = Shrink::new(sw as u32, sh_ as u32, f2);
    let mut rgb = Vec::new();
    for row in data.chunks_exact(sw as usize * bpp) {
        row_rgb(row, color, &mut rgb);
        s.push(&rgb);
    }
    let mut p = s.finish(w, h, scale * f2);
    p.src_w = w;
    p.src_h = h;
    Ok(p)
}

pub fn decode_bmp(b: &[u8]) -> Result<Pic, String> {
    let rd32 = |i: usize| b.get(i..i + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])).ok_or("truncated BMP");
    let rd16 = |i: usize| b.get(i..i + 2).map(|x| u16::from_le_bytes([x[0], x[1]])).ok_or("truncated BMP");
    let off = rd32(10)? as usize;
    let hsize = rd32(14)? as usize;
    if hsize < 40 {
        return Err("old BMP header".into());
    }
    let w = rd32(18)? as i32;
    let hraw = rd32(22)? as i32;
    let bits = rd16(28)?;
    let comp = rd32(30)?;
    if w <= 0 || hraw == 0 || comp != 0 && comp != 3 || !matches!(bits, 8 | 24 | 32) {
        return Err(format!("{bits}-bit BMP (compression {comp}) is not supported"));
    }
    let (w, h, top_down) = (w as u32, hraw.unsigned_abs(), hraw < 0);
    if w as u64 * h as u64 > MAX_SRC_PX {
        return Err("too big".into());
    }
    let ncol = match rd32(46)? {
        0 => 256usize,
        n => n as usize,
    };
    let pal: Vec<[u8; 3]> = if bits == 8 { (0..ncol.min(256)).map(|i| b.get(14 + hsize + i * 4..14 + hsize + i * 4 + 3).map(|p| [p[2], p[1], p[0]]).unwrap_or([0; 3])).collect() } else { Vec::new() };
    let stride = ((w as usize * bits as usize).div_ceil(32)) * 4;
    let f = factor_for(w, h);
    let mut s = Shrink::new(w, h, f);
    let mut rgb = Vec::with_capacity(w as usize * 3);
    for y in 0..h as usize {
        let sy = if top_down { y } else { h as usize - 1 - y };
        let row = b.get(off + sy * stride..off + sy * stride + (w as usize * bits as usize).div_ceil(8)).ok_or("truncated BMP")?;
        rgb.clear();
        for x in 0..w as usize {
            match bits {
                8 => rgb.extend_from_slice(pal.get(row[x] as usize).unwrap_or(&[0; 3])),
                24 => rgb.extend_from_slice(&[row[x * 3 + 2], row[x * 3 + 1], row[x * 3]]),
                _ => rgb.extend_from_slice(&[row[x * 4 + 2], row[x * 4 + 1], row[x * 4]]),
            }
        }
        s.push(&rgb);
    }
    Ok(s.finish(w, h, f))
}

/// Decode the still picture (first frame for a GIF) from bytes or a file.
pub fn decode(kind: Kind, path: Option<&PathBuf>, mem: Option<&[u8]>) -> Result<Pic, String> {
    match kind {
        Kind::Png => match (path, mem) {
            (Some(p), _) => decode_png(BufReader::new(File::open(p).map_err(|e| e.to_string())?)),
            (_, Some(m)) => decode_png(Cursor::new(m)),
            _ => Err("no data".into()),
        },
        Kind::Jpeg => match (path, mem) {
            (Some(p), _) => decode_jpeg(BufReader::new(File::open(p).map_err(|e| e.to_string())?)),
            (_, Some(m)) => decode_jpeg(Cursor::new(m)),
            _ => Err("no data".into()),
        },
        Kind::Bmp => {
            let v = match (path, mem) {
                (Some(p), _) => {
                    let mut v = Vec::new();
                    File::open(p).map_err(|e| e.to_string())?.take(16 << 20).read_to_end(&mut v).map_err(|e| e.to_string())?;
                    v
                }
                (_, Some(m)) => m.to_vec(),
                _ => return Err("no data".into()),
            };
            decode_bmp(&v)
        }
        Kind::Gif => {
            let mut g = Gif::open(path, mem)?;
            g.next_frame()?;
            Ok(g.pic())
        }
        Kind::Webp => Err("WebP is not supported in this build".into()),
        _ => Err("not an image".into()),
    }
}

// ------------------------------------------------------------------ GIF

pub struct Gif {
    dec: gif::Decoder<Box<dyn Read + Send>>,
    path: Option<PathBuf>,
    mem: Option<Vec<u8>>,
    w: u32,
    h: u32,
    f: u32,
    pub canvas: Vec<u16>,
    cw: u32,
    ch: u32,
    prev: Option<(u16, u16, u16, u16, bool)>,
    pub delay_ms: u32,
    pub frames: u32,
    bg: u16,
}

impl Gif {
    fn open(path: Option<&PathBuf>, mem: Option<&[u8]>) -> Result<Gif, String> {
        let r: Box<dyn Read + Send> = match (path, mem) {
            (Some(p), _) => Box::new(BufReader::new(File::open(p).map_err(|e| e.to_string())?)),
            (_, Some(m)) => Box::new(Cursor::new(m.to_vec())),
            _ => return Err("no data".into()),
        };
        let mut o = gif::DecodeOptions::new();
        o.set_color_output(gif::ColorOutput::RGBA);
        let dec = o.read_info(r).map_err(|e| e.to_string())?;
        let (w, h) = (dec.width() as u32, dec.height() as u32);
        if w == 0 || h == 0 || w as u64 * h as u64 > 4_000_000 {
            return Err(format!("{w}x{h} GIF is too big"));
        }
        let f = factor_for(w, h);
        let (cw, ch) = (w.div_ceil(f), h.div_ceil(f));
        let bg = to565(GROUND[0] as u32, GROUND[1] as u32, GROUND[2] as u32);
        Ok(Gif { dec, path: path.cloned(), mem: mem.map(|m| m.to_vec()), w, h, f, canvas: vec![bg; (cw * ch) as usize], cw, ch, prev: None, delay_ms: 100, frames: 0, bg })
    }
    /// Composite the next frame; false at the end of the animation.
    pub fn next_frame(&mut self) -> Result<bool, String> {
        if let Some((x, y, w, h, true)) = self.prev.take() {
            self.clear_rect(x, y, w, h);
        }
        let fr = match self.dec.read_next_frame().map_err(|e| e.to_string())? {
            Some(f) => f,
            None => return Ok(false),
        };
        let (fx, fy, fw, fh) = (fr.left as u32, fr.top as u32, fr.width as u32, fr.height as u32);
        self.delay_ms = if fr.delay == 0 { 100 } else { (fr.delay as u32 * 10).clamp(20, 10_000) };
        let f = self.f;
        let (cw, ch) = (self.cw, self.ch);
        for cy in 0..ch {
            let y = cy * f;
            if y < fy || y >= fy + fh {
                continue;
            }
            for cx in 0..cw {
                let x = cx * f;
                if x < fx || x >= fx + fw {
                    continue;
                }
                let i = (((y - fy) * fw + (x - fx)) * 4) as usize;
                let p = &fr.buffer[i..i + 4];
                if p[3] >= 128 {
                    self.canvas[(cy * cw + cx) as usize] = to565(p[0] as u32, p[1] as u32, p[2] as u32);
                }
            }
        }
        self.prev = Some((fx as u16, fy as u16, fw as u16, fh as u16, fr.dispose == gif::DisposalMethod::Background));
        self.frames += 1;
        Ok(true)
    }
    fn clear_rect(&mut self, x: u16, y: u16, w: u16, h: u16) {
        let f = self.f;
        let (x0, y0) = (x as u32, y as u32);
        let (x1, y1) = (x0 + w as u32, y0 + h as u32);
        for cy in 0..self.ch {
            let yy = cy * f;
            if yy < y0 || yy >= y1 {
                continue;
            }
            for cx in 0..self.cw {
                let xx = cx * f;
                if xx >= x0 && xx < x1 {
                    self.canvas[(cy * self.cw + cx) as usize] = self.bg;
                }
            }
        }
    }
    /// Start over (the animation loops).
    pub fn rewind(&mut self) -> Result<(), String> {
        let g = Gif::open(self.path.as_ref(), self.mem.as_deref())?;
        self.dec = g.dec;
        self.canvas.fill(self.bg);
        self.prev = None;
        Ok(())
    }
    pub fn pic(&self) -> Pic {
        Pic { w: self.cw, h: self.ch, px: self.canvas.clone(), factor: self.f, src_w: self.w, src_h: self.h }
    }
}

// ------------------------------------------------------------------ viewer

/// Area-average `p` into at most (mw, mh), keeping the aspect ratio.
pub fn fit_copy(p: &Pic, mw: u32, mh: u32) -> (u32, u32, Vec<u16>) {
    let s = (mw as f64 / p.w as f64).min(mh as f64 / p.h as f64);
    let (ow, oh) = (((p.w as f64 * s) as u32).clamp(1, mw), ((p.h as f64 * s) as u32).clamp(1, mh));
    if s >= 1.0 {
        // never enlarge in "fit": small pictures show at 1:1, centred
        return (p.w, p.h, p.px.clone());
    }
    let mut out = Vec::with_capacity((ow * oh) as usize);
    for oy in 0..oh {
        let y0 = (oy as u64 * p.h as u64 / oh as u64) as u32;
        let y1 = (((oy as u64 + 1) * p.h as u64).div_ceil(oh as u64) as u32).clamp(y0 + 1, p.h);
        for ox in 0..ow {
            let x0 = (ox as u64 * p.w as u64 / ow as u64) as u32;
            let x1 = (((ox as u64 + 1) * p.w as u64).div_ceil(ow as u64) as u32).clamp(x0 + 1, p.w);
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            for y in y0..y1 {
                for x in x0..x1 {
                    let c = p.px[(y * p.w + x) as usize];
                    r += (c as u32 >> 11) & 31;
                    g += (c as u32 >> 5) & 63;
                    b += c as u32 & 31;
                    n += 1;
                }
            }
            out.push((((r / n) << 11) | ((g / n) << 5) | (b / n)) as u16);
        }
    }
    (ow, oh, out)
}

const ZOOMS: [u32; 4] = [0, 1, 2, 4]; // 0 = fit

enum Decoded {
    Pic(Pic),
    Gif(Gif),
}

pub struct ImageView {
    name: String,
    size: u64,
    kind: Kind,
    pic: Option<Pic>,
    err: Option<String>,
    loading: Option<std::sync::mpsc::Receiver<Result<Decoded, String>>>,
    fit: (u32, u32, Vec<u16>),
    zi: usize,
    // top-left of the window on the kept picture, in kept pixels * 1 (at zoom 1)
    px: i32,
    py: i32,
    gif: Option<Gif>,
    due: f64,
    paused: bool,
    info: bool,
}

impl ImageView {
    pub fn new(name: &str, kind: Kind, size: u64, path: Option<PathBuf>, mem: Option<Vec<u8>>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        // Decode off the UI thread so large PNG/JPEG/GIF files never trip HANG_MS.
        let _ = std::thread::Builder::new().name("img-dec".into()).stack_size(512 * 1024).spawn(move || {
            let res = if kind == Kind::Gif {
                Gif::open(path.as_ref(), mem.as_deref()).and_then(|mut g| g.next_frame().map(|_| Decoded::Gif(g)))
            } else {
                decode(kind, path.as_ref(), mem.as_deref()).map(Decoded::Pic)
            };
            let _ = tx.send(res);
        });
        ImageView { name: name.into(), size, kind, pic: None, err: None, loading: Some(rx), fit: (0, 0, Vec::new()), zi: 0, px: 0, py: 0, gif: None, due: 0.0, paused: false, info: false }
    }
    fn rebuild_fit(&mut self) {
        if let Some(p) = &self.pic {
            self.fit = fit_copy(p, W as u32, (BODY_H - 2) as u32);
        }
    }
    fn zoom(&self) -> u32 {
        ZOOMS[self.zi]
    }
    fn center(&mut self) {
        if let Some(p) = &self.pic {
            let z = self.zoom().max(1) as i32;
            self.px = (p.w as i32 * z - W) / 2;
            self.py = (p.h as i32 * z - (BODY_H - 2)) / 2;
        }
    }
    fn clamp(&mut self) {
        if let Some(p) = &self.pic {
            let z = self.zoom().max(1) as i32;
            let (iw, ih) = (p.w as i32 * z, p.h as i32 * z);
            self.px = if iw <= W { (iw - W) / 2 } else { self.px.clamp(0, iw - W) };
            self.py = if ih <= BODY_H - 2 { (ih - (BODY_H - 2)) / 2 } else { self.py.clamp(0, ih - (BODY_H - 2)) };
        }
    }
    fn set_zoom(&mut self, zi: usize) {
        // keep the centre of the window while zooming
        if let Some(p) = &self.pic {
            let old = self.zoom().max(1) as i32;
            let cx = (self.px + W / 2) / old;
            let cy = (self.py + (BODY_H - 2) / 2) / old;
            self.zi = zi;
            let z = self.zoom().max(1) as i32;
            if self.zoom() == 0 {
                self.px = 0;
                self.py = 0;
            } else {
                self.px = cx.clamp(0, p.w as i32) * z - W / 2;
                self.py = cy.clamp(0, p.h as i32) * z - (BODY_H - 2) / 2;
            }
            self.clamp();
        }
    }
}

impl Screen for ImageView {
    fn title(&self) -> String {
        self.name.clone()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        let mid = match self.zoom() {
            0 => "Zoom".to_string(),
            z => format!("{z}x"),
        };
        (if self.gif.is_some() { if self.paused { "Play".into() } else { "Pause".into() } } else { "Info".into() }, mid, "Back".into())
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        let step = 24;
        if let Some(k) = arrow(e) {
            if self.zoom() != 0 {
                match k {
                    Key::Up => self.py -= step,
                    Key::Down => self.py += step,
                    Key::Left => self.px -= step,
                    _ => self.px += step,
                }
                self.clamp();
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftR) => return Nav::Pop,
            Ev::Press(Key::SoftL) => {
                if self.gif.is_some() {
                    self.paused = !self.paused;
                } else {
                    self.info = !self.info;
                }
            }
            Ev::Press(Key::Ok) => self.set_zoom((self.zi + 1) % ZOOMS.len()),
            Ev::Press(Key::Star) | Ev::Press(Key::Digit(2)) => self.set_zoom((self.zi + 1).min(ZOOMS.len() - 1)),
            Ev::Press(Key::Hash) | Ev::Press(Key::Digit(8)) => self.set_zoom(self.zi.saturating_sub(1)),
            Ev::Press(Key::Digit(5)) => self.set_zoom(0),
            Ev::Press(Key::Digit(0)) => self.info = !self.info,
            _ => {}
        }
        let _ = Self::center;
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        if self.paused || self.gif.is_none() {
            return false;
        }
        self.due -= dt;
        if self.due > 0.0 {
            return false;
        }
        let g = self.gif.as_mut().unwrap();
        let mut ok = g.next_frame().unwrap_or(false);
        if !ok && g.frames > 1 && g.rewind().is_ok() {
            ok = g.next_frame().unwrap_or(false);
        }
        if !ok {
            // a single frame, or a broken tail: stop animating
            self.gif = None;
            return false;
        }
        self.due = g.delay_ms as f64 / 1000.0;
        let p = g.pic();
        self.pic = Some(p);
        if self.zoom() == 0 {
            self.rebuild_fit();
        }
        true
    }
    fn tick(&mut self, _cx: &mut Cx) -> Nav {
        if let Some(rx) = &self.loading {
            if let Ok(res) = rx.try_recv() {
                match res {
                    Ok(Decoded::Pic(p)) => self.pic = Some(p),
                    Ok(Decoded::Gif(g)) => {
                        self.pic = Some(g.pic());
                        self.due = g.delay_ms as f64 / 1000.0;
                        self.gif = Some(g);
                    }
                    Err(e) => self.err = Some(e),
                }
                self.loading = None;
                self.rebuild_fit();
            }
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        if self.loading.is_some() {
            g.text_center(W / 2, BODY_H / 2 - 6, "decoding...", t.dim);
            return;
        }
        if let Some(e) = &self.err {
            g.text(8, 10, "Cannot show this image", t.danger);
            g.text_fit(8, 24, e, 37, t.dim);
            return;
        }
        let Some(p) = &self.pic else { return };
        let bh = BODY_H - 2;
        if self.zoom() == 0 {
            let (fw, fh, ref px) = self.fit;
            let (ox, oy) = ((W - fw as i32) / 2, (bh - fh as i32) / 2);
            for y in 0..fh as i32 {
                for x in 0..fw as i32 {
                    g.pixel(ox + x, oy + y, from565(px[(y as u32 * fw + x as u32) as usize]));
                }
            }
        } else {
            let z = self.zoom() as i32;
            let (iw, ih) = (p.w as i32 * z, p.h as i32 * z);
            let (ox, oy) = (if iw < W { (W - iw) / 2 } else { 0 }, if ih < bh { (bh - ih) / 2 } else { 0 });
            for sy in 0..bh.min(ih) {
                let y = (self.py.max(0) + sy) / z;
                if y >= p.h as i32 {
                    break;
                }
                for sx in 0..W.min(iw) {
                    let x = (self.px.max(0) + sx) / z;
                    if x >= p.w as i32 {
                        break;
                    }
                    g.pixel(ox + sx, oy + sy, from565(p.px[(y as u32 * p.w + x as u32) as usize]));
                }
            }
        }
        if self.info {
            g.fill_a(0, 0, W, 34, t.ground, 200);
            g.text_fit(4, 3, &format!("{}x{}  {}", p.src_w, p.src_h, human(self.size)), 38, t.ink);
            let z = if self.zoom() == 0 { "fit".to_string() } else { format!("{}x", self.zoom()) };
            let sh = if p.factor > 1 { format!("  shrunk 1/{}", p.factor) } else { String::new() };
            g.text_fit(4, 15, &format!("{}  {}{}", self.kind.label(), z, sh), 38, t.dim);
            if let Some(gf) = &self.gif {
                g.text_fit(4, 25, &format!("frame {}", gf.frames), 38, t.dim);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factor_keeps_the_copy_small() {
        assert_eq!(factor_for(640, 480), 1);
        let f = factor_for(4000, 3000);
        assert!((4000u64.div_ceil(f as u64)) * (3000u64.div_ceil(f as u64)) <= MAXPX);
    }

    #[test]
    fn shrink_averages() {
        let mut s = Shrink::new(4, 2, 2);
        s.push(&[255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0]);
        s.push(&[255, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0]);
        let p = s.finish(4, 2, 2);
        assert_eq!((p.w, p.h), (2, 1));
        assert_eq!(p.px, vec![0xffff, 0]);
    }

    #[test]
    fn bmp_24_bottom_up() {
        // 2x2: bottom row first (red, green), top row (blue, white)
        let mut b = vec![0u8; 54];
        b[0] = b'B';
        b[1] = b'M';
        b[10] = 54;
        b[14] = 40;
        b[18] = 2;
        b[22] = 2;
        b[26] = 1;
        b[28] = 24;
        b.extend_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]); // red, green, pad
        b.extend_from_slice(&[255, 0, 0, 255, 255, 255, 0, 0]); // blue, white, pad
        let p = decode_bmp(&b).unwrap();
        assert_eq!((p.w, p.h), (2, 2));
        assert_eq!(from565(p.px[0]) >> 16 & 0xff, 0); // top-left is blue: no red
        assert_eq!(from565(p.px[0]) & 0xff, 0xff);
        assert_eq!(from565(p.px[2]) >> 16 & 0xff, 0xff); // bottom-left red
    }
}
