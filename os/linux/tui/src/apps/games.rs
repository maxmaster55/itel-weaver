//! Two small original games: Trail (steer a glowing trail to collect sparks,
//! don't hit the wall or yourself) and Fuse (slide number tiles so equal
//! ones fuse into the next power). Best scores are in <data>/scores.txt.

use super::kit::Rng;
use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, ROW};

fn best_get(cx: &Cx, game: &str) -> u32 {
    std::fs::read_to_string(cx.path("scores.txt")).unwrap_or_default().lines().find_map(|l| l.strip_prefix(&format!("{game} "))?.trim().parse().ok()).unwrap_or(0)
}

fn best_set(cx: &Cx, game: &str, v: u32) {
    let old = std::fs::read_to_string(cx.path("scores.txt")).unwrap_or_default();
    let mut s: String = old.lines().filter(|l| !l.starts_with(&format!("{game} "))).map(|l| format!("{l}\n")).collect();
    s.push_str(&format!("{game} {v}\n"));
    let _ = std::fs::write(cx.path("scores.txt"), s);
}

/// The games menu.
pub struct Games {
    list: List,
}

impl Games {
    pub fn new() -> Self {
        let mut list = List::new();
        list.n = 2;
        Games { list }
    }
}

impl Screen for Games {
    fn title(&self) -> String {
        "Games".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Play".into(), "Back".into())
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => Nav::Push(if self.list.sel == 0 { Box::new(Trail::new()) as Box<dyn Screen> } else { Box::new(Fuse::new()) }),
            Ev::Press(Key::SoftR) => Nav::Pop,
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, 120, "games");
        let rows = [("Trail", "collect sparks, grow", "trail"), ("Fuse", "slide and fuse numbers", "fuse")];
        self.list.draw(g, t, ui::GUTTER + 2, 16, W - 2 * ui::GUTTER - 4, 100 - 4, ROW + 14, |g, i, y, sel| {
            g.text_big(ui::CX0, y + 2, rows[i].0, if sel { t.accent } else { t.ink });
            g.text(ui::CX0, y + 20, rows[i].1, t.dim);
            g.text_right(W - 14, y + 6, &format!("best {}", best_get(cx, rows[i].2)), t.dim);
        });
    }
}

// ---------------------------------------------------------------- Trail

const GW: i32 = 20;
const GH: i32 = 22;
const CELL: i32 = 11;

pub struct Trail {
    body: std::collections::VecDeque<(i32, i32)>,
    dir: (i32, i32),
    next_dir: (i32, i32),
    spark: (i32, i32),
    score: u32,
    best: u32,
    acc: f64,
    over: bool,
    paused: bool,
    rng: Rng,
    started: bool,
}

impl Trail {
    pub fn new() -> Self {
        let mut t = Trail { body: Default::default(), dir: (1, 0), next_dir: (1, 0), spark: (0, 0), score: 0, best: 0, acc: 0.0, over: false, paused: true, rng: Rng::new(), started: false };
        t.reset();
        t
    }
    fn reset(&mut self) {
        self.body.clear();
        for i in 0..3 {
            self.body.push_front((4 + i, GH / 2));
        }
        self.dir = (1, 0);
        self.next_dir = (1, 0);
        self.score = 0;
        self.over = false;
        self.paused = true;
        self.place();
    }
    fn place(&mut self) {
        if self.body.len() >= (GW * GH) as usize {
            self.over = true;
            return;
        }
        loop {
            let p = (self.rng.below(GW as u32) as i32, self.rng.below(GH as u32) as i32);
            if !self.body.contains(&p) {
                self.spark = p;
                return;
            }
        }
    }
    fn step(&mut self, cx: &Cx) {
        self.dir = self.next_dir;
        let h = *self.body.front().unwrap();
        let n = (h.0 + self.dir.0, h.1 + self.dir.1);
        let eating = n == self.spark;
        if n.0 < 0 || n.1 < 0 || n.0 >= GW || n.1 >= GH || self.body.iter().skip(if eating { 0 } else { 1 }).any(|&b| b == n) && !(!eating && self.body.back() == Some(&n)) {
            self.over = true;
            if self.score > self.best {
                self.best = self.score;
                best_set(cx, "trail", self.best);
            }
            return;
        }
        self.body.push_front(n);
        if eating {
            self.score += 1;
            self.place();
        } else {
            self.body.pop_back();
        }
    }
}

impl Screen for Trail {
    fn title(&self) -> String {
        "Trail".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), if self.over { "Again".into() } else if self.paused { "Go".into() } else { "Pause".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.best = best_get(cx, "trail");
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        let want = match e {
            Ev::Press(Key::Up) | Ev::Press(Key::Digit(2)) => Some((0, -1)),
            Ev::Press(Key::Down) | Ev::Press(Key::Digit(8)) => Some((0, 1)),
            Ev::Press(Key::Left) | Ev::Press(Key::Digit(4)) => Some((-1, 0)),
            Ev::Press(Key::Right) | Ev::Press(Key::Digit(6)) => Some((1, 0)),
            _ => None,
        };
        if let Some(d) = want {
            if d.0 + self.dir.0 != 0 || d.1 + self.dir.1 != 0 {
                self.next_dir = d;
            }
            if !self.over {
                self.paused = false;
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                if self.over {
                    self.reset();
                } else {
                    self.paused = !self.paused;
                }
            }
            Ev::Press(Key::SoftR) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        if self.paused || self.over {
            return false;
        }
        self.acc = (self.acc + dt).min(0.4);
        true
    }
    fn tick(&mut self, _cx: &mut Cx) -> Nav {
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        if !self.started {
            self.started = true;
        }
        // steps from the accumulated time: faster as the score grows
        let period = (0.20 - self.score as f64 * 0.004).max(0.07);
        while self.acc >= period && !self.over {
            self.acc -= period;
            self.step(cx);
        }
        g.text(ui::CX0, 4, &format!("score {}", self.score), t.accent);
        g.text_right(ui::CX1, 4, &format!("best {}", self.best.max(self.score)), t.dim);
        let (ox, oy) = ((W - GW * CELL) / 2, 16);
        g.rbox(ox - 2, oy - 2, GW * CELL + 4, GH * CELL + 4, t.line);
        g.fill(ox, oy, GW * CELL, GH * CELL, t.panel);
        let n = self.body.len();
        for (i, &(x, y)) in self.body.iter().enumerate() {
            let c = mix(t.accent, t.accent_soft, (i * 255 / n.max(1)) as u32);
            g.fill(ox + x * CELL + 1, oy + y * CELL + 1, CELL - 2, CELL - 2, if self.over { t.danger } else if i == 0 { t.ink } else { c });
        }
        let (sx, sy) = (ox + self.spark.0 * CELL, oy + self.spark.1 * CELL);
        g.fill(sx + 4, sy + 1, 3, 9, t.ok);
        g.fill(sx + 1, sy + 4, 9, 3, t.ok);
        if self.over {
            g.rfill(50, 110, W - 100, 40, t.sel);
            g.rbox(50, 110, W - 100, 40, t.danger);
            g.text_center(W / 2, 118, "trail ended", t.ink);
            g.text_center(W / 2, 132, "OK: again", t.dim);
        } else if self.paused {
            g.text_center(W / 2, 230, "arrows to steer, OK to pause", t.dim);
        }
    }
}

// ---------------------------------------------------------------- Fuse

pub struct Fuse {
    b: [[u32; 4]; 4],
    score: u32,
    best: u32,
    over: bool,
    won: bool,
    rng: Rng,
}

impl Fuse {
    pub fn new() -> Self {
        let mut f = Fuse { b: [[0; 4]; 4], score: 0, best: 0, over: false, won: false, rng: Rng::new() };
        f.add();
        f.add();
        f
    }
    fn add(&mut self) {
        let free: Vec<(usize, usize)> = (0..4).flat_map(|r| (0..4).map(move |c| (r, c))).filter(|&(r, c)| self.b[r][c] == 0).collect();
        if free.is_empty() {
            return;
        }
        let (r, c) = free[self.rng.below(free.len() as u32) as usize];
        self.b[r][c] = if self.rng.below(10) == 0 { 4 } else { 2 };
    }
    /// Slide a line toward index 0; returns the points scored.
    fn slide_line(l: [u32; 4]) -> ([u32; 4], u32) {
        let v: Vec<u32> = l.iter().copied().filter(|&x| x != 0).collect();
        let (mut out, mut pts, mut i) = ([0u32; 4], 0, 0);
        let mut o = 0;
        while i < v.len() {
            if i + 1 < v.len() && v[i] == v[i + 1] {
                out[o] = v[i] * 2;
                pts += out[o];
                i += 2;
            } else {
                out[o] = v[i];
                i += 1;
            }
            o += 1;
        }
        (out, pts)
    }
    fn mv(&mut self, k: Key, cx: &Cx) {
        let old = self.b;
        let mut pts = 0;
        for i in 0..4 {
            let mut line = [0u32; 4];
            for j in 0..4 {
                line[j] = match k {
                    Key::Left => self.b[i][j],
                    Key::Right => self.b[i][3 - j],
                    Key::Up => self.b[j][i],
                    _ => self.b[3 - j][i],
                };
            }
            let (out, p) = Self::slide_line(line);
            pts += p;
            for j in 0..4 {
                match k {
                    Key::Left => self.b[i][j] = out[j],
                    Key::Right => self.b[i][3 - j] = out[j],
                    Key::Up => self.b[j][i] = out[j],
                    _ => self.b[3 - j][i] = out[j],
                }
            }
        }
        if self.b != old {
            self.score += pts;
            self.add();
            self.won |= self.b.iter().flatten().any(|&v| v >= 2048);
            let can = (0..4).any(|r| (0..4).any(|c| self.b[r][c] == 0 || (c < 3 && self.b[r][c] == self.b[r][c + 1]) || (r < 3 && self.b[r][c] == self.b[r + 1][c])));
            if !can {
                self.over = true;
            }
            if self.score > self.best {
                self.best = self.score;
                best_set(cx, "fuse", self.best);
            }
        }
    }
}

impl Screen for Fuse {
    fn title(&self) -> String {
        "Fuse".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("New".into(), String::new(), "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.best = best_get(cx, "fuse");
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            if !self.over {
                self.mv(k, cx);
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Digit(d @ (2 | 4 | 6 | 8))) if !self.over => self.mv(match d { 2 => Key::Up, 4 => Key::Left, 6 => Key::Right, _ => Key::Down }, cx),
            Ev::Press(Key::SoftL) | Ev::Press(Key::Ok) if self.over || e == Ev::Press(Key::SoftL) => {
                let best = self.best;
                *self = Fuse::new();
                self.best = best;
            }
            Ev::Press(Key::SoftR) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        g.text(ui::CX0, 4, &format!("score {}", self.score), t.accent);
        g.text_right(ui::CX1, 4, &format!("best {}", self.best.max(self.score)), t.dim);
        let (ox, oy, s, gap) = (12, 20, 50, 4);
        g.rfill(ox - 4, oy - 4, 4 * (s + gap) + gap, 4 * (s + gap) + gap, t.panel);
        for r in 0..4 {
            for c in 0..4 {
                let (x, y) = (ox + c as i32 * (s + gap), oy + r as i32 * (s + gap));
                let v = self.b[r][c];
                if v == 0 {
                    g.rfill(x, y, s, s, t.faint);
                    continue;
                }
                let lvl = v.trailing_zeros().min(11);
                let fill = mix(t.accent, t.line, (40 + lvl * 20).min(255));
                g.rfill(x, y, s, s, fill);
                let txt = v.to_string();
                let col = if lvl >= 6 { t.on_accent } else { t.ink };
                if txt.len() <= 4 {
                    g.text_big(x + (s - 8 * txt.len() as i32) / 2, y + (s - 16) / 2, &txt, col);
                } else {
                    g.text(x + (s - 6 * txt.len() as i32) / 2, y + (s - 10) / 2, &txt, col);
                }
            }
        }
        g.text_center(W / 2, 252, "arrows (or 2 4 6 8) slide", t.dim);
        if self.over {
            g.rfill(30, 100, W - 60, 44, t.sel);
            g.rbox(30, 100, W - 60, 44, t.danger);
            g.text_center(W / 2, 110, "no moves left", t.ink);
            g.text_center(W / 2, 126, "OK: new game", t.dim);
        } else if self.won {
            g.text_center(W / 2, 266, "2048 reached, keep going", t.ok);
        }
    }
}
