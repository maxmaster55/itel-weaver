//! Flash Control: blink the torch N times, or keep it on for a set time.
#![no_std]

use core::fmt::Write;
use weaver_phone::torch;
use weaver_sdk::{app, ink, key, prefs, px, set_softkeys, Buf, Column};

// settings
static mut MODE: i32 = 0; // 0 blink N times, 1 on for N seconds
static mut COUNT: i32 = 3; // blinks
static mut SECS: i32 = 10; // seconds on (mode 1)
static mut SPEED: i32 = 2; // 0 fast .. 3 slow
static mut ROW: i32 = 0;
// run state
static mut RUNNING: bool = false;
static mut START: i32 = 0; // t_ms when started
static mut PENDING_START: bool = false;
static mut LAST_T: i32 = 0;

const PERIOD: [i32; 4] = [150, 300, 500, 1000]; // ms per on/off half

fn init() {
    unsafe {
        MODE = prefs::get_int("mode").unwrap_or(0).clamp(0, 1) as i32;
        COUNT = prefs::get_int("count").unwrap_or(3).clamp(1, 99) as i32;
        SECS = prefs::get_int("secs").unwrap_or(10).clamp(1, 600) as i32;
        SPEED = prefs::get_int("speed").unwrap_or(2).clamp(0, 3) as i32;
    }
}

fn save() {
    unsafe {
        prefs::set_int("mode", MODE as i64);
        prefs::set_int("count", COUNT as i64);
        prefs::set_int("secs", SECS as i64);
        prefs::set_int("speed", SPEED as i64);
    }
}

fn stop() {
    unsafe { RUNNING = false };
    torch::set(false);
}

fn render(t_ms: i32) {
    unsafe {
        LAST_T = t_ms;
        if PENDING_START {
            PENDING_START = false;
            START = t_ms;
            RUNNING = true;
        }
        let mut on = false;
        let mut status = "ready";
        let mut left = 0;
        if RUNNING {
            let el = t_ms - START;
            if MODE == 0 {
                let p = PERIOD[SPEED as usize];
                let total = COUNT * 2 * p;
                if el >= total {
                    stop();
                } else {
                    on = (el / p) % 2 == 0;
                    left = COUNT - el / (2 * p);
                }
            } else {
                let total = SECS * 1000;
                if el >= total {
                    stop();
                } else {
                    on = true;
                    left = (total - el + 999) / 1000;
                }
            }
            if RUNNING {
                status = "running";
                torch::set(on);
            }
        }

        set_softkeys(
            if RUNNING { "Stop" } else { "Start" },
            if RUNNING { "Stop" } else { "Start" },
            "Back",
        );

        let mut c = Column::new();
        c.title("Flash Control");
        c.text("Up/Down pick, Left/Right change", ink::DIM);

        let mut rows = [Buf::<32>::new(), Buf::<32>::new(), Buf::<32>::new()];
        let _ = write!(rows[0], "Mode:  {}", if MODE == 0 { "Blink N times" } else { "On for N seconds" });
        if MODE == 0 {
            let _ = write!(rows[1], "Times: {}", COUNT);
        } else {
            let _ = write!(rows[1], "Secs:  {}", SECS);
        }
        let _ = write!(
            rows[2],
            "Speed: {}",
            ["fast", "normal", "slow", "very slow"][SPEED as usize]
        );
        for i in 0..3 {
            // speed row is irrelevant in timed mode
            if MODE == 1 && i == 2 {
                c.text(rows[i].as_str(), ink::GHOST);
            } else if ROW == i as i32 {
                c.text(rows[i].as_str(), ink::PINK);
            } else {
                c.text(rows[i].as_str(), ink::INK);
            }
        }
        c.text("Digits type the number", ink::DIM);

        // big status
        let mut b = Buf::<24>::new();
        if RUNNING {
            let _ = write!(b, "{}", left);
        } else {
            let _ = write!(b, "--");
        }
        px::frame(80, 270, 320, 110, 4, ink::STROKE_STRONG);
        px::text_centred(240, 306, b.as_str(), px::T_CLOCK, if on { ink::AMBER } else { ink::INK });
        px::text_centred(240, 410, status, px::T_13, if on { ink::OK } else { ink::DIM });
    }
}

fn on_key(k: i32) -> bool {
    unsafe {
        match k {
            key::OK | key::SOFT_L | key::CALL => {
                if RUNNING {
                    stop();
                } else {
                    PENDING_START = true;
                }
            }
            key::UP => ROW = (ROW + 2) % 3,
            key::DOWN => ROW = (ROW + 1) % 3,
            key::LEFT | key::RIGHT => {
                let d = if k == key::RIGHT { 1 } else { -1 };
                match ROW {
                    0 => MODE = 1 - MODE,
                    1 => {
                        if MODE == 0 {
                            COUNT = (COUNT + d).clamp(1, 99);
                        } else {
                            SECS = (SECS + d * if SECS >= 30 { 5 } else { 1 }).clamp(1, 600);
                        }
                    }
                    _ => SPEED = (SPEED + d).clamp(0, 3),
                }
                save();
            }
            k if (key::DIGIT..=key::DIGIT + 9).contains(&k) => {
                // type a number into the active value: 1 -> 12 -> 123
                let n = k - key::DIGIT;
                if ROW == 1 {
                    if MODE == 0 {
                        let v = COUNT * 10 + n;
                        COUNT = if v > 99 { n } else { v }.max(1);
                    } else {
                        let v = SECS * 10 + n;
                        SECS = if v > 600 { n } else { v }.max(1);
                    }
                    save();
                }
            }
            _ => return false,
        }
    }
    true
}

app! {
    manifest: r#"{"id":"flashctl","name":"Flash Control","short":"FLSH","group":"tools","capabilities":["screen","prefs"],"perms":["torch","awake"]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
