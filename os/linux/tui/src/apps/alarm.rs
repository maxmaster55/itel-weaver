//! The alarm and the timer in the core: they ring with any screen open and
//! with no card (state in `Cx::clock`, the alarm kept in <data>/alarm.txt).
//! When one goes off the ringing screen comes up and the phone buzzes. The
//! Clock app (clock.rs, a card app) sets them; its changes come back as ipc
//! `Clock` and the core's state goes to it in `Status`.

use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{mix, Canvas, W};
use crate::input::Ev;
use std::time::Instant;

pub fn load_alarm(cx: &mut Cx) {
    if let Ok(s) = std::fs::read_to_string(cx.path("alarm.txt")) {
        let n: Vec<u8> = s.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).collect();
        if n.len() >= 3 && n[1] < 24 && n[2] < 60 {
            cx.clock.alarm_on = n[0] == 1;
            cx.clock.alarm = (n[1], n[2]);
        }
    }
}

thread_local! {
    static LAST_MIN: std::cell::Cell<(u8, u8)> = const { std::cell::Cell::new((99, 99)) };
}

/// Four times a second from the main loop: the ringing screen when the
/// timer ends or the alarm time comes.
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
            return Some(Box::new(Ringing));
        }
    }
    None
}

/// The timer or the alarm going off: any key stops it.
pub struct Ringing;

impl Screen for Ringing {
    fn title(&self) -> String {
        "Clock".into()
    }
    fn kind(&self) -> Kind {
        Kind::Clock
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Stop".into(), String::new())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Ev::Press(_) = e {
            cx.clock.ringing = 0;
            cx.vibrate(false);
            return Nav::Pop;
        }
        Nav::Stay
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        // stopped elsewhere (120 s passed)
        if cx.clock.ringing == 0 {
            return Nav::Pop;
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let c = &cx.clock;
        let on = c.ring_since.map_or(0, |t| t.elapsed().as_millis()) % 1000 < 500;
        let txt = if c.ringing == 1 { "00:00".to_string() } else { format!("{:02}:{:02}", c.alarm.0, c.alarm.1) };
        let col = if on { t.danger } else { t.warn };
        g.block_digits(24, 80, &txt, 9, col, mix(col, t.ground, 140), t.panel, true);
        g.text_center(W / 2, 150, if c.ringing == 1 { "time is up" } else { "alarm" }, t.ink);
        g.text_center(W / 2, 170, "any key stops it", t.dim);
    }
}
