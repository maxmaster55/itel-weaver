//! Convolution: animated multiply-and-sum of a 3x3 kernel sliding over a 5x5 input.
#![no_std]

use core::fmt::Write;
use weaver_sdk::{app, ink, key, px, set_softkeys, Buf};

const IN: [[i32; 5]; 5] = [
    [1, 2, 0, 1, 3],
    [0, 1, 3, 1, 2],
    [2, 1, 0, 2, 1],
    [1, 0, 2, 3, 0],
    [3, 1, 1, 0, 2],
];
const K: [[i32; 3]; 3] = [[1, 0, -1], [1, 0, -1], [1, 0, -1]];
const STEP_MS: i32 = 300;
const DONE: i32 = 12; // steps 0..8 show products, 9 sum, 10-11 hold

static mut POS: i32 = 0;
static mut STEP: i32 = 0;
static mut LAST: i32 = 0;
static mut PAUSED: bool = false;
static mut OUT: [i32; 9] = [0; 9];

fn sum_at(p: i32) -> i32 {
    let (r, c) = ((p / 3) as usize, (p % 3) as usize);
    let mut s = 0;
    for i in 0..3 {
        for j in 0..3 {
            s += IN[r + i][c + j] * K[i][j];
        }
    }
    s
}

fn init() {
    for p in 0..9 {
        unsafe { OUT[p as usize] = sum_at(p) };
    }
}

fn num(x: i32, y: i32, v: i32, size: i32, col: i32, w: i32) {
    let mut b = Buf::<8>::new();
    let _ = write!(b, "{v}");
    let tw = px::text_width(b.as_str(), size);
    px::text(x + (w - tw) / 2, y, b.as_str(), size, col);
}

fn render(t_ms: i32) {
    let (mut pos, mut step) = unsafe { (POS, STEP) };
    unsafe {
        if !PAUSED && t_ms - LAST >= STEP_MS {
            LAST = t_ms;
            step += 1;
            if step >= DONE {
                step = 0;
                pos = (pos + 1) % 9;
            }
            POS = pos;
            STEP = step;
        }
    }
    px::clear(ink::CANVAS);
    set_softkeys("Restart", if unsafe { PAUSED } { "Play" } else { "Pause" }, "Back");
    px::text(20, 10, "Convolution", px::T_15, ink::PINK);
    px::text(20, 46, "input 5x5", px::T_11, ink::DIM);
    px::text(280, 46, "kernel 3x3", px::T_11, ink::DIM);

    let (r0, c0) = (pos / 3, pos % 3);
    // input grid, 44px cells
    for r in 0..5 {
        for c in 0..5 {
            let inside = r >= r0 && r < r0 + 3 && c >= c0 && c < c0 + 3;
            let x = 20 + c * 44;
            let y = 66 + r * 44;
            if inside {
                px::rect(x, y, 42, 42, ink::RAISED);
            }
            px::frame(x, y, 42, 42, 2, if inside { ink::PINK } else { ink::STROKE_STRONG });
            num(x, y + 8, IN[r as usize][c as usize], px::T_15, if inside { ink::INK } else { ink::DIM }, 42);
        }
    }
    // kernel, 38px cells
    let mut sum = 0;
    for i in 0..3 {
        for j in 0..3 {
            let x = 280 + j * 40;
            let y = 66 + i * 40;
            let n = i * 3 + j;
            let shown = step > n || step >= 9;
            let cur = step == n;
            px::frame(x, y, 38, 38, 2, if cur { ink::AMBER } else { ink::COLD });
            num(x, y + 6, K[i as usize][j as usize], px::T_15, ink::COLD, 38);
            if shown {
                sum += IN[(r0 + i) as usize][(c0 + j) as usize] * K[i as usize][j as usize];
            }
        }
    }
    // current product line
    let mut b = Buf::<48>::new();
    if step < 9 {
        let (i, j) = ((step / 3) as usize, (step % 3) as usize);
        let a = IN[r0 as usize + i][c0 as usize + j];
        let _ = write!(b, "{} x {} = {}", a, K[i][j], a * K[i][j]);
        px::text(280, 196, b.as_str(), px::T_13, ink::AMBER);
    } else {
        px::text(280, 196, "sum of 9", px::T_13, ink::OK);
    }
    let mut s = Buf::<24>::new();
    let _ = write!(s, "sum = {sum}");
    px::text(280, 226, s.as_str(), px::T_15, if step >= 9 { ink::OK } else { ink::INK });

    // output grid
    px::text(280, 266, "output 3x3", px::T_11, ink::DIM);
    for p in 0..9 {
        let x = 280 + (p % 3) * 40;
        let y = 288 + (p / 3) * 40;
        let done = p < pos || (p == pos && step >= 9);
        let cur = p == pos;
        px::frame(x, y, 38, 38, 2, if cur { ink::OK } else { ink::STROKE_STRONG });
        if done {
            num(x, y + 6, unsafe { OUT[p as usize] }, px::T_13, ink::OK, 38);
        }
    }
    // explain
    px::text(20, 296, "multiply each pair,", px::T_11, ink::MID);
    px::text(20, 320, "add them up: one", px::T_11, ink::MID);
    px::text(20, 344, "output cell. Slide", px::T_11, ink::MID);
    px::text(20, 368, "the kernel, repeat.", px::T_11, ink::MID);
    px::text(20, 400, "Kernel 1 0 -1 finds", px::T_11, ink::DIM);
    px::text(20, 424, "vertical edges.", px::T_11, ink::DIM);
    let mut f = Buf::<24>::new();
    let _ = write!(f, "cell {}/9", pos + 1);
    px::text(20, 456, f.as_str(), px::T_11, ink::DIM);
}

fn on_key(k: i32) -> bool {
    unsafe {
        match k {
            key::OK => PAUSED = !PAUSED,
            key::RIGHT | key::DOWN => {
                POS = (POS + 1) % 9;
                STEP = 9;
            }
            key::LEFT | key::UP => {
                POS = (POS + 8) % 9;
                STEP = 9;
            }
            key::SOFT_L => {
                // restart from the first cell
                POS = 0;
                STEP = 0;
            }
            _ => return false,
        }
    }
    true
}

app! {
    manifest: r#"{"id":"convolve","name":"Convolution","short":"conv","group":"tools","capabilities":["screen"],"perms":[]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
