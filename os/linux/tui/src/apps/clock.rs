//! Clock: stopwatch, timer and alarm (tabs, Left/Right). The timer and the
//! alarm run with any screen open (state in Cx); when one goes off the
//! ringing screen comes up and the phone buzzes.

use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, spring_ui};
use std::time::Instant;
use weaver_motion::Spring;

pub fn load_alarm(cx: &mut Cx) {
    if let Ok(s) = std::fs::read_to_string(cx.path("alarm.txt")) {
        let n: Vec<u8> = s.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).collect();
        if n.len() >= 3 && n[1] < 24 && n[2] < 60 {
            cx.clock.alarm_on = n[0] == 1;
            cx.clock.alarm = (n[1], n[2]);
        }
    }
}
fn save_alarm(cx: &mut Cx) {
    let c = &cx.clock;
    let _ = std::fs::write(cx.path("alarm.txt"), format!("{} {} {}\n", c.alarm_on as u8, c.alarm.0, c.alarm.1));
}

thread_local! {
    static LAST_MIN: std::cell::Cell<(u8, u8)> = const { std::cell::Cell::new((99, 99)) };
}

/// Four times a second from the main loop.
pub fn tick(cx: &mut Cx) -> Option<Box<dyn Screen>> {
    let c = &mut cx.clock;
    if let Some(end) = c.timer_end {
        if Instant::now() >= end {
            c.timer_end = None;
            c.timer_left = 0;
            c.ringing = 1;
            c.ring_since = Some(Instant::now());
        }
    }
    let (h, m, _) = crate::local_hm();
    let fresh = LAST_MIN.with(|l| {
        let n = l.get() != (h, m);
        l.set((h, m));
        n
    });
    if fresh && c.alarm_on && c.alarm == (h, m) && c.ringing == 0 {
        c.ringing = 2;
        c.ring_since = Some(Instant::now());
    }
    if c.ringing != 0 {
        let on = c.ring_since.map_or(0, |t| t.elapsed().as_millis()) % 1000 < 500;
        let stop = c.ring_since.is_some_and(|t| t.elapsed().as_secs() > 120);
        if stop {
            c.ringing = 0;
        }
        let ring = c.ringing != 0;
        let buzz = cx.prefs.vib_alarm || !cx.prefs.silent;
        cx.vibrate(ring && on && buzz);
        if ring {
            return Some(Box::new(Clock::ringing()));
        }
    }
    None
}

pub struct Clock {
    tab: usize,
    ring_view: bool,
    tab_x: Spring,
    edit: Option<(u8, u8, usize)>, // alarm being set: h, m, which field
}

const TABS: [&str; 3] = ["stopwatch", "timer", "alarm"];

impl Clock {
    pub fn new() -> Self {
        Clock { tab: 0, ring_view: false, tab_x: Spring::resting(0.0, spring_ui()), edit: None }
    }
    pub fn ringing() -> Self {
        Clock { tab: 1, ring_view: true, tab_x: Spring::resting(0.0, spring_ui()), edit: None }
    }
    fn sw(cx: &Cx) -> u64 {
        cx.clock.sw_acc + cx.clock.sw_start.map_or(0, |s| s.elapsed().as_millis() as u64)
    }
}

impl Screen for Clock {
    fn title(&self) -> String {
        "Clock".into()
    }
    fn kind(&self) -> Kind {
        if self.ring_view {
            Kind::Clock
        } else {
            Kind::Normal
        }
    }
    fn keys(&self, cx: &Cx) -> (String, String, String) {
        if cx.clock.ringing != 0 {
            return (String::new(), "Stop".into(), String::new());
        }
        if self.edit.is_some() {
            return ("Cancel".into(), "Set".into(), String::new());
        }
        match self.tab {
            0 => ("Reset".into(), if cx.clock.sw_start.is_some() { "Stop".into() } else { "Start".into() }, "Back".into()),
            1 => ("Reset".into(), if cx.clock.timer_end.is_some() { "Pause".into() } else { "Start".into() }, "Back".into()),
            _ => ("Set".into(), if cx.clock.alarm_on { "Turn off".into() } else { "Turn on".into() }, "Back".into()),
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if cx.clock.ringing != 0 {
            if let Ev::Press(_) = e {
                cx.clock.ringing = 0;
                cx.vibrate(false);
                if self.ring_view {
                    return Nav::Pop;
                }
            }
            return Nav::Stay;
        }
        if let Some((h, m, f)) = &mut self.edit {
            match e {
                Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => {
                    if *f == 0 {
                        *h = (*h + 1) % 24
                    } else {
                        *m = (*m + 1) % 60
                    }
                }
                Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => {
                    if *f == 0 {
                        *h = (*h + 23) % 24
                    } else {
                        *m = (*m + 59) % 60
                    }
                }
                Ev::Press(Key::Left | Key::Right) => *f ^= 1,
                Ev::Press(Key::Digit(d)) => {
                    // typing: two digits per field
                    if *f == 0 {
                        *h = ((*h % 10) * 10 + d) % 24;
                    } else {
                        *m = ((*m % 10) * 10 + d) % 60;
                    }
                }
                Ev::Press(Key::Ok) => {
                    cx.clock.alarm = (*h, *m);
                    cx.clock.alarm_on = true;
                    self.edit = None;
                    save_alarm(cx);
                    cx.say(format!("Alarm {:02}:{:02}", cx.clock.alarm.0, cx.clock.alarm.1));
                }
                Ev::Press(Key::SoftL | Key::SoftR) => self.edit = None,
                _ => {}
            }
            return Nav::Stay;
        }
        let c = &mut cx.clock;
        match e {
            Ev::Press(Key::Left) => self.tab = (self.tab + 2) % 3,
            Ev::Press(Key::Right) => self.tab = (self.tab + 1) % 3,
            Ev::Press(Key::SoftR) => return Nav::Pop,
            Ev::Press(Key::Ok) => match self.tab {
                0 => match c.sw_start.take() {
                    Some(s) => c.sw_acc += s.elapsed().as_millis() as u64,
                    None => c.sw_start = Some(Instant::now()),
                },
                1 => match c.timer_end.take() {
                    Some(end) => c.timer_left = end.saturating_duration_since(Instant::now()).as_secs(),
                    None => {
                        let s = if c.timer_left > 0 { c.timer_left } else { c.timer_set };
                        c.timer_end = Some(Instant::now() + std::time::Duration::from_secs(s));
                    }
                },
                _ => {
                    c.alarm_on = !c.alarm_on;
                    save_alarm(cx);
                }
            },
            Ev::Press(Key::SoftL) => match self.tab {
                0 => {
                    c.sw_start = None;
                    c.sw_acc = 0;
                }
                1 => {
                    c.timer_end = None;
                    c.timer_left = 0;
                }
                _ => self.edit = Some((c.alarm.0, c.alarm.1, 0)),
            },
            Ev::Press(Key::Up) | Ev::Repeat(Key::Up) if self.tab == 1 && c.timer_end.is_none() => {
                c.timer_set = (c.timer_set + 60).min(99 * 60);
                c.timer_left = 0;
            }
            Ev::Press(Key::Down) | Ev::Repeat(Key::Down) if self.tab == 1 && c.timer_end.is_none() => {
                c.timer_set = c.timer_set.saturating_sub(60).max(60);
                c.timer_left = 0;
            }
            _ => {}
        }
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.tab_x.set_target(self.tab as f64 * 76.0);
        self.tab_x.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let c = &cx.clock;
        if c.ringing != 0 {
            let on = c.ring_since.map_or(0, |t| t.elapsed().as_millis()) % 1000 < 500;
            let txt = if c.ringing == 1 { "00:00".to_string() } else { format!("{:02}:{:02}", c.alarm.0, c.alarm.1) };
            let col = if on { t.danger } else { t.warn };
            g.block_digits(24, 80, &txt, 9, col, mix(col, t.ground, 140), t.panel, true);
            g.text_center(W / 2, 150, if c.ringing == 1 { "time is up" } else { "alarm" }, t.ink);
            g.text_center(W / 2, 170, "any key stops it", t.dim);
            return;
        }
        // tabs with a sliding underline
        for (i, n) in TABS.iter().enumerate() {
            g.text_center(40 + i as i32 * 76, 6, n, if i == self.tab { t.ink } else { t.dim });
        }
        let ux = self.tab_x.value().round() as i32;
        g.fill(10 + ux, 18, 60, 2, t.accent);
        g.hline(0, 21, W, t.line);
        let (txt, col, sub): (String, _, String) = match self.tab {
            0 => {
                let ms = Clock::sw(cx);
                (format!("{:02}:{:02}", ms / 60000 % 100, ms / 1000 % 60), if c.sw_start.is_some() { t.ok } else { t.accent }, format!(".{:01}", ms / 100 % 10))
            }
            1 => {
                let left = match c.timer_end {
                    Some(e) => e.saturating_duration_since(Instant::now()).as_secs(),
                    None if c.timer_left > 0 => c.timer_left,
                    None => c.timer_set,
                };
                (format!("{:02}:{:02}", left / 60, left % 60), if c.timer_end.is_some() { t.ok } else { t.accent }, if c.timer_end.is_none() { "up/down: minutes".into() } else { String::new() })
            }
            _ => {
                let (h, m) = self.edit.map_or(c.alarm, |e| (e.0, e.1));
                (format!("{h:02}:{m:02}"), if c.alarm_on || self.edit.is_some() { t.accent } else { t.faint }, String::new())
            }
        };
        let cell = 8;
        let tw = 4 * (3 * cell + 3) + cell + 2;
        let x0 = (W - tw) / 2;
        g.block_digits(x0, 50, &txt, cell, col, mix(col, t.ground, 150), t.panel, true);
        if let Some((_, _, f)) = self.edit {
            let fx = if f == 0 { x0 } else { x0 + 2 * (3 * cell + 3) + cell + 2 };
            g.fill(fx, 50 + 5 * cell + 4, 2 * (3 * cell + 3) - 3, 2, t.ink);
            g.text_center(W / 2, 120, "up/down or digits, left/right field", t.dim);
        }
        if self.tab == 0 {
            g.text_right(W - 14, 82, &sub, t.dim);
        } else if !sub.is_empty() {
            g.text_center(W / 2, 110, &sub, t.dim);
        }
        if self.tab == 2 && self.edit.is_none() {
            ui::state(g, t, 70, 110, Some(c.alarm_on), if c.alarm_on { "alarm on" } else { "alarm off" });
        }
        if self.tab == 1 {
            let total = c.timer_set.max(1) as f64;
            let left = match c.timer_end {
                Some(e) => e.saturating_duration_since(Instant::now()).as_secs_f64(),
                None if c.timer_left > 0 => c.timer_left as f64,
                None => total,
            };
            ui::gauge(g, t, 24, 130, 192, 6, left / total, t.accent);
        }
    }
}
