//! Calculator. Digits type; * is the operator key (tap again quickly to go
//! + - x /); # is the decimal point (hold: change sign); OK is equals; the
//! left soft key clears, the right one deletes (back when empty).

use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, BODY_H};
use std::time::Instant;

const OPS: [char; 4] = ['+', '-', 'x', '/'];

pub struct Calc {
    acc: Option<f64>,
    op: Option<char>,
    entry: String,
    /// the entry is a result: a digit starts a new number
    fresh: bool,
    hist: Vec<String>,
    last_op: Option<Instant>,
    err: bool,
}

fn fmt(v: f64) -> String {
    if !v.is_finite() {
        return "error".into();
    }
    if v.abs() >= 1e12 || (v != 0.0 && v.abs() < 1e-9) {
        return format!("{v:.5e}");
    }
    let s = format!("{v:.9}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" { "0".into() } else { s.to_string() }
}

impl Calc {
    pub fn new() -> Self {
        Calc { acc: None, op: None, entry: String::new(), fresh: false, hist: Vec::new(), last_op: None, err: false }
    }
    fn val(&self) -> Option<f64> {
        if self.entry.is_empty() { None } else { self.entry.parse().ok() }
    }
    fn apply(&mut self) {
        let (Some(a), Some(op), Some(b)) = (self.acc, self.op, self.val()) else { return };
        let r = match op {
            '+' => a + b,
            '-' => a - b,
            'x' => a * b,
            _ => {
                if b == 0.0 {
                    self.err = true;
                    f64::NAN
                } else {
                    a / b
                }
            }
        };
        self.acc = Some(r);
        self.entry.clear();
    }
    fn push_hist(&mut self, s: String) {
        self.hist.push(s);
        if self.hist.len() > 6 {
            self.hist.remove(0);
        }
    }
    fn clear(&mut self) {
        *self = Calc { hist: std::mem::take(&mut self.hist), ..Calc::new() };
    }
}

impl Screen for Calc {
    fn title(&self) -> String {
        "Calculator".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Clear".into(), "=".into(), if self.entry.is_empty() && self.acc.is_none() { "Back".into() } else { "Del".into() })
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        if self.err && !matches!(e, Ev::Press(Key::SoftL | Key::SoftR)) {
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Digit(d)) => {
                if self.fresh {
                    self.entry.clear();
                    self.acc = None;
                    self.op = None;
                    self.fresh = false;
                }
                if self.entry.len() < 14 {
                    if self.entry == "0" {
                        self.entry.clear();
                    }
                    self.entry.push((b'0' + d) as char);
                }
            }
            Ev::Press(Key::Hash) => {
                if self.fresh {
                    self.clear();
                }
                if !self.entry.contains('.') {
                    if self.entry.is_empty() {
                        self.entry.push('0');
                    }
                    self.entry.push('.');
                }
            }
            Ev::Long(Key::Hash) => {
                if self.entry.is_empty() {
                    if let Some(a) = self.acc {
                        self.acc = Some(-a);
                    }
                } else if let Some(r) = self.entry.strip_prefix('-') {
                    self.entry = r.to_string();
                } else {
                    self.entry.insert(0, '-');
                }
            }
            Ev::Press(Key::Star) => {
                let again = self.last_op.is_some_and(|t| t.elapsed().as_millis() < 1200);
                if again && self.entry.is_empty() && self.op.is_some() {
                    let i = OPS.iter().position(|&o| Some(o) == self.op).unwrap_or(0);
                    self.op = Some(OPS[(i + 1) % 4]);
                } else {
                    if self.acc.is_none() {
                        self.acc = Some(self.val().unwrap_or(0.0));
                        self.entry.clear();
                    } else if self.val().is_some() {
                        self.apply();
                    }
                    self.op = Some('+');
                    self.fresh = false;
                }
                self.last_op = Some(Instant::now());
            }
            Ev::Press(Key::Ok) => {
                if self.val().is_some() && self.op.is_some() {
                    let a = self.acc.map_or(String::new(), fmt);
                    let b = self.entry.clone();
                    let op = self.op.unwrap_or('+');
                    self.apply();
                    let r = self.acc.map_or(String::new(), fmt);
                    self.push_hist(format!("{a} {op} {b} = {r}"));
                    self.entry = r;
                    self.acc = None;
                    self.op = None;
                    self.fresh = true;
                }
            }
            Ev::Press(Key::Up | Key::Down) => {}
            Ev::Press(Key::SoftL) => self.clear(),
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) => {
                if self.err {
                    self.clear();
                } else if !self.entry.is_empty() && !self.fresh {
                    self.entry.pop();
                } else if self.op.is_some() {
                    self.op = None;
                    self.entry = self.acc.map_or(String::new(), fmt);
                    self.acc = None;
                } else if self.fresh {
                    self.clear();
                } else {
                    return Nav::Pop;
                }
            }
            Ev::Long(Key::SoftR) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, 150, "calculator");
        // history, oldest first, the last few that fit
        let n = self.hist.len().min(6);
        for (i, h) in self.hist[self.hist.len() - n..].iter().enumerate() {
            g.text_right(ui::CX1, 14 + i as i32 * 11, h, if i + 1 == n { t.dim } else { t.faint });
        }
        // expression line and the number
        let expr = match (self.acc, self.op) {
            (Some(a), Some(o)) => format!("{} {o}", fmt(a)),
            _ => String::new(),
        };
        g.text_right(ui::CX1, 92, &expr, t.accent);
        let shown = if self.err {
            "error".to_string()
        } else if self.entry.is_empty() {
            self.acc.map_or("0".into(), fmt)
        } else {
            self.entry.clone()
        };
        let s: String = shown.chars().rev().take(13).collect::<Vec<_>>().into_iter().rev().collect();
        let w = 8 * s.len() as i32;
        g.text_big(W - 12 - w, 112, &s, if self.err { t.danger } else { t.ink });
        // key help
        ui::panel(g, t, 2, 162, W - 4, 90, "keys");
        g.text(ui::CX0, 174, "0-9   digits", t.dim);
        g.text(ui::CX0, 186, "*     + - x /  (tap again)", t.dim);
        g.text(ui::CX0, 198, "#     decimal point", t.dim);
        g.text(ui::CX0, 210, "hold # change sign", t.dim);
        g.text(ui::CX0, 222, "OK    equals", t.dim);
        g.text(ui::CX0, 234, "Del   hold: leave", t.dim);
        let _ = BODY_H;
    }
}
