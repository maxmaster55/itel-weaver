//! World clock: the time in a list of cities (fixed UTC offsets; daylight
//! saving is not tracked, which the screen says).

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H, ROW};

const CITIES: &[(&str, i32)] = &[
    ("UTC", 0),
    ("Reykjavik", 0),
    ("London", 0),
    ("Lagos", 60),
    ("Paris", 60),
    ("Cairo", 120),
    ("Johannesburg", 120),
    ("Nairobi", 180),
    ("Riyadh", 180),
    ("Moscow", 180),
    ("Dubai", 240),
    ("Karachi", 300),
    ("Delhi", 330),
    ("Dhaka", 360),
    ("Bangkok", 420),
    ("Beijing", 480),
    ("Tokyo", 540),
    ("Sydney", 600),
    ("Auckland", 720),
    ("Honolulu", -600),
    ("Anchorage", -540),
    ("Los Angeles", -480),
    ("Denver", -420),
    ("Chicago", -360),
    ("New York", -300),
    ("Sao Paulo", -180),
];

pub struct WorldClock {
    list: List,
}

impl WorldClock {
    pub fn new() -> Self {
        let mut list = List::new();
        list.n = CITIES.len() + 1;
        WorldClock { list }
    }
}

fn off_str(m: i32) -> String {
    let a = m.abs();
    format!("UTC{}{}{}", if m < 0 { '-' } else { '+' }, a / 60, if a % 60 != 0 { format!(":{:02}", a % 60) } else { String::new() })
}

impl Screen for WorldClock {
    fn title(&self) -> String {
        "World clock".into()
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftR) => Nav::Pop,
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, "cities");
        let now = unsafe { libc::time(std::ptr::null_mut()) } as i64;
        let local = cx.prefs.tz_min;
        self.list.draw(g, t, ui::GUTTER + 2, 16, W - 2 * ui::GUTTER - 4, BODY_H - 44 - 4, ROW + 16, |g, i, y, sel| {
            let (name, off) = if i == 0 { ("Here", local) } else { CITIES[i - 1] };
            let secs = now + off as i64 * 60;
            let day = secs.div_euclid(86400);
            let tod = secs.rem_euclid(86400);
            let (h, m) = (tod / 3600, tod / 60 % 60);
            let ddiff = day - (now + local as i64 * 60).div_euclid(86400);
            let night = !(6..20).contains(&h);
            g.text_fit(14, y + 3, name, 20, t.ink);
            g.text(14, y + 14, &off_str(off), t.dim);
            let tm = if cx.prefs.clock24 { format!("{h:02}:{m:02}") } else { format!("{:2}:{m:02}{}", (h + 11) % 12 + 1, if h < 12 { "a" } else { "p" }) };
            g.text_big(W - 16 - 8 * tm.len() as i32, y + 4, &tm, if sel { t.accent } else if night { t.dim } else { t.ink });
            if ddiff != 0 {
                g.text_right(W - 16, y + 20, if ddiff > 0 { "tomorrow" } else { "yesterday" }, t.warn);
            }
        });
        g.text_center(W / 2, BODY_H - 18, "fixed offsets, no daylight saving", t.dim);
    }
}
