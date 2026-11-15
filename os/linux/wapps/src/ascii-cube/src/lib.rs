//! ASCII Cube: a tiny "video player" that plays a looping clip of a cube
//! spinning around itself, drawn live in ASCII characters.
#![no_std]

use core::fmt::Write;
use weaver_sdk::{app, draw_bar, draw_text, ink, key, set_softkeys, Buf};

const W: usize = 40;
const H: usize = 19;
const N: i32 = 13; // samples per face edge
const CLIP_MS: i32 = 12000; // length of the "video"

static mut POS: i32 = 0; // playback position, ms
static mut LAST_T: i32 = 0;
static mut PLAYING: bool = true;
static mut SPEED: i32 = 2; // 1..4 -> x0.5, x1, x1.5 ... shown as x/2
static mut STYLE: bool = false;

fn sin(x: f32) -> f32 {
    const PI: f32 = 3.14159265;
    let mut x = x;
    while x > PI { x -= 2.0 * PI; }
    while x < -PI { x += 2.0 * PI; }
    let y = 1.27323954 * x - 0.405284735 * x * if x < 0.0 { -x } else { x };
    let a = if y < 0.0 { -y } else { y };
    0.225 * (y * a - y) + y
}
fn cos(x: f32) -> f32 { sin(x + 1.57079633) }

fn init() {}

fn render(t_ms: i32) {
    unsafe {
        let dt = (t_ms - LAST_T).clamp(0, 200);
        LAST_T = t_ms;
        if PLAYING {
            POS = (POS + dt * SPEED / 2) % CLIP_MS;
        }
    }
    let (pos, playing, speed, style) = unsafe { (POS, PLAYING, SPEED, STYLE) };
    set_softkeys("Slower", if playing { "Pause" } else { "Play" }, "Faster");

    let secs = pos as f32 / 1000.0;
    let a = secs * 1.1;
    let b = secs * 0.7;
    let (sa, ca, sb, cb) = (sin(a), cos(a), sin(b), cos(b));

    let mut grid = [[b' '; W]; H];
    let mut zb = [[-100.0f32; W]; H];
    // light direction (normalised-ish)
    let (lx, ly, lz) = (-0.4f32, -0.5f32, 0.77f32);
    let ramp: &[u8] = if style { b".:-=+*#%@" } else { b".,:;ox%#@" };

    for face in 0..6 {
        let axis = face % 3;
        let sgn = if face < 3 { 1.0f32 } else { -1.0 };
        for i in 0..N {
            for j in 0..N {
                let u = (i as f32 / (N - 1) as f32) * 2.0 - 1.0;
                let v = (j as f32 / (N - 1) as f32) * 2.0 - 1.0;
                let (p, n) = match axis {
                    0 => ([sgn, u, v], [sgn, 0.0, 0.0]),
                    1 => ([u, sgn, v], [0.0, sgn, 0.0]),
                    _ => ([u, v, sgn], [0.0, 0.0, sgn]),
                };
                let rot = |q: [f32; 3]| {
                    // around Y by a, then around X by b
                    let x1 = q[0] * ca + q[2] * sa;
                    let z1 = -q[0] * sa + q[2] * ca;
                    let y2 = q[1] * cb - z1 * sb;
                    let z2 = q[1] * sb + z1 * cb;
                    [x1, y2, z2]
                };
                let rp = rot(p);
                let rn = rot(n);
                if rn[2] <= 0.0 { continue; } // back face
                let d = 3.6 / (3.6 - rp[2] * 0.6);
                let sx = (W as f32 / 2.0 + rp[0] * 9.5 * d) as i32;
                let sy = (H as f32 / 2.0 + rp[1] * 4.6 * d) as i32;
                if sx < 0 || sy < 0 || sx >= W as i32 || sy >= H as i32 { continue; }
                let l = rn[0] * lx + rn[1] * ly + rn[2] * lz;
                let l = if l < 0.0 { 0.0 } else { l };
                let mut k = (l * (ramp.len() - 1) as f32 * 1.2) as usize;
                // bright edges
                let e = if u.abs() > 0.9 || v.abs() > 0.9 { 1 } else { 0 };
                k += e * 2;
                if k >= ramp.len() { k = ramp.len() - 1; }
                // fill the 2 cells a sample spans horizontally
                for dx in 0..2i32 {
                    let x = sx + dx;
                    if x >= W as i32 { continue; }
                    let (x, y) = (x as usize, sy as usize);
                    if rp[2] > zb[y][x] {
                        zb[y][x] = rp[2];
                        grid[y][x] = ramp[k];
                    }
                }
            }
        }
    }

    // "screen" of the player
    draw_text(1, 0, "ASCII Cube  -  video player", ink::PINK);
    for (r, row) in grid.iter().enumerate() {
        if let Ok(s) = core::str::from_utf8(row) {
            draw_text(0, 1 + r as i32, s, ink::OK);
        }
    }

    // transport bar
    draw_bar(1, 21, 38, pos as f32 / CLIP_MS as f32, ink::PINK);
    let mut l = Buf::<40>::new();
    let _ = write!(
        l,
        "{} {:02}:{:02}/{:02}:{:02}  x{}.{}",
        if playing { ">" } else { "||" },
        pos / 60000,
        pos / 1000 % 60,
        CLIP_MS / 60000,
        CLIP_MS / 1000 % 60,
        speed / 2,
        if speed % 2 == 1 { 5 } else { 0 }
    );
    draw_text(1, 22, l.as_str(), ink::INK);
    draw_text(1, 24, "OK play/pause  </> seek  *style", ink::DIM);
}

fn on_key(k: i32) -> bool {
    unsafe {
        match k {
            key::OK => PLAYING = !PLAYING,
            key::SOFT_L | key::DOWN => { if SPEED > 1 { SPEED -= 1 } }
            key::SOFT_R | key::UP => { if SPEED < 6 { SPEED += 1 } }
            key::LEFT => POS = (POS - 1500).rem_euclid(CLIP_MS),
            key::RIGHT => POS = (POS + 1500) % CLIP_MS,
            key::STAR => STYLE = !STYLE,
            key::DIGIT => POS = 0,
            _ => return k == key::SOFT_R && false,
        }
    }
    true
}

app! {
    manifest: r#"{"id":"ascii-cube","name":"ASCII Cube","short":"cube","group":"tools","capabilities":["screen"],"perms":[]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
