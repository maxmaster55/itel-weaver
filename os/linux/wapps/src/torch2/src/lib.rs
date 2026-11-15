//! Torch Twice: OK flashes the torch exactly twice, then it stays off.
#![no_std]

use weaver_phone::torch;
use weaver_sdk::{app, draw_text, ink, key, px, set_softkeys, Column};

// -1 = idle, otherwise t_ms when the flash sequence started
static mut START: i32 = -1;
static mut DONE: bool = false;
static mut GO: bool = false;

const ON: i32 = 300;
const PERIOD: i32 = 600;

fn init() {}

fn render(t_ms: i32) {
    set_softkeys("", "Flash", "Back");
    let mut c = Column::new();
    c.title("Torch Twice");
    c.text("OK flashes the torch two times", ink::DIM);

    unsafe {
        if GO {
            GO = false;
            START = t_ms;
            DONE = false;
        }
    }
    let s = unsafe { START };
    let mut lit = false;
    if s >= 0 {
        let e = t_ms - s;
        if e >= 2 * PERIOD {
            unsafe {
                START = -1;
                DONE = true;
            }
        } else {
            lit = e % PERIOD < ON;
        }
    }
    torch::set(lit);

    if lit {
        px::rect(140, 170, 200, 120, ink::AMBER);
    } else {
        px::frame(140, 170, 200, 120, 4, ink::STROKE_STRONG);
    }
    if unsafe { START } >= 0 {
        draw_text(1, 16, "flashing...", ink::AMBER);
    } else if unsafe { DONE } {
        draw_text(1, 16, "done: 2 flashes", ink::OK);
    }
}

fn on_key(k: i32) -> bool {
    if k == key::OK {
        unsafe {
            if START < 0 && !GO {
                GO = true;
            }
        }
        return true;
    }
    false
}

app! {
    manifest: r#"{"id":"torch2","name":"Torch Twice","short":"TRCH","group":"tools","capabilities":["screen"],"perms":["torch"]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
