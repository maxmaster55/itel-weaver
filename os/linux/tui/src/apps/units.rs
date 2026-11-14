//! Unit converter: pick a kind, the unit to convert from and to with
//! left/right (up/down moves between the rows), type the number.

use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::ui;

struct Kind {
    name: &'static str,
    /// name, factor to the base unit
    units: &'static [(&'static str, f64)],
}

const KINDS: &[Kind] = &[
    Kind { name: "Length", units: &[("mm", 0.001), ("cm", 0.01), ("m", 1.0), ("km", 1000.0), ("in", 0.0254), ("ft", 0.3048), ("yd", 0.9144), ("mile", 1609.344)] },
    Kind { name: "Weight", units: &[("g", 0.001), ("kg", 1.0), ("tonne", 1000.0), ("oz", 0.028_349_5), ("lb", 0.453_592_37)] },
    Kind { name: "Temperature", units: &[("C", 1.0), ("F", 1.0), ("K", 1.0)] },
    Kind { name: "Volume", units: &[("ml", 0.001), ("litre", 1.0), ("cup", 0.236_588), ("fl oz", 0.029_573_5), ("gallon", 3.785_41)] },
    Kind { name: "Speed", units: &[("m/s", 1.0), ("km/h", 0.277_778), ("mph", 0.447_04), ("knot", 0.514_444)] },
    Kind { name: "Area", units: &[("cm2", 1e-4), ("m2", 1.0), ("ha", 1e4), ("km2", 1e6), ("ft2", 0.092_903), ("acre", 4046.86)] },
    Kind { name: "Time", units: &[("sec", 1.0), ("min", 60.0), ("hour", 3600.0), ("day", 86400.0), ("week", 604800.0)] },
    Kind { name: "Data", units: &[("B", 1.0), ("KB", 1024.0), ("MB", 1_048_576.0), ("GB", 1_073_741_824.0)] },
];

fn convert(kind: usize, from: usize, to: usize, v: f64) -> f64 {
    let k = &KINDS[kind];
    if k.name == "Temperature" {
        let c = match from {
            0 => v,
            1 => (v - 32.0) * 5.0 / 9.0,
            _ => v - 273.15,
        };
        return match to {
            0 => c,
            1 => c * 9.0 / 5.0 + 32.0,
            _ => c + 273.15,
        };
    }
    v * k.units[from].1 / k.units[to].1
}

fn fmt(v: f64) -> String {
    if !v.is_finite() {
        return "-".into();
    }
    if v != 0.0 && (v.abs() >= 1e10 || v.abs() < 1e-6) {
        return format!("{v:.4e}");
    }
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" { "0".into() } else { s.to_string() }
}

pub struct Units {
    row: usize,
    kind: usize,
    from: usize,
    to: usize,
    entry: String,
}

impl Units {
    pub fn new() -> Self {
        Units { row: 3, kind: 0, from: 2, to: 3, entry: "1".into() }
    }
}

impl Screen for Units {
    fn title(&self) -> String {
        "Converter".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Swap".into(), String::new(), if self.entry.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        let n = KINDS[self.kind].units.len();
        match e {
            Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => self.row = (self.row + 3) % 4,
            Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => self.row = (self.row + 1) % 4,
            Ev::Press(k @ (Key::Left | Key::Right)) | Ev::Repeat(k @ (Key::Left | Key::Right)) => {
                let d = if k == Key::Right { 1 } else { n - 1 };
                match self.row {
                    0 => {
                        let m = KINDS.len();
                        self.kind = (self.kind + if k == Key::Right { 1 } else { m - 1 }) % m;
                        self.from = 0;
                        self.to = 1.min(KINDS[self.kind].units.len() - 1);
                    }
                    1 => self.from = (self.from + d) % n,
                    2 => self.to = (self.to + d) % n,
                    _ => {}
                }
            }
            Ev::Press(Key::Digit(d)) if self.entry.len() < 12 => {
                if self.entry == "0" {
                    self.entry.clear();
                }
                self.entry.push((b'0' + d) as char);
            }
            Ev::Press(Key::Hash) if !self.entry.contains('.') && self.entry.len() < 11 => {
                if self.entry.is_empty() {
                    self.entry.push('0');
                }
                self.entry.push('.');
            }
            Ev::Press(Key::Star) => {
                if let Some(r) = self.entry.strip_prefix('-') {
                    self.entry = r.to_string();
                } else {
                    self.entry.insert(0, '-');
                }
            }
            Ev::Press(Key::SoftL) => std::mem::swap(&mut self.from, &mut self.to),
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) => {
                if self.entry.pop().is_none() {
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
        ui::panel(g, t, 2, 6, W - 4, 150, "unit converter");
        let k = &KINDS[self.kind];
        let rows = [("kind", k.name.to_string()), ("from", k.units[self.from].0.to_string()), ("to", k.units[self.to].0.to_string()), ("value", format!("{}{}", self.entry, if super::blink() { "_" } else { " " }))];
        for (i, (l, v)) in rows.iter().enumerate() {
            let y = 20 + i as i32 * 28;
            if i == self.row {
                g.rfill(8, y - 3, W - 16, 24, t.sel);
                g.fill(8, y - 3, 2, 24, t.accent);
            }
            g.text(16, y + 5, l, t.dim);
            if i < 3 && i == self.row {
                g.text(66, y + 5, "<", t.accent);
                g.text(W - 20, y + 5, ">", t.accent);
            }
            g.text(80, y + 5, v, if i == 3 { t.accent } else { t.ink });
        }
        // result
        let v: f64 = self.entry.parse().unwrap_or(0.0);
        let r = convert(self.kind, self.from, self.to, v);
        ui::panel(g, t, 2, 166, W - 4, 56, "result");
        let s = fmt(r);
        let s: String = s.chars().take(26).collect();
        g.text_big(((W - 8 * s.len() as i32) / 2).max(6), 180, &s, t.ink);
        g.text_center(W / 2, 202, k.units[self.to].0, t.dim);
        g.text_center(W / 2, 236, "up/dn row  </> change  0-9 # * value", t.faint);
    }
}
