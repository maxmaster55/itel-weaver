//! Clock: stopwatch, timer and alarm (tabs, Left/Right). A card app: the
//! timer, the alarm and the stopwatch run in the core with any screen open
//! (`Cx::clock`, alarm.rs, which also rings); this app's `Cx::clock` is the
//! core's, mirrored, and what it changes goes back (apphost, ipc `Clock`).

use crate::app::{Cx, Nav, Screen};
use crate::gfx::{mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::motion::{tok, Anim};
use crate::ui;
use std::time::Instant;

fn save_alarm(cx: &mut Cx) {
    let c = &cx.clock;
    let _ = crate::cardq::put(cx.path("alarm.txt"), format!("{} {} {}\n", c.alarm_on as u8, c.alarm.0, c.alarm.1), crate::cardq::When::Now);
}

pub struct Clock {
    tab: usize,
    /// the tab control's thumb, as a tab index
    tab_x: Anim,
    edit: Option<(u8, u8, usize)>, // alarm being set: h, m, which field
}

const TABS: [&str; 3] = ["Stopwatch", "Timer", "Alarm"];

impl Clock {
    pub fn new() -> Self {
        Clock { tab: 0, tab_x: Anim::frac(0.0, tok::SNAP), edit: None }
    }
    fn sw(cx: &Cx) -> u64 {
        cx.clock.sw_acc + cx.clock.sw_start.map_or(0, |s| s.elapsed().as_millis() as u64)
    }
}

impl Screen for Clock {
    fn title(&self) -> String {
        "Clock".into()
    }
    fn keys(&self, cx: &Cx) -> (String, String, String) {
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
        self.tab_x.set_target(self.tab as f64);
        self.tab_x.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let c = &cx.clock;
        // the tabs: a segmented control whose thumb glides
        ui::segmented(g, t, ui::GUTTER, 2, W - 2 * ui::GUTTER, 20, &TABS, self.tab_x.value(), self.tab);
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
