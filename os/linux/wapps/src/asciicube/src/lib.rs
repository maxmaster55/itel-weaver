//! ASCII Cube: a tiny "video player" that plays a looping clip of a cube
//! drawn with text characters, spinning around itself.
#![no_std]

use core::fmt::Write;
use weaver_sdk::{app, draw_bar, draw_text, ink, key, set_softkeys, Buf, Column};

const W: usize = 38;
const H: usize = 18;
const CLIP_MS: i32 = 12000; // one loop of the "video"
const PI: f32 = 3.14159265;

static mut GRID: [[u8; W]; H] = [[b' '; W]; H];
static mut POS: i32 = 0; // clip position in ms
static mut LAST: i32 = 0;
static mut PLAYING: bool = true;
const SPEEDS: [i32; 5] = [1, 2, 4, 6, 8]; // half-units
static mut SPEED_I: usize = 1;

fn sin(mut x: f32) -> f32 {
    // range reduce to -PI..PI, then a parabola approximation with correction
    let two = 2.0 * PI;
    while x > PI {
        x -= two;
    }
    while x < -PI {
        x += two;
    }
    let b = 4.0 / PI;
    let c = -4.0 / (PI * PI);
    let y = b * x + c * x * if x < 0.0 { -x } else { x };
    let p = 0.225;
    p * (y * if y < 0.0 { -y } else { y } - y) + y
}
fn cos(x: f32) -> f32 {
    sin(x + PI / 2.0)
}

fn plot(x: i32, y: i32, ch: u8) {
    if x >= 0 && y >= 0 && (x as usize) < W && (y as usize) < H {
        unsafe { GRID[y as usize][x as usize] = ch };
    }
}

fn line(x0: i32, y0: i32, x1: i32, y1: i32, ch: u8) {
    let (mut x, mut y) = (x0, y0);
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    for _ in 0..200 {
        plot(x, y, ch);
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

fn draw_cube(pos_ms: i32) {
    unsafe { GRID = [[b' '; W]; H] };
    let t = pos_ms as f32 / CLIP_MS as f32 * 2.0 * PI * 2.0; // two turns per loop
    let (ay, ax, az) = (t, t * 0.5 + 0.6, t * 0.25);
    let (sy, cy, sx, cx, sz, cz) = (sin(ay), cos(ay), sin(ax), cos(ax), sin(az), cos(az));
    let mut pts = [(0i32, 0i32, 0i32); 8];
    for i in 0..8 {
        let mut x = if i & 1 == 0 { -1.0 } else { 1.0 };
        let mut y = if i & 2 == 0 { -1.0 } else { 1.0 };
        let mut z = if i & 4 == 0 { -1.0 } else { 1.0 };
        // rotate Y
        let (nx, nz) = (x * cy + z * sy, -x * sy + z * cy);
        x = nx;
        z = nz;
        // rotate X
        let (ny, nz) = (y * cx - z * sx, y * sx + z * cx);
        y = ny;
        z = nz;
        // rotate Z
        let (nx, ny) = (x * cz - y * sz, x * sz + y * cz);
        x = nx;
        y = ny;
        let persp = 4.0 / (4.0 + z);
        let px = (W as f32 / 2.0) + x * persp * 11.0;
        let py = (H as f32 / 2.0) + y * persp * 6.0;
        pts[i] = (px as i32, py as i32, (z * 10.0) as i32);
    }
    for a in 0..8usize {
        for bit in [1usize, 2, 4] {
            let b = a ^ bit;
            if a < b {
                let z = (pts[a].2 + pts[b].2) / 2;
                let ch = if z < -5 { b'#' } else if z < 5 { b'+' } else { b'.' };
                line(pts[a].0, pts[a].1, pts[b].0, pts[b].1, ch);
            }
        }
    }
    for p in pts.iter() {
        plot(p.0, p.1, b'@');
    }
}

fn init() {}

fn render(t_ms: i32) {
    unsafe {
        let dt = (t_ms - LAST).clamp(0, 200);
        LAST = t_ms;
        if PLAYING {
            POS = (POS + dt * SPEEDS[SPEED_I] / 2) % CLIP_MS;
        }
    }
    let (pos, playing, si) = unsafe { (POS, PLAYING, SPEED_I) };
    draw_cube(pos);

    let mut c = Column::new();
    c.title("ASCII Cube");
    let _ = c;

    unsafe {
        for (r, row) in GRID.iter().enumerate() {
            if let Ok(s) = core::str::from_utf8(row) {
                draw_text(1, 3 + r as i32, s, ink::OK);
            }
        }
    }

    let mut b = Buf::<40>::new();
    let secs = pos / 1000;
    let _ = write!(
        b,
        "{} {:02}:{:02}/{:02}:{:02}  {}.{}x",
        if playing { ">" } else { "||" },
        secs / 60,
        secs % 60,
        CLIP_MS / 60000,
        (CLIP_MS / 1000) % 60,
        SPEEDS[si] / 2,
        if SPEEDS[si] % 2 == 1 { 5 } else { 0 }
    );
    draw_text(1, 22, b.as_str(), ink::INK);
    draw_bar(1, 23, 38, pos as f32 / CLIP_MS as f32, ink::PINK);
    draw_text(1, 24, "L/R speed  OK play/pause  UP/DN seek", ink::DIM);
    set_softkeys("Restart", if playing { "Pause" } else { "Play" }, "Back");
}

fn on_key(k: i32) -> bool {
    unsafe {
        match k {
            key::OK => PLAYING = !PLAYING,
            key::SOFT_L => POS = 0,
            key::RIGHT => {
                if SPEED_I < SPEEDS.len() - 1 {
                    SPEED_I += 1
                }
            }
            key::LEFT => {
                if SPEED_I > 0 {
                    SPEED_I -= 1
                }
            }
            key::UP => POS = (POS + CLIP_MS - 1000) % CLIP_MS,
            key::DOWN => POS = (POS + 1000) % CLIP_MS,
            _ => return false,
        }
    }
    true
}

app! {
    manifest: r#"{"id":"asciicube","name":"ASCII Cube","short":"cube","group":"tools","capabilities":["screen"],"perms":[]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
