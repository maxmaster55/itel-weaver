//! Device check: walks through the phone API once (lights, vibration, a
//! tone with its analysis, network, contacts, call log, SMS inbox, HTTP,
//! FM) and lists what each call answered. The list is also written to
//! <data>/wapps/devcheck/report.txt. Nothing is dialled or sent.
#![no_std]

use core::fmt::Write;
use weaver_phone as ph;
use weaver_sdk::{app, fs, ink, px, set_softkeys, Buf};

struct Log {
    b: [u8; 2048],
    n: usize,
}
impl Log {
    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
}
impl Write for Log {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let k = s.len().min(self.b.len() - self.n);
        self.b[self.n..self.n + k].copy_from_slice(&s.as_bytes()[..k]);
        self.n += k;
        Ok(())
    }
}
static mut LOG: Log = Log { b: [0; 2048], n: 0 };
static mut STEP: i32 = 0;
static mut NEXT_AT: i32 = 0;
static mut DONE: bool = false;

#[allow(static_mut_refs)]
fn log() -> &'static mut Log {
    unsafe { &mut LOG }
}

macro_rules! say {
    ($($a:tt)*) => {{
        let _ = write!(log(), $($a)*);
        let _ = log().write_str("\n");
    }};
}

fn step(n: i32, t: i32) -> i32 {
    // each step returns the ms to wait before the next one (-1: try again)
    match n {
        0 => {
            say!("torch on {}", ph::torch::set(true));
            say!("keypad 1000 {}", ph::lights::keypad(1000));
            say!("screen 300 {}", ph::lights::screen(300));
            600
        }
        1 => {
            say!("torch off {}", ph::torch::set(false));
            ph::lights::restore_keypad();
            ph::lights::restore_screen();
            say!("vibrate {}", ph::vibrate::pattern(&[150, 100, 150]));
            700
        }
        2 => {
            // analysis starts with the first call: poll once before the tone
            let _ = ph::audio::analyze(ph::audio::OUTPUT);
            say!("tone 440Hz {}", ph::audio::tone(440, 900, 60));
            400
        }
        3 => {
            match ph::audio::analyze(ph::audio::OUTPUT) {
                Ok(s) => {
                    let best = (0..ph::audio::BANDS).max_by_key(|&b| s.bands[b]).unwrap_or(0);
                    say!("analyze lvl {} band {} mid {} cost {}us", s.level, best, s.mid, ph::audio::analysis_cost_us());
                }
                Err(e) => say!("analyze err {e}"),
            }
            600
        }
        4 => {
            let mut b = [0u8; 40];
            let op = ph::net::operator(&mut b);
            let mut r = [0u8; 16];
            say!("net sig {} reg {} data {} op '{}' {}", ph::net::signal(), ph::net::registered(), ph::net::data_on(), op, ph::net::radio(&mut r));
            say!("battery {}% chg {}  time {:02}:{:02}", ph::battery::percent(), ph::battery::charging(), ph::time::hour(), ph::time::minute());
            say!("songs on card {}", ph::audio::song_count());
            let mut caps = Buf::<64>::new();
            for c in 20..=35 {
                let _ = write!(caps, "{}", ph::has(c) as u8);
            }
            say!("caps20-35 {}", caps.as_str());
            100
        }
        5 => {
            let n = ph::contacts::count();
            if n == ph::ASKING {
                return -1;
            }
            let mut b = [0u8; 40];
            say!("contacts {} first '{}'", n, if n > 0 { ph::contacts::name(0, &mut b) } else { "" });
            100
        }
        6 => {
            let n = ph::calllog::count();
            if n == ph::ASKING {
                return -1;
            }
            say!("call log {} last {}", n, if n > 0 { ph::calllog::kind(0) } else { '-' });
            say!("call state {}", ph::call::state());
            let (mut r, mut nb) = ([0u8; 48], [0u8; 40]);
            let mut num = [0u8; 24];
            let last = if n > 0 { ph::calllog::number(0, &mut num) } else { "" };
            say!("incall n {} vol {} spk {} mute {}", ph::incall::count(), ph::incall::volume(), ph::incall::is_speaker() as u8, ph::incall::is_muted() as u8);
            say!("reply0 '{}' last '{}'", ph::incall::quick_reply(0, &mut r).get(..16).unwrap_or(""), ph::incall::contact_name(last, &mut nb));
            100
        }
        7 => {
            let r = ph::sms::refresh();
            if r == ph::ASKING {
                return -1;
            }
            say!("sms refresh {}", r);
            2500
        }
        8 => {
            let r = ph::http::get("https://example.com/");
            if r == ph::ASKING {
                return -1;
            }
            say!("sms inbox {}", ph::sms::count());
            say!("http get {}", r);
            200
        }
        9 => match ph::http::poll() {
            ph::http::PENDING if t < 40_000 => -1,
            ph::http::READY => {
                let mut b = [0u8; 64];
                let st = ph::http::status();
                let len = ph::http::len();
                let s = ph::http::text(&mut b);
                say!("http {} {} bytes '{}'", st, len, s.get(..15).unwrap_or(""));
                100
            }
            _ => {
                let mut b = [0u8; 60];
                say!("http failed: {}", ph::http::error(&mut b));
                100
            }
        },
        10 => {
            say!("fm has {}", ph::has(ph::cap::FM));
            say!("undeclared alarm -> {}", ph::alarm::timer(0));
            say!("done");
            unsafe { DONE = true };
            fs::write("report.txt", log().as_str().as_bytes());
            0
        }
        _ => 0,
    }
}

fn render(t: i32) {
    unsafe {
        if !DONE && t >= NEXT_AT {
            let w = step(STEP, t);
            if w >= 0 {
                STEP += 1;
                NEXT_AT = t + w;
            } else {
                NEXT_AT = t + 200;
            }
        }
    }
    set_softkeys("", "", "Back");
    px::clear(ink::CANVAS);
    let mut y = 8;
    for l in log().as_str().split('\n') {
        px::text(8, y, l, px::T_11, ink::INK);
        y += 22;
    }
}

fn on_key(_k: i32) -> bool {
    false
}

app! {
    manifest: r#"{"id":"devcheck","name":"Device check","short":"DEV","group":"tools","capabilities":["screen"],"perms":["torch","lights","vibrate","audio","calls","sms","contacts","net","fm"]}"#,
    render: render,
    on_key: on_key,
}
