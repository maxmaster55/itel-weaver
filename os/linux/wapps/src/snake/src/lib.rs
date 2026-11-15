//! Snake+: levels, walls, bonus food, high score, pause.
#![no_std]

use core::fmt::Write;
use weaver_phone::vibrate;
use weaver_sdk::{app, draw_text, ink, key, prefs, px, set_softkeys, Buf};

const N: usize = 24; // board is N x N cells of 20 canvas px
const CELL: i32 = 20;
const OY: i32 = 70; // board top in canvas px

#[derive(Clone, Copy, PartialEq)]
enum St {
    Title,
    Play,
    Pause,
    Over,
}

struct G {
    st: St,
    bx: [u8; N * N],
    by: [u8; N * N],
    len: usize,
    dir: u8, // 0 up 1 right 2 down 3 left
    next: u8,
    fx: u8,
    fy: u8,
    bonus: (u8, u8, i32), // x, y, ticks left (0 = none)
    walls: [bool; N * N],
    score: i32,
    hi: i32,
    level: i32,
    foods: i32,
    eaten: i32,
    last: i32,
    seed: u32,
    flash: i32,
}

static mut S: G = G {
    st: St::Title,
    bx: [0; N * N],
    by: [0; N * N],
    len: 0,
    dir: 1,
    next: 1,
    fx: 0,
    fy: 0,
    bonus: (0, 0, 0),
    walls: [false; N * N],
    score: 0,
    hi: 0,
    level: 1,
    foods: 0,
    eaten: 0,
    last: 0,
    seed: 12345,
    flash: 0,
};

fn g() -> &'static mut G {
    #[allow(static_mut_refs)]
    unsafe {
        &mut S
    }
}

impl G {
    fn rnd(&mut self, m: u32) -> u32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        x % m
    }
    fn occupied(&self, x: u8, y: u8) -> bool {
        if self.walls[y as usize * N + x as usize] {
            return true;
        }
        for i in 0..self.len {
            if self.bx[i] == x && self.by[i] == y {
                return true;
            }
        }
        false
    }
    fn free_cell(&mut self) -> (u8, u8) {
        for _ in 0..400 {
            let x = self.rnd(N as u32) as u8;
            let y = self.rnd(N as u32) as u8;
            if !self.occupied(x, y) && !(x == self.fx && y == self.fy) {
                return (x, y);
            }
        }
        (0, 0)
    }
    fn new_game(&mut self, t: i32) {
        self.seed ^= (t as u32).wrapping_mul(2654435761) | 1;
        self.walls = [false; N * N];
        self.len = 3;
        for i in 0..3 {
            self.bx[i] = (12 - i) as u8;
            self.by[i] = 12;
        }
        self.dir = 1;
        self.next = 1;
        self.score = 0;
        self.level = 1;
        self.foods = 0;
        self.eaten = 0;
        self.bonus.2 = 0;
        self.fx = 0;
        self.fy = 0;
        let f = self.free_cell();
        self.fx = f.0;
        self.fy = f.1;
        self.last = t;
        self.st = St::Play;
    }
    fn add_walls(&mut self) {
        let want = (self.level - 1).min(12) as usize * 2;
        let mut have = self.walls.iter().filter(|w| **w).count();
        let mut tries = 0;
        while have < want && tries < 300 {
            tries += 1;
            let x = self.rnd(N as u32) as i32;
            let y = self.rnd(N as u32) as i32;
            let hx = self.bx[0] as i32;
            let hy = self.by[0] as i32;
            if (x - hx).abs() < 5 && (y - hy).abs() < 5 {
                continue;
            }
            if self.occupied(x as u8, y as u8) || (x as u8 == self.fx && y as u8 == self.fy) {
                continue;
            }
            self.walls[y as usize * N + x as usize] = true;
            have += 1;
        }
    }
    fn interval(&self) -> i32 {
        (190 - self.level * 14).max(60)
    }
    fn die(&mut self) {
        self.st = St::Over;
        vibrate::ms(250);
        if self.score > self.hi {
            self.hi = self.score;
            prefs::set_int("hi", self.hi as i64);
        }
    }
    fn step(&mut self) {
        self.dir = self.next;
        let (mut nx, mut ny) = (self.bx[0] as i32, self.by[0] as i32);
        match self.dir {
            0 => ny -= 1,
            1 => nx += 1,
            2 => ny += 1,
            _ => nx -= 1,
        }
        // walls of the board wrap around (levels 1-2), kill from level 3
        if nx < 0 || ny < 0 || nx >= N as i32 || ny >= N as i32 {
            if self.level >= 3 {
                return self.die();
            }
            nx = (nx + N as i32) % N as i32;
            ny = (ny + N as i32) % N as i32;
        }
        let (nx, ny) = (nx as u8, ny as u8);
        if self.walls[ny as usize * N + nx as usize] {
            return self.die();
        }
        let eat = nx == self.fx && ny == self.fy;
        let bon = self.bonus.2 > 0 && nx == self.bonus.0 && ny == self.bonus.1;
        let body = if eat || bon { self.len } else { self.len - 1 };
        for i in 0..body {
            if self.bx[i] == nx && self.by[i] == ny {
                return self.die();
            }
        }
        let n = if eat || bon { self.len + 1 } else { self.len }.min(N * N - 1);
        self.bx.copy_within(0..n - 1, 1);
        self.by.copy_within(0..n - 1, 1);
        self.bx[0] = nx;
        self.by[0] = ny;
        self.len = n;
        if self.bonus.2 > 0 {
            self.bonus.2 -= 1;
        }
        if bon {
            self.score += 50 * self.level;
            self.bonus.2 = 0;
            vibrate::ms(40);
        }
        if eat {
            self.score += 10 * self.level;
            self.foods += 1;
            self.eaten += 1;
            vibrate::ms(25);
            if self.foods % 5 == 0 {
                self.level += 1;
                self.flash = 40;
                self.add_walls();
                vibrate::ms(120);
            }
            let f = self.free_cell();
            self.fx = f.0;
            self.fy = f.1;
            if self.eaten % 4 == 0 {
                let b = self.free_cell();
                self.bonus = (b.0, b.1, 40);
            }
        }
    }
}

fn init() {
    g().hi = prefs::get_int("hi").unwrap_or(0) as i32;
}

fn render(t: i32) {
    let s = g();
    if s.st == St::Play && t - s.last >= s.interval() {
        s.last = t;
        s.step();
    }
    set_softkeys(
        match s.st {
            St::Play | St::Pause => "Restart",
            _ => "",
        },
        match s.st {
            St::Title | St::Over => "Play",
            St::Play => "Pause",
            St::Pause => "Resume",
        },
        "Back",
    );
    let mut b = Buf::<40>::new();
    let _ = write!(b, "Score {}  Lv {}  Hi {}", s.score, s.level, s.hi);
    draw_text(1, 0, b.as_str(), ink::INK);

    px::rect(0, OY - 4, 480, 4, ink::STROKE_STRONG);
    // food
    px::rect(s.fx as i32 * CELL + 3, OY + s.fy as i32 * CELL + 3, CELL - 6, CELL - 6, ink::ALERT);
    if s.bonus.2 > 0 && (s.bonus.2 > 10 || (t / 120) % 2 == 0) {
        px::rect(s.bonus.0 as i32 * CELL + 1, OY + s.bonus.1 as i32 * CELL + 1, CELL - 2, CELL - 2, ink::AMBER);
    }
    for i in 0..N * N {
        if s.walls[i] {
            px::rect((i % N) as i32 * CELL, OY + (i / N) as i32 * CELL, CELL, CELL, ink::STROKE_STRONG);
        }
    }
    if s.st != St::Title {
        for i in (0..s.len).rev() {
            let c = if i == 0 { ink::PINK } else { ink::OK };
            px::rect(s.bx[i] as i32 * CELL + 1, OY + s.by[i] as i32 * CELL + 1, CELL - 2, CELL - 2, c);
        }
    }
    if s.flash > 0 {
        s.flash -= 1;
        let mut l = Buf::<16>::new();
        let _ = write!(l, "LEVEL {}", s.level);
        px::text_centred(240, 200, l.as_str(), px::T_23, ink::AMBER);
    }
    match s.st {
        St::Title => {
            px::rect(60, 150, 360, 190, ink::SURFACE);
            px::frame(60, 150, 360, 190, 4, ink::PINK);
            px::text_centred(240, 170, "SNAKE+", px::T_23, ink::PINK);
            px::text_centred(240, 230, "Arrows / 2468 steer", px::T_13, ink::INK);
            px::text_centred(240, 260, "Eat red, gold = bonus", px::T_13, ink::DIM);
            px::text_centred(240, 290, "5 foods = next level", px::T_13, ink::DIM);
            px::text_centred(240, 315, "OK to start", px::T_13, ink::AMBER);
        }
        St::Pause => px::text_centred(240, 250, "PAUSED", px::T_23, ink::AMBER),
        St::Over => {
            px::rect(60, 170, 360, 150, ink::SURFACE);
            px::frame(60, 170, 360, 150, 4, ink::ALERT);
            px::text_centred(240, 185, "GAME OVER", px::T_23, ink::ALERT);
            let mut r = Buf::<32>::new();
            let _ = write!(r, "Score {}  Level {}", s.score, s.level);
            px::text_centred(240, 245, r.as_str(), px::T_13, ink::INK);
            let mut h = Buf::<32>::new();
            let _ = write!(h, "High score {}", s.hi);
            px::text_centred(240, 275, h.as_str(), px::T_13, ink::AMBER);
        }
        St::Play => {}
    }
}

fn turn(s: &mut G, d: u8) {
    // cannot reverse onto yourself
    if (s.dir + 2) % 4 != d {
        s.next = d;
    }
}

fn on_key(k: i32) -> bool {
    let s = g();
    match k {
        key::UP => turn(s, 0),
        key::RIGHT => turn(s, 1),
        key::DOWN => turn(s, 2),
        key::LEFT => turn(s, 3),
        x if x == key::DIGIT + 2 => turn(s, 0),
        x if x == key::DIGIT + 6 => turn(s, 1),
        x if x == key::DIGIT + 8 => turn(s, 2),
        x if x == key::DIGIT + 4 => turn(s, 3),
        key::OK => match s.st {
            St::Title | St::Over => s.new_game(s.last + 1),
            St::Play => s.st = St::Pause,
            St::Pause => {
                s.st = St::Play;
            }
        },
        key::SOFT_L => {
            if s.st == St::Play || s.st == St::Pause {
                s.new_game(s.last + 7);
            } else {
                return false;
            }
        }
        _ => return false,
    }
    true
}

app! {
    manifest: r#"{"id":"snake","name":"Snake+","short":"snak","group":"games","capabilities":["screen","prefs"],"perms":["vibrate"]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
