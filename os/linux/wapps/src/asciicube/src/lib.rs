//! ASCII Cube: a tiny "video player" that plays a looping ASCII-art clip of a
//! cube spinning around itself. The frames are generated live (no video file).
#![no_std]

use core::fmt::Write;
use weaver_sdk::{app, draw_text, ink, key, px, set_softkeys, Buf};

const W: usize = 40;
const H: usize = 20;
const CLIP_MS: i32 = 24000;

static mut POS: i32 = 0; // clip position, ms
static mut PLAYING: bool = true;
static mut SPEED: i32 = 2; // 1..4
static mut LAST: i32 = 0;
static mut SOLID: bool = true;

// sin/cos for an angle in 1/256 turns (0..255) -> -1.0..1.0 (parabola approx)
fn sin(a: i32) -> f32 {
    let a = (a & 255) as f32 / 256.0; // 0..1
    let (x, s) = if a < 0.5 { (a, 1.0) } else { (a - 0.5, -1.0) };
    let y = 4.0 * x * (1.0 - 2.0 * x) * 2.0; // 0..1 hump (approx)
    let y = y * 0.5 * 2.0;
    // refine: y' = 0.225*(y*y - y) + y
    s * (0.225 * (y * y - y) + y)
}
fn cos(a: i32) -> f32 {
    sin(a + 64)
}

fn render(_t: i32) {
    unsafe {
        if LAST == 0 { LAST = _t; }
        let dt = _t - LAST;
        LAST = _t;
        if PLAYING {
            POS = (POS + dt * SPEED / 2) % CLIP_MS;
        }
    }
    let pos = unsafe { POS };
    let (playing, speed, solid) = unsafe { (PLAYING, SPEED, SOLID) };
    set_softkeys(if solid { "Wire" } else { "Solid" }, if playing { "Pause" } else { "Play" }, "Back");

    let mut grid = [[b' '; W]; H];
    let mut zb = [[-100.0f32; W]; H];

    // rotation angles (turns/256): spin about two axes
    let ay = pos / 30;
    let ax = pos / 47 + 20;
    let (sy, cy, sx, cx) = (sin(ay), cos(ay), sin(ax), cos(ax));
    let shade = b".:-=+*#%@";
    let n = if solid { 14 } else { 1 };

    // 6 faces: normal axis + sign; u,v span the face
    let mut face = 0;
    while face < 6 {
        let axis = face / 2;
        let sg = if face % 2 == 0 { 1.0f32 } else { -1.0 };
        let mut iu = 0;
        while iu <= n {
            let mut iv = 0;
            while iv <= n {
                let (u, v) = if n == 1 {
                    (0.0, 0.0)
                } else {
                    (iu as f32 / n as f32 * 2.0 - 1.0, iv as f32 / n as f32 * 2.0 - 1.0)
                };
                let mut pts: [(f32, f32, f32); 1] = [(0.0, 0.0, 0.0)];
                let _ = &mut pts;
                // wire mode: walk the face border instead of the fill
                let (u, v) = if solid { (u, v) } else { (u, v) };
                plot_face(axis, sg, u, v, solid, sy, cy, sx, cx, shade, &mut grid, &mut zb);
                iv += 1;
            }
            iu += 1;
        }
        if !solid {
            // draw the 4 border edges of the face densely
            let mut k = 0;
            while k <= 40 {
                let s = k as f32 / 20.0 - 1.0;
                plot_face(axis, sg, s, 1.0, false, sy, cy, sx, cx, shade, &mut grid, &mut zb);
                plot_face(axis, sg, s, -1.0, false, sy, cy, sx, cx, shade, &mut grid, &mut zb);
                plot_face(axis, sg, 1.0, s, false, sy, cy, sx, cx, shade, &mut grid, &mut zb);
                plot_face(axis, sg, -1.0, s, false, sy, cy, sx, cx, shade, &mut grid, &mut zb);
                k += 1;
            }
        }
        face += 1;
    }

    px::rect(0, 0, 480, 40, ink::SURFACE);
    draw_text(1, 0, "ASCII Cube - video", ink::INK);
    let mut r = 0;
    while r < H {
        let row = unsafe { core::str::from_utf8_unchecked(&grid[r]) };
        draw_text(0, 2 + r as i32, row, ink::OK);
        r += 1;
    }

    // timeline
    let frac = pos as f32 / CLIP_MS as f32;
    px::rect(24, 480 - 70, 432, 8, ink::GHOST);
    px::rect(24, 480 - 70, (432.0 * frac) as i32, 8, ink::PINK);
    let mut b = Buf::<40>::new();
    let s = pos / 1000;
    let _ = write!(b, "{}:{:02} / 0:{:02}   x{}.{}", s / 60, s % 60, CLIP_MS / 1000, speed / 2, if speed % 2 == 1 { 5 } else { 0 });
    px::text(24, 480 - 50, b.as_str(), px::T_11, ink::DIM);
    draw_text(1, 24, "L/R speed  OK pause  UP/DOWN seek", ink::DIM);
}

#[allow(clippy::too_many_arguments)]
fn plot_face(
    axis: i32, sg: f32, u: f32, v: f32, solid: bool,
    sy: f32, cy: f32, sx: f32, cx: f32, shade: &[u8],
    grid: &mut [[u8; W]; H], zb: &mut [[f32; W]; H],
) {
    let (p, nrm) = match axis {
        0 => ((sg, u, v), (sg, 0.0, 0.0)),
        1 => ((u, sg, v), (0.0, sg, 0.0)),
        _ => ((u, v, sg), (0.0, 0.0, sg)),
    };
    let rot = |(x, y, z): (f32, f32, f32)| {
        // around Y then X
        let (x1, z1) = (x * cy + z * sy, -x * sy + z * cy);
        let (y2, z2) = (y * cx - z1 * sx, y * sx + z1 * cx);
        (x1, y2, z2)
    };
    let (x, y, z) = rot(p);
    let (_, _, nz) = rot(nrm);
    let (nx, ny, _) = rot(nrm);
    if solid && nz < -0.05 {
        return; // back face
    }
    // light from upper left front
    let l = (-nx * 0.4 - ny * 0.5 + nz * 0.76).max(0.0);
    let ch = if solid {
        shade[((l * 8.99) as usize).min(8)]
    } else if z > 0.0 { b'#' } else { b'+' };
    // simple perspective
    let d = 4.2 / (4.2 - z * 0.9);
    let gx = 20.0 + x * 9.0 * d * 1.0;
    let gy = 10.0 + y * 9.0 * d * 0.5; // cells are ~half as wide as tall
    let (gx, gy) = (gx as i32, gy as i32);
    if gx < 0 || gy < 0 || gx >= W as i32 || gy >= H as i32 {
        return;
    }
    let (gx, gy) = (gx as usize, gy as usize);
    if z > zb[gy][gx] {
        zb[gy][gx] = z;
        grid[gy][gx] = ch;
    }
}

fn on_key(k: i32) -> bool {
    unsafe {
        match k {
            key::OK => PLAYING = !PLAYING,
            key::SOFT_L => SOLID = !SOLID,
            key::RIGHT => SPEED = (SPEED + 1).min(8),
            key::LEFT => SPEED = (SPEED - 1).max(1),
            key::UP => POS = (POS + 2000) % CLIP_MS,
            key::DOWN => POS = (POS + CLIP_MS - 2000) % CLIP_MS,
            _ => return false,
        }
    }
    true
}

app! {
    manifest: r#"{"id":"asciicube","name":"ASCII Cube","short":"CUBE","group":"media","capabilities":["screen"],"perms":[]}"#,
    init: || {},
    render: render,
    on_key: on_key,
}
