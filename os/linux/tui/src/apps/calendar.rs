//! Calendar: a month view (arrows move by day and week, * and # by month,
//! 0 = today) and simple events kept in <data>/events.txt, one
//! "YYYY-MM-DD text" per line.

use super::kit::{self, days_in_month, now_local, weekday, MONTHS};
use super::{arrow, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::t9::Mode;
use crate::ui::{self, List, BODY_H, ROW};

type Ymd = (i32, u32, u32);

fn key_of(d: Ymd) -> String {
    format!("{:04}-{:02}-{:02}", d.0, d.1, d.2)
}

fn load(cx: &Cx) -> Vec<(String, String)> {
    std::fs::read_to_string(cx.path("events.txt"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once(' ').map(|(a, b)| (a.to_string(), b.to_string())))
        .collect()
}

fn save(cx: &Cx, ev: &[(String, String)]) {
    let s: String = ev.iter().map(|(d, t)| format!("{d} {t}\n")).collect();
    let _ = crate::cardq::put(cx.path("events.txt"), s, crate::cardq::When::Now);
}

fn shift(d: Ymd, days: i64) -> Ymd {
    // through the day count: convert back with a civil-from-days
    let z = kit::days_from_civil(d.0, d.1, d.2) + days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((y + (m <= 2) as i64) as i32, m, day)
}

fn shift_month(d: Ymd, by: i32) -> Ymd {
    let t = d.0 * 12 + d.1 as i32 - 1 + by;
    let (y, m) = (t.div_euclid(12), (t.rem_euclid(12) + 1) as u32);
    (y, m, d.2.min(days_in_month(y, m)))
}

pub struct Calendar {
    sel: Ymd,
    events: Vec<(String, String)>,
}

impl Calendar {
    pub fn new() -> Self {
        let n = now_local();
        Calendar { sel: (n.0, n.1, n.2), events: Vec::new() }
    }
}

impl Screen for Calendar {
    fn title(&self) -> String {
        "Calendar".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Today".into(), "Day".into(), "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.events = load(cx);
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.sel = match k {
                Key::Left => shift(self.sel, -1),
                Key::Right => shift(self.sel, 1),
                Key::Up => shift(self.sel, -7),
                _ => shift(self.sel, 7),
            };
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Star) => self.sel = shift_month(self.sel, -1),
            Ev::Press(Key::Hash) => self.sel = shift_month(self.sel, 1),
            Ev::Press(Key::Digit(0) | Key::SoftL) => {
                let n = now_local();
                self.sel = (n.0, n.1, n.2);
            }
            Ev::Press(Key::Ok) => return Nav::Push(Box::new(Day::new(self.sel))),
            Ev::Press(Key::SoftR) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let (y, m, _) = self.sel;
        ui::panel(g, t, 2, 6, W - 4, 236, &format!("{} {y}", MONTHS[m as usize - 1].to_lowercase()));
        let cw = 31;
        let x0 = (W - 7 * cw) / 2;
        for (i, n) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].iter().enumerate() {
            g.text_center(x0 + i as i32 * cw + cw / 2, 18, n, if i >= 5 { t.warn } else { t.dim });
        }
        let first = (weekday(y, m, 1) + 6) % 7; // Monday first
        let today = now_local();
        let key_m = format!("{y:04}-{m:02}-");
        for d in 1..=days_in_month(y, m) {
            let cell = first + d - 1;
            let (cx0, cy) = (x0 + (cell % 7) as i32 * cw, 30 + (cell / 7) as i32 * 30);
            let is_today = (y, m, d) == (today.0, today.1, today.2);
            let is_sel = d == self.sel.2;
            if is_today {
                g.rfill(cx0 + 2, cy, cw - 4, 26, t.accent);
            }
            if is_sel {
                g.rbox(cx0 + 1, cy - 1, cw - 2, 28, if is_today { t.ink } else { t.accent });
                g.rbox(cx0 + 2, cy, cw - 4, 26, if is_today { t.ink } else { t.accent });
            }
            let col = if is_today { t.on_accent } else if cell % 7 >= 5 { t.warn } else { t.ink };
            g.text_center(cx0 + cw / 2, cy + 5, &d.to_string(), col);
            if self.events.iter().any(|(k, _)| *k == format!("{key_m}{d:02}")) {
                g.fill(cx0 + cw / 2 - 2, cy + 18, 4, 3, if is_today { t.on_accent } else { t.accent });
            }
        }
        // the selected day's events below the month
        let k = key_of(self.sel);
        let evs: Vec<&(String, String)> = self.events.iter().filter(|(d, _)| *d == k).collect();
        let wd = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][weekday(y, m, self.sel.2) as usize];
        g.text(ui::CX0, 250, &format!("{wd} {}", k), t.accent);
        match evs.first() {
            Some(e) => {
                g.text_fit(ui::CX0, 262, &e.1, 38, t.ink);
                if evs.len() > 1 {
                    g.text(ui::CX0, 273, &format!("+{} more", evs.len() - 1), t.dim);
                }
            }
            None => {
                g.text(ui::CX0, 262, "no events (OK to add)", t.dim);
            }
        }
        let _ = BODY_H;
    }
}

// ---------------------------------------------------------------- one day

struct Day {
    date: Ymd,
    list: List,
    items: Vec<String>,
    edit: Option<Field>,
    confirm: bool,
}

impl Day {
    fn new(date: Ymd) -> Self {
        Day { date, list: List::new(), items: Vec::new(), edit: None, confirm: false }
    }
    fn reload(&mut self, cx: &Cx) {
        let k = key_of(self.date);
        self.items = load(cx).into_iter().filter(|(d, _)| *d == k).map(|(_, t)| t).collect();
        self.list.n = self.items.len();
        self.list.set(self.list.sel);
    }
    fn write(&self, cx: &Cx) {
        let k = key_of(self.date);
        let mut all: Vec<(String, String)> = load(cx).into_iter().filter(|(d, _)| *d != k).collect();
        all.extend(self.items.iter().map(|t| (k.clone(), t.clone())));
        all.sort_by(|a, b| a.0.cmp(&b.0));
        save(cx, &all);
    }
}

impl Screen for Day {
    fn title(&self) -> String {
        format!("{:02}/{:02}", self.date.2, self.date.1)
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if let Some(f) = &self.edit {
            return ("Save".into(), f.tap.label().into(), if f.s.is_empty() { "Cancel".into() } else { "Del".into() });
        }
        ("Add".into(), if self.confirm { "Sure?".into() } else if self.items.is_empty() { String::new() } else { "Delete".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.reload(cx);
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(f) = &mut self.edit {
            match e {
                Ev::Press(Key::SoftL | Key::Ok) => {
                    let s = f.s.trim().to_string();
                    if !s.is_empty() {
                        self.items.push(s);
                        self.write(cx);
                        self.reload(cx);
                        self.list.set(self.items.len());
                    }
                    self.edit = None;
                }
                Ev::Press(Key::SoftR) if f.s.is_empty() => self.edit = None,
                _ => {
                    f.key(e);
                }
            }
            return Nav::Stay;
        }
        if let Some(k) = arrow(e) {
            self.confirm = false;
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftL) => self.edit = Some(Field::new(Mode::Upper, 60)),
            Ev::Press(Key::Ok) if !self.items.is_empty() => {
                if self.confirm {
                    self.items.remove(self.list.sel);
                    self.write(cx);
                    self.reload(cx);
                    self.confirm = false;
                } else {
                    self.confirm = true;
                }
            }
            Ev::Press(Key::SoftR) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let d = self.date;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &key_of(d));
        if let Some(f) = &self.edit {
            g.text(ui::CX0, 22, "New event:", t.dim);
            let lines = kit::wrap(&f.s, 36);
            for (i, l) in lines.iter().rev().take(2).rev().enumerate() {
                g.text(ui::CX0, 52 + i as i32 * 12, l, t.ink);
            }
            f.draw(g, t, 10, 90, 36, super::blink());
            g.text(ui::CX0, 120, &format!("{}/60", f.s.chars().count()), t.dim);
            return;
        }
        if self.items.is_empty() {
            g.text(ui::CX0, 22, "no events", t.dim);
            return;
        }
        let items = &self.items;
        self.list.draw(g, t, ui::GUTTER + 2, 16, W - 2 * ui::GUTTER - 4, BODY_H - 20 - 4, ROW + 12, |g, i, y, _| {
            g.text_fit(14, y + 3, &items[i], 36, t.ink);
            let l = items[i].chars().count();
            if l > 36 {
                g.text_fit(14, y + 14, &items[i].chars().skip(36).collect::<String>(), 36, t.dim);
            }
        });
    }
}
